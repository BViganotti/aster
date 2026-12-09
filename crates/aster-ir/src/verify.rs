//! IR verifier. Runs after construction and after every optimizer pass.

use crate::dom::compute;
use crate::ir::*;
use aster_types::Ty;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError {
    pub function: String,
    pub block: Option<BlockId>,
    pub message: String,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.block {
            Some(block) => write!(
                f,
                "{}: bb{}: {}",
                self.function, block, self.message
            ),
            None => write!(f, "{}: {}", self.function, self.message),
        }
    }
}

pub fn verify(module: &Module) -> Result<(), VerifyError> {
    let keys: BTreeSet<&str> = module.funcs.iter().map(|f| f.key.as_str()).collect();
    if keys.len() != module.funcs.len() {
        return Err(VerifyError {
            function: "<module>".into(),
            block: None,
            message: "duplicate function key".into(),
        });
    }
    let functions: BTreeMap<&str, &Function> =
        module.funcs.iter().map(|f| (f.key.as_str(), f)).collect();
    for function in &module.funcs {
        verify_function(function, &keys, &functions)?;
    }
    if let Some(entry) = &module.entry {
        if !keys.contains(entry.as_str()) {
            return Err(VerifyError {
                function: "<module>".into(),
                block: None,
                message: format!("entry function `{entry}` does not exist"),
            });
        }
    }
    Ok(())
}

fn err(function: &Function, block: Option<BlockId>, message: impl Into<String>) -> VerifyError {
    VerifyError {
        function: function.key.clone(),
        block,
        message: message.into(),
    }
}

