use borrir_core::{CheckOptions, CheckResult, check_ir};

/// Check every diagnostic, including its function, so clean controls stay clean.
fn check_fixture(ir: &str, expected: &[(&str, &str)]) -> CheckResult {
    let result = check_ir("fixture.ll", ir, &CheckOptions::default());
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
