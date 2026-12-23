//! `borrir-core`: Affine ownership, aliasing, and Non-Lexical Lifetimes for LLVM IR.

pub mod ast;
pub mod checker;
pub mod diag;
pub mod parser;

pub use checker::CheckOptions;
pub use diag::{
    BlockNode, CfgEdge, CheckResult, Diagnostic, FunctionGraph, OwnershipEvent, RootSummary,
    SecondaryLabel, Severity, render_dot, render_json, render_text,
};

/// Parse and borrow-check a textual LLVM IR module (`.ll`).
pub fn check_ir(file: &str, source: &str, opts: &CheckOptions) -> CheckResult {
    match parser::parse_module(source) {
        Ok(module) => checker::check_parsed_module(file, &module, opts),
        Err(parse_errors) => CheckResult {
            file: file.to_string(),
            functions_checked: 0,
            instructions_checked: 0,
            diagnostics: parse_errors
                .into_iter()
                .map(|e| Diagnostic {
                    code: "E0000",
                    severity: Severity::Error,
                    function: "<module>".to_string(),
                    message: format!("LLVM IR parse error: {}", e.message),
                    primary_label: e.message,
                    span: e.span,
                    secondary: Vec::new(),
                    help: Some("verify syntax with `llvm-as`".to_string()),
                })
                .collect(),
            graphs: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(ir: &str) -> Vec<&'static str> {
        let res = check_ir("test.ll", ir, &CheckOptions::default());
        res.diagnostics.iter().map(|d| d.code).collect()
    }

    #[test]
    fn catches_use_after_move() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @consume(ptr "borrir.own")

define i64 @bad_move() {
entry:
  %buf = call noalias ptr @libir_alloc(i64 64)
  store i64 42, ptr %buf
  call void @consume(ptr %buf)
  %x = load i64, ptr %buf
  ret i64 %x
}
"#;
        assert_eq!(codes(ir), vec!["E0001"]);
    }

    #[test]
    fn catches_use_after_free_and_double_free() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)

define i64 @bad_uaf() {
entry:
  %p = call noalias ptr @libir_alloc(i64 8)
  store i64 7, ptr %p
  call void @libir_free(ptr %p)
  %v = load i64, ptr %p
  call void @libir_free(ptr %p)
  ret i64 %v
}
"#;
        assert_eq!(codes(ir), vec!["E0002", "E0002"]);
    }

    #[test]
    fn catches_mutable_aliasing_in_call() {
        let ir = r#"
declare void @swap(ptr noalias, ptr noalias)

define void @bad_alias() {
entry:
  %x = alloca i64
  store i64 1, ptr %x
  %a = getelementptr i64, ptr %x, i64 0
  %b = getelementptr i64, ptr %x, i64 0
  call void @swap(ptr noalias %a, ptr noalias %b)
  ret void
}
"#;
        let c = codes(ir);
        assert!(c.contains(&"E0003"), "expected E0003, got {c:?}");
    }

    #[test]
    fn allows_disjoint_struct_field_borrows() {
        let ir = r#"
declare void @swap(ptr noalias, ptr noalias)

define void @good_split_fields() {
entry:
  %pair = alloca { i64, i64 }
  %a = getelementptr { i64, i64 }, ptr %pair, i32 0, i32 0
  %b = getelementptr { i64, i64 }, ptr %pair, i32 0, i32 1
  call void @swap(ptr noalias %a, ptr noalias %b)
  ret void
}
"#;
        assert!(codes(ir).is_empty(), "expected ok, got {:?}", codes(ir));
    }

    #[test]
    fn catches_readonly_mutation() {
        let ir = r#"
define void @bad_write(ptr readonly %p) {
entry:
  store i64 99, ptr %p
  ret void
}
"#;
        assert_eq!(codes(ir), vec!["E0004"]);
    }

    #[test]
    fn catches_dangling_stack_return() {
        let ir = r#"
define ptr @bad_dangling() {
entry:
  %local = alloca i64
  store i64 123, ptr %local
  ret ptr %local
}
"#;
        assert_eq!(codes(ir), vec!["E0005"]);
    }

    #[test]
    fn catches_mutate_while_borrowed_and_allows_nll() {
        let bad = r#"
define i64 @bad_borrow() {
entry:
  %x = alloca i64
  store i64 10, ptr %x
  %r = getelementptr i64, ptr %x, i64 0
  store i64 20, ptr %x
  %v = load i64, ptr %r
  ret i64 %v
}
"#;
        assert_eq!(codes(bad), vec!["E0006"]);

        // Same pattern, but `%r` is dead before the second store -> NLL accepts!
        let good = r#"
define i64 @good_nll() {
entry:
  %x = alloca i64
  store i64 10, ptr %x
  %r = getelementptr i64, ptr %x, i64 0
  %v = load i64, ptr %r
  store i64 20, ptr %x
  ret i64 %v
}
"#;
        assert!(codes(good).is_empty(), "expected ok, got {:?}", codes(good));
    }

    #[test]
    fn catches_heap_leak_and_allows_ownership_return() {
        let leak = r#"
declare noalias ptr @libir_alloc(i64)

define i64 @bad_leak() {
entry:
  %p = call noalias ptr @libir_alloc(i64 32)
  store i64 5, ptr %p
  %v = load i64, ptr %p
  ret i64 %v
}
"#;
        assert_eq!(codes(leak), vec!["E0007"]);

        let ok_ret = r#"
declare noalias ptr @libir_alloc(i64)

define noalias ptr @good_factory() {
entry:
  %p = call noalias ptr @libir_alloc(i64 32)
  store i64 5, ptr %p
  ret ptr %p
}
"#;
        assert!(
            codes(ok_ret).is_empty(),
            "expected ok, got {:?}",
            codes(ok_ret)
        );
    }

    #[test]
    fn catches_cfg_branch_maybe_moved() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)

define i64 @bad_branch(i1 %cond) {
entry:
  %p = call noalias ptr @libir_alloc(i64 8)
  store i64 1, ptr %p
  br i1 %cond, label %then, label %merge

then:
  call void @libir_free(ptr %p)
  br label %merge

merge:
  %v = load i64, ptr %p
  ret i64 %v
}
"#;
        let c = codes(ir);
        assert!(c.contains(&"E0008"), "expected E0008, got {c:?}");
    }

    #[test]
    fn allows_shared_readonly_aliasing() {
        let ir = r#"
declare i1 @libir_streq(ptr readonly, ptr readonly, i64)

define i1 @good_shared(ptr readonly %s) {
entry:
  %eq = call i1 @libir_streq(ptr readonly %s, ptr readonly %s, i64 4)
  ret i1 %eq
}
"#;
        assert!(codes(ir).is_empty(), "expected ok, got {:?}", codes(ir));
    }

    #[test]
    fn catches_loop_backedge_use_after_free() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)
declare i1 @check_flag(i64)

define i64 @loop_free(i64 %n) {
entry:
  %buf = call noalias ptr @libir_alloc(i64 32)
  store i64 0, ptr %buf
  br label %loop_head

loop_head:
  %i = phi i64 [ 0, %entry ], [ %next, %loop_latch ]
  %done = icmp eq i64 %i, %n
  br i1 %done, label %exit, label %loop_body

loop_body:
  %val = load i64, ptr %buf
  %drop = call i1 @check_flag(i64 %val)
  br i1 %drop, label %early_free, label %loop_latch

early_free:
  call void @libir_free(ptr %buf)
  br label %loop_latch

loop_latch:
  %next = add i64 %i, 1
  br label %loop_head

exit:
  call void @libir_free(ptr %buf)
  ret i64 0
}
"#;
        let c = codes(ir);
        assert!(c.contains(&"E0008"), "expected E0008, got {c:?}");
        assert!(c.contains(&"E0002"), "expected E0002, got {c:?}");
    }

    #[test]
    fn catches_switch_partial_leak_and_move() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)
declare void @forward_pkt(ptr "borrir.own")
declare void @log_pkt(ptr readonly)

define i64 @handle_packet(i32 %op) {
entry:
  %pkt = call noalias ptr @libir_alloc(i64 128)
  switch i32 %op, label %unknown [
    i32 0, label %inspect
    i32 1, label %forward
    i32 2, label %drop_pkt
  ]

inspect:
  call void @log_pkt(ptr readonly %pkt)
  call void @libir_free(ptr %pkt)
  ret i64 0

forward:
  call void @forward_pkt(ptr %pkt)
  call void @log_pkt(ptr readonly %pkt)
  ret i64 1

drop_pkt:
  call void @libir_free(ptr %pkt)
  ret i64 2

unknown:
  ret i64 -1
}
"#;
        let c = codes(ir);
        assert!(c.contains(&"E0001"), "expected E0001, got {c:?}");
        assert!(c.contains(&"E0007"), "expected E0007, got {c:?}");
    }

    #[test]
    fn allows_complex_retry_loop_with_cleanup_and_return() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)
declare i64 @try_fill(ptr noalias)

