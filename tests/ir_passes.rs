//! Optimizer and IR invariants: every pass must leave a verifiable module with
//! intact dominance and type information.

use aster_ir::{build, compute_dominators, verify, Module};
use aster_opt::{optimize, run_pass, OptOptions};
use aster_parse::parse_file;
use aster_types::{check, CheckOptions};

fn build_src(src: &str) -> Module {
    let parsed = parse_file("ir.aster", src).unwrap();
    let typed = check(
        &parsed.program,
        &CheckOptions {
            require_main: false,
        },
    )
    .unwrap();
    let module = build(&typed);
    verify(&module).unwrap();
    module
}

const PROGRAMS: &[&str] = &[
    "fn main() -> i32 { if 1 < 2 { 3 } else { 4 } }",
    "fn main() -> i32 { let mut x = 0; while x < 5 { x = x + 1; } x }",
    "enum E { A, B(i32) } fn main() -> i32 { let e: E = B(2); match e { A => 1, B(v) => v } }",
    "struct P { x: i32 } fn main() -> i32 { let p = P { x: 1 }; p.x }",
    "fn f(x: i32) -> i32 { x + 1 } fn main() -> i32 { f(1) + f(2) }",
    "fn main() -> i32 { if true && false || true { 1 } else { 0 } }",
    "fn main() -> i32 { let a = 1; let b = 2; (a + b) * (a - b) }",
    "trait T { fn t(self) -> i32; } impl T for i32 { fn t(self) -> i32 { self } } fn main() -> i32 { 3.t() }",
    "fn main() -> i32 { let x = 1; { let y = 2; x + y } }",
    "fn main() -> i32 { let mut i = 0; let mut s = 0; while i < 10 { if i % 2 == 0 { s = s + i; } else { s = s - 1; } i = i + 1; } s }",
];

#[test]
fn every_pass_preserves_verifiability() {
    for (index, source) in PROGRAMS.iter().enumerate() {
        let module = build_src(source);
        for pass in [
            "constant-fold",
            "inline",
            "copy-propagation",
            "licm",
            "dce",
        ] {
            let result = run_pass(&module, pass)
                .unwrap_or_else(|err| panic!("case {index} pass {pass}: {err}"));
            verify(&result).unwrap_or_else(|err| panic!("case {index} pass {pass}: {err}"));
        }
    }
}

#[test]
fn optimizer_pipeline_preserves_dominance_and_types() {
    for (index, source) in PROGRAMS.iter().enumerate() {
        let module = build_src(source);
        let result = optimize(&module, &OptOptions::default()).unwrap();
        verify(&result.module)
            .unwrap_or_else(|err| panic!("case {index} optimized: {err}"));
        for function in &result.module.funcs {
            let dom = compute_dominators(function);
            for block in &function.blocks {
                if block.id != function.entry && dom.reachable.contains(&block.id) {
                    assert!(
                        dom.idom.contains_key(&block.id),
                        "case {index}: reachable bb{} has no idom",
                        block.id
                    );
                }
                for inst in &block.insts {
                    assert!(
                        function.value_ty(inst.value).is_some(),
                        "case {index}: value missing type"
                    );
                }
            }
        }
        assert!(result.passes.len() >= 5);
    }
}

#[test]
fn verifier_rejects_bad_phi_edges() {
    let mut module = build_src("fn main() -> i32 { if true { 1 } else { 2 } }");
    let function = &mut module.funcs[0];
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            if let aster_ir::InstKind::Phi { incoming } = &mut inst.kind {
                if let Some((_, value)) = incoming.first_mut() {
                    *value = 9999;
                }
            }
        }
    }
    assert!(verify(&module).is_err());
}
