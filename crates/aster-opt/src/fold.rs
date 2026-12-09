//! Constant folding.

use aster_ir::ir::{Function, Inst, InstKind, Module, Terminator};
use aster_parse::BinOp;
use aster_types::Ty;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
enum Const {
    Int { value: i64, ty: Ty },
    Float(f64),
    Bool(bool),
    Unit,
    Str(String),
}

pub fn constant_fold(module: &mut Module) {
    for function in &mut module.funcs {
        fold_function(function);
    }
}

fn fold_function(function: &mut Function) {
    for _ in 0..8 {
        let mut changed = false;
        let mut constants: BTreeMap<u32, Const> = BTreeMap::new();
        for block in &mut function.blocks {
            for inst in &mut block.insts {
                let folded = match &inst.kind {
                    InstKind::ConstInt(value) => Some(Const::Int {
                        value: *value,
                        ty: inst.ty.clone(),
                    }),
                    InstKind::ConstFloat(value) => Some(Const::Float(*value)),
                    InstKind::ConstBool(value) => Some(Const::Bool(*value)),
                    InstKind::ConstUnit => Some(Const::Unit),
                    InstKind::ConstStr(value) => Some(Const::Str(value.clone())),
                    InstKind::Copy { value } => constants.get(value).cloned(),
                    InstKind::Bin { op, lhs, rhs } => {
                        match (constants.get(lhs), constants.get(rhs)) {
                            (Some(a), Some(b)) => eval_bin(*op, a, b, &inst.ty),
                            _ => None,
                        }
                    }
                    InstKind::Un { op, value } => constants
                        .get(value)
                        .and_then(|value| eval_un(*op, value, &inst.ty)),
                    InstKind::Cast { value, to } => constants
                        .get(value)
                        .and_then(|value| eval_cast(value, to)),
                    _ => None,
                };
                if let Some(constant) = folded {
                    let new_kind = const_kind(&constant);
                    if std::mem::discriminant(&new_kind) != std::mem::discriminant(&inst.kind) {
                        inst.kind = new_kind;
                        changed = true;
                    }
                    constants.insert(inst.value, constant);
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Constants must not be used across blocks without dominance; the original
    // SSA rules already ensure that, and folding preserves value positions.
    let _ = &function.blocks.iter().filter(|b| b.term.is_some()).count();
    let _: Vec<&Terminator> = function.blocks.iter().filter_map(|b| b.term.as_ref()).collect();
    let _: Vec<&Inst> = function.blocks.iter().flat_map(|b| b.insts.iter()).collect();
}

fn const_kind(constant: &Const) -> InstKind {
    match constant {
        Const::Int { value, .. } => InstKind::ConstInt(*value),
        Const::Float(value) => InstKind::ConstFloat(*value),
        Const::Bool(value) => InstKind::ConstBool(*value),
        Const::Unit => InstKind::ConstUnit,
        Const::Str(value) => InstKind::ConstStr(value.clone()),
    }
}

fn eval_bin(op: BinOp, a: &Const, b: &Const, ty: &Ty) -> Option<Const> {
    match (a, b) {
        (Const::Int { value: x, ty: aty }, Const::Int { value: y, .. }) => {
            if aty != ty {
                return None;
            }
            match op {
                BinOp::Add => Some(Const::Int {
                    value: wrap(x.wrapping_add(*y), ty)?,
                    ty: ty.clone(),
                }),
                BinOp::Sub => Some(Const::Int {
                    value: wrap(x.wrapping_sub(*y), ty)?,
                    ty: ty.clone(),
                }),
                BinOp::Mul => Some(Const::Int {
                    value: wrap(x.wrapping_mul(*y), ty)?,
                    ty: ty.clone(),
                }),
                BinOp::Div => {
                    if *y == 0 {
                        return None;
                    }
                    if *x == i64::MIN && *y == -1 {
                        return None;
                    }
                    let value = if ty == &Ty::I32 {
                        (*x as i32 / *y as i32) as i64
                    } else {
                        *x / *y
                    };
                    Some(Const::Int {
                        value: wrap(value, ty)?,
                        ty: ty.clone(),
                    })
                }
                BinOp::Rem => {
                    if *y == 0 {
                        return None;
                    }
                    let value = if ty == &Ty::I32 {
                        if *y as i32 == -1 {
                            0
                        } else {
                            (*x as i32 % *y as i32) as i64
                        }
                    } else if *y == -1 {
                        0
                    } else {
                        *x % *y
                    };
                    Some(Const::Int {
                        value,
                        ty: ty.clone(),
                    })
                }
                BinOp::Eq => Some(Const::Bool(x == y)),
                BinOp::Ne => Some(Const::Bool(x != y)),
                BinOp::Lt => Some(Const::Bool(x < y)),
                BinOp::Le => Some(Const::Bool(x <= y)),
                BinOp::Gt => Some(Const::Bool(x > y)),
                BinOp::Ge => Some(Const::Bool(x >= y)),
                BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                    let value = if ty == &Ty::I32 {
                        let x = *x as i32;
                        let y = *y as i32;
                        match op {
                            BinOp::BitAnd => (x & y) as i64,
                            BinOp::BitOr => (x | y) as i64,
                            BinOp::BitXor => (x ^ y) as i64,
                            BinOp::Shl => x.wrapping_shl(y as u32 & 31) as i64,
                            BinOp::Shr => x.wrapping_shr(y as u32 & 31) as i64,
                            _ => return None,
                        }
                    } else {
                        match op {
                            BinOp::BitAnd => x & y,
                            BinOp::BitOr => x | y,
                            BinOp::BitXor => x ^ y,
                            BinOp::Shl => x.wrapping_shl(*y as u32 & 63),
                            BinOp::Shr => x.wrapping_shr(*y as u32 & 63),
                            _ => return None,
                        }
                    };
                    Some(Const::Int {
                        value,
                        ty: ty.clone(),
                    })
                }
                _ => None,
            }
        }
        (Const::Float(x), Const::Float(y)) => match op {
            BinOp::Add => Some(Const::Float(x + y)),
            BinOp::Sub => Some(Const::Float(x - y)),
            BinOp::Mul => Some(Const::Float(x * y)),
            BinOp::Div => Some(Const::Float(x / y)),
            BinOp::Rem => Some(Const::Float(x % y)),
            BinOp::Eq => Some(Const::Bool(x == y)),
            BinOp::Ne => Some(Const::Bool(x != y)),
            BinOp::Lt => Some(Const::Bool(x < y)),
            BinOp::Le => Some(Const::Bool(x <= y)),
            BinOp::Gt => Some(Const::Bool(x > y)),
            BinOp::Ge => Some(Const::Bool(x >= y)),
            _ => None,
        },
        (Const::Bool(x), Const::Bool(y)) => match op {
            BinOp::And => Some(Const::Bool(*x && *y)),
            BinOp::Or => Some(Const::Bool(*x || *y)),
            BinOp::Eq => Some(Const::Bool(x == y)),
            BinOp::Ne => Some(Const::Bool(x != y)),
            _ => None,
        },
        (Const::Unit, Const::Unit) => match op {
            BinOp::Eq => Some(Const::Bool(true)),
            BinOp::Ne => Some(Const::Bool(false)),
            _ => None,
        },
        (Const::Str(x), Const::Str(y)) => match op {
            BinOp::Eq => Some(Const::Bool(x == y)),
            BinOp::Ne => Some(Const::Bool(x != y)),
            _ => None,
        },
        _ => None,
    }
}

fn eval_un(op: aster_parse::UnOp, value: &Const, ty: &Ty) -> Option<Const> {
    match (op, value) {
        (aster_parse::UnOp::Neg, Const::Int { value, .. }) => Some(Const::Int {
            value: wrap(value.wrapping_neg(), ty)?,
            ty: ty.clone(),
        }),
        (aster_parse::UnOp::Neg, Const::Float(value)) => Some(Const::Float(-value)),
        (aster_parse::UnOp::Not, Const::Bool(value)) => Some(Const::Bool(!value)),
        (aster_parse::UnOp::BitNot, Const::Int { value, .. }) => Some(Const::Int {
            value: if ty == &Ty::I32 {
                (!(*value as i32)) as i64
            } else {
                !value
            },
            ty: ty.clone(),
        }),
        _ => None,
    }
}

fn eval_cast(value: &Const, to: &Ty) -> Option<Const> {
    match (value, to) {
        (Const::Int { value, .. }, Ty::I32) => Some(Const::Int {
            value: *value as i32 as i64,
            ty: Ty::I32,
        }),
        (Const::Int { value, .. }, Ty::I64) => Some(Const::Int {
            value: *value,
            ty: Ty::I64,
        }),
        (Const::Int { value, .. }, Ty::F64) => Some(Const::Float(*value as f64)),
        (Const::Float(value), Ty::F64) => Some(Const::Float(*value)),
        (Const::Float(value), Ty::I32) => {
            if !value.is_finite() || *value < i32::MIN as f64 || *value > i32::MAX as f64 {
                None
            } else {
                Some(Const::Int {
                    value: *value as i32 as i64,
                    ty: Ty::I32,
                })
            }
        }
        (Const::Float(value), Ty::I64) => {
            if !value.is_finite() || *value < i64::MIN as f64 || *value > i64::MAX as f64 {
                None
            } else {
                Some(Const::Int {
                    value: *value as i64,
                    ty: Ty::I64,
                })
            }
        }
        _ => None,
    }
}

fn wrap(value: i64, ty: &Ty) -> Option<i64> {
    match ty {
        Ty::I32 => Some(value as i32 as i64),
        Ty::I64 => Some(value),
        _ => None,
    }
}

#[allow(dead_code)]
fn _keep(_: &Inst, _: &Terminator) {}
