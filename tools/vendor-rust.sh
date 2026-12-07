#!/usr/bin/env bash
# Re-vendor the Rust dependencies of the sasso R package.
#
# Run from the package root after changing SASSO_VERSION below:
#
#   tools/vendor-rust.sh
#
# The crates are fetched from crates.io, verified against the checksum the
# registry index publishes, unpacked into src/rust/vendor, and trimmed to what
# a library build needs. The trim is what keeps the package tarball small: the
# published crates ship their test suites, a CLI and a changelog, none of
# which take part in building libsasso_r.a.
#
# The crates are used as PATH dependencies, not through cargo's source
# replacement: that keeps .cargo-checksum.json files (which R CMD check flags
# as hidden files) out of the package, and means the build needs neither a
# registry index nor network access.
#
# The trimming is documented for CRAN in src/rust/README.md.
set -euo pipefail

SASSO_VERSION=0.22.1

cd "$(dirname "$0")/.."
rust_dir="src/rust"
vendor="$rust_dir/vendor"
tmp="$rust_dir/.vendor-tmp"

rm -rf "$vendor" "$tmp"
mkdir -p "$vendor" "$tmp"

fetch_crate() {
  local crate="$1" prefix
  # The sparse index path for a name of four or more characters.
  prefix="${crate:0:2}/${crate:2:2}"
  local url="https://static.crates.io/crates/$crate/$crate-$SASSO_VERSION.crate"
  local index="https://index.crates.io/$prefix/$crate"

  curl -sSfL --retry 3 -o "$tmp/$crate.crate" "$url"

  # The index lists one JSON object per version; take the checksum of ours.
  local expected
  expected="$(curl -sSfL --retry 3 "$index" |
    python3 -c '
import json, sys
want = sys.argv[1]
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    entry = json.loads(line)
    if entry.get("vers") == want:
        print(entry["cksum"])
        break
else:
    sys.exit("version " + want + " not found in the index")
' "$SASSO_VERSION")"

  local actual
  actual="$(sha256sum "$tmp/$crate.crate" | cut -d' ' -f1)"
  if [ "$actual" != "$expected" ]; then
    echo "vendor-rust: checksum mismatch for $crate $SASSO_VERSION" >&2
    echo "  expected $expected" >&2
    echo "  actual   $actual" >&2
    exit 1
  fi

  mkdir -p "$vendor/$crate"
  tar -xzf "$tmp/$crate.crate" -C "$vendor/$crate" --strip-components=1
  echo "vendor-rust: fetched $crate $SASSO_VERSION (sha256 $actual)"
}

fetch_crate sasso
fetch_crate sasso-core

python3 - "$vendor" <<'PY'
import os
import re
import sys

vendor = sys.argv[1]

# Files and directories that never take part in building the static library.
DROP_PATHS = [
    "tests",
    "examples",
    "benches",
    "CHANGELOG.md",
    "CODE_OF_CONDUCT.md",
    "rustfmt.toml",
    "Cargo.lock",
    "Cargo.toml.orig",
    ".cargo_vcs_info.json",
    ".cargo-checksum.json",
]

# Modules only the CLI ever referenced. The published sasso crate's library is
# a re-export of sasso-core (src/lib.rs), and its CLI entry point is dropped
# with the manifest below, so nothing is left that can name these files.
DROP_SASSO_PATHS = [
    os.path.join("src", "main.rs"),
    os.path.join("src", "watch.rs"),
    os.path.join("src", "localtime"),
]

# The published manifest declares a CLI binary, two examples and seventeen
# integration tests, plus dev- and optional dependencies that a library
# consumer never activates. Cargo refuses to load a manifest whose declared
# target files are missing, and an optional registry dependency that is not
# vendored cannot be resolved offline, so the manifest is reduced to the
# library, its dependency and its lint table.
KEEP_MANIFEST_SECTIONS = {
    "package",
    "lib",
    "features",
    "dependencies.sasso-core",
    "lints.clippy.all",
    "lints.rust",
    "lints.rust.rust_2018_idioms",
}

# Comments that upstream wrote with a non-English example. Rewritten in English
# rather than left in the tree; the code they document is untouched.
COMMENT_REWRITES = [
    (
        os.path.join("sasso-core", "src", "eval", "mod.rs"),
        "on `.\u65e5\u672c\u8a9e\u30c6\u30b9\u30c8, .a > + .b` \u2014 one column per",
        "on a selector whose leading class name is made of multi-byte characters \u2014 one column per",
    ),
]

# Any CJK text left in the vendored tree after the trim.
NON_ENGLISH = re.compile(
    "[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uac00-\ud7af]"
)

# Keywords that may start the item a cfg attribute gates. Anything else (a
# struct field, a match arm, a statement) is not handled here, and the script
# stops rather than guessing.
ITEM_KEYWORDS = {
    "mod", "fn", "impl", "struct", "enum", "trait", "union", "use", "static",
    "const", "type", "macro_rules", "async", "unsafe", "extern", "pub",
}


