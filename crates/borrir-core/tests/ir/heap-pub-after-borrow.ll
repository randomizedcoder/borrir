; `u32_change`'s two links, which only clear together:
;
; 1. The flex-array copy: `unsafe_memcpy(&n->sel, s, sel_size)` lowers
;    to an `llvm.memcpy` into one field of the node, and the object-level
;    removal it used to get released the copies of every other field too
;    — the errout path's reload of `n->pf` then named nothing, and its
;    `free_percpu(n->pf)` discharged nothing. A constant path is one
;    field alone under the alias discipline, so the other fields' copies
;    survive the copy.
;
; 2. The publish after the borrow: `tcf_exts_init(&n->exts, ...)` is a
;    capturing call that only borrows the object — the container is
;    handed off without its contents, because a caller that later frees
;    the object would leak them. The publish (`rcu_assign_pointer(*ins,
;    n)`, a store into memory this frame does not own) then hands the
;    container over with the field it holds: the contents go with the
;    object even though it was already handed off once.
;
; The controls: the container freed before the publish has nothing to
; hand over (the gate), and the intrinsic that overwrites the field
; itself releases that field's copy (the buffer is genuinely gone from
; the object — the row is real).

%struct.s = type { ptr, ptr, ptr }
@g = global i64 0

declare noalias ptr @kzalloc(i64)
declare void @free(ptr)
declare void @init_ext(ptr)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

; The u32_change shape: borrow, contain, flex-copy into another field,
; publish or reload-free. Clean only when both links hold — the borrow
; alone would keep the publish's cascade from firing (the container was
; already escaped), and the object-level copy removal alone would keep
; the free path's reload from naming the stored register.
define i32 @publish_after_borrow(i1 %c, ptr %out) {
entry:
  %obj = call noalias ptr @kzalloc(i64 64)
  %buf = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @init_ext(ptr %obj)
  %dst = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 2
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr @g, i64 8, i1 false)
  br i1 %c, label %pub, label %err
pub:
  store ptr %obj, ptr %out
  ret i32 0
err:
  %fld2 = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  %b = load ptr, ptr %fld2
  call void @free(ptr %b)
  call void @free(ptr %obj)
  ret i32 -1
}

; The flex-copy alone: without the borrow, the publish's escape is judged
; through a still-owned container, and the free path's reload names the
; stored register only because the copy survives the field-2 memcpy.
define i32 @memcpy_other_field(i1 %c, ptr %out) {
entry:
  %obj = call noalias ptr @kzalloc(i64 64)
  %buf = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  %dst = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 2
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr @g, i64 8, i1 false)
  br i1 %c, label %pub, label %err
pub:
  store ptr %obj, ptr %out
  ret i32 0
err:
  %fld2 = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  %b = load ptr, ptr %fld2
  call void @free(ptr %b)
  call void @free(ptr %obj)
  ret i32 -1
}

; Control: the container is freed before the publish, so the publish has
; nothing to hand over — the field's pointer keeps its row.
define i32 @publish_after_free(ptr %out) {
entry:
  %obj = call noalias ptr @kzalloc(i64 64)
  %buf = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @free(ptr %obj)
  store ptr %obj, ptr %out
  ret i32 -1
}

; Control: the intrinsic that overwrites the field itself releases that
; field's copy — the reload names nothing, the free discharges nothing,
; and the buffer is genuinely gone from the object.
define i32 @memcpy_same_field(i1 %c, ptr %out) {
entry:
  %obj = call noalias ptr @kzalloc(i64 64)
  %buf = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %fld
  call void @llvm.memcpy.p0.p0.i64(ptr %fld, ptr @g, i64 8, i1 false)
  br i1 %c, label %pub, label %err
pub:
  store ptr %obj, ptr %out
  ret i32 0
err:
  %fld2 = getelementptr inbounds %struct.s, ptr %obj, i32 0, i32 1
  %b = load ptr, ptr %fld2
  call void @free(ptr %b)
  call void @free(ptr %obj)
  ret i32 -1
}
