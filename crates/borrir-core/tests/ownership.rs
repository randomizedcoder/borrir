use borrir_core::{CheckOptions, CheckResult, Severity, check_ir};

/// Check every diagnostic, including its function, so clean controls stay clean.
fn check_fixture(ir: &str, expected: &[(&str, &str)]) -> CheckResult {
    check_fixture_opts(ir, &CheckOptions::default(), expected)
}

fn check_fixture_opts(ir: &str, opts: &CheckOptions, expected: &[(&str, &str)]) -> CheckResult {
    let result = check_ir("fixture.ll", ir, opts);
    let got: Vec<_> = result
        .diagnostics
        .iter()
        .map(|d| (d.function.as_str(), d.code))
        .collect();
    assert_eq!(got, expected, "{:#?}", result.diagnostics);
    result
}

#[test]
fn merged_null() {
    let ir = include_str!("ir/merged-null.ll");
    let result = check_fixture(
        ir,
        &[
            ("@resize", "E0007"),
            ("@retry", "E0007"),
            ("@forwarded", "E0007"),
            ("@mixed", "E0007"),
            ("@mixed", "E0007"),
            ("@previous", "E0007"),
            ("@resize_twice", "E0002"),
        ],
    );
    assert!(result.diagnostics[0].message.contains("`%p`"));
}

#[test]
fn crossed_publish() {
    let ir = include_str!("ir/crossed-publish.ll");
    let result = check_fixture(
        ir,
        &[
            ("@crossed_leak", "E0007"),
            ("@crossed_uncorrelated", "E0007"),
        ],
    );
    assert!(
        result.diagnostics[0]
            .message
            .contains("owned allocation `%item` leaks at function return")
    );
}

#[test]
fn true_guard() {
    let ir = include_str!("ir/true-guard.ll");
    let result = check_fixture(ir, &[("@opaque_guard", "E0007")]);
    assert!(
        result.diagnostics[0]
            .message
            .contains("owned allocation `%item` leaks at function return")
    );
}

#[test]
fn tagged_field_publish() {
    // The kernel's tagged-pointer publish: `m->data = (unsigned long) tm`
    // stores the ptrtoint image into an integer field of a container that
    // outlives the frame. The image keeps the pointer's provenance, so the
    // store is a hand-off; so does the tag `or` on the image — one side
    // carries provenance, the other is an integer with none, so the result
    // is the same pointer with tag bits set. ORing two images together mixes
    // pointers: provenance dies there and keeps the row.
    let ir = include_str!("ir/tagged-field.ll");
    let result = check_fixture(
        ir,
        &[
            ("@tagged_local", "E0007"),
            ("@tagged_or_two_images", "E0007"),
            ("@tagged_or_two_images", "E0007"),
            ("@tagged_contained", "E0007"),
        ],
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.function == "@tagged_contained"
                && d.message.contains("owned allocation `%own` leaks"))
    );
}

#[test]
fn tagged_xchg() {
    // The kernel's tagged xchg publish (`store_rps_dev_flow_table_cnt`): the
    // allocation is tagged (`or` on the `ptrtoint` image) and published
    // through an inline-asm `xchg`, whose operand list the parser reaches
    // (`elementtype`). The image keeps provenance through the tag `or`, so a
    // callee that may keep the image keeps the allocation — the tagged image
    // hands off exactly like a pointer operand, and the store form pins the
    // same reading without the asm. The leak control never publishes.
    check_fixture_opts(
        include_str!("ir/tagged-xchg.ll"),
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[("@tagged_xchg_leak", "E0007")],
    );
}

#[test]
fn errout_phi() {
    // The kernel's `goto errout` pattern folds its error arms into one
    // error-code `phi` and branches on it before the return (`if (err &&
    // meta) meta_delete(meta)` in `em_meta_change`). The join reads (Live,
    // Escaped, Null), settles on Live, and the err==0 edge to the return
    // carries it — an edge only the published arm can take, since every
    // other arm's error code is nonzero. The walk records the phi's
    // zero-ness as it crosses each edge and refuses the hop its arm cannot
    // take. The unknown control feeds one arm a register error code — no
    // fact, the conservative walk, the row stays — and the leak control
    // discharges nothing.
    check_fixture_opts(
        include_str!("ir/errout-phi.ll"),
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@errout_phi_unknown", "E0007"),
            ("@errout_phi_leak", "E0007"),
        ],
    );
}