def rewrite_features(block):
    """Keep the crate's features but drop the optional dependencies behind
    them, which are not vendored: a feature that names a `dep:` entry cargo
    cannot resolve offline, while the crate's own `cfg(feature = ...)` checks
    still expect the feature to exist."""
    lines = []
    for number, line in enumerate(block.split("\n")):
        if number == 0:
            lines.append(line)
            lines.append("# The optional dependencies behind these features are not vendored,")
            lines.append("# so the features are kept without them (see tools/vendor-rust.sh).")
            continue
        entry = re.match(r"^(\s*)([A-Za-z0-9_-]+)\s*=\s*\[(.*)\]\s*$", line)
        if not entry:
            lines.append(line)
            continue
        indent, name, items = entry.groups()
        kept = []
        for item in items.split(","):
            bare = item.strip().strip('"')
            if bare and not bare.startswith("dep:"):
                kept.append('"%s"' % bare)
        lines.append("%s%s = [%s]" % (indent, name, ", ".join(kept)))
    return "\n".join(lines)


def drop_hidden(root):
    """Remove dot-files and dot-directories: R CMD check reports them as
    hidden files that should not be in a package."""
    for dirpath, dirnames, filenames in os.walk(root, topdown=False):
        for fn in filenames:
            if fn.startswith("."):
                os.remove(os.path.join(dirpath, fn))
        for dn in dirnames:
            if dn.startswith("."):
                drop(dirpath, dn)


def trim_manifest(path, sasso_core_path=None):
    text = open(path, encoding="utf-8").read()
    # Drop the auto-generated banner: it describes a manifest that no longer
    # matches this file.
    text = re.sub(r"^# THIS FILE IS AUTOMATICALLY GENERATED BY CARGO\n(#.*\n)*\n", "", text)
    blocks = re.split(r"\n(?=\[)", "\n" + text)
    kept = []
    for block in blocks:
        block = block.strip("\n")
        if not block:
            continue
        header = block.split("\n", 1)[0].strip()
        name = header.strip("[]")
        if name not in KEEP_MANIFEST_SECTIONS:
            continue
        if name == "dependencies.sasso-core" and sasso_core_path is not None:
            block = '[dependencies.sasso-core]\npath = "%s"' % sasso_core_path
        if name == "features":
            block = rewrite_features(block)
        kept.append(block)
    open(path, "w", encoding="utf-8").write("\n\n".join(kept) + "\n")


def drop(root, rel):
    target = os.path.join(root, rel)
    if os.path.isdir(target):
        for dirpath, _dirnames, filenames in os.walk(target, topdown=False):
            for fn in filenames:
                os.remove(os.path.join(dirpath, fn))
            os.rmdir(dirpath)
    elif os.path.exists(target):
        os.remove(target)


