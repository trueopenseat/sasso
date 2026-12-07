# Disable sass cache
local_disable_cache()

# A minimal base64 decoder, so the embedded source map can be inspected
# without adding a dependency.
base64_decode <- function(x) {
  alphabet <- c(LETTERS, letters, 0:9, "+", "/")
  x <- gsub("[^A-Za-z0-9+/]", "", x)
  bits <- as.integer(match(strsplit(x, "")[[1]], alphabet) - 1L)
  bits <- as.integer(vapply(bits, function(b) as.integer(intToBits(b))[6:1], integer(6)))
  bytes <- as.integer(vapply(
    seq(1, length(bits) - 5, by = 8),
    function(i) sum(bits[i:(i + 7)] * c(128L, 64L, 32L, 16L, 8L, 4L, 2L, 1L)),
    integer(1)
  ))
  rawToChar(as.raw(bytes))
}

test_that("sass_version() reports the compiler version", {
  expect_match(sass_version(), "^[0-9]+\\.[0-9]+\\.[0-9]+$")
})

test_that("output ends with a newline, as LibSass did", {
  expect_identical(as.character(sass("a { b: c; }")), "a {\n  b: c;\n}\n")
})

test_that("compile_file() compiles a file and its relative imports", {
  css <- compile_file("test-import.scss", sass_options())
  expect_match(css, "font: 100% Helvetica, sans-serif;", fixed = TRUE)
  expect_match(css, "margin: 0;", fixed = TRUE)
})

test_that("a source map file is written and referenced", {
  map_file <- withr::local_tempfile(fileext = ".map")
  css <- sass(
    "a { b: c; }",
    options = sass_options(source_map_file = map_file)
  )

  expect_true(file.exists(map_file))
  expect_match(css, "/*# sourceMappingURL=", fixed = TRUE)

  json <- read_utf8(map_file)
  expect_match(json, '"version":3', fixed = TRUE)
  expect_match(json, '"mappings":', fixed = TRUE)
  expect_false(grepl("sourcesContent", json, fixed = TRUE))
})

test_that("source_map_contents embeds the sources", {
  map_file <- withr::local_tempfile(fileext = ".map")
  sass(
    "a { b: c; }",
    options = sass_options(source_map_file = map_file, source_map_contents = TRUE)
  )

  json <- read_utf8(map_file)
  expect_match(json, '"sourcesContent":', fixed = TRUE)
  expect_match(json, "a { b: c; }", fixed = TRUE)
})

test_that("source_map_root is recorded", {
  map_file <- withr::local_tempfile(fileext = ".map")
  sass(
    "a { b: c; }",
    options = sass_options(source_map_file = map_file, source_map_root = "https://example.com/")
  )

  expect_match(read_utf8(map_file), '"sourceRoot":"https://example.com/"', fixed = TRUE)
})

test_that("omit_source_map_url leaves the comment out", {
  map_file <- withr::local_tempfile(fileext = ".map")
  css <- sass(
    "a { b: c; }",
    options = sass_options(source_map_file = map_file, omit_source_map_url = TRUE)
  )

  expect_true(file.exists(map_file))
  expect_false(grepl("sourceMappingURL", css, fixed = TRUE))
})

test_that("source_map_embed inlines the map as a data URI", {
  css <- sass("a { b: c; }", options = sass_options(source_map_embed = TRUE))

  expect_match(css, "sourceMappingURL=data:application/json;base64,", fixed = TRUE)
  payload <- sub(".*base64,([A-Za-z0-9+/=]+) \\*/.*", "\\1", css)
  json <- base64_decode(payload)
  expect_match(json, '"version":3', fixed = TRUE)
  expect_match(json, '"mappings":', fixed = TRUE)
})

test_that("indent is ignored when a source map is requested", {
  reset_unsupported_warnings()
  map_file <- withr::local_tempfile(fileext = ".map")

  expect_warning(
    css <- sass(
      "a { b: c; }",
      options = sass_options(source_map_file = map_file, indent_width = 4)
    ),
    "indent is ignored"
  )
  expect_match(css, "a {\n  b: c;\n}", fixed = TRUE)
})

test_that("deprecation warnings are silent unless asked for", {
  input <- sass_file("test-import.scss")

  expect_silent(css <- sass(input))
  expect_match(css, "Helvetica", fixed = TRUE)

  # The entry and the file it imports both use @import, so more than one
  # warning arrives; collect them all rather than letting the rest escape.
  withr::local_options(sasso.deprecation_warnings = TRUE)
  msgs <- character()
  withCallingHandlers(
    sass(input),
    warning = function(w) {
      msgs <<- c(msgs, conditionMessage(w))
      invokeRestart("muffleWarning")
    }
  )
  expect_true(length(msgs) > 0)
  expect_true(all(grepl("import", msgs)))
})

test_that("computed colours serialize as dart-sass does", {
  # LibSass printed a colour name where dart-sass prints rgb(); this pins the
  # sasso behaviour so a backend change is noticed.
  css <- as.character(sass("a { b: mix(#f00, #00f); }"))
  expect_match(css, "rgb(50%, 0%, 50%)", fixed = TRUE)
})

test_that("a plain CSS @import keeps its quotes", {
  # LibSass rewrote @import "foo.css" as @import url(foo.css).
  css <- as.character(sass("@import \"foo.css\"; a { b: c; }"))
  expect_match(css, "@import \"foo.css\";", fixed = TRUE)
})
