//! Hard limits: large, deep, and malformed inputs fail without panics and with
//! bounded reports.

use aster_lex::{lex, MAX_SOURCE_BYTES};
use aster_play::compile;

#[test]
fn source_size_is_rejected() {
    let source = "a".repeat(MAX_SOURCE_BYTES + 1);
    assert!(lex(&source).is_err());
    let report = compile("huge.aster", &source, false);
    assert!(!report.ok);
    assert!(!report.diagnostics.is_empty());
    assert!(report.diagnostics[0].message.contains("limit"));
}

#[test]
fn token_count_is_rejected() {
    let source = "a ".repeat(220_000);
    let report = compile("tokens.aster", &source, false);
    assert!(!report.ok);
    assert!(report.diagnostics[0].message.contains("limit"));
}

#[test]
fn nesting_depth_is_rejected() {
    let source = format!("fn main() -> i32 {{ {}1{} }}", "(".repeat(200), ")".repeat(200));
    let report = compile("deep.aster", &source, false);
    assert!(!report.ok);
    assert!(report.diagnostics[0].stage == "parse");
}

#[test]
fn long_identifiers_and_strings_are_rejected() {
    let identifier = format!("fn main() -> i32 {{ let {} = 1; 0 }}", "a".repeat(300));
    let report = compile("ident.aster", &identifier, false);
    assert!(!report.ok);
    let string = format!("fn main() -> i32 {{ print(\"{}\"); 0 }}", "x".repeat(70_000));
    let report = compile("string.aster", &string, false);
    assert!(!report.ok);
}

#[test]
fn empty_source_is_bounded_and_has_no_main() {
    let report = compile("empty.aster", "", false);
    assert!(!report.has_main);
    assert!(report.tokens.len() <= 1);
    assert!(report.diagnostics.len() <= 8);
}

#[test]
fn many_items_are_bounded() {
    let mut source = String::new();
    for index in 0..5_000 {
        source.push_str(&format!("fn f{index}() -> i32 {{ {index} }}\n"));
    }
    source.push_str("fn main() -> i32 { 0 }\n");
    let report = compile("many.aster", &source, false);
    // Either it compiles within the item limit or fails with a limit error.
    assert!(report.diagnostics.len() <= 8);
    assert!(report.ir.len() < 8_000_000);
    assert!(report.wasm.len() < 8_000_000);
}
