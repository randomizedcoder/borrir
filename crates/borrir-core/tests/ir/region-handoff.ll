; A pointer stored into a stack-struct field goes with the region a call may
; keep even when the call's argument addresses an ancestor of the field:
; `br_switchdev_mdb_notify` stores `complete_info` into
; `mdb.obj.complete_priv` and hands `&mdb.obj` to `switchdev_port_obj_add`,
; which may keep the region — and with it, what any slot within it holds —
; so the stored pointer escapes with contents, and `kfree` on the call's
; failure path is the only remaining owner-facing use. The ancestor test is
; the field-slot key's comma-boundary prefix: `%reg` (`…#0,1`) covers `%fld`
; (`…#0,1,0`). The exact form (`@region_handoff_exact`) passes the field's
; own address — the same key — and is covered too. The leak control never
; publishes: a stack slot is no holder at return, so the row stays. The
; sibling control stores into another object's field, which the region does
; not cover, so its row stays too.

declare noalias ptr @kzalloc(i64)
declare void @publish(ptr)

%inner = type { ptr }
%outer = type { i32, %inner }

define void @region_handoff() {
entry:
  %mdb = alloca %outer, align 8
  %p = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %outer, ptr %mdb, i32 0, i32 1, i32 0
  store ptr %p, ptr %fld, align 8
  %reg = getelementptr inbounds %outer, ptr %mdb, i32 0, i32 1
  call void @publish(ptr %reg)
  ret void
}

define void @region_handoff_exact() {
entry:
  %mdb = alloca %outer, align 8
  %p = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %outer, ptr %mdb, i32 0, i32 1, i32 0
  store ptr %p, ptr %fld, align 8
  call void @publish(ptr %fld)
  ret void
}

define void @region_handoff_leak() {
entry:
  %mdb = alloca %outer, align 8
  %p = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %outer, ptr %mdb, i32 0, i32 1, i32 0
  store ptr %p, ptr %fld, align 8
  ret void
}

define void @region_handoff_sibling() {
entry:
  %mdb = alloca %outer, align 8
  %other = alloca %inner, align 8
  %p = call noalias ptr @kzalloc(i64 32)
  %fld = getelementptr inbounds %inner, ptr %other, i32 0, i32 0
  store ptr %p, ptr %fld, align 8
  %reg = getelementptr inbounds %outer, ptr %mdb, i32 0, i32 1
  call void @publish(ptr %reg)
  ret void
}
