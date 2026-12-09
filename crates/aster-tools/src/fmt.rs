//! Canonical source formatter.
//!
//! The formatter parses the file and prints a canonical AST. Comments are not
//! preserved by this v1 formatter; the lexer retains trivia for future tooling.

use aster_lex::{Diagnostic, IntSuffix};
use aster_parse::*;

pub fn format_source(source: &str) -> Result<String, Diagnostic> {
    let parsed = aster_parse::parse_file("<format>", source)?;
    Ok(Formatter::new().program(&parsed.program))
}

struct Formatter {
    out: String,
    indent: usize,
}

impl Formatter {
    fn new() -> Self {
        Self {
            out: String::new(),
            indent: 0,
        }
    }

    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn program(mut self, program: &Program) -> String {
        for (index, item) in program.items.iter().enumerate() {
            if index > 0 {
                self.out.push('\n');
            }
            self.item(item);
        }
        self.out
    }

    fn item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Fn(function) => self.function(function),
            ItemKind::Struct(decl) => self.struct_decl(decl),
            ItemKind::Enum(decl) => self.enum_decl(decl),
            ItemKind::Trait(decl) => self.trait_decl(decl),
            ItemKind::Impl(decl) => self.impl_decl(decl),
        }
    }

    fn generics(&self, generics: &[GenericParam]) -> String {
        if generics.is_empty() {
            return String::new();
        }
        let parts: Vec<String> = generics
            .iter()
            .map(|g| {
                if g.bounds.is_empty() {
                    g.name.clone()
                } else {
                    format!("{}: {}", g.name, g.bounds.join(" + "))
                }
            })
            .collect();
        format!("<{}>", parts.join(", "))
    }

    fn function(&mut self, function: &FnDecl) {
        let params: Vec<String> = function.params.iter().map(|p| self.param(p)).collect();
        let generics = self.generics(&function.generics);
        let ret = if matches!(function.ret, Type::Unit(_)) {
            String::new()
        } else {
            format!(" -> {}", self.ty(&function.ret))
        };
        self.line(&format!(
            "fn {}{}({}){}",
            function.name,
            generics,
            params.join(", "),
            ret
        ));
        match &function.body {
            Some(body) => self.block(body),
            None => {
                let line = self.out.trim_end().to_string();
                self.out = line;
                self.out.push_str(";\n");
            }
        }
    }

    fn param(&self, param: &Param) -> String {
        match param.self_mode {
            SelfMode::Value => "self".into(),
            SelfMode::Shared => "&self".into(),
            SelfMode::Mut => "&mut self".into(),
            SelfMode::None => format!("{}: {}", param.name, self.ty(&param.ty)),
        }
    }

    fn struct_decl(&mut self, decl: &StructDecl) {
        self.line(&format!(
            "struct {}{} {{",
            decl.name,
            self.generics(&decl.generics)
        ));
        self.indent += 1;
        for field in &decl.fields {
            self.line(&format!("{}: {},", field.name, self.ty(&field.ty)));
        }
        self.indent -= 1;
        self.line("}");
    }

    fn enum_decl(&mut self, decl: &EnumDecl) {
        self.line(&format!(
            "enum {}{} {{",
            decl.name,
            self.generics(&decl.generics)
        ));
        self.indent += 1;
        for variant in &decl.variants {
            match &variant.fields {
                VariantFields::Unit => self.line(&format!("{},", variant.name)),
                VariantFields::Tuple(types) => {
                    let tys: Vec<String> = types.iter().map(|t| self.ty(t)).collect();
                    self.line(&format!("{}({}),", variant.name, tys.join(", ")));
                }
                VariantFields::Named(fields) => {
                    self.line(&format!("{} {{", variant.name));
                    self.indent += 1;
                    for field in fields {
                        self.line(&format!("{}: {},", field.name, self.ty(&field.ty)));
                    }
                    self.indent -= 1;
                    self.line("},");
                }
            }
        }
        self.indent -= 1;
        self.line("}");
    }

    fn trait_decl(&mut self, decl: &TraitDecl) {
        self.line(&format!(
            "trait {}{} {{",
            decl.name,
            self.generics(&decl.generics)
        ));
        self.indent += 1;
        for method in &decl.methods {
            let params: Vec<String> = method.params.iter().map(|p| self.param(p)).collect();
            let ret = if matches!(method.ret, Type::Unit(_)) {
                String::new()
            } else {
                format!(" -> {}", self.ty(&method.ret))
            };
            self.line(&format!(
                "fn {}({}){};",
                method.name,
                params.join(", "),
                ret
            ));
        }
        self.indent -= 1;
        self.line("}");
    }

    fn impl_decl(&mut self, decl: &ImplDecl) {
        let header = match &decl.trait_name {
            Some(trait_name) => format!(
                "impl{} {} for {} {{",
                self.generics(&decl.generics),
                trait_name,
                self.ty(&decl.self_ty)
            ),
            None => format!(
                "impl{} {} {{",
                self.generics(&decl.generics),
                self.ty(&decl.self_ty)
            ),
        };
        self.line(&header);
        self.indent += 1;
        for method in &decl.methods {
            self.function(method);
        }
        self.indent -= 1;
        self.line("}");
    }

    fn ty(&self, ty: &Type) -> String {
        match ty {
            Type::Unit(_) => "()".into(),
            Type::SelfType(_) => "Self".into(),
            Type::Name { name, args, .. } => {
                if args.is_empty() {
                    name.clone()
                } else {
                    let args: Vec<String> = args.iter().map(|t| self.ty(t)).collect();
                    format!("{}<{}>", name, args.join(", "))
                }
            }
            Type::Ref { mutable, inner, .. } => {
                if *mutable {
                    format!("&mut {}", self.ty(inner))
                } else {
                    format!("&{}", self.ty(inner))
                }
            }
        }
    }

    fn block(&mut self, block: &Block) {
        if block.stmts.is_empty() && block.tail.is_none() {
            let line = self.out.trim_end().to_string();
            self.out = line;
            self.out.push_str(" {}\n");
            return;
        }
        let line = self.out.trim_end().to_string();
        self.out = line;
        self.out.push_str(" {\n");
        self.indent += 1;
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        if let Some(tail) = &block.tail {
            let text = self.expr(tail, 0);
            self.line(&text);
        }
        self.indent -= 1;
        self.line("}");
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let {
                mutable,
                name,
                ty,
                init,
                ..
            } => {
                let ty = ty.as_ref().map(|t| format!(": {}", self.ty(t))).unwrap_or_default();
                let init = self.expr(init, 0);
                self.line(&format!(
                    "let {}{}{} = {};",
                    if *mutable { "mut " } else { "" },
                    name,
                    ty,
                    init
                ));
            }
            StmtKind::Expr(expr) => {
                let text = self.expr(expr, 0);
                if is_block_like(expr) {
                    self.line(&text);
                } else {
                    self.line(&format!("{text};"));
                }
            }
        }
    }

    fn expr(&self, expr: &Expr, parent: u8) -> String {
        let (text, prec) = match &expr.kind {
            ExprKind::Int(value, suffix) => {
                let suffix = match suffix {
                    Some(IntSuffix::I32) => "i32",
                    Some(IntSuffix::I64) => "i64",
                    None => "",
                };
                (format!("{value}{suffix}"), 14)
            }
            ExprKind::Float(value) => (format!("{value:?}"), 14),
            ExprKind::Bool(value) => (value.to_string(), 14),
            ExprKind::Str(value) => (format!("{:?}", value), 14),
            ExprKind::Unit => ("()".into(), 14),
            ExprKind::Ident(name) => (name.clone(), 14),
            ExprKind::Unary { op, expr } => {
                let symbol = match op {
                    UnOp::Neg => "-",
                    UnOp::Not => "!",
                    UnOp::BitNot => "~",
                    UnOp::Deref => "*",
                };
                (format!("{}{}", symbol, self.expr(expr, 12)), 12)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let prec = bin_prec(*op);
                (
                    format!(
                        "{} {} {}",
                        self.expr(lhs, prec),
                        op.text(),
                        self.expr(rhs, prec + 1)
                    ),
                    prec,
                )
            }
            ExprKind::Assign { target, op, value } => {
                let op = op.map(|o| o.text()).unwrap_or("=");
                (
                    format!(
                        "{} {} {}",
                        self.expr(target, 1),
                        op,
                        self.expr(value, 1)
                    ),
                    1,
                )
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                let args: Vec<String> = args.iter().map(|a| self.expr(a, 0)).collect();
                let turbofish = if type_args.is_empty() {
                    String::new()
                } else {
                    let tys: Vec<String> = type_args.iter().map(|t| self.ty(t)).collect();
                    format!("::<{}>", tys.join(", "))
                };
                (
                    format!(
                        "{}{}({})",
                        self.expr(callee, 13),
                        turbofish,
                        args.join(", ")
                    ),
                    13,
                )
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
                ..
            } => {
                let args: Vec<String> = args.iter().map(|a| self.expr(a, 0)).collect();
                let turbofish = if type_args.is_empty() {
                    String::new()
                } else {
                    let tys: Vec<String> = type_args.iter().map(|t| self.ty(t)).collect();
                    format!("::<{}>", tys.join(", "))
                };
                (
                    format!(
                        "{}.{}{}({})",
                        self.expr(receiver, 13),
                        method,
                        turbofish,
                        args.join(", ")
                    ),
                    13,
                )
            }
            ExprKind::Field { base, field, .. } => {
                (format!("{}.{}", self.expr(base, 13), field), 13)
            }
            ExprKind::StructLit { name, fields, .. } => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, self.expr(&f.value, 0)))
                    .collect();
                (format!("{} {{ {} }}", name, fields.join(", ")), 14)
            }
            ExprKind::Match { scrutinee, arms } => {
                let mut text = format!("match {} {{\n", self.expr(scrutinee, 0));
                for arm in arms {
                    text.push_str(&format!(
                        "{}    {} => {},\n",
                        " ".repeat(self.indent),
                        self.pattern(&arm.pattern),
                        self.expr(&arm.body, 0)
                    ));
                }
                text.push_str(&format!("{}}}", " ".repeat(self.indent)));
                (text, 14)
            }
            ExprKind::If {
                cond,
                then_block,
                else_expr,
            } => {
                let mut text = format!(
                    "if {} {}",
                    self.expr(cond, 0),
                    self.inline_block(then_block)
                );
                if let Some(else_expr) = else_expr {
                    text.push_str(" else ");
                    text.push_str(&self.expr(else_expr, 0));
                }
                (text, 14)
            }
            ExprKind::While { cond, body } => (
                format!("while {} {}", self.expr(cond, 0), self.inline_block(body)),
                14,
            ),
            ExprKind::Block(block) => (self.inline_block(block), 14),
            ExprKind::Borrow { mutable, expr } => (
                format!(
                    "&{}{}",
                    if *mutable { "mut " } else { "" },
                    self.expr(expr, 12)
                ),
                12,
            ),
            ExprKind::Deref(expr) => (format!("*{}", self.expr(expr, 12)), 12),
            ExprKind::Cast { expr, ty } => {
                (format!("{} as {}", self.expr(expr, 12), self.ty(ty)), 12)
            }
            ExprKind::Return(value) => (
                match value {
                    Some(value) => format!("return {}", self.expr(value, 0)),
                    None => "return".into(),
                },
                0,
            ),
            ExprKind::Break => ("break".into(), 0),
            ExprKind::Continue => ("continue".into(), 0),
        };
        if prec < parent {
            format!("({text})")
        } else {
            text
        }
    }

    fn inline_block(&self, block: &Block) -> String {
        let mut text = String::from("{\n");
        for stmt in &block.stmts {
            let stmt_text = match &stmt.kind {
                StmtKind::Let {
                    mutable,
                    name,
                    ty,
                    init,
                    ..
                } => {
                    let ty = ty.as_ref().map(|t| format!(": {}", self.ty(t))).unwrap_or_default();
                    format!(
                        "{}let {}{}{} = {};",
                        " ".repeat(self.indent + 4),
                        if *mutable { "mut " } else { "" },
                        name,
                        ty,
                        self.expr(init, 0)
                    )
                }
                StmtKind::Expr(expr) => format!(
                    "{}{}{}",
                    " ".repeat(self.indent + 4),
                    self.expr(expr, 0),
                    if is_block_like(expr) { "" } else { ";" }
                ),
            };
            text.push_str(&stmt_text);
            text.push('\n');
        }
        if let Some(tail) = &block.tail {
            text.push_str(&format!(
                "{}{}\n",
                " ".repeat(self.indent + 4),
                self.expr(tail, 0)
            ));
        }
        text.push_str(&format!("{}}}", " ".repeat(self.indent)));
        text
    }

    fn pattern(&self, pattern: &Pattern) -> String {
        match &pattern.kind {
            PatternKind::Wildcard => "_".into(),
            PatternKind::Ident(name) => name.clone(),
            PatternKind::Literal(literal) => match literal {
                PatternLiteral::Int(value, _) => value.to_string(),
                PatternLiteral::Bool(value) => value.to_string(),
                PatternLiteral::Str(value) => format!("{value:?}"),
            },
            PatternKind::TupleStruct { name, args, .. } => {
                let args: Vec<String> = args.iter().map(|p| self.pattern(p)).collect();
                format!("{}({})", name, args.join(", "))
            }
            PatternKind::Struct { name, fields, .. } => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|(field, _, pat)| format!("{}: {}", field, self.pattern(pat)))
                    .collect();
                format!("{} {{ {} }}", name, fields.join(", "))
            }
            PatternKind::Ref { mutable, inner } => {
                if *mutable {
                    format!("&mut {}", self.pattern(inner))
                } else {
                    format!("&{}", self.pattern(inner))
                }
            }
        }
    }
}

