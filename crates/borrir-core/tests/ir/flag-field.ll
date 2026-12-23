; Flags loaded from a field of one object (docs/probes/guard.c): the guard is
; loaded and tested where the allocation happens and again where it is handed
; off. The field is stable across the interval — nothing between the loads can
; write it — so the two tests are one flag and the hand-off edge joins the
; non-allocating outcome. A writer in the interval retires the flag: which pair
; of loads a join needs is not known when the interval is checked, so one
; writer between any two of the field's tested loads retires it for all.

%struct.cfg = type { i32, ptr }
%struct.holder = type { ptr, ptr }
%struct.node = type { ptr, i32 }
%struct.arr = type { [4 x ptr] }

declare noalias ptr @kzalloc(i64)
declare void @free(ptr "borrir.free")
declare void @hand_off(ptr)
declare void @fill(ptr)
declare i1 @profiling()

; The shape of guard.c: the allocation is guarded by one test of the field and
; handed off under another. The store into the fresh allocation between the
; tests writes the node, not the object the base points to, and the call that
; may write between them is not one.
define void @field_flag_frees(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  %devp = getelementptr %struct.node, ptr %node, i32 0, i32 0
  store ptr %info, ptr %devp
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A store to the guard field between the tests can change what the second load
; reads, so the tests are not one flag and the node leaks on the false edge.
define void @store_between_keeps_report(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  store ptr null, ptr %f2
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A callee that may write the object breaks the interval: it can store to the
; guard field between the loads.
define void @mutate(ptr %p) {
entry:
  %f = getelementptr %struct.cfg, ptr %p, i32 0, i32 1
  store ptr null, ptr %f
  ret void
}

define void @mutating_callee_between_keeps_report(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  call void @mutate(ptr %info)
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; The second test reads a different field: no flag joins them.
define void @different_field_no_flag(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 0
  %l2 = load i32, ptr %f2
  %c2 = icmp ne i32 %l2, 0
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A variable index does not name a field, so the test cannot be a flag.
define void @variable_index_no_flag(ptr %info, i32 %i) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %f2 = getelementptr %struct.arr, ptr %info, i32 0, i32 0, i32 %i
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; The base is itself loaded (dev->udp_tunnel_nic_info): the register names its
; object, and a re-load of the same place between the tests can be another
; pointer to that object, so a store through it writes the guard field. The
; store here writes the same field of the same object, and the flag is
; retired.
define void @reload_writer_keeps_report(ptr %dev) {
entry:
  %dp = getelementptr %struct.holder, ptr %dev, i32 0, i32 0
  %info = load ptr, ptr %dp
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %dp2 = getelementptr %struct.holder, ptr %dev, i32 0, i32 0
  %info2 = load ptr, ptr %dp2
  %f2 = getelementptr %struct.cfg, ptr %info2, i32 0, i32 1
  store ptr null, ptr %f2
  %l2 = load ptr, ptr %f1
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A re-load from a different place of the same object holds a pointer to
; another object (dev->udp_tunnel_nic's, in the real code the current task):
; writing through it is apart from the guard field in the checker's discipline,
; and the flag holds.
define void @different_slot_store_ok(ptr %dev) {
entry:
  %dp = getelementptr %struct.holder, ptr %dev, i32 0, i32 0
  %info = load ptr, ptr %dp
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %op = getelementptr %struct.holder, ptr %dev, i32 0, i32 1
  %other = load ptr, ptr %op
  %of = getelementptr %struct.cfg, ptr %other, i32 0, i32 1
  store ptr null, ptr %of
  %l2 = load ptr, ptr %f1
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A store to the guard field after the second test, on the side the test takes,
; is outside the interval: the two loads already read the same value.
define void @writer_after_second_test_ok(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %merge

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %merge

merge:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  store ptr null, ptr %f2
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; The real shape's allocation is one of two (the alloc-tag check splits the
; call), merged by a phi; both are guarded by the first test and both are
; nothing on the second test's false edge.
define void @phi_two_allocs(ptr %dev) {
entry:
  %dp = getelementptr %struct.holder, ptr %dev, i32 0, i32 0
  %info = load ptr, ptr %dp
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  br i1 %c1, label %alloc, label %skip

alloc:
  %prof = call i1 @profiling()
  br i1 %prof, label %tracked, label %plain

tracked:
  %n1 = call noalias ptr @kzalloc(i64 8)
  br label %join

plain:
  %n2 = call noalias ptr @kzalloc(i64 8)
  br label %join

join:
  %phi = phi ptr [ %n1, %tracked ], [ %n2, %plain ]
  %f2 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l2 = load ptr, ptr %f2
  %c2 = icmp ne ptr %l2, null
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; Two loads of the field in one block are their own pair, and the block is its
; whole interval: the short way from one load to the other, or the long way
; through the loop and back, is not told apart here. With no writer between them
; the two tests are one flag, and the allocation guarded by the first owns
; nothing on the edge that takes the second's other side.
define void @same_block_pair_ok(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  %l2 = load ptr, ptr %f1
  %c2 = icmp ne ptr %l2, null
  br i1 %c1, label %alloc, label %free_test

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %free_test

free_test:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}

; A store between the two loads of one block retires the flag for both, so the
; node leaks on the edge the second test does not take.
define void @same_block_pair_store_keeps_report(ptr %info) {
entry:
  %f1 = getelementptr %struct.cfg, ptr %info, i32 0, i32 1
  %l1 = load ptr, ptr %f1
  %c1 = icmp ne ptr %l1, null
  store ptr null, ptr %f1
  %l2 = load ptr, ptr %f1
  %c2 = icmp ne ptr %l2, null
  br i1 %c1, label %alloc, label %free_test

alloc:
  %node = call noalias ptr @kzalloc(i64 8)
  br label %free_test

free_test:
  %phi = phi ptr [ %node, %alloc ], [ null, %entry ]
  br i1 %c2, label %use, label %skip

use:
  call void @free(ptr %phi)
  br label %skip

skip:
  ret void
}
