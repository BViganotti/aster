//! Loop-invariant code motion.

use aster_ir::dom::{compute, natural_loops};
use aster_ir::ir::{Function, InstKind, Module};
use std::collections::{BTreeMap, BTreeSet};

pub fn licm(module: &mut Module) {
    for function in &mut module.funcs {
        hoist(function);
    }
}

fn hoist(function: &mut Function) {
    let dom = compute(function);
    let loops = natural_loops(function, &dom);
    for natural in loops {
        let Some(preheader) = natural.preheader else {
            continue;
        };
        for _ in 0..64 {
            let mut definitions: BTreeMap<u32, u32> = BTreeMap::new();
            for block in &function.blocks {
                for inst in &block.insts {
                    definitions.insert(inst.value, block.id);
                }
            }
            let mut hoisted = None;
            'outer: for block in &function.blocks {
                if !natural.blocks.contains(&block.id) {
                    continue;
                }
                for (index, inst) in block.insts.iter().enumerate() {
                    if !matches!(
                        inst.kind,
                        InstKind::ConstInt(_)
                            | InstKind::ConstFloat(_)
                            | InstKind::ConstBool(_)
                            | InstKind::ConstUnit
                            | InstKind::ConstStr(_)
                            | InstKind::Bin { .. }
                            | InstKind::Un { .. }
                            | InstKind::Cast { .. }
                            | InstKind::AddrOffset { .. }
                            | InstKind::Copy { .. }
                    ) {
                        continue;
                    }
                    let invariant = inst.kind.uses().iter().all(|value| {
                        definitions
                            .get(value)
                            .map(|def| !natural.blocks.contains(def))
                            .unwrap_or(true)
                    });
                    if invariant {
                        hoisted = Some((block.id, index));
                        break 'outer;
                    }
                }
            }
            let Some((block_id, index)) = hoisted else {
                break;
            };
            let inst = {
                let block = &mut function.blocks[block_id as usize];
                block.insts.remove(index)
            };
            if let Some(preheader) = function.blocks.get_mut(preheader as usize) {
                preheader.insts.push(inst);
            }
        }
        let _ = BTreeSet::<u32>::new();
    }
}
