//! Tokens produced by the lexer.

use crate::span::Span;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntSuffix {
    I32,
    I64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Eof,
    Ident(String),
    Int(i64),
    IntSuffixed(i64, IntSuffix),
    Float(f64),
    Str(String),

    Fn,
    Let,
    Mut,
    If,
    Else,
    While,
    Return,
    Break,
    Continue,
    Struct,
    Enum,
    Trait,
    Impl,
    Match,
    True,
    False,
    As,
    For,
    SelfValue,
    SelfType,

    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Shl,
    Shr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,

    Arrow,
    FatArrow,
    ColonColon,
    Dot,
    Comma,
    Semi,
    Colon,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Underscore,
}

impl TokenKind {
    pub fn keyword(word: &str) -> Option<TokenKind> {
        let kind = match word {
            "fn" => TokenKind::Fn,
            "let" => TokenKind::Let,
            "mut" => TokenKind::Mut,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "while" => TokenKind::While,
            "return" => TokenKind::Return,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "struct" => TokenKind::Struct,
            "enum" => TokenKind::Enum,
            "trait" => TokenKind::Trait,
            "impl" => TokenKind::Impl,
            "match" => TokenKind::Match,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "as" => TokenKind::As,
            "for" => TokenKind::For,
            "self" => TokenKind::SelfValue,
            "Self" => TokenKind::SelfType,
            _ => return None,
        };
        Some(kind)
    }

    pub fn is_literal(&self) -> bool {
        matches!(
            self,
            TokenKind::Int(_)
                | TokenKind::IntSuffixed(..)
                | TokenKind::Float(_)
                | TokenKind::Str(_)
                | TokenKind::True
                | TokenKind::False
        )
    }

    /// A stable, human-readable name used by diagnostics.
    pub fn describe(&self) -> String {
        match self {
            TokenKind::Eof => "end of file".into(),
            TokenKind::Ident(name) => format!("identifier `{name}`"),
            TokenKind::Int(v) | TokenKind::IntSuffixed(v, _) => format!("integer `{v}`"),
            TokenKind::Float(v) => format!("number `{v}`"),
            TokenKind::Str(_) => "string literal".into(),
            other => format!("`{}`", other.text()),
        }
    }

    /// The canonical source text for punctuation and keywords. Used by the
    /// formatter and diagnostics.
    pub fn text(&self) -> String {
        match self {
            TokenKind::Eof => "<eof>".into(),
            TokenKind::Ident(name) => name.clone(),
            TokenKind::Int(v) | TokenKind::IntSuffixed(v, _) => v.to_string(),
            TokenKind::Float(v) => v.to_string(),
            TokenKind::Str(_) => "\"…\"".into(),
            TokenKind::Fn => "fn".into(),
            TokenKind::Let => "let".into(),
            TokenKind::Mut => "mut".into(),
            TokenKind::If => "if".into(),
            TokenKind::Else => "else".into(),
            TokenKind::While => "while".into(),
            TokenKind::Return => "return".into(),
            TokenKind::Break => "break".into(),
            TokenKind::Continue => "continue".into(),
            TokenKind::Struct => "struct".into(),
            TokenKind::Enum => "enum".into(),
            TokenKind::Trait => "trait".into(),
            TokenKind::Impl => "impl".into(),
            TokenKind::Match => "match".into(),
            TokenKind::True => "true".into(),
            TokenKind::False => "false".into(),
            TokenKind::As => "as".into(),
            TokenKind::For => "for".into(),
            TokenKind::SelfValue => "self".into(),
            TokenKind::SelfType => "Self".into(),
            TokenKind::Plus => "+".into(),
            TokenKind::Minus => "-".into(),
            TokenKind::Star => "*".into(),
            TokenKind::Slash => "/".into(),
            TokenKind::Percent => "%".into(),
            TokenKind::Amp => "&".into(),
            TokenKind::Pipe => "|".into(),
            TokenKind::Caret => "^".into(),
            TokenKind::Tilde => "~".into(),
            TokenKind::Bang => "!".into(),
            TokenKind::Eq => "=".into(),
            TokenKind::EqEq => "==".into(),
            TokenKind::Ne => "!=".into(),
            TokenKind::Lt => "<".into(),
            TokenKind::Le => "<=".into(),
            TokenKind::Gt => ">".into(),
            TokenKind::Ge => ">=".into(),
            TokenKind::AndAnd => "&&".into(),
            TokenKind::OrOr => "||".into(),
            TokenKind::Shl => "<<".into(),
            TokenKind::Shr => ">>".into(),
            TokenKind::PlusEq => "+=".into(),
            TokenKind::MinusEq => "-=".into(),
            TokenKind::StarEq => "*=".into(),
            TokenKind::SlashEq => "/=".into(),
            TokenKind::PercentEq => "%=".into(),
            TokenKind::Arrow => "->".into(),
            TokenKind::FatArrow => "=>".into(),
            TokenKind::ColonColon => "::".into(),
            TokenKind::Dot => ".".into(),
            TokenKind::Comma => ",".into(),
            TokenKind::Semi => ";".into(),
            TokenKind::Colon => ":".into(),
            TokenKind::LParen => "(".into(),
            TokenKind::RParen => ")".into(),
            TokenKind::LBrace => "{".into(),
            TokenKind::RBrace => "}".into(),
            TokenKind::LBracket => "[".into(),
            TokenKind::RBracket => "]".into(),
            TokenKind::Underscore => "_".into(),
        }
    }
}

impl fmt::Display for TokenKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// Trivia is retained separately so the lexer can be lossless for tooling.
#[derive(Clone, Debug, PartialEq)]
pub enum TriviaKind {
    Whitespace,
    LineComment,
    BlockComment,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trivia {
    pub kind: TriviaKind,
    pub text: String,
    pub span: Span,
}
