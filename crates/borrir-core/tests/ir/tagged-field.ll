; The kernel's tagged-pointer publish (net/sched/em_text.c em_text_change,
; em_canid.c em_canid_change): the container's field is an integer
; (`m->data = (unsigned long) tm`), so the store's value is a `ptrtoint`
; result, not a pointer. `ptrtoint` keeps the pointer's provenance — the
; integer image still names its allocation — so the store into memory that
; outlives the frame is a hand-off exactly like a pointer store, and so does
; the tag `or` on the image (`or i64 %i, 1`): one side carries provenance,
; the other is an integer with none, so the result is the same pointer with
; tag bits set. ORing two images together mixes pointers: provenance dies
; there and the row stays.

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

; Tag bits ORed into the image: the result is the same pointer with tag
; bits set, and the tag fits bits the allocation's own alignment keeps zero
; (the kernel's `tag_ptr |= (ilog2(mask) + 1)`, `first | 1` markers), so the
; publish is a hand-off exactly like the bare image's.
define i32 @tagged_or(ptr %m) {
entry:
  %tm = call noalias ptr @kzalloc(i64 32)
  %i = ptrtoint ptr %tm to i64
  %j = or i64 %i, 1
  %data = getelementptr i8, ptr %m, i64 8
  store i64 %j, ptr %data
  ret i32 0
}

; Control: ORing two images together mixes pointers, so provenance dies and
; the row stays.
define i32 @tagged_or_two_images(ptr %m) {
entry:
  %t1 = call noalias ptr @kzalloc(i64 32)
  %t2 = call noalias ptr @kzalloc(i64 32)
  %i1 = ptrtoint ptr %t1 to i64
  %i2 = ptrtoint ptr %t2 to i64
  %j = or i64 %i1, %i2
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
