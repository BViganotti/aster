//! Dead-code elimination: remove unused pure instructions and unreachable
//! blocks (unreachable blocks are cleared in place so block ids stay stable).

use aster_ir::ir::{Function, InstKind, Module, Terminator};
use std::collections::BTreeSet;

pub fn dce(module: &mut Module) {
    for function in &mut module.funcs {
        eliminate(function);
    }
}

fn eliminate(function: &mut Function) {
    // Unreachable blocks.
    let mut reachable = BTreeSet::new();
    let mut stack = vec![function.entry];
    while let Some(block) = stack.pop() {
        if !reachable.insert(block) {
            continue;
        }
        if let Some(block) = function.blocks.get(block as usize) {
            for succ in block.successors() {
                stack.push(succ);
            }
        }
    }
    for block in &mut function.blocks {
        if !reachable.contains(&block.id) {
            block.insts.clear();
            block.term = Some(Terminator::Unreachable);
        }
    }

    // Iteratively drop pure instructions with no uses.
    loop {
        let mut used: BTreeSet<u32> = BTreeSet::new();
        for block in &function.blocks {
            for inst in &block.insts {
                for value in inst.kind.uses() {
                    used.insert(value);
                }
            }
            match &block.term {
                Some(Terminator::CondBranch { cond, .. }) => {
                    used.insert(*cond);
                }
                Some(Terminator::Return(Some(value))) => {
                    used.insert(*value);
                }
                _ => {}
            }
            for param in &function.params {
                used.insert(*param);
            }
        }
        let mut removed = false;
        for block in &mut function.blocks {
            let before = block.insts.len();
            block.insts.retain(|inst| {
                let unused = !used.contains(&inst.value);
                let removable = inst.kind.is_pure()
                    && !matches!(inst.kind, InstKind::Phi { .. } | InstKind::Copy { .. })
                    || matches!(inst.kind, InstKind::Copy { .. });
                !(unused && removable)
            });
            if block.insts.len() != before {
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
}
