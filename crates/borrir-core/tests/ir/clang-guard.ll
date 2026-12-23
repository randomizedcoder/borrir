; ModuleID = 'guard.o0.ll'
source_filename = "guard.c"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

%struct.info = type { i32, ptr }
%struct.node = type { ptr, %struct.list_head }
%struct.list_head = type { ptr, ptr }
%struct.shared = type { %struct.list_head, ptr }
%struct.net_device = type { i32, ptr }

; Function Attrs: noinline nounwind uwtable
define dso_local noundef i32 @register_thing(ptr noundef %0, ptr noundef %1, i32 noundef %2) #0 !dbg !10 {
  %4 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !13
  %5 = load ptr, ptr %4, align 8, !dbg !13
  %6 = icmp ne ptr %5, null, !dbg !14
  br i1 %6, label %7, label %13, !dbg !14

7:                                                ; preds = %3
  %8 = call ptr @kzalloc(i64 noundef 24), !dbg !15
  %9 = icmp ne ptr %8, null, !dbg !16
  br i1 %9, label %11, label %10, !dbg !17

10:                                               ; preds = %7
  br label %63, !dbg !18

11:                                               ; preds = %7
  %12 = getelementptr inbounds nuw %struct.node, ptr %8, i32 0, i32 0, !dbg !19
  store ptr %0, ptr %12, align 8, !dbg !20
  br label %13, !dbg !21

13:                                               ; preds = %11, %3
  %.022 = phi ptr [ %8, %11 ], [ null, %3 ], !dbg !22
  %14 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !23
  %15 = load ptr, ptr %14, align 8, !dbg !23
  %16 = icmp ne ptr %15, null, !dbg !24
  br i1 %16, label %17, label %28, !dbg !25

17:                                               ; preds = %13
  %18 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !26
  %19 = load ptr, ptr %18, align 8, !dbg !26
  %20 = getelementptr inbounds nuw %struct.shared, ptr %19, i32 0, i32 1, !dbg !27
  %21 = load ptr, ptr %20, align 8, !dbg !27
  %22 = icmp ne ptr %21, null, !dbg !28
  br i1 %22, label %23, label %28, !dbg !25

23:                                               ; preds = %17
  %24 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !29
  %25 = load ptr, ptr %24, align 8, !dbg !29
  %26 = getelementptr inbounds nuw %struct.shared, ptr %25, i32 0, i32 1, !dbg !30
  %27 = load ptr, ptr %26, align 8, !dbg !30
  br label %33, !dbg !31

28:                                               ; preds = %17, %13
  %29 = call ptr @utn_alloc(ptr noundef %1, i32 noundef %2), !dbg !32
  %30 = icmp ne ptr %29, null, !dbg !33
  br i1 %30, label %32, label %31, !dbg !34

31:                                               ; preds = %28
  call void @kfree(ptr noundef %.022), !dbg !35
  br label %63, !dbg !36

32:                                               ; preds = %28
  br label %33

33:                                               ; preds = %32, %23
  %.0 = phi ptr [ %27, %23 ], [ %29, %32 ], !dbg !22
  %34 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !37
  %35 = load ptr, ptr %34, align 8, !dbg !37
  %36 = icmp ne ptr %35, null, !dbg !38
  br i1 %36, label %37, label %55, !dbg !38

37:                                               ; preds = %33
  %38 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !39
  %39 = load ptr, ptr %38, align 8, !dbg !39
  %40 = getelementptr inbounds nuw %struct.shared, ptr %39, i32 0, i32 1, !dbg !40
  %41 = load ptr, ptr %40, align 8, !dbg !40
  %42 = icmp ne ptr %41, null, !dbg !41
  br i1 %42, label %50, label %43, !dbg !42

43:                                               ; preds = %37
  %44 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !43
  %45 = load ptr, ptr %44, align 8, !dbg !43
  %46 = getelementptr inbounds nuw %struct.shared, ptr %45, i32 0, i32 0, !dbg !44
  call void @init_list(ptr noundef %46), !dbg !45
  %47 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !46
  %48 = load ptr, ptr %47, align 8, !dbg !46
  %49 = getelementptr inbounds nuw %struct.shared, ptr %48, i32 0, i32 1, !dbg !47
  store ptr %.0, ptr %49, align 8, !dbg !48
  br label %50, !dbg !49

50:                                               ; preds = %43, %37
  %51 = getelementptr inbounds nuw %struct.node, ptr %.022, i32 0, i32 1, !dbg !50
  %52 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 1, !dbg !51
  %53 = load ptr, ptr %52, align 8, !dbg !51
  %54 = getelementptr inbounds nuw %struct.shared, ptr %53, i32 0, i32 0, !dbg !52
  call void @list_add_tail(ptr noundef %51, ptr noundef %54), !dbg !53
  br label %55, !dbg !54

55:                                               ; preds = %50, %33
  %56 = getelementptr inbounds nuw %struct.net_device, ptr %0, i32 0, i32 1, !dbg !55
  store ptr %.0, ptr %56, align 8, !dbg !56
  %57 = getelementptr inbounds nuw %struct.info, ptr %1, i32 0, i32 0, !dbg !57
  %58 = load i32, ptr %57, align 8, !dbg !57
  %59 = and i32 %58, 1, !dbg !58
  %60 = icmp ne i32 %59, 0, !dbg !58
  br i1 %60, label %62, label %61, !dbg !59

61:                                               ; preds = %55
  call void @get_rx(ptr noundef %0), !dbg !60
  br label %62, !dbg !60

62:                                               ; preds = %61, %55
  br label %63, !dbg !61