def skip_noncode(text, i):
    """If a comment, string or character literal starts at text[i], return the
    index just past it; otherwise None."""
    n = len(text)
    c = text[i]
    if c == "/" and i + 1 < n:
        if text[i + 1] == "/":
            j = text.find("\n", i)
            return n if j < 0 else j
        if text[i + 1] == "*":
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            return j
    if c == '"':
        j = i + 1
        while j < n:
            if text[j] == "\\":
                j += 2
            elif text[j] == '"':
                return j + 1
            else:
                j += 1
        return n
    if c in "rbc" and i + 1 < n:
        prev = text[i - 1] if i else ""
        if not (prev.isalnum() or prev == "_"):
            j = i + 1 if c in "bc" else i
            if j < n and text[j] == "r":
                j += 1
                hashes = 0
                while j < n and text[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and text[j] == '"':
                    terminator = '"' + "#" * hashes
                    k = text.find(terminator, j + 1)
                    return n if k < 0 else k + len(terminator)
    if c == "'":
        # A character literal, as opposed to a lifetime.
        if i + 1 < n and text[i + 1] == "\\":
            j = i + 2
            while j < n:
                if text[j] == "\\":
                    j += 2
                elif text[j] == "'":
                    return j + 1
                else:
                    j += 1
            return n
        if i + 2 < n and text[i + 2] == "'":
            return i + 3
    return None


def noncode_spans(text):
    spans = []
    i, n = 0, len(text)
    while i < n:
        j = skip_noncode(text, i)
        if j is None:
            i += 1
        else:
            spans.append((i, j))
            i = j
    return spans


def in_noncode(pos, spans):
    for start, end in spans:
        if start <= pos < end:
            return True
        if start > pos:
            break
    return False


def gates_on_test(inner):
    """Whether a cfg predicate is only compiled under `test`. `not(test)`
    keeps an item in every build, so it is not a test gate."""
    without_negations = re.sub(r"not\([^()]*\)", "", inner)
    return re.search(r"\btest\b", without_negations) is not None


def item_end(text, pos):
    """Return (end, None) just past the item that starts at or after pos, or
    (None, reason) when the item is not one this script knows how to remove."""
    n = len(text)
    i = pos
    # Skip further attributes and whitespace in front of the item.
    while i < n:
        j = skip_noncode(text, i)
        if j is not None:
            i = j
            continue
        if text[i].isspace():
            i += 1
            continue
        if text.startswith("#[", i):
            depth, k = 0, i + 1
            while k < n:
                jj = skip_noncode(text, k)
                if jj is not None:
                    k = jj
                    continue
                if text[k] == "[":
                    depth += 1
                elif text[k] == "]":
                    depth -= 1
                    if depth == 0:
                        k += 1
                        break
                k += 1
            i = k
            continue
        break
    keyword = re.match(r"[A-Za-z_][A-Za-z0-9_]*", text[i:])
    if not keyword or keyword.group(0) not in ITEM_KEYWORDS:
        shown = text[i:i + 40].splitlines()[0] if i < n else "<end of file>"
        return None, "unrecognised item start: " + shown
    # The item ends at the first `;` or brace-delimited body at the top level
    # of the signature; brackets and parentheses are tracked so that `[u8; 4]`
    # and `FnMut(&Path)` do not terminate it early.
    paren = 0
    while i < n:
        j = skip_noncode(text, i)
        if j is not None:
            i = j
            continue
        c = text[i]
        if c in "([":
            paren += 1
        elif c in ")]":
            paren -= 1
        elif c == ";" and paren == 0:
            return i + 1, None
        elif c == "{" and paren == 0:
            depth = 0
            while i < n:
                jj = skip_noncode(text, i)
                if jj is not None:
                    i = jj
                    continue
                if text[i] == "{":
                    depth += 1
                elif text[i] == "}":
                    depth -= 1
                    if depth == 0:
                        i += 1
                        break
                i += 1
            k = i
            while k < n and text[k] in " \t":
                k += 1
            if k < n and text[k] == ";":
                i = k + 1
            return i, None
        i += 1
    return None, "unterminated item"


def pull_up(text, start, floor):
    """Take the doc comments and attributes stacked above an item with it: an
    orphan left in front of the next item, or of a closing brace, is at best
    misleading and at worst a syntax error."""
    while start > floor:
        if text[start - 1] != "\n":
            return start
        previous_start = text.rfind("\n", 0, start - 1) + 1
        line = text[previous_start:start - 1].strip()
        if line.startswith("///") or (line.startswith("#[") and line.endswith("]")):
            start = previous_start
            continue
        return start
    return start


CFG = re.compile(r"#\[cfg\((?P<inner>[^\]]*?)\)\]", re.DOTALL)


def strip_test_items(text, path):
    """Remove every item gated on `test`, which no library build compiles."""
    spans = noncode_spans(text)
    ranges = []
    last_end = 0
    for match in CFG.finditer(text):
        if not gates_on_test(match.group("inner")):
            continue
        if in_noncode(match.start(), spans):
            continue
        if match.start() < last_end:
            # Nested inside an item that is already going away.
            continue
        end, reason = item_end(text, match.end())
        if reason:
            raise SystemExit(
                "vendor-rust: %s: cannot strip %s: %s"
                % (path, match.group(0), reason)
            )
        start = match.start()
        line_start = text.rfind("\n", 0, start) + 1
        if text[line_start:start].strip() == "":
            start = line_start
        start = pull_up(text, start, last_end)
        while end < len(text) and text[end] in " \t":
            end += 1
        if end < len(text) and text[end] == "\n":
            end += 1
        ranges.append((start, end))
        last_end = end
    for start, end in reversed(ranges):
        text = text[:start] + text[end:]
    return text, len(ranges)


def check_english(path, text):
    for number, line in enumerate(text.splitlines(), 1):
        if NON_ENGLISH.search(line):
            raise SystemExit(
                "vendor-rust: %s:%d still contains non-English text: %s"
                % (path, number, line.strip()[:80])
            )


stripped = 0
for crate in ("sasso", "sasso-core"):
    root = os.path.join(vendor, crate)
    if crate == "sasso":
        trim_manifest(os.path.join(root, "Cargo.toml"), sasso_core_path="../sasso-core")
        for rel in DROP_SASSO_PATHS:
            drop(root, rel)
    else:
        trim_manifest(os.path.join(root, "Cargo.toml"))
    for rel in DROP_PATHS:
        drop(root, rel)
    drop_hidden(root)

    for dirpath, _dirnames, filenames in os.walk(root):
        for fn in sorted(filenames):
            path = os.path.join(dirpath, fn)
            rel = os.path.relpath(path, vendor)
            if fn.endswith(".rs"):
                text = open(path, encoding="utf-8").read()
                text, removed = strip_test_items(text, rel)
                stripped += removed
                for target, old, new in COMMENT_REWRITES:
                    if rel == target:
                        if old not in text:
                            raise SystemExit(
                                "vendor-rust: %s: the comment to rewrite was not found" % rel
                            )
                        text = text.replace(old, new)
                open(path, "w", encoding="utf-8").write(text)
                check_english(rel, text)
            elif fn.endswith((".toml", ".md")):
                check_english(rel, open(path, encoding="utf-8").read())

    remaining = sum(len(files) for _d, _s, files in os.walk(root))
    print(f"{crate}: {remaining} files kept")

print(f"stripped {stripped} test-only items")
PY

rm -rf "$tmp"
du -sh "$vendor"
echo "vendor-rust: done. src/rust/Cargo.toml depends on vendor/sasso by path."