define noalias ptr @retry_alloc(i64 %max_tries) {
entry:
  %buf = call noalias ptr @libir_alloc(i64 64)
  br label %attempt

attempt:
  %tries = phi i64 [ 0, %entry ], [ %next, %retry ]
  %rc = call i64 @try_fill(ptr noalias %buf)
  %ok = icmp eq i64 %rc, 0
  br i1 %ok, label %success, label %check_retry

check_retry:
  %next = add i64 %tries, 1
  %more = icmp slt i64 %next, %max_tries
  br i1 %more, label %retry, label %abort

retry:
  br label %attempt

abort:
  call void @libir_free(ptr %buf)
  ret ptr null

success:
  ret ptr %buf
}
"#;
        assert!(codes(ir).is_empty(), "expected ok, got {:?}", codes(ir));
    }

    #[test]
    fn rejects_garbage_syntax() {
        let bad_in_fn = r#"
define i64 @f() {
entry:
  ret i64 0
  abadsf
}
"#;
        assert_eq!(codes(bad_in_fn), vec!["E0000"]);

        let bad_top = "hello this is not llvm ir\n";
        assert_eq!(codes(bad_top), vec!["E0000"]);

        let bad_after_ret = r#"
define i64 @g() {
entry:
  ret i64 0
  %x = add i64 1, 2
}
"#;
        assert_eq!(codes(bad_after_ret), vec!["E0000"]);
    }

    #[test]
    fn catches_borrow_conflict_across_blocks() {
        let ir = r#"
define i64 @cross_block_borrow() {
entry:
  %x = alloca i64
  store i64 1, ptr %x
  br label %borrow

borrow:
  %r = getelementptr i64, ptr %x, i64 0
  br label %mutate

mutate:
  store i64 9, ptr %x
  %v = load i64, ptr %r
  ret i64 %v
}
"#;
        assert_eq!(codes(ir), vec!["E0006"]);
    }

    #[test]
    fn catches_borrow_conflict_when_derivations_are_reordered() {
        // Ten GEP links whose definitions appear in reverse CFG order: provenance needs one
        // fixed-point round per link, so a fixed small iteration cap would silently drop it.
        let n = 10;
        let mut ir = String::from(
            "declare noalias ptr @libir_alloc(i64)\ndeclare void @libir_free(ptr)\n\ndefine i64 @reordered() {\nentry:\n  %x = call noalias ptr @libir_alloc(i64 128)\n  store i64 1, ptr %x\n  br label %b1\n\nuse:\n  call void @libir_free(ptr %x)\n  %v = load i64, ptr %p10\n  ret i64 %v\n\n",
        );
        for i in (1..=n).rev() {
            let src = if i == 1 {
                "%x".to_string()
            } else {
                format!("%p{}", i - 1)
            };
            let next = if i < n {
                format!("b{}", i + 1)
            } else {
                "use".to_string()
            };
            ir.push_str(&format!(
                "b{i}:\n  %p{i} = getelementptr i64, ptr {src}, i64 {i}\n  br label %{next}\n\n"
            ));
        }
        ir.push_str("}\n");
        let c = codes(&ir);
        assert!(c.contains(&"E0002"), "expected E0002, got {c:?}");
        assert!(c.contains(&"E0006"), "expected E0006, got {c:?}");
    }

    #[test]
    fn reports_every_leaked_allocation_on_one_line() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)

define i64 @two_leaks() {
entry:
  %a = call noalias ptr @libir_alloc(i64 8)
  %b = call noalias ptr @libir_alloc(i64 8)
  ret i64 0
}
"#;
        assert_eq!(codes(ir), vec!["E0007", "E0007"]);
    }

    #[test]
    fn catches_store_of_moved_pointer() {
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @consume(ptr "borrir.own")

define i64 @store_moved() {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @libir_alloc(i64 8)
  call void @consume(ptr %p)
  store ptr %p, ptr %slot
  ret i64 0
}
"#;
        assert_eq!(codes(ir), vec!["E0001"]);
    }

    #[test]
    fn follows_ownership_through_a_single_assignment_slot() {
        // Returning the pointer that was stored in a stack slot is a move, not a leak.
        let ok = r#"
declare noalias ptr @libir_alloc(i64)

define ptr @factory() {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @libir_alloc(i64 8)
  store ptr %p, ptr %slot
  %q = load ptr, ptr %slot
  ret ptr %q
}
"#;
        assert!(codes(ok).is_empty(), "expected ok, got {:?}", codes(ok));

        // ...but a load through that slot after the allocation was freed is a use-after-free.
        let bad = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)