#[test]
fn heap_pub_after_borrow() {
    // `u32_change`'s two links, which only clear together. The flex-array
    // copy (`unsafe_memcpy(&n->sel, s, sel_size)` -> `llvm.memcpy` into one
    // field) used to release every field's copy of the object — the errout
    // path's reload of `n->pf` then named nothing, and its
    // `free_percpu(n->pf)` discharged nothing. And the publish after the
    // borrow (`tcf_exts_init(&n->exts, ...)` escapes the container without
    // its contents; `rcu_assign_pointer(*ins, n)` hands it over later) has
    // to speak for the contents even though the container was already
    // handed off once. The controls: the freed container takes nothing with
    // it (the publish through it is a use-after-free beside the row), and
    // the intrinsic that overwrites the field itself releases that field's
    // copy — the buffer is genuinely gone from the object.
    check_fixture_opts(
        include_str!("ir/heap-pub-after-borrow.ll"),
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@publish_after_free", "E0002"),
            ("@publish_after_free", "E0007"),
            ("@memcpy_same_field", "E0007"),
        ],
    );
}

#[test]
fn same_statement_arms() {
    // The kernel's alloc-profiling `if` splits one kzalloc into two calls that
    // share the statement's !dbg location. The loop backedge makes each arm's
    // block CFG-reachable from the other, which used to make the exit test of
    // the loop-carried phi refuse to decide either root, so one allocation
    // statement reported two leak rows. Same-location arms are one statement,
    // never concurrently live; different locations stay two statements.
    check_fixture(
        include_str!("ir/same-statement-arms.ll"),
        &[
            ("@loop_two_statements", "E0007"),
            ("@loop_two_statements", "E0007"),
            ("@loop_two_statements", "E0007"),
            ("@loop_two_statements", "E0007"),
            ("@loop_same_statement_leak", "E0007"),
            ("@loop_same_statement_leak", "E0007"),
        ],
    );
}

#[test]
fn inline_arms() {
    // One inlined allocation statement (`kzalloc_node` → the size arms under
    // the alloc-profiling `if`) expands into calls whose `!dbg` locations
    // differ per inline line, with LLVM emitting the outermost location twice
    // — a `distinct` copy per profiling arm, identical content, distinct ids.
    // The raw ids never grouped the arms, so the merge phi's null test was
    // refused and the loop carried the merge as live at the return. The
    // statement the inline chain ends at decides sameness, so the null test
    // decides the arms' roots. The leak control exits the body before the
    // publish while the merge is non-NULL, and the two-statements control
    // chains the second group elsewhere; both keep their rows.
    check_fixture(
        include_str!("ir/inline-arms.ll"),
        &[
            ("@inline_arms_leak", "E0007"),
            ("@inline_arms_leak", "E0007"),
            ("@inline_arms_leak", "E0007"),
            ("@inline_arms_leak", "E0007"),
            ("@inline_two_statements", "E0007"),
            ("@inline_two_statements", "E0007"),
            ("@inline_two_statements", "E0007"),
            ("@inline_two_statements", "E0007"),
        ],
    );
}

#[test]
fn stale_parent_child() {
    // A container whose defining block re-executes in a loop holds a child
    // from an earlier iteration, and the container's failed-allocation arm is
    // the only ret view that still carries the child. `held_roots` counts a
    // NULL parent as never having been there, which claims the child on that
    // arm — but the parent's register is NULL this iteration while the child
    // sits in the object the path handed off in the earlier one. The control
    // never stores its child, so the child is plain live and keeps its row.
    check_fixture_opts(
        include_str!("ir/stale-parent-child.ll"),
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[("@stale_parent_live_child", "E0007")],
    );
}

