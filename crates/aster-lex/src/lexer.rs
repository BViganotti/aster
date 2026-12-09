//! A bounded, hand-written lexer.
//!
//! The lexer never recurses. Every loop advances at least one Unicode scalar
//! value, and the input size is checked before any allocation proportional to
//! the source is made.

use crate::span::{Diagnostic, Span, MAX_SOURCE_BYTES};
use crate::token::{IntSuffix, Token, TokenKind, Trivia, TriviaKind};

pub const MAX_TOKENS: usize = 200_000;
pub const MAX_TRIVIA: usize = 200_000;
pub const MAX_IDENT_BYTES: usize = 255;
pub const MAX_STRING_BYTES: usize = 65_536;
pub const MAX_COMMENT_BYTES: usize = 65_536;
pub const MAX_BLOCK_COMMENT_DEPTH: usize = 64;

#[derive(Clone, Debug, Default)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub trivia: Vec<Trivia>,
}

pub fn lex(source: &str) -> Result<LexOutput, Diagnostic> {
    Lexer::new(source).run()
}

struct Lexer<'a> {
    source: &'a str,
    pos: usize,
    out: LexOutput,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            out: LexOutput::default(),
        }
    }

    fn run(mut self) -> Result<LexOutput, Diagnostic> {
        if self.source.len() > MAX_SOURCE_BYTES {
            return Err(Diagnostic::error(
                format!(
                    "source is {} bytes; the limit is {} bytes",
                    self.source.len(),
                    MAX_SOURCE_BYTES
                ),
                Span::new(0, 0),
            ));
        }
        loop {
            self.skip_trivia()?;
            if self.pos >= self.source.len() {
                break;
            }
            let start = self.pos;
            let kind = self.next_token()?;
            let span = Span::new(start as u32, self.pos as u32);
            self.push_token(Token::new(kind, span))?;
        }
        let end = self.source.len() as u32;
        self.push_token(Token::new(TokenKind::Eof, Span::new(end, end)))?;
        Ok(self.out)
    }

    fn push_token(&mut self, token: Token) -> Result<(), Diagnostic> {
        if self.out.tokens.len() >= MAX_TOKENS {
            return Err(Diagnostic::error(
                format!("token limit of {MAX_TOKENS} exceeded"),
                token.span,
            ));
        }
        self.out.tokens.push(token);
        Ok(())
    }

    fn push_trivia(&mut self, kind: TriviaKind, start: usize) -> Result<(), Diagnostic> {
        if self.out.trivia.len() >= MAX_TRIVIA {
            return Err(Diagnostic::error(
                format!("trivia limit of {MAX_TRIVIA} exceeded"),
                Span::new(start as u32, self.pos as u32),
            ));
        }
        self.out.trivia.push(Trivia {
            kind,
            text: self.source[start..self.pos].to_string(),
            span: Span::new(start as u32, self.pos as u32),
        });
        Ok(())
    }

    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.source[self.pos..].chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn skip_trivia(&mut self) -> Result<(), Diagnostic> {
        loop {
            let start = self.pos;
            match self.peek() {
                Some(ch) if ch.is_whitespace() => {
                    while self.peek().is_some_and(char::is_whitespace) {
                        self.bump();
                    }
                    self.push_trivia(TriviaKind::Whitespace, start)?;
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    while let Some(ch) = self.peek() {
                        self.bump();
                        if ch == '\n' {
                            break;
                        }
                        if self.pos - start > MAX_COMMENT_BYTES {
                            return Err(Diagnostic::error(
                                format!("line comment exceeds {MAX_COMMENT_BYTES} bytes"),
                                Span::new(start as u32, self.pos as u32),
                            ));
                        }
                    }
                    self.push_trivia(TriviaKind::LineComment, start)?;
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    self.bump();
                    self.bump();
                    let mut depth = 1usize;
                    while depth > 0 {
                        if self.pos - start > MAX_COMMENT_BYTES {
                            return Err(Diagnostic::error(
                                format!("block comment exceeds {MAX_COMMENT_BYTES} bytes"),
                                Span::new(start as u32, self.pos as u32),
                            ));
                        }
                        match self.bump() {
                            Some('/') if self.peek() == Some('*') => {
                                self.bump();
                                depth += 1;
                                if depth > MAX_BLOCK_COMMENT_DEPTH {
                                    return Err(Diagnostic::error(
                                        format!(
                                            "block comment nesting exceeds {MAX_BLOCK_COMMENT_DEPTH}"
                                        ),
                                        Span::new(start as u32, self.pos as u32),
                                    ));
                                }
                            }
                            Some('*') if self.peek() == Some('/') => {
                                self.bump();
                                depth -= 1;
                            }
                            Some(_) => {}
                            None => {
                                return Err(Diagnostic::error(
                                    "unterminated block comment",
                                    Span::new(start as u32, self.pos as u32),
                                ))
                            }
                        }
                    }
                    self.push_trivia(TriviaKind::BlockComment, start)?;
                }
                _ => return Ok(()),
            }
        }
    }

    fn next_token(&mut self) -> Result<TokenKind, Diagnostic> {
        let start = self.pos;
        let ch = match self.peek() {
            Some(ch) => ch,
            None => return Ok(TokenKind::Eof),
        };
        if ch.is_ascii_digit() {
            return self.number(start);
        }
        if ch == '"' {
            return self.string(start);
        }
        if ch == '_' {
            self.bump();
            if self.peek().is_some_and(is_ident_continue) {
                return self.identifier(start);
            }
            return Ok(TokenKind::Underscore);
        }
        if is_ident_start(ch) {
            self.bump();
            return self.identifier(start);
        }
        self.bump();
        let kind = match ch {
            '+' => self.operator('=', TokenKind::PlusEq, TokenKind::Plus),
            '-' => {
                if self.eat('>') {
                    TokenKind::Arrow
                } else {
                    self.operator('=', TokenKind::MinusEq, TokenKind::Minus)
                }
            }
            '*' => self.operator('=', TokenKind::StarEq, TokenKind::Star),
            '/' => self.operator('=', TokenKind::SlashEq, TokenKind::Slash),
            '%' => self.operator('=', TokenKind::PercentEq, TokenKind::Percent),
            '=' => {
                if self.eat('=') {
                    TokenKind::EqEq
                } else if self.eat('>') {
                    TokenKind::FatArrow
                } else {
                    TokenKind::Eq
                }
            }
            '!' => {
                if self.eat('=') {
                    TokenKind::Ne
                } else {
                    TokenKind::Bang
                }
            }
            '<' => {
                if self.eat('<') {
                    TokenKind::Shl
                } else if self.eat('=') {
                    TokenKind::Le
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if self.eat('>') {
                    TokenKind::Shr
                } else if self.eat('=') {
                    TokenKind::Ge
                } else {
                    TokenKind::Gt
                }
            }
            '&' => {
                if self.eat('&') {
                    TokenKind::AndAnd
                } else {
                    TokenKind::Amp
                }
            }
            '|' => {
                if self.eat('|') {
                    TokenKind::OrOr
                } else {
                    TokenKind::Pipe
                }
            }
            '^' => TokenKind::Caret,
            '~' => TokenKind::Tilde,
            ':' => {
                if self.eat(':') {
                    TokenKind::ColonColon
                } else {
                    TokenKind::Colon
                }
            }
            '.' => TokenKind::Dot,
            ',' => TokenKind::Comma,
            ';' => TokenKind::Semi,
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            _ => {
                return Err(Diagnostic::error(
                    format!("unexpected character `{ch}`"),
                    Span::new(start as u32, self.pos as u32),
                ))
            }
        };
        Ok(kind)
    }

    fn operator(&mut self, next: char, with: TokenKind, without: TokenKind) -> TokenKind {
        if self.eat(next) {
            with
        } else {
            without
        }
    }

    fn identifier(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        while self.peek().is_some_and(is_ident_continue) {
            self.bump();
            if self.pos - start > MAX_IDENT_BYTES {
                return Err(Diagnostic::error(
                    format!("identifier exceeds {MAX_IDENT_BYTES} bytes"),
                    Span::new(start as u32, self.pos as u32),
                ));
            }
        }
        let text = &self.source[start..self.pos];
        Ok(TokenKind::keyword(text).unwrap_or_else(|| TokenKind::Ident(text.to_string())))
    }

    fn number(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        let mut value: i64 = 0;
        let mut overflow = false;
        let mut radix = 10u32;
        if self.peek() == Some('0') && matches!(self.peek_at(1), Some('x') | Some('X')) {
            self.bump();
            self.bump();
            radix = 16;
        }
        let mut digits = 0usize;
        let mut is_float = false;
        loop {
            match self.peek() {
                Some('_') => {
                    self.bump();
                }
                Some(ch) if ch.is_digit(radix) => {
                    self.bump();
                    digits += 1;
                    let digit = ch.to_digit(radix).unwrap_or(0) as i64;
                    if let Some(next) = value
                        .checked_mul(radix as i64)
                        .and_then(|v| v.checked_add(digit))
                    {
                        value = next;
                    } else {
                        overflow = true;
                    }
                }
                Some('.') if radix == 10 && self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) => {
                    is_float = true;
                    self.bump();
                    while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                        self.bump();
                    }
                    if matches!(self.peek(), Some('e') | Some('E')) {
                        self.bump();
                        if matches!(self.peek(), Some('+') | Some('-')) {
                            self.bump();
                        }
                        let exp_start = self.pos;
                        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                            self.bump();
                        }
                        if self.pos == exp_start {
                            return Err(Diagnostic::error(
                                "float exponent has no digits",
                                Span::new(start as u32, self.pos as u32),
                            ));
                        }
                    }
                    break;
                }
                Some('e') | Some('E') if radix == 10 => {
                    is_float = true;
                    self.bump();
                    if matches!(self.peek(), Some('+') | Some('-')) {
                        self.bump();
                    }
                    let exp_start = self.pos;
                    while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                        self.bump();
                    }
                    if self.pos == exp_start {
                        return Err(Diagnostic::error(
                            "float exponent has no digits",
                            Span::new(start as u32, self.pos as u32),
                        ));
                    }
                    break;
                }
                _ => break,
            }
        }
        if digits == 0 {
            return Err(Diagnostic::error(
                "numeric literal has no digits",
                Span::new(start as u32, self.pos as u32),
            ));
        }
        if self.peek().is_some_and(is_ident_continue) {
            let suffix_start = self.pos;
            while self.peek().is_some_and(is_ident_continue) {
                self.bump();
            }
            let suffix = &self.source[suffix_start..self.pos];
            if is_float {
                if suffix == "f64" {
                    let raw: String = self.source[start..suffix_start]
                        .chars()
                        .filter(|c| *c != '_')
                        .collect();
                    return match raw.parse::<f64>() {
                        Ok(v) if v.is_finite() => Ok(TokenKind::Float(v)),
                        _ => Err(Diagnostic::error(
                            "invalid float literal",
                            Span::new(start as u32, self.pos as u32),
                        )),
                    };
                }
                return Err(Diagnostic::error(
                    format!("unknown float suffix `{suffix}`"),
                    Span::new(start as u32, self.pos as u32),
                ));
            }
            let sfx = match suffix {
                "i32" => Some(IntSuffix::I32),
                "i64" => Some(IntSuffix::I64),
                _ => {
                    return Err(Diagnostic::error(
                        format!("unknown integer suffix `{suffix}`"),
                        Span::new(start as u32, self.pos as u32),
                    ))
                }
            };
            if overflow {
                return Err(Diagnostic::error(
                    "integer literal does not fit in 64 bits",
                    Span::new(start as u32, self.pos as u32),
                ));
            }
            return Ok(TokenKind::IntSuffixed(value, sfx.unwrap_or(IntSuffix::I32)));
        }
        if is_float {
            let raw: String = self.source[start..self.pos]
                .chars()
                .filter(|c| *c != '_')
                .collect();
            return match raw.parse::<f64>() {
                Ok(v) if v.is_finite() => Ok(TokenKind::Float(v)),
                _ => Err(Diagnostic::error(
                    "invalid float literal",
                    Span::new(start as u32, self.pos as u32),
                )),
            };
        }
        if overflow {
            return Err(Diagnostic::error(
                "integer literal does not fit in 64 bits",
                Span::new(start as u32, self.pos as u32),
            ));
        }
        Ok(TokenKind::Int(value))
    }

    fn string(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        self.bump(); // opening quote
        let mut value = String::new();
        loop {
            let ch = match self.bump() {
                Some(ch) => ch,
                None => {
                    return Err(Diagnostic::error(
                        "unterminated string literal",
                        Span::new(start as u32, self.pos as u32),
                    ))
                }
            };
            match ch {
                '"' => break,
                '\n' => {
                    return Err(Diagnostic::error(
                        "newline in string literal; use \\n",
                        Span::new(start as u32, self.pos as u32),
                    ))
                }
                '\\' => {
                    let escaped = match self.bump() {
                        Some(c) => c,
                        None => {
                            return Err(Diagnostic::error(
                                "unterminated escape sequence",
                                Span::new(start as u32, self.pos as u32),
                            ))
                        }
                    };
                    match escaped {
                        'n' => value.push('\n'),
                        't' => value.push('\t'),
                        'r' => value.push('\r'),
                        '0' => value.push('\0'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        '{' => value.push('{'),
                        '}' => value.push('}'),
                        other => {
                            return Err(Diagnostic::error(
                                format!("unknown string escape `\\{other}`"),
                                Span::new((self.pos.saturating_sub(2)) as u32, self.pos as u32),
                            ))
                        }
                    }
                }
                other => value.push(other),
            }
            if value.len() > MAX_STRING_BYTES {
                return Err(Diagnostic::error(
                    format!("string literal exceeds {MAX_STRING_BYTES} bytes"),
                    Span::new(start as u32, self.pos as u32),
                ));
            }
        }
        Ok(TokenKind::Str(value))
    }
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

/// Convenience helper for tests and tooling that only needs token kinds.
pub fn token_kinds(source: &str) -> Result<Vec<TokenKind>, Diagnostic> {
    Ok(lex(source)?.tokens.into_iter().map(|t| t.kind).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        token_kinds(src).unwrap()
    }

    #[test]
    fn lexes_declarations_and_literals() {
        let k = kinds("fn main() -> i32 { let x = 42i64 + 2.5e2; \"hi\\n\" true }");
        assert_eq!(k[0], TokenKind::Fn);
        assert_eq!(k[1], TokenKind::Ident("main".into()));
        assert!(k.contains(&TokenKind::IntSuffixed(42, IntSuffix::I64)));
        assert!(k.contains(&TokenKind::Float(250.0)));
        assert!(k.contains(&TokenKind::Str("hi\n".into())));
        assert!(k.contains(&TokenKind::True));
    }

    #[test]
    fn tracks_trivia_without_losing_tokens() {
        let out = lex("// line\nfn /* block */ x() {}").unwrap();
        assert!(out
            .trivia
            .iter()
            .any(|t| t.kind == TriviaKind::LineComment));
        assert!(out
            .trivia
            .iter()
            .any(|t| t.kind == TriviaKind::BlockComment));
        assert!(out.tokens.iter().any(|t| t.kind == TokenKind::Fn));
    }

    #[test]
    fn nested_block_comments_are_bounded() {
        let mut src = String::new();
        for _ in 0..10 {
            src.push_str("/*");
        }
        src.push_str("x");
        for _ in 0..10 {
            src.push_str("*/");
        }
        assert!(lex(&src).is_ok());
        let deep = "/*".repeat(MAX_BLOCK_COMMENT_DEPTH + 1);
        assert!(lex(&deep).is_err());
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        assert!(lex("\"unterminated").is_err());
        assert!(lex("1e").is_err());
        assert!(lex("/* nope").is_err());
        assert!(lex("'").is_err());
        assert!(lex("0x").is_err());
    }

    #[test]
    fn source_limit_is_enforced() {
        let src = "a".repeat(MAX_SOURCE_BYTES + 1);
        assert!(lex(&src).is_err());
    }

    #[test]
    fn operators_and_comments() {
        let k = kinds("a += b << 2 >>> 1 == c != d && e || f");
        assert!(k.contains(&TokenKind::PlusEq));
        assert!(k.contains(&TokenKind::Shl));
        assert!(k.contains(&TokenKind::Shr));
        assert!(k.contains(&TokenKind::AndAnd));
        assert!(k.contains(&TokenKind::OrOr));
    }
}
