# Disable sass cache
local_disable_cache()

# Write `files` (a named list of relative paths) into a fresh directory and
# return its path.
local_fixture <- function(files, env = parent.frame()) {
  dir <- withr::local_tempdir(.local_envir = env)
  for (name in names(files)) {
    path <- file.path(dir, name)
    dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
    writeLines(files[[name]], path)
  }
  dir
}

# Compile an entry stylesheet that holds `import`, from inside `dir`.
compile_import <- function(dir, import, options = sass_options()) {
  entry <- file.path(dir, "entry.scss")
  writeLines(import, entry)
  sass(sass_file(entry), options)
}

test_that("a file with no extension can be imported", {
  dir <- local_fixture(list("dep" = "a { from: exact; }"))
  expect_match(compile_import(dir, "@import 'dep';"), "from: exact;", fixed = TRUE)
})

test_that("sass_file() imports an extension-less temporary file", {
  # This is what the sass() examples do: tempfile() has no extension.
  tmp <- withr::local_tempfile()
  writeLines("foo { margin: $width * .3; }", tmp)
  css <- sass(list(list(width = "122px"), sass_file(tmp)))
  expect_match(css, "margin: 36.6px;", fixed = TRUE)
})

test_that("an ambiguous import is an error naming the candidates", {
  dir <- local_fixture(list(
    "dep" = "a { from: exact; }",
    "dep.scss" = "a { from: scss; }"
  ))
  err <- expect_error(
    compile_import(dir, "@import 'dep';"),
    "not clear which file to import"
  )
  expect_match(conditionMessage(err), "dep", fixed = TRUE)
  expect_match(conditionMessage(err), "dep.scss", fixed = TRUE)
})

test_that("a partial is a candidate in the same tier as the file itself", {
  dir <- local_fixture(list("_dep.scss" = "a { from: partial; }"))
  expect_match(compile_import(dir, "@import 'dep';"), "from: partial;", fixed = TRUE)

  dir <- local_fixture(list(
    "dep.scss" = "a { from: scss; }",
    "_dep.scss" = "a { from: partial; }"
  ))
  expect_error(compile_import(dir, "@import 'dep';"), "not clear which file to import")
})

test_that("an extension-less partial is a candidate", {
  dir <- local_fixture(list("_dep" = "a { from: partial-exact; }"))
  expect_match(
    compile_import(dir, "@import 'dep';"),
    "from: partial-exact;",
    fixed = TRUE
  )
})

test_that("a .sass candidate is parsed as the indented syntax", {
  dir <- local_fixture(list("dep.sass" = "a\n  from: sass\n"))
  expect_match(compile_import(dir, "@import 'dep';"), "from: sass;", fixed = TRUE)
})

test_that("a .css candidate is inlined as plain CSS", {
  dir <- local_fixture(list("dep.css" = "@media print { a { from: css; } }"))
  css <- compile_import(dir, "@import 'dep';")
  expect_match(css, "@media print", fixed = TRUE)
  expect_match(css, "from: css;", fixed = TRUE)
})

test_that("an explicit .css import stays an import", {
  dir <- local_fixture(list("dep.css" = "a { from: css; }"))
  css <- compile_import(dir, "@import \"dep.css\";")
  expect_match(css, "dep.css", fixed = TRUE)
  expect_false(grepl("from: css;", css, fixed = TRUE))
})

test_that("a file with an unknown extension is imported as written", {
  dir <- local_fixture(list("dep.txt" = "a { from: txt; }"))
  expect_match(compile_import(dir, "@import 'dep.txt';"), "from: txt;", fixed = TRUE)
})

# A file system that ignores case resolves `dep.scss` to `dep.SCSS`, so the
# rule that an upper-case extension is not tried cannot be observed there.
local_case_sensitive <- function(dir) {
  probe <- file.path(dir, "case-probe")
  writeLines("x", probe)
  !file.exists(file.path(dir, "CASE-PROBE"))
}

test_that("an upper-case extension is not tried", {
  dir <- local_fixture(list("dep.SCSS" = "a { from: upper; }"))
  skip_if_not(local_case_sensitive(dir), "the file system is case-insensitive")
  expect_error(compile_import(dir, "@import 'dep';"))
})

test_that("import-only files are ignored, as they were under LibSass", {
  dir <- local_fixture(list(
    "dep.scss" = "a { from: scss; }",
    "dep.import.scss" = "a { from: import-only; }"
  ))
  expect_match(compile_import(dir, "@import 'dep';"), "from: scss;", fixed = TRUE)
})

