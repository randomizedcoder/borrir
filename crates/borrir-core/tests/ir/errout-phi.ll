; The errout merge: the kernel's `goto errout` pattern folds its error arms
; into one `phi` (`em_meta_change`'s `%.055`, the error code) and branches on
; it before the return — `if (err && meta) meta_delete(meta)`. The join at
; the merge block reads (Live, Escaped, Null), settles on Live, and the
; err==0 edge to the return carries it — an edge only the published arm can
; take, since every other arm's error code is nonzero. The walk now records
; the phi's zero-ness as it crosses each edge (each incoming belongs to one
; predecessor) and refuses the hop its arm cannot take, so the claim's
; every-path cover holds and the merge artifact clears. The unknown control
; feeds one arm a register error code: no fact, the conservative walk, and
; the row stays — the arm really could take the err==0 edge with the
; allocation still live. The leak control discharges nothing and keeps its
; row.

declare noalias ptr @kzalloc(i64)
declare void @publish(ptr)
declare void @delete(ptr)

define i32 @errout_phi_publish(i1 %c) {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %have = icmp ne ptr %p, null
  br i1 %have, label %cont, label %errout
cont:
  br i1 %c, label %fail, label %win
fail:
  br label %errout
win:
  call void @publish(ptr %p)
  br label %errout
errout:
  %err = phi i32 [ -12, %entry ], [ -95, %fail ], [ 0, %win ]
  %m = phi ptr [ null, %entry ], [ %p, %fail ], [ %p, %win ]
  %z = icmp ne i32 %err, 0
  br i1 %z, label %cleanup, label %ret
cleanup:
  call void @delete(ptr %m)
  br label %ret
ret:
  ret i32 %err
}

; The same merge with an arm's error code a register: no zero-ness is
; recorded for it, so the err==0 hop stays walkable from that arm and the
; claim keeps its row — the arm could carry a zero with the allocation
; never published.
define i32 @errout_phi_unknown(i32 %err0, i1 %c) {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %have = icmp ne ptr %p, null
  br i1 %have, label %cont, label %errout
cont:
  br i1 %c, label %fail, label %win
fail:
  br label %errout
win:
  call void @publish(ptr %p)
  br label %errout
errout:
  %err = phi i32 [ -12, %entry ], [ %err0, %fail ], [ 0, %win ]
  %m = phi ptr [ null, %entry ], [ %p, %fail ], [ %p, %win ]
  %z = icmp ne i32 %err, 0
  br i1 %z, label %cleanup, label %ret
cleanup:
  call void @delete(ptr %m)
  br label %ret
ret:
  ret i32 %err
}

; Control: nothing discharges the allocation on any path, so the row stays.
define i32 @errout_phi_leak(i1 %c) {
entry:
  %p = call noalias ptr @kzalloc(i64 32)
  %have = icmp ne ptr %p, null
  br i1 %have, label %cont, label %errout
cont:
  br i1 %c, label %fail, label %win
fail:
  br label %errout
win:
  br label %errout
errout:
  %err = phi i32 [ -12, %entry ], [ -95, %fail ], [ 0, %win ]
  %z = icmp ne i32 %err, 0
  br i1 %z, label %cleanup, label %ret
cleanup:
  br label %ret
ret:
  ret i32 %err
}
