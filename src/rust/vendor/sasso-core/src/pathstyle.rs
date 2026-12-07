//! Path spelling rules as a value, so the Windows ones can be tested anywhere.
//!
//! `std::path` splits and compares by the HOST's rules, which left every
//! Windows-only path rule unreachable from a test that does not run on Windows:
//! on macOS `c:\a\b` is a single `Component`, so the Windows branch of a
//! relativisation could not be exercised at all. #146 lived in exactly that
//! blind spot — two relativisations compared a lowercased canonical key against
//! a mixed-case `current_dir()`, matched nothing past the drive letter, and
//! quietly printed absolute paths in every diagnostic instead.
//!
//! dart's `path` package models this as `Style.posix` / `Style.windows` on an
//! explicit `Context`, which is how its own suite checks Windows behaviour on a
//! POSIX host. This is the same idea, narrowed to the one operation sasso
//! needs: the relative path from one absolute path to another.

/// Which platform's rules a path is read and written by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// `/` separates, and two names differing in case are two files.
    Posix,
    /// `\` separates for output and `/` is read as one too; two names differing
    /// in ASCII case are ONE file, and a drive letter belongs to the root
    /// rather than being a segment.
    Windows,
}

/// The rules of the platform this build runs on.
pub const HOST: Style = if cfg!(windows) {
    Style::Windows
} else {
    Style::Posix
};

impl Style {
    /// The separator to spell a path WITH. Windows reads `/` as a separator too
    /// (see [`Style::is_sep`]), but dart writes `\` there, so a diagnostic path
    /// does.
    pub fn sep(self) -> &'static str {
        match self {
            Style::Posix => "/",
            Style::Windows => "\\",
        }
    }

    /// Whether `c` separates two segments.
    fn is_sep(self, c: char) -> bool {
        c == '/' || (self == Style::Windows && c == '\\')
    }

    /// The byte length of `p`'s absolute root — `0` when `p` is relative.
    ///
    /// Windows has four spellings: a drive (`C:\`), a UNC share
    /// (`\\server\share\`), the current drive's root (`\`), and a verbatim or
    /// device wrapper around a drive (`\\?\C:\`, `\\.\C:\`) — which
    /// `std::fs::canonicalize` produces and `current_dir` never does.
    fn root_len(self, p: &str) -> usize {
        if self == Style::Posix {
            return usize::from(p.starts_with('/'));
        }
        let skip = if p.starts_with(r"\\?\") || p.starts_with(r"\\.\") {
            4
        } else {
            0
        };
        let rest = &p[skip..];
        let b = rest.as_bytes();
        // A drive letter is a root only with a separator after it. `C:foo` is
        // DRIVE-RELATIVE — the current directory on C:, which a process tracks
        // per drive — so it has no root at all and nothing can be measured
        // from it.
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            let sep = b.get(2).is_some_and(|&c| self.is_sep(c as char));
            return if sep { skip + 3 } else { 0 };
        }
        // A UNC share: two separators, a server, a separator, a share. The
        // share is part of the root — `\\a\b` and `\\a\c` share no directory.
        if skip == 0 && b.len() >= 2 && self.is_sep(b[0] as char) && self.is_sep(b[1] as char) {
            let mut end = 2;
            for _ in 0..2 {
                end += rest[end..].find(|c| self.is_sep(c)).unwrap_or(rest.len() - end);
                if end < rest.len() {
                    end += 1;
                }
            }
            return end;
        }
        // The current drive's root.
        usize::from(b.first().is_some_and(|&c| self.is_sep(c as char)))
    }

    /// `p`'s absolute root, or `None` when `p` is relative.
    fn root(self, p: &str) -> Option<&str> {
        let n = self.root_len(p);
        (n > 0).then(|| &p[..n])
    }

    /// `p`'s non-empty segments, with its root and any repeated separators
    /// dropped.
    pub fn segments<'a>(self, p: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        p[self.root_len(p)..]
            .split(move |c| self.is_sep(c))
            .filter(|s| !s.is_empty())
    }

    /// Whether two absolute roots name the same one. On Windows a drive letter
    /// is case-insensitive, `/` and `\` are the same separator, and a verbatim
    /// or device marker is not part of the identity: `std::fs::canonicalize`
    /// emits one where `current_dir` does not, so the two sides of a comparison
    /// routinely disagree about it.
    ///
    /// A trailing separator is not part of the identity either: a share is
    /// spelled `\\server\share` when it is the whole path and
    /// `\\server\share\` when something follows, so the two sides of a
    /// comparison disagree about it whenever the working directory IS the
    /// share.
    ///
    /// The verbatim UNC form (`\\?\UNC\server\share`) is NOT unwrapped —
    /// nothing here produces it.
    fn roots_eq(self, a: &str, b: &str) -> bool {
        if self == Style::Posix {
            return a == b;
        }
        fn bare(style: Style, r: &str) -> &str {
            let r = match r.strip_prefix(r"\\?\").or_else(|| r.strip_prefix(r"\\.\")) {
                // Only a drive root survives the unwrap: see the note above.
                Some(inner) if style.root_len(inner) == inner.len() => inner,
                _ => r,
            };
            // `> 0` keeps the current drive's root, which is nothing BUT a
            // separator, from being trimmed away to the empty string.
            match r.char_indices().next_back() {
                Some((i, c)) if i > 0 && style.is_sep(c) => &r[..i],
                _ => r,
            }
        }
        self.same(bare(self, a), bare(self, b))
    }

    /// Whether two segments (or two roots) name the same thing.
    ///
    /// The Windows fold is ASCII-only, matching dart's `Style.windows`
    /// comparison. That is deliberately narrower than the full-Unicode
    /// `to_lowercase()` that `importer::absolute_normalized` applies to a
    /// canonical key, so a path with a non-ASCII uppercase letter does not
    /// relativise and is displayed absolute — which is what dart does with it
    /// too, out of the same mismatch between its `canonicalizePart` and its
    /// comparison.
    fn same(self, a: &str, b: &str) -> bool {
        if self == Style::Posix {
            return a == b;
        }
        let mut x = a.chars();
        let mut y = b.chars();
        loop {
            match (x.next(), y.next()) {
                (None, None) => return true,
                (Some(p), Some(q)) => {
                    let alike = p.eq_ignore_ascii_case(&q) || (self.is_sep(p) && self.is_sep(q));
                    if !alike {
                        return false;
                    }
                }
                _ => return false,
            }
        }
    }
}

