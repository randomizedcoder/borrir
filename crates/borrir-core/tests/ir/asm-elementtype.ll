; The kernel's xchg() and cmpxchg() lower to inline assembly whose operands
; carry `elementtype(...)`, e.g. (from net/ipv4/tcp_fastopen.c):
;
;   %342 = call ptr asm sideeffect "xchgq ${0:q}, $1",
;       "=r,=*m,0,*m,~{memory},~{dirflag},~{fpsr},~{flags}"
;       (ptr elementtype(ptr) %316, ptr %.0204, ptr elementtype(ptr) %316)
;
; `parse_asm_call` used to find the argument list by taking the LAST '('
; outside quotes, which lands inside the final `elementtype(` instead of at
; the list opener, so none of the operands reached the checker: no `ret`
; view saw the publish, and `--escape-on-call` could not hand the pointer
; off. The list opener is the first '(' after the template and the
; constraint string have closed.

declare ptr @libir_alloc(i64)

; The unconditional publish: both allocations escape through the xchg's
; operand under `--escape-on-call` and nothing leaks. Without the flag the
; readonly operand hands off nothing and both leak.
define ptr @asm_xchg_publish(ptr %g, i1 %c) {
entry:
  %p1 = call ptr @libir_alloc(i64 64)
  br i1 %c, label %a, label %b

a:
  br label %m

b:
  %p2 = call ptr @libir_alloc(i64 64)
  br label %m

m:
  %.0 = phi ptr [ %p1, %a ], [ %p2, %b ]
  %old = call ptr asm sideeffect "xchgq ${0:q}, $1", "=r,=*m,0,*m,~{memory},~{dirflag},~{fpsr},~{flags}"(ptr elementtype(ptr) %g, ptr %.0, ptr elementtype(ptr) %g)
  ret ptr null
}

; The conditional publish (net/core/dev.c `netdev_core_stats_alloc`): the
; cmpxchg only runs under a NULL guard on the merged pointer, so the skip
; edge joins the publish edge and the allocation may still be live at
; return. The parser fix must not clear this: the row stays under
; `--escape-on-call` too.
define ptr @asm_cmpxchg_maybe(ptr %g, i1 %c) {
entry:
  %p1 = call ptr @libir_alloc(i64 64)
  br i1 %c, label %a, label %b

a:
  br label %m

b:
  %p2 = call ptr @libir_alloc(i64 64)
  br label %m

m:
  %.0 = phi ptr [ %p1, %a ], [ %p2, %b ]
  %ne = icmp ne ptr %.0, null
  br i1 %ne, label %win, label %ret

win:
  %old = call ptr asm sideeffect "lock cmpxchgq $2, $1", "={ax},=*m,r,0,*m,~{memory},~{dirflag},~{fpsr},~{flags}"(ptr elementtype(i64) %g, ptr %.0, ptr null, ptr elementtype(i64) %g)
  br label %ret

ret:
  %r = load ptr, ptr %g
  ret ptr %r
}

; The same hand-off without any parenthesised operand — a register-only
; asm — which the last-'(' heuristic already parsed correctly, and the
; fix must keep working. (An `=*m` operand without `elementtype` is not
; valid LLVM IR, so a paren-free *memory* control cannot be written.)
define ptr @asm_reg_args(ptr %g) {
entry:
  %p = call ptr @libir_alloc(i64 64)
  %old = call ptr asm sideeffect "mov $1, $0", "=r,0,~{dirflag},~{fpsr},~{flags}"(ptr %p)
  ret ptr null
}
