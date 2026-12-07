#include <R.h>
#include <Rinternals.h>
#include <string.h>

#include "compile.h"

/* The number of entries sass_options() returns. The list is validated by
   length as well as by name, so an options list that gained or lost an entry
   is reported instead of silently mis-compiling. */
#define N_OPTIONS 13

/* Look up an option by name, erroring with the message the LibSass-based
   package used. */
static int get_index(SEXP list, const char* name) {
  SEXP names = PROTECT(Rf_getAttrib(list, R_NamesSymbol));
  if (isNull(names)) {
    UNPROTECT(1);
    Rf_error("No named options in options list.");
  }

  int n = Rf_length(list);
  for (int i = 0; i < n; i++) {
    const char* element_name = CHAR(STRING_ELT(names, i));
    if (strcmp(name, element_name) == 0) {
      UNPROTECT(1);
      return i;
    }
  }
  UNPROTECT(1);
  Rf_error("Option %s not found in option list.", name);
  return -1; /* not reached: Rf_error does not return */
}

static int get_bool_element(SEXP list, const char* name) {
  int index = get_index(list, name);
  SEXP value = PROTECT(VECTOR_ELT(list, index));
  if (TYPEOF(value) != LGLSXP) {
    UNPROTECT(1);
    Rf_error("Invalid type for %s option. Expected logical.", name);
  }
  int out = Rf_asLogical(value);
  UNPROTECT(1);
  return out;
}

static int get_int_element(SEXP list, const char* name) {
  int index = get_index(list, name);
  SEXP value = PROTECT(VECTOR_ELT(list, index));
  if ((TYPEOF(value) != INTSXP) && (TYPEOF(value) != REALSXP)) {
    UNPROTECT(1);
    Rf_error("Invalid type for %s option. Expected integer.", name);
  }
  int i = Rf_asInteger(value);
  if ((i < 0) || (i > 10)) {
    UNPROTECT(1);
    Rf_error("Invalid option. Integer value is out of range.");
  }
  UNPROTECT(1);
  return i;
}

/* Fill the Rust options struct from the R options list.
 *
 * The returned STRSXP holds the six option strings and is returned PROTECTED:
 * the const char* fields point into it, so it must stay protected until the
 * Rust call has returned, and the caller must release exactly that one
 * protection with UNPROTECT_PTR(). */
static SEXP fill_options(SassoROptions* out, SEXP options) {
  if (Rf_length(options) > N_OPTIONS) {
    Rf_error("Option list contains unsupported options.");
  } else if (Rf_length(options) < N_OPTIONS) {
    Rf_error("Option list missing options.");
  }

  out->output_style = get_int_element(options, "output_style");
  out->precision = get_int_element(options, "precision");
  out->indented_syntax = get_bool_element(options, "indented_syntax");
  out->source_comments = get_bool_element(options, "source_comments");
  out->omit_source_map_url = get_bool_element(options, "omit_source_map_url");
  out->source_map_embed = get_bool_element(options, "source_map_embed");
  out->source_map_contents = get_bool_element(options, "source_map_contents");

  static const char* const string_options[6] = {
    "indent", "linefeed", "include_path",
    "output_path", "source_map_file", "source_map_root"
  };
  SEXP strings = PROTECT(Rf_allocVector(STRSXP, 6));
  for (int i = 0; i < 6; i++) {
    int index = get_index(options, string_options[i]);
    SEXP value = PROTECT(VECTOR_ELT(options, index));
    if (TYPEOF(value) != STRSXP) {
      UNPROTECT(2);
      Rf_error("Invalid type for %s option. Expected string.", string_options[i]);
    }
    SET_STRING_ELT(strings, i, Rf_asChar(value));
    UNPROTECT(1);
  }

  out->indent = CHAR(STRING_ELT(strings, 0));
  out->linefeed = CHAR(STRING_ELT(strings, 1));
  out->include_path = CHAR(STRING_ELT(strings, 2));
  out->output_path = CHAR(STRING_ELT(strings, 3));
  out->source_map_file = CHAR(STRING_ELT(strings, 4));
  out->source_map_root = CHAR(STRING_ELT(strings, 5));
  return strings;
}

