; A `struct ctl_table` built on the stack — the kernel's sysctl handlers
; store the fresh allocation into its `data` field, then read and free it
; through a fresh `getelementptr` of that field per statement. A
; stack-struct field is a slot whose identity is the `alloca` and the
; constant index path, so every re-materialized address of the field is
; the same slot; the guards that keep a plain slot honest (a call over
; the address in between, two stored pointers, an opaque store covering
; the field's bytes) keep a field honest the same way.
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @take_table(ptr)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)

%struct.ctl_table = type { ptr, ptr, i32, i16, [2 x i8], ptr, ptr, ptr, ptr }

; The store goes through one `getelementptr` and the reload comes back
; through another — the same field, a fresh address register per
; statement, as the kernel compiles `tbl.data = p; ... kfree(tbl.data)`.
; The store sits on every path to the reload and no call over the
; struct's address is between them, so the reload is the stored pointer
; and the free consumes the allocation: no diagnostic.
define i32 @field_slot_rematerialized(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; The entry `memset` over the whole struct runs before the store that puts
; the allocation in the field, and every path from it to the reload
; passes that store, so it cannot be the field's last writer: the reload
; still names the stored pointer and the free consumes the allocation.
define i32 @field_slot_memset_before_store(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  call void @llvm.memset.p0.i64(ptr align 8 %tbl, i8 0, i64 56, i1 false)
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; A non-pointer store into a sibling field of the same struct does not
; touch the pointer field's bytes, so the field is still followed — the
; kernel's handlers set `tbl.maxlen` alongside `tbl.data`.
define i32 @field_slot_sibling_int_field(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %maxlen = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 2
  store i32 2048, ptr %maxlen, align 8
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; A call that takes the whole struct's address can write any field of it,
; so a load after it names no root and the allocation leaks: the callee
; may have replaced `tbl.data`.
define i32 @field_slot_struct_call_between(i64 %n) {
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

; The call over the whole struct sits after the reload, so it has not run
; when the reload executes — the same position-aware rule as for plain
; slots: the reload names the stored pointer and the free consumes the
; allocation.
define i32 @field_slot_load_before_struct_call(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  %taken = call i32 @take_table(ptr %tbl)
  ret i32 0
}

; Two different pointers stored into the same field is ambiguous — which
; one a later load reads depends on the path — so the field is not
; followed and both allocations leak.
define i32 @field_slot_two_stored(i64 %n, i1 %which) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %a = call noalias ptr @malloc(i64 %n)
  %seta = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %a, ptr %seta, align 8
  br i1 %which, label %storeb, label %use
storeb:
  %b = call noalias ptr @malloc(i64 %n)
  %setb = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %b, ptr %setb, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; A non-pointer store into another stack object entirely — the plain scalar
; `alloca` sitting beside the struct, as the kernel's handlers keep a `pos`
; counter next to `tbl` — is no write to the struct's fields.
define i32 @field_slot_other_alloca_store(i64 %n) {
entry:
  %pos = alloca i32, align 4
  store i32 0, ptr %pos, align 4
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; A call over a different struct's address cannot write this struct's
; fields: two stack structs side by side, the callee takes the other one.
define i32 @field_slot_other_struct_call(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %other = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %taken = call i32 @take_table(ptr %other)
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}

; A non-pointer store over the struct's own address covers every field's
; bytes — an inlined zeroing — so no field is followed and the allocation
; leaks.
define i32 @field_slot_whole_struct_int_store(i64 %n) {
entry:
  %tbl = alloca %struct.ctl_table, align 8
  %p = call noalias ptr @malloc(i64 %n)
  store i64 0, ptr %tbl, align 8
  %set = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  store ptr %p, ptr %set, align 8
  br label %use
use:
  %get = getelementptr inbounds %struct.ctl_table, ptr %tbl, i32 0, i32 1
  %reload = load ptr, ptr %get, align 8
  call void @free(ptr %reload)
  ret i32 0
}
