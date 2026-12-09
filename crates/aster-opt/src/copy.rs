//! Copy propagation and trivial phi elimination.

use aster_ir::ir::{Function, InstKind, Module, Terminator};
use std::collections::BTreeMap;

pub fn copy_propagation(module: &mut Module) {
    for function in &mut module.funcs {
        propagate(function);
    }
}

fn propagate(function: &mut Function) {
    for _ in 0..16 {
        let mut alias: BTreeMap<u32, u32> = BTreeMap::new();
        for block in &function.blocks {
            for inst in &block.insts {
                match &inst.kind {
                    InstKind::Copy { value } => {
                        alias.insert(inst.value, *value);
                    }
                    InstKind::Phi { incoming } => {
                        let mut values = incoming.iter().map(|(_, v)| *v);
                        if let Some(first) = values.next() {
                            if values.all(|v| v == first) {
                                alias.insert(inst.value, first);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if alias.is_empty() {
            break;
        }
        let resolve = |mut value: u32| {
            let mut guard = 0;
            while let Some(next) = alias.get(&value) {
                if *next == value {
                    break;
                }
                value = *next;
                guard += 1;
                if guard > 1024 {
                    break;
                }
            }
            value
        };
        for block in &mut function.blocks {
            for inst in &mut block.insts {
                if matches!(inst.kind, InstKind::Copy { .. } | InstKind::Phi { .. }) {
                    continue;
                }
                rewrite_uses(&mut inst.kind, &resolve);
            }
            match &mut block.term {
                Some(Terminator::CondBranch { cond, .. }) => {
                    *cond = resolve(*cond);
                }
                Some(Terminator::Return(Some(value))) => {
                    *value = resolve(*value);
                }
                _ => {}
            }
            for inst in &mut block.insts {
                if let InstKind::Phi { incoming } = &mut inst.kind {
                    for (_, value) in incoming {
                        *value = resolve(*value);
                    }
                }
            }
            block.insts.retain(|inst| {
                !matches!(
                    inst.kind,
                    InstKind::Copy { .. } | InstKind::Phi { .. }
                ) || !alias.contains_key(&inst.value)
            });
        }
    }
}

fn rewrite_uses(kind: &mut InstKind, resolve: &impl Fn(u32) -> u32) {
    match kind {
        InstKind::Bin { lhs, rhs, .. } => {
            *lhs = resolve(*lhs);
            *rhs = resolve(*rhs);
        }
        InstKind::Un { value, .. }
        | InstKind::Cast { value, .. }
        | InstKind::Copy { value } => *value = resolve(*value),
        InstKind::Call { args, .. } => {
            for arg in args {
                *arg = resolve(*arg);
            }
        }
        InstKind::AddrOffset { base, .. } => *base = resolve(*base),
        InstKind::Load { ptr, .. } => *ptr = resolve(*ptr),
        InstKind::Store { ptr, value } => {
            *ptr = resolve(*ptr);
            *value = resolve(*value);
        }
        InstKind::EnumTag { base } => *base = resolve(*base),
        InstKind::SetTag { base, .. } => *base = resolve(*base),
        _ => {}
    }
}
