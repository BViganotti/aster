//! The compiler pipeline used by the Playground and headless tools.

use aster_eval::{run_main, Limits};
use aster_ir::build;
use aster_lex::{lex, SourceFile, Span};
use aster_opt::{optimize, OptOptions, PassReport};
use aster_own::check as check_ownership;
use aster_parse::parse_file;
use aster_types::ty::Ty;
use aster_types::{check as check_types, CheckOptions, TypedProgram};
use aster_wasm::{compile as compile_wasm, CompiledModule};

#[derive(Clone, Debug)]
pub struct DiagnosticView {
    pub severity: String,
    pub stage: String,
    pub message: String,
    pub line: u32,
    pub column: u32,
    pub rendered: String,
}

#[derive(Clone, Debug)]
pub struct PassView {
    pub name: String,
    pub blocks: usize,
    pub insts: usize,
    pub values: usize,
}

#[derive(Clone, Debug, Default)]
pub struct CompileReport {
    pub ok: bool,
    pub source_name: String,
    pub tokens: Vec<String>,
    pub types: String,
    pub ir: String,
    pub optimized_ir: String,
    pub passes: Vec<PassView>,
    pub wasm: Vec<u8>,
    pub has_main: bool,
    pub diagnostics: Vec<DiagnosticView>,
}

pub struct RunView {
    pub output: String,
    pub return_value: String,
}

pub fn compile(source_name: &str, source: &str, optimize_ir: bool) -> CompileReport {
    let file = SourceFile::new(source_name, source);
    let mut report = CompileReport {
        source_name: source_name.into(),
        ..CompileReport::default()
    };
    if let Ok(lexed) = lex(source) {
        report.tokens = lexed
            .tokens
            .iter()
            .map(|token| {
                format!(
                    "{} @{}..{}",
                    token.kind.describe(),
                    token.span.start,
                    token.span.end
                )
            })
            .collect();
    }
    let parsed = match parse_file(source_name, source) {
        Ok(parsed) => parsed,
        Err(err) => {
            report.diagnostics.push(diagnostic(&file, "parse", &err));
            return report;
        }
    };
    let typed = match check_types(
        &parsed.program,
        &CheckOptions {
            require_main: false,
        },
    ) {
        Ok(typed) => typed,
        Err(err) => {
            report.diagnostics.push(diagnostic(&file, "type", &err));
            return report;
        }
    };
    report.types = render_types(&typed);
    report.has_main = typed.main.is_some();
    let ownership = check_ownership(&typed);
    if !ownership.is_empty() {
        for err in ownership {
            report.diagnostics.push(diagnostic(&file, "ownership", &err));
        }
        return report;
    }
    let ir = build(&typed);
    if let Err(err) = aster_ir::verify(&ir) {
        report.diagnostics.push(DiagnosticView {
            severity: "error".into(),
            stage: "ir".into(),
            message: err.to_string(),
            line: 0,
            column: 0,
            rendered: format!("error: {err}"),
        });
        return report;
    }
    report.ir = ir.render();
    let mut final_ir = ir.clone();
    if optimize_ir {
        match optimize(&ir, &OptOptions::default()) {
            Ok(result) => {
                report.passes = result
                    .passes
                    .iter()
                    .map(|pass| pass_view(pass))
                    .collect();
                report.optimized_ir = result.module.render();
                final_ir = result.module;
            }
            Err(err) => {
                report.diagnostics.push(DiagnosticView {
                    severity: "error".into(),
                    stage: "opt".into(),
                    message: err.to_string(),
                    line: 0,
                    column: 0,
                    rendered: format!("error: {err}"),
                });
                return report;
            }
        }
    } else {
        report.optimized_ir = report.ir.clone();
    }
    match compile_wasm(&final_ir) {
        Ok(compiled) => {
            report.wasm = compiled.bytes;
            report.ok = true;
        }
        Err(err) => {
            report.diagnostics.push(DiagnosticView {
                severity: "error".into(),
                stage: "wasm".into(),
                message: err.message.clone(),
                line: 0,
                column: 0,
                rendered: format!("error: {}", err.message),
            });
        }
    }
    report
}

pub fn run_interpreted(source_name: &str, source: &str) -> Result<RunView, String> {
    let parsed = parse_file(source_name, source).map_err(|err| err.message)?;
    let typed = check_types(
        &parsed.program,
        &CheckOptions {
            require_main: true,
        },
    )
    .map_err(|err| err.message)?;
    let ownership = check_ownership(&typed);
    if let Some(err) = ownership.first() {
        return Err(err.message.clone());
    }
    let result = run_main(&typed, &Limits::default()).map_err(|err| err.message)?;
    Ok(RunView {
        output: result.output,
        return_value: result.return_value.display(),
    })
}