63:                                               ; preds = %62, %31, %10
  %.023 = phi i32 [ 0, %62 ], [ -12, %31 ], [ -12, %10 ], !dbg !22
  ret i32 %.023, !dbg !62
}

declare noalias ptr @kzalloc(i64 noundef) #1

declare noalias ptr @utn_alloc(ptr noundef, i32 noundef) #1

declare void @kfree(ptr "borrir.free" noundef) #1

declare void @init_list(ptr noundef) #1

declare void @list_add_tail(ptr noundef, ptr noundef) #1

declare void @get_rx(ptr noundef) #1

attributes #0 = { noinline nounwind uwtable "frame-pointer"="all" "min-legal-vector-width"="0" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }
attributes #1 = { "frame-pointer"="all" "no-trapping-math"="true" "stack-protector-buffer-size"="8" "target-cpu"="x86-64" "target-features"="+cmov,+cx8,+fxsr,+mmx,+sse,+sse2,+x87" "tune-cpu"="generic" }

!llvm.dbg.cu = !{!0}
!llvm.module.flags = !{!2, !3, !4, !5, !6, !7, !8}
!llvm.ident = !{!9}

!0 = distinct !DICompileUnit(language: DW_LANG_C11, file: !1, producer: "clang version 21.1.8", isOptimized: false, runtimeVersion: 0, emissionKind: LineTablesOnly, splitDebugInlining: false, nameTableKind: None)
!1 = !DIFile(filename: "guard.c", directory: "/tmp/k3", checksumkind: CSK_MD5, checksum: "f114197ac60f000373e27522c6253de0")
!2 = !{i32 7, !"Dwarf Version", i32 5}
!3 = !{i32 2, !"Debug Info Version", i32 3}
!4 = !{i32 1, !"wchar_size", i32 4}
!5 = !{i32 8, !"PIC Level", i32 2}
!6 = !{i32 7, !"PIE Level", i32 2}
!7 = !{i32 7, !"uwtable", i32 2}
!8 = !{i32 7, !"frame-pointer", i32 2}
!9 = !{!"clang version 21.1.8"}
!10 = distinct !DISubprogram(name: "register_thing", scope: !1, file: !1, line: 24, type: !11, scopeLine: 25, flags: DIFlagPrototyped, spFlags: DISPFlagDefinition, unit: !0)
!11 = !DISubroutineType(types: !12)
!12 = !{}
!13 = !DILocation(line: 29, column: 15, scope: !10)
!14 = !DILocation(line: 29, column: 9, scope: !10)
!15 = !DILocation(line: 30, column: 16, scope: !10)
!16 = !DILocation(line: 31, column: 14, scope: !10)
!17 = !DILocation(line: 31, column: 13, scope: !10)
!18 = !DILocation(line: 32, column: 13, scope: !10)
!19 = !DILocation(line: 33, column: 15, scope: !10)
!20 = !DILocation(line: 33, column: 19, scope: !10)
!21 = !DILocation(line: 34, column: 5, scope: !10)
!22 = !DILocation(line: 0, scope: !10)
!23 = !DILocation(line: 36, column: 15, scope: !10)
!24 = !DILocation(line: 36, column: 9, scope: !10)
!25 = !DILocation(line: 36, column: 22, scope: !10)
!26 = !DILocation(line: 36, column: 31, scope: !10)
!27 = !DILocation(line: 36, column: 39, scope: !10)
!28 = !DILocation(line: 36, column: 25, scope: !10)
!29 = !DILocation(line: 37, column: 21, scope: !10)
!30 = !DILocation(line: 37, column: 29, scope: !10)
!31 = !DILocation(line: 38, column: 5, scope: !10)
!32 = !DILocation(line: 39, column: 15, scope: !10)
!33 = !DILocation(line: 40, column: 14, scope: !10)
!34 = !DILocation(line: 40, column: 13, scope: !10)
!35 = !DILocation(line: 41, column: 13, scope: !10)
!36 = !DILocation(line: 42, column: 13, scope: !10)
!37 = !DILocation(line: 46, column: 15, scope: !10)
!38 = !DILocation(line: 46, column: 9, scope: !10)
!39 = !DILocation(line: 47, column: 20, scope: !10)
!40 = !DILocation(line: 47, column: 28, scope: !10)
!41 = !DILocation(line: 47, column: 14, scope: !10)
!42 = !DILocation(line: 47, column: 13, scope: !10)
!43 = !DILocation(line: 48, column: 30, scope: !10)
!44 = !DILocation(line: 48, column: 38, scope: !10)
!45 = !DILocation(line: 48, column: 13, scope: !10)
!46 = !DILocation(line: 49, column: 19, scope: !10)
!47 = !DILocation(line: 49, column: 27, scope: !10)
!48 = !DILocation(line: 49, column: 32, scope: !10)
!49 = !DILocation(line: 50, column: 9, scope: !10)
!50 = !DILocation(line: 51, column: 30, scope: !10)
!51 = !DILocation(line: 51, column: 43, scope: !10)
!52 = !DILocation(line: 51, column: 51, scope: !10)
!53 = !DILocation(line: 51, column: 9, scope: !10)
!54 = !DILocation(line: 52, column: 5, scope: !10)
!55 = !DILocation(line: 54, column: 10, scope: !10)
!56 = !DILocation(line: 54, column: 25, scope: !10)
!57 = !DILocation(line: 56, column: 17, scope: !10)
!58 = !DILocation(line: 56, column: 23, scope: !10)
!59 = !DILocation(line: 56, column: 9, scope: !10)
!60 = !DILocation(line: 57, column: 9, scope: !10)
!61 = !DILocation(line: 59, column: 5, scope: !10)
!62 = !DILocation(line: 60, column: 1, scope: !10)
