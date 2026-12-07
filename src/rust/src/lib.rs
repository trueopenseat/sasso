//! C ABI used by the `sasso` R package.
//!
//! The R package speaks R's C API; this crate speaks a small `extern "C"`
//! surface that `src/compile.c` calls. Everything that needs to know about
//! Sass lives here: the translation of LibSass' option vocabulary into
//! sasso's, source-map assembly, the two LibSass output options sasso has no
//! equivalent for (`indent` and `linefeed`), which are emulated by rewriting
//! the emitted CSS, and import resolution, which follows LibSass' rules
//! instead of dart-sass' (see the `importer` module).
//!
//! ## Contract
//!
//! - Strings in are NUL-terminated UTF-8, except `source`, which is a
//!   `(pointer, length)` pair because R strings are not NUL-terminated.
//! - `sasso_r_compile` and `sasso_r_compile_file` return a heap
//!   `SassoRResult` that the caller MUST release with
//!   `sasso_r_result_free`.
//! - `SassoRResult::warnings` is a sequence of NUL-terminated strings ended
//!   by an extra NUL (so `""` for none); `NULL` when nothing was collected.
//! - Every entry point catches panics and reports them as an error result: a
//!   panic unwinding into R is undefined behaviour.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;

use sasso::{
    compile, compile_with_source_map, Options, OutputStyle, SourceMap, Syntax, WarnEvent,
    WarnHandler,
};

mod importer;

use importer::LibSassImporter;

/// The compiler options `src/compile.c` fills in, one field per
/// `sass_options()` entry. Booleans are `0`/`1` ints; strings are
/// NUL-terminated UTF-8 and may be `NULL` or empty for "not set".
#[repr(C)]
pub struct SassoROptions {
    /// LibSass output style: 0 nested, 1 expanded, 2 compact, 3 compressed.
    pub output_style: i32,
    /// Non-zero to parse the input as the indented `.sass` syntax.
    pub indented_syntax: i32,
    /// LibSass `source_comments`; accepted for API compatibility, no effect.
    pub source_comments: i32,
    /// LibSass `precision`; accepted for API compatibility, no effect.
    pub precision: i32,
    /// Non-zero to leave the `sourceMappingURL` comment out of the CSS.
    pub omit_source_map_url: i32,
    /// Non-zero to embed the source map in the CSS as a base64 data URI.
    pub source_map_embed: i32,
    /// Non-zero to include `sourcesContent` in the source map.
    pub source_map_contents: i32,
    /// Non-zero to return deprecation warnings in `SassoRResult::warnings`
    /// instead of discarding them.
    pub collect_warnings: i32,
    /// Non-zero to render diagnostics for a source that has no URL: without
    /// it sasso delivers no `@warn`, `@debug` or deprecation diagnostics at
    /// all for a string compile, and errors stay one-liners.
    pub anonymous_diagnostics: i32,
    /// The indent unit for expanded output (LibSass `indent`).
    pub indent: *const c_char,
    /// The line terminator for the output (LibSass `linefeed`).
    pub linefeed: *const c_char,
    /// Load paths for `@import`/`@use`, joined by the platform separator.
    pub include_path: *const c_char,
    /// Where the CSS will be written, used for source-map URLs.
    pub output_path: *const c_char,
    /// Where to write the source map; empty for none.
    pub source_map_file: *const c_char,
    /// Value for the source map's `sourceRoot`.
    pub source_map_root: *const c_char,
}

/// The outcome of a compile. Owned by this crate; release with
/// `sasso_r_result_free`.
#[repr(C)]
pub struct SassoRResult {
    /// `1` on success, `0` on failure.
    pub ok: i32,
    /// NUL-terminated CSS, or `NULL` on failure.
    pub css: *mut c_char,
    /// Byte length of `css`, excluding the NUL.
    pub css_len: usize,
    /// NUL-terminated source map JSON, or `NULL` when none was generated.
    pub map: *mut c_char,
    /// Byte length of `map`, excluding the NUL.
    pub map_len: usize,
    /// NUL-terminated diagnostic, or `NULL` on success.
    pub error: *mut c_char,
    /// Byte length of `error`, excluding the NUL.
    pub error_len: usize,
    /// Collected deprecation warnings (see the crate docs), or `NULL`.
    pub warnings: *mut c_char,
    /// Byte length of the `warnings` buffer, including its terminating NULs.
    pub warnings_len: usize,
}