test_that("index files are a lower tier than a file of the same name", {
  dir <- local_fixture(list("dep/index.scss" = "a { from: index; }"))
  expect_match(compile_import(dir, "@import 'dep';"), "from: index;", fixed = TRUE)

  dir <- local_fixture(list(
    "dep.scss" = "a { from: scss; }",
    "dep/index.scss" = "a { from: index; }"
  ))
  expect_match(compile_import(dir, "@import 'dep';"), "from: scss;", fixed = TRUE)

  dir <- local_fixture(list(
    "dep/index.scss" = "a { from: index; }",
    "dep/_index.scss" = "a { from: _index; }"
  ))
  expect_error(compile_import(dir, "@import 'dep';"), "not clear which file to import")
})

test_that("an extension-less index file is not a candidate", {
  dir <- local_fixture(list("dep/index" = "a { from: index-exact; }"))
  expect_error(compile_import(dir, "@import 'dep';"))
})

test_that("the importing file's directory wins over a load path", {
  dir <- local_fixture(list(
    "dep.scss" = "a { from: containing; }",
    "lp/dep.scss" = "a { from: loadpath; }"
  ))
  css <- compile_import(
    dir,
    "@import 'dep';",
    sass_options(include_path = file.path(dir, "lp"))
  )
  expect_match(css, "from: containing;", fixed = TRUE)
})

test_that("an ambiguity in one base does not shadow an earlier base", {
  dir <- local_fixture(list(
    "dep.scss" = "a { from: containing; }",
    "lp/dep" = "a { from: lp-exact; }"
  ))
  css <- compile_import(
    dir,
    "@import 'dep';",
    sass_options(include_path = file.path(dir, "lp"))
  )
  expect_match(css, "from: containing;", fixed = TRUE)
})

test_that("load paths are searched in order", {
  dir <- local_fixture(list(
    "lp1/dep.scss" = "a { from: lp1; }",
    "lp2/dep.scss" = "a { from: lp2; }"
  ))
  css <- compile_import(
    dir,
    "@import 'dep';",
    sass_options(include_path = file.path(dir, c("lp1", "lp2")))
  )
  expect_match(css, "from: lp1;", fixed = TRUE)
})

test_that("an extension-less file in a load path resolves", {
  dir <- local_fixture(list("lp/dep" = "a { from: lp-exact; }"))
  css <- compile_import(
    dir,
    "@import 'dep';",
    sass_options(include_path = file.path(dir, "lp"))
  )
  expect_match(css, "from: lp-exact;", fixed = TRUE)
})

test_that("relative imports resolve against the importing file", {
  dir <- local_fixture(list(
    "sub/entry.scss" = "@import 'leaf';",
    "sub/leaf" = "a { from: leaf-exact; }"
  ))
  css <- compile_import(dir, "@import 'sub/entry';")
  expect_match(css, "from: leaf-exact;", fixed = TRUE)

  dir <- local_fixture(list(
    "sub/entry.scss" = "@import '../dep';",
    "dep.scss" = "a { from: parent; }"
  ))
  expect_match(compile_import(dir, "@import 'sub/entry';"), "from: parent;", fixed = TRUE)
})

test_that("an absolute path can be imported", {
  dir <- local_fixture(list("dep" = "a { from: abs-exact; }"))
  entry <- file.path(dir, "entry.scss")
  # A backslash is an escape character in a Sass string, so a Windows path
  # written into a stylesheet has to double them; otherwise the compiler sees
  # a mangled path and reports that the stylesheet cannot be found.
  path <- gsub("\\\\", "\\\\\\\\", file.path(dir, "dep"))
  writeLines(sprintf("@import '%s';", path), entry)
  expect_match(sass(sass_file(entry)), "from: abs-exact;", fixed = TRUE)
})

test_that("@use resolves an extension-less file", {
  dir <- local_fixture(list("dep" = "$x: exact;"))
  css <- compile_import(dir, "@use 'dep' as d; a { from: d.$x; }")
  expect_match(css, "from: exact;", fixed = TRUE)
})

test_that("a missing import is an error", {
  dir <- local_fixture(list("other.scss" = "a { from: other; }"))
  expect_error(compile_import(dir, "@import 'dep';"))
})
