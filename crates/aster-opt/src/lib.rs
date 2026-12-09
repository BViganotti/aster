//! Optimizer passes. Every pass is verified before the next one runs.

pub mod copy;
pub mod dce;
pub mod fold;
pub mod inline;
pub mod licm;
pub mod mono;

use aster_ir::ir::{Module, Stats};
use aster_ir::{verify, VerifyError};

#[derive(Clone, Debug)]
pub struct OptOptions {
    pub constant_folding: bool,
    pub dce: bool,
    pub inlining: bool,
    pub licm: bool,
    pub copy_propagation: bool,
}

impl Default for OptOptions {
    fn default() -> Self {
        Self {
            constant_folding: true,
            dce: true,
            inlining: true,
            licm: true,
            copy_propagation: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PassReport {
    pub name: String,
    pub stats: Stats,
}

#[derive(Clone, Debug)]
pub struct OptResult {
    pub module: Module,
    pub passes: Vec<PassReport>,
}

pub fn optimize(module: &Module, options: &OptOptions) -> Result<OptResult, VerifyError> {
    let mut module = module.clone();
    let mut passes = Vec::new();
    verify(&module)?;
    passes.push(report("input", &module));
    let sequence: &[(&str, bool)] = &[
        ("constant-fold", options.constant_folding),
        ("inline", options.inlining),
        ("copy-propagation", options.copy_propagation),
        ("constant-fold", options.constant_folding),
        ("licm", options.licm),
        ("copy-propagation", options.copy_propagation),
        ("dce", options.dce),
        ("constant-fold", options.constant_folding),
        ("dce", options.dce),
    ];
    for (name, enabled) in sequence {
        if !enabled {
            continue;
        }
        match *name {
            "constant-fold" => fold::constant_fold(&mut module),
            "inline" => inline::inline(&mut module),
            "copy-propagation" => copy::copy_propagation(&mut module),
            "licm" => licm::licm(&mut module),
            "dce" => dce::dce(&mut module),
            _ => {}
        }
        verify(&module)?;
        passes.push(report(name, &module));
    }
    Ok(OptResult { module, passes })
}

fn report(name: &str, module: &Module) -> PassReport {
    PassReport {
        name: name.into(),
        stats: module.stats(),
    }
}

/// Run one pass by name, verifying afterwards. Used by the Playground to show
/// individual transforms.
pub fn run_pass(module: &Module, name: &str) -> Result<Module, VerifyError> {
    let mut module = module.clone();
    match name {
        "constant-fold" => fold::constant_fold(&mut module),
        "dce" => dce::dce(&mut module),
        "inline" => inline::inline(&mut module),
        "licm" => licm::licm(&mut module),
        "copy-propagation" => copy::copy_propagation(&mut module),
        _ => {}
    }
    verify(&module)?;
    Ok(module)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aster_ir::{build, compute_dominators, verify};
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
        build(&typed)
    }

    #[test]
    fn folds_constants() {
        let mut module = build_src("fn main() -> i32 { 1 + 2 * 3 }");
        fold::constant_fold(&mut module);
        verify(&module).unwrap();
        let text = module.render();
        assert!(text.contains("const i32 7"), "{text}");
    }

    #[test]
    fn dce_removes_unused_values() {
        let mut module = build_src("fn main() -> i32 { let x = 1 + 2; 5 }");
        let before = module.stats().insts;
        dce::dce(&mut module);
        verify(&module).unwrap();
        assert!(module.stats().insts <= before);
    }

    #[test]
    fn copy_propagation_removes_copies() {
        use aster_ir::ir::{Block, Function, InstKind, Terminator};
        use aster_types::Ty;
        let span = aster_lex::Span::new(0, 0);
        let mut function = Function {
            key: "main".into(),
            name: "main".into(),
            params: Vec::new(),
            ret: Ty::I32,
            values: vec![Ty::I32, Ty::I32],
            blocks: vec![
                Block { id: 0, insts: Vec::new(), term: None },
                Block { id: 1, insts: Vec::new(), term: None },
            ],
            entry: 0,
        };
        function.blocks[0].insts.push(aster_ir::ir::Inst {
            value: 0,
            kind: InstKind::ConstInt(7),
            ty: Ty::I32,
            span,
        });
        function.blocks[0].insts.push(aster_ir::ir::Inst {
            value: 1,
            kind: InstKind::Copy { value: 0 },
            ty: Ty::I32,
            span,
        });
        function.blocks[0].term = Some(Terminator::Return(Some(1)));
        function.blocks[1].term = Some(Terminator::Unreachable);
        let mut module = Module { funcs: vec![function], entry: Some("main".into()) };
        copy::copy_propagation(&mut module);
        verify(&module).unwrap();
        let text = module.render();
        assert!(!text.contains("copy"), "{text}");
        assert!(text.contains("return v0"), "{text}");
    }

    #[test]
    fn full_pipeline_stays_valid() {
        let module = build_src(
            "fn add(a: i32, b: i32) -> i32 { a + b }\n\
             fn main() -> i32 { let mut x = 0; let mut i = 0;\n\
               while i < 10 { x = x + add(1, 2); i = i + 1; } x }",
        );
        let result = optimize(&module, &OptOptions::default()).unwrap();
        verify(&result.module).unwrap();
        assert!(result.passes.len() >= 5);
    }

    #[test]
    fn dominators_are_consistent() {
        let module = build_src(
            "fn main() -> i32 { let mut x = 0; while x < 3 { x = x + 1; } x }",
        );
        let main = module.func("main").unwrap();
        let dom = compute_dominators(main);
        for block in &main.blocks {
            if block.id != main.entry {
                assert!(dom.idom.contains_key(&block.id) || !dom.reachable.contains(&block.id));
            }
        }
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use aster_ir::build;
    use aster_parse::parse_file;
    use aster_types::{check, CheckOptions};

    #[test]
    fn shared_reborrow_is_an_ir_cast() {
        let src = "struct C { value: i32 }\n\
                   fn read(c: &C) -> i32 { c.value }\n\
                   fn main() -> i32 { let mut c = C { value: 1 }; let r = &mut c; read(r) }";
        let parsed = parse_file("t.aster", src).unwrap();
        let typed = check(&parsed.program, &CheckOptions { require_main: false }).unwrap();
        let module = build(&typed);
        let result = optimize(&module, &OptOptions::default()).unwrap();
        assert!(result.module.render().contains("cast"));
    }
}