fn verify_function(
    function: &Function,
    keys: &BTreeSet<&str>,
    functions: &BTreeMap<&str, &Function>,
) -> Result<(), VerifyError> {
    if function.blocks.is_empty() {
        return Err(err(function, None, "function has no blocks"));
    }
    if function.entry as usize >= function.blocks.len() {
        return Err(err(function, None, "entry block is out of range"));
    }
    let mut defined: BTreeSet<ValueId> = BTreeSet::new();
    for param in &function.params {
        if *param as usize >= function.values.len() {
            return Err(err(function, None, "parameter value out of range"));
        }
        if !defined.insert(*param) {
            return Err(err(function, None, "duplicate parameter value"));
        }
    }
    if function.ret != Ty::Unit && function.ret != Ty::Never {
        // Non-unit returns must be produced by a Return instruction.
    }
    let dom = compute(function);
    let mut preds: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
    for block in &function.blocks {
        for succ in block.successors() {
            preds.entry(succ).or_default().push(block.id);
        }
    }

    let mut definitions: BTreeMap<ValueId, (BlockId, usize)> = BTreeMap::new();
    for param in &function.params {
        definitions.insert(*param, (function.entry, 0));
    }
    for block in &function.blocks {
        for (index, inst) in block.insts.iter().enumerate() {
            if inst.value as usize >= function.values.len() {
                return Err(err(function, Some(block.id), "value id out of range"));
            }
            if definitions.contains_key(&inst.value) {
                return Err(err(
                    function,
                    Some(block.id),
                    format!("value v{} is defined twice", inst.value),
                ));
            }
            definitions.insert(inst.value, (block.id, index));
        }
    }

    for block in &function.blocks {
        let reachable = dom.reachable.contains(&block.id);
        match &block.term {
            None => {
                if reachable {
                    return Err(err(function, Some(block.id), "reachable block has no terminator"));
                }
            }
            Some(Terminator::Jump(target)) => {
                if *target as usize >= function.blocks.len() {
                    return Err(err(function, Some(block.id), "jump target out of range"));
                }
            }
            Some(Terminator::CondBranch {
                cond,
                then_block,
                else_block,
            }) => {
                if *then_block as usize >= function.blocks.len()
                    || *else_block as usize >= function.blocks.len()
                {
                    return Err(err(function, Some(block.id), "branch target out of range"));
                }
                let ty = function
                    .value_ty(*cond)
                    .ok_or_else(|| err(function, Some(block.id), "branch condition value missing"))?;
                if ty != &Ty::Bool {
                    return Err(err(
                        function,
                        Some(block.id),
                        "branch condition is not bool",
                    ));
                }
                check_use(
                    function,
                    &definitions,
                    &dom,
                    block.id,
                    block.insts.len(),
                    *cond,
                )?;
            }
            Some(Terminator::Return(value)) => {
                match (value, &function.ret) {
                    (Some(value), ret) => {
                        check_use(
                            function,
                            &definitions,
                            &dom,
                            block.id,
                            block.insts.len(),
                            *value,
                        )?;
                        if ret == &Ty::Unit {
                            // Returning a unit value is allowed but unusual.
                        } else {
                            let ty = function.value_ty(*value).ok_or_else(|| {
                                err(function, Some(block.id), "return value missing")
                            })?;
                            if ty != ret {
                                return Err(err(
                                    function,
                                    Some(block.id),
                                    format!(
                                        "return type {} does not match function type {}",
                                        ty.display_name(),
                                        ret.display_name()
                                    ),
                                ));
                            }
                        }
                    }
                    (None, Ty::Unit) | (None, Ty::Never) => {}
                    (None, ret) => {
                        return Err(err(
                            function,
                            Some(block.id),
                            format!(
                                "return without a value in a function returning {}",
                                ret.display_name()
                            ),
                        ))
                    }
                }
            }
            Some(Terminator::Unreachable) => {}
        }

        for (index, inst) in block.insts.iter().enumerate() {
            if !matches!(inst.kind, InstKind::Phi { .. }) {
                for value in inst.kind.uses() {
                    check_use(function, &definitions, &dom, block.id, index, value)?;
                }
            }
            verify_inst(function, block, index, inst, keys, functions)?;
        }
        if let Some(Terminator::CondBranch { cond, .. }) = &block.term {
            let _ = cond;
        }
        // Phi predecessor coverage.
        for inst in &block.insts {
            if let InstKind::Phi { incoming } = &inst.kind {
                if !reachable {
                    continue;
                }
                let expected = preds.get(&block.id).cloned().unwrap_or_default();
                let mut seen = BTreeSet::new();
                for (pred, value) in incoming {
                    if !expected.contains(pred) {
                        return Err(err(
                            function,
                            Some(block.id),
                            format!("phi references non-predecessor bb{pred}"),
                        ));
                    }
                    if !seen.insert(*pred) {
                        return Err(err(
                            function,
                            Some(block.id),
                            format!("duplicate phi incoming from bb{pred}"),
                        ));
                    }
                    let ty = function
                        .value_ty(*value)
                        .ok_or_else(|| err(function, Some(block.id), "phi value missing"))?;
                    if ty != &inst.ty {
                        return Err(err(
                            function,
                            Some(block.id),
                            "phi incoming type does not match phi type",
                        ));
                    }
                    let (def_block, def_index) = definitions.get(value).copied().ok_or_else(|| {
                        err(function, Some(block.id), "phi uses undefined value")
                    })?;
                    if def_block == *pred {
                        // Defined in the predecessor block.
                    } else if !dom.dominates(def_block, *pred) {
                        return Err(err(
                            function,
                            Some(block.id),
                            "phi incoming value does not dominate predecessor",
                        ));
                    }
                    let _ = def_index;
                }
                if seen.len() != expected.len() {
                    return Err(err(
                        function,
                        Some(block.id),
                        "phi does not cover every predecessor",
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_use(
    function: &Function,
    definitions: &BTreeMap<ValueId, (BlockId, usize)>,
    dom: &crate::dom::Dominators,
    block: BlockId,
    index: usize,
    value: ValueId,
) -> Result<(), VerifyError> {
    let (def_block, def_index) = definitions
        .get(&value)
        .copied()
        .ok_or_else(|| err(function, Some(block), format!("use of undefined v{value}")))?;
    if def_block == block {
        if def_index >= index {
            return Err(err(
                function,
                Some(block),
                format!("v{value} used before its definition"),
            ));
        }
    } else if dom.reachable.contains(&block) && !dom.dominates(def_block, block) {
        return Err(err(
            function,
            Some(block),
            format!("v{value} does not dominate its use in bb{block}"),
        ));
    }
    Ok(())
}

fn verify_inst(
    function: &Function,
    block: &Block,
    index: usize,
    inst: &Inst,
    keys: &BTreeSet<&str>,
    functions: &BTreeMap<&str, &Function>,
) -> Result<(), VerifyError> {
    let ty = |value: ValueId| function.value_ty(value);
    let same = |value: ValueId, expected: &Ty| ty(value) == Some(expected);
    let number = matches!(inst.ty, Ty::I32 | Ty::I64 | Ty::F64);
    match &inst.kind {
        InstKind::ConstInt(value) => {
            if !matches!(inst.ty, Ty::I32 | Ty::I64) {
                return Err(err(function, Some(block.id), "integer constant type"));
            }
            if inst.ty == Ty::I32 && i32::try_from(*value).is_err() {
                return Err(err(function, Some(block.id), "i32 constant out of range"));
            }
        }
        InstKind::ConstFloat(_) => {
            if inst.ty != Ty::F64 {
                return Err(err(function, Some(block.id), "float constant type"));
            }
        }
        InstKind::ConstBool(_) => {
            if inst.ty != Ty::Bool {
                return Err(err(function, Some(block.id), "bool constant type"));
            }
        }
        InstKind::ConstUnit => {
            if inst.ty != Ty::Unit {
                return Err(err(function, Some(block.id), "unit constant type"));
            }
        }
        InstKind::ConstStr(_) => {
            if inst.ty != Ty::Str {
                return Err(err(function, Some(block.id), "string constant type"));
            }
        }
        InstKind::Bin { op, lhs, rhs } => {
            let lt = ty(*lhs).ok_or_else(|| err(function, Some(block.id), "bin lhs missing"))?;
            let rt = ty(*rhs).ok_or_else(|| err(function, Some(block.id), "bin rhs missing"))?;
            if lt != rt {
                return Err(err(
                    function,
                    Some(block.id),
                    "binary operands have different types",
                ));
            }
            match op {
                aster_parse::BinOp::Add
                | aster_parse::BinOp::Sub
                | aster_parse::BinOp::Mul
                | aster_parse::BinOp::Div
                | aster_parse::BinOp::Rem => {
                    if !number || &inst.ty != lt {
                        return Err(err(function, Some(block.id), "arithmetic type mismatch"));
                    }
                }
                aster_parse::BinOp::Eq | aster_parse::BinOp::Ne => {
                    if inst.ty != Ty::Bool {
                        return Err(err(function, Some(block.id), "comparison result must be bool"));
                    }
                    if !matches!(
                        lt,
                        Ty::I32 | Ty::I64 | Ty::F64 | Ty::Bool | Ty::Unit | Ty::Str
                    ) {
                        return Err(err(function, Some(block.id), "equality operand type"));
                    }
                }
                aster_parse::BinOp::Lt
                | aster_parse::BinOp::Le
                | aster_parse::BinOp::Gt
                | aster_parse::BinOp::Ge => {
                    if inst.ty != Ty::Bool || !lt.is_numeric() {
                        return Err(err(function, Some(block.id), "ordering type mismatch"));
                    }
                }
                aster_parse::BinOp::And | aster_parse::BinOp::Or => {
                    if inst.ty != Ty::Bool || lt != &Ty::Bool {
                        return Err(err(function, Some(block.id), "logical type mismatch"));
                    }
                }
                aster_parse::BinOp::BitAnd
                | aster_parse::BinOp::BitOr
                | aster_parse::BinOp::BitXor
                | aster_parse::BinOp::Shl
                | aster_parse::BinOp::Shr => {
                    if !lt.is_integer() || &inst.ty != lt {
                        return Err(err(function, Some(block.id), "bitwise type mismatch"));
                    }
                }
            }
        }
        InstKind::Un { op, value } => {
            let vt = ty(*value).ok_or_else(|| err(function, Some(block.id), "unary value missing"))?;
            match op {
                aster_parse::UnOp::Neg => {
                    if !vt.is_numeric() || &inst.ty != vt {
                        return Err(err(function, Some(block.id), "negate type mismatch"));
                    }
                }
                aster_parse::UnOp::Not => {
                    if vt != &Ty::Bool || inst.ty != Ty::Bool {
                        return Err(err(function, Some(block.id), "not type mismatch"));
                    }
                }
                aster_parse::UnOp::BitNot => {
                    if !vt.is_integer() || &inst.ty != vt {
                        return Err(err(function, Some(block.id), "bitnot type mismatch"));
                    }
                }
                aster_parse::UnOp::Deref => {
                    return Err(err(
                        function,
                        Some(block.id),
                        "deref must be lowered to a load",
                    ))
                }
            }
        }
        InstKind::Cast { value, to } => {
            let vt = ty(*value).ok_or_else(|| err(function, Some(block.id), "cast value missing"))?;
            if !vt.is_numeric() || !to.is_numeric() {
                let ref_ok = match (vt, to) {
                    (
                        Ty::Ref {
                            mutable: true,
                            inner: a,
                        },
                        Ty::Ref {
                            mutable: false,
                            inner: b,
                        },
                    ) => a == b,
                    _ => false,
                };
                if !ref_ok {
                    return Err(err(function, Some(block.id), "cast type mismatch"));
                }
            }
            if &inst.ty != to {
                return Err(err(function, Some(block.id), "cast result type mismatch"));
            }
        }
        InstKind::Call { func, args } => {
            if func == "@src_len" {
                if !args.is_empty() || inst.ty != Ty::I32 {
                    return Err(err(function, Some(block.id), "src_len type mismatch"));
                }
            } else if func == "@src_byte" {
                if args.len() != 1 {
                    return Err(err(function, Some(block.id), "src_byte arity"));
                }
                let arg_ty = ty(args[0]).ok_or_else(|| {
                    err(function, Some(block.id), "src_byte argument missing")
                })?;
                if arg_ty != &Ty::I32 || inst.ty != Ty::I32 {
                    return Err(err(function, Some(block.id), "src_byte type mismatch"));
                }
            } else if let Some(_intrinsic) = intrinsic_ret(func) {
                if args.len() != 1 {
                    return Err(err(function, Some(block.id), "print arity"));
                }
                let arg_ty = ty(args[0]).ok_or_else(|| {
                    err(function, Some(block.id), "print argument missing")
                })?;
                let expected = intrinsic_arg(func).ok_or_else(|| {
                    err(function, Some(block.id), "unknown intrinsic")
                })?;
                if arg_ty != &expected || inst.ty != Ty::Unit {
                    return Err(err(function, Some(block.id), "print type mismatch"));
                }
            } else if !keys.contains(func.as_str()) {
                return Err(err(
                    function,
                    Some(block.id),
                    format!("call to unknown function `{func}`"),
                ));
            } else {
                let callee = functions[func.as_str()];
                if args.len() != callee.params.len() {
                    return Err(err(
                        function,
                        Some(block.id),
                        "call argument count mismatch",
                    ));
                }
                for (arg, param) in args.iter().zip(&callee.params) {
                    let arg_ty = ty(*arg).ok_or_else(|| {
                        err(function, Some(block.id), "call argument missing")
                    })?;
                    let param_ty = callee.value_ty(*param).ok_or_else(|| {
                        err(function, Some(block.id), "callee parameter type missing")
                    })?;
                    if arg_ty != param_ty {
                        return Err(err(
                            function,
                            Some(block.id),
                            format!(
                                "call argument type {} does not match parameter {}",
                                arg_ty.display_name(),
                                param_ty.display_name()
                            ),
                        ));
                    }
                }
                if &inst.ty != &callee.ret {
                    return Err(err(
                        function,
                        Some(block.id),
                        "call result type does not match callee return type",
                    ));
                }
            }
        }
        InstKind::Alloc { ty: alloc_ty, size } => {
            if *size == 0 || size % 8 != 0 {
                return Err(err(function, Some(block.id), "allocation size is not a slot multiple"));
            }
            match &inst.ty {
                Ty::Ref { inner, .. } => {
                    if inner.as_ref() != alloc_ty || *size != 8 {
                        return Err(err(function, Some(block.id), "slot allocation type mismatch"));
                    }
                }
                _ => {
                    if &inst.ty != alloc_ty
                        || !matches!(inst.ty, Ty::Struct(..) | Ty::Enum(..))
                    {
                        return Err(err(function, Some(block.id), "heap allocation type mismatch"));
                    }
                }
            }
        }
        InstKind::AddrOffset {
            base,
            offset,
            ty: field_ty,
        } => {
            let base_ty = ty(*base).ok_or_else(|| {
                err(function, Some(block.id), "address base missing")
            })?;
            if !matches!(base_ty, Ty::Struct(..) | Ty::Enum(..)) {
                return Err(err(function, Some(block.id), "address base is not an aggregate"));
            }
            if offset % 8 != 0 {
                return Err(err(function, Some(block.id), "unaligned field offset"));
            }
            match &inst.ty {
                Ty::Ref { inner, .. } if inner.as_ref() == field_ty => {}
                _ => return Err(err(function, Some(block.id), "address result type mismatch")),
            }
        }
        InstKind::Load { ptr, ty: load_ty } => {
            let ptr_ty = ty(*ptr).ok_or_else(|| err(function, Some(block.id), "load pointer missing"))?;
            if ptr_ty != &Ty::r#ref(true, load_ty.clone())
                && ptr_ty != &Ty::r#ref(false, load_ty.clone())
            {
                return Err(err(function, Some(block.id), "load pointer type mismatch"));
            }
            if same(*ptr, &Ty::Unit) || &inst.ty != load_ty {
                return Err(err(function, Some(block.id), "load result type mismatch"));
            }
        }
        InstKind::Store { ptr, value } => {
            let ptr_ty = ty(*ptr).ok_or_else(|| err(function, Some(block.id), "store pointer missing"))?;
            let value_ty = ty(*value).ok_or_else(|| err(function, Some(block.id), "store value missing"))?;
            let inner = match ptr_ty {
                Ty::Ref { inner, .. } => inner.as_ref(),
                _ => return Err(err(function, Some(block.id), "store pointer is not a reference")),
            };
            if inner != value_ty || inst.ty != Ty::Unit {
                return Err(err(function, Some(block.id), "store type mismatch"));
            }
        }
        InstKind::EnumTag { base } => {
            let base_ty = ty(*base).ok_or_else(|| err(function, Some(block.id), "tag base missing"))?;
            if !matches!(base_ty, Ty::Enum(..)) || inst.ty != Ty::I32 {
                return Err(err(function, Some(block.id), "enum tag type mismatch"));
            }
        }
        InstKind::SetTag { base, tag } => {
            let base_ty = ty(*base).ok_or_else(|| err(function, Some(block.id), "tag base missing"))?;
            if !matches!(base_ty, Ty::Enum(..)) || inst.ty != Ty::Unit {
                return Err(err(function, Some(block.id), "set tag type mismatch"));
            }
            let _ = tag;
        }
        InstKind::Copy { value } => {
            if !same(*value, &inst.ty) {
                return Err(err(function, Some(block.id), "copy type mismatch"));
            }
        }
        InstKind::Phi { incoming } => {
            for (_, value) in incoming {
                if !same(*value, &inst.ty) {
                    return Err(err(function, Some(block.id), "phi operand type mismatch"));
                }
            }
        }
    }
    let _ = index;
    Ok(())
}

fn intrinsic_ret(func: &str) -> Option<Ty> {
    match func {
        "@print_i32" | "@print_i64" | "@print_f64" | "@print_bool" | "@print_str"
        | "@print_unit" => Some(Ty::Unit),
        _ => None,
    }
}

fn intrinsic_arg(func: &str) -> Option<Ty> {
    match func {
        "@print_i32" => Some(Ty::I32),
        "@print_i64" => Some(Ty::I64),
        "@print_f64" => Some(Ty::F64),
        "@print_bool" => Some(Ty::Bool),
        "@print_str" => Some(Ty::Str),
        "@print_unit" => Some(Ty::Unit),
        _ => None,
    }
}
