target datalayout = "e-p:64:64-p1:32:32-p2:64:64-ni:3"

declare noalias ptr @malloc(i64)
declare void @free(ptr)

; Expected E0007 when keep is false and the allocation is lost.
define ptr @maybe_return(i1 %keep) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  br i1 %keep, label %return, label %discard
discard:
  br label %return
return:
  %pick = phi ptr [ %p, %entry ], [ null, %discard ]
  %i = ptrtoint ptr %pick to i64
  %q = inttoptr i64 %i to ptr
  ret ptr %q
}

; Control for maybe_return. Returning the phi directly reports E0007.
define ptr @maybe_return_direct(i1 %keep) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  br i1 %keep, label %return, label %discard
discard:
  br label %return
return:
  %pick = phi ptr [ %p, %entry ], [ null, %discard ]
  ret ptr %pick
}

; Expected W0001 for truncation and E0007 for the original allocation.
define ptr addrspace(1) @trunc() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr addrspace(1)
  ret ptr addrspace(1) %q
}

; The current pointer is freed exactly once. The copy must not cause E0002.
define void @replace(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %change, label %join
change:
  call void @free(ptr %p)
  %r = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %q = phi ptr [ %p, %entry ], [ %r, %change ]
  %i = ptrtoint ptr %q to i64
  %v = inttoptr i64 %i to ptr
  call void @free(ptr %v)
  ret void
}

; Control for replace. Freeing the phi directly is clean.
define void @replace_direct(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %change, label %join
change:
  call void @free(ptr %p)
  %r = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %q = phi ptr [ %p, %entry ], [ %r, %change ]
  call void @free(ptr %q)
  ret void
}

; The allocation is freed on success. The NULL edge owns nothing.
define void @copynull() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %i = ptrtoint ptr %p to i64
  %v = inttoptr i64 %i to ptr
  %fail = icmp eq ptr %v, null
  br i1 %fail, label %out, label %ok
ok:
  call void @free(ptr %v)
  ret void
out:
  ret void
}

; A lossless copy of a 32-bit pointer may pass through i32.
define ptr addrspace(1) @small(ptr addrspace(1) %p) {
entry:
  %i = ptrtoint ptr addrspace(1) %p to i32
  %q = inttoptr i32 %i to ptr addrspace(1)
  ret ptr addrspace(1) %q
}

; Even with equal widths, different address spaces do not prove identity.
define ptr @other_space(ptr addrspace(2) %p) {
entry:
  %i = ptrtoint ptr addrspace(2) %p to i64
  %q = inttoptr i64 %i to ptr
  ret ptr %q
}

define ptr addrspace(3) @non_integral(ptr addrspace(3) %p) {
entry:
  %i = ptrtoint ptr addrspace(3) %p to i64
  %q = inttoptr i64 %i to ptr addrspace(3)
  ret ptr addrspace(3) %q
}

; Each phi operand may itself be a copy.
define void @copied_operand(i1 %c) {
entry:
  br i1 %c, label %alloc, label %join
alloc:
  %p = call ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  br label %join
join:
  %m = phi ptr [ %q, %alloc ], [ null, %entry ]
  %failed = icmp eq ptr %m, null
  br i1 %failed, label %out, label %drop
drop:
  call void @free(ptr %m)
  br label %out
out:
  ret void
}
