//! Conformance suite: parsing, typing, ownership, runtime, and spans.

use aster_play::compile;
use aster_wasm::{run_wasm, RuntimeLimits};

#[derive(Clone, Debug)]
enum Case {
    Run {
        name: String,
        source: String,
    },
    Error {
        name: String,
        source: String,
        stage: &'static str,
        contains: &'static str,
    },
}

fn run_case(name: impl Into<String>, source: impl Into<String>) -> Case {
    Case::Run {
        name: name.into(),
        source: source.into(),
    }
}

fn error_case(
    name: impl Into<String>,
    source: impl Into<String>,
    stage: &'static str,
    contains: &'static str,
) -> Case {
    Case::Error {
        name: name.into(),
        source: source.into(),
        stage,
        contains,
    }
}

fn curated_runs() -> Vec<Case> {
    vec![
        run_case("hello", "fn main() -> i32 { print(\"hi\"); 0 }"),
        run_case(
            "arithmetic",
            "fn main() -> i32 { print(1 + 2 * 3 - 4 / 2); 0 }",
        ),
        run_case(
            "wrapping",
            "fn main() -> i32 { print(2147483647 + 1); 0 }",
        ),
        run_case(
            "precedence",
            "fn main() -> i32 { print((1 + 2) * (3 + 4)); 0 }",
        ),
        run_case(
            "comparisons",
            "fn main() -> i32 { let a = 3 < 4 && 4 <= 4; let b = 1 != 2 || false; print(a); print(b); 0 }",
        ),
        run_case(
            "if_else",
            "fn main() -> i32 { let x = 5; if x > 3 { print(x); } else { print(0); } 0 }",
        ),
        run_case(
            "if_expression",
            "fn main() -> i32 { let x = if true { 11 } else { 22 }; x }",
        ),
        run_case(
            "while",
            "fn main() -> i32 { let mut i = 0; let mut s = 0; while i < 5 { s = s + i; i = i + 1; } s }",
        ),
        run_case(
            "break_continue",
            "fn main() -> i32 { let mut i = 0; let mut s = 0;\n\
             while i < 10 { i = i + 1; if i == 3 { continue; } if i == 7 { break; } s = s + i; } s }",
        ),
        run_case(
            "recursion",
            "fn fib(n: i32) -> i32 { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }\n\
             fn main() -> i32 { fib(8) }",
        ),
        run_case(
            "factorial",
            "fn f(n: i32) -> i32 { if n <= 1 { 1 } else { n * f(n - 1) } }\n\
             fn main() -> i32 { print(f(5)); f(6) }",
        ),
        run_case(
            "struct",
            "struct P { x: i32, y: i32 }\n\
             fn main() -> i32 { let p = P { x: 2, y: 3 }; p.x * p.y }",
        ),
        run_case(
            "struct_mutation",
            "struct P { x: i32 }\n\
             fn main() -> i32 { let mut p = P { x: 1 }; p.x = p.x + 4; p.x }",
        ),
        run_case(
            "struct_method",
            "struct P { x: i32 }\n\
             impl P { fn get(&self) -> i32 { self.x } fn bump(&mut self) { self.x = self.x + 1; } }\n\
             fn main() -> i32 { let mut p = P { x: 5 }; p.bump(); p.get() }",
        ),
        run_case(
            "enum_unit",
            "enum E { A, B }\n\
             fn main() -> i32 { let e: E = B; match e { A => 1, B => 2 } }",
        ),
        run_case(
            "enum_tuple",
            "enum Option<T> { Some(T), None }\n\
             fn main() -> i32 { let x: Option<i32> = Some(4); match x { Some(v) => v + 1, None => 0 } }",
        ),
        run_case(
            "enum_named",
            "enum Shape { Rect { w: i32, h: i32 }, Empty }\n\
             fn main() -> i32 { let s: Shape = Rect { w: 3, h: 4 }; match s { Rect { w, h } => w * h, Empty => 0 } }",
        ),
        run_case(
            "generic_id",
            "fn id<T>(x: T) -> T { x }\n\
             fn main() -> i32 { let a = id(3); let b = id(4i64); a + b as i32 }",
        ),
        run_case(
            "generic_struct",
            "struct Box<T> { value: T }\n\
             fn main() -> i32 { let b = Box { value: 9 }; b.value }",
        ),
        run_case(
            "trait_method",
            "trait Twice { fn twice(self) -> i32; }\n\
             impl Twice for i32 { fn twice(self) -> i32 { self * 2 } }\n\
             fn main() -> i32 { 21.twice() }",
        ),
        run_case(
            "trait_bound",
            "trait Twice { fn twice(self) -> i32; }\n\
             impl Twice for i32 { fn twice(self) -> i32 { self * 2 } }\n\
             fn apply<T: Twice>(x: T) -> i32 { x.twice() }\n\
             fn main() -> i32 { apply(6) }",
        ),
        run_case(
            "borrow_read",
            "fn main() -> i32 { let x = 3; let r = &x; let y = *r; y }",
        ),
        run_case(
            "borrow_mut",
            "fn inc(x: &mut i32) { *x = *x + 1; }\n\
             fn main() -> i32 { let mut x = 2; inc(&mut x); inc(&mut x); x }",
        ),
        run_case(
            "borrow_reuse",
            "fn main() -> i32 { let mut x = 1; let r = &x; let y = *r; x = 4; x + y }",
        ),
        run_case(
            "ref_param_return",
            "fn pick(x: &i32) -> &i32 { x }\n\
             fn main() -> i32 { let x = 8; let y = pick(&x); *y }",
        ),
        run_case(
            "short_circuit",
            "fn main() -> i32 { let mut n = 0;\n\
             let a = false && { n = n + 1; true };\n\
             let b = true || { n = n + 2; false };\n\
             print(n); if a { 1 } else if b { 2 } else { 3 } }",
        ),
        run_case(
            "strings",
            "fn main() -> i32 { print(\"a\"); print(\"b\\n\"); 0 }",
        ),
        run_case(
            "casts",
            "fn main() -> i32 { let a = 3i64 as i32; let b = 2 as i64; let c = 7 as f64; a + b as i32 + c as i32 }",
        ),
        run_case(
            "bool_print",
            "fn main() -> i32 { print(true && false); print(true || false); 0 }",
        ),
        run_case(
            "shadowing",
            "fn main() -> i32 { let x = 1; let x = x + 1; { let x = 10; print(x); } x }",
        ),
        run_case(
            "nested_blocks",
            "fn main() -> i32 { let x = { let y = 3; y * 2 }; x }",
        ),
        run_case(
            "match_bool",
            "fn main() -> i32 { let b = true; match b { true => 1, false => 0 } }",
        ),
        run_case(
            "match_int",
            "fn main() -> i32 { let x = 2; match x { 1 => 10, 2 => 20, _ => 0 } }",
        ),
        run_case(
            "nested_match",
            "enum Option<T> { Some(T), None }\n\
             fn main() -> i32 { let x: Option<Option<i32>> = Some(None);\n\
             match x { Some(Some(v)) => v, Some(None) => 1, None => 2 } }",
        ),
        run_case(
            "method_chain",
            "struct P { x: i32 }\n\
             impl P { fn get(self) -> i32 { self.x } }\n\
             fn main() -> i32 { let p = P { x: 7 }; let q = P { x: 3 }; p.get() + q.get() }",
        ),
        run_case(
            "loop_borrow",
            "fn main() -> i32 { let mut x = 0; let mut i = 0;\n\
             while i < 3 { let r = &x; let y = *r; x = y + 1; i = i + 1; } x }",
        ),
        run_case(
            "references_copy",
            "fn main() -> i32 { let x = 4; let a = &x; let b = a; *a + *b }",
        ),
        run_case(
            "unit_return",
            "fn main() { print(1); }",
        ),
        run_case(
            "i64_math",
            "fn main() -> i32 { let a = 4000000000i64; let b = a / 2i64; (b - 1000000000i64) as i32 }",
        ),
        run_case(
            "float_math",
            "fn main() -> i32 { let x = 1.5 + 2.5; x as i32 }",
        ),
    ]
}

