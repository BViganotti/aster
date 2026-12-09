//! A deliberately small language-server subset: diagnostics, hover, go to
//! definition, and rename. It operates on source text and never starts a
//! network server; the Playground and tests call it directly.

use aster_lex::{lex, Diagnostic, SourceFile, Span, TokenKind};
use aster_own::check as check_ownership;
use aster_parse::*;
use aster_types::{check as check_types, CheckOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug)]
pub struct LspDiagnostic {
    pub severity: u8,
    pub message: String,
    pub range: Range,
}

#[derive(Clone, Debug)]
pub struct LspError {
    pub message: String,
}

pub fn diagnostics(source: &str) -> Vec<LspDiagnostic> {
    let file = SourceFile::new("<lsp>", source);
    match aster_parse::parse_file("<lsp>", source) {
        Err(err) => vec![convert(&file, &err)],
        Ok(parsed) => match check_types(
            &parsed.program,
            &CheckOptions {
                require_main: false,
            },
        ) {
            Err(err) => vec![convert(&file, &err)],
            Ok(typed) => check_ownership(&typed)
                .into_iter()
                .map(|err| convert(&file, &err))
                .collect(),
        },
    }
}

fn convert(file: &SourceFile, diagnostic: &Diagnostic) -> LspDiagnostic {
    let span = diagnostic.span.unwrap_or_default();
    let (line, character) = file.line_col(span.start);
    let (end_line, end_character) = file.line_col(span.end);
    LspDiagnostic {
        severity: match diagnostic.severity {
            aster_lex::Severity::Error => 1,
            aster_lex::Severity::Warning => 2,
        },
        message: diagnostic.message.clone(),
        range: Range {
            start: Position {
                line: line.saturating_sub(1),
                character: character.saturating_sub(1),
            },
            end: Position {
                line: end_line.saturating_sub(1),
                character: end_character.saturating_sub(1),
            },
        },
    }
}

fn offset(file: &SourceFile, position: Position) -> Option<u32> {
    let mut line = 0u32;
    let mut character = 0u32;
    for (idx, ch) in file.text.char_indices() {
        if line == position.line && character == position.character {
            return Some(idx as u32);
        }
        if ch == '\n' {
            line += 1;
            character = 0;
        } else {
            character += 1;
        }
    }
    if line == position.line && character == position.character {
        Some(file.text.len() as u32)
    } else {
        None
    }
}

fn identifier_at(source: &str, offset: u32) -> Option<(String, Span)> {
    let lexed = lex(source).ok()?;
    lexed
        .tokens
        .into_iter()
        .find(|token| {
            token.span.contains(offset)
                && matches!(token.kind, TokenKind::Ident(_))
        })
        .map(|token| match token.kind {
            TokenKind::Ident(name) => (name, token.span),
            _ => unreachable!(),
        })
}

#[derive(Clone)]
struct Decl {
    name: String,
    span: Span,
    detail: String,
    scope: Option<Span>,
}

fn collect_decls(program: &Program) -> Vec<Decl> {
    let mut decls = Vec::new();
    for item in &program.items {
        match &item.kind {
            ItemKind::Fn(function) => {
                let params: Vec<String> = function
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, type_text(&p.ty)))
                    .collect();
                decls.push(Decl {
                    name: function.name.clone(),
                    span: function.name_span,
                    detail: format!(
                        "fn {}({}) -> {}",
                        function.name,
                        params.join(", "),
                        type_text(&function.ret)
                    ),
                    scope: None,
                });
                if let Some(body) = &function.body {
                    collect_block_decls(body, item.span, &mut decls);
                }
            }
            ItemKind::Struct(decl) => {
                decls.push(Decl {
                    name: decl.name.clone(),
                    span: decl.name_span,
                    detail: format!("struct {}", decl.name),
                    scope: None,
                });
            }
            ItemKind::Enum(decl) => {
                decls.push(Decl {
                    name: decl.name.clone(),
                    span: decl.name_span,
                    detail: format!("enum {}", decl.name),
                    scope: None,
                });
                for variant in &decl.variants {
                    decls.push(Decl {
                        name: variant.name.clone(),
                        span: variant.name_span,
                        detail: format!("variant {}::{}", decl.name, variant.name),
                        scope: None,
                    });
                }
            }
            ItemKind::Trait(decl) => {
                decls.push(Decl {
                    name: decl.name.clone(),
                    span: decl.name_span,
                    detail: format!("trait {}", decl.name),
                    scope: None,
                });
                for method in &decl.methods {
                    decls.push(Decl {
                        name: method.name.clone(),
                        span: method.name_span,
                        detail: format!("trait method {}", method.name),
                        scope: None,
                    });
                }
            }
            ItemKind::Impl(decl) => {
                for method in &decl.methods {
                    decls.push(Decl {
                        name: method.name.clone(),
                        span: method.name_span,
                        detail: format!(
                            "impl method {}({}) -> {}",
                            method.name,
                            method.params.len(),
                            type_text(&method.ret)
                        ),
                        scope: None,
                    });
                    if let Some(body) = &method.body {
                        collect_block_decls(body, method.span, &mut decls);
                    }
                }
            }
        }
    }
    decls
}

fn collect_block_decls(block: &Block, scope: Span, decls: &mut Vec<Decl>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                ..
            } => decls.push(Decl {
                name: name.clone(),
                span: *name_span,
                detail: match ty {
                    Some(ty) => format!("let {name}: {}", type_text(ty)),
                    None => format!("let {name}"),
                },
                scope: Some(scope),
            }),
            StmtKind::Expr(Expr {
                kind: ExprKind::Block(inner),
                ..
            }) => collect_block_decls(inner, scope, decls),
            _ => {}
        }
    }
    if let Some(tail) = &block.tail {
        if let ExprKind::Block(inner) = &tail.kind {
            collect_block_decls(inner, scope, decls);
        }
    }
}

