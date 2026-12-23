; A stack slot whose address reaches a callee. `@fill` may capture its
; argument (no `nocapture`/`captures(none)`, and no body in this module to
; say otherwise), so under --escape-on-call the pointer the slot holds is
; handed off with the slot: the callee may keep, free, or replace it.
; Without the flag the stored pointer stays this function's to drop.
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @fill(ptr)
declare void @borrow(ptr nocapture)

; An object whose fields outlive this frame, the destination of the
; hand-off-by-store in the fixtures below.
@external = global ptr null

; The probe shape: the local's address is passed to a callee that may keep
; it, then reloaded, NULL-tested and freed through the reload. The reload
; of a passed-on slot names no root (a callee can write the slot behind the
; checker's back), so the free through the reload frees nothing; the
; hand-off at the call is what clears the leak.
define i32 @reload_null_test(i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  call void @fill(ptr %local.slot)
  %reload = load ptr, ptr %local.slot
  %non_null = icmp ne ptr %reload, null
  br i1 %non_null, label %free, label %out
free:
  call void @free(ptr %reload)
  br label %out
out:
  ret i32 0
}

; The capture is on one edge only: the edge that keeps sole ownership still
; leaks, so the join stays live and the leak stays reported.
define void @maybe_capture(i1 %c, i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br i1 %c, label %capture, label %out
capture:
  call void @fill(ptr %local.slot)
  br label %out
out:
  ret void
}

; Only the slot whose address travelled is handed off: a second slot's
; contents stay this function's responsibility.
define void @one_of_two_slots(i64 %n) {
entry:
  %a.slot = alloca ptr
  %b.slot = alloca ptr
  %a = call noalias ptr @malloc(i64 %n)
  %b = call noalias ptr @malloc(i64 %n)
  store ptr %a, ptr %a.slot
  store ptr %b, ptr %b.slot
  call void @fill(ptr %a.slot)
  ret void
}

; The slot's address reached a `nocapture` callee. The callee promises to
; keep neither the slot's address nor a copy of it, so nothing was handed
; off, and a callee that replaced the slot's contents left the stored
; pointer to drop.
define void @nocapture_callee(i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  call void @borrow(ptr nocapture %local.slot)
  ret void
}

; The stored pointer was freed through the tracked original register before
; the capture: a hand-off only affects what this function still owns, so
; the allocation stays freed and no maybe-freed appears.
define void @freed_before_capture(i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  call void @free(ptr %p)
  call void @fill(ptr %local.slot)
  ret void
}

; A slot that held two different pointers is not one value, so the capture
; cannot name what it handed off. First-version boundary: only a slot whose
; every store stores the same pointer is followed.
define void @ambiguous_slot(i1 %c, i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  %q = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br i1 %c, label %store_q, label %capture
store_q:
  store ptr %q, ptr %local.slot
  br label %capture
capture:
  call void @fill(ptr %local.slot)
  ret void
}

; The pre-capture reload can sit in another block: every path to it passes
; the store, and no call over the slot's address can reach it, so the NULL
; test still clears the allocation.
define i32 @guard_in_branch(i1 %c, i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br i1 %c, label %guard, label %capture
guard:
  %reload = load ptr, ptr %local.slot
  %non_null = icmp ne ptr %reload, null
  br i1 %non_null, label %capture, label %out
capture:
  call void @fill(ptr %local.slot)
  br label %out
out:
  ret i32 0
}

; A reload after the capture names nothing: the callee may have replaced
; what the slot holds, so freeing through it twice frees nothing the
; checker can see, and no double free is reported for the same reason. The
; hand-off at the call is what cleared the leak in @reload_null_test.
define i32 @reload_after_capture_freed_twice(i64 %n) {
entry:
  %local.slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  call void @fill(ptr %local.slot)
  %first = load ptr, ptr %local.slot
  call void @free(ptr %first)
  %second = load ptr, ptr %local.slot
  call void @free(ptr %second)
  ret i32 0
}

; A load on a path that passes no store of the slot reads whatever was
; there before the function ran, so it names nothing: the free through it
; frees nothing the checker can see, and the allocation still leaks.
define void @read_before_store(i1 %c, i64 %n) {
entry:
  %local.slot = alloca ptr
  br i1 %c, label %early, label %store
store:
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br label %capture
early:
  %stale = load ptr, ptr %local.slot
  call void @free(ptr %stale)
  br label %capture
capture:
  call void @fill(ptr %local.slot)
  ret void
}

; The kernel's shape (`rt6_insert_exception`): the slot first holds a
; pointer read from outside (possibly NULL), then the allocation, and the
; load that hands the allocation off sits in a later block whose every
; path passes the allocating branch — so the last store before the load is
; the allocation on every such path, and the store into the external
; object's field hands it off. The captured-call rules do not apply here;
; the store alone clears the leak.
define void @two_values_last_store_wins(i64 %n) {
entry:
  %local.slot = alloca ptr
  %old = load ptr, ptr @external
  store ptr %old, ptr %local.slot
  %is_null = icmp eq ptr %old, null
  br i1 %is_null, label %make, label %capture
make:
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br label %assign
assign:
  %reloaded = load ptr, ptr %local.slot
  store ptr %reloaded, ptr @external
  br label %capture
capture:
  call void @fill(ptr %local.slot)
  ret void
}

; A second store can sit between the allocating branch and the load on
; some path, so no single store is the last one on every path and the load
; names nothing: the hand-off store sees an unknown pointer, and both
; allocations leak.
define void @two_values_second_store_intervenes(i1 %c, i64 %n) {
entry:
  %local.slot = alloca ptr
  %old = load ptr, ptr @external
  store ptr %old, ptr %local.slot
  %is_null = icmp eq ptr %old, null
  br i1 %is_null, label %make, label %capture
make:
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %local.slot
  br i1 %c, label %assign, label %replace
replace:
  %q = call noalias ptr @malloc(i64 %n)
  store ptr %q, ptr %local.slot
  br label %assign
assign:
  %reloaded = load ptr, ptr %local.slot
  store ptr %reloaded, ptr @external
  br label %capture
capture:
  call void @fill(ptr %local.slot)
  ret void
}