/* Turn the Rust result into an R value: a length-1 character vector, or a
 * list(css, warnings) when warnings were collected. On failure the result is
 * freed and an R error is raised, so nothing leaks on the error path. */
static SEXP result_to_sexp(SassoRResult* res, int collect) {
  if (!res->ok) {
    const char* err = res->error ? res->error : "Sass compilation failed with no error message";
    SEXP msg = PROTECT(Rf_mkCharCE(err, CE_UTF8));
    sasso_r_result_free(res);
    Rf_error("%s", CHAR(msg));
  }

  SEXP css = PROTECT(Rf_mkCharLenCE(res->css, res->css_len, CE_UTF8));
  if (!collect) {
    SEXP out = Rf_ScalarString(css);
    UNPROTECT(1);
    return out;
  }

  /* How many protections this frame holds, so the single UNPROTECT below
     stays balanced whatever path was taken. */
  int n_protect = 1;

  /* warnings is a run of NUL-terminated strings closed by an extra NUL. */
  SEXP warnings = R_NilValue;
  if (res->warnings != NULL) {
    int n = 0;
    for (const char* p = res->warnings; *p != '\0'; p += strlen(p) + 1) {
      n++;
    }
    /* Kept protected until it is stored in `out`: the allocations below can
       trigger a garbage collection. */
    warnings = PROTECT(Rf_allocVector(STRSXP, n));
    n_protect++;
    const char* p = res->warnings;
    for (int i = 0; i < n; i++) {
      SET_STRING_ELT(warnings, i, Rf_mkCharCE(p, CE_UTF8));
      p += strlen(p) + 1;
    }
  }

  SEXP out = PROTECT(Rf_allocVector(VECSXP, 2));
  n_protect++;
  SET_VECTOR_ELT(out, 0, Rf_ScalarString(css));
  SET_VECTOR_ELT(out, 1, warnings);
  SEXP names = PROTECT(Rf_allocVector(STRSXP, 2));
  n_protect++;
  SET_STRING_ELT(names, 0, Rf_mkChar("css"));
  SET_STRING_ELT(names, 1, Rf_mkChar("warnings"));
  Rf_setAttrib(out, R_NamesSymbol, names);
  UNPROTECT(n_protect);
  return out;
}

SEXP C_compile_data(SEXP data, SEXP options, SEXP collect) {
  SassoROptions opts;
  /* Returned protected; released below once the Rust call has returned. */
  SEXP opt_strings = fill_options(&opts, options);

  SEXP data_char = PROTECT(Rf_asChar(data));
  /* The compiler wants UTF-8; a string marked latin1 or native is
     translated rather than passed through as raw bytes. */
  const char* source = Rf_translateCharUTF8(data_char);
  size_t source_len = strlen(source);

  int want_warnings = (Rf_asLogical(collect) == TRUE);
  opts.collect_warnings = want_warnings;
  /* A string has no path, so ask for diagnostics that name the entry `-`.
     Without this the compiler reports no warnings at all for a string. */
  opts.anonymous_diagnostics = 1;

  SassoRResult* res = sasso_r_compile(source, source_len, &opts);
  UNPROTECT_PTR(opt_strings);
  UNPROTECT(1); /* data_char */

  SEXP out = result_to_sexp(res, want_warnings);
  sasso_r_result_free(res);
  return out;
}

SEXP C_compile_file(SEXP file, SEXP options, SEXP collect) {
  SassoROptions opts;
  /* Returned protected; released below once the Rust call has returned. */
  SEXP opt_strings = fill_options(&opts, options);

  SEXP file_char = PROTECT(Rf_asChar(file));
  const char* path = Rf_translateCharUTF8(file_char);

  int want_warnings = (Rf_asLogical(collect) == TRUE);
  opts.collect_warnings = want_warnings;
  /* The file path is the entry's URL, so diagnostics already name it. */
  opts.anonymous_diagnostics = 0;

  SassoRResult* res = sasso_r_compile_file(path, &opts);
  UNPROTECT_PTR(opt_strings);
  UNPROTECT(1); /* file_char */

  SEXP out = result_to_sexp(res, want_warnings);
  sasso_r_result_free(res);
  return out;
}

SEXP C_sasso_version(void) {
  return Rf_ScalarString(Rf_mkCharCE(sasso_r_version(), CE_UTF8));
}
