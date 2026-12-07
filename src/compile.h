#ifndef SASSO_COMPILE_H
#define SASSO_COMPILE_H

#include <Rinternals.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The ABI of src/rust/src/lib.rs. Every field corresponds to one
   sass_options() entry; booleans are 0/1 and strings are NUL-terminated
   UTF-8 (NULL or "" means "not set"). */
typedef struct {
  int output_style;
  int indented_syntax;
  int source_comments;
  int precision;
  int omit_source_map_url;
  int source_map_embed;
  int source_map_contents;
  int collect_warnings;
  int anonymous_diagnostics;
  const char* indent;
  const char* linefeed;
  const char* include_path;
  const char* output_path;
  const char* source_map_file;
  const char* source_map_root;
} SassoROptions;

typedef struct {
  int ok;
  char* css;
  size_t css_len;
  char* map;
  size_t map_len;
  char* error;
  size_t error_len;
  char* warnings;
  size_t warnings_len;
} SassoRResult;

/* Rust entry points. */
extern const char* sasso_r_version(void);
extern SassoRResult* sasso_r_compile(const char* source, size_t source_len,
                                     const SassoROptions* options);
extern SassoRResult* sasso_r_compile_file(const char* path,
                                          const SassoROptions* options);
extern void sasso_r_result_free(SassoRResult* result);

/* R entry points. */
SEXP C_compile_data(SEXP data, SEXP options, SEXP collect);
SEXP C_compile_file(SEXP file, SEXP options, SEXP collect);
SEXP C_sasso_version(void);

#ifdef __cplusplus
}
#endif

#endif