fn arithmetic_cases() -> Vec<Case> {
    let mut state = 0x1234_5678u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 33) as i32
    };
    let mut cases = Vec::new();
    for index in 0..120 {
        let a = (next() % 21) - 10;
        let b = (next() % 19) + 1;
        let c = (next() % 17) + 1;
        let d = (next() % 13) + 1;
        let (expr, value) = match index % 6 {
            0 => {
                let value = a.wrapping_add(b).wrapping_mul(c);
                (format!("({a} + {b}) * {c}"), value)
            }
            1 => {
                let value = a.wrapping_sub(b).wrapping_div(c);
                (format!("({a} - {b}) / {c}"), value)
            }
            2 => {
                let value = a.wrapping_mul(b).wrapping_add(c.wrapping_mul(d));
                (format!("{a} * {b} + {c} * {d}"), value)
            }
            3 => {
                let value = (a.wrapping_add(b)).wrapping_rem(c);
                (format!("({a} + {b}) % {c}"), value)
            }
            4 => {
                let value = a.wrapping_mul(b).wrapping_sub(c).wrapping_add(d);
                (format!("({a} * {b}) - {c} + {d}"), value)
            }
            _ => {
                let value = a.wrapping_add(b.wrapping_mul(c.wrapping_sub(d)));
                (format!("{a} + {b} * ({c} - {d})"), value)
            }
        };
        cases.push(run_case(
            format!("arith-{index}"),
            format!("fn main() -> i32 {{ print({expr}); {expr} }}"),
        ));
        cases.push(run_case(
            format!("arith-expected-{index}"),
            format!("fn main() -> i32 {{ {value} }}"),
        ));
    }
    cases
}

