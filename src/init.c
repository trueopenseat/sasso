#include <R.h>
#include <Rinternals.h>
#include <R_ext/Rdynload.h>

#include "compile.h"

static const R_CallMethodDef CallEntries[] = {
  {"C_compile_data",  (DL_FUNC) &C_compile_data,  3},
  {"C_compile_file",  (DL_FUNC) &C_compile_file,  3},
  {"C_sasso_version", (DL_FUNC) &C_sasso_version, 0},
  {NULL, NULL, 0}
};

void R_init_sasso(DllInfo* dll) {
  R_registerRoutines(dll, NULL, CallEntries, NULL, NULL);
  R_useDynamicSymbols(dll, FALSE);
  R_forceSymbols(dll, TRUE);
}