/// The sasso compiler version this shim was built against.
///
/// The returned pointer is valid for the lifetime of the loaded library and
/// must not be freed.
#[no_mangle]
pub extern "C" fn sasso_r_version() -> *const c_char {
    static VERSION: OnceLock<CString> = OnceLock::new();
    VERSION
        .get_or_init(|| CString::new(sasso::VERSION).expect("version contains no NUL"))
        .as_ptr()
}

/// Compile `source` (`source_len` bytes of UTF-8) to CSS.
///
/// # Safety
///
/// `source` must point to `source_len` readable bytes. Every string in
/// `options` must be `NULL` or a valid NUL-terminated string, and
/// `options` must be a valid `SassoROptions`.
#[no_mangle]
pub unsafe extern "C" fn sasso_r_compile(
    source: *const c_char,
    source_len: usize,
    options: *const SassoROptions,
) -> *mut SassoRResult {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if source.is_null() && source_len != 0 {
            return error_result("sasso: source pointer is NULL");
        }
        let bytes = if source_len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(source as *const u8, source_len)
        };
        let src = match std::str::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => return error_result("sasso: source is not valid UTF-8"),
        };
        // A NULL options pointer is a caller bug, not a silent default: the R
        // side always passes one, and guessing would hide a broken binding.
        if options.is_null() {
            return error_result("sasso: options pointer is NULL");
        }
        compile_inner(src, None, &*options)
    }));
    match result {
        Ok(r) => r,
        Err(_) => error_result("sasso: internal panic during compilation"),
    }
}

/// Compile the stylesheet at `path`, resolving relative imports against it.
///
/// # Safety
///
/// `path` and every string in `options` must be `NULL` or a valid
/// NUL-terminated string, and `options` must be a valid `SassoROptions`.
#[no_mangle]
pub unsafe extern "C" fn sasso_r_compile_file(
    path: *const c_char,
    options: *const SassoROptions,
) -> *mut SassoRResult {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if path.is_null() || options.is_null() {
            return error_result("sasso: NULL argument");
        }
        let path = match CStr::from_ptr(path).to_str() {
            Ok(p) => p,
            Err(_) => return error_result("sasso: path is not valid UTF-8"),
        };
        let src = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => return error_result(&format!("sasso: cannot read {path}: {e}")),
        };
        compile_inner(&src, Some(path), &*options)
    }));
    match result {
        Ok(r) => r,
        Err(_) => error_result("sasso: internal panic during compilation"),
    }
}

/// Release a `SassoRResult`. `NULL` is a no-op.
///
/// # Safety
///
/// `result` must be `NULL` or a pointer returned by one of the compile
/// entry points that has not already been freed.
#[no_mangle]
pub unsafe extern "C" fn sasso_r_result_free(result: *mut SassoRResult) {
    if result.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let r = Box::from_raw(result);
        free_cstring(r.css);
        free_cstring(r.map);
        free_cstring(r.error);
        if !r.warnings.is_null() {
            // The warnings buffer is a boxed slice, not a CString: it holds
            // interior NULs by design.
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                r.warnings as *mut u8,
                r.warnings_len,
            )));
        }
    }));
}

unsafe fn free_cstring(p: *mut c_char) {
    if !p.is_null() {
        drop(CString::from_raw(p));
    }
}

/// Read an optional C string. `NULL` and `""` both mean "not set"; invalid
/// UTF-8 is an error rather than a lossy conversion, because these are paths
/// and options that must name exactly what the caller said.
unsafe fn read_opt_str(p: *const c_char, what: &str) -> Result<Option<String>, String> {
    if p.is_null() {
        return Ok(None);
    }
    let s = CStr::from_ptr(p)
        .to_str()
        .map_err(|_| format!("sasso: {what} is not valid UTF-8"))?;
    Ok(if s.is_empty() {
        None
    } else {
        Some(s.to_owned())
    })
}