define i64 @bad() {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @libir_alloc(i64 8)
  store ptr %p, ptr %slot
  call void @libir_free(ptr %p)
  %q = load ptr, ptr %slot
  %v = load i64, ptr %q
  ret i64 %v
}
"#;
        let c = codes(bad);
        assert!(
            c.contains(&"E0002"),
            "expected E0002 through the slot, got {c:?}"
        );
    }

    #[test]
    fn does_not_follow_a_slot_whose_address_is_passed_on() {
        // A slot handed to a callee can be overwritten there, so a load after the call must not
        // inherit the provenance of the one pointer this function stored. The IR is clang's
        // shape for `free(p); refill(&p); *p = 1; free(p);` and must check cleanly.
        let refilled = r#"
declare noalias ptr @libir_alloc(i64)
declare void @libir_free(ptr)
declare void @refill(ptr)

define void @refilled() {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @libir_alloc(i64 8)
  store ptr %p, ptr %slot
  call void @libir_free(ptr %p)
  call void @refill(ptr %slot)
  %q = load ptr, ptr %slot
  store i8 1, ptr %q
  %r = load ptr, ptr %slot
  call void @libir_free(ptr %r)
  ret void
}
"#;
        assert!(
            codes(refilled).is_empty(),
            "expected ok, got {:?}",
            codes(refilled)
        );

        // Lifetime markers take the slot's address without touching the stored pointer, so
        // clang's optimized output keeps following the slot.
        let marked = r#"
declare noalias ptr @libir_alloc(i64)
declare void @llvm.lifetime.start.p0(i64, ptr)
declare void @llvm.lifetime.end.p0(i64, ptr)

define ptr @marked() {
entry:
  %slot = alloca ptr
  call void @llvm.lifetime.start.p0(i64 8, ptr %slot)
  %p = call noalias ptr @libir_alloc(i64 8)
  store ptr %p, ptr %slot
  %q = load ptr, ptr %slot
  call void @llvm.lifetime.end.p0(i64 8, ptr %slot)
  ret ptr %q
}
"#;
        assert!(
            codes(marked).is_empty(),
            "expected ok, got {:?}",
            codes(marked)
        );
    }

    #[test]
    fn catches_stack_escape_into_unknown_memory() {
        let ir = r#"
@g = global ptr null

define i64 @escape() {
entry:
  %x = alloca i64
  %mem = load ptr, ptr @g
  store ptr %x, ptr %mem
  ret i64 0
}
"#;
        assert_eq!(codes(ir), vec!["E0005"]);
    }

    #[test]
    fn parses_invoke_and_landingpad_clauses() {
        let ir = r#"
declare void @consume(ptr "borrir.own")

define i64 @throwing(ptr %p) {
entry:
  invoke void @consume(ptr %p)
          to label %ok unwind label %lpad

ok:
  %v = load i64, ptr %p
  ret i64 %v

lpad:
  %lp = landingpad { ptr, i32 }
          cleanup
          catch ptr null
  ret i64 1
}
"#;
        let res = check_ir("test.ll", ir, &CheckOptions::default());
        let c: Vec<_> = res.diagnostics.iter().map(|d| d.code).collect();
        assert!(!c.contains(&"E0000"), "invoke must parse, got {c:?}");
        // The move into `invoke` must still be tracked.
        assert!(c.contains(&"E0001"), "expected E0001, got {c:?}");
        let graph = &res.graphs[0];
        assert!(
            graph.edges.iter().any(|e| e.to == "lpad"),
            "invoke unwind edge missing: {:?}",
            graph.edges
        );
    }

    #[test]
    fn instruction_metadata_declares_move_and_free() {
        // Pins the `!borrir.*` half of the ownership DSL — parsed from the same vocabulary as the
        // argument annotations. `!borrir.unsafe` is here too: without it this module would also
        // report W0001 for the `inttoptr`.
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @take(ptr)
declare void @drop_it(ptr)

define i64 @metadata_move() {
entry:
  %p = call noalias ptr @libir_alloc(i64 8)
  call void @take(ptr %p), !borrir.move !0
  %v = load i64, ptr %p
  ret i64 %v
}

define i64 @metadata_free() {
entry:
  %q = call noalias ptr @libir_alloc(i64 8)
  call void @drop_it(ptr %q), !borrir.free !0
  call void @drop_it(ptr %q)
  ret i64 0
}

define i64 @metadata_unsafe(i64 %i) {
entry:
  %p = inttoptr i64 %i to ptr, !borrir.unsafe !0
  ret i64 0
}

!0 = !{}
"#;
        assert_eq!(codes(ir), vec!["E0001", "E0002"]);
    }

    #[test]
    fn call_site_borrir_mut_overrides_a_readonly_declaration() {
        // `"borrir.mut"` on the argument says the callee really writes, even though its
        // declaration claims `readonly`; without it, the declaration wins and this passes.
        let annotated = r#"
declare void @liar(ptr readonly)

define i64 @annotated() {
entry:
  %x = alloca i64
  store i64 1, ptr %x
  %r = getelementptr i64, ptr %x, i64 0
  call void @liar(ptr "borrir.mut" %x)
  %v = load i64, ptr %r
  ret i64 %v
}
"#;
        assert_eq!(codes(annotated), vec!["E0006"]);

        let unannotated = annotated.replace("ptr \"borrir.mut\" %x", "ptr %x");
        assert!(
            codes(&unannotated).is_empty(),
            "expected ok, got {:?}",
            codes(&unannotated)
        );
    }

    #[test]
    fn one_error_per_instruction_when_a_pointer_merges_two_roots() {
        // `%p` merges two allocations, both possibly moved: that is one error for the use, but
        // each leaked allocation is still reported at the return.
        let ir = r#"
declare noalias ptr @libir_alloc(i64)
declare void @consume(ptr "borrir.own")

define i64 @two_roots(i1 %c) {
entry:
  %a = call noalias ptr @libir_alloc(i64 8)
  %b = call noalias ptr @libir_alloc(i64 8)
  br i1 %c, label %left, label %right

left:
  call void @consume(ptr %a)
  br label %merge

right:
  call void @consume(ptr %b)
  br label %merge

merge:
  %p = phi ptr [ %a, %left ], [ %b, %right ]
  %v = load i64, ptr %p
  ret i64 %v
}
"#;
        assert_eq!(codes(ir), vec!["E0008", "E0007", "E0007"]);
    }

    #[test]
    fn json_result_has_the_shape_its_consumer_reads() {
        // site/js/app.js reads these fields out of the wasm bridge; silently dropping one would
        // leave the playground showing "undefined" rather than failing.
        let ir = r#"
declare noalias ptr @libir_alloc(i64)

define i64 @f() {
entry:
  %p = call noalias ptr @libir_alloc(i64 8)
  ret i64 0
}
"#;
        let json = render_json(&check_ir("test.ll", ir, &CheckOptions::default()));
        for key in [
            "\"ok\":",
            "\"error_count\":",
            "\"diagnostics\":[",
            "\"text\":",
            "\"dot\":",
            "\"graphs\":[",
            "\"roots\":[",
        ] {
            assert!(json.contains(key), "missing {key} in {json}");
        }
        assert!(json.contains("E0007"), "leak missing from {json}");
        // The graph is `dot`; it is not duplicated as JSON arrays.
        assert!(!json.contains("\"blocks\":"), "{json}");
    }

    #[test]
    fn dot_node_ids_do_not_collide() {
        let ir = r#"
define i64 @labels(i1 %c) {
entry:
  br i1 %c, label %a.b, label %a_b

a.b:
  ret i64 1

a_b:
  ret i64 2
}
"#;
        let res = check_ir("test.ll", ir, &CheckOptions::default());
        let dot = render_dot(&res);
        // Three blocks, three node declarations: colliding ids would merge two of them.
        assert_eq!(dot.matches("fillcolor=").count(), 3, "{dot}");
        assert!(dot.contains("label=\"a.b: "), "{dot}");
        assert!(dot.contains("label=\"a_b: "), "{dot}");
    }

    /// One row of the table-driven ownership tests: `expected` is the exact
    /// list of diagnostic codes, in report order (`[]` means clean).
    struct Case {
        description: &'static str,
        ir: &'static str,
        expected: &'static [&'static str],
    }

    fn run_table(cases: &[Case]) {
        let mut failed = Vec::new();
        for c in cases {
            let got = codes(c.ir);
            if got != c.expected {
                failed.push(format!(
                    "{}: expected {:?}, got {:?}",
                    c.description, c.expected, got
                ));
            }
        }
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    #[test]
    fn struct_return_table() {
        run_table(&[
            Case {
                description: "literal struct return is parsed",
                ir: r#"
define internal { i64, i64 } @pair(i64 %a) {
entry:
  %s = insertvalue { i64, i64 } undef, i64 %a, 0
  ret { i64, i64 } %s
}
"#,
                expected: &[],
            },
            Case {
                description: "struct return holding a pointer is parsed",
                ir: r#"
define { ptr, i64 } @wrap(ptr %p) {
entry:
  %s = insertvalue { ptr, i64 } undef, ptr %p, 0
  ret { ptr, i64 } %s
}
"#,
                expected: &[],
            },
            Case {
                description: "nested struct return is parsed",
                ir: r#"
define { { i32 }, ptr } @nested() {
entry:
  ret { { i32 }, ptr } zeroinitializer
}
"#,
                expected: &[],
            },
            Case {
                description: "packed struct return is parsed",
                ir: r#"
define <{ i8, i32 }> @packed() {
entry:
  ret <{ i8, i32 }> zeroinitializer
}
"#,
                expected: &[],
            },
            Case {
                description: "body brace on the next line",
                ir: r#"
define { i64, i64 } @split(i64 %a)
{
entry:
  ret { i64, i64 } zeroinitializer
}
"#,
                expected: &[],
            },
            Case {
                description: "a leak inside a struct-returning function is still found",
                ir: r#"
declare noalias ptr @malloc(i64)

define { i64, i64 } @leaky() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  store i64 1, ptr %p
  ret { i64, i64 } zeroinitializer
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "plain scalar return still works",
                ir: r#"
define i64 @scalar() {
entry:
  ret i64 0
}
"#,
                expected: &[],
            },
        ]);
    }

    #[test]
    fn aggregate_return_is_not_a_pointer() {
        let cases: &[(&str, &str, bool)] = &[
            (
                "plain ptr",
                "define ptr @f() {\nentry:\n  ret ptr null\n}\n",
                true,
            ),
            (
                "struct holding ptr",
                "define { ptr } @f() {\nentry:\n  ret { ptr } zeroinitializer\n}\n",
                false,
            ),
            (
                "array of ptr",
                "define [2 x ptr] @f() {\nentry:\n  ret [2 x ptr] zeroinitializer\n}\n",
                false,
            ),
            (
                "scalar",
                "define i64 @f() {\nentry:\n  ret i64 0\n}\n",
                false,
            ),
        ];
        for (description, ir, expected) in cases {
            let m = parser::parse_module(ir).expect(description);
            assert_eq!(m.functions[0].ret_is_ptr, *expected, "{description}");
        }
    }

    #[test]
    fn allocator_table() {
        run_table(&[
            Case {
                description: "new then delete is clean",
                ir: r#"
declare noundef nonnull ptr @_Znwm(i64 noundef)
declare void @_ZdlPvm(ptr noundef, i64 noundef)

define void @f() {
entry:
  %p = call noalias noundef nonnull ptr @_Znwm(i64 noundef 4)
  store i32 1, ptr %p
  call void @_ZdlPvm(ptr noundef %p, i64 noundef 4)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "new without delete leaks",
                ir: r#"
declare noundef nonnull ptr @_Znwm(i64 noundef)

define void @f() {
entry:
  %p = call noundef nonnull ptr @_Znwm(i64 noundef 4)
  store i32 1, ptr %p
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "new[] then delete[] twice is a double free",
                ir: r#"
declare noundef nonnull ptr @_Znam(i64 noundef)
declare void @_ZdaPv(ptr noundef)

define void @f() {
entry:
  %p = call noundef nonnull ptr @_Znam(i64 noundef 16)
  call void @_ZdaPv(ptr noundef %p)
  call void @_ZdaPv(ptr noundef %p)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "aligned nothrow new then aligned delete is clean",
                ir: r#"
declare ptr @_ZnwmSt11align_val_tRKSt9nothrow_t(i64, i64, ptr)
declare void @_ZdlPvSt11align_val_t(ptr, i64)

define void @f(ptr %nt) {
entry:
  %p = call ptr @_ZnwmSt11align_val_tRKSt9nothrow_t(i64 64, i64 64, ptr %nt)
  call void @_ZdlPvSt11align_val_t(ptr %p, i64 64)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "strdup without free leaks",
                ir: r#"
declare noalias ptr @strdup(ptr nocapture readonly)

define i64 @f(ptr readonly %s) {
entry:
  %d = call ptr @strdup(ptr %s)
  %c = load i8, ptr %d
  ret i64 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "strndup then free is clean",
                ir: r#"
declare noalias ptr @strndup(ptr nocapture readonly, i64)
declare void @free(ptr)

define void @f(ptr readonly %s) {
entry:
  %d = call ptr @strndup(ptr %s, i64 8)
  call void @free(ptr %d)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "use of the old pointer after realloc",
                ir: r#"
declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call ptr @malloc(i64 4)
  %q = call ptr @realloc(ptr %p, i64 8)
  store i32 1, ptr %p
  call void @free(ptr %q)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "realloc result freed is clean",
                ir: r#"
declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call ptr @malloc(i64 4)
  %q = call ptr @realloc(ptr %p, i64 8)
  store i32 1, ptr %q
  call void @free(ptr %q)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "realloc result not freed leaks",
                ir: r#"
declare ptr @malloc(i64)
declare ptr @realloc(ptr, i64)

define void @f() {
entry:
  %p = call ptr @malloc(i64 4)
  %q = call ptr @realloc(ptr %p, i64 8)
  store i32 1, ptr %q
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "fopen then fclose is clean",
                ir: r#"
declare noalias ptr @fopen(ptr nocapture readonly, ptr nocapture readonly)
declare i32 @fclose(ptr)

define void @f(ptr readonly %path, ptr readonly %mode) {
entry:
  %fp = call noalias ptr @fopen(ptr %path, ptr %mode)
  %r = call i32 @fclose(ptr %fp)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "an unknown callee returning ptr is not an allocator",
                ir: r#"
declare ptr @lookup(i64)

define void @f() {
entry:
  %p = call ptr @lookup(i64 1)
  store i32 1, ptr %p
  ret void
}
"#,
                expected: &[],
            },
        ]);
    }

    #[test]
    fn null_path_table() {
        run_table(&[
            Case {
                description: "malloc, return on NULL, free",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %isnull = icmp eq ptr %p, null
  br i1 %isnull, label %out, label %use
use:
  store i32 1, ptr %p
  call void @free(ptr %p)
  br label %out
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "NULL on the left of the compare",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %isnull = icmp eq ptr null, %p
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %p)
  ret void
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "icmp ne with the branches swapped",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %ok = icmp ne ptr %p, null
  br i1 %ok, label %use, label %fail
use:
  call void @free(ptr %p)
  ret i32 0
fail:
  ret i32 1
}
"#,
                expected: &[],
            },
            Case {
                description: "leak on the non-NULL path is still found",
                ir: r#"
declare noalias ptr @malloc(i64)

define i32 @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %isnull = icmp eq ptr %p, null
  br i1 %isnull, label %fail, label %use
use:
  store i32 1, ptr %p
  ret i32 0
fail:
  ret i32 1
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "compare with another pointer is not a NULL test",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(ptr %q) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %same = icmp eq ptr %p, %q
  br i1 %same, label %out, label %use
use:
  call void @free(ptr %p)
  ret void
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "NULL test of a derived pointer is not refined",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 16)
  %fld = getelementptr inbounds i8, ptr %p, i64 8
  %isnull = icmp eq ptr %fld, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %p)
  ret void
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "use after free is still found after a NULL check",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %isnull = icmp eq ptr %p, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %p)
  store i32 1, ptr %p
  br label %out
out:
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "an allocation made after an early return is not leaked by it",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i32 %n) {
entry:
  %bad = icmp slt i32 %n, 0
  br i1 %bad, label %early, label %go
early:
  ret i32 1
go:
  %p = call noalias ptr @malloc(i64 4)
  call void @free(ptr %p)
  ret i32 0
}
"#,
                expected: &[],
            },
            Case {
                description: "realloc failure frees the old pointer",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define i32 @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %pnull = icmp eq ptr %p, null
  br i1 %pnull, label %fail0, label %grow
grow:
  %q = call ptr @realloc(ptr %p, i64 8)
  %qnull = icmp eq ptr %q, null
  br i1 %qnull, label %fail1, label %ok
fail1:
  call void @free(ptr %p)
  ret i32 1
ok:
  call void @free(ptr %q)
  ret i32 0
fail0:
  ret i32 1
}
"#,
                expected: &[],
            },
            Case {
                description: "realloc failure that drops the old pointer leaks it",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define i32 @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %pnull = icmp eq ptr %p, null
  br i1 %pnull, label %fail0, label %grow
grow:
  %q = call ptr @realloc(ptr %p, i64 8)
  %qnull = icmp eq ptr %q, null
  br i1 %qnull, label %fail1, label %ok
fail1:
  ret i32 1
ok:
  call void @free(ptr %q)
  ret i32 0
fail0:
  ret i32 1
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "NULL test of a phi of one allocation and null",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %want) {
entry:
  br i1 %want, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %alloc ], [ null, %entry ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %q)
  br label %out
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "phi of one allocation and null still leaks on the non-null edge",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f(i1 %want) {
entry:
  br i1 %want, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %alloc ], [ null, %entry ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  store i32 1, ptr %q
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "NULL test of a phi of two allocations decides both",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c) {
entry:
  br i1 %c, label %a, label %b
a:
  %p = call noalias ptr @malloc(i64 4)
  br label %join
b:
  %r = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %a ], [ %r, %b ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %q)
  br label %out
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "phi of two allocations stored after a NULL test is handed off",
                ir: r#"
declare noalias ptr @malloc(i64)

define i32 @f(i1 %c, ptr %slot) {
entry:
  br i1 %c, label %a, label %b
a:
  %p = call noalias ptr @malloc(i64 4096)
  br label %join
b:
  %r = call noalias ptr @malloc(i64 16)
  br label %join
join:
  %q = phi ptr [ %p, %a ], [ %r, %b ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %fail, label %use
use:
  store ptr %q, ptr %slot
  ret i32 0
fail:
  ret i32 1
}
"#,
                expected: &[],
            },
            Case {
                description: "NULL test of a phi of phis of allocations and null decides all",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %on, i1 %c) {
entry:
  br i1 %on, label %pick, label %none
pick:
  br i1 %c, label %a, label %b
a:
  %p = call noalias ptr @malloc(i64 4096)
  br label %merge
b:
  %r = call noalias ptr @malloc(i64 16)
  br label %merge
merge:
  %m = phi ptr [ %p, %a ], [ %r, %b ]
  br label %join
none:
  br label %join
join:
  %q = phi ptr [ %m, %merge ], [ null, %none ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %q)
  br label %out
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "second allocation made while the first is live still leaks the first",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %join
a:
  %r = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %entry ], [ %r, %a ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %q)
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007", "E0007"],
            },
            Case {
                description: "phi of two allocations that is never freed still leaks both",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f(i1 %c) {
entry:
  br i1 %c, label %a, label %b
a:
  %p = call noalias ptr @malloc(i64 4)
  br label %join
b:
  %r = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %a ], [ %r, %b ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  store i32 1, ptr %q
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007", "E0007"],
            },
            Case {
                description: "phi that merges a parameter is not refined",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, ptr %given) {
entry:
  br i1 %c, label %a, label %join
a:
  %p = call noalias ptr @malloc(i64 4)
  br label %join
join:
  %q = phi ptr [ %p, %a ], [ %given, %entry ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "phi of null and an allocation made before the branch still leaks",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %a, label %b
a:
  br label %join
b:
  br label %join
join:
  %q = phi ptr [ %p, %a ], [ null, %b ]
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %p)
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn escape_table() {
        // (description, escape_on_call, ir, expected)
        let cases: &[(&str, bool, &str, &[&str])] = &[
            (
                "stored into an out-parameter is handed off",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %out) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr %out
  ret void
}
"#,
                &[],
            ),
            (
                "stored into a global is handed off",
                false,
                r#"
@g = global ptr null
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr @g
  ret void
}
"#,
                &[],
            ),
            (
                "an owned parameter stored into an out-parameter is handed off",
                false,
                r#"
define void @f(ptr "borrir.own" %p, ptr %out) {
entry:
  store ptr %p, ptr %out
  ret void
}
"#,
                &[],
            ),
            (
                "an owned parameter stored into a returned object goes with the object",
                false,
                r#"
declare noalias ptr @malloc(i64)

define ptr @f(ptr "borrir.own" %p) {
entry:
  %box = call noalias ptr @malloc(i64 8)
  store ptr %p, ptr %box
  ret ptr %box
}
"#,
                &[],
            ),
            (
                "stored into a field of a pointer loaded from memory is handed off",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %ctx) {
entry:
  %list = load ptr, ptr %ctx
  %slot = getelementptr inbounds i8, ptr %list, i64 8
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr %slot
  ret void
}
"#,
                &[],
            ),
            (
                "stored into a local alloca still leaks",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %slot = alloca ptr
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr %slot
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "handed off on one path only still leaks on the other",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %out, i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %keep, label %drop
keep:
  store ptr %p, ptr %out
  ret void
drop:
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "use and free after the store are still checked",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(ptr %out) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  store ptr %p, ptr %out
  call void @free(ptr %p)
  store i32 1, ptr %p
  ret void
}
"#,
                &["E0002"],
            ),
            (
                "freeing the object a buffer was stored in leaks the buffer",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define ptr @init() {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %dev
  call void @free(ptr %dev)
  ret ptr null
}
"#,
                &["E0007"],
            ),
            (
                "returning the object carries what was stored in it",
                false,
                r#"
declare noalias ptr @malloc(i64)

define ptr @init() {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %dev
  ret ptr %dev
}
"#,
                &[],
            ),
            (
                "handing the object off carries what was stored in it",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @init(ptr %out) {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  %slot = getelementptr inbounds i8, ptr %dev, i64 8
  store ptr %buf, ptr %slot
  store ptr %dev, ptr %out
  ret void
}
"#,
                &[],
            ),
            (
                "freeing the buffer then the object is clean",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %dev
  call void @free(ptr %buf)
  call void @free(ptr %dev)
  ret void
}
"#,
                &[],
            ),
            (
                "an object that leaks reports itself, not its contents",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %dev
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "stored in the object on one path only still leaks on the other",
                false,
                r#"
declare noalias ptr @malloc(i64)

define ptr @f(i1 %c) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  br i1 %c, label %t, label %j
t:
  store ptr %buf, ptr %obj
  br label %j
j:
  ret ptr %obj
}
"#,
                &["E0007"],
            ),
            (
                "handing the object off does not carry what only one path stored in it",
                false,
                r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %out, i1 %c) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  br i1 %c, label %t, label %j
t:
  store ptr %buf, ptr %obj
  br label %j
j:
  store ptr %obj, ptr %out
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "a buffer stored in two objects is held while one of them is",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define ptr @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %a
  store ptr %buf, ptr %b
  call void @free(ptr %a)
  ret ptr %b
}
"#,
                &[],
            ),
            (
                "a capturing call borrows the object: freeing it later leaks its contents",
                true,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @setup(ptr)

define ptr @init() {
entry:
  %dev = call noalias ptr @malloc(i64 16)
  %buf = call noalias ptr @malloc(i64 64)
  store ptr %buf, ptr %dev
  %r = call i32 @setup(ptr %dev)
  call void @free(ptr %dev)
  ret ptr null
}
"#,
                &["E0007"],
            ),
            (
                "freed on one path after a hand-off on the other: later use is a maybe",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(ptr %out, i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  br i1 %c, label %keep, label %drop
keep:
  store ptr %p, ptr %out
  br label %join
drop:
  call void @free(ptr %p)
  br label %join
join:
  store i32 1, ptr %p
  ret void
}
"#,
                &["E0008", "E0007"],
            ),
            (
                "capturing call without the option still leaks",
                false,
                r#"
declare noalias ptr @malloc(i64)
declare void @list_add(ptr, ptr)

define void @f(ptr %list) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  call void @list_add(ptr %list, ptr %p)
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "capturing call with the option is handed off",
                true,
                r#"
declare noalias ptr @malloc(i64)
declare void @list_add(ptr, ptr)

define void @f(ptr %list) {
entry:
  %p = call noalias ptr @malloc(i64 4)
  call void @list_add(ptr %list, ptr %p)
  ret void
}
"#,
                &[],
            ),
            (
                "nocapture parameter is not a hand-off",
                true,
                r#"
declare noalias ptr @malloc(i64)
declare void @fill(ptr captures(none))

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  call void @fill(ptr %p)
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "readonly parameter is not a hand-off",
                true,
                r#"
declare noalias ptr @malloc(i64)
declare i64 @len(ptr readonly)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  %n = call i64 @len(ptr %p)
  ret void
}
"#,
                &["E0007"],
            ),
            (
                "LLVM intrinsics are not a hand-off",
                true,
                r#"
declare noalias ptr @malloc(i64)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 4)
  call void @llvm.memset.p0.i64(ptr %p, i8 0, i64 4, i1 false)
  ret void
}
"#,
                &["E0007"],
            ),
        ];
        let mut failed = Vec::new();
        for (description, escape_on_call, ir, expected) in cases {
            let opts = CheckOptions {
                escape_on_call: *escape_on_call,
                ..Default::default()
            };
            let got: Vec<&str> = check_ir("test.ll", ir, &opts)
                .diagnostics
                .iter()
                .map(|d| d.code)
                .collect();
            if got != *expected {
                failed.push(format!("{description}: expected {expected:?}, got {got:?}"));
            }
        }
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    #[test]
    fn return_merge_table() {
        run_table(&[
            Case {
                description: "freed on the error path, returned on the other: clean",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @setup(ptr captures(none))

define ptr @f() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %isnull = icmp eq ptr %p, null
  br i1 %isnull, label %out, label %init
init:
  %rc = call i32 @setup(ptr %p)
  %bad = icmp ne i32 %rc, 0
  br i1 %bad, label %fail, label %out
fail:
  call void @free(ptr %p)
  br label %out
out:
  %r = phi ptr [ null, %entry ], [ %p, %init ], [ null, %fail ]
  ret ptr %r
}
"#,
                expected: &[],
            },
            Case {
                description: "freeing the object on the error path leaks its buffer (single return)",
                ir: r#"
declare noalias ptr @calloc(i64, i64)
declare void @free(ptr)
declare i32 @setup(ptr captures(none))

define ptr @f() {
entry:
  %dev = call noalias ptr @calloc(i64 1, i64 16)
  %isnull = icmp eq ptr %dev, null
  br i1 %isnull, label %out, label %init
init:
  %buf = call noalias ptr @calloc(i64 1, i64 64)
  store ptr %buf, ptr %dev
  %rc = call i32 @setup(ptr %dev)
  %bad = icmp ne i32 %rc, 0
  br i1 %bad, label %fail, label %out
fail:
  call void @free(ptr %dev)
  br label %out
out:
  %r = phi ptr [ null, %entry ], [ %dev, %init ], [ null, %fail ]
  ret ptr %r
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "returning a freed pointer on one edge is still found",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define ptr @f(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  br i1 %c, label %fail, label %out
fail:
  call void @free(ptr %p)
  br label %out
out:
  %r = phi ptr [ %p, %entry ], [ %p, %fail ]
  ret ptr %r
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "a leak on one incoming edge is still found",
                ir: r#"
declare noalias ptr @malloc(i64)

define i32 @f(i1 %c) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %isnull = icmp eq ptr %p, null
  br i1 %isnull, label %out, label %work
work:
  store i32 1, ptr %p
  br label %out
out:
  %r = phi i32 [ 1, %entry ], [ 0, %work ]
  ret i32 %r
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn reports_possible_double_free_through_select() {
        // `%a` is freed on one branch, and `%p` selects between `%a` and the live `%b`. Freeing
        // `%p` may free `%a` a second time, so the check must report E0002 even though another
        // root of `%p` is live. Runs the checker on the IR and compares the diagnostic codes.
        let ir = r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  %b = call noalias ptr @malloc(i64 8)
  br i1 %c, label %t, label %j
t:
  call void @free(ptr %a)
  br label %j
j:
  %p = select i1 %d, ptr %a, ptr %b
  call void @free(ptr %p)
  ret void
}
"#;
        assert_eq!(codes(ir), vec!["E0002"]);
    }

    #[test]
    fn noise_table() {
        // (description, assume_external_reads, ir, expected)
        let cases: &[(&str, bool, &str, &[&str])] = &[
            (
                "field borrows through an element borrow are reborrows",
                false,
                r#"
%struct.ev = type { i64, i64, i32 }

define void @f(ptr %a, i64 %i) {
entry:
  %e = getelementptr inbounds %struct.ev, ptr %a, i64 %i
  %x = getelementptr inbounds %struct.ev, ptr %e, i32 0, i32 2
  store i32 1, ptr %x
  %e2 = getelementptr inbounds %struct.ev, ptr %a, i64 %i
  %y = getelementptr inbounds %struct.ev, ptr %e2, i32 0, i32 1
  store i64 0, ptr %y
  ret void
}
"#,
                &[],
            ),
            (
                "two live borrows of the same field still conflict",
                false,
                r#"
%struct.ev = type { i64, i64, i32 }

define i64 @f(ptr %a) {
entry:
  %r = getelementptr inbounds %struct.ev, ptr %a, i32 0, i32 1
  %w = getelementptr inbounds %struct.ev, ptr %a, i32 0, i32 1
  store i64 0, ptr %w
  %v = load i64, ptr %r
  ret i64 %v
}
"#,
                &["E0003", "E0006"],
            ),
            (
                "constant passed to an external declaration is read",
                true,
                r#"
@.str = private unnamed_addr constant [4 x i8] c"ctx\00"
declare void @__assert_fail(ptr, ptr, i32, ptr)

define void @f() {
entry:
  call void @__assert_fail(ptr @.str, ptr @.str, i32 1, ptr @.str)
  ret void
}
"#,
                &[],
            ),
            (
                "without the option a constant to a non-readonly param is E0004",
                false,
                r#"
@.str = private unnamed_addr constant [4 x i8] c"ctx\00"
declare void @log(ptr)

define void @f() {
entry:
  call void @log(ptr @.str)
  ret void
}
"#,
                &["E0004"],
            ),
            (
                "constant passed to a writeonly parameter",
                true,
                r#"
@.str = private unnamed_addr constant [4 x i8] c"ctx\00"
declare void @fill(ptr writeonly)

define void @f() {
entry:
  call void @fill(ptr @.str)
  ret void
}
"#,
                &["E0004"],
            ),
            (
                "constant passed to a defined function that writes it",
                true,
                r#"
@.str = private unnamed_addr constant [4 x i8] c"ctx\00"

define void @w(ptr %d) {
entry:
  store i8 0, ptr %d
  ret void
}

define void @f() {
entry:
  call void @w(ptr @.str)
  ret void
}
"#,
                &["E0004"],
            ),
        ];
        let mut failed = Vec::new();
        for (description, assume_external_reads, ir, expected) in cases {
            let opts = CheckOptions {
                assume_external_reads: *assume_external_reads,
                ..Default::default()
            };
            let got: Vec<_> = check_ir("test.ll", ir, &opts)
                .diagnostics
                .iter()
                .map(|d| d.code)
                .collect();
            if got != *expected {
                failed.push(format!("{description}: expected {expected:?}, got {got:?}"));
            }
        }
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    #[test]
    fn phi_liveness_table() {
        // A `phi` operand is used on the edge from its predecessor, not at the start of the
        // `phi`'s block. A borrow that only feeds a loop-header `phi` from the back edge is not
        // live before the loop.
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "loop cursor does not reach back before the loop",
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i64 %n, i64 %step) {
entry:
  %buf = call noalias ptr @malloc(i64 64)
  %end = getelementptr inbounds i8, ptr %buf, i64 %n
  store i8 0, ptr %end
  br label %loop
loop:
  %p = phi ptr [ %buf, %entry ], [ %q, %loop ]
  %q = getelementptr inbounds i8, ptr %p, i64 %step
  %v = load i8, ptr %q
  %more = icmp eq i8 %v, 0
  br i1 %more, label %loop, label %done
done:
  call void @free(ptr %buf)
  ret void
}
"#,
                &[],
            ),
            (
                "borrow fed to a phi stays live to the end of its predecessor",
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i64 %i, i64 %n, i64 %step) {
entry:
  %buf = call noalias ptr @malloc(i64 64)
  %b = getelementptr inbounds i8, ptr %buf, i64 %i
  %w = getelementptr inbounds i8, ptr %buf, i64 %n
  store i8 0, ptr %w
  br label %loop
loop:
  %p = phi ptr [ %b, %entry ], [ %q, %loop ]
  %q = getelementptr inbounds i8, ptr %p, i64 %step
  %v = load i8, ptr %q
  %more = icmp eq i8 %v, 0
  br i1 %more, label %loop, label %done
done:
  call void @free(ptr %buf)
  ret void
}
"#,
                &["E0003", "E0006"],
            ),
            (
                "a phi names an unnamed entry block by the block's number",
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i64 %0, i64 %1, i64 %2) {
  %4 = call noalias ptr @malloc(i64 64)
  %5 = getelementptr inbounds i8, ptr %4, i64 %0
  %6 = getelementptr inbounds i8, ptr %4, i64 %1
  store i8 0, ptr %6
  br label %7
7:
  %8 = phi ptr [ %5, %3 ], [ %9, %7 ]
  %9 = getelementptr inbounds i8, ptr %8, i64 %2
  %10 = load i8, ptr %9
  %11 = icmp eq i8 %10, 0
  br i1 %11, label %7, label %12
12:
  call void @free(ptr %4)
  ret void
}
"#,
                &["E0003", "E0006"],
            ),
            (
                "store inside the loop still conflicts with the live cursor",
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i64 %n, i64 %step) {
entry:
  %buf = call noalias ptr @malloc(i64 64)
  br label %loop
loop:
  %p = phi ptr [ %buf, %entry ], [ %q, %loop ]
  %q = getelementptr inbounds i8, ptr %p, i64 %step
  %w = getelementptr inbounds i8, ptr %buf, i64 %n
  store i8 0, ptr %w
  %v = load i8, ptr %q
  %more = icmp eq i8 %v, 0
  br i1 %more, label %loop, label %done
done:
  call void @free(ptr %buf)
  ret void
}
"#,
                &["E0003", "E0006"],
            ),
            (
                "phi operand from one arm is not live in the other arm",
                r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i8 @f(i1 %c, i64 %i, i64 %n) {
entry:
  %buf = call noalias ptr @malloc(i64 64)
  %a = getelementptr inbounds i8, ptr %buf, i64 %i
  br i1 %c, label %t, label %e
t:
  br label %j
e:
  %w = getelementptr inbounds i8, ptr %buf, i64 %n
  store i8 0, ptr %w
  br label %j
j:
  %p = phi ptr [ %a, %t ], [ %buf, %e ]
  %v = load i8, ptr %p
  call void @free(ptr %buf)
  ret i8 %v
}
"#,
                &[],
            ),
        ];
        let mut failed = Vec::new();
        for (description, ir, expected) in cases {
            let got = codes(ir);
            if got != *expected {
                failed.push(format!("{description}: expected {expected:?}, got {got:?}"));
            }
        }
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    #[test]
    fn merged_free_table() {
        // Tests that a pointer merged by a `phi` is judged by what each incoming edge puts in it:
        // a root freed on an edge that brings another pointer is not freed through the `phi`.
        // Each case checks one function and compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "a replaced pointer is freed where the paths meet",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a replaced pointer is used, then freed, in a later block",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  br i1 %d, label %x, label %y
x:
  store i8 1, ptr %p
  br label %y
y:
  %q = getelementptr i8, ptr %p, i64 1
  %v = load i8, ptr %q
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a freed pointer is replaced with null",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %drop, label %m
drop:
  call void @free(ptr %a)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ null, %drop ]
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a replaced pointer is replaced again",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  br i1 %d, label %grow2, label %m2
grow2:
  call void @free(ptr %p)
  %e = call noalias ptr @malloc(i64 32)
  br label %m2
