; The kernel's either-or publish (net/core/dev.c netdev_core_stats_alloc,
; net/mptcp/mib.c mptcp_mib_alloc, net/core/dev.c bpf_xdp_link_attach):
; the allocation is handed off on one arm of a race and freed on the
; other —
;
;   p = alloc_percpu(...);
;   if (p && cmpxchg(&dev->core_stats, NULL, p))   // won the race
;       free_percpu(p);                            // lost the race
;   return READ_ONCE(dev->core_stats);
;
; The winner's publish and the loser's free rejoin and the join reads
; (Escaped, Freed), settling on MaybeFreed, so the return claims the root
; leaks. Every path discharged the root its own way: the publish arm hands
; it off, the free arm frees it, and the `p == NULL` arm proved the
; allocation never happened. The E0007 refinement walks each path from
; the allocation to the return and counts all three as discharges — the
; publish arm passes an escape block, the free arm a free block, and the
; NULL arm of the root's own null test kills the path.
;
; The `ret` blocks load the published slot first — the witness's
; `return READ_ONCE(dev->core_stats)` — because a `ret` a plain
; per-edge view covers (only phis and copies in between) is judged edge by
; edge and never sees the merge; see `either_or_edge_view`.
;
; `either_or_carrier_null` pins the witnessed form: the null test is on
; the merge phi of the allocation's two same-statement arms, so the
; NULL-arm discharge must read the phi as a carrier of both arms' roots.
;
; `either_or_leak` drops the free arm: the skip path then discharges the
; root nowhere and must keep its row.

declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)

; The either-or: one arm publishes, one frees, one proved no allocation.
define ptr @either_or_publish(ptr %holder, i1 %race) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %slot = getelementptr i8, ptr %holder, i64 8
  %have = icmp ne ptr %item, null
  br i1 %have, label %try, label %ret
try:
  br i1 %race, label %pub, label %free
pub:
  store ptr %item, ptr %slot
  br label %ret
free:
  call void @libir_free(ptr %item)
  br label %ret
ret:
  %back = load ptr, ptr %slot
  ret ptr %back
}

; The witnessed form: the null test is on the phi merging the allocation's
; same-statement arms, not on one arm's own register.
define ptr @either_or_carrier_null(ptr %holder, i1 %prof, i1 %race) {
entry:
  br i1 %prof, label %a1, label %a2
a1:
  %i1 = call noalias ptr @libir_alloc(i64 32)
  br label %mid
a2:
  %i2 = call noalias ptr @libir_alloc(i64 32)
  br label %mid
mid:
  %item = phi ptr [ %i1, %a1 ], [ %i2, %a2 ]
  %slot = getelementptr i8, ptr %holder, i64 8
  %have = icmp ne ptr %item, null
  br i1 %have, label %try, label %ret
try:
  br i1 %race, label %pub, label %free
pub:
  store ptr %item, ptr %slot
  br label %ret
free:
  call void @libir_free(ptr %item)
  br label %ret
ret:
  %back = load ptr, ptr %slot
  ret ptr %back
}

; A `ret` with no instruction in between: each edge is judged on its own
; state, so the merge never happens and the row never fires. Pinned so the
; load above stays what forces the merged view.
define void @either_or_edge_view(ptr %holder, i1 %race) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %slot = getelementptr i8, ptr %holder, i64 8
  %have = icmp ne ptr %item, null
  br i1 %have, label %try, label %ret
try:
  br i1 %race, label %pub, label %free
pub:
  store ptr %item, ptr %slot
  br label %ret
free:
  call void @libir_free(ptr %item)
  br label %ret
ret:
  ret void
}

; One arm neither publishes nor frees: that path keeps its row.
define ptr @either_or_leak(ptr %holder, i1 %race) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %slot = getelementptr i8, ptr %holder, i64 8
  %have = icmp ne ptr %item, null
  br i1 %have, label %try, label %ret
try:
  br i1 %race, label %pub, label %hold
pub:
  store ptr %item, ptr %slot
  br label %ret
hold:
  br label %ret
ret:
  %back = load ptr, ptr %slot
  ret ptr %back
}
