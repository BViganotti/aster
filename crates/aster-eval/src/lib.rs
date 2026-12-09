//! Reference tree-walking interpreter for Aster.

pub mod interp;
pub mod value;

pub use interp::{run_main, Limits, RunResult, RuntimeError};
pub use value::{Cell, EnumVal, StructVal, Value};

use aster_lex::Diagnostic;
use aster_parse::parse_file;
use aster_types::{check, CheckOptions};

/// Parse, type check, and run a complete source file. Ownership checking is
/// intentionally left to callers that need it; the interpreter is a reference
/// for well-typed programs.
pub fn run_source(name: &str, source: &str, limits: &Limits) -> Result<RunResult, Diagnostic> {
    let parsed = parse_file(name, source)?;
    let typed = check(
        &parsed.program,
        &CheckOptions { require_main: true },
    )?;
    run_main(&typed, limits).map_err(|err| err.diagnostic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> RunResult {
        run_source("test.aster", src, &Limits::default()).unwrap()
    }

    fn run_err(src: &str) -> Diagnostic {
        run_source("test.aster", src, &Limits::default()).unwrap_err()
    }

    #[test]
    fn prints_and_returns() {
        let result = run("fn main() -> i32 { print(1 + 2); 7 }");
        assert_eq!(result.output, "3\n");
        assert_eq!(result.return_value.as_int(), Some(7));
    }

    #[test]
    fn arithmetic_wraps_like_wasm() {
        let result = run("fn main() -> i32 { print(2147483647 + 1); 0 }");
        assert_eq!(result.output, "-2147483648\n");
    }

    #[test]
    fn structs_and_mutable_borrows() {
        let result = run(
            "struct P { x: i32 }\n\
             fn inc(p: &mut P) { p.x = p.x + 1; }\n\
             fn main() -> i32 { let mut p = P { x: 4 }; inc(&mut p); print(p.x); p.x }",
        );
        assert_eq!(result.output, "5\n");
        assert_eq!(result.return_value.as_int(), Some(5));
    }

    #[test]
    fn enums_and_match() {
        let result = run(
            "enum Option<T> { Some(T), None }\n\
             fn main() -> i32 { let x: Option<i32> = Some(9);\n\
               match x { Some(v) => v, None => 0 } }",
        );
        assert_eq!(result.return_value.as_int(), Some(9));
    }

    #[test]
    fn recursion_and_loops() {
        let result = run(
            "fn fact(n: i32) -> i32 { if n <= 1 { 1 } else { n * fact(n - 1) } }\n\
             fn main() -> i32 { let mut s = 0; let mut i = 0;\n\
               while i < 4 { s = s + fact(i); i = i + 1; } s }",
        );
        // 1 + 1 + 2 + 6 = 10
        assert_eq!(result.return_value.as_int(), Some(10));
    }

    #[test]
    fn trait_method_dispatch() {
        let result = run(
            "trait Show { fn show(self) -> i32; }\n\
             impl Show for i32 { fn show(self) -> i32 { self * 2 } }\n\
             fn main() -> i32 { print(21.show()); 0 }",
        );
        assert_eq!(result.output, "42\n");
    }

    #[test]
    fn strings_print() {
        let result = run("fn main() -> i32 { print(\"hi\"); 0 }");
        assert_eq!(result.output, "hi\n");
    }

    #[test]
    fn division_by_zero_traps() {
        let err = run_err("fn main() -> i32 { let x = 0; 1 / x }");
        assert!(err.message.contains("division"));
    }

    #[test]
    fn step_limit_traps() {
        let err = run_source(
            "test.aster",
            "fn main() -> i32 { while true {} 0 }",
            &Limits {
                steps: 100,
                call_depth: 64,
                output_bytes: 1024,
            },
        )
        .unwrap_err();
        assert!(err.message.contains("step limit"));
    }

    #[test]
    fn branch_scopes_do_not_leak() {
        let result = run(
            "fn main() -> i32 { let x = 1; if true { let x = 2; print(x); } x }",
        );
        assert_eq!(result.output, "2\n");
        assert_eq!(result.return_value.as_int(), Some(1));
    }
}
