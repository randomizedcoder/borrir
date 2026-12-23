; A frees-rule argument can name the memory that holds the allocation instead of the
; allocation itself: `destroy(&w)` frees what the slot holds at the call, and the same
; reading extends to a field of an owned heap object. The contents are named by the
; same reading a load of that memory gets -- the last store this function can still
; see -- so a call that may have written the slot or the field in between kills the
; tracking: the callee may have replaced what the memory holds.
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @destroy(ptr "borrir.free")
declare void @fill(ptr)

%struct.obj = type { i64, ptr }

; The probe shape (`docs/probes/slot.c`): the callee frees the slot's contents, so
; the allocation is released even though its register is passed nowhere.
define void @slot_contents_freed_by_rule(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  call void @destroy(ptr %slot)
  ret void
}

; Two stored pointers with no store every path passes: the call may free either, so
; neither is claimed and both still have to be dropped.
define void @two_values_not_freed(i64 %n, i1 %c) {
entry:
  %slot = alloca ptr
  %a = call noalias ptr @malloc(i64 %n)
  %b = call noalias ptr @malloc(i64 %n)
  br i1 %c, label %store_a, label %store_b

store_a:
  store ptr %a, ptr %slot
  br label %join

store_b:
  store ptr %b, ptr %slot
  br label %join

join:
  call void @destroy(ptr %slot)
  ret void
}

; A callee without a frees rule taking the slot's address frees nothing: without
; --escape-on-call the allocation stays this function's to drop.
define void @non_frees_callee(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  call void @fill(ptr %slot)
  ret void
}

; A call that may have written the slot sits between the store and the frees call:
; the callee may have replaced the contents, and the free names nothing. Whoever
; replaced the slot did not have to free what was in it, so the allocation is still
; this function's to drop.
define void @capture_before_free(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  call void @fill(ptr %slot)
  call void @destroy(ptr %slot)
  ret void
}

; A store after the call re-establishes the contents: the last store before the
; frees call names the pointer again, and the free fires.
define void @store_after_capture(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  call void @fill(ptr %slot)
  store ptr %p, ptr %slot
  call void @destroy(ptr %slot)
  ret void
}

; Freeing through the slot twice claims the contents once: after the first free the
; slot may hold anything, and the second call frees nothing the checker can see.
; The slot's own root is claimed by each call, and the second claim is the
; pre-existing reading of the slot argument (the stack slot is not the allocation
; either call frees).
define void @freed_twice_claims_once(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  call void @destroy(ptr %slot)
  call void @destroy(ptr %slot)
  ret void
}

; The heap-object form: the frees argument names a field of an owned object, and the
; object itself is claimed by the call naming its field.
define void @field_contents_freed_by_rule(i64 %n) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 %n)
  %field = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %field
  call void @destroy(ptr %field)
  ret void
}

; A field a callee may have written is released rather than freed: the callee that
; replaced it had to free the old value to store a new one. The address the frees
; call names is taken after the call that may have written the field.
define void @field_maybe_replaced(i64 %n) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 %n)
  %stored = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  store ptr %buf, ptr %stored
  call void @fill(ptr %obj)
  %field = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  call void @destroy(ptr %field)
  ret void
}

; Two pointers stored into a field on different paths, with no store every path
; passes: the call may free either, so both still have to be dropped (the object
; itself is claimed by the call naming its field).
define void @field_two_values_not_freed(i64 %n, i1 %c) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %a = call noalias ptr @malloc(i64 %n)
  %b = call noalias ptr @malloc(i64 %n)
  %field = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  br i1 %c, label %store_a, label %store_b

store_a:
  store ptr %a, ptr %field
  br label %join

store_b:
  store ptr %b, ptr %field
  br label %join

join:
  call void @destroy(ptr %field)
  ret void
}
