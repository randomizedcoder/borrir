; Regression fixture: real clang output must borrow-check cleanly with
; --escape-on-call. The default options keep reporting the leak (the flag
; is what reads "the callee may keep the address" as a hand-off), so this
; fixture is pinned in tests/ownership.rs rather than examples/regressions,
; which the flake check runs without the flag.
;
; The kernel's fill(&p) shape (rt6_insert_exception's distilled probe): the
; local's address is passed to a callee that may keep it, then reloaded,
; NULL-tested and freed through the reload. The reload of a passed-on slot
; names no root, so the free through the reload frees nothing, and the
; stored pointer used to leak at the return.
;
; Regenerated with `clang -S -emit-llvm -O0 -Xclang -disable-O0-optnone v.c -o
; v.o0.ll && opt -passes='inferattrs,function(sroa,mem2reg),cgscc(function-attrs)'
; -S v.o0.ll -o clang-captured-slot.ll` from:
;
;   void *malloc(unsigned long n);
;   void free(void *p);
;   void fill(void **res, unsigned long n);
;
;   int reload_null_test(unsigned long n) {
;       void *local = malloc(n);
;       if (!local)
;           return -1;
;       fill(&local, n);
;       if (local)
;           free(local);
;       return 0;
;   }
; ModuleID = 'v.o0.ll'
source_filename = "v.c"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

; Function Attrs: noinline nounwind uwtable
define dso_local noundef i32 @reload_null_test(i64 noundef %0) #0 {
  %2 = alloca ptr, align 8
  %3 = call ptr @malloc(i64 noundef %0) #4
  store ptr %3, ptr %2, align 8
  %4 = load ptr, ptr %2, align 8
  %5 = icmp ne ptr %4, null
  br i1 %5, label %7, label %6

6:                                                ; preds = %1
  br label %13

7:                                                ; preds = %1
  call void @fill(ptr noundef %2, i64 noundef %0)
  %8 = load ptr, ptr %2, align 8
  %9 = icmp ne ptr %8, null
  br i1 %9, label %10, label %12

10:                                               ; preds = %7
  %11 = load ptr, ptr %2, align 8
  call void @free(ptr noundef %11)
  br label %12

12:                                               ; preds = %10, %7
  br label %13

13:                                               ; preds = %12, %6
  %.0 = phi i32 [ 0, %12 ], [ -1, %6 ]
  ret i32 %.0
}

; Function Attrs: mustprogress nofree nounwind willreturn allockind("alloc,uninitialized") allocsize(0) memory(inaccessiblemem: readwrite)
declare noalias noundef ptr @malloc(i64 noundef) #1

declare void @fill(ptr noundef, i64 noundef) #2

; Function Attrs: mustprogress nounwind willreturn allockind("free") memory(argmem: readwrite, inaccessiblemem: readwrite)
declare void @free(ptr allocptr noundef captures(none)) #3

attributes #0 = { noinline nounwind uwtable "frame-pointer"="all" "min-legal-vector-width"="0" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #1 = { mustprogress nofree nounwind willreturn allockind("alloc,uninitialized") allocsize(0) memory(inaccessiblemem: readwrite) "alloc-family"="malloc" "frame-pointer"="all" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #2 = { "frame-pointer"="all" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #3 = { mustprogress nounwind willreturn allockind("free") memory(argmem: readwrite, inaccessiblemem: readwrite) "alloc-family"="malloc" "frame-pointer"="all" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #4 = { allocsize(0) }

!llvm.module.flags = !{!0, !1, !2, !3, !4}
!llvm.ident = !{!5}

!0 = !{i32 1, !"wchar_size", i32 4}
!1 = !{i32 8, !"PIC Level", i32 2}
!2 = !{i32 7, !"PIE Level", i32 2}
!3 = !{i32 7, !"uwtable", i32 2}
!4 = !{i32 7, !"frame-pointer", i32 2}
!5 = !{!"clang version 21.1.8"}
