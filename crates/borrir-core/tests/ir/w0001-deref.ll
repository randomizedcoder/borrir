; K4's gate: W0001 demotes to a note when the synthesized pointer is never used for a memory
; access in the function. Each function synthesizes one pointer with `inttoptr`; the
; `w0001_deref_gate` test pins each one's severity.
;
; Notes: @returned, @stored_value — the result is only returned or stored as a value.
; Warnings: everything else — loaded/stored through, freed, memcpy'd through, or reached
; through a phi/select/gep/integer chain.

declare void @free(ptr)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

; returned only: note.
define ptr @returned(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  ret ptr %q
}

; stored as a value into a parameter slot: note.
define void @stored_value(i64 %i, ptr %slot) {
entry:
  %q = inttoptr i64 %i to ptr
  store ptr %q, ptr %slot
  ret void
}

; loaded through: warning.
define i64 @loaded(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  %v = load i64, ptr %q
  ret i64 %v
}

; stored through: warning.
define void @stored(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  store i64 1, ptr %q
  ret void
}

; freed at a call: warning.
define void @freed(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  call void @free(ptr %q)
  ret void
}

; the aggregate-copy intrinsic stores through it: warning.
define void @copied(i64 %i, ptr %src) {
entry:
  %q = inttoptr i64 %i to ptr
  call void @llvm.memcpy.p0.p0.i64(ptr %q, ptr %src, i64 8, i1 false)
  ret void
}

; reached a load through a phi: warning (both arms of a dereferenced phi count).
define i64 @through_phi(i64 %i, ptr %known, i1 %c) {
entry:
  %q = inttoptr i64 %i to ptr
  br i1 %c, label %a, label %join
a:
  br label %join
join:
  %p = phi ptr [ %q, %entry ], [ %known, %a ]
  %v = load i64, ptr %p
  ret i64 %v
}

; reached a store through a select: warning.
define void @through_select(i64 %i, ptr %known, i1 %c) {
entry:
  %q = inttoptr i64 %i to ptr
  %p = select i1 %c, ptr %q, ptr %known
  store i64 1, ptr %p
  ret void
}

; reached a store through a getelementptr: warning.
define void @through_gep(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  %g = getelementptr i8, ptr %q, i64 4
  store i8 1, ptr %g
  ret void
}

; reached a load through an integer chain: warning.
define i64 @chain(i64 %i) {
entry:
  %a = add i64 %i, 8
  %q = inttoptr i64 %a to ptr
  %v = load i64, ptr %q
  ret i64 %v
}
