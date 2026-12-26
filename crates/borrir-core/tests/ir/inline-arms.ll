; The kernel's inlined allocation arms: one `kzalloc_node` statement expands
; into six calls — the alloc-profiling `if` times the size split — whose `!dbg`
; locations differ per inline line (`_kmalloc_node_noprof`'s large/cache/plain
; arms) and whose outermost `DILocation` LLVM emits twice, a `distinct` copy
; per profiling arm with identical content. The raw ids therefore never group
; the arms, so a loop backedge that makes each arm's block CFG-reachable from
; the other makes `null_tested_roots`' "another value after the allocation"
; guard refuse the merge phi's null test (`flow_limit_cpu_sysctl`'s
; `%.0360 = phi [%242,…],[%382,…]` in net/core/sysctl_net_core.c).
;
; Sameness is decided by the statement the inline chain ends at — the
; outermost frame's `(line, column, scope)` — so the two `distinct` copies of
; one statement location group as one statement and the null test decides the
; arms' roots: the failed-allocation arm refines them to NULL and the
; publish's escape survives the join. The loop's own exit is sound too: it is
; taken only when the loop condition is false, which excludes the body (and
; so every allocation) entirely — the flag-guard refinement.
;
; `inline_arms_leak` adds an exit from the loop body that is taken while the
; arms' merge is non-NULL and before the publish, so the root is live at the
; return and every arm keeps its row. `inline_two_statements` chains the
; second group to a different statement (a different line), so the guard
; refuses as before and both statements keep their rows.

declare noalias ptr @kzalloc(i64)

; The witnessed shape: four arms, two profiling groups chained to two
; `distinct` copies of one statement location.
define i32 @inline_arms_loop(ptr %holder, i1 %go, i1 %prof, i1 %big) {
entry:
  %slot = getelementptr i8, ptr %holder, i64 8
  br label %head
head:
  br i1 %go, label %body, label %done
body:
  br i1 %prof, label %tagged, label %plain
tagged:
  br i1 %big, label %tbig, label %tsmall
tbig:
  %a1 = call noalias ptr @kzalloc(i64 32), !dbg !10
  br label %tjoin
tsmall:
  %a2 = call noalias ptr @kzalloc(i64 8), !dbg !14
  br label %tjoin
tjoin:
  %tag = phi ptr [ %a1, %tbig ], [ %a2, %tsmall ]
  br label %merge
plain:
  br i1 %big, label %pbig, label %psmall
pbig:
  %a3 = call noalias ptr @kzalloc(i64 32), !dbg !11
  br label %pjoin
psmall:
  %a4 = call noalias ptr @kzalloc(i64 8), !dbg !17
  br label %pjoin
pjoin:
  %pln = phi ptr [ %a3, %pbig ], [ %a4, %psmall ]
  br label %merge
merge:
  %item = phi ptr [ %tag, %tjoin ], [ %pln, %pjoin ]
  %have = icmp ne ptr %item, null
  br i1 %have, label %use, label %enomem
use:
  store ptr %item, ptr %slot
  br label %head
enomem:
  br label %done
done:
  ret i32 0
}

; The same shape with an exit from the body before the publish: the root is
; live on that arm and every arm leaks.
define i32 @inline_arms_leak(ptr %holder, i1 %go, i1 %prof, i1 %big, i1 %other) {
entry:
  br label %head
head:
  br i1 %go, label %body, label %done
body:
  br i1 %prof, label %tagged, label %plain
tagged:
  br i1 %big, label %tbig, label %tsmall
tbig:
  %b1 = call noalias ptr @kzalloc(i64 32), !dbg !30
  br label %tjoin
tsmall:
  %b2 = call noalias ptr @kzalloc(i64 8), !dbg !34
  br label %tjoin
tjoin:
  %tag = phi ptr [ %b1, %tbig ], [ %b2, %tsmall ]
  br label %merge
plain:
  br i1 %big, label %pbig, label %psmall
pbig:
  %b3 = call noalias ptr @kzalloc(i64 32), !dbg !31
  br label %pjoin
psmall:
  %b4 = call noalias ptr @kzalloc(i64 8), !dbg !35
  br label %pjoin
pjoin:
  %pln = phi ptr [ %b3, %pbig ], [ %b4, %psmall ]
  br label %merge
merge:
  %item = phi ptr [ %tag, %tjoin ], [ %pln, %pjoin ]
  %have = icmp ne ptr %item, null
  br i1 %have, label %live, label %enomem
live:
  br i1 %other, label %done, label %use
use:
  br label %head
enomem:
  br label %done
done:
  ret i32 0
}