/// The segments of the relative path from directory `base` to `target`, or
/// `None` when there is no relative spelling at all: one of the two is not
/// absolute, or their roots differ (`D:\x` from `C:\y`, `\\a\b` from `\\a\c`).
///
/// Callers join with whatever separator their OUTPUT wants — `/` for a
/// source-map URL on every platform, [`Style::sep`] for a diagnostic path —
/// which is why this hands back the pieces rather than a string.
pub fn relative_parts<'a>(style: Style, base: &str, target: &'a str) -> Option<Vec<&'a str>> {
    if !style.roots_eq(style.root(base)?, style.root(target)?) {
        return None;
    }
    let base: Vec<&str> = style.segments(base).collect();
    let target: Vec<&str> = style.segments(target).collect();
    let common = base
        .iter()
        .copied()
        .zip(target.iter().copied())
        .take_while(|&(a, b)| style.same(a, b))
        .count();
    let mut parts = vec![".."; base.len() - common];
    parts.extend_from_slice(&target[common..]);
    Some(parts)
}

/// dart's `p.prettyUri` for a filesystem path: `abs` spelled relative to the
/// directory `cwd`, unless that would take more segments than `abs` itself (a
/// file far outside the tree reads better as itself than as a stack of `..`).
///
/// Both arguments must already be absolute and lexically normalized — this
/// decides a SPELLING, it does not resolve `.` or `..`. dart renders every
/// stack frame through it, the entry stylesheet's included (#151), which is
/// why it lives here rather than beside one caller.
pub fn pretty(style: Style, abs: &str, cwd: &str) -> String {
    let Some(parts) = relative_parts(style, cwd, abs) else {
        // No relative spelling exists — a different drive or share, or a
        // current directory that is not absolute. dart's `p.relative` hands
        // the target back unchanged there.
        return abs.to_string();
    };
    // dart keeps the relative spelling only while it is no longer, in segments,
    // than the absolute one; its `p.split` counts the root (`/`, `C:\`,
    // `\\server\share`) as one segment, which `segments` excludes.
    if parts.len() > 1 + style.segments(abs).count() {
        return abs.to_string();
    }
    if parts.is_empty() {
        // `abs` IS `cwd`: dart's `p.relative(x, from: x)` is `.`, and one
        // segment never loses the comparison above.
        return ".".to_string();
    }
    parts.join(style.sep())
}

