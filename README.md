# sasso

An R package that compiles [Sass](https://sass-lang.com/) to CSS, with the same
interface as the [sass](https://github.com/rstudio/sass) package but a different
compiler behind it: [sasso](https://github.com/momiji-rs/sasso), a pure-Rust
SCSS implementation that targets byte-for-byte parity with dart-sass.

The R API is unchanged (`sass()`, `sass_options()`, `sass_layer()`,
`sass_bundle()`, `sass_file()`, the font helpers and the file cache all behave
as they did), so switching backends is a matter of loading `sasso` instead of
`sass`.

> **Notice.** The R API is the one defined by the
> [sass](https://github.com/rstudio/sass) package, and the library that compiles
> the stylesheets is the [sasso](https://github.com/momiji-rs/sasso) Rust
> library. This package bundles that library; it does not include LibSass.

## Installation

The package builds a small Rust shim, so a Rust toolchain (1.74 or newer) must
be available when it is installed:

```{r}
# install.packages("remotes")
remotes::install_github("trueopenseat/sasso")
```

The Rust dependencies are vendored inside the package, so the install needs no
network access beyond fetching the package itself.

The Rust library is linked with its debug information stripped, which roughly
halves the installed size. Set `SASSO_STRIP_LDFLAGS` in the environment to
override the linker flag (an empty value keeps the debug information).

## Usage

```{r}
library(sasso)

# Raw Sass input
sass("foo { margin: 122px * .3; }")

# Named variables
sass(list(
  list(width = "122px"),
  "foo { margin: $width * .3; }"
))

# A file, with layers and bundles
sass(sass_layer(
  defaults = list(color = "blue !default"),
  rules = "body { color: $color; }"
))
```

## What differs from the sass package

The interface is the same; the compiler is not, so some output and some
options behave differently. The differences that matter in practice:

| Topic | `sass` (LibSass) | `sasso` |
| --- | --- | --- |
| `precision` | Number of decimal places in output | Accepted and ignored; numbers print at full precision, as dart-sass does |
| `source_comments` | Annotates the output with source comments | Accepted and ignored |
| `output_style` | `nested`, `expanded`, `compact`, `compressed` | Two styles exist: `nested` renders as `expanded`, `compact` as `compressed` |
| `indent`, `linefeed` | Compiler options | Emulated by rewriting the emitted CSS; `indent` is ignored when a source map is requested |
| Deprecation warnings | None | Not shown by default; `options(sasso.deprecation_warnings = TRUE)` turns them into R warnings |
| Module system | `@import` only | `@import`, `@use` and `@forward` |
| Error messages | LibSass wording, with a source excerpt | dart-sass wording, with a source excerpt and a line:column frame, e.g. `Error: Undefined variable.` |
| Built-in functions | The LibSass set | The dart-sass set |
| Blank lines between rules | One blank line between every top-level rule | Blank lines follow the source grouping, as dart-sass does: rules produced by unnesting are not separated |
| Computed colours | Printed as a colour name where one exists (`purple`) | Printed as `rgb()` with percentages, as dart-sass does |
| `@import "x.css"` | Rewritten to `@import url(x.css)` | Passed through with its quotes |
| Cache directory | `tools::R_user_dir("sass", "cache")` | `tools::R_user_dir("sasso", "cache")`, so the two packages never serve each other's cached CSS |

Import resolution is deliberately not a difference: imports resolve the way
LibSass resolved them, not the way dart-sass does. A path is tried exactly as
written as well as with `.scss`, `.sass` and `.css` appended and in its
`_partial` form, several candidates in one directory are an error, a
directory's `index` files are only used when nothing matches directly, and
`*.import.scss` files are ignored. That is what lets `sass_file()` import an
extension-less `tempfile()`.

Setting an option the backend cannot honour to something other than its default
raises a warning once per session; `options(sasso.warn_unsupported = FALSE)`
silences that.

Two additions: `sass_version()` reports the compiler version, and the
`sasso.deprecation_warnings` option above.

## Development

```sh
# Re-vendor the Rust dependencies after changing src/rust/Cargo.toml
tools/vendor-rust.sh

# Build and test
R CMD INSTALL .
Rscript -e 'testthat::test_local()'
```

`src/rust/README.md` documents the shim and the vendored tree.

## License

MIT, like the `sass` package this is derived from. The bundled compiler is
`sasso`, MIT OR Apache-2.0; its license files are kept in `src/rust/vendor/`.
