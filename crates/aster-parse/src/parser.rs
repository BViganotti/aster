//! Bounded recursive-descent parser with a Pratt-style expression precedence
//! ladder. Every recursive entry point checks a depth counter.

use crate::ast::*;
use aster_lex::{lex, Diagnostic, LexOutput, SourceFile, Span, Token, TokenKind};

pub const MAX_DEPTH: usize = 128;
pub const MAX_ITEMS: usize = 4_096;
pub const MAX_PARAMS: usize = 256;
pub const MAX_FIELDS: usize = 1_024;
pub const MAX_VARIANTS: usize = 1_024;
pub const MAX_ARGS: usize = 256;
pub const MAX_STMTS: usize = 10_000;
pub const MAX_ARMS: usize = 1_024;
pub const MAX_NODES: usize = 500_000;

#[derive(Clone, Debug)]
pub struct Parsed {
    pub file: SourceFile,
    pub lex: LexOutput,
    pub program: Program,
}

/// Lex and parse a source file. Returns a diagnostic with a span on failure.
pub fn parse_file(name: &str, source: &str) -> Result<Parsed, Diagnostic> {
    let file = SourceFile::new(name, source);
    let lexed = lex(source)?;
    let program = Parser::new(lexed.tokens.clone()).parse_program()?;
    Ok(Parsed {
        file,
        lex: lexed,
        program,
    })
}

