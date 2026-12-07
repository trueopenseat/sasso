# Disable sass cache
local_disable_cache()

test_that("indent width works", {
  scss <- "foo { margin: 122px * .3; }"
  css_default <- sass(scss)

  width <- 4
  css_width <- sass(scss, options = sass_options(indent_width = width))
  expect_equal(
    nchar(css_default) + width - 2,
    nchar(css_width)
  )
})

test_that("indent as tabs works", {
  scss <- "foo { margin: 122px * .3; }"
  css <- sass(scss, options = sass_options(indent_width = 1, indent_type = "tab"))
  expect_equal(
    strsplit(css, "")[[1]][7],
    "\t"
  )
})

test_that("linefeed works", {
  scss <- "foo { margin: 122px * .3; }"
  css_lf <- sass(scss)

  expect_equal(
    strsplit(css_lf, "")[[1]][6],
    "\n"
  )

  css_cr <- sass(scss, options = sass_options(linefeed = "cr"))

  expect_equal(
    strsplit(css_cr, "")[[1]][6],
    "\r"
  )

  css_crlf <- sass(scss, options = sass_options(linefeed = "crlf"))

  expect_equal(
    paste0(strsplit(css_crlf, "")[[1]][6:7], collapse = ""),
    "\r\n"
  )

  css_lfcr <- sass(scss, options = sass_options(linefeed = "lfcr"))

  expect_equal(
    paste0(strsplit(css_lfcr, "")[[1]][6:7], collapse = ""),
    "\n\r"
  )
})

test_that("precision is accepted but ignored", {
  reset_unsupported_warnings()
  scss <- "foo { margin: 1px * 0.1234567891; }"

  # The default (precision = 5) says nothing and prints full precision, as
  # dart-sass does.
  expect_silent(css <- sass(scss))
  expect_equal(as.character(css), "foo {\n  margin: 0.1234567891px;\n}\n")

  expect_warning(
    css <- sass(scss, options = sass_options(precision = 0)),
    "precision is ignored"
  )
  expect_equal(as.character(css), "foo {\n  margin: 0.1234567891px;\n}\n")
})

test_that("source_comments is accepted but ignored", {
  reset_unsupported_warnings()
  input <- sass_file("test-compile.scss")

  expect_silent(css <- sass(input))
  expect_warning(
    css_comments <- sass(input, sass_options(source_comments = TRUE)),
    "source_comments is ignored"
  )
  expect_equal(css, css_comments)
})

test_that("nested and compact output styles map onto the two sasso styles", {
  reset_unsupported_warnings()
  scss <- "foo { margin: 0; }"

  expect_warning(
    nested <- sass(scss, options = sass_options(output_style = "nested")),
    "nested"
  )
  expect_equal(nested, sass(scss, options = sass_options(output_style = "expanded")))

  expect_warning(
    compact <- sass(scss, options = sass_options(output_style = "compact")),
    "compact"
  )
  expect_equal(compact, sass(scss, options = sass_options(output_style = "compressed")))
})

test_that("unsupported options warn once per session", {
  reset_unsupported_warnings()
  opts <- sass_options(precision = 3)

  expect_warning(sass("a { b: c; }", options = opts), "precision is ignored")
  expect_warning(sass("a { b: c; }", options = opts), NA)

  # ... and can be silenced entirely.
  reset_unsupported_warnings()
  withr::local_options(sasso.warn_unsupported = FALSE)
  expect_warning(sass("a { b: c; }", options = opts), NA)
})
