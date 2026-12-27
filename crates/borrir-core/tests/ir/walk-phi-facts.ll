; The allocation's own null test decides the loop-carried `phi` that
; merges it with the list's initial NULL. `load_good_table` (`nstat`)
; builds the list with `db = n` and republishes every node into the
; global `kern_db` in a second loop; the leak walk from the `malloc` to
; the return has to refute that loop's exit (`%.1 == null`) on the paths
; that never entered the publish block. The walk records the null test's
; NonZero decision for the `malloc` result on the only live arm, the
; backedge arm of the list `phi` resolves through that recorded fact, and
; the exit's null test contradicts it. The old walk refused to resolve a
; register arm ("names an unknown value; the arm records nothing"), so
; the exit stayed walkable and the row fired.
;
; The control drops the null test alone: with no recorded fact for the
; `malloc` result, the walk cannot decide the list `phi`, and the row
; stays — the exit is genuinely indistinguishable from a leak to the
; walk without the fact.
;
; The first loop's exit is a call's result, not a parameter: a parameter
; branch is a flag the allocation is guarded by (`FlagGuards`), and the
; exit edge would mark the allocation never-allocated there — the
; `nstat` shape reads until a call says stop.

@g = global ptr null

declare noalias ptr @malloc(i64)
declare ptr @next()

%struct.s = type { ptr }

; `load_good_table`'s shape: the list is built with the allocation, then
; every node is republished into the global in the second loop. Clean:
; the exit that avoids the publish requires the list phi to be NULL,
; which contradicts the null test's recorded NonZero.
define void @loop_publish() {
entry:
  br label %head
head:
  %.0 = phi ptr [ null, %entry ], [ %n, %link ]
  %nx = call ptr @next()
  %more = icmp ne ptr %nx, null
  br i1 %more, label %body, label %list
body:
  %n = call noalias ptr @malloc(i64 32)
  %null = icmp eq ptr %n, null
  br i1 %null, label %dead, label %link
dead:
  br label %out
link:
  %next = getelementptr inbounds %struct.s, ptr %n, i32 0, i32 0
  store ptr %.0, ptr %next
  br label %head
list:
  br label %walk
walk:
  %.1 = phi ptr [ %.0, %list ], [ %loaded, %pub ]
  %done = icmp eq ptr %.1, null
  br i1 %done, label %out, label %pub
pub:
  store ptr %.1, ptr @g
  %fld = getelementptr inbounds %struct.s, ptr %.1, i32 0, i32 0
  %loaded = load ptr, ptr %fld
  br label %walk
out:
  ret void
}

; The control: no null test of the allocation, so nothing records the
; list phi's zero-ness and the exit stays walkable — the row fires.
define void @loop_publish_untested() {
entry:
  br label %head
head:
  %.0 = phi ptr [ null, %entry ], [ %n, %link ]
  %nx = call ptr @next()
  %more = icmp ne ptr %nx, null
  br i1 %more, label %body, label %list
body:
  %n = call noalias ptr @malloc(i64 32)
  br label %link
link:
  %next = getelementptr inbounds %struct.s, ptr %n, i32 0, i32 0
  store ptr %.0, ptr %next
  br label %head
list:
  br label %walk
walk:
  %.1 = phi ptr [ %.0, %list ], [ %loaded, %pub ]
  %done = icmp eq ptr %.1, null
  br i1 %done, label %out, label %pub
pub:
  store ptr %.1, ptr @g
  %fld = getelementptr inbounds %struct.s, ptr %.1, i32 0, i32 0
  %loaded = load ptr, ptr %fld
  br label %walk
out:
  ret void
}
