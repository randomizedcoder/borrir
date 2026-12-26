; A callee that receives a slot's address `readonly` cannot have written the
; slot: the declare's real LLVM parameter attribute says the function never
; writes through that pointer. The kernel's sysctl `proc_do*` handlers take
; the table `const struct ctl_table *` — `proc_dostring(&tbl, ...)` reads and
; writes through `tbl.data`'s pointee but never stores to the field itself —
; so the store into `tbl.data` survives the call and a reload after it names
; the stored pointer (the `proc_tcp_fastopen_key` shape). Without the
; attribute the callee may rewrite the field and the reload names nothing.
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @take_table(ptr)
declare i32 @take_table_ro(ptr readonly)
declare void @take_slot(ptr)
declare void @take_slot_ro(ptr readonly)

%struct.ctl_table = type { ptr, ptr, i32, i16, [2 x i8], ptr, ptr, ptr, ptr }

; The read-only call over the whole struct's address between the store and
; the reload: the callee cannot have written `tbl.data`, so the reload
; names the stored pointer and the free consumes the allocation.
define i32 @field_slot_readonly_call_between(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %taken = call i32 @take_table_ro(ptr %tbl)
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; The same call without the `readonly` attribute: the callee may have
; replaced `tbl.data`, the reload names nothing, and the allocation leaks.
define i32 @field_slot_plain_call_still_blocks(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %taken = call i32 @take_table(ptr %tbl)
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; The plain-slot rule: a read-only callee cannot write the slot, so the
; load after the call still names the last stored pointer.
define i32 @slot_readonly_call_before_load(i64 %n) {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 %n)
  store ptr %p, ptr %slot
  %non_null = icmp ne ptr %p, null
  br i1 %non_null, label %use, label %out
use:
  call void @take_slot_ro(ptr %slot)
  %reload = load ptr, ptr %slot
  call void @free(ptr %reload)
  br label %out
out:
  ret i32 0
}

; The plain-slot control: the callee without the attribute may have
; written the slot, the reload names nothing, and the allocation leaks.
define i32 @slot_plain_call_before_load_still_blocks(i64 %n) {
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
