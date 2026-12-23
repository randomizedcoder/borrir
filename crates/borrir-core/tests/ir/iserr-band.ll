declare noalias ptr @kcalloc(i64)
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

; The kernel's IS_ERR: an alloc-rule callee that returns an error pointer has not
; allocated, so the error edge owns nothing. All of these functions check cleanly.

define ptr @is_err_null_return(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 %i, -4095
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; `return ERR_PTR(err);` returns the error pointer itself, still nothing owned.
define ptr @is_err_ptr_return(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 %i, -4095
  br i1 %err, label %fail, label %ok
fail:
  ret ptr %p
ok:
  ret ptr %p
}

; Older trees spelled the band start -4096, and `ult` is the same test reversed.
define ptr @older_tree(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %ok = icmp ult i64 %i, -4096
  br i1 %ok, label %use, label %fail
use:
  ret ptr %p
fail:
  ret ptr null
}

; ZERO_OR_NULL_PTR: the NULL and zero-size sentinel band.
define ptr @zero_or_null(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp ule i64 %i, 16
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; The C condition operators lift a test (`!IS_ERR(p)` becomes an xor with true):
; the fact flips to the other edge.
define ptr @inverted_condition(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 %i, -4095
  %ok = xor i1 %err, true
  br i1 %ok, label %use, label %fail
use:
  ret ptr %p
fail:
  ret ptr null
}

; A widening between the ptrtoint and the comparison preserves the value.
define ptr @widened(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %w = zext i64 %i to i128
  %err = icmp uge i128 %w, -4095
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; A reallocator that returns an error pointer still owns the old allocation on
; the error edge, which restores it the way a NULL return does.
define void @failed_realloc(i64 %n) {
entry:
  %p = call noalias ptr @malloc(i64 %n)
  %r = call ptr @realloc(ptr %p, i64 8)
  %i = ptrtoint ptr %r to i64
  %err = icmp uge i64 %i, -4095
  br i1 %err, label %undo, label %keep
undo:
  call void @free(ptr %p)
  ret void
keep:
  call void @free(ptr %r)
  ret void
}

; Not the IS_ERR band: the error edge still owns the allocation.
define ptr @wrong_constant(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 %i, -100000
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; A constant on the left does not spell the kernel macros.
define ptr @constant_first(i64 %n) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 -4095, %i
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; The band of a pointer that is not the allocation decides nothing about it.
define ptr @band_of_parameter(i64 %n, ptr %d) {
entry:
  %p = call noalias ptr @kcalloc(i64 %n)
  %i = ptrtoint ptr %d to i64
  %err = icmp uge i64 %i, -4095
  br i1 %err, label %fail, label %ok
fail:
  ret ptr null
ok:
  ret ptr %p
}

; A phi that merges the allocation with NULL after it exists: the NULL edge can
; still carry the live allocation, so the band test decides nothing about it.
define void @null_leaf_after_alloc(i1 %c) {
entry:
  %m = call noalias ptr @kcalloc(i64 4)
  br i1 %c, label %take, label %drop
take:
  br label %join
drop:
  br label %join
join:
  %p = phi ptr [ %m, %take ], [ null, %drop ]
  %i = ptrtoint ptr %p to i64
  %err = icmp uge i64 %i, -4095
  br i1 %err, label %out, label %ok
ok:
  call void @free(ptr %m)
  ret void
out:
  ret void
}