; The second group chains to a different statement: the guard refuses the
; merge's null test and both statements keep their rows.
define i32 @inline_two_statements(ptr %holder, i1 %go, i1 %prof, i1 %big) {
entry:
  %slot = getelementptr i8, ptr %holder, i64 8
  br label %head
head:
  br i1 %go, label %body, label %done
body:
  br i1 %prof, label %tagged, label %plain
tagged:
  br i1 %big, label %tbig, label %tsmall
tbig:
  %c1 = call noalias ptr @kzalloc(i64 32), !dbg !10
  br label %tjoin
tsmall:
  %c2 = call noalias ptr @kzalloc(i64 8), !dbg !14
  br label %tjoin
tjoin:
  %tag = phi ptr [ %c1, %tbig ], [ %c2, %tsmall ]
  br label %merge
plain:
  br i1 %big, label %pbig, label %psmall
pbig:
  %c3 = call noalias ptr @kzalloc(i64 32), !dbg !21
  br label %pjoin
psmall:
  %c4 = call noalias ptr @kzalloc(i64 8), !dbg !22
  br label %pjoin
pjoin:
  %pln = phi ptr [ %c3, %pbig ], [ %c4, %psmall ]
  br label %merge
merge:
  %item = phi ptr [ %tag, %tjoin ], [ %pln, %pjoin ]
  %have = icmp ne ptr %item, null
  br i1 %have, label %use, label %enomem
use:
  store ptr %item, ptr %slot
  br label %head
enomem:
  br label %done
done:
  ret i32 0
}

; The inlined callee's inline lines, statement copy 1 (line 7):
!10 = !DILocation(line: 11, column: 9, scope: !15, inlinedAt: !12)
!14 = !DILocation(line: 15, column: 9, scope: !15, inlinedAt: !12)
; The same inline lines, statement copy 2 — distinct id, identical content:
!11 = !DILocation(line: 11, column: 9, scope: !15, inlinedAt: !13)
!17 = !DILocation(line: 15, column: 9, scope: !15, inlinedAt: !13)
!12 = distinct !DILocation(line: 7, column: 3, scope: !16)
!13 = distinct !DILocation(line: 7, column: 3, scope: !16)
; The leak control's own chain (the same shape, its own copies):
!30 = !DILocation(line: 11, column: 9, scope: !15, inlinedAt: !32)
!34 = !DILocation(line: 15, column: 9, scope: !15, inlinedAt: !32)
!31 = !DILocation(line: 11, column: 9, scope: !15, inlinedAt: !33)
!35 = !DILocation(line: 15, column: 9, scope: !15, inlinedAt: !33)
!32 = distinct !DILocation(line: 7, column: 3, scope: !36)
!33 = distinct !DILocation(line: 7, column: 3, scope: !36)
; The two-statements control: the second group chains to line 9, a different
; statement of its own caller.
!21 = !DILocation(line: 11, column: 9, scope: !15, inlinedAt: !19)
!22 = !DILocation(line: 15, column: 9, scope: !15, inlinedAt: !19)
!19 = distinct !DILocation(line: 9, column: 3, scope: !20)
!15 = distinct !DISubprogram(name: "_kmalloc_noprof", scope: !18, file: !18, line: 1, type: !40, spFlags: DISPFlagDefinition, unit: !24)
!16 = distinct !DISubprogram(name: "inline_arms_loop", scope: !18, file: !18, line: 1, type: !40, spFlags: DISPFlagDefinition, unit: !24)
!36 = distinct !DISubprogram(name: "inline_arms_leak", scope: !18, file: !18, line: 1, type: !40, spFlags: DISPFlagDefinition, unit: !24)
!20 = distinct !DISubprogram(name: "inline_two_statements", scope: !18, file: !18, line: 1, type: !40, spFlags: DISPFlagDefinition, unit: !24)
!40 = !DISubroutineType(types: !{null})
!18 = !DIFile(filename: "inline-arms.c", directory: ".")
!24 = distinct !DICompileUnit(language: DW_LANG_C99, file: !18, producer: "borrir fixture", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)
!llvm.dbg.cu = !{!24}
!25 = !{i32 7, !"Dwarf Version", i32 5}
!26 = !{i32 2, !"Debug Info Version", i32 3}
!llvm.module.flags = !{!25, !26}
