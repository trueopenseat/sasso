//! A filesystem importer that resolves imports the way LibSass did.
//!
//! sasso ships `FsImporter`, which follows dart-sass: an import path is only
//! ever looked up with a `.scss`/`.sass`/`.css` extension appended (or as a
//! directory index), and import-only `*.import.scss` files take precedence.
//! The R package this shim serves is a drop-in replacement for the `sass`
//! package, which used LibSass, so the resolution rules have to be LibSass':
//!
//! * the path is tried exactly as written, so an extension-less file such as
//!   the ones `tempfile()` produces can be imported;
//! * its partial form (`_name`) and both forms with each of the three
//!   extensions appended are candidates in the SAME precedence tier, and more
//!   than one match is an error rather than a silent pick;
//! * a directory's `index`/`_index` files are a lower tier, used only when
//!   no direct candidate exists;
//! * `*.import.scss` import-only files do not exist in LibSass and are not
//!   consulted;
//! * bases are tried in order: the directory of the importing stylesheet
//!   first, then the load paths, and the first base with any candidate wins.
//!
//! Everything else (canonical URLs, dedup, source-map names) matches
//! `FsImporter`: a canonical URL is the absolute, lexically normalized path.

use std::path::{Component, Path, PathBuf};

use sasso::{CanonicalUrl, CanonicalizeContext, Importer, ImporterError, ImporterResult, Syntax};

/// The extensions LibSass appended to an import path, in the order it tried
/// them (which is the order the ambiguity error lists them in).
const EXTENSIONS: [&str; 3] = ["scss", "sass", "css"];

/// The LibSass-compatible importer installed for every compile.
pub struct LibSassImporter {
    load_paths: Vec<PathBuf>,
}

impl LibSassImporter {
    /// Create an importer that searches `load_paths` after the importing
    /// stylesheet's own directory.
    pub fn new(load_paths: Vec<PathBuf>) -> Self {
        LibSassImporter { load_paths }
    }
}

/// What one base directory contributed.
enum Resolution {
    /// Exactly one candidate file matched.
    Found(PathBuf),
    /// Two or more candidates matched in the same tier, with the names to
    /// report (as the import path spells them).
    Ambiguous(Vec<String>),
    /// Nothing matched in this base.
    NotFound,
}

impl Importer for LibSassImporter {
    fn canonicalize(
        &self,
        url: &str,
        ctx: &CanonicalizeContext<'_>,
    ) -> Result<Option<CanonicalUrl>, ImporterError> {
        // The canonical URL of a loaded stylesheet is its absolute path, so
        // the directory imports from it are relative to is its parent. A URL
        // with no usable parent (an entry given as a bare name) means the
        // current directory, as it did under LibSass.
        let base_dir: PathBuf = match ctx.containing_url {
            Some(c) => match Path::new(c.as_str()).parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => PathBuf::new(),
            },
            None => PathBuf::new(),
        };

        for base in std::iter::once(base_dir).chain(self.load_paths.iter().cloned()) {
            match resolve_in_base(&base, url) {
                Resolution::Found(path) => {
                    return Ok(Some(CanonicalUrl::new(absolute_normalized(&path))))
                }
                Resolution::Ambiguous(candidates) => {
                    return Err(ImporterError {
                        message: ambiguity_message(url, &candidates, ctx.from_import),
                    })
                }
                Resolution::NotFound => {}
            }
        }
        Ok(None)
    }

    fn load(&self, canonical: &CanonicalUrl) -> Result<Option<ImporterResult>, ImporterError> {
        let path = Path::new(canonical.as_str());
        match std::fs::read_to_string(path) {
            Ok(contents) => Ok(Some(ImporterResult {
                contents,
                syntax: syntax_for_path(path),
                source_map_url: None,
            })),
            // The file vanished between canonicalize and load: a miss.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // Anything else is a real failure, reported as such rather than
            // as a misleading "can't find stylesheet".
            Err(e) => Err(ImporterError {
                message: format!("Cannot read {}: {e}", path.display()),
            }),
        }
    }
}

