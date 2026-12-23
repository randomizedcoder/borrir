; Regression fixture: real clang output must borrow-check cleanly.
;
; The kernel's error bands: IS_ERR (`(unsigned long)p >= -4095`) and
; ZERO_OR_NULL_PTR (`<= 16`) test that an allocator returned an error pointer
; or the zero-size sentinel, which is not an allocation, so the error edge
; owns nothing. This was once reported as the allocation leaking on the error
; return.
;
; Regenerated with `clang -S -emit-llvm -O0 -Xclang -disable-O0-optnone v.c -o
; v.o0.ll && opt -passes='inferattrs,function(sroa,mem2reg),cgscc(function-attrs)'
; -S v.o0.ll -o clang-err-band.ll` from:
;
;   void *malloc(unsigned long n);
;
;   void *is_err_guard(unsigned long n) {
;       void *p = malloc(n);
;       if ((unsigned long)p >= (unsigned long)-4095)
;           return 0;
;       return p;
;   }
;
;   void *sentinel_guard(unsigned long n) {
;       void *p = malloc(n);
;       if ((unsigned long)p <= 16)
;           return 0;
;       return p;
;   }

; ModuleID = 'v.o0.ll'
source_filename = "v.c"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

; Function Attrs: mustprogress nofree noinline nounwind willreturn memory(inaccessiblemem: readwrite) uwtable
define dso_local noundef ptr @is_err_guard(i64 noundef %0) #0 {
  %2 = call ptr @malloc(i64 noundef %0) #2
  %3 = ptrtoint ptr %2 to i64
  %4 = icmp uge i64 %3, -4095
  br i1 %4, label %5, label %6

5:                                                ; preds = %1
  br label %7

6:                                                ; preds = %1
  br label %7

7:                                                ; preds = %6, %5
  %.0 = phi ptr [ null, %5 ], [ %2, %6 ]
  ret ptr %.0
}

; Function Attrs: mustprogress nofree nounwind willreturn allockind("alloc,uninitialized") allocsize(0) memory(inaccessiblemem: readwrite)
declare noalias noundef ptr @malloc(i64 noundef) #1

; Function Attrs: mustprogress nofree noinline nounwind willreturn memory(inaccessiblemem: readwrite) uwtable
define dso_local noundef ptr @sentinel_guard(i64 noundef %0) #0 {
  %2 = call ptr @malloc(i64 noundef %0) #2
  %3 = ptrtoint ptr %2 to i64
  %4 = icmp ule i64 %3, 16
  br i1 %4, label %5, label %6

5:                                                ; preds = %1
  br label %7

6:                                                ; preds = %1
  br label %7

7:                                                ; preds = %6, %5
  %.0 = phi ptr [ null, %5 ], [ %2, %6 ]
  ret ptr %.0
}

attributes #0 = { mustprogress nofree noinline nounwind willreturn memory(inaccessiblemem: readwrite) uwtable "frame-pointer"="all" "min-legal-vector-width"="0" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #1 = { mustprogress nofree nounwind willreturn allockind("alloc,uninitialized") allocsize(0) memory(inaccessiblemem: readwrite) "alloc-family"="malloc" "frame-pointer"="all" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #2 = { allocsize(0) }

!llvm.module.flags = !{!0, !1, !2, !3, !4}
!llvm.ident = !{!5}

!0 = !{i32 1, !"wchar_size", i32 4}
!1 = !{i32 8, !"PIC Level", i32 2}
!2 = !{i32 7, !"PIE Level", i32 2}
!3 = !{i32 7, !"uwtable", i32 2}
!4 = !{i32 7, !"frame-pointer", i32 2}
!5 = !{!"clang version 21.1.8"}