#[test]
fn region_handoff() {
    // A pointer stored into a stack-struct field goes with the region a call
    // may keep even when the call's argument addresses an ancestor of the
    // field (`br_switchdev_mdb_notify` stores `complete_info` into
    // `mdb.obj.complete_priv` and hands `&mdb.obj` to
    // `switchdev_port_obj_add`): a callee that may keep the region may keep,
    // free, or replace what any slot within it holds, so the stored pointer
    // escapes with contents. The ancestor test is the field-slot key's
    // comma-boundary prefix, and the exact form passes the field's own
    // address. The leak control never publishes — a stack slot is no holder
    // at return — and the sibling control stores into another object, which
    // the region does not cover; both keep their rows.
    check_fixture_opts(
        include_str!("ir/region-handoff.ll"),
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@region_handoff_leak", "E0007"),
            ("@region_handoff_sibling", "E0007"),
        ],
    );
}

#[test]
fn either_or_publish() {
    // The kernel's either-or: the race's winner publishes the allocation and
    // its loser frees it, and the join reads (Escaped, Freed) as MaybeFreed.
    // Every path discharged the root its own way — publish, free, or the
    // NULL arm of its own null test — so no leak is claimed; the phi-null
    // form pins that the merge phi counts as a carrier. The control's hold
    // arm discharges nothing and keeps its row.
    check_fixture(
        include_str!("ir/either-or-publish.ll"),
        &[("@either_or_leak", "E0007")],
    );
}

#[test]
fn field_stable_call() {
    // A callee that receives the slot's address `readonly` cannot have
    // written it — the sysctl `proc_do*` handlers take the table
    // `const struct ctl_table *` — so the store into `tbl.data` survives
    // `proc_dostring(&tbl)` and the reload names the stored pointer. Without
    // the attribute the callee may rewrite the field and the reload names
    // nothing (the `proc_tcp_fastopen_key` shape).
    let ir = include_str!("ir/field-stable-call.ll");
    let result = check_fixture(
        ir,
        &[
            ("@field_slot_plain_call_still_blocks", "E0007"),
            ("@slot_plain_call_before_load_still_blocks", "E0007"),
        ],
    );
    assert!(
        result
            .diagnostics
            .iter()
            .all(|d| !d.function.contains("readonly"))
    );
}

#[test]
fn slot_call_order() {
    // The call that takes the slot's address can have written the slot when
    // it returns, so a load after it names no root; a call after the load
    // has not run yet, so the load still names the stored pointer and the
    // free through the reload consumes the allocation.
    check_fixture(
        include_str!("ir/slot-call-order.ll"),
        &[("@call_before_load_still_blocks", "E0007")],
    );
}

/// An inline-assembly operand list carrying `elementtype(...)` used to be
/// cut short at the last `elementtype(` instead of the list opener, so no
/// operand reached the checker and `--escape-on-call` could not see the
/// publish. The unconditional xchg hands the allocation off through its
/// operand; the cmpxchg under a NULL guard does not (the skip edge joins
/// the publish edge), and a register-only list without parentheses still
/// parses.
#[test]
fn asm_elementtype() {
    let ir = include_str!("ir/asm-elementtype.ll");
    check_fixture(
        ir,
        &[
            ("@asm_xchg_publish", "E0007"),
            ("@asm_xchg_publish", "E0007"),
            ("@asm_cmpxchg_maybe", "E0007"),
            ("@asm_cmpxchg_maybe", "E0007"),
            ("@asm_reg_args", "E0007"),
        ],
    );
    check_fixture_opts(
        ir,
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@asm_cmpxchg_maybe", "E0007"),
            ("@asm_cmpxchg_maybe", "E0007"),
        ],
    );
}

/// A publish after a maybe-free join hands the allocation off through the
/// `phi` the freed path fed NULL (the kernel's `kfree(map); map = NULL;`
/// then `queue->rps_map = map`), but only while the root's own register
/// goes quiet after the hand-off: a use of it past the publish is a use of
/// freed memory on the freed path, so that shape keeps its rows.
#[test]
fn postfree_publish() {
    check_fixture(
        include_str!("ir/postfree-publish.ll"),
        &[
            ("@postfree_stale_alias", "E0008"),
            ("@postfree_stale_alias", "E0007"),
            ("@postfree_guarded_alias", "E0008"),
            ("@postfree_guarded_alias", "E0007"),
        ],
    );
}

