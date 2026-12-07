# Disable sass cache
local_disable_cache()

test_that("variables work", {
  css <- sass(sass_file("test-variables.scss"))
  expect_match(css, "font: 100% Helvetica, sans-serif;", fixed = TRUE)
  expect_match(css, "color: #333;", fixed = TRUE)
})