/// Parse already-lexed tokens. Useful for incremental tooling.
pub fn parse_tokens(tokens: Vec<Token>) -> Result<Program, Diagnostic> {
    Parser::new(tokens).parse_program()
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    no_struct: usize,
    nodes: usize,
    items: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
            no_struct: 0,
            nodes: 0,
            items: 0,
        }
    }

    pub fn parse_program(mut self) -> Result<Program, Diagnostic> {
        let start = self.span().start;
        let mut items = Vec::new();
        while !self.at_eof() {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            self.items += 1;
            if self.items > MAX_ITEMS {
                return Err(self.err(format!("item limit of {MAX_ITEMS} exceeded")));
            }
            items.push(self.parse_item()?);
        }
        let span = Span::new(start, self.span().end);
        Ok(Program { items, span })
    }

    fn parse_item(&mut self) -> Result<Item, Diagnostic> {
        let start = self.span();
        let kind = match self.peek() {
            TokenKind::Fn => ItemKind::Fn(self.parse_fn_decl(false)?),
            TokenKind::Struct => ItemKind::Struct(self.parse_struct()?),
            TokenKind::Enum => ItemKind::Enum(self.parse_enum()?),
            TokenKind::Trait => ItemKind::Trait(self.parse_trait()?),
            TokenKind::Impl => ItemKind::Impl(self.parse_impl()?),
            other => {
                return Err(self.err(format!(
                    "expected an item (`fn`, `struct`, `enum`, `trait`, or `impl`), found {}",
                    other.describe()
                )))
            }
        };
        Ok(Item {
            kind,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_fn_decl(&mut self, is_trait: bool) -> Result<FnDecl, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Fn)?;
        let (name, name_span) = self.expect_ident("function name")?;
        let generics = self.parse_generics()?;
        let params = self.parse_params()?;
        let ret = if self.eat(&TokenKind::Arrow) {
            self.parse_type()?
        } else {
            Type::Unit(Span::new(name_span.end, name_span.end))
        };
        let body = if self.eat(&TokenKind::Semi) {
            if !is_trait {
                return Err(self.err("free functions and impl methods require a body"));
            }
            None
        } else {
            Some(self.parse_block()?)
        };
        let span = start.join(self.prev_span());
        Ok(FnDecl {
            name,
            name_span,
            generics,
            params,
            ret,
            body,
            span,
        })
    }

    fn parse_generics(&mut self) -> Result<Vec<GenericParam>, Diagnostic> {
        if !self.eat(&TokenKind::Lt) {
            return Ok(Vec::new());
        }
        let mut params = Vec::new();
        if self.eat(&TokenKind::Gt) {
            return Ok(params);
        }
        loop {
            if params.len() >= MAX_PARAMS {
                return Err(self.err(format!("generic parameter limit of {MAX_PARAMS} exceeded")));
            }
            let (name, name_span) = self.expect_ident("generic parameter")?;
            let mut bounds = Vec::new();
            if self.eat(&TokenKind::Colon) {
                loop {
                    let (bound, _) = self.expect_ident("trait bound")?;
                    bounds.push(bound);
                    if !self.eat(&TokenKind::Plus) {
                        break;
                    }
                }
            }
            params.push(GenericParam {
                name,
                bounds,
                span: name_span,
            });
            if self.eat(&TokenKind::Comma) {
                if self.eat(&TokenKind::Gt) {
                    break;
                }
                continue;
            }
            self.expect_gt()?;
            break;
        }
        Ok(params)
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, Diagnostic> {
        self.expect(&TokenKind::LParen)?;
        let mut params = Vec::new();
        if self.eat(&TokenKind::RParen) {
            return Ok(params);
        }
        loop {
            if params.len() >= MAX_PARAMS {
                return Err(self.err(format!("parameter limit of {MAX_PARAMS} exceeded")));
            }
            let start = self.span();
            let param = if matches!(self.peek(), TokenKind::SelfValue) {
                let span = self.span();
                self.advance();
                Param {
                    name: "self".into(),
                    name_span: span,
                    ty: Type::SelfType(span),
                    self_mode: SelfMode::Value,
                    span,
                }
            } else if matches!(self.peek(), TokenKind::Amp)
                && matches!(self.peek_n(1), TokenKind::SelfValue)
            {
                self.advance();
                let span = self.span();
                self.advance();
                Param {
                    name: "self".into(),
                    name_span: span,
                    ty: Type::SelfType(span),
                    self_mode: SelfMode::Shared,
                    span: start.join(span),
                }
            } else if matches!(self.peek(), TokenKind::Amp)
                && matches!(self.peek_n(1), TokenKind::Mut)
                && matches!(self.peek_n(2), TokenKind::SelfValue)
            {
                self.advance();
                self.advance();
                let span = self.span();
                self.advance();
                Param {
                    name: "self".into(),
                    name_span: span,
                    ty: Type::SelfType(span),
                    self_mode: SelfMode::Mut,
                    span: start.join(span),
                }
            } else {
                let (name, name_span) = self.expect_ident("parameter name")?;
                self.expect(&TokenKind::Colon)?;
                let ty = self.parse_type()?;
                Param {
                    name,
                    name_span,
                    ty,
                    self_mode: SelfMode::None,
                    span: name_span.join(self.prev_span()),
                }
            };
            params.push(param);
            if self.eat(&TokenKind::Comma) {
                if self.eat(&TokenKind::RParen) {
                    break;
                }
                continue;
            }
            self.expect(&TokenKind::RParen)?;
            break;
        }
        Ok(params)
    }

    fn parse_struct(&mut self) -> Result<StructDecl, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Struct)?;
        let (name, name_span) = self.expect_ident("struct name")?;
        let generics = self.parse_generics()?;
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if fields.len() >= MAX_FIELDS {
                return Err(self.err(format!("field limit of {MAX_FIELDS} exceeded")));
            }
            let (fname, fname_span) = self.expect_ident("field name")?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type()?;
            fields.push(FieldDef {
                name: fname,
                name_span: fname_span,
                ty,
                span: fname_span.join(self.prev_span()),
            });
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.expect(&TokenKind::RBrace)?;
            break;
        }
        Ok(StructDecl {
            name,
            name_span,
            generics,
            fields,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Enum)?;
        let (name, name_span) = self.expect_ident("enum name")?;
        let generics = self.parse_generics()?;
        self.expect(&TokenKind::LBrace)?;
        let mut variants = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if variants.len() >= MAX_VARIANTS {
                return Err(self.err(format!("variant limit of {MAX_VARIANTS} exceeded")));
            }
            let (vname, vname_span) = self.expect_ident("variant name")?;
            let fields = if self.eat(&TokenKind::LParen) {
                let types = self.parse_type_list(TokenKind::RParen)?;
                VariantFields::Tuple(types)
            } else if self.eat(&TokenKind::LBrace) {
                let mut fields = Vec::new();
                while !self.eat(&TokenKind::RBrace) {
                    if fields.len() >= MAX_FIELDS {
                        return Err(self.err(format!("field limit of {MAX_FIELDS} exceeded")));
                    }
                    let (fname, fname_span) = self.expect_ident("field name")?;
                    self.expect(&TokenKind::Colon)?;
                    let ty = self.parse_type()?;
                    fields.push(FieldDef {
                        name: fname,
                        name_span: fname_span,
                        ty,
                        span: fname_span.join(self.prev_span()),
                    });
                    if self.eat(&TokenKind::Comma) {
                        continue;
                    }
                    self.expect(&TokenKind::RBrace)?;
                    break;
                }
                VariantFields::Named(fields)
            } else {
                VariantFields::Unit
            };
            variants.push(VariantDef {
                name: vname,
                name_span: vname_span,
                fields,
                span: vname_span.join(self.prev_span()),
            });
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.expect(&TokenKind::RBrace)?;
            break;
        }
        Ok(EnumDecl {
            name,
            name_span,
            generics,
            variants,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_trait(&mut self) -> Result<TraitDecl, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Trait)?;
        let (name, name_span) = self.expect_ident("trait name")?;
        let generics = self.parse_generics()?;
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if methods.len() >= MAX_ITEMS {
                return Err(self.err(format!("method limit of {MAX_ITEMS} exceeded")));
            }
            let mstart = self.span();
            self.expect(&TokenKind::Fn)?;
            let (mname, mname_span) = self.expect_ident("method name")?;
            let params = self.parse_params()?;
            let ret = if self.eat(&TokenKind::Arrow) {
                self.parse_type()?
            } else {
                Type::Unit(mname_span)
            };
            self.expect(&TokenKind::Semi)?;
            methods.push(TraitMethod {
                name: mname,
                name_span: mname_span,
                params,
                ret,
                span: mstart.join(self.prev_span()),
            });
        }
        Ok(TraitDecl {
            name,
            name_span,
            generics,
            methods,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_impl(&mut self) -> Result<ImplDecl, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Impl)?;
        let generics = self.parse_generics()?;
        let first_ty = self.parse_type()?;
        let (trait_name, trait_span, self_ty) = if self.eat(&TokenKind::For) {
            let name = match &first_ty {
                Type::Name { name, args, span } if args.is_empty() => (name.clone(), *span),
                other => {
                    return Err(Diagnostic::error(
                        "trait name in an impl must be a simple name",
                        other.span(),
                    ))
                }
            };
            let self_ty = self.parse_type()?;
            (Some(name.0), Some(name.1), self_ty)
        } else {
            (None, None, first_ty)
        };
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if methods.len() >= MAX_ITEMS {
                return Err(self.err(format!("method limit of {MAX_ITEMS} exceeded")));
            }
            methods.push(self.parse_fn_decl(false)?);
        }
        Ok(ImplDecl {
            generics,
            trait_name,
            trait_span,
            self_ty,
            methods,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_type_list(&mut self, close: TokenKind) -> Result<Vec<Type>, Diagnostic> {
        let mut types = Vec::new();
        if self.eat(&close) {
            return Ok(types);
        }
        loop {
            if types.len() >= MAX_PARAMS {
                return Err(self.err(format!("type list limit of {MAX_PARAMS} exceeded")));
            }
            types.push(self.parse_type()?);
            if self.eat(&TokenKind::Comma) {
                if self.eat(&close) {
                    break;
                }
                continue;
            }
            if close == TokenKind::Gt {
                self.expect_gt()?;
            } else {
                self.expect(&close)?;
            }
            break;
        }
        Ok(types)
    }

    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        self.enter()?;
        let result = self.parse_type_inner();
        self.leave();
        result
    }

    fn parse_type_inner(&mut self) -> Result<Type, Diagnostic> {
        let start = self.span();
        if self.eat(&TokenKind::LParen) {
            self.expect(&TokenKind::RParen)?;
            return Ok(Type::Unit(start.join(self.prev_span())));
        }
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::Mut);
            let inner = self.parse_type()?;
            return Ok(Type::Ref {
                mutable,
                inner: Box::new(inner),
                span: start.join(self.prev_span()),
            });
        }
        if self.eat(&TokenKind::SelfType) {
            return Ok(Type::SelfType(start));
        }
        let (name, _) = self.expect_ident("type name")?;
        let mut args = Vec::new();
        if self.eat(&TokenKind::Lt) {
            args = self.parse_type_list(TokenKind::Gt)?;
        }
        Ok(Type::Name {
            name,
            args,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        self.enter()?;
        let start = self.expect(&TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        let mut tail = None;
        loop {
            if self.eat(&TokenKind::RBrace) {
                break;
            }
            if self.at_eof() {
                return Err(self.err("unterminated block"));
            }
            if stmts.len() >= MAX_STMTS {
                return Err(self.err(format!("statement limit of {MAX_STMTS} exceeded")));
            }
            if self.eat(&TokenKind::Let) {
                let let_span = self.prev_span();
                let mutable = self.eat(&TokenKind::Mut);
                let (name, name_span) = self.expect_ident("binding name")?;
                let ty = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Eq)?;
                let init = self.parse_expr()?;
                let semi = self.expect(&TokenKind::Semi)?;
                stmts.push(Stmt {
                    kind: StmtKind::Let {
                        mutable,
                        name,
                        name_span,
                        ty,
                        init,
                    },
                    span: let_span.join(semi),
                });
                continue;
            }
            let expr = self.parse_expr()?;
            if self.eat(&TokenKind::Semi) {
                let span = expr.span;
                stmts.push(Stmt {
                    kind: StmtKind::Expr(expr),
                    span,
                });
                continue;
            }
            if self.check(&TokenKind::RBrace) {
                tail = Some(Box::new(expr));
                self.advance();
                break;
            }
            if is_block_like(&expr) {
                let span = expr.span;
                stmts.push(Stmt {
                    kind: StmtKind::Expr(expr),
                    span,
                });
                continue;
            }
            return Err(Diagnostic::error(
                "expected `;` or `}` after expression",
                self.span(),
            ));
        }
        self.leave();
        Ok(Block {
            stmts,
            tail,
            span: start.join(self.prev_span()),
        })
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let result = self.parse_assign();
        self.leave();
        result
    }

    fn parse_assign(&mut self) -> Result<Expr, Diagnostic> {
        let lhs = self.parse_or()?;
        let op = match self.peek() {
            TokenKind::Eq => None,
            TokenKind::PlusEq => Some(BinOp::Add),
            TokenKind::MinusEq => Some(BinOp::Sub),
            TokenKind::StarEq => Some(BinOp::Mul),
            TokenKind::SlashEq => Some(BinOp::Div),
            TokenKind::PercentEq => Some(BinOp::Rem),
            _ => return Ok(lhs),
        };
        self.advance();
        if !is_assignable(&lhs) {
            return Err(Diagnostic::error(
                "left-hand side of assignment is not assignable",
                lhs.span,
            ));
        }
        let rhs = self.parse_assign()?;
        let span = lhs.span.join(rhs.span);
        Ok(Expr {
            kind: ExprKind::Assign {
                target: Box::new(lhs),
                op,
                value: Box::new(rhs),
            },
            span,
        })
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_and()?;
        while self.eat(&TokenKind::OrOr) {
            let rhs = self.parse_and()?;
            lhs = self.binary(BinOp::Or, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bit_or()?;
        while self.eat(&TokenKind::AndAnd) {
            let rhs = self.parse_bit_or()?;
            lhs = self.binary(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bit_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bit_xor()?;
        while self.eat(&TokenKind::Pipe) {
            let rhs = self.parse_bit_xor()?;
            lhs = self.binary(BinOp::BitOr, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bit_xor(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_bit_and()?;
        while self.eat(&TokenKind::Caret) {
            let rhs = self.parse_bit_and()?;
            lhs = self.binary(BinOp::BitXor, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_bit_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_equality()?;
        while self.eat(&TokenKind::Amp) {
            let rhs = self.parse_equality()?;
            lhs = self.binary(BinOp::BitAnd, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_comparison()?;
        loop {
            if self.eat(&TokenKind::EqEq) {
                let rhs = self.parse_comparison()?;
                lhs = self.binary(BinOp::Eq, lhs, rhs);
            } else if self.eat(&TokenKind::Ne) {
                let rhs = self.parse_comparison()?;
                lhs = self.binary(BinOp::Ne, lhs, rhs);
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek() {
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_shift()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek() {
                TokenKind::Shl => BinOp::Shl,
                TokenKind::Shr => BinOp::Shr,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_add()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_mul()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Rem,
                _ => break,
            };
            self.advance();
            let rhs = self.parse_unary()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let result = self.parse_unary_inner();
        self.leave();
        result
    }

    fn parse_unary_inner(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        let op = match self.peek() {
            TokenKind::Minus => Some(UnOp::Neg),
            TokenKind::Bang => Some(UnOp::Not),
            TokenKind::Tilde => Some(UnOp::BitNot),
            TokenKind::Star => Some(UnOp::Deref),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let expr = self.parse_unary()?;
            let span = start.join(expr.span);
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op,
                    expr: Box::new(expr),
                },
                span,
            });
        }
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::Mut);
            let expr = self.parse_unary()?;
            let span = start.join(expr.span);
            return Ok(Expr {
                kind: ExprKind::Borrow {
                    mutable,
                    expr: Box::new(expr),
                },
                span,
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&TokenKind::LParen) {
                let args = self.parse_expr_list(TokenKind::RParen)?;
                let span = expr.span.join(self.prev_span());
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        type_args: Vec::new(),
                        args,
                    },
                    span,
                };
                continue;
            }
            if self.check(&TokenKind::ColonColon) && matches!(self.peek_n(1), TokenKind::Lt) {
                self.advance();
                self.advance();
                let type_args = self.parse_type_list(TokenKind::Gt)?;
                if self.eat(&TokenKind::LParen) {
                    let args = self.parse_expr_list(TokenKind::RParen)?;
                    let span = expr.span.join(self.prev_span());
                    expr = Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(expr),
                            type_args,
                            args,
                        },
                        span,
                    };
                    continue;
                }
                return Err(self.err("expected `(` after type arguments"));
            }
            if self.eat(&TokenKind::Dot) {
                let (method, method_span) = self.expect_ident("field or method name")?;
                let mut type_args = Vec::new();
                if self.check(&TokenKind::ColonColon) && matches!(self.peek_n(1), TokenKind::Lt) {
                    self.advance();
                    self.advance();
                    type_args = self.parse_type_list(TokenKind::Gt)?;
                }
                if self.eat(&TokenKind::LParen) {
                    let args = self.parse_expr_list(TokenKind::RParen)?;
                    let span = expr.span.join(self.prev_span());
                    expr = Expr {
                        kind: ExprKind::MethodCall {
                            receiver: Box::new(expr),
                            method,
                            method_span,
                            type_args,
                            args,
                        },
                        span,
                    };
                } else {
                    let span = expr.span.join(method_span);
                    expr = Expr {
                        kind: ExprKind::Field {
                            base: Box::new(expr),
                            field: method,
                            field_span: method_span,
                        },
                        span,
                    };
                }
                continue;
            }
            if self.eat(&TokenKind::As) {
                let ty = self.parse_type()?;
                let span = expr.span.join(ty.span());
                expr = Expr {
                    kind: ExprKind::Cast {
                        expr: Box::new(expr),
                        ty,
                    },
                    span,
                };
                continue;
            }
            break;
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        self.enter()?;
        let result = self.parse_primary_inner();
        self.leave();
        result
    }

    fn parse_primary_inner(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        let token = self.peek().clone();
        match token {
            TokenKind::Int(v) => {
                self.advance();
                Ok(self.node(ExprKind::Int(v, None), start))
            }
            TokenKind::IntSuffixed(v, suffix) => {
                self.advance();
                Ok(self.node(ExprKind::Int(v, Some(suffix)), start))
            }
            TokenKind::Float(v) => {
                self.advance();
                Ok(self.node(ExprKind::Float(v), start))
            }
            TokenKind::Str(s) => {
                self.advance();
                Ok(self.node(ExprKind::Str(s), start))
            }
            TokenKind::True => {
                self.advance();
                Ok(self.node(ExprKind::Bool(true), start))
            }
            TokenKind::False => {
                self.advance();
                Ok(self.node(ExprKind::Bool(false), start))
            }
            TokenKind::LParen => {
                self.advance();
                if self.eat(&TokenKind::RParen) {
                    return Ok(self.node(ExprKind::Unit, start.join(self.prev_span())));
                }
                let expr = self.parse_expr()?;
                self.expect(&TokenKind::RParen)?;
                Ok(expr)
            }
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                Ok(self.node(ExprKind::Block(block), start.join(self.prev_span())))
            }
            TokenKind::If => self.parse_if_expr(),
            TokenKind::While => self.parse_while_expr(),
            TokenKind::Match => self.parse_match_expr(),
            TokenKind::Return => {
                self.advance();
                let value = if self.check(&TokenKind::Semi) || self.check(&TokenKind::RBrace) {
                    None
                } else {
                    Some(Box::new(self.parse_expr()?))
                };
                Ok(self.node(ExprKind::Return(value), start.join(self.prev_span())))
            }
            TokenKind::Break => {
                self.advance();
                Ok(self.node(ExprKind::Break, start))
            }
            TokenKind::Continue => {
                self.advance();
                Ok(self.node(ExprKind::Continue, start))
            }
            TokenKind::SelfValue => {
                self.advance();
                Ok(self.node(ExprKind::Ident("self".into()), start))
            }
            TokenKind::Ident(name) => {
                self.advance();
                if self.no_struct == 0 && self.check(&TokenKind::LBrace) && self.looks_like_struct_lit()
                {
                    let fields = self.parse_struct_lit_fields()?;
                    return Ok(self.node(
                        ExprKind::StructLit {
                            name,
                            name_span: start,
                            fields,
                        },
                        start.join(self.prev_span()),
                    ));
                }
                Ok(self.node(ExprKind::Ident(name), start))
            }
            other => Err(self.err_at(
                format!("expected an expression, found {}", other.describe()),
                start,
            )),
        }
    }

    fn looks_like_struct_lit(&self) -> bool {
        // Current token is `{`; empty or `ident :` / `ident ,` starts a literal.
        match self.peek_n(1) {
            TokenKind::RBrace => true,
            TokenKind::Ident(_) => matches!(self.peek_n(2), TokenKind::Colon | TokenKind::Comma),
            _ => false,
        }
    }

    fn parse_struct_lit_fields(&mut self) -> Result<Vec<FieldInit>, Diagnostic> {
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if fields.len() >= MAX_FIELDS {
                return Err(self.err(format!("field initializer limit of {MAX_FIELDS} exceeded")));
            }
            let (name, name_span) = self.expect_ident("field name")?;
            let value = if self.eat(&TokenKind::Colon) {
                self.parse_expr()?
            } else if self.check(&TokenKind::Comma) || self.check(&TokenKind::RBrace) {
                self.node(ExprKind::Ident(name.clone()), name_span)
            } else {
                return Err(self.err("expected `:` or `,` after struct field name"));
            };
            fields.push(FieldInit {
                name,
                name_span,
                span: name_span.join(value.span),
                value,
            });
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            self.expect(&TokenKind::RBrace)?;
            break;
        }
        Ok(fields)
    }

    fn parse_if_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::If)?;
        let cond = self.parse_expr_without_struct()?;
        let then_block = self.parse_block()?;
        let else_expr = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                Some(Box::new(self.parse_if_expr()?))
            } else {
                let bstart = self.span();
                let block = self.parse_block()?;
                Some(Box::new(self.node(
                    ExprKind::Block(block),
                    bstart.join(self.prev_span()),
                )))
            }
        } else {
            None
        };
        Ok(self.node(
            ExprKind::If {
                cond: Box::new(cond),
                then_block,
                else_expr,
            },
            start.join(self.prev_span()),
        ))
    }

    fn parse_while_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::While)?;
        let cond = self.parse_expr_without_struct()?;
        let body = self.parse_block()?;
        Ok(self.node(
            ExprKind::While {
                cond: Box::new(cond),
                body,
            },
            start.join(self.prev_span()),
        ))
    }

    fn parse_match_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        self.expect(&TokenKind::Match)?;
        let scrutinee = self.parse_expr_without_struct()?;
        self.expect(&TokenKind::LBrace)?;
        let mut arms = Vec::new();
        while !self.eat(&TokenKind::RBrace) {
            if arms.len() >= MAX_ARMS {
                return Err(self.err(format!("match arm limit of {MAX_ARMS} exceeded")));
            }
            let astart = self.span();
            let pattern = self.parse_pattern()?;
            self.expect(&TokenKind::FatArrow)?;
            let body = self.parse_expr()?;
            let body_is_block_like = is_block_like(&body);
            arms.push(MatchArm {
                pattern,
                body,
                span: astart.join(self.prev_span()),
            });
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            if self.check(&TokenKind::RBrace) {
                continue;
            }
            if body_is_block_like {
                continue;
            }
            return Err(self.err("expected `,` or `}` after match arm"));
        }
        let span = start.join(self.prev_span());
        Ok(self.node(
            ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span,
        ))
    }

    fn parse_expr_without_struct(&mut self) -> Result<Expr, Diagnostic> {
        self.no_struct += 1;
        let expr = self.parse_expr();
        self.no_struct -= 1;
        expr
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        self.enter()?;
        let result = self.parse_pattern_inner();
        self.leave();
        result
    }

    fn parse_pattern_inner(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.span();
        if self.eat(&TokenKind::Underscore) {
            return Ok(Pattern {
                kind: PatternKind::Wildcard,
                span: start,
            });
        }
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::Mut);
            let inner = self.parse_pattern()?;
            return Ok(Pattern {
                kind: PatternKind::Ref {
                    mutable,
                    inner: Box::new(inner),
                },
                span: start.join(self.prev_span()),
            });
        }
        if self.check(&TokenKind::Minus) {
            self.advance();
            if let TokenKind::Int(v) = self.peek().clone() {
                self.advance();
                return Ok(Pattern {
                    kind: PatternKind::Literal(PatternLiteral::Int(-v, None)),
                    span: start.join(self.prev_span()),
                });
            }
            return Err(self.err("expected an integer after `-` in a pattern"));
        }
        if let TokenKind::Int(v) = self.peek().clone() {
            self.advance();
            return Ok(Pattern {
                kind: PatternKind::Literal(PatternLiteral::Int(v, None)),
                span: start,
            });
        }
        if let TokenKind::IntSuffixed(v, s) = self.peek().clone() {
            self.advance();
            return Ok(Pattern {
                kind: PatternKind::Literal(PatternLiteral::Int(v, Some(s))),
                span: start,
            });
        }
        if let TokenKind::Str(v) = self.peek().clone() {
            self.advance();
            return Ok(Pattern {
                kind: PatternKind::Literal(PatternLiteral::Str(v)),
                span: start,
            });
        }
        if self.eat(&TokenKind::True) {
            return Ok(Pattern {
                kind: PatternKind::Literal(PatternLiteral::Bool(true)),
                span: start,
            });
        }
        if self.eat(&TokenKind::False) {
            return Ok(Pattern {
                kind: PatternKind::Literal(PatternLiteral::Bool(false)),
                span: start,
            });
        }
        if self.eat(&TokenKind::LParen) {
            let inner = self.parse_pattern()?;
            self.expect(&TokenKind::RParen)?;
            return Ok(Pattern {
                kind: inner.kind,
                span: start.join(self.prev_span()),
            });
        }
        let (name, name_span) = self.expect_ident("pattern")?;
        if self.eat(&TokenKind::LParen) {
            let mut args = Vec::new();
            if !self.eat(&TokenKind::RParen) {
                loop {
                    if args.len() >= MAX_ARGS {
                        return Err(self.err(format!("pattern argument limit of {MAX_ARGS} exceeded")));
                    }
                    args.push(self.parse_pattern()?);
                    if self.eat(&TokenKind::Comma) {
                        if self.eat(&TokenKind::RParen) {
                            break;
                        }
                        continue;
                    }
                    self.expect(&TokenKind::RParen)?;
                    break;
                }
            }
            return Ok(Pattern {
                kind: PatternKind::TupleStruct {
                    name,
                    name_span,
                    args,
                },
                span: start.join(self.prev_span()),
            });
        }
        if self.eat(&TokenKind::LBrace) {
            let mut fields = Vec::new();
            while !self.eat(&TokenKind::RBrace) {
                if fields.len() >= MAX_FIELDS {
                    return Err(self.err(format!("pattern field limit of {MAX_FIELDS} exceeded")));
                }
                let (fname, fspan) = self.expect_ident("pattern field")?;
                let pat = if self.eat(&TokenKind::Colon) {
                    self.parse_pattern()?
                } else {
                    Pattern {
                        kind: PatternKind::Ident(fname.clone()),
                        span: fspan,
                    }
                };
                fields.push((fname, fspan, pat));
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                self.expect(&TokenKind::RBrace)?;
                break;
            }
            return Ok(Pattern {
                kind: PatternKind::Struct {
                    name,
                    name_span,
                    fields,
                },
                span: start.join(self.prev_span()),
            });
        }
        Ok(Pattern {
            kind: PatternKind::Ident(name),
            span: start,
        })
    }

    fn parse_expr_list(&mut self, close: TokenKind) -> Result<Vec<Expr>, Diagnostic> {
        let mut args = Vec::new();
        if self.eat(&close) {
            return Ok(args);
        }
        loop {
            if args.len() >= MAX_ARGS {
                return Err(self.err(format!("argument limit of {MAX_ARGS} exceeded")));
            }
            args.push(self.parse_expr()?);
            if self.eat(&TokenKind::Comma) {
                if self.eat(&close) {
                    break;
                }
                continue;
            }
            self.expect(&close)?;
            break;
        }
        Ok(args)
    }

    fn binary(&mut self, op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
        let span = lhs.span.join(rhs.span);
        Expr {
            kind: ExprKind::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            },
            span,
        }
    }

    fn node(&mut self, kind: ExprKind, span: Span) -> Expr {
        self.nodes += 1;
        debug_assert!(self.nodes <= MAX_NODES);
        Expr { kind, span }
    }

    fn enter(&mut self) -> Result<(), Diagnostic> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err(format!("nesting depth limit of {MAX_DEPTH} exceeded")));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))].kind
    }

    fn peek_n(&self, n: usize) -> &TokenKind {
        &self.tokens[(self.pos + n).min(self.tokens.len().saturating_sub(1))].kind
    }

    fn span(&self) -> Span {
        self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))].span
    }

    fn prev_span(&self) -> Span {
        self.tokens[self.pos.saturating_sub(1).min(self.tokens.len().saturating_sub(1))].span
    }

    fn advance(&mut self) -> Token {
        let token = self.tokens[self.pos.min(self.tokens.len().saturating_sub(1))].clone();
        if self.pos < self.tokens.len().saturating_sub(1) {
            self.pos += 1;
        }
        token
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(self.peek()) == std::mem::discriminant(kind)
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> Result<Span, Diagnostic> {
        if self.check(kind) {
            Ok(self.advance().span)
        } else {
            Err(self.err(format!(
                "expected `{}`, found {}",
                kind.text(),
                self.peek().describe()
            )))
        }
    }

    fn expect_gt(&mut self) -> Result<Span, Diagnostic> {
        if matches!(self.peek(), TokenKind::Shr) {
            let span = self.span();
            self.tokens[self.pos] = Token::new(
                TokenKind::Gt,
                Span::new(span.start, span.start.saturating_add(1)),
            );
            let second = Token::new(
                TokenKind::Gt,
                Span::new(span.start.saturating_add(1), span.end),
            );
            self.tokens.insert(self.pos + 1, second);
        }
        self.expect(&TokenKind::Gt)
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), Diagnostic> {
        match self.peek().clone() {
            TokenKind::Ident(name) => {
                let span = self.span();
                self.advance();
                Ok((name, span))
            }
            other => Err(self.err_at(
                format!("expected {what}, found {}", other.describe()),
                self.span(),
            )),
        }
    }

    fn err(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error(message, self.span())
    }

    fn err_at(&self, message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::error(message, span)
    }
}

