; The kernel's tagged xchg publish (`store_rps_dev_flow_table_cnt`,
; net/core/net-sysfs.c): the allocation is tagged
; (`tag_ptr |= (ilog2(mask) + 1)`, an `or` on the `ptrtoint` image) and
; published through `xchg(&queue->rps_flow_table, tag_ptr)`, which x86
; lowers to inline assembly. The parser already reaches the asm's operand
; list (the `elementtype` fix), and the tag `or` keeps the image's
; provenance, so a callee that may keep the image — the asm, whose operand
; has no `nocapture` — keeps the allocation: the tagged image hands off
; exactly like a pointer operand. The leak control never publishes, and
; the store form (`@tagged_xchg_store`) pins the same reading without the
; asm.

declare noalias ptr @kzalloc(i64)

define void @tagged_xchg(ptr %g) {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %p to i64
  %t = or i64 %i, 29
  %old = call i64 asm sideeffect "xchgq ${0:q}, $1", "=r,=*m,0,*m,~{memory},~{dirflag},~{fpsr},~{flags}"(ptr elementtype(i64) %g, i64 %t, ptr elementtype(i64) %g)
  ret void
}

; The same tagged publish as a plain store into memory that outlives the
; frame.
define void @tagged_xchg_store(ptr %g) {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %p to i64
  %t = or i64 %i, 29
  store i64 %t, ptr %g
  ret void
}

; Control: the tag is built but never published, so the row stays.
define void @tagged_xchg_leak() {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %p to i64
  %t = or i64 %i, 29
  ret void
}