/// Resolve `url` against one base directory, in LibSass' two tiers.
fn resolve_in_base(base: &Path, url: &str) -> Resolution {
    // LibSass normalized the path lexically before touching the filesystem,
    // so `foo/../bar` resolves even when `foo` does not exist.
    let normalized = lexical_normalize(url);
    let (dir, file) = split_dir_file(&normalized);

    // Tier 1: the path as written, its partial form, and both with each
    // extension appended. All of them share one precedence tier, which is why
    // `dep` next to `dep.scss` is an error rather than a choice.
    if !file.is_empty() {
        let mut names: Vec<String> = Vec::with_capacity(2 + 2 * EXTENSIONS.len());
        names.push(file.clone());
        names.push(format!("_{file}"));
        for ext in EXTENSIONS {
            names.push(format!("_{file}.{ext}"));
        }
        for ext in EXTENSIONS {
            names.push(format!("{file}.{ext}"));
        }
        match tier(base, &dir, &names) {
            Resolution::NotFound => {}
            other => return other,
        }
    }

    // Tier 2: index files inside the directory the path names. LibSass only
    // considered these with an extension, so `dep/index` alone is not a
    // candidate.
    let index_dir = join_url(&dir, &file);
    let mut names: Vec<String> = Vec::with_capacity(2 * EXTENSIONS.len());
    for ext in EXTENSIONS {
        names.push(format!("_index.{ext}"));
    }
    for ext in EXTENSIONS {
        names.push(format!("index.{ext}"));
    }
    tier(base, &index_dir, &names)
}

/// Try one precedence tier: collect the candidates that exist and decide.
fn tier(base: &Path, dir: &str, names: &[String]) -> Resolution {
    let dir_path = if dir.is_empty() {
        base.to_path_buf()
    } else {
        base.join(dir)
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for name in names {
        let candidate = dir_path.join(name);
        if candidate.is_file() {
            found.push((join_url(dir, name), candidate));
        }
    }
    match found.len() {
        0 => Resolution::NotFound,
        1 => Resolution::Found(found.remove(0).1),
        _ => Resolution::Ambiguous(found.into_iter().map(|(shown, _)| shown).collect()),
    }
}

/// The message LibSass produced for an ambiguous import, so that code written
/// against the old compiler keeps seeing the text it expects.
fn ambiguity_message(url: &str, candidates: &[String], from_import: bool) -> String {
    let rule = if from_import { "@import" } else { "@use" };
    let mut message =
        format!("It's not clear which file to import for '{rule} \"{url}\"'.\nCandidates:\n");
    for candidate in candidates {
        message.push_str("  ");
        message.push_str(candidate);
        message.push('\n');
    }
    message.push_str("Please delete or rename all but one of these files.");
    message
}

/// The syntax a resolved file is parsed with, from its extension: `.sass` is
/// the indented syntax, `.css` is plain CSS, anything else is SCSS. An
/// extension-less file is SCSS, as it was under LibSass.
fn syntax_for_path(path: &Path) -> Syntax {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("sass") => Syntax::Sass,
        Some(ext) if ext.eq_ignore_ascii_case("css") => Syntax::Css,
        _ => Syntax::Scss,
    }
}

/// Split a normalized path into its directory part (as written, possibly
/// empty) and its file name.
fn split_dir_file(path: &str) -> (String, String) {
    match path.rfind('/') {
        Some(0) => ("/".to_string(), path[1..].to_string()),
        Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// Join a directory part and a name the way the import path spells them, for
/// the ambiguity message.
fn join_url(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Remove `.` and `..` segments from a URL path without touching the
/// filesystem; leading `..` segments that would escape are kept.
fn lexical_normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), Some(&last) if last != "..") {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    let mut joined = out.join("/");
    if path.starts_with('/') {
        joined.insert(0, '/');
    }
    if joined.is_empty() {
        joined.push('.');
    }
    joined
}

/// The canonical key for a resolved file: the absolute path with `.`/`..`
/// segments removed lexically. Symlinks are deliberately not resolved, so a
/// file reached through two links is two modules, exactly as in dart-sass and
/// LibSass. On Windows the result is lower-cased, because the filesystem
/// there is case-insensitive and one file must produce one key.
fn absolute_normalized(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // `/..` at the root stays at the root.
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    let normalized = out.to_string_lossy().into_owned();
    #[cfg(windows)]
    let normalized = normalized.to_lowercase();
    normalized
}
