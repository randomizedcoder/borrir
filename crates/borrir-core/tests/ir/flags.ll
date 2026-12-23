declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @guarded(i8 %on, i1 %found) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  br i1 %found, label %match, label %out
match:
  %c2 = icmp ne i8 %on, 0
  br i1 %c2, label %drop, label %del
drop:
  call void @free(ptr %merged)
  ret i32 1
del:
  ret i32 0
out:
  call void @free(ptr %merged)
  ret i32 2
}

define i32 @widened(i8 %on) {
entry:
  %w = zext i8 %on to i32
  %c = icmp ne i32 %w, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %z = icmp eq i8 %on, 0
  br i1 %z, label %none, label %drop
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @same_constant(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 %sel, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @different_constants(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 %sel, 1
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @two_parameters(i32 %a, i32 %b) {
entry:
  %c = icmp sge i32 %a, %b
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 %b, %a
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @never_freed(i8 %on) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp ne i8 %on, 0
  br i1 %c2, label %set, label %clear
set:
  ret i32 1
clear:
  ret i32 0
}

define i32 @other_parameter(i8 %on, i8 %other) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp ne i8 %other, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @read_twice(ptr %flag) {
entry:
  %a = load i8, ptr %flag
  %c = icmp ne i8 %a, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %b = load i8, ptr %flag
  %c2 = icmp ne i8 %b, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @not_dominated(i8 %on, i1 %k) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %set, label %clear
set:
  br label %alloc
clear:
  br i1 %k, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %clear ]
  %c2 = icmp ne i8 %on, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @nonzero_constant(i8 %on) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp ne i8 %on, 2
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

; The two comparisons share their first line, but differ at sel == 0.
define void @multiline(i32 %sel) {
entry:
  %c = icmp sge i32 %sel,
    0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %q = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 %sel,
    1
  br i1 %c2, label %drop, label %out
drop:
  call void @free(ptr %q)
  ret void
out:
  ret void
}

; Whitespace and comments do not change the flag.
define void @same_multiline(i32 %sel) {
entry:
  %c = icmp sge i32 %sel,
    0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %q = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 %sel, 0 ; test again
  br i1 %c2, label %drop, label %out
drop:
  call void @free(ptr %q)
  ret void
out:
  ret void
}

; A trailing comment must not turn a comparison with 2 into a zero test.
define i32 @comment(i8 %on) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp ne i8 %on, 2 ; unlike the comparison with %on, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

; Inverting the branch on a widened boolean still tests the same flag.
define void @inverted(i1 %on) {
entry:
  %wide = sext i1 %on to i32
  %c = icmp ne i32 %wide, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call ptr @malloc(i64 8)
  br label %join
join:
  %q = phi ptr [ %p, %alloc ], [ null, %entry ]
  %off = xor i1 %on, true
  br i1 %off, label %out, label %drop
drop:
  call void @free(ptr %q)
  ret void
out:
  ret void
}

define i32 @reversed_operands(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sge i32 0, %sel
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @different_predicates(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = icmp sgt i32 %sel, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @truncated(i32 %sel) {
entry:
  %c = icmp ne i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = trunc i32 %sel to i1
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}

define i32 @truncated_nuw(i32 %sel) {
entry:
  %c = icmp ne i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %merged = phi ptr [ %p, %alloc ], [ null, %entry ]
  %c2 = trunc nuw i32 %sel to i1
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %merged)
  ret i32 1
none:
  ret i32 0
}
