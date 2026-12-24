; A call that takes a slot's address can have written the slot when it
; returns, so a load after it names no root. A call *after* the load has
; not run yet when the load executes: the load still names the last pointer
; this function stored — the same store-in-another-block, load-in-this-one
; shape the kernel's `struct ctl_table` handlers compile to, where the store
; dominates and every load and call share the use block.
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @take_slot(ptr)

; The call over the slot's address sits after the load and the free through
; the reload, so the dominating store still names the reload and the free
; consumes the allocation: no diagnostic.
define i32 @load_before_later_call(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  %non_null = icmp ne ptr %p, null
  br i1 %non_null, label %use, label %out
use:
  %reload = load ptr, ptr %slot
  call void @free(ptr %reload)
  call void @take_slot(ptr %slot)
  br label %out
out:
  ret i32 0
}

; The call over the slot's address sits before the load in the same block,
; so the callee may have written the slot: the reload names nothing and the
; allocation leaks.
define i32 @call_before_load_still_blocks(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  %non_null = icmp ne ptr %p, null
  br i1 %non_null, label %use, label %out
use:
  call void @take_slot(ptr %slot)
  %reload = load ptr, ptr %slot
  call void @free(ptr %reload)
  br label %out
out:
  ret i32 0
}