/// The filesystem path a `file://` URL names, or `None` for anything else —
/// a `data:` URL, a custom importer's key, a bare path.
///
/// Only the shapes a stylesheet URL actually takes are handled, and the rest
/// are declined rather than guessed at. `file:///a/b` is `/a/b`;
/// `file://localhost/a/b` is the same file spelled the long way (RFC 8089, and
/// the importer's own decoder in `napi` accepts it, so a frame must too);
/// `file://server/share/a` is a UNC path under [`Style::Windows`] and nothing
/// under [`Style::Posix`], which has no spelling for it. Percent escapes are
/// decoded, because a directory called `my docs` arrives as `my%20docs` and a
/// frame that said so would name a file nobody has.
pub fn file_url_path(style: Style, url: &str) -> Option<String> {
    // LOSSY, because this one produces a path to SHOW: a frame naming a
    // file with an undecodable byte in it is still better than no frame.
    // Whoever is about to OPEN the path wants the strict half instead —
    // `crate::file_url_to_path`.
    Some(String::from_utf8_lossy(&file_url_bytes(style, url)?).into_owned())
}

/// The bytes a `file:` URL names: percent-decoding done, and nothing about
/// UTF-8 decided.
///
/// This is the half that kept drifting. `napi/src/lib.rs` had its own copy
/// of it, and the two had already disagreed twice:
///
///   file://localhost/a   napi accepted it, this one declined   (fixed #161)
///   file:///a%FFb        this one decoded lossily, napi refused
///
/// The first was a bug in one copy. The second is not — they want
/// different answers, because one produces a path to SHOW and the other
/// one to READ. So the structure lives here once (the `file://` prefix,
/// the empty and `localhost` authorities, a drive letter arriving as
/// `/C:/`, a UNC authority, which separator comes out) and the UTF-8
/// policy is stated at each edge instead of copied with the rest.
pub fn file_url_bytes(style: Style, url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("file://")?;
    // The `localhost` authority means the local machine, exactly as the empty
    // one does. Keep the slash that introduces the path.
    let rest = rest
        .strip_prefix("localhost/")
        .map_or(rest, |p| &rest[rest.len() - p.len() - 1..]);
    // `file:///a` (empty authority, the usual spelling) vs `file://host/share`.
    let sep = |mut b: Vec<u8>| {
        if style == Style::Windows {
            for c in &mut b {
                if *c == b'/' {
                    *c = b'\\';
                }
            }
        }
        b
    };
    let bytes = if let Some(local) = rest.strip_prefix('/') {
        let decoded = percent_decode_bytes(local);
        match style {
            // A drive letter arrives as `/C:/a`, and the leading slash is the
            // URL's, not the path's.
            Style::Windows if is_drive_start_bytes(&decoded) => sep(decoded),
            Style::Windows => {
                let mut out = vec![b'\\'];
                out.extend(sep(decoded));
                out
            }
            Style::Posix => {
                let mut out = vec![b'/'];
                out.extend(decoded);
                out
            }
        }
    } else if rest.is_empty() {
        return None;
    } else {
        // An authority. Only Windows can spell it.
        if style == Style::Posix {
            return None;
        }
        let mut out = vec![b'\\', b'\\'];
        out.extend(sep(percent_decode_bytes(rest)));
        out
    };
    Some(bytes)
}