m2:
  %q = phi ptr [ %p, %m ], [ %e, %grow2 ]
  call void @free(ptr %q)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a loop replaces the pointer on each iteration",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br label %loop
loop:
  %p = phi ptr [ %a, %entry ], [ %b, %loop ]
  call void @free(ptr %p)
  %b = call noalias ptr @malloc(i64 8)
  br i1 %c, label %loop, label %out
out:
  call void @free(ptr %b)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "the path that replaces the pointer reaches the merge first",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %wait
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
wait:
  br label %keep
keep:
  br label %m
m:
  %p = phi ptr [ %b, %grow ], [ %a, %keep ]
  store i8 1, ptr %p
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "clang numbers the entry block that feeds the loop",
                ir: r#"
declare void @free(ptr)

define void @f(ptr %0) {
  br label %2
2:
  %3 = phi ptr [ %0, %1 ], [ %6, %5 ]
  %4 = icmp eq ptr %3, null
  br i1 %4, label %7, label %5
5:
  %6 = load ptr, ptr %3
  call void @free(ptr %3)
  br label %2
7:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "the path that reaches the merge later freed the pointer as well",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %wait
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
wait:
  call void @free(ptr %a)
  br label %keep
keep:
  br label %m
m:
  %p = phi ptr [ %b, %grow ], [ %a, %keep ]
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "one path frees the pointer and does not replace it",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %other
grow:
  call void @free(ptr %a)
  br label %m
other:
  %b = call noalias ptr @malloc(i64 16)
  call void @free(ptr %a)
  br label %m
m:
  %p = phi ptr [ %a, %grow ], [ %b, %other ]
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "the merged pointer is freed twice",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  call void @free(ptr %p)
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "the merged pointer is freed on one path, then on both",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  br i1 %d, label %x, label %y
x:
  call void @free(ptr %p)
  br label %y
y:
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "the old pointer is freed after the merged one",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  call void @free(ptr %p)
  call void @free(ptr %a)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "the old pointer, not the merged one, is used after the merge",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  store i8 1, ptr %a
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0008"],
            },
            Case {
                description: "the old pointer is freed after the merge, then the merged one",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  call void @free(ptr %a)
  call void @free(ptr %p)
  ret void
}
"#,
                expected: &["E0002", "E0002"],
            },
            Case {
                description: "the merged pointer is used after it is freed",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ]
  call void @free(ptr %p)
  store i8 1, ptr %p
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "a loop frees the same pointer on each iteration",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br label %loop
loop:
  %p = phi ptr [ %a, %entry ], [ %p, %loop ]
  call void @free(ptr %p)
  br i1 %c, label %loop, label %out