fn bin_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 2,
        BinOp::And => 3,
        BinOp::BitOr => 4,
        BinOp::BitXor => 5,
        BinOp::BitAnd => 6,
        BinOp::Eq | BinOp::Ne => 7,
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 8,
        BinOp::Shl | BinOp::Shr => 9,
        BinOp::Add | BinOp::Sub => 10,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 11,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(src: &str) -> String {
        let formatted = format_source(src).unwrap();
        aster_parse::parse_file("formatted.aster", &formatted).unwrap();
        formatted
    }

    #[test]
    fn formats_functions_and_structs() {
        let text = roundtrip(
            "struct P{x:i32,y:i32}\nfn add(a:i32,b:i32)->i32{a+b}\n",
        );
        assert!(text.contains("struct P {"));
        assert!(text.contains("fn add(a: i32, b: i32) -> i32 {"));
        assert!(text.contains("a + b"));
    }

    #[test]
    fn formats_control_flow() {
        let text = roundtrip(
            "fn main()->i32{let mut x=0;while x<3{x=x+1;}if x==3{x}else{0}}",
        );
        assert!(text.contains("while"));
        assert!(text.contains("if"));
    }

    #[test]
    fn formats_enums_traits_impls() {
        let text = roundtrip(
            "enum E<T>{A,B(T)}\ntrait S{fn s(self)->i32;}\nimpl S for E<i32>{fn s(self)->i32{1}}",
        );
        assert!(text.contains("enum E<T>"));
        assert!(text.contains("trait S"));
        assert!(text.contains("impl S for E<i32>"));
    }

    #[test]
    fn formatter_is_idempotent() {
        let once = roundtrip("fn main()->i32{1+2*3}");
        let twice = format_source(&once).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn formatting_invalid_source_fails_cleanly() {
        assert!(format_source("fn main(").is_err());
    }
}
