//! Ownership accept/reject suite: 100 valid and 100 invalid programs.

use aster_own::check as check_ownership;
use aster_parse::parse_file;
use aster_types::{check as check_types, CheckOptions, TypedProgram};

fn typed(source: &str) -> Result<TypedProgram, String> {
    let parsed = parse_file("ownership.aster", source).map_err(|err| err.message)?;
    check_types(
        &parsed.program,
        &CheckOptions {
            require_main: false,
        },
    )
    .map_err(|err| err.message)
}

fn valid_templates(n: i32) -> Vec<String> {
    vec![
        format!("fn main() -> i32 {{ let x = {n}; let y = x; x + y }}"),
        format!(
            "struct P {{ x: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {n} }}; let q = p; q.x }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let r = &x; let y = *r; y }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &x; let y = *r; x = y + 1; x }}"
        ),
        format!(
            "fn add(x: &mut i32) {{ *x = *x + 1; }}\nfn main() -> i32 {{ let mut x = {n}; add(&mut x); add(&mut x); x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; {{ let r = &mut x; *r = 5; }} {{ let s = &x; }} x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let mut i = 0; while i < 3 {{ let r = &x; let y = *r; x = y + 1; i = i + 1; }}; x }}"
        ),
        format!(
            "fn pick(x: &i32) -> &i32 {{ x }}\nfn main() -> i32 {{ let x = {n}; let y = pick(&x); *y }}"
        ),
        format!(
            "struct P {{ x: i32 }}\nimpl P {{ fn get(&self) -> i32 {{ self.x }} }}\nfn main() -> i32 {{ let p = P {{ x: {n} }}; p.get() }}"
        ),
        format!(
            "struct P {{ x: i32 }}\nimpl P {{ fn bump(&mut self) {{ self.x = self.x + 1; }} }}\nfn main() -> i32 {{ let mut p = P {{ x: {n} }}; p.bump(); p.x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let s = &mut *r; *s = *s + 1; x }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let y = {{ let r = &x; *r }}; y }}"
        ),
        format!(
            "enum E {{ A(i32), B }}\nfn main() -> i32 {{ let e: E = A({n}); match e {{ A(v) => v, B => 0 }} }}"
        ),
        format!(
            "enum E {{ A(i32), B }}\nfn main() -> i32 {{ let e: E = A({n}); let f = e; match f {{ A(v) => v, B => 0 }} }}"
        ),
        format!(
            "struct P {{ x: i32, y: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {n}, y: 2 }}; let r = &p.x; let v = *r; v }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let a = &x; let b = &x; *a + *b }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let a = &x; let b = a; *a + *b }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let mut r = &x; let y = *r; r = &y; *r }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let mut i = 0; while i < 2 {{ {{ let r = &mut x; *r = *r + 1; }} i = i + 1; }}; x }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {n}; let y = if true {{ let r = &x; *r }} else {{ 0 }}; y }}"
        ),
    ]
}

fn invalid_templates(n: i32) -> Vec<String> {
    vec![
        format!(
            "struct P {{ x: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {n} }}; let q = p; p.x }}"
        ),
        format!(
            "struct P {{ x: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {n} }}; let r = &p; let q = p; r.x + q.x }}"
        ),
        format!(
            "struct P {{ x: i32 }}\nfn main() -> i32 {{ let mut p = P {{ x: {n} }}; let r = &mut p; let q = p; r.x + q.x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let y = x; *r = y; y }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &x; x = 4; *r }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let a = &mut x; let b = &mut x; *a + *b }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let a = &x; let b = &mut x; *a + *b }}"
        ),
        format!(
            "fn bad() -> &i32 {{ let x = {n}; &x }}\nfn main() -> i32 {{ 0 }}"
        ),
        format!(
            "fn main() -> i32 {{ let x = {{ let y = {n}; &y }}; *x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let y = x; *r = y; y }}"
        ),
        format!(
            "enum E {{ A(i32) }}\nfn main() -> i32 {{ let e: E = A({n}); match e {{ A(v) => v }}; match e {{ A(v) => v }} }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let s = &*r; *s }}"
        ),
        format!(
            "struct P {{ x: i32, y: i32 }}\nfn main() -> i32 {{ let mut p = P {{ x: {n}, y: 2 }}; let r = &p.x; p.y = 3; *r }}"
        ),
        format!(
            "struct P {{ x: i32 }}\nfn main() -> i32 {{ let p = P {{ x: {n} }}; let q = p; let r = &q; p.x + r.x }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let y = *r; let z = x; *r = z; y }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &x; let mut i = 0; while i < 2 {{ x = x + 1; i = i + 1; }}; *r }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let s = &mut x; *r = 1; *s }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; let r = &mut x; let s = &x; *r = 5; *s }}"
        ),
        format!(
            "fn main() -> i32 {{ let mut x = {n}; {{ let r = &mut x; x = 2; *r }} x }}"
        ),
        format!(
            "fn bad() -> &i32 {{ let x = {n}; let r = &x; r }}\nfn main() -> i32 {{ 0 }}"
        ),
    ]
}

fn valid_programs() -> Vec<String> {
    let mut programs = Vec::new();
    for index in 0..5 {
        for template in valid_templates(index as i32 + 1) {
            programs.push(template);
        }
    }
    programs
}

fn invalid_programs() -> Vec<String> {
    let mut programs = Vec::new();
    for index in 0..5 {
        for template in invalid_templates(index as i32 + 1) {
            programs.push(template);
        }
    }
    programs
}

#[test]
fn suite_shape() {
    assert_eq!(valid_programs().len(), 100);
    assert_eq!(invalid_programs().len(), 100);
}

#[test]
fn known_valid_programs_are_accepted() {
    for (index, source) in valid_programs().iter().enumerate() {
        let typed = typed(source)
            .unwrap_or_else(|err| panic!("valid case {index} failed to type check: {err}\n{source}"));
        let diagnostics = check_ownership(&typed);
        assert!(
            diagnostics.is_empty(),
            "valid case {index} was rejected: {:?}\n{source}",
            diagnostics
        );
    }
}

#[test]
fn known_invalid_programs_are_rejected_with_spans() {
    for (index, source) in invalid_programs().iter().enumerate() {
        let typed = typed(source)
            .unwrap_or_else(|err| panic!("invalid case {index} failed to type check: {err}\n{source}"));
        let diagnostics = check_ownership(&typed);
        assert!(
            !diagnostics.is_empty(),
            "invalid case {index} was accepted\n{source}"
        );
        let diagnostic = &diagnostics[0];
        assert!(
            diagnostic.span.is_some(),
            "invalid case {index} has no span: {diagnostic:?}"
        );
        assert!(
            !diagnostic.message.is_empty(),
            "invalid case {index} has no message"
        );
    }
}
