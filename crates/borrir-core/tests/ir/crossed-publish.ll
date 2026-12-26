; The kernel's crossed publish (net/sched/cls_api.c
; tcf_chain0_head_change_cb_add): the item is allocated, then handed off
; under the two arms of a re-tested pointer —
;
;   item = kzalloc(...);
;   ...
;   if (!chain0) list_add(&item->list, &block->chain0.filter_chain_list);
;   ...                                     // the arms rejoin here
;   if (chain0) list_add(&item->list, &chain0->filter_chain_list);
;   return 0;
;
; Both arms publish, but the join between the publishes reads
; (Escaped, Live) and settles on Live, washing the first hand-off out of
; the merged state, so every path's publish arrives at the return as one
; Live. The E0007 refinement asks whether every path from the allocation
; to this return passes a block where `escape` handed the root off; the
; two arms are a re-test of the same pointer, so a walk that takes the
; `chain0 != NULL` arm of the first test and the `chain0 == NULL` arm of
; the second describes no concrete execution and is refused.
;
; `crossed_leak` drops the second publish: the `chain0 != NULL` path then
; hands off nowhere and must keep its row. `crossed_uncorrelated` tests
; two different pointers, so the untested arm is a real path and must keep
; its row too.

declare noalias ptr @libir_alloc(i64)

; The crossed publish: each arm of the re-tested pointer hands off.
define void @crossed_publish(ptr %chain0, ptr %block) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %lst = getelementptr i8, ptr %block, i64 8
  %c1 = icmp ne ptr %chain0, null
  br i1 %c1, label %hold, label %pub1
hold:
  br label %mid
pub1:
  store ptr %item, ptr %lst
  br label %mid
mid:
  %c2 = icmp ne ptr %chain0, null
  br i1 %c2, label %pub2, label %ret
pub2:
  store ptr %item, ptr %lst
  br label %ret
ret:
  ret void
}

; The second publish dropped: the non-null path hands off nowhere.
define void @crossed_leak(ptr %chain0, ptr %block) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %lst = getelementptr i8, ptr %block, i64 8
  %c1 = icmp ne ptr %chain0, null
  br i1 %c1, label %hold, label %pub1
hold:
  br label %mid
pub1:
  store ptr %item, ptr %lst
  br label %mid
mid:
  %c2 = icmp ne ptr %chain0, null
  br i1 %c2, label %pub2, label %ret
pub2:
  br label %ret
ret:
  ret void
}

; Two different pointers tested: the second test is not a re-test, so the
; first arm's publish and the second arm's skip are one concrete path.
define void @crossed_uncorrelated(ptr %chain0, ptr %other, ptr %block) {
entry:
  %item = call noalias ptr @libir_alloc(i64 32)
  %lst = getelementptr i8, ptr %block, i64 8
  %c1 = icmp ne ptr %chain0, null
  br i1 %c1, label %hold, label %pub1
hold:
  br label %mid
pub1:
  store ptr %item, ptr %lst
  br label %mid
mid:
  %c2 = icmp ne ptr %other, null
  br i1 %c2, label %pub2, label %ret
pub2:
  store ptr %item, ptr %lst
  br label %ret
ret:
  ret void
}
