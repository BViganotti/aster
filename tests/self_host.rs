//! Self-hosted lexer bootstrap: output matches the Rust reference and the
//! compiler produces byte-identical WASM on repeated invocations.

use aster_self::{default_cases, reference_summary, run, run_self_hosted, Case};

#[test]
fn bootstrap_cases_match_reference() {
    let report = run(&default_cases()).unwrap();
    assert!(report.deterministic);
    assert!(report.ok(), "{:?}", report.failures);
    assert_eq!(report.matched, report.cases);
    assert!(report.stage1_wasm_bytes > 0);
    assert_eq!(report.stage1_wasm_bytes, report.stage2_wasm_bytes);
}

#[test]
fn bootstrap_handles_examples() {
    let mut cases = Vec::new();
    for path in ["examples/hello.aster", "examples/enums.aster", "examples/structs.aster"] {
        let source = std::fs::read_to_string(path).unwrap();
        cases.push(Case {
            name: path.into(),
            source,
        });
    }
    let report = run(&cases).unwrap();
    assert!(report.ok(), "{:?}", report.failures);
    assert_eq!(report.matched, cases.len());
    assert_eq!(reference_summary("fn main() {}"), reference_summary("fn main() {}"));
    assert_eq!(reference_summary(""), "0\n0\n0\n0\n");
    assert!(run_self_hosted(&[], "").is_err());
}