/// A stack-struct field is a slot keyed on the `alloca` and the constant
/// index path, so a fresh `getelementptr` per statement addresses the same
/// field; the call, ambiguity, and opaque-store guards match the plain-slot
/// ones.
#[test]
fn field_slots() {
    check_fixture(
        include_str!("ir/field-slots.ll"),
        &[
            ("@field_slot_struct_call_between", "E0007"),
            ("@field_slot_two_stored", "E0007"),
            ("@field_slot_two_stored", "E0007"),
            ("@field_slot_whole_struct_int_store", "E0007"),
        ],
    );
}

#[test]
fn pointer_copies() {
    check_fixture(
        include_str!("ir/pointer-copies.ll"),
        &[
            ("@maybe_return", "E0007"),
            ("@maybe_return_direct", "E0007"),
            ("@trunc", "W0001"),
            ("@trunc", "E0007"),
            ("@other_space", "W0001"),
            ("@non_integral", "W0001"),
        ],
    );
    check_fixture(
        include_str!("ir/wide-pointer.ll"),
        &[("@trunc", "W0001"), ("@trunc", "E0007")],
    );
}

#[test]
fn flag_guarded_allocations() {
    check_fixture(
        include_str!("ir/flags.ll"),
        &[
            ("@different_constants", "E0007"),
            ("@two_parameters", "E0007"),
            ("@never_freed", "E0007"),
            ("@other_parameter", "E0007"),
            ("@read_twice", "E0007"),
            ("@not_dominated", "E0007"),
            ("@nonzero_constant", "E0007"),
            ("@multiline", "E0007"),
            ("@comment", "E0007"),
            ("@reversed_operands", "E0007"),
            ("@different_predicates", "E0007"),
            ("@truncated", "E0007"),
        ],
    );
}

#[test]
fn error_band_guards() {
    check_fixture(
        include_str!("ir/iserr-band.ll"),
        &[
            ("@wrong_constant", "E0007"),
            ("@constant_first", "E0007"),
            ("@band_of_parameter", "E0007"),
            ("@null_leaf_after_alloc", "E0007"),
        ],
    );
}

#[test]
fn captured_slot_hands_off_contents() {
    let ir = include_str!("ir/captured-slot.ll");
    // Without the flag the stored pointer stays this function's to drop — including
    // the loads through the slot, which name the stored pointer (and free, test or
    // hand off it) only while no callee can have written the slot. The hand-off
    // through a store into memory that outlives the frame needs no flag; it is the
    // same rule as for a stored pointer directly in the slot.
    check_fixture(
        ir,
        &[
            ("@reload_null_test", "E0007"),
            ("@maybe_capture", "E0007"),
            ("@one_of_two_slots", "E0007"),
            ("@one_of_two_slots", "E0007"),
            ("@nocapture_callee", "E0007"),
            ("@ambiguous_slot", "E0007"),
            ("@ambiguous_slot", "E0007"),
            ("@guard_in_branch", "E0007"),
            ("@reload_after_capture_freed_twice", "E0007"),
            ("@read_before_store", "E0007"),
            ("@two_values_second_store_intervenes", "E0007"),
            ("@two_values_second_store_intervenes", "E0007"),
        ],
    );
    // With it, only the slot whose address a capturing callee may keep is handed
    // off, and only along the edge the capture is on. The reload in another block
    // still names the stored pointer while no callee can have written the slot, so
    // the NULL test in @guard_in_branch clears the allocation too; the reloads
    // after the capture and before the store name nothing — @reload_after_capture_freed_twice
    // stays free of a double free, and @read_before_store does not free through the
    // stale load either. A slot with two stored pointers where a second store can
    // sit between the storing branch and the load names nothing, and both
    // allocations leak; the one where the storing branch dominates the load hands
    // off through the store into the external object.
    check_fixture_opts(
        ir,
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@maybe_capture", "E0007"),
            ("@one_of_two_slots", "E0007"),
            ("@nocapture_callee", "E0007"),
            ("@ambiguous_slot", "E0007"),
            ("@ambiguous_slot", "E0007"),
            ("@two_values_second_store_intervenes", "E0007"),
            ("@two_values_second_store_intervenes", "E0007"),
        ],
    );
}

