//! Self-hosted lexer bootstrap harness.

use aster_play::compile;
use aster_wasm::{run_with_host, Host, RuntimeLimits};
use std::time::SystemTime;

pub const LEXER_SOURCE: &str = include_str!("../../../self/lexer.aster");

#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub source: String,
}

#[derive(Clone, Debug, Default)]
pub struct BootstrapReport {
    pub cases: usize,
    pub matched: usize,
    pub stage1_wasm_bytes: usize,
    pub stage2_wasm_bytes: usize,
    pub deterministic: bool,
    pub failures: Vec<String>,
}

impl BootstrapReport {
    pub fn ok(&self) -> bool {
        self.deterministic && self.matched == self.cases && self.failures.is_empty()
    }
}

pub fn reference_summary(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut index = 0usize;
    let mut words = 0u32;
    let mut numbers = 0u32;
    let mut spaces = 0u32;
    let mut punct = 0u32;
    while index < bytes.len() {
        let c = bytes[index];
        if c.is_ascii_alphabetic() {
            words += 1;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
        } else if c.is_ascii_digit() {
            numbers += 1;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_digit() || bytes[index] == b'_')
            {
                index += 1;
            }
        } else if matches!(c, b' ' | b'\n' | b'\t' | b'\r') {
            spaces += 1;
            index += 1;
        } else {
            punct += 1;
            index += 1;
        }
    }
    format!("{words}\n{numbers}\n{spaces}\n{punct}\n")
}

struct BytesHost {
    bytes: Vec<u8>,
    output: String,
    limit: usize,
}

impl BytesHost {
    fn new(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            output: String::new(),
            limit: 65_536,
        }
    }

    fn push(&mut self, text: &str) {
        if self.output.len() + text.len() + 1 <= self.limit {
            self.output.push_str(text);
            self.output.push('\n');
        }
    }
}

impl Host for BytesHost {
    fn print_i32(&mut self, value: i32) {
        self.push(&value.to_string());
    }

    fn print_i64(&mut self, value: i64) {
        self.push(&value.to_string());
    }

    fn print_f64(&mut self, value: f64) {
        self.push(&value.to_string());
    }

    fn print_bool(&mut self, value: bool) {
        self.push(if value { "true" } else { "false" });
    }

    fn print_str(&mut self, value: &str) {
        self.push(value);
    }

    fn print_unit(&mut self) {
        self.push("()");
    }

    fn src_len(&mut self) -> i32 {
        self.bytes.len() as i32
    }

    fn src_byte(&mut self, index: i32) -> i32 {
        if index < 0 {
            return -1;
        }
        self.bytes.get(index as usize).copied().unwrap_or(255) as i32
    }

    fn output(&self) -> String {
        self.output.clone()
    }
}

fn compile_lexer() -> Result<Vec<u8>, String> {
    let report = compile("<self-lexer>", LEXER_SOURCE, true);
    if !report.ok {
        let message = report
            .diagnostics
            .iter()
            .map(|diag| diag.rendered.clone())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!("self-hosted lexer failed to compile:\n{message}"));
    }
    Ok(report.wasm)
}

pub fn run_self_hosted(wasm: &[u8], source: &str) -> Result<String, String> {
    let mut host = BytesHost::new(source.as_bytes());
    let limits = RuntimeLimits {
        steps: 200_000_000,
        output_bytes: 65_536,
        ..RuntimeLimits::default()
    };
    run_with_host(wasm, &mut host, &limits)
        .map(|output| output.output)
        .map_err(|err| err.message)
}

pub fn run(cases: &[Case]) -> Result<BootstrapReport, String> {
    let stage1 = compile_lexer()?;
    let stage2 = compile_lexer()?;
    let deterministic = stage1 == stage2;
    let mut report = BootstrapReport {
        cases: cases.len(),
        stage1_wasm_bytes: stage1.len(),
        stage2_wasm_bytes: stage2.len(),
        deterministic,
        ..BootstrapReport::default()
    };
    for case in cases {
        let expected = reference_summary(&case.source);
        match run_self_hosted(&stage1, &case.source) {
            Ok(actual) if actual == expected => report.matched += 1,
            Ok(actual) => report.failures.push(format!(
                "{}: expected {:?}, got {:?}",
                case.name, expected, actual
            )),
            Err(err) => report
                .failures
                .push(format!("{}: runtime error: {err}", case.name)),
        }
    }
    Ok(report)
}

pub fn default_cases() -> Vec<Case> {
    let mut cases = vec![
        Case {
            name: "empty".into(),
            source: String::new(),
        },
        Case {
            name: "directive".into(),
            source: "#![allow(unused)]\nfn main() { 1 + 2 }\n".into(),
        },
    ];
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let alphabet = b"abcXYZ_09 +-*/(){}[]<>=!&|;:\n\t";
    for index in 0..12 {
        let mut source = String::new();
        let mut state = nanos.wrapping_add(index * 7919);
        let length = 32 + (state % 96) as usize;
        for _ in 0..length {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            source.push(alphabet[(state as usize) % alphabet.len()] as char);
        }
        cases.push(Case {
            name: format!("generated-{index}"),
            source,
        });
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_summary_counts_classes() {
        assert_eq!(reference_summary("a1 _x + 22"), "2\n1\n3\n2\n");
    }

    #[test]
    fn self_hosted_lexer_matches_reference() {
        let cases = default_cases();
        let report = run(&cases).unwrap();
        assert!(report.deterministic, "compiler output is not deterministic");
        assert!(report.ok(), "{:?}", report.failures);
        assert!(report.stage1_wasm_bytes > 0);
    }

    #[test]
    fn self_hosted_lexer_handles_long_input() {
        let source = "fn main() -> i32 { let x = 12345; x }\n".repeat(200);
        let expected = reference_summary(&source);
        let wasm = compile_lexer().unwrap();
        let actual = run_self_hosted(&wasm, &source).unwrap();
        assert_eq!(actual, expected);
    }
}
