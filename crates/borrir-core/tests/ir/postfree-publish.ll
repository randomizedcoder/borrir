; The kernel's post-free publish (net/core/net-sysfs.c
; netdev_rx_queue_set_rps_mask): the fresh map is kzalloc'd, the empty-map
; arm frees it and nulls the local, and the merge's `phi` is then published
; into the container's field:
;
;   map = kzalloc(...);
;   ...
;   if (i) map->len = i; else { kfree(map); map = NULL; }
;   ...
;   rcu_assign_pointer(queue->rps_map, map);
;
; The freed path feeds the `phi` NULL, so the paths that put the root in the
; `phi` still own it: the hand-off is judged through the `phi`'s entry, not
; the root's own state, which joins the freed path in; and the null test of
; the `phi` is a not-freed guard whose NULL edge is the freed path itself.

declare ptr @libir_alloc(i64)
declare void @libir_free(ptr)

; The publish after the maybe-free join: the freed path feeds the `phi`
; NULL, the null test keeps the live arm, and the store through the
; container's field hands the allocation off. Nothing leaks.
define i32 @postfree_publish(ptr %queue, i1 %fail) {
entry:
  %map = call ptr @libir_alloc(i64 32)
  %nonnull = icmp ne ptr %map, null
  br i1 %nonnull, label %check, label %nomem
check:
  br i1 %fail, label %loser, label %winner
loser:
  call void @libir_free(ptr %map)
  br label %merge
winner:
  br label %merge
merge:
  %p = phi ptr [ null, %loser ], [ %map, %winner ]
  %live = icmp ne ptr %p, null
  br i1 %live, label %publish, label %out
publish:
  %slot = getelementptr inbounds i8, ptr %queue, i64 8
  store ptr %p, ptr %slot
  br label %out
out:
  ret i32 0
nomem:
  ret i32 -12
}

; The same publish with the root's own register used after it: the stale
; alias is freed memory on the loser path, so the hand-off through the
; `phi` must not speak for the root — the use stays a use of possibly-freed
; memory and the allocation stays live at return.
define i32 @postfree_stale_alias(ptr %queue, i1 %fail) {
entry:
  %map = call ptr @libir_alloc(i64 32)
  %nonnull = icmp ne ptr %map, null
  br i1 %nonnull, label %check, label %nomem
check:
  br i1 %fail, label %loser, label %winner
loser:
  call void @libir_free(ptr %map)
  br label %merge
winner:
  br label %merge
merge:
  %p = phi ptr [ null, %loser ], [ %map, %winner ]
  %slot = getelementptr inbounds i8, ptr %queue, i64 8
  store ptr %p, ptr %slot
  %len = load i32, ptr %map
  ret i32 %len
nomem:
  ret i32 -12
}

; The guarded publish with the root used after it: the null test returns on
; the freed path, so the use is on the live arm only, but the use of the
; root's own register past the hand-off keeps the state it had — liveness
; is path-insensitive here, and both rows stay.
define i32 @postfree_guarded_alias(ptr %queue, i1 %fail) {
entry:
  %map = call ptr @libir_alloc(i64 32)
  %nonnull = icmp ne ptr %map, null
  br i1 %nonnull, label %check, label %nomem
check:
  br i1 %fail, label %loser, label %winner
loser:
  call void @libir_free(ptr %map)
  br label %merge
winner:
  br label %merge
merge:
  %p = phi ptr [ null, %loser ], [ %map, %winner ]
  %live = icmp ne ptr %p, null
  br i1 %live, label %publish, label %out
publish:
  %slot = getelementptr inbounds i8, ptr %queue, i64 8
  store ptr %p, ptr %slot
  %len = load i32, ptr %map
  br label %out
out:
  ret i32 0
nomem:
  ret i32 -12
}
