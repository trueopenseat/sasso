# Backend-specific helpers: the compiler version, and the bookkeeping for the
# LibSass options the sasso backend cannot honour.

# Warnings already raised this session, keyed by their text, so that a package
# compiling in a loop is told once rather than on every call.
.warned <- new.env(parent = emptyenv())

#' Report the version of the Sass compiler
#'
#' Returns the version of the href{https://github.com/momiji-rs/sasso}{sasso}
#' compiler that this package was built against. Include it in bug reports.
#'
#' @return A character string, e.g. code{"0.22.1"}.
#' @export
#' @examples
#' sass_version()
sass_version <- function() {
  .Call(C_sasso_version)
}

# The LibSass options the sasso backend cannot honour exactly. Returns one
# message per option that is set to something other than its default, and
# character(0) when there is nothing to say.
unsupported_option_messages <- function(options) {
  msgs <- character()

  # Only values this function can interpret are reported. An option of the
  # wrong type is the C layer's error to raise ("Invalid type for precision
  # option. Expected integer."), and warning about it here would be noise.
  style <- options$output_style
  if (is.numeric(style) && isTRUE(style == 0)) {
    msgs <- c(msgs, paste0(
      'output_style = "nested" is rendered as "expanded"; the sasso backend ',
      "implements only the expanded and compressed styles."
    ))
  }
  if (is.numeric(style) && isTRUE(style == 2)) {
    msgs <- c(msgs, paste0(
      'output_style = "compact" is rendered as "compressed"; the sasso backend ',
      "implements only the expanded and compressed styles."
    ))
  }
  if (is.numeric(options$precision) && !identical(options$precision, 5)) {
    msgs <- c(msgs, paste0(
      "precision is ignored; the sasso backend follows dart-sass, which prints ",
      "numbers at full precision."
    ))
  }
  if (isTRUE(options$source_comments)) {
    msgs <- c(msgs, "source_comments is ignored; the sasso backend does not annotate its output.")
  }
  # Indentation is emulated by re-indenting the emitted CSS, which would move
  # declarations sideways and invalidate a source map's columns.
  source_map <- (is.character(options$source_map_file) && nzchar(options$source_map_file)) ||
    isTRUE(options$source_map_embed)
  if (source_map && is.character(options$indent) && !identical(options$indent, "  ")) {
    msgs <- c(msgs, "indent is ignored when a source map is requested.")
  }

  msgs
}

warn_unsupported_options <- function(options) {
  if (!isTRUE(getOption("sasso.warn_unsupported", TRUE))) {
    return(invisible(NULL))
  }
  # An options list that is not a well-formed `sass_options()` is the C
  # layer's error to report ("No named options in options list.", "Option
  # precision not found in option list.", ...). Inspecting it here would
  # raise a different error first and hide that one.
  needed <- c(
    "output_style", "precision", "source_comments", "indent",
    "source_map_file", "source_map_embed"
  )
  if (!is.list(options) || is.null(names(options)) ||
      any(names(options) == "") || !all(needed %in% names(options))) {
    return(invisible(NULL))
  }
  msgs <- unsupported_option_messages(options)
  if (length(msgs) == 0) {
    return(invisible(NULL))
  }

  key <- paste(msgs, collapse = "\n")
  if (exists(key, envir = .warned, inherits = FALSE)) {
    return(invisible(NULL))
  }
  assign(key, TRUE, envir = .warned)

  warning(
    "The following `sass_options()` are not supported by the sasso backend:\n",
    paste0(" * ", msgs, collapse = "\n"),
    "\nSet `options(sasso.warn_unsupported = FALSE)` to silence this warning.",
    call. = FALSE
  )
  invisible(NULL)
}

# Forget which unsupported-option warnings have been shown. For tests.
reset_unsupported_warnings <- function() {
  rm(list = ls(.warned, all.names = TRUE), envir = .warned)
  invisible(NULL)
}
