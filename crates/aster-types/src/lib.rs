//! Type checking, monomorphization, traits, and exhaustiveness for Aster.

pub mod check;
pub mod resolve;
pub mod traits;
pub mod ty;
pub mod typed;
pub mod unify;

pub use check::{check, CheckOptions};
pub use ty::{
    Ty, TyEnumDef, TyField, TyImpl, TyStructDef, TyVariant,
};
pub use typed::{
    FnOrigin, TArm, TBlock, TExpr, TExprKind, TPattern, TPatternKind, TStmt, TStmtKind, TypedFn,
    TypedParam, TypedProgram, VarId,
};