fn is_block_like(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::If { .. }
            | ExprKind::While { .. }
            | ExprKind::Match { .. }
            | ExprKind::Block(_)
    )
}

fn is_assignable(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Ident(_)
            | ExprKind::Field { .. }
            | ExprKind::Unary {
                op: UnOp::Deref,
                ..
            }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Program {
        parse_file("test.aster", src).unwrap().program
    }

    #[test]
    fn parses_minimal_program() {
        let p = parse("fn main() -> i32 { 0 }");
        assert_eq!(p.items.len(), 1);
        match &p.items[0].kind {
            ItemKind::Fn(f) => {
                assert_eq!(f.name, "main");
                assert!(f.body.is_some());
            }
            _ => panic!("expected function"),
        }
    }

    #[test]
    fn parses_precedence_and_calls() {
        let p = parse("fn main() -> i32 { 1 + 2 * 3 - -4 }");
        let ItemKind::Fn(f) = &p.items[0].kind else {
            panic!()
        };
        let tail = f.body.as_ref().unwrap().tail.as_ref().unwrap();
        assert!(matches!(
            tail.kind,
            ExprKind::Binary {
                op: BinOp::Sub,
                ..
            }
        ));
    }

    #[test]
    fn parses_structs_enums_generics_and_patterns() {
        let p = parse(
            "struct P<T> { x: T, y: i32 }\n\
             enum Option<T> { Some(T), None }\n\
             fn get<T>(o: Option<T>) -> i32 { match o { Some(_) => 1, None => 0 } }\n",
        );
        assert_eq!(p.items.len(), 3);
    }

    #[test]
    fn parses_traits_and_impls() {
        let p = parse(
            "trait Show { fn show(self) -> i32; }\n\
             impl Show for i32 { fn show(self) -> i32 { self } }\n",
        );
        assert_eq!(p.items.len(), 2);
    }

    #[test]
    fn parses_nested_generics_with_shift_tokens() {
        let p = parse("fn f(x: Option<Option<i32>>) -> i32 { 0 }");
        let ItemKind::Fn(f) = &p.items[0].kind else {
            panic!()
        };
        assert!(matches!(f.params[0].ty, Type::Name { .. }));
    }

    #[test]
    fn reports_syntax_errors_with_spans() {
        let err = parse_file("t.aster", "fn main( { }").unwrap_err();
        assert!(err.span.is_some());
        assert!(!err.message.is_empty());
    }

    #[test]
    fn depth_is_bounded() {
        let src = format!(
            "fn main() -> i32 {{ {}1{} }}",
            "(".repeat(MAX_DEPTH + 10),
            ")".repeat(MAX_DEPTH + 10)
        );
        assert!(parse_file("t.aster", &src).is_err());
    }

    #[test]
    fn struct_literal_after_if_is_not_ambiguous() {
        let p = parse("fn main() -> i32 { if true { 1 } else { 2 } }");
        assert_eq!(p.items.len(), 1);
    }

    #[test]
    fn while_and_assignment() {
        let p = parse("fn main() -> i32 { let mut x = 0; while x < 3 { x = x + 1; } x }");
        let ItemKind::Fn(f) = &p.items[0].kind else {
            panic!()
        };
        assert_eq!(f.body.as_ref().unwrap().stmts.len(), 2);
    }

    #[test]
    fn unterminated_block_fails_cleanly() {
        assert!(parse_file("t.aster", "fn main() -> i32 { 1").is_err());
        assert!(parse_file("t.aster", "").is_ok());
        assert!(parse_file("t.aster", "fn main() -> i32 { ").is_err());
    }
}