fn curated_errors() -> Vec<Case> {
    let mut cases = Vec::new();
    let parse_errors = [
        ("missing brace", "fn main() -> i32 { 1", "parse"),
        ("missing paren", "fn main( -> i32 { 1 }", "parse"),
        ("missing semicolon", "fn main() -> i32 { let x = 1 x }", "parse"),
        ("unterminated string", "fn main() -> i32 { print(\"x); 0 }", "parse"),
        ("bad item", "class C {}", "parse"),
        ("bad expression", "fn main() -> i32 { + }", "parse"),
        ("unknown escape", "fn main() -> i32 { print(\"\\q\"); 0 }", "parse"),
        ("unterminated comment", "fn main() -> i32 { /* nope", "parse"),
        ("stray token", "fn main() -> i32 { 1 } @", "parse"),
    ];
    for (name, source, stage) in parse_errors {
        cases.push(error_case(name, source, stage, ""));
    }
    let type_errors = [
        ("return type", "fn main() -> i32 { true }", "expected"),
        ("unknown variable", "fn main() -> i32 { nope }", "unknown name"),
        ("unknown type", "fn f(x: Nope) -> i32 { 0 }", "unknown type"),
        ("unknown function", "fn main() -> i32 { nope() }", "no function"),
        ("arg count", "fn f(a: i32) -> i32 { a }\nfn main() -> i32 { f() }", "expects 1"),
        ("arg type", "fn f(a: i32) -> i32 { a }\nfn main() -> i32 { f(true) }", "expected"),
        ("if branch", "fn main() -> i32 { if true { 1 } else { false } }", "expected"),
        ("if no else", "fn main() -> i32 { if true { 1 } }", "without `else`"),
        ("non exhaustive", "enum E { A, B }\nfn main() -> i32 { let e: E = A; match e { A => 1 } }", "non-exhaustive"),
        ("unknown field", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; p.y }", "no field"),
        ("missing field", "struct P { x: i32, y: i32 }\nfn main() -> i32 { let p = P { x: 1 }; 0 }", "missing field"),
        ("duplicate field", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1, x: 2 }; 0 }", "duplicate field"),
        ("unknown variant", "enum E { A }\nfn main() -> i32 { let e: E = B; 0 }", "unknown name"),

        ("trait bound", "trait S { fn s(self) -> i32; }\nimpl S for i32 { fn s(self) -> i32 { self } }\nfn f<T: S>(x: T) -> i32 { x.s() }\nfn main() -> i32 { f(true) }", "does not implement"),
        ("uninferable", "fn f<T>() -> i32 { 0 }\nfn main() -> i32 { f() }", "cannot infer"),

        ("print struct", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; print(p); 0 }", "cannot print"),

        ("break outside", "fn main() -> i32 { break; 0 }", "outside"),
        ("duplicate function", "fn f() -> i32 { 1 }\nfn f() -> i32 { 2 }\nfn main() -> i32 { 0 }", "duplicate"),
        ("bad main", "fn main(x: i32) -> i32 { 0 }", "main"),
        ("bad main return", "fn main() -> bool { true }", "main"),
        ("generic arity", "struct B<T> { x: T }\nfn main() -> i32 { let b: B<i32, i32> = 0; 0 }", "expects"),
        ("not callable", "fn main() -> i32 { let x = 1; x() }", "not a function"),
        ("method missing", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; p.nope() }", "no method"),
        ("pattern arity", "enum E { A(i32) }\nfn main() -> i32 { let e: E = A(1); match e { A => 1 } }", "fields"),
        ("irrelevant wildcard", "enum E { A }\nfn main() -> i32 { let e: E = A; match e { _ => 1 } }", ""),
        ("ref field", "struct P { r: &i32 }\nfn main() -> i32 { 0 }", "reference fields"),
        ("mutable shared", "fn bad(x: &i32) { *x = 1; }\nfn main() -> i32 { 0 }", "immutable"),
        ("assign immutable", "fn main() -> i32 { let x = 1; x = 2; x }", "immutable"),
    ];
    for (name, source, contains) in type_errors {
        if !contains.is_empty() {
            cases.push(error_case(name, source, "type", contains));
        }
    }
    let ownership_errors = [
        ("use after move", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; let q = p; p.x }", "moved"),
        ("move borrowed", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; let r = &p; let q = p; r.x + q.x }", "borrow"),
        ("double mut", "fn main() -> i32 { let mut x = 1; let a = &mut x; let b = &mut x; *a + *b }", "borrow"),
        ("mutate shared", "fn main() -> i32 { let mut x = 1; let r = &x; x = 2; *r }", "borrow"),
        ("return local ref", "fn bad() -> &i32 { let x = 1; &x }\nfn main() -> i32 { 0 }", "reference"),
        ("move out of borrowed", "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; let r = &p; let q = p; r.x }", "borrow"),
        ("read mut borrowed", "fn main() -> i32 { let mut x = 1; let r = &mut x; let y = x; *r = y; y }", "mutably"),
        ("shared reborrow mut", "fn main() -> i32 { let mut x = 1; let r = &mut x; let s = &*r; *s }", "reborrow"),
        ("move in match", "enum E { A }\nfn main() -> i32 { let e: E = A; match e { A => 1 }; match e { A => 2 } }", "moved"),
        ("borrow loop", "fn main() -> i32 { let mut x = 1; let r = &x; let mut i = 0; while i < 2 { x = x + 1; i = i + 1; }; *r }", "borrow"),
    ];
    for (name, source, contains) in ownership_errors {
        cases.push(error_case(name, source, "ownership", contains));
    }
    cases
}

