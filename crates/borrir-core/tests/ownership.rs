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
        ],
    );
    assert!(result.diagnostics[0].message.contains("`%p`"));
}
