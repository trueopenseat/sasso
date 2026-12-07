# The Rust shim

`src/rust` is a small crate (`sasso-r`) that exposes the
[sasso](https://github.com/momiji-rs/sasso) compiler through a C ABI, which
`src/compile.c` calls from R. It owns everything that needs to know about Sass:

* mapping LibSass' option vocabulary onto sasso's (`output_style` 0-3 onto the
  two styles sasso has, `indented_syntax` onto the input syntax, `include_path`
  onto load paths);
* resolving imports the way LibSass did, through the importer in
  `src/importer.rs` rather than sasso's own `FsImporter` (see below);
* source maps: writing `source_map_file`, embedding it as a data URI, adding
  `sourceRoot`, including `sourcesContent`, and the `sourceMappingURL`
  comment;
* emulating the two LibSass output options sasso has no equivalent for,
  `indent` and `linefeed`, by rewriting the emitted CSS;
* capturing deprecation warnings instead of printing them, and appending the
  trailing newline LibSass always emitted.

Every entry point wraps its body in `catch_unwind`, and the crate is built with
`panic = "unwind"`, because a Rust panic must never unwind into R.

## Import resolution

sasso's `FsImporter` follows dart-sass: an import path is only ever looked up
with an extension appended or as a directory index, and import-only
`*.import.scss` files take precedence. The R package replaces one that used
LibSass, so `src/importer.rs` implements LibSass' rules instead:

* the path is tried exactly as written, which is what makes `sass_file()` work
  on the extension-less files `tempfile()` produces;
* its `_partial` form and both forms with `.scss`, `.sass` and `.css`
  appended are candidates in the same tier, and more than one match in a
  directory is the same "It's not clear which file to import" error LibSass
  raised;
* a directory's `index`/`_index` files are a lower tier, used only when
  nothing matches directly;
* `*.import.scss` files are ignored;
* bases are tried in order: the importing stylesheet's directory, then the load
  paths.

Canonical URLs are the absolute, lexically normalized paths `FsImporter` uses,
so module dedup, source-map names and relative imports inside imported files
behave as before.

## Vendored dependencies

`vendor/` holds the crates.io releases of `sasso` and `sasso-core` (both
0.22.1), so that installing the package needs no network access. They are used
as **path dependencies** (`sasso = { path = "vendor/sasso" }` in `Cargo.toml`),
not through cargo's source replacement: a path dependency needs neither a
registry index nor a `.cargo/config.toml`, and it keeps the
`.cargo-checksum.json` files that R CMD check reports as hidden files out of
the package.

`tools/vendor-rust.sh` downloads both crates, verifies each against the SHA-256
the crates.io index publishes, unpacks them, and trims what a library build
does not use:

* The integration tests, examples, benchmarks, changelog and CLI entry point
  are removed. The published manifest declares those targets and cargo refuses
  to load a manifest whose declared target files are missing, so the manifest
  is reduced to the package, the library, its one dependency and its lint
  table.
* The unit tests inside `src/` are removed as well: every item gated on
  `test` (including `cfg(all(test, ...))`) is deleted, since no library build
  compiles it.
* `sasso`'s `src/watch.rs` and `src/localtime/` go with the CLI: its library
  is a re-export of `sasso-core` and nothing else names them.
* The features are kept but emptied. The published crate's `cli-clock` and
  `macro` features pull in the optional `chrono` and `sasso-macros` crates,
  which are not vendored and could not be resolved offline; the crate's own
  `cfg(feature = ...)` checks still expect the features to exist.
* Dot-files and dot-directories are removed, because R CMD check reports them.
* One upstream comment that used a non-English example is rewritten in English,
  and the script fails if any non-English text is left in the tree.

The trimmed tree is 2.7 MB, which keeps the package tarball under CRAN's 5 MB
limit; the untrimmed crates are 5.9 MB.

The crates are MIT OR Apache-2.0; their `LICENSE-MIT` and `LICENSE-APACHE`
files are kept in place.

## Linking

`src/Makevars.in` links the static library into the R shared object with
`-Wl,--strip-debug` (`-Wl,-S` on macOS, nothing on Windows), because the Rust
static library carries debug information that is of no use to R and roughly
doubles the size of the installed object. The symbol table is kept, so
`R CMD check` can still inspect the compiled code. Set `SASSO_STRIP_LDFLAGS`
in the environment to override it; an empty value keeps the debug information.

## Upgrading sasso

1. Change `SASSO_VERSION` in `tools/vendor-rust.sh` and run it from the
   package root.
2. Regenerate the lockfile: `cd src/rust && cargo generate-lockfile --offline`.
   A path dependency has no checksum, so `Cargo.lock` records versions only.
3. Rebuild and run the tests.
