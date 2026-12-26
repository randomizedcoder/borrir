; The kernel's list-add validation guard (include/linux/list.h
; __list_add_valid_or_report): the report path is `WARN`-and-skip, the
; normal path returns true — the rules tell borrir that with the
; `"borrir.true"` attribute the driver's `ownership.annotate` pass writes:
;
;   if (__list_add_valid_or_report(prev, next, new))   /* always true */
;           __list_add(new, prev, next);              /* the publish */
;
; A branch whose condition folds to true contributes only its taken edge,
; so the skipped report path never joins the ownership state. Without the
; attribute the same shape keeps its row: the skip edge is then a real
; path the checker cannot decide.

declare noalias ptr @libir_alloc(i64)
declare "borrir.true" i1 @__report_guard(ptr, ptr, ptr)
declare i1 @__opaque_guard(ptr, ptr, ptr)

; The rule-known guard: the false arm is a report path, the taken arm
; publishes, and the skip edge never joins.
define void @true_guard(ptr %block, ptr %head2) {
entry:
  %item = call noalias ptr @libir_alloc(i64 64)
  %lst = getelementptr i8, ptr %block, i64 8
  %node = getelementptr i8, ptr %item, i64 0
  %ok = call i1 @__report_guard(ptr %node, ptr %lst, ptr %head2)
  br i1 %ok, label %pub, label %skip
pub:
  store ptr %node, ptr %lst
  br label %ret
skip:
  br label %ret
ret:
  ret void
}

; The same shape without the attribute: the skip edge joins and the
; hand-off is only on the other arm, so the row stays.
define void @opaque_guard(ptr %block, ptr %head2) {
entry:
  %item = call noalias ptr @libir_alloc(i64 64)
  %lst = getelementptr i8, ptr %block, i64 8
  %node = getelementptr i8, ptr %item, i64 0
  %ok = call i1 @__opaque_guard(ptr %node, ptr %lst, ptr %head2)
  br i1 %ok, label %pub, label %skip
pub:
  store ptr %node, ptr %lst
  br label %ret
skip:
  br label %ret
ret:
  ret void
}