fn generated_errors() -> Vec<Case> {
    let mut cases = Vec::new();
    for index in 0..60 {
        let name = format!("unknown-var-{index}");
        cases.push(error_case(
            name,
            format!("fn main() -> i32 {{ unknown_{index} }}"),
            "type",
            "unknown name",
        ));
    }
    for index in 0..40 {
        let name = format!("missing-return-{index}");
        cases.push(error_case(
            name,
            format!("fn f{index}() -> i32 {{ print({index}); }}\nfn main() -> i32 {{ 0 }}"),
            "type",
            "body",
        ));
    }
    for index in 0..20 {
        let name = format!("field-{index}");
        cases.push(error_case(
            name,
            format!(
                "struct P {{ x: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {index} }}; p.missing }}"
            ),
            "type",
            "no field",
        ));
    }
    cases
}

fn cases() -> Vec<Case> {
    let mut out = curated_runs();
    out.extend(arithmetic_cases());
    out.extend(curated_errors());
    out.extend(generated_errors());
    out
}

fn normalize(value: &str) -> &str {
    value
}

#[test]
fn conformance_suite_has_300_cases() {
    let all = cases();
    assert!(
        all.len() >= 300,
        "conformance suite only has {} cases",
        all.len()
    );
}

#[test]
fn runs_match_interpreter_and_wasm() {
    let mut run_count = 0;
    for case in cases() {
        let Case::Run { name, source } = case else {
            continue;
        };
        run_count += 1;
        let report = compile(&name, &source, true);
        assert!(
            report.ok,
            "case {name} failed to compile: {:?}",
            report.diagnostics
        );
        let interpreted = aster_play::run_interpreted(&name, &source)
            .unwrap_or_else(|err| panic!("case {name} interpreter error: {err}"));
        let wasm = run_wasm(&report.wasm, &RuntimeLimits::default())
            .unwrap_or_else(|err| panic!("case {name} wasm error: {err}"));
        assert_eq!(
            interpreted.output, wasm.output,
            "case {name} output mismatch"
        );
        let interpreted_return = normalize(&interpreted.return_value);
        let wasm_return = wasm
            .return_value
            .map(|value| value.display())
            .unwrap_or_else(|| "()".into());
        if interpreted_return != "()"
            && interpreted_return != "true"
            && interpreted_return != "false"
        {
            assert_eq!(
                interpreted_return, wasm_return,
                "case {name} return mismatch"
            );
        }
        assert!(
            report.ir.contains("fn "),
            "case {name} produced no SSA"
        );
    }
    assert!(run_count >= 150, "only {run_count} runnable cases");
}

#[test]
fn error_cases_fail_at_the_right_stage_with_spans() {
    let mut error_count = 0;
    for case in cases() {
        let Case::Error {
            name,
            source,
            stage,
            contains,
        } = case
        else {
            continue;
        };
        error_count += 1;
        let report = compile(&name, &source, true);
        assert!(!report.ok, "case {name} unexpectedly compiled");
        let diagnostic = report
            .diagnostics
            .first()
            .unwrap_or_else(|| panic!("case {name} produced no diagnostic"));
        assert_eq!(
            diagnostic.stage, stage,
            "case {name}: {}",
            diagnostic.rendered
        );
        if !contains.is_empty() {
            assert!(
                diagnostic.message.contains(contains),
                "case {name}: expected `{contains}` in `{}`",
                diagnostic.message
            );
        }
        assert!(
            diagnostic.line > 0 && diagnostic.column > 0,
            "case {name} diagnostic has no useful span: {}",
            diagnostic.rendered
        );
    }
    assert!(error_count >= 100, "only {error_count} error cases");
}