/// Map a LibSass output style onto sasso's two styles.
///
/// sasso (like dart-sass) emits either readable or minified CSS. LibSass'
/// `nested` and `expanded` both become readable output; `compact` and
/// `compressed` both become minified output.
fn style_from_libsass(v: i32) -> Option<OutputStyle> {
    match v {
        0 | 1 => Some(OutputStyle::Expanded),
        2 | 3 => Some(OutputStyle::Compressed),
        _ => None,
    }
}

/// Split a LibSass `include_path` string into load paths.
///
/// R joins the vector with the platform separator, so this splits on the one
/// that platform uses: splitting on `:` as well would cut `C:\\...`
/// in half on Windows.
fn split_load_paths(joined: &str) -> Vec<PathBuf> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    joined
        .split(sep)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// The real compile, run inside `catch_unwind`.
fn compile_inner(src: &str, url: Option<&str>, opts: &SassoROptions) -> *mut SassoRResult {
    let style = match style_from_libsass(opts.output_style) {
        Some(s) => s,
        None => {
            return error_result(&format!(
                "sasso: unsupported output style {}",
                opts.output_style
            ))
        }
    };
    let syntax = if opts.indented_syntax != 0 {
        Syntax::Sass
    } else {
        Syntax::Scss
    };

    let indent = match unsafe { read_opt_str(opts.indent, "indent") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let linefeed = match unsafe { read_opt_str(opts.linefeed, "linefeed") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let include_path = match unsafe { read_opt_str(opts.include_path, "include_path") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let output_path = match unsafe { read_opt_str(opts.output_path, "output_path") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let map_file = match unsafe { read_opt_str(opts.source_map_file, "source_map_file") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let map_root = match unsafe { read_opt_str(opts.source_map_root, "source_map_root") } {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };

    // An importer is always installed, even with no load paths: a stylesheet
    // reached through `sass_file()` is imported by absolute path, and the
    // files IT imports must resolve relative to it. `Options::importer =
    // None` disables file imports entirely.
    //
    // It resolves imports the way LibSass did rather than through sasso's own
    // `FsImporter`: see src/rust/src/importer.rs for why.
    let importer = LibSassImporter::new(match &include_path {
        Some(p) => split_load_paths(p),
        None => Vec::new(),
    });

    let collect = opts.collect_warnings != 0;
    let warnings: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&warnings);
    let handler: WarnHandler = Rc::new(move |ev: &WarnEvent<'_>| {
        if ev.deprecation {
            // LibSass has no deprecation warnings, so emitting them by
            // default would make every `@import` noisy for packages written
            // against the old compiler. They are collected and surfaced only
            // when the caller asks.
            if collect {
                sink.borrow_mut().push(ev.formatted.trim_end().to_owned());
            }
        } else {
            // `@warn` and `@debug` went to stderr under LibSass; keep
            // that, since a Sass author still expects to see them.
            let mut text = ev.formatted.trim_end().to_owned();
            text.push('\n');
            eprint!("{text}");
        }
    });

    let mut options = Options::new()
        .with_style(style)
        .with_syntax(syntax)
        .with_importer(&importer)
        .with_warn_handler(handler);
    if let Some(u) = url {
        options = options.with_url(u);
    } else if opts.anonymous_diagnostics != 0 {
        // A string compile has no URL, and sasso stays silent about
        // diagnostics without one. Anonymous diagnostics name the entry `-`,
        // as dart-sass does for stdin, and resolve nothing against a path.
        options = options.with_anonymous_diagnostics(true);
    }

    let want_map = map_file.is_some() || opts.source_map_embed != 0;
    let mut css;
    let mut map_json: Option<String> = None;

    if want_map {
        options = options.with_source_map_include_sources(opts.source_map_contents != 0);
        match compile_with_source_map(src, &options) {
            Ok(res) => {
                css = res.css;
                let map_dir = map_dir(&map_file, &output_path);
                let json = build_map_json(
                    &res.source_map,
                    map_dir.as_deref(),
                    map_root.as_deref(),
                    output_path.as_deref(),
                );
                if let Some(path) = &map_file {
                    if let Err(e) = std::fs::write(path, &json) {
                        return error_result(&format!(
                            "sasso: cannot write source map {path}: {e}"
                        ));
                    }
                }
                if opts.omit_source_map_url == 0 {
                    let comment = if opts.source_map_embed != 0 {
                        format!(
                            "/*# sourceMappingURL=data:application/json;base64,{} */",
                            base64(json.as_bytes())
                        )
                    } else {
                        // Without a map file there is nothing to point at
                        // except the embedded copy, so a URL is only emitted
                        // when a file was written.
                        match &map_file {
                            Some(path) => format!(
                                "/*# sourceMappingURL={} */",
                                map_url(map_dir.as_deref(), path, output_path.as_deref())
                            ),
                            None => String::new(),
                        }
                    };
                    if !comment.is_empty() {
                        css.push('\n');
                        css.push_str(&comment);
                    }
                }
                map_json = Some(json);
            }
            Err(e) => return error_result(&e.to_string()),
        }
    } else {
        match compile(src, &options) {
            Ok(c) => css = c,
            Err(e) => return error_result(&e.to_string()),
        }
    }

    // The indent rewrite moves declarations sideways, which would invalidate
    // a source map's columns; the R layer warns and we leave the CSS alone.
    if !want_map {
        if let Some(unit) = &indent {
            if unit != "  " && style == OutputStyle::Expanded {
                css = rewrite_indent(&css, unit);
            }
        }
    }

    // LibSass always terminated its output with a newline; sasso does not.
    if !css.is_empty() && !css.ends_with('\n') {
        css.push('\n');
    }

    if let Some(lf) = &linefeed {
        if lf != "\n" {
            css = css.replace('\n', lf);
        }
    }

    // The borrow must end before `warnings` is dropped, so the result is
    // bound in an inner scope rather than returned as a tail expression.
    let result = {
        let collected = warnings.borrow();
        success_result(css, map_json, collected.as_slice())
    };
    result
}

/// The directory a source map's relative URLs are resolved against: the map's
/// own directory, or the output's when no map file was named.
fn map_dir(map_file: &Option<String>, output_path: &Option<String>) -> Option<PathBuf> {
    let base = match (map_file, output_path) {
        (Some(m), _) => Path::new(m).parent().map(Path::to_path_buf),
        (None, Some(o)) => Path::new(o).parent().map(Path::to_path_buf),
        (None, None) => None,
    };
    base.filter(|p| !p.as_os_str().is_empty())
}

/// The URL the CSS comment points at: the map file relative to the directory
/// the CSS lives in, which is what a browser resolves against.
fn map_url(map_dir: Option<&Path>, map_file: &str, output_path: Option<&str>) -> String {
    let file = Path::new(map_file);
    let from = output_path
        .and_then(|o| Path::new(o).parent().map(Path::to_path_buf))
        .or_else(|| map_dir.map(Path::to_path_buf));
    match from {
        Some(from) => relative_path(&from, file)
            .unwrap_or_else(|| file.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        None => file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
    }
}

/// `path` relative to `base`, when `path` is inside `base`.
fn relative_path(base: &Path, path: &Path) -> Option<String> {
    let base = normalize_lexically(base);
    let path = normalize_lexically(path);
    path.strip_prefix(&base)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}

/// Remove `.` and `..` segments without touching the filesystem.
fn normalize_lexically(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Serialise a sasso source map in the shape LibSass emitted: `version`,
/// `file`, optional `sourceRoot`, `sources`, optional `sourcesContent`,
/// `names`, `mappings`.
fn build_map_json(
    map: &SourceMap,
    map_dir: Option<&Path>,
    source_root: Option<&str>,
    output_path: Option<&str>,
) -> String {
    let file = match output_path {
        Some(o) => Path::new(o)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned()),
        None => map.file.clone(),
    };
    let mut out = String::from("{\"version\":3");
    if let Some(f) = &file {
        out.push_str(",\"file\":");
        push_json_string(&mut out, f);
    }
    if let Some(root) = source_root {
        out.push_str(",\"sourceRoot\":");
        push_json_string(&mut out, root);
    }
    out.push_str(",\"sources\":[");
    for (i, src) in map.sources.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        // Sources are spelled relative to the map, the way LibSass and
        // dart-sass both do, so a map stays valid when the tree moves.
        let spelled = map_dir
            .and_then(|dir| relative_path(dir, Path::new(src)))
            .unwrap_or_else(|| src.clone());
        push_json_string(&mut out, &spelled);
    }
    out.push(']');
    if let Some(contents) = &map.sources_content {
        out.push_str(",\"sourcesContent\":[");
        for (i, c) in contents.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, c);
        }
        out.push(']');
    }
    out.push_str(",\"names\":[],\"mappings\":");
    push_json_string(&mut out, &map.mappings);
    out.push('}');
    out
}

/// Append a JSON string literal, escaping what RFC 8259 requires.
fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Rewrite the leading whitespace of every line so that each indent level
/// (two spaces in sasso's expanded output) becomes `unit`.
///
/// This is a textual emulation of LibSass' `indent` option. It is exact for
/// the CSS sasso emits, where each line's indentation is two spaces per
/// nesting level, with one documented exception: the interior lines of a
/// preserved `/* ... */` comment are re-indented too.
fn rewrite_indent(css: &str, unit: &str) -> String {
    let mut out = String::with_capacity(css.len());
    for (i, line) in css.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces == 0 {
            out.push_str(line);
            continue;
        }
        for _ in 0..(spaces / 2) {
            out.push_str(unit);
        }
        // An odd remainder cannot occur in sasso's own output; keep it rather
        // than silently dropping characters if it ever does.
        for _ in 0..(spaces % 2) {
            out.push(' ');
        }
        out.push_str(&line[spaces..]);
    }
    out
}

