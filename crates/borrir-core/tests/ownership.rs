use borrir_core::{CheckOptions, CheckResult, check_ir};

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
