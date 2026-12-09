//! A typed, monomorphic AST produced by the checker. Every generic parameter
//! has been substituted, every function call names a concrete function key,
//! and every expression carries its type.

use crate::ty::{Ty, TyEnumDef, TyImpl, TyStructDef};
use aster_lex::Span;
use aster_parse::{BinOp, SelfMode, UnOp};
use std::collections::BTreeMap;

pub type VarId = u32;

#[derive(Clone, Debug)]
pub struct TypedProgram {
    pub structs: BTreeMap<String, TyStructDef>,
    pub enums: BTreeMap<String, TyEnumDef>,
    pub funcs: Vec<TypedFn>,
    pub traits: Vec<String>,
    pub impls: Vec<TyImpl>,
    pub main: Option<String>,
}

impl TypedProgram {
    pub fn func(&self, key: &str) -> Option<&TypedFn> {
        self.funcs.iter().find(|f| f.key == key)
    }

    pub fn struct_def(&self, key: &str) -> Option<&TyStructDef> {
        self.structs.get(key)
    }

    pub fn enum_def(&self, key: &str) -> Option<&TyEnumDef> {
        self.enums.get(key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnOrigin {
    Free,
    Inherent,
    Trait,
}

#[derive(Clone, Debug)]
pub struct TypedFn {
    pub key: String,
    pub name: String,
    pub params: Vec<TypedParam>,
    pub ret: Ty,
    pub body: TBlock,
    pub span: Span,
    pub origin: FnOrigin,
    pub self_ty: Option<Ty>,
    pub trait_name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TypedParam {
    pub id: VarId,
    pub name: String,
    pub ty: Ty,
    pub self_mode: SelfMode,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TBlock {
    pub stmts: Vec<TStmt>,
    pub tail: Option<Box<TExpr>>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TStmt {
    pub kind: TStmtKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TStmtKind {
    Let {
        id: VarId,
        name: String,
        mutable: bool,
        ty: Ty,
        init: TExpr,
    },
    Expr(TExpr),
}

#[derive(Clone, Debug)]
pub struct TExpr {
    pub kind: TExprKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TExprKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Unit,
    Var(VarId),
    Unary {
        op: UnOp,
        expr: Box<TExpr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<TExpr>,
        rhs: Box<TExpr>,
    },
    Assign {
        target: Box<TExpr>,
        op: Option<BinOp>,
        value: Box<TExpr>,
    },
    Call {
        func: String,
        args: Vec<TExpr>,
    },
    StructLit {
        key: String,
        name: String,
        fields: Vec<(String, TExpr)>,
    },
    EnumLit {
        key: String,
        name: String,
        variant: usize,
        variant_name: String,
        fields: Vec<(String, TExpr)>,
    },
    Field {
        base: Box<TExpr>,
        field: String,
    },
    Borrow {
        mutable: bool,
        place: Box<TExpr>,
    },
    Deref(Box<TExpr>),
    Match {
        scrutinee: Box<TExpr>,
        arms: Vec<TArm>,
    },
    If {
        cond: Box<TExpr>,
        then_expr: Box<TExpr>,
        else_expr: Option<Box<TExpr>>,
    },
    While {
        cond: Box<TExpr>,
        body: TBlock,
    },
    Block(TBlock),
    Cast {
        expr: Box<TExpr>,
        to: Ty,
    },
    Return(Option<Box<TExpr>>),
    Break,
    Continue,
}

impl TBlock {
    pub fn ty(&self) -> Ty {
        self.tail
            .as_ref()
            .map_or(Ty::Unit, |expr| expr.ty.clone())
    }
}

#[derive(Clone, Debug)]
pub struct TArm {
    pub pattern: TPattern,
    pub body: TExpr,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TPattern {
    pub kind: TPatternKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TPatternKind {
    Wildcard,
    Binding(VarId),
    Int(i64),
    Bool(bool),
    Str(String),
    Enum {
        key: String,
        variant: usize,
        fields: Vec<TPattern>,
    },
    Struct {
        key: String,
        fields: Vec<(String, TPattern)>,
    },
    Ref {
        mutable: bool,
        inner: Box<TPattern>,
    },
}