pub fn compiled_module(source: &str) -> Result<CompiledModule, String> {
    let parsed = parse_file("<compile>", source).map_err(|err| err.message)?;
    let typed = check_types(
        &parsed.program,
        &CheckOptions {
            require_main: false,
        },
    )
    .map_err(|err| err.message)?;
    let ir = build(&typed);
    aster_ir::verify(&ir).map_err(|err| err.to_string())?;
    compile_wasm(&ir).map_err(|err| err.message)
}

fn pass_view(pass: &PassReport) -> PassView {
    PassView {
        name: pass.name.clone(),
        blocks: pass.stats.blocks,
        insts: pass.stats.insts,
        values: pass.stats.values,
    }
}

fn diagnostic(file: &SourceFile, stage: &str, err: &aster_lex::Diagnostic) -> DiagnosticView {
    let span = err.span.unwrap_or(Span::new(0, 0));
    let (line, column) = file.line_col(span.start);
    DiagnosticView {
        severity: match err.severity {
            aster_lex::Severity::Error => "error".into(),
            aster_lex::Severity::Warning => "warning".into(),
        },
        stage: stage.into(),
        message: err.message.clone(),
        line,
        column,
        rendered: err.render(file),
    }
}

pub fn render_types(program: &TypedProgram) -> String {
    let mut out = String::new();
    for def in program.structs.values() {
        let name = type_name(&Ty::Struct(def.name.clone(), def.args.clone()));
        out.push_str(&format!("struct {name} {{\n"));
        for field in &def.fields {
            out.push_str(&format!("    {}: {}\n", field.name, field.ty));
        }
        out.push_str("}\n");
    }
    for def in program.enums.values() {
        let name = type_name(&Ty::Enum(def.name.clone(), def.args.clone()));
        out.push_str(&format!("enum {name} {{\n"));
        for variant in &def.variants {
            let fields: Vec<String> = variant
                .fields
                .iter()
                .map(|field| format!("{}: {}", field.name, field.ty))
                .collect();
            if fields.is_empty() {
                out.push_str(&format!("    {},\n", variant.name));
            } else {
                out.push_str(&format!("    {}({}),\n", variant.name, fields.join(", ")));
            }
        }
        out.push_str("}\n");
    }
    for function in &program.funcs {
        let params: Vec<String> = function
            .params
            .iter()
            .map(|param| format!("{}: {}", param.name, param.ty))
            .collect();
        out.push_str(&format!(
            "fn {}{}({}) -> {}\n",
            function.name,
            if function.key == function.name {
                String::new()
            } else {
                format!(" @{}", function.key)
            },
            params.join(", "),
            function.ret
        ));
    }
    for trait_name in &program.traits {
        out.push_str(&format!("trait {trait_name}\n"));
    }
    for implementation in &program.impls {
        out.push_str(&format!(
            "impl {}{} for {}\n",
            implementation
                .trait_name
                .as_deref()
                .map(|name| format!("{name} "))
                .unwrap_or_default(),
            match &implementation.trait_name {
                Some(_) => "",
                None => "inherent",
            },
            implementation.self_ty
        ));
    }
    out
}

fn type_name(ty: &Ty) -> String {
    ty.display_name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_valid_source() {
        let report = compile("test.aster", "fn main() -> i32 { 1 + 2 }", true);
        assert!(report.ok, "{:?}", report.diagnostics);
        assert!(!report.wasm.is_empty());
        assert!(report.types.contains("main"));
        assert!(report.ir.contains("const"));
        assert!(report.optimized_ir.contains("const"));
    }

    #[test]
    fn reports_parse_errors() {
        let report = compile("test.aster", "fn main( {", true);
        assert!(!report.ok);
        assert_eq!(report.diagnostics[0].stage, "parse");
        assert!(report.diagnostics[0].line >= 1);
    }

    #[test]
    fn reports_type_errors() {
        let report = compile("test.aster", "fn main() -> i32 { true }", true);
        assert!(!report.ok);
        assert_eq!(report.diagnostics[0].stage, "type");
    }

    #[test]
    fn reports_ownership_errors() {
        let report = compile(
            "test.aster",
            "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; let q = p; p.x }",
            true,
        );
        assert!(!report.ok);
        assert_eq!(report.diagnostics[0].stage, "ownership");
    }

    #[test]
    fn interpreted_run_is_headless() {
        let result = run_interpreted("test.aster", "fn main() -> i32 { print(5); 0 }").unwrap();
        assert_eq!(result.output, "5\n");
    }
}