fn type_text(ty: &Type) -> String {
    match ty {
        Type::Unit(_) => "()".into(),
        Type::SelfType(_) => "Self".into(),
        Type::Name { name, args, .. } => {
            if args.is_empty() {
                name.clone()
            } else {
                let args: Vec<String> = args.iter().map(type_text).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        Type::Ref { mutable, inner, .. } => {
            if *mutable {
                format!("&mut {}", type_text(inner))
            } else {
                format!("&{}", type_text(inner))
            }
        }
    }
}

fn find_decl<'a>(decls: &'a [Decl], name: &str, offset: u32) -> Option<&'a Decl> {
    decls
        .iter()
        .filter(|decl| decl.name == name)
        .find(|decl| {
            decl.scope
                .map(|scope| scope.contains(offset))
                .unwrap_or(true)
        })
        .or_else(|| decls.iter().find(|decl| decl.name == name))
}

pub fn hover(source: &str, position: Position) -> Option<String> {
    let file = SourceFile::new("<lsp>", source);
    let offset = offset(&file, position)?;
    let (name, _) = identifier_at(source, offset)?;
    let parsed = aster_parse::parse_file("<lsp>", source).ok()?;
    let decls = collect_decls(&parsed.program);
    let decl = find_decl(&decls, &name, offset)?;
    Some(decl.detail.clone())
}

pub fn definition(source: &str, position: Position) -> Option<Range> {
    let file = SourceFile::new("<lsp>", source);
    let offset = offset(&file, position)?;
    let (name, _) = identifier_at(source, offset)?;
    let parsed = aster_parse::parse_file("<lsp>", source).ok()?;
    let decls = collect_decls(&parsed.program);
    let decl = find_decl(&decls, &name, offset)?;
    let (line, character) = file.line_col(decl.span.start);
    let (end_line, end_character) = file.line_col(decl.span.end);
    Some(Range {
        start: Position {
            line: line.saturating_sub(1),
            character: character.saturating_sub(1),
        },
        end: Position {
            line: end_line.saturating_sub(1),
            character: end_character.saturating_sub(1),
        },
    })
}

pub fn rename(
    source: &str,
    position: Position,
    new_name: &str,
) -> Result<String, LspError> {
    let file = SourceFile::new("<lsp>", source);
    let offset = offset(&file, position).ok_or_else(|| LspError {
        message: "position is outside the file".into(),
    })?;
    let (name, _) = identifier_at(source, offset).ok_or_else(|| LspError {
        message: "no identifier at the requested position".into(),
    })?;
    if !valid_identifier(new_name) {
        return Err(LspError {
            message: format!("`{new_name}` is not a valid identifier"),
        });
    }
    let lexed = lex(source).map_err(|err| LspError {
        message: err.message.clone(),
    })?;
    let mut out = String::new();
    let mut last = 0usize;
    for token in &lexed.tokens {
        if let TokenKind::Ident(candidate) = &token.kind {
            if candidate == &name {
                let start = token.span.start as usize;
                let end = token.span.end as usize;
                if start >= last && end <= source.len() {
                    out.push_str(&source[last..start]);
                    out.push_str(new_name);
                    last = end;
                }
            }
        }
    }
    out.push_str(&source[last..]);
    Ok(out)
}

fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(ch) if ch == '_' || ch.is_alphabetic() => {}
        _ => return false,
    }
    if !chars.all(|ch| ch == '_' || ch.is_alphanumeric()) {
        return false;
    }
    TokenKind::keyword(name).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "struct P { x: i32 }\nfn add(a: i32, b: i32) -> i32 { a + b }\nfn main() -> i32 { let p = P { x: add(1, 2) }; p.x }\n";

    #[test]
    fn reports_type_diagnostics() {
        let diags = diagnostics("fn main() -> i32 { true }");
        assert!(!diags.is_empty());
        assert_eq!(diags[0].severity, 1);
    }

    #[test]
    fn reports_ownership_diagnostics() {
        let diags = diagnostics(
            "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1 }; let q = p; p.x }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn hover_finds_declaration() {
        let position = Position { line: 1, character: 3 };
        let text = hover(SRC, position).unwrap();
        assert!(text.contains("fn add"));
    }

    #[test]
    fn definition_points_at_declaration() {
        // position of `add` in `add(1, 2)` on line 2
        let line = SRC.lines().nth(2).unwrap();
        let character = line.find("add").unwrap() as u32;
        let range = definition(SRC, Position { line: 2, character }).unwrap();
        assert_eq!(range.start.line, 1);
    }

    #[test]
    fn rename_replaces_all_occurrences() {
        let line = SRC.lines().nth(1).unwrap();
        let character = line.find("add").unwrap() as u32;
        let renamed = rename(SRC, Position { line: 1, character }, "plus").unwrap();
        assert!(renamed.contains("fn plus"));
        assert!(renamed.contains("plus(1, 2)"));
        assert!(!renamed.contains("add"));
    }

    #[test]
    fn rename_rejects_keywords() {
        let err = rename(
            SRC,
            Position {
                line: 1,
                character: 3,
            },
            "fn",
        )
        .unwrap_err();
        assert!(err.message.contains("valid identifier"));
    }
}