#[test]
fn field_flags_load_twice() {
    let ir = include_str!("ir/flag-field.ll");
    // A NULL test of a field of one object is a flag like an integer parameter when the
    // field is stable across the interval: the allocation guarded by one test owns nothing
    // on the edge that takes the other. The stores and calls that break the interval are
    // the plan's negatives — a store to the guard field, a callee that may write the
    // object, another field, a variable index — and the base-register discipline's own: a
    // re-load of the same place can be another pointer to the object, while a re-load of a
    // different place cannot, in this model. A writer after the second test is outside the
    // interval, and the fresh allocation between the tests (the node->dev store) is no
    // object the base register held before it. Two loads in one block are their own pair
    // whose interval is the whole block — `@same_block_pair_store_keeps_report` — which
    // is also what keeps a loop from running between them unseen. All flagless: no
    // option changes any row.
    check_fixture(
        ir,
        &[
            ("@store_between_keeps_report", "E0007"),
            ("@mutating_callee_between_keeps_report", "E0007"),
            ("@different_field_no_flag", "E0007"),
            ("@variable_index_no_flag", "E0007"),
            ("@reload_writer_keeps_report", "E0007"),
            ("@same_block_pair_store_keeps_report", "E0007"),
        ],
    );
}

#[test]
fn field_flags_compiled_probe() {
    // The clang-compiled probe of `docs/probes/guard.c`. Without the corpus flags the
    // allocator between the tests receives the base register, and an argument an external
    // callee may write through breaks the interval — the flag stays retired and the node
    // leaks. With them the allocator reads the object only (`--assume-external-reads`),
    // the interval is writer-free and the two tests are one flag; the hand-off under the
    // second test needs `--escape-on-call` to clear the other edge.
    let ir = include_str!("ir/clang-guard.ll");
    check_fixture(ir, &[("@register_thing", "E0007")]);
    check_fixture_opts(
        ir,
        &CheckOptions {
            escape_on_call: true,
            assume_external_reads: true,
            ..CheckOptions::default()
        },
        &[],
    );
}

#[test]
fn frees_rule_argument_names_memory() {
    let ir = include_str!("ir/frees-through.ll");
    // A frees-rule argument that names the stack slot (`destroy(&w)`) frees what the
    // slot holds at the call — the same last-store reading a load of the slot gets
    // — and the same for a field of an owned heap object. Memory a call may have
    // written in between names nothing: the callee may have replaced the contents,
    // and whoever replaced a slot did not have to free what was in it (unlike a
    // heap field, whose writer had to release the old value to store a new one).
    // The slot's own root is claimed by every call naming it, so the second claim
    // in @freed_twice_claims_once is the pre-existing reading of the slot
    // argument, while the contents are claimed exactly once.
    check_fixture(
        ir,
        &[
            ("@two_values_not_freed", "E0007"),
            ("@two_values_not_freed", "E0007"),
            ("@non_frees_callee", "E0007"),
            ("@capture_before_free", "E0007"),
            ("@freed_twice_claims_once", "E0002"),
            ("@field_two_values_not_freed", "E0007"),
            ("@field_two_values_not_freed", "E0007"),
        ],
    );
    // --escape-on-call hands the contents of a captured slot off with the slot, so
    // the allocations in @non_frees_callee and @capture_before_free escape there;
    // the frees-rule claims themselves are flag-independent.
    check_fixture_opts(
        ir,
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[
            ("@two_values_not_freed", "E0007"),
            ("@two_values_not_freed", "E0007"),
            ("@freed_twice_claims_once", "E0002"),
            ("@field_two_values_not_freed", "E0007"),
            ("@field_two_values_not_freed", "E0007"),
        ],
    );
}

#[test]
fn frees_through_compiled_probe() {
    // The clang-compiled probe of `docs/probes/slot.c`: the callee frees the
    // slot's contents, and the allocation never reaches another register.
    let ir = include_str!("ir/clang-frees-through.ll");
    check_fixture(ir, &[]);
}

#[test]
fn captured_slot_load_names_stored_pointer() {
    // The clang-compiled probe of the shape in `captured-slot.ll`: the NULL guard
    // reads the slot *before* the capturing call, and that read alone is what makes
    // the guard able to clear the allocation. Without the flag the hand-off never
    // happens and the leak is real.
    let ir = include_str!("ir/clang-captured-slot.ll");
    check_fixture(ir, &[("@reload_null_test", "E0007")]);
    check_fixture_opts(
        ir,
        &CheckOptions {
            escape_on_call: true,
            ..CheckOptions::default()
        },
        &[],
    );
}

