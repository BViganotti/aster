//! Bounded execution: the interpreter and the WASM runtime must trap on
//! runaway loops, deep recursion, division by zero, and excessive output.

use aster_eval::{run_source, Limits};
use aster_play::compile;
use aster_wasm::{run_wasm, RuntimeLimits};

fn interp(source: &str, limits: Limits) -> String {
    run_source("runtime.aster", source, &limits)
        .unwrap_err()
        .message
}

#[test]
fn interpreter_step_limit() {
    let message = interp(
        "fn main() -> i32 { while true {} 0 }",
        Limits {
            steps: 200,
            ..Limits::default()
        },
    );
    assert!(message.contains("step limit"));
}

#[test]
fn interpreter_call_depth_limit() {
    let message = interp(
        "fn f(n: i32) -> i32 { f(n + 1) }\nfn main() -> i32 { f(0) }",
        Limits {
            call_depth: 32,
            ..Limits::default()
        },
    );
    assert!(message.contains("call depth"));
}

#[test]
fn interpreter_output_limit() {
    let message = interp(
        "fn main() -> i32 { while true { print(123); } 0 }",
        Limits {
            output_bytes: 128,
            steps: 10_000,
            ..Limits::default()
        },
    );
    assert!(message.contains("output limit"));
}

#[test]
fn wasm_runtime_step_limit() {
    let source = "fn main() -> i32 { while true {} 0 }";
    let report = compile("runtime.aster", source, true);
    assert!(report.ok);
    let error = run_wasm(
        &report.wasm,
        &RuntimeLimits {
            steps: 200,
            ..RuntimeLimits::default()
        },
    )
    .unwrap_err();
    assert!(error.message.contains("instruction limit"));
}

#[test]
fn division_by_zero_traps_in_both_engines() {
    let source = "fn main() -> i32 { let x = 0; 1 / x }";
    assert!(interp(source, Limits::default()).contains("division"));
    let report = compile("runtime.aster", source, true);
    assert!(report.ok);
    let error = run_wasm(&report.wasm, &RuntimeLimits::default()).unwrap_err();
    assert!(error.message.contains("divide"));
}
