; The stale parent: a container whose defining block re-executes in a loop
; holds a child from an earlier iteration, and the container's
; failed-allocation arm is the only ret view that still carries the child.
; `held_roots` counts a NULL parent as never having been there, which
; claims the child on that arm — but the parent's register is NULL this
; iteration while the child sits in the object the path handed off in the
; earlier one (`unix_domain_find`'s kstrdup under the auth-domain loop,
; where the kmalloc arms' failed-allocation arm is the only view still
; carrying it). The join of both iterations cannot say the child lost its
; holder, so no leak is claimed from the NULL parent alone. The control
; never stores its child, so the child is plain live at the arm and keeps
; its row.

declare noalias ptr @kzalloc(i64)
declare ptr @take(ptr, ptr)

define i32 @stale_parent_child(i1 %go) {
entry:
  br label %head
head:
  br i1 %go, label %body, label %done
body:
  %p = call noalias ptr @kzalloc(i64 32)
  %have = icmp ne ptr %p, null
  br i1 %have, label %use, label %enomem
use:
  %c = call noalias ptr @kzalloc(i64 8)
  %f = getelementptr i8, ptr %p, i64 8
  store ptr %c, ptr %f
  %r = call ptr @take(ptr null, ptr %p)
  br label %head
enomem:
  br label %done
done:
  ret i32 0
}

define i32 @stale_parent_live_child(i1 %go) {
entry:
  br label %head
head:
  br i1 %go, label %body, label %done
body:
  %p = call noalias ptr @kzalloc(i64 32)
  %have = icmp ne ptr %p, null
  br i1 %have, label %use, label %enomem
use:
  %c = call noalias ptr @kzalloc(i64 8)
  %r = call ptr @take(ptr null, ptr %p)
  br label %head
enomem:
  br label %done
done:
  ret i32 0
}