/// Standard base64 with padding, for the `data:` URI of an embedded map.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn into_cstring(s: String, what: &str) -> Result<(*mut c_char, usize), String> {
    let len = s.len();
    CString::new(s)
        .map(|c| (c.into_raw(), len))
        .map_err(|_| format!("sasso: {what} contained an interior NUL byte"))
}

fn success_result(
    css: String,
    map: Option<String>,
    warnings: &[String],
) -> *mut SassoRResult {
    let (css, css_len) = match into_cstring(css, "output") {
        Ok(v) => v,
        Err(e) => return error_result(&e),
    };
    let (map, map_len) = match map {
        Some(m) => match into_cstring(m, "source map") {
            Ok(v) => v,
            Err(e) => {
                unsafe { free_cstring(css) };
                return error_result(&e);
            }
        },
        None => (ptr::null_mut(), 0),
    };
    // A sequence of NUL-terminated strings closed by an extra NUL, which is
    // what the C side walks to build an R character vector. A boxed slice
    // (not a `Vec`) so the free path can reclaim it from its length alone.
    let (warnings, warnings_len) = if warnings.is_empty() {
        (ptr::null_mut(), 0)
    } else {
        let mut buf = Vec::new();
        for w in warnings {
            if let Ok(c) = CString::new(w.as_str()) {
                buf.extend_from_slice(c.as_bytes_with_nul());
            }
        }
        buf.push(0);
        let boxed = buf.into_boxed_slice();
        let len = boxed.len();
        (Box::into_raw(boxed) as *mut c_char, len)
    };
    Box::into_raw(Box::new(SassoRResult {
        ok: 1,
        css,
        css_len,
        map,
        map_len,
        error: ptr::null_mut(),
        error_len: 0,
        warnings,
        warnings_len,
    }))
}

fn error_result(message: &str) -> *mut SassoRResult {
    let (error, error_len) = match into_cstring(message.to_owned(), "error message") {
        Ok(v) => v,
        Err(_) => {
            let fallback = "sasso: error (message contained an interior NUL byte)";
            let len = fallback.len();
            (
                CString::new(fallback).expect("no NUL").into_raw(),
                len,
            )
        }
    };
    Box::into_raw(Box::new(SassoRResult {
        ok: 0,
        css: ptr::null_mut(),
        css_len: 0,
        map: ptr::null_mut(),
        map_len: 0,
        error,
        error_len,
        warnings: ptr::null_mut(),
        warnings_len: 0,
    }))
}