out:
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "a loop frees a merged pointer that only one path replaces",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f(i1 %c, i1 %d) {
entry:
  %a = call noalias ptr @malloc(i64 8)
  br i1 %c, label %grow, label %m
grow:
  call void @free(ptr %a)
  %b = call noalias ptr @malloc(i64 16)
  br label %m
m:
  %p = phi ptr [ %a, %entry ], [ %b, %grow ], [ %p, %m ]
  call void @free(ptr %p)
  br i1 %d, label %m, label %out
out:
  ret void
}
"#,
                expected: &["E0002"],
            },
        ]);
    }

    #[test]
    fn slot_null_test_table() {
        // Tests that a NULL test of a pointer loaded from a single-assignment stack slot decides
        // the allocation stored in that slot, the way clang -O0 spells `if (!p)`. Each case
        // checks one function and compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "malloc into a slot, return on NULL, free",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = alloca ptr
  %call = call noalias ptr @malloc(i64 8)
  store ptr %call, ptr %p
  %0 = load ptr, ptr %p
  %tobool = icmp ne ptr %0, null
  br i1 %tobool, label %use, label %out
use:
  %1 = load ptr, ptr %p
  call void @free(ptr %1)
  br label %out
out:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "realloc failure through slots frees the old pointer",
                ir: r#"
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define void @grow(ptr %buf, i64 %n, ptr %out) {
entry:
  %buf.addr = alloca ptr
  %out.addr = alloca ptr
  %nb = alloca ptr
  store ptr %buf, ptr %buf.addr
  store ptr %out, ptr %out.addr
  %0 = load ptr, ptr %buf.addr
  %call = call ptr @realloc(ptr %0, i64 %n)
  store ptr %call, ptr %nb
  %1 = load ptr, ptr %nb
  %tobool = icmp ne ptr %1, null
  br i1 %tobool, label %ok, label %fail
fail:
  %2 = load ptr, ptr %buf.addr
  call void @free(ptr %2)
  br label %done
ok:
  %3 = load ptr, ptr %nb
  %4 = load ptr, ptr %out.addr
  store ptr %3, ptr %4
  br label %done
done:
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a leak on the non-NULL path is still found through a slot",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %p = alloca ptr
  %call = call noalias ptr @malloc(i64 8)
  store ptr %call, ptr %p
  %0 = load ptr, ptr %p
  %isnull = icmp eq ptr %0, null
  br i1 %isnull, label %out, label %use
use:
  %1 = load ptr, ptr %p
  store i8 1, ptr %1
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a slot whose address is passed on does not decide the allocation",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @get(ptr)

define void @f() {
entry:
  %p = alloca ptr
  %call = call noalias ptr @malloc(i64 8)
  store ptr %call, ptr %p
  call void @get(ptr %p)
  %0 = load ptr, ptr %p
  %isnull = icmp eq ptr %0, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %call)
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a derived pointer kept in a slot does not decide the allocation",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %field = alloca ptr
  %call = call noalias ptr @malloc(i64 16)
  %gep = getelementptr inbounds i8, ptr %call, i64 8
  store ptr %gep, ptr %field
  %0 = load ptr, ptr %field
  %isnull = icmp eq ptr %0, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %call)
  br label %out
out:
  ret void
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn failed_realloc_table() {
        // Tests that the NULL edge of a failed realloc gives the old pointer back in the state
        // the pointer had before the call, and not always as owned. Each case checks one
        // function and compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "a failed realloc leaves the old pointer in the object that holds it",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)

define ptr @f(i64 %n) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %p = call noalias ptr @malloc(i64 8)
  store ptr %p, ptr %obj
  %q = call ptr @realloc(ptr %p, i64 %n)
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %fail, label %ok
fail:
  ret ptr %obj
ok:
  store ptr %q, ptr %obj
  ret ptr %obj
}
"#,
                expected: &[],
            },
            Case {
                description: "a failed realloc leaves the old pointer handed off",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)

