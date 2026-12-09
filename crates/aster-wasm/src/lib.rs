//! WebAssembly encoding, compilation, host bindings, and runtime.

pub mod compile;
pub mod encoder;
pub mod host;
pub mod runtime;

pub use compile::{compile, CompiledModule, WasmError, WasmStats};
pub use encoder::{FuncType, ValType, WasmModule};
pub use host::{Host, PrintHost};
pub use runtime::{
    run_wasm, run_with_host, RunOutput, RuntimeLimits, RuntimeTrap, WasmValue,
};

#[cfg(test)]
mod tests {
    use super::*;
    use aster_eval::{run_main, Limits, Value};
    use aster_ir::build;
    use aster_ir::verify;
    use aster_opt::{optimize, OptOptions};
    use aster_parse::parse_file;
    use aster_types::{check, CheckOptions};

    fn run_both(src: &str) -> (String, String, Option<Value>, Option<WasmValue>) {
        let parsed = parse_file("test.aster", src).unwrap();
        let typed = check(
            &parsed.program,
            &CheckOptions { require_main: true },
        )
        .unwrap();
        let ir = build(&typed);
        verify(&ir).unwrap();
        let interpreted = run_main(&typed, &Limits::default()).unwrap();
        let compiled = compile(&ir).unwrap();
        let wasm = run_wasm(&compiled.bytes, &RuntimeLimits::default()).unwrap();
        (
            interpreted.output,
            wasm.output,
            Some(interpreted.return_value),
            wasm.return_value,
        )
    }

    fn assert_same(src: &str) {
        let (iout, wout, iret, wret) = run_both(src);
        assert_eq!(iout, wout, "output mismatch for:\n{src}");
        let same = match (iret, wret) {
            (Some(Value::Int(a)), Some(WasmValue::I32(b))) => a as i32 == b as i32,
            (Some(Value::Int(a)), Some(WasmValue::I64(b))) => a == b as i64,
            (Some(Value::Bool(a)), Some(WasmValue::I32(b))) => a == (b != 0),
            (Some(Value::Float(a)), Some(WasmValue::F64(b))) => a == b,
            (Some(Value::Unit), None) => true,
            (Some(Value::Unit), Some(WasmValue::I32(0))) => true,
            _ => false,
        };
        assert!(same, "return mismatch for:\n{src}");
    }

    #[test]
    fn encodes_valid_wasm_header() {
        let parsed = parse_file("t.aster", "fn main() -> i32 { 0 }").unwrap();
        let typed = check(&parsed.program, &CheckOptions { require_main: true }).unwrap();
        let compiled = compile(&build(&typed)).unwrap();
        assert_eq!(&compiled.bytes[..4], b"\0asm");
        assert_eq!(&compiled.bytes[4..8], &[1, 0, 0, 0]);
        assert!(compiled.entry.as_deref() == Some("main"));
    }

    #[test]
    fn differential_arithmetic() {
        assert_same("fn main() -> i32 { print(1 + 2 * 3); 10 / 3 }");
        assert_same("fn main() -> i32 { print(-7 % 3); 1i64 as i32 }");
    }

    #[test]
    fn differential_if_and_phi() {
        assert_same("fn main() -> i32 { if 3 > 2 { 11 } else { 22 } }");
        assert_same("fn main() -> i32 { let x = 4; if x == 4 { x * 2 } else { 0 } }");
    }

    #[test]
    fn differential_loop() {
        assert_same(
            "fn main() -> i32 { let mut x = 0; while x < 10 { x = x + 1; } x }",
        );
    }

    #[test]
    fn differential_structs() {
        assert_same(
            "struct P { x: i32, y: i32 }\n\
             fn main() -> i32 { let p = P { x: 2, y: 5 }; print(p.x); p.x + p.y }",
        );
    }

    #[test]
    fn differential_enums() {
        assert_same(
            "enum E { A, B(i32) }\n\
             fn main() -> i32 { let e: E = B(7); match e { A => 1, B(v) => v + 1 } }",
        );
    }

    #[test]
    fn differential_generics_and_traits() {
        assert_same(
            "trait Show { fn show(self) -> i32; }\n\
             impl Show for i32 { fn show(self) -> i32 { self * 3 } }\n\
             fn id<T>(x: T) -> T { x }\n\
             fn main() -> i32 { id(4).show() }",
        );
    }

    #[test]
    fn differential_recursion_and_short_circuit() {
        assert_same(
            "fn fib(n: i32) -> i32 { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }\n\
             fn main() -> i32 { if true && fib(6) == 8 { fib(6) } else { 0 } }",
        );
    }

    #[test]
    fn differential_mutable_borrow() {
        assert_same(
            "struct P { x: i32 }\n\
             fn bump(p: &mut P) { p.x = p.x + 10; }\n\
             fn main() -> i32 { let mut p = P { x: 1 }; bump(&mut p); p.x }",
        );
    }

    #[test]
    fn differential_strings() {
        assert_same("fn main() -> i32 { print(\"hello\"); print(\"world\"); 0 }");
    }

    #[test]
    fn optimized_and_unoptimized_agree() {
        let src = "fn add(a: i32, b: i32) -> i32 { a + b }\n\
                   fn main() -> i32 { let mut x = 0; let mut i = 0;\n\
                     while i < 5 { x = add(x, 2); i = i + 1; } x }";
        let parsed = parse_file("t.aster", src).unwrap();
        let typed = check(&parsed.program, &CheckOptions { require_main: true }).unwrap();
        let ir = build(&typed);
        let optimized = optimize(&ir, &OptOptions::default()).unwrap().module;
        verify(&optimized).unwrap();
        let a = compile(&ir).unwrap();
        let b = compile(&optimized).unwrap();
        let ra = run_wasm(&a.bytes, &RuntimeLimits::default()).unwrap();
        let rb = run_wasm(&b.bytes, &RuntimeLimits::default()).unwrap();
        assert_eq!(ra.output, rb.output);
        assert_eq!(ra.return_value.map(|v| v.display()), rb.return_value.map(|v| v.display()));
    }

    #[test]
    fn traps_are_reported() {
        let parsed = parse_file("t.aster", "fn main() -> i32 { let x = 0; 1 / x }").unwrap();
        let typed = check(&parsed.program, &CheckOptions { require_main: true }).unwrap();
        let compiled = compile(&build(&typed)).unwrap();
        let err = run_wasm(&compiled.bytes, &RuntimeLimits::default()).unwrap_err();
        assert!(err.message.contains("divide"));
    }
}

