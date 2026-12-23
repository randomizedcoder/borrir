declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)
declare i1 @accept(ptr readonly)
declare i1 @again()

; Both alternatives leave the original allocation owned on failure.
define void @resize(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %b
a:
  %r = call ptr @realloc(ptr %p, i64 8)
  br label %join
b:
  %s = call ptr @realloc(ptr %p, i64 16)
  br label %join
join:
  %q = phi ptr [ %r, %a ], [ %s, %b ]
  %fail = icmp eq ptr %q, null
  br i1 %fail, label %out, label %ok
ok:
  call void @free(ptr %q)
  ret void
out:
  ret void
}

define void @resize_cleanup(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %b
a:
  %r = call ptr @realloc(ptr %p, i64 8)
  br label %join
b:
  %s = call ptr @realloc(ptr %p, i64 16)
  br label %join
join:
  %q = phi ptr [ %r, %a ], [ %s, %b ]
  %fail = icmp eq ptr %q, null
  br i1 %fail, label %out, label %ok
ok:
  call void @free(ptr %q)
  ret void
out:
  call void @free(ptr %p)
  ret void
}

; Failure preserves the previous hand-off to the caller.
define void @resize_escaped(i1 %c, ptr %slot) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr %slot
  br i1 %c, label %a, label %b
a:
  %r = call ptr @realloc(ptr %p, i64 8)
  br label %join
b:
  %s = call ptr @realloc(ptr %p, i64 16)
  br label %join
join:
  %q = phi ptr [ %r, %a ], [ %s, %b ]
  %fail = icmp eq ptr %q, null
  br i1 %fail, label %out, label %ok
ok:
  call void @free(ptr %q)
  ret void
out:
  ret void
}

; Keeping the old NULL on the first iteration leaks the fresh allocation.
define ptr @retry() {
entry:
  br label %loop
loop:
  %old = phi ptr [ null, %entry ], [ %selected, %retry ]
  %fresh = call noalias ptr @malloc(i64 8)
  %ok = call i1 @accept(ptr %fresh)
  br i1 %ok, label %take, label %join
take:
  br label %join
join:
  %selected = phi ptr [ %fresh, %take ], [ %old, %loop ]
  %failed = icmp eq ptr %selected, null
  br i1 %failed, label %fail, label %retry
retry:
  %more = call i1 @again()
  br i1 %more, label %loop, label %success
success:
  ret ptr %selected
fail:
  ret ptr null
}

; A NULL value can also be forwarded across the allocation without a loop.
define ptr @forwarded(i1 %x, i1 %y) {
entry:
  br i1 %x, label %bb1, label %bb2
bb1:
  br label %allocate
bb2:
  br label %allocate
allocate:
  %empty = phi ptr [ null, %bb1 ], [ null, %bb2 ]
  %p = call noalias ptr @malloc(i64 8)
  br i1 %y, label %keep, label %join
keep:
  br label %join
join:
  %q = phi ptr [ %p, %keep ], [ %empty, %allocate ]
  %failed = icmp eq ptr %q, null
  br i1 %failed, label %fail, label %success
success:
  ret ptr %q
fail:
  ret ptr null
}

; A skipped realloc must contribute the state of p on that path.
define void @mixed(i1 %c, ptr %slot) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %b
a:
  store ptr %p, ptr %slot
  %r = call ptr @realloc(ptr %p, i64 8)
  br label %join
b:
  %s = call ptr @malloc(i64 16)
  br label %join
join:
  %q = phi ptr [ %r, %a ], [ %s, %b ]
  %fail = icmp eq ptr %q, null
  br i1 %fail, label %out, label %ok
ok:
  store ptr %q, ptr %slot
  ret void
out:
  ret void
}

; The header phi still holds last iteration's pointer after a fresh allocation.
define ptr @previous(i1 %again) {
entry:
  br label %loop
loop:
  %old = phi ptr [ null, %entry ], [ %fresh, %next ]
  %fresh = call ptr @malloc(i64 8)
  %failed = icmp eq ptr %old, null
  br i1 %failed, label %fail, label %next
next:
  br i1 %again, label %loop, label %success
success:
  ret ptr %fresh
fail:
  ret ptr null
}

; Testing failure twice must not resurrect the original after cleanup.
define void @resize_twice(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %b
a:
  %r = call ptr @realloc(ptr %p, i64 8)
  br label %join
b:
  %s = call ptr @realloc(ptr %p, i64 16)
  br label %join
join:
  %q = phi ptr [ %r, %a ], [ %s, %b ]
  %fail = icmp eq ptr %q, null
  br i1 %fail, label %out, label %ok
ok:
  call void @free(ptr %q)
  ret void
out:
  call void @free(ptr %p)
  br i1 %fail, label %again, label %end
again:
  call void @free(ptr %p)
  br label %end
end:
  ret void
}