define void @f(ptr %out, i64 %n) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  store ptr %p, ptr %out
  %q = call ptr @realloc(ptr %p, i64 %n)
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %fail, label %ok
fail:
  ret void
ok:
  store ptr %q, ptr %out
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "freeing the object after a failed realloc leaks the old pointer",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define ptr @f(i64 %n) {
entry:
  %obj = call noalias ptr @malloc(i64 16)
  %p = call noalias ptr @malloc(i64 8)
  store ptr %p, ptr %obj
  %q = call ptr @realloc(ptr %p, i64 %n)
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %fail, label %ok
fail:
  call void @free(ptr %obj)
  ret ptr null
ok:
  store ptr %q, ptr %obj
  ret ptr %obj
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a failed realloc of an owned pointer still leaks it",
                ir: r#"
declare noalias ptr @malloc(i64)
declare ptr @realloc(ptr, i64)
declare void @free(ptr)

define void @f(i64 %n) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %q = call ptr @realloc(ptr %p, i64 %n)
  %isnull = icmp eq ptr %q, null
  br i1 %isnull, label %fail, label %ok
fail:
  ret void
ok:
  call void @free(ptr %q)
  ret void
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn containment_chain_table() {
        // Tests that an object stored in another owned object counts as held only while a
        // chain of holders ends at an object the function keeps or returns. Each case checks
        // one function and compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "two objects that only hold each other both leak",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  store ptr %b, ptr %a
  store ptr %a, ptr %b
  ret void
}
"#,
                expected: &["E0007", "E0007"],
            },
            Case {
                description: "two objects that hold each other go with a returned member",
                ir: r#"
declare noalias ptr @malloc(i64)

define ptr @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  store ptr %b, ptr %a
  store ptr %a, ptr %b
  ret ptr %a
}
"#,
                expected: &[],
            },
            Case {
                description: "two objects that hold each other go with a returned holder",
                ir: r#"
declare noalias ptr @malloc(i64)

define ptr @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  %c = call noalias ptr @malloc(i64 16)
  store ptr %b, ptr %a
  store ptr %a, ptr %b
  store ptr %a, ptr %c
  ret ptr %c
}
"#,
                expected: &[],
            },
            Case {
                description: "an object held only by a leaked object leaks with that object",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  %c = call noalias ptr @malloc(i64 16)
  store ptr %a, ptr %b
  store ptr %b, ptr %c
  call void @free(ptr %c)
  ret void
}
"#,
                expected: &["E0007", "E0007"],
            },
            Case {
                description: "an owned object that is never freed is reported without its contents",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %a = call noalias ptr @malloc(i64 16)
  %b = call noalias ptr @malloc(i64 16)
  %c = call noalias ptr @malloc(i64 16)
  store ptr %a, ptr %b
  store ptr %b, ptr %c
  ret void
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn heap_field_reload_table() {
        // Tests that a pointer loaded from a field of an owned heap object is the pointer last
        // stored there, while nothing can have written the field since. Each case checks one
        // function and compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "a NULL test of the reload decides the stored allocation",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  %isnull = icmp eq ptr %l, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %buf)
  br label %out
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "freeing the reload frees the stored allocation",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "the reload is in a later block, reached by two paths",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  br i1 %c, label %a, label %b
a:
  br label %m
b:
  br label %m
m:
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a store to another struct field leaves the field alone",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %o = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 2
  store i32 1, ptr %o
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "freeing only the object on the non-NULL path leaks the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  %isnull = icmp eq ptr %l, null
  br i1 %isnull, label %out, label %use
use:
  br label %out
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the reload is freed twice",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "the reload and the stored register are both freed",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "another field is reloaded and freed",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 2
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the same index of another type is another field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %l.p = getelementptr inbounds %struct.other, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the field is overwritten before the reload",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  store ptr null, ptr %fld
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the field is overwritten through a byte offset",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %o = getelementptr inbounds i8, ptr %obj, i64 8
  store i64 0, ptr %o
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the field is overwritten from the next byte of an array member",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1, i64 0
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %o = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1, i64 1
  store i64 0, ptr %o
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1, i64 0
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a store at a variable index may overwrite the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %o = getelementptr inbounds ptr, ptr %obj, i64 %i
  store ptr null, ptr %o
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a store through an unknown pointer may overwrite the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %u = call ptr @lookup()
  store i32 0, ptr %u
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "an atomic write may overwrite the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %u = atomicrmw xchg ptr %fld, i64 0 seq_cst
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the field is stored on one path only",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  br i1 %c, label %a, label %m
a:
  store ptr %buf, ptr %fld
  br label %m
m:
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the field is loaded before the store",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  %l = load ptr, ptr %fld
  store ptr %buf, ptr %fld
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a loop reloads what the previous iteration stored",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  br label %loop
loop:
  %l = load ptr, ptr %fld
  call void @free(ptr %l)
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  br i1 %c, label %loop, label %out
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a vector store runs on into the next member",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %buf = call noalias ptr @malloc(i64 8)
  %prev = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 2
  store ptr %buf, ptr %fld
  store <2 x ptr> zeroinitializer, ptr %prev
  %l = load ptr, ptr %fld
  call void @free(ptr %l)
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
        ]);
    }

    #[test]
    fn heap_field_call_table() {
        // Tests that freeing a field of an owned heap object releases the pointer stored there even
        // when a call may have written the object since, and that such a reload decides nothing
        // else. Each case compares the exact list of diagnostic codes.
        run_table(&[
            Case {
                description: "init error path that frees the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %t.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %t = load ptr, ptr %t.p
  %isnull = icmp eq ptr %t, null
  br i1 %isnull, label %out, label %have
have:
  %r = call i32 @init(ptr nocapture %obj)
  %bad = icmp ne i32 %r, 0
  br i1 %bad, label %fail, label %good
fail:
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  br label %out
good:
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "init error path that does not free the field",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %t.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %t = load ptr, ptr %t.p
  %isnull = icmp eq ptr %t, null
  br i1 %isnull, label %out, label %have
have:
  %r = call i32 @init(ptr nocapture %obj)
  %bad = icmp ne i32 %r, 0
  br i1 %bad, label %fail, label %good
fail:
  br label %out
good:
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "the call may have replaced the field, so the stored register may be live",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %r = call i32 @init(ptr nocapture %obj)
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  %x = load i8, ptr %buf
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a captured object may be written by any later call",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  call void @register(ptr %obj)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  call void @tick()
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a NULL test after the call decides nothing",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %r = call i32 @init(ptr nocapture %obj)
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  %isnull = icmp eq ptr %l, null
  br i1 %isnull, label %out, label %use
use:
  call void @free(ptr %buf)
  br label %out
out:
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "another field is freed after the call",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %r = call i32 @init(ptr nocapture %obj)
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 2
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a field written by the call on one path is not exact after the merge",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @init(ptr nocapture)
declare void @register(ptr)
declare void @tick()
declare ptr @lookup()

define void @f(i1 %c, i64 %i) {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  br i1 %c, label %a, label %m
a:
  %r = call i32 @init(ptr nocapture %obj)
  br label %m
m:
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %buf)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "an intrinsic overwrites the field and releases nothing",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)

define void @f() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  call void @llvm.memset.p0.i64(ptr %obj, i8 0, i64 64, i1 false)
  %l.p = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %l = load ptr, ptr %l.p
  call void @free(ptr %l)
  call void @free(ptr %obj)
  ret void
}
"#,
                expected: &["E0007"],
            },
        ]);
    }

    #[test]
    fn heap_field_is_not_exact_after_an_assumed_read() {
        // Tests that `assume_external_reads` does not keep a heap field exact across a call that
        // is given the field's address: such a callee can store a new pointer there. The function
        // frees the field, has `posix_memalign` refill the field, and uses the new pointer. The
        // test checks the function with the option on and expects no diagnostics.
        let ir = r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)