fn w0001_rows() -> Vec<(&'static str, &'static str)> {
    [
        "@returned",
        "@stored_value",
        "@loaded",
        "@stored",
        "@freed",
        "@copied",
        "@through_phi",
        "@through_select",
        "@through_gep",
        "@chain",
    ]
    .iter()
    .map(|f| (*f, "W0001"))
    .collect()
}

#[test]
fn w0001_deref_gate() {
    // K4: W0001 is a note unless the synthesized pointer is used for a memory access in the
    // function — a load/store through it, a memcpy/memmove/memset through it, a freed/moved
    // argument, or any of those reached through a phi/select/gep/integer chain.
    let ir = include_str!("ir/w0001-deref.ll");
    let notes = ["@returned", "@stored_value"];
    let warnings = [
        "@loaded",
        "@stored",
        "@freed",
        "@copied",
        "@through_phi",
        "@through_select",
        "@through_gep",
        "@chain",
    ];

    let result = check_fixture(ir, &w0001_rows());
    for diag in &result.diagnostics {
        if diag.code != "W0001" {
            continue;
        }
        let expected = if notes.contains(&diag.function.as_str()) {
            Severity::Note
        } else if warnings.contains(&diag.function.as_str()) {
            Severity::Warning
        } else {
            panic!("unexpected W0001 in {}", diag.function);
        };
        assert_eq!(diag.severity, expected, "{}: {:?}", diag.function, diag);
    }
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|d| d.code == "W0001")
            .count(),
        notes.len() + warnings.len(),
        "every fixture function reports exactly one W0001"
    );
    assert_eq!(result.warning_count(), warnings.len());
    assert_eq!(result.note_count(), notes.len());

    // `deny_warnings` escalates a warning, never a note.
    let denied = check_fixture_opts(
        ir,
        &CheckOptions {
            deny_warnings: true,
            ..CheckOptions::default()
        },
        &w0001_rows(),
    );
    for diag in &denied.diagnostics {
        if diag.code != "W0001" {
            continue;
        }
        let expected = if notes.contains(&diag.function.as_str()) {
            Severity::Note
        } else {
            Severity::Error
        };
        assert_eq!(diag.severity, expected, "{}", diag.function);
    }
}

#[test]
fn callee_publish() {
    // The publish through a callee. `br_vlan_add`'s pcpu stats are contained
    // in the kzalloc'd vlan object, and the publish that hands the object
    // over is inside the module-defined callee `__vlan_add`, whose store
    // links the object into the tree — the caller only sees a borrow.
    // `pktgen_add_device`'s flows are published the same way, one callee
    // deeper (`add_dev_to_thread` -> `list_add_rcu` -> `__list_add_rcu`,
    // only the last stores), so the summary `callee_publishes` is derived
    // from the callee's IR and propagated transitively. The controls: a
    // callee that only contains (its own stack, at any depth of chain) and
    // an external callee that promises `nocapture` publish nothing — the
    // object is genuinely the caller's to drop — and a publish of the
    // child alone clears only the child's row.
    check_fixture(
        include_str!("ir/callee-publish.ll"),
        &[
            ("@contain_only", "E0007"),
            ("@transitive_contain_only", "E0007"),
            ("@publish_nocapture", "E0007"),
            ("@child_published_parent_leaks", "E0007"),
        ],
    );
}

#[test]
fn walk_phi_facts() {
    // The allocation's own null test decides the loop-carried `phi` that
    // merges it with the list's initial NULL (`load_good_table`'s
    // `db = n`, republished into the global in the second loop): the walk
    // records the null test's NonZero decision for the `malloc` result on
    // the only live arm, and the list `phi`'s backedge arm resolves
    // through that recorded fact, so the second loop's exit — which would
    // avoid the publish — contradicts it. The old walk refused to resolve
    // a register arm ("names an unknown value"), so the exit stayed
    // walkable and the row fired. The control drops the null test alone:
    // with no recorded fact the walk cannot decide the list `phi`, and
    // the row stays.
    check_fixture(
        include_str!("ir/walk-phi-facts.ll"),
        &[("@loop_publish_untested", "E0007")],
    );
}