/// Whether `name` begins with a URL scheme.
///
/// A scheme of ONE letter is read as a Windows drive instead (`C:\a`), which
/// is the rule dart's `package:path` and every browser use; without it every
/// Windows path would look like a URL. `data:` has no `//`, so looking for
/// one is not enough.
fn has_scheme(name: &str) -> bool {
    let Some(colon) = name.find(':') else { return false };
    if colon < 2 {
        return false;
    }
    let mut chars = name[..colon].chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Whether `p` starts with a drive letter (`C:` or `C:/`).
fn is_drive_start_bytes(p: &[u8]) -> bool {
    matches!(p, [c, b':', ..] if c.is_ascii_alphabetic()) || matches!(p, [c, b':'] if c.is_ascii_alphabetic())
}

fn is_drive_start(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `%XX` escapes decoded, everything else left alone. A stray `%` that is not
/// followed by two hex digits is a literal `%`, which is what browsers and
/// dart's `Uri.toFilePath` both do.
fn percent_decode(s: &str) -> String {
    String::from_utf8_lossy(&percent_decode_bytes(s)).into_owned()
}

/// [`percent_decode`] without deciding what the bytes mean.
fn percent_decode_bytes(s: &str) -> Vec<u8> {
    if !s.contains('%') {
        return s.as_bytes().to_vec();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b.get(i),
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (Some(b'%'), Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

/// How a stack frame names a file, given whatever the compiler was handed:
/// a path or a `file://` URL, absolute or not.
///
/// The two front ends arrive here with different spellings of the same thing —
/// the binary passes paths, the JS API passes `file://` URLs because its
/// importer bridge resolves relative `@use` against them — and dart shows both
/// as a path relative to the working directory. `cwd` is `None` when the
/// process has no readable one, which for `wasm32-unknown-unknown` is always:
/// there is no `getcwd` to call, so the host has to say.
///
/// Returns `None` unless `name` names a file ABSOLUTELY — a `data:` URL, a
/// custom importer's key, and a name that is already relative all keep
/// whatever rule the caller has for them. A relative key in particular must
/// not be mistaken for a path: a custom importer's `virtual/foo.scss` shows
/// as `foo.scss`, and handing it back whole would be a different frame.
pub fn pretty_name(style: Style, name: &str, cwd: Option<&str>) -> Option<String> {
    let abs = match file_url_path(style, name) {
        Some(p) => p,
        None if has_scheme(name) => return None, // an importer's URL, not a file
        None => name.to_string(),
    };
    if style.root_len(&abs) == 0 {
        return None;
    }
    Some(match cwd {
        Some(cwd) => pretty(style, &abs, cwd),
        None => abs,
    })
}

/// Which platform's rules to read a diagnostic name by.
///
/// [`HOST`] is decided when the binary is COMPILED, and one build runs
/// somewhere it cannot describe: the wasm module is `wasm32-unknown-unknown`,
/// so `HOST` is always `Posix` there — including on Windows node, where the
/// host hands it `C:\work` and `file:///C:/work/a.scss`. Reading those by
/// POSIX rules leaves `/C:/work/a.scss` in the frame, which is neither the
/// path nor what the addon on the same machine prints.
///
/// So the spelling decides, and `HOST` is the answer only when nothing in the
/// data says otherwise. A POSIX working directory never begins with a drive
/// letter or a UNC root, so this cannot change what a native build does.
pub fn style_for(cwd: Option<&str>, name: &str) -> Style {
    let windows_shaped = |s: &str| {
        // An authority that is not the local machine is a UNC share, and only
        // Windows has a spelling for one — so such a URL says which platform
        // it came from even when nothing else does. Without this the no-cwd
        // fallback declined `file://server/share/a.scss` and printed it.
        if let Some(auth) = s.strip_prefix("file://") {
            if !auth.is_empty()
                && !auth.starts_with('/')
                && auth != "localhost"
                && !auth.starts_with("localhost/")
            {
                return true;
            }
        }
        // Decoded first, because `file_url_path` decodes and these two have
        // to agree: `file:///C%3A/work/a.scss` is a drive, and reading it
        // raw makes it a POSIX path called `C%3A`.
        let decoded;
        let s = match s.strip_prefix("file:///") {
            Some(rest) => {
                decoded = percent_decode(rest);
                decoded.as_str()
            }
            None => s,
        };
        // A drive letter or a UNC root. NOT a lone leading backslash: a POSIX
        // file name may contain one, and `process.cwd()` on Windows is always
        // drive-rooted, so nothing is lost by declining the ambiguous case.
        is_drive_start(s) || s.starts_with(r"\\")
    };
    match cwd {
        Some(c) if windows_shaped(c) => Style::Windows,
        Some(_) => HOST,
        None if windows_shaped(name) => Style::Windows,
        None => HOST,
    }
}

