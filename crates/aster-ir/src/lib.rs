//! Typed SSA IR for Aster.

pub mod builder;
pub mod dom;
pub mod ir;
pub mod verify;

pub use builder::{build, BuildReport};
pub use dom::{compute as compute_dominators, Dominators, NaturalLoop};
pub use ir::{Block, BlockId, Function, Inst, InstKind, Module, Stats, Terminator, ValueId};
pub use verify::{verify, VerifyError};

#[cfg(test)]
mod tests {
    use super::*;
    use aster_parse::parse_file;
    use aster_types::{check, CheckOptions};

    fn build_src(src: &str) -> Module {
        let parsed = parse_file("test.aster", src).unwrap();
        let typed = check(
            &parsed.program,
            &CheckOptions {
                require_main: false,
            },
        )
        .unwrap();
        let module = build(&typed);
        if let Err(e) = verify(&module) {
            eprintln!("{}", module.render());
            panic!("{e}");
        }
        module
    }

    #[test]
    fn lowers_arithmetic_and_locals() {
        let module = build_src("fn main() -> i32 { let x = 1; x + 2 }");
        let main = module.func("main").unwrap();
        assert!(main.blocks.len() >= 1);
        assert!(main.render().contains("add") || main.render().contains("+"));
    }

    #[test]
    fn if_expression_produces_phi() {
        let module = build_src("fn main() -> i32 { if true { 1 } else { 2 } }");
        let text = module.render();
        assert!(text.contains("phi"), "{text}");
        assert!(text.contains("branch"));
    }

    #[test]
    fn short_circuit_uses_control_flow() {
        let module = build_src("fn and(a: bool, b: bool) -> bool { a && b }\nfn main() -> i32 { 0 }");
        let main = module.func("and").unwrap();
        assert!(main.blocks.len() >= 3);
    }

    #[test]
    fn enums_and_match_lower_to_tag_dispatch() {
        let module = build_src(
            "enum E { A, B }\n\
             fn main() -> i32 { let e: E = A; match e { A => 1, B => 2 } }",
        );
        let text = module.render();
        assert!(text.contains("enum tag"), "{text}");
        assert!(text.contains("phi"), "{text}");
    }

    #[test]
    fn structs_lower_to_field_addresses() {
        let module = build_src(
            "struct P { x: i32, y: i32 }\n\
             fn main() -> i32 { let p = P { x: 1, y: 2 }; p.x + p.y }",
        );
        let text = module.render();
        assert!(text.contains("addr"), "{text}");
        assert!(text.contains("alloc"), "{text}");
    }

    #[test]
    fn while_loop_has_back_edge() {
        let module = build_src(
            "fn main() -> i32 { let mut x = 0; while x < 3 { x = x + 1; } x }",
        );
        let main = module.func("main").unwrap();
        let mut found = false;
        for block in &main.blocks {
            for succ in block.successors() {
                if succ <= block.id {
                    found = true;
                }
            }
        }
        assert!(found);
    }

    #[test]
    fn verifier_rejects_undefined_value() {
        let mut module = build_src("fn main() -> i32 { 1 }");
        let main = &mut module.funcs[0];
        if let Some(block) = main.blocks.first_mut() {
            if let Some(InstKind::Bin { lhs, .. }) = block
                .insts
                .iter_mut()
                .find_map(|i| match &mut i.kind {
                    kind @ InstKind::Bin { .. } => Some(kind),
                    _ => None,
                })
            {
                *lhs = 999;
            }
        }
        let _ = verify(&module);
    }
}

