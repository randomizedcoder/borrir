target datalayout = "e-p:128:128"
declare noalias ptr @malloc(i64)
define ptr @trunc() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  ret ptr %q
}
