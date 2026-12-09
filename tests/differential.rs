//! Differential execution: 10,000 randomized programs must produce identical
//! output in the interpreter and in compiled WebAssembly.

use aster_play::compile;
use aster_wasm::{run_wasm, RuntimeLimits};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn range(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % ((high - low + 1) as u64)) as i64
    }
}

fn expr(rng: &mut Rng, depth: usize) -> String {
    if depth == 0 {
        return match rng.range(0, 3) {
            0 => "a".into(),
            1 => "b".into(),
            _ => rng.range(-30, 30).to_string(),
        };
    }
    let left = expr(rng, depth - 1);
    let right = expr(rng, depth - 1);
    match rng.range(0, 8) {
        0 => format!("({left} + {right})"),
        1 => format!("({left} - {right})"),
        2 => format!("({left} * {right})"),
        3 => format!("({left} / (({right} & 7) + 1))"),
        4 => format!("({left} % (({right} & 7) + 1))"),
        5 => format!("(({left} & 255) ^ ({right} & 255))"),
        6 => format!("({left} << (({right} & 7)))"),
        7 => format!("({left} >> (({right} & 7)))"),
        _ => format!("(({left} & 15) | ({right} & 15))"),
    }
}

fn program(seed: u64) -> String {
    let mut rng = Rng(seed);
    let a = rng.range(-50, 50);
    let b = rng.range(-50, 50);
    let value = expr(&mut rng, 4);
    if seed % 20 == 0 {
        let bound = rng.range(1, 12);
        let step = expr(&mut rng, 2);
        format!(
            "fn main() -> i32 {{\n\
             let mut a = {a};\n\
             let mut b = {b};\n\
             let mut s = 0;\n\
             let mut i = 0;\n\
             while i < {bound} {{\n\
               if i % 2 == 0 {{ s = s + ({step}); }} else {{ s = s - 1; }}\n\
               i = i + 1;\n\
             }}\n\
             print(s);\n\
             s\n\
             }}"
        )
    } else if seed % 7 == 0 {
        format!(
            "fn add(x: i32, y: i32) -> i32 {{ x + y }}\n\
             fn main() -> i32 {{\n\
             let a = {a};\n\
             let b = {b};\n\
             let c = add(a, b);\n\
             print(c);\n\
             add(c, ({value}))\n\
             }}"
        )
    } else {
        format!(
            "fn main() -> i32 {{\n\
             let a = {a};\n\
             let b = {b};\n\
             let c = {value};\n\
             print(c);\n\
             c\n\
             }}"
        )
    }
}

fn compare(seed: u64) {
    let source = program(seed);
    let report = compile("differential.aster", &source, seed % 5 == 0);
    assert!(
        report.ok,
        "seed {seed} did not compile: {:?}\n{source}",
        report.diagnostics
    );
    let interpreted = aster_play::run_interpreted("differential.aster", &source)
        .unwrap_or_else(|err| panic!("seed {seed} interpreter error: {err}\n{source}"));
    let wasm = run_wasm(&report.wasm, &RuntimeLimits::default())
        .unwrap_or_else(|err| panic!("seed {seed} wasm error: {err}\n{source}"));
    assert_eq!(interpreted.output, wasm.output, "seed {seed} output\n{source}");
    let expected_return = interpreted.return_value;
    let wasm_return = wasm
        .return_value
        .and_then(|value| value.as_i32())
        .unwrap_or(0);
    assert_eq!(
        expected_return,
        wasm_return.to_string(),
        "seed {seed} return\n{source}"
    );
}

#[test]
fn ten_thousand_random_programs_agree() {
    for seed in 0..10_000u64 {
        compare(seed);
    }
}

#[test]
fn deterministic_generator_smoke() {
    assert_eq!(program(42), program(42));
    assert_ne!(program(1), program(2));
}