declare i32 @posix_memalign(ptr nocapture, i64, i64)

define void @f() {
entry:
  %obj = call noalias ptr @malloc(i64 64)
  %fld = getelementptr inbounds %struct.obj, ptr %obj, i32 0, i32 1
  %buf = call noalias ptr @malloc(i64 8)
  store ptr %buf, ptr %fld
  %old = load ptr, ptr %fld
  call void @free(ptr %old)
  %r = call i32 @posix_memalign(ptr %fld, i64 64, i64 8)
  %new = load ptr, ptr %fld
  store i8 1, ptr %new
  call void @free(ptr %new)
  call void @free(ptr %obj)
  ret void
}
"#;
        let opts = CheckOptions {
            assume_external_reads: true,
            ..Default::default()
        };
        let got: Vec<&str> = check_ir("test.ll", ir, &opts)
            .diagnostics
            .iter()
            .map(|d| d.code)
            .collect();
        assert_eq!(got, Vec::<&str>::new());
    }

    #[test]
    fn inttoptr_of_a_ptrtoint_keeps_the_pointer() {
        // The kernel's `rcu_assign_pointer()` casts through `uintptr_t` before the store.
        struct Case {
            description: &'static str,
            ir: &'static str,
            expected: &'static [&'static str],
        }
        let cases = [
            Case {
                description: "store of a round-tripped pointer hands the allocation off",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %slot) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  store volatile ptr %q, ptr %slot
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "returning a round-tripped pointer is not a leak",
                ir: r#"
declare noalias ptr @malloc(i64)

define ptr @f() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  ret ptr %q
}
"#,
                expected: &[],
            },
            Case {
                description: "a round trip that is never stored still leaks",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  store i64 1, ptr %q
  ret void
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "use after free is found through a round trip",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  call void @free(ptr %p)
  store i64 1, ptr %q
  ret void
}
"#,
                expected: &["E0002"],
            },
            Case {
                description: "freeing the round-tripped pointer releases the allocation",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define void @f() {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  call void @free(ptr %q)
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "a round trip stored into the object itself is a copy, not a borrow",
                ir: r#"
define void @f(ptr %s) {
entry:
  %next = getelementptr inbounds i8, ptr %s, i64 8
  %i = ptrtoint ptr %s to i64
  %q = inttoptr i64 %i to ptr
  store volatile ptr %q, ptr %next
  ret void
}
"#,
                expected: &[],
            },
            Case {
                description: "arithmetic on the integer still loses provenance",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %slot) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i64
  %t = or i64 %i, 1
  %q = inttoptr i64 %t to ptr
  store ptr %q, ptr %slot
  ret void
}
"#,
                expected: &["W0001", "E0007"],
            },
            Case {
                description: "a round trip through a narrower integer truncates and is not folded",
                ir: r#"
declare noalias ptr @malloc(i64)

define void @f(ptr %slot) {
entry:
  %p = call noalias ptr @malloc(i64 8)
  %i = ptrtoint ptr %p to i32
  %q = inttoptr i32 %i to ptr
  store ptr %q, ptr %slot
  ret void
}
"#,
                expected: &["W0001", "E0007"],
            },
            Case {
                description: "an integer argument still loses provenance",
                ir: r#"
define void @f(i64 %i) {
entry:
  %q = inttoptr i64 %i to ptr
  store i64 1, ptr %q
  ret void
}
"#,
                expected: &["W0001"],
            },
            Case {
                description: "round trip of a parameter reports nothing",
                ir: r#"
define void @f(ptr %p, ptr %slot) {
entry:
  %i = ptrtoint ptr %p to i64
  %q = inttoptr i64 %i to ptr
  store ptr %q, ptr %slot
  ret void
}
"#,
                expected: &[],
            },
        ];
        for c in &cases {
            assert_eq!(codes(c.ir), c.expected, "{}", c.description);
        }
    }

    #[test]
    fn flag_guarded_allocation_table() {
        // `new = on ? malloc(n) : NULL;` and a later `if (on)`: the kernel's ip_ra_control().
        struct Case {
            description: &'static str,
            ir: &'static str,
            expected: &'static [&'static str],
        }
        let cases = [
            Case {
                description: "allocation under a flag owns nothing where the flag is later zero",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i8 %on, i1 %found) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  br i1 %found, label %match, label %out
match:
  %c2 = icmp ne i8 %on, 0
  br i1 %c2, label %drop, label %del
drop:
  call void @free(ptr %p)
  ret i32 1
del:
  ret i32 0
out:
  call void @free(ptr %p)
  ret i32 2
}
"#,
                expected: &[],
            },
            Case {
                description: "the flag reaches the second test through a widening and an eq test",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i8 %on) {
entry:
  %w = zext i8 %on to i32
  %c = icmp ne i32 %w, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %z = icmp eq i8 %on, 0
  br i1 %z, label %none, label %drop
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &[],
            },
            Case {
                description: "the same comparison of a parameter with a constant is one flag",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp sge i32 %sel, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &[],
            },
            Case {
                description: "comparisons of a parameter with different constants are two flags",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i32 %sel) {
entry:
  %c = icmp sge i32 %sel, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp sge i32 %sel, 1
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a comparison of two parameters is not a flag",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i32 %a, i32 %b) {
entry:
  %c = icmp sge i32 %a, %b
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp sge i32 %b, %a
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "allocation under a flag that is not freed where the flag is set leaks",
                ir: r#"
declare noalias ptr @malloc(i64)

define i32 @f(i8 %on) {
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
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a test of another parameter decides nothing",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i8 %on, i8 %other) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp ne i8 %other, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a flag loaded from memory can change between the tests",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(ptr %flag) {
entry:
  %a = load i8, ptr %flag
  %c = icmp ne i8 %a, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %b = load i8, ptr %flag
  %c2 = icmp ne i8 %b, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "allocation not dominated by the flag test is not guarded",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i8 %on, i1 %k) {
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
  %c2 = icmp ne i8 %on, 0
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
            Case {
                description: "a comparison with a constant other than zero is not a flag test",
                ir: r#"
declare noalias ptr @malloc(i64)
declare void @free(ptr)

define i32 @f(i8 %on) {
entry:
  %c = icmp ne i8 %on, 0
  br i1 %c, label %alloc, label %join
alloc:
  %p = call noalias ptr @malloc(i64 8)
  br label %join
join:
  %c2 = icmp ne i8 %on, 2
  br i1 %c2, label %drop, label %none
drop:
  call void @free(ptr %p)
  ret i32 1
none:
  ret i32 0
}
"#,
                expected: &["E0007"],
            },
        ];
        for c in &cases {
            assert_eq!(codes(c.ir), c.expected, "{}", c.description);
        }
    }
}
