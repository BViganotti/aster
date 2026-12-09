//! Single-block function inlining.

use aster_ir::ir::{Function, Inst, InstKind, Module, Terminator, ValueId};
use std::collections::BTreeMap;

pub const MAX_INLINE_INSTS: usize = 96;
pub const MAX_INLINE_ROUNDS: usize = 12;

pub fn inline(module: &mut Module) {
    for _ in 0..MAX_INLINE_ROUNDS {
        let snapshot = module.clone();
        let mut changed = false;
        for function in &mut module.funcs {
            if inline_calls_in(function, &snapshot) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn inline_calls_in(caller: &mut Function, module: &Module) -> bool {
    let mut changed = false;
    let mut index = 0;
    while index < caller.blocks.len() {
        let mut i = 0;
        while i < caller.blocks[index].insts.len() {
            let call = caller.blocks[index].insts[i].clone();
            let (func, args, result, ty) = match &call.kind {
                InstKind::Call { func, args } if !func.starts_with('@') => {
                    (func.clone(), args.clone(), call.value, call.ty.clone())
                }
                _ => {
                    i += 1;
                    continue;
                }
            };
            if func == caller.key {
                i += 1;
                continue;
            }
            let Some(callee) = module.func(&func) else {
                i += 1;
                continue;
            };
            if callee.key == caller.key || callee.blocks.len() != 1 {
                i += 1;
                continue;
            }
            let block = &callee.blocks[0];
            if block.insts.len() > MAX_INLINE_INSTS
                || block.insts.iter().any(|inst| matches!(inst.kind, InstKind::Phi { .. }))
                || block.insts.iter().any(|inst| matches!(&inst.kind, InstKind::Call { func, .. } if func == &callee.key))
            {
                i += 1;
                continue;
            }
            if callee.params.len() != args.len() {
                i += 1;
                continue;
            }
            let return_value = match &block.term {
                Some(Terminator::Return(value)) => value.clone(),
                _ => {
                    i += 1;
                    continue;
                }
            };
            if return_value.is_none() && ty != aster_types::Ty::Unit {
                i += 1;
                continue;
            }
            let mut map: BTreeMap<ValueId, ValueId> = BTreeMap::new();
            for (param, arg) in callee.params.iter().zip(&args) {
                map.insert(*param, *arg);
            }
            let mut cloned = Vec::new();
            for inst in &block.insts {
                let new_value = caller.values.len() as ValueId;
                caller.values.push(inst.ty.clone());
                map.insert(inst.value, new_value);
                let mut new_inst = inst.clone();
                new_inst.value = new_value;
                new_inst.kind = remap_kind(&inst.kind, &map);
                cloned.push(new_inst);
            }
            let replacement = return_value
                .as_ref()
                .and_then(|value| map.get(value).copied());
            let old_insts = std::mem::take(&mut caller.blocks[index].insts);
            let mut new_insts = Vec::with_capacity(old_insts.len() + cloned.len());
            for (pos, inst) in old_insts.into_iter().enumerate() {
                if pos == i {
                    if replacement.is_some() {
                        new_insts.extend(std::mem::take(&mut cloned));
                    } else {
                        let unit = Inst {
                            value: result,
                            kind: InstKind::ConstUnit,
                            ty: aster_types::Ty::Unit,
                            span: inst.span,
                        };
                        new_insts.extend(std::mem::take(&mut cloned));
                        new_insts.push(unit);
                    }
                } else {
                    new_insts.push(inst);
                }
            }
            caller.blocks[index].insts = new_insts;
            if let Some(replacement) = replacement {
                replace_uses(caller, result, replacement);
            }
            changed = true;
            // Restart this block scan; indices are stable enough for a fresh
            // pass and the loop is bounded by the instruction budget.
            i += 1;
        }
        index += 1;
    }
    changed
}

fn remap_kind(kind: &InstKind, map: &BTreeMap<ValueId, ValueId>) -> InstKind {
    let map_value = |value: ValueId| map.get(&value).copied().unwrap_or(value);
    let mut kind = kind.clone();
    match &mut kind {
        InstKind::Bin { lhs, rhs, .. } => {
            *lhs = map_value(*lhs);
            *rhs = map_value(*rhs);
        }
        InstKind::Un { value, .. }
        | InstKind::Cast { value, .. }
        | InstKind::Copy { value } => *value = map_value(*value),
        InstKind::Call { args, .. } => {
            for arg in args {
                *arg = map_value(*arg);
            }
        }
        InstKind::AddrOffset { base, .. } => *base = map_value(*base),
        InstKind::Load { ptr, .. } => *ptr = map_value(*ptr),
        InstKind::Store { ptr, value } => {
            *ptr = map_value(*ptr);
            *value = map_value(*value);
        }
        InstKind::EnumTag { base } => *base = map_value(*base),
        InstKind::SetTag { base, .. } => *base = map_value(*base),
        InstKind::Phi { incoming } => {
            for (_, value) in incoming {
                *value = map_value(*value);
            }
        }
        _ => {}
    }
    kind
}

fn replace_uses(function: &mut Function, from: ValueId, to: ValueId) {
    for block in &mut function.blocks {
        for inst in &mut block.insts {
            inst.kind.replace_uses(from, to);
        }
        match &mut block.term {
            Some(Terminator::CondBranch { cond, .. }) => {
                if *cond == from {
                    *cond = to;
                }
            }
            Some(Terminator::Return(Some(value))) => {
                if *value == from {
                    *value = to;
                }
            }
            _ => {}
        }
    }
}
