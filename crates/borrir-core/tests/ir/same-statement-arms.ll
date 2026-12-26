; The kernel's alloc profiling (CONFIG_MEM_ALLOC_PROFILING) expands one `kzalloc`
; statement into two calls — the tagged one behind `mem_alloc_profiling_enabled()`,
; the plain one on the other arm — that share the statement's `!dbg` location and
; merge into one phi (`%fresh`). `__netif_set_xps_queue`'s map loop (net/core/dev.c)
; carries that phi around the loop: the loop's backedge makes each arm's block
; CFG-reachable from the other, so `null_tested_roots`' "another value after the
; allocation" guard would refuse the exit test of the loop-carried `%cur` and keep
; two leak rows for one allocation statement. Two calls that share a `!dbg`
; location are one statement's arms and never concurrently live, so the guard
; does not count one as the other's "other value".

declare noalias ptr @kzalloc(i64)
declare i1 @profiling()
declare i1 @more()

; Both arms of the one kzalloc statement: clean. The exit test of %cur
; decides both roots (the null arm owns nothing — no arm ran), and the
; merge's own null test decides them at the ENOMEM return.
define i32 @loop_same_statement(ptr %out) {
entry:
  br label %loop
loop:
  %cur = phi ptr [ null, %entry ], [ %pick, %merge ]
  %go = call i1 @more()
  br i1 %go, label %body, label %done
body:
  %have = icmp ne ptr %cur, null
  br i1 %have, label %keep, label %allocq
keep:
  br label %merge
allocq:
  %prof = call i1 @profiling()
  br i1 %prof, label %tagged, label %plain
tagged:
  %a = call noalias ptr @kzalloc(i64 8), !dbg !7
  br label %allocjoin
plain:
  %b = call noalias ptr @kzalloc(i64 8), !dbg !7
  br label %allocjoin
allocjoin:
  %fresh = phi ptr [ %a, %tagged ], [ %b, %plain ]
  %ok = icmp ne ptr %fresh, null
  br i1 %ok, label %merge, label %enomem
merge:
  %pick = phi ptr [ %cur, %keep ], [ %fresh, %allocjoin ]
  br label %loop
enomem:
  ret i32 -12
done:
  %nonnull = icmp ne ptr %cur, null
  br i1 %nonnull, label %use, label %none
use:
  store ptr %cur, ptr %out
  ret i32 0
none:
  ret i32 -1
}

; The same loop with the two calls at different locations — two statements,
; so a later iteration can run the second while the first is live: the exit
; test of %cur must not be taken as deciding either, and both rows stay.
define i32 @loop_two_statements(ptr %out) {
entry:
  br label %loop
loop:
  %cur = phi ptr [ null, %entry ], [ %pick, %merge ]
  %go = call i1 @more()
  br i1 %go, label %body, label %done
body:
  %have = icmp ne ptr %cur, null
  br i1 %have, label %keep, label %allocq
keep:
  br label %merge
allocq:
  %prof = call i1 @profiling()
  br i1 %prof, label %tagged, label %plain
tagged:
  %a = call noalias ptr @kzalloc(i64 8), !dbg !9
  br label %allocjoin
plain:
  %b = call noalias ptr @kzalloc(i64 8), !dbg !10
  br label %allocjoin
allocjoin:
  %fresh = phi ptr [ %a, %tagged ], [ %b, %plain ]
  %ok = icmp ne ptr %fresh, null
  br i1 %ok, label %merge, label %enomem
merge:
  %pick = phi ptr [ %cur, %keep ], [ %fresh, %allocjoin ]
  br label %loop
enomem:
  ret i32 -12
done:
  %nonnull = icmp ne ptr %cur, null
  br i1 %nonnull, label %use, label %none
use:
  store ptr %cur, ptr %out
  ret i32 0
none:
  ret i32 -1
}

; The one-statement loop without the publish: the refinement must not hand
; the allocation over, so the rows stay.
define i32 @loop_same_statement_leak(ptr %out) {
entry:
  br label %loop
loop:
  %cur = phi ptr [ null, %entry ], [ %pick, %merge ]
  %go = call i1 @more()
  br i1 %go, label %body, label %done
body:
  %have = icmp ne ptr %cur, null
  br i1 %have, label %keep, label %allocq
keep:
  br label %merge
allocq:
  %prof = call i1 @profiling()
  br i1 %prof, label %tagged, label %plain
tagged:
  %a = call noalias ptr @kzalloc(i64 8), !dbg !11
  br label %allocjoin
plain:
  %b = call noalias ptr @kzalloc(i64 8), !dbg !11
  br label %allocjoin
allocjoin:
  %fresh = phi ptr [ %a, %tagged ], [ %b, %plain ]
  %ok = icmp ne ptr %fresh, null
  br i1 %ok, label %merge, label %enomem
merge:
  %pick = phi ptr [ %cur, %keep ], [ %fresh, %allocjoin ]
  br label %loop
enomem:
  ret i32 -12
done:
  %nonnull = icmp ne ptr %cur, null
  br i1 %nonnull, label %use, label %none
use:
  ret i32 0
none:
  ret i32 -1
}

!7 = !DILocation(line: 42, scope: !8)
!8 = distinct !DISubprogram(name: "loop_same_statement", scope: !12, file: !12, line: 1, type: !13, spFlags: DISPFlagDefinition, unit: !14)
!9 = !DILocation(line: 42, scope: !15)
!10 = !DILocation(line: 43, scope: !15)
!11 = !DILocation(line: 42, scope: !16)
!15 = distinct !DISubprogram(name: "loop_two_statements", scope: !12, file: !12, line: 1, type: !13, spFlags: DISPFlagDefinition, unit: !14)
!16 = distinct !DISubprogram(name: "loop_same_statement_leak", scope: !12, file: !12, line: 1, type: !13, spFlags: DISPFlagDefinition, unit: !14)
!12 = !DIFile(filename: "same-statement-arms.c", directory: ".")
!13 = !DISubroutineType(types: !{null})
!14 = distinct !DICompileUnit(language: DW_LANG_C99, file: !12, producer: "borrir fixture", isOptimized: false, runtimeVersion: 0, emissionKind: FullDebug)
!llvm.dbg.cu = !{!14}
!17 = !{i32 7, !"Dwarf Version", i32 5}
!18 = !{i32 2, !"Debug Info Version", i32 3}
!llvm.module.flags = !{!17, !18}
