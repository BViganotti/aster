//! Lexical analysis for Aster.

pub mod lexer;
pub mod span;
pub mod token;

pub use lexer::{lex, token_kinds, LexOutput, MAX_IDENT_BYTES, MAX_TOKENS};
pub use span::{Diagnostic, Severity, SourceFile, Span, MAX_SOURCE_BYTES};
pub use token::{IntSuffix, Token, TokenKind, Trivia, TriviaKind};
