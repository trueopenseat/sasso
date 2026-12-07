#' @useDynLib sasso, .registration = TRUE
NULL

compile_file <- function(file, opts, collect = FALSE) {
  .Call(C_compile_file, file, opts, collect)
}

# Compile a single Sass string. `collect` returns the compiler's deprecation
# warnings alongside the CSS instead of discarding them; it defaults to the
# `sasso.deprecation_warnings` option so that a caller who wants them does not
# have to thread the flag through `sass()`.
compile_data <- function(data, opts, collect = isTRUE(getOption("sasso.deprecation_warnings", FALSE))) {
  if (!isTRUE(collect)) {
    return(.Call(C_compile_data, data, opts, FALSE))
  }
  res <- .Call(C_compile_data, data, opts, TRUE)
  for (warning_msg in res$warnings) {
    warning(warning_msg, call. = FALSE)
  }
  res$css
}

.onUnload <- function(libpath) {
  library.dynam.unload("sasso", libpath)
}
