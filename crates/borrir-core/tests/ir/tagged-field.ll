; The kernel's tagged-pointer publish (net/sched/em_text.c em_text_change,
; em_canid.c em_canid_change): the container's field is an integer
; (`m->data = (unsigned long) tm`), so the store's value is a `ptrtoint`
; result, not a pointer. `ptrtoint` keeps the pointer's provenance — the
; integer image still names its allocation — so the store into memory that
; outlives the frame is a hand-off exactly like a pointer store. Arithmetic
; on the image (tag bits ORed in) is not derived: provenance dies there and
; the row stays.

declare noalias ptr @kzalloc(i64)


; The tagged publish: the allocation rides the caller's integer field.
define i32 @tagged_publish(ptr %m) {
entry:
  %tm = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %tm to i64
  %data = getelementptr i8, ptr %m, i64 8
  store i64 %i, ptr %data
  ret i32 0
}

; Control: the pointer stored directly, already a hand-off before this.
define i32 @direct_publish(ptr %m) {
entry:
  %tm = call noalias ptr @kzalloc(i64 32)
  %data = getelementptr i8, ptr %m, i64 8
  store ptr %tm, ptr %data
  ret i32 0
}

; The image stored into a local frame slot is not a publish: the frame dies.
define i32 @tagged_local() {
entry:
  %slot = alloca i64
  %tm = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %tm to i64
  store i64 %i, ptr %slot
  ret i32 0
}

; Tag bits ORed into the image: the reader masks them off, but the checker
; cannot see through the arithmetic, so the hand-off is not recognized and
; the row stays.
define i32 @tagged_masked(ptr %m) {
entry:
  %tm = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %tm to i64
  %j = or i64 %i, 1
  %data = getelementptr i8, ptr %m, i64 8
  store i64 %j, ptr %data
  ret i32 0
}

; The image stored into an owned heap object is containment: the holder's
; own leak claims, the contained root does not.
define i32 @tagged_contained() {
entry:
  %own = call noalias ptr @kzalloc(i64 32)
  %tm = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %tm to i64
  %slot = getelementptr i8, ptr %own, i64 8
  store i64 %i, ptr %slot
  ret i32 0
}
