# sasso 0.1.1

* Fixed the installation on Windows. R only runs `configure.ucrt` or
  `configure.win` there, so the package now ships both, and the Rust static
  library is built for the GNU target that Rtools links with rather than for
  whatever `rustc` happens to use by default. The Windows link line now also
  names the system libraries that `rustc` reports for the shim, including the
  one that provides `WaitOnAddress()`.

* `configure` reports the `rustc` version before the build starts, which
  `R CMD check` requires.

* The Rust static library is removed once it has been linked, so that
  `R CMD check` no longer reports `abort` as an entry point called by the
  compiled code.

* Fixed the documentation of `sass_version()`, which had lost the backslashes
  of its `\code{}` and `\href{}{}` macros.

# sasso 0.1.0

First release.

* The package exposes the same interface as the `sass` package (`sass()`,
  `sass_options()`, `sass_layer()`, `sass_bundle()`, `sass_file()`,
  `sass_import()`, `sass_partial()`, `output_template()`, the font helpers
  and the file cache), so it can be used in its place.

* The compiler is [sasso](https://github.com/momiji-rs/sasso) 0.22.1, a
  pure-Rust SCSS implementation that targets parity with dart-sass, instead of
  LibSass. The differences this causes are listed in `README.md` and in
  `vignette("sasso")`; the most visible are that `precision` and
  `source_comments` are ignored, and that `output_style` has two effective
  styles.

* Import resolution follows LibSass rather than dart-sass: a path is tried
  exactly as written (so `sass_file()` works on the extension-less files
  `tempfile()` produces), then in its `_partial` form and with `.scss`,
  `.sass` and `.css` appended. Several candidates in one directory are an
  error, a directory's `index` files are only used when nothing matches
  directly, and `*.import.scss` files are ignored.

* Output formatting follows dart-sass rather than LibSass: blank lines between
  rules reflect the grouping of the source, so rules produced by unnesting are
  not separated by a blank line. Compiled CSS is otherwise formatted as before,
  including the trailing newline.

* Computed colours serialize as `rgb()` with percentages, as dart-sass does,
  where LibSass printed a colour name when one existed. A plain-CSS
  `@import "x.css"` is passed through with its quotes instead of being
  rewritten to `@import url(x.css)`.

* Compile errors carry a source excerpt and a line:column frame, in dart-sass
  wording, instead of LibSass' message format. `@warn` and `@debug` still go to
  stderr.

* New: `sass_version()` reports the compiler version.

* New: `options(sasso.deprecation_warnings = TRUE)` surfaces the compiler's
  deprecation warnings (for example for `@import`) as R warnings. They are
  silent by default, as they were under LibSass.

* New: `options(sasso.warn_unsupported = FALSE)` silences the warning raised
  when a LibSass option the backend cannot honour is set to a non-default value.

* The compilation cache lives in `tools::R_user_dir("sasso", "cache")` rather
  than the `sass` directory, so cached CSS from the LibSass compiler is never
  reused.
