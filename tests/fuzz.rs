//! Deterministic malformed-input fuzzing. None of these inputs may panic,
//! loop forever, or allocate without bound.

use aster_play::compile;
use std::panic::{catch_unwind, AssertUnwindSafe};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn range(&mut self, high: usize) -> usize {
        if high == 0 {
            0
        } else {
            (self.next() as usize) % high
        }
    }
}

const SEEDS: &[&str] = &[
    "fn main() -> i32 { let x = 1 + 2; print(x); x }",
    "struct P { x: i32, y: i32 } fn main() -> i32 { let p = P { x: 1, y: 2 }; p.x }",
    "enum E { A, B(i32) } fn main() -> i32 { let e: E = A; match e { A => 1, B(v) => v } }",
    "trait T { fn f(self) -> i32; } impl T for i32 { fn f(self) -> i32 { self } } fn main() -> i32 { 1.f() }",
    "fn f<T>(x: T) -> T { x } fn main() -> i32 { f(1) }",
    "fn main() -> i32 { let mut x = 0; while x < 3 { x = x + 1; } x }",
];

const TOKENS: &[&str] = &[
    "fn", "let", "mut", "if", "else", "while", "match", "struct", "enum", "trait", "impl", "{",
    "}", "(", ")", "[", "]", ";", ",", ":", "::", "->", "=>", "+", "-", "*", "/", "%", "&",
    "&&", "|", "||", "=", "==", "<", ">", "\"", "/*", "*/", "//", "0x", "999999999999999999999",
    "_", "self", "Self", "@", "#", "\\", "\n", "\t",
];

fn mutate(rng: &mut Rng, seed: &str) -> String {
    let mut text = seed.to_string();
    let mutations = 1 + rng.range(4);
    for _ in 0..mutations {
        match rng.range(6) {
            0 if !text.is_empty() => {
                let mut end = rng.range(text.len() + 1);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
            }
            1 if !text.is_empty() => {
                let start = rng.range(text.len());
                let len = 1 + rng.range(8);
                let start = if text.is_char_boundary(start) {
                    start
                } else {
                    start.saturating_sub(1)
                };
                let mut end = (start + len).min(text.len());
                while end > start && !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.replace_range(start..end, "");
            }
            2 => {
                let at = rng.range(text.len() + 1);
                let at = if text.is_char_boundary(at) {
                    at
                } else {
                    text.len()
                };
                let token = TOKENS[rng.range(TOKENS.len())];
                text.insert_str(at, token);
            }
            3 => {
                let token = TOKENS[rng.range(TOKENS.len())];
                text.push_str(token);
            }
            4 => {
                text.push('{');
            }
            _ => {
                text.push_str(&format!(" {}", rng.next()));
            }
        }
        if text.len() > 4096 {
            text.truncate(4096);
            break;
        }
    }
    text
}

#[test]
fn one_thousand_malformed_sources_fail_cleanly() {
    let mut rng = Rng(0xdead_beef_cafe_1234);
    let mut cases = Vec::new();
    for index in 0..995 {
        let seed = SEEDS[index % SEEDS.len()];
        cases.push(mutate(&mut rng, seed));
    }
    cases.push("(".repeat(400) + &")".repeat(400));
    cases.push(format!("fn main() -> i32 {{ {}1{} }}", "(".repeat(300), ")".repeat(300)));
    cases.push(format!("fn {}() {{}}", "a".repeat(4096)));
    cases.push("/*".repeat(100));
    cases.push("\"\\".repeat(100));
    cases.push("0x".repeat(500));
    cases.push("fn main() -> i32 { 1e".into());
    cases.push("fn main() -> i32 { 999999999999999999999999999999999 }".into());
    cases.push("fn main() -> i32 {".into());
    cases.push("}".repeat(1000));
    for (index, source) in cases.iter().enumerate() {
        let result = catch_unwind(AssertUnwindSafe(|| {
            compile(&format!("fuzz-{index}.aster"), source, index % 3 == 0)
        }));
        assert!(
            result.is_ok(),
            "malformed case {index} panicked: {:?}",
            source
        );
        if let Ok(report) = result {
            // A malformed source may accidentally be valid, but it must always
            // produce a bounded report.
            assert!(report.tokens.len() <= 200_000);
            assert!(report.ir.len() <= 4_000_000);
            assert!(report.wasm.len() <= 4_000_000);
        }
    }
    assert!(cases.len() >= 1000, "only {} fuzz cases", cases.len());
}
