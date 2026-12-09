//! Dominator tree and natural-loop discovery.

use crate::ir::{BlockId, Function};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Default)]
pub struct Dominators {
    pub reachable: BTreeSet<BlockId>,
    pub idom: BTreeMap<BlockId, BlockId>,
    pub children: BTreeMap<BlockId, Vec<BlockId>>,
    pub postorder: Vec<BlockId>,
}

pub fn compute(function: &Function) -> Dominators {
    let n = function.blocks.len();
    let mut succs: Vec<Vec<BlockId>> = vec![Vec::new(); n];
    for block in &function.blocks {
        succs[block.id as usize] = block.successors();
    }
    // Reachability.
    let mut reachable = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(function.entry);
    reachable.insert(function.entry);
    while let Some(block) = queue.pop_front() {
        for succ in &succs[block as usize] {
            if reachable.insert(*succ) {
                queue.push_back(*succ);
            }
        }
    }
    // Reverse postorder.
    fn dfs(
        block: BlockId,
        succs: &[Vec<BlockId>],
        seen: &mut BTreeSet<BlockId>,
        post: &mut Vec<BlockId>,
    ) {
        if !seen.insert(block) {
            return;
        }
        if let Some(list) = succs.get(block as usize) {
            for succ in list {
                dfs(*succ, succs, seen, post);
            }
        }
        post.push(block);
    }
    let mut post = Vec::new();
    let mut seen = BTreeSet::new();
    dfs(function.entry, &succs, &mut seen, &mut post);
    let mut rpo = post.clone();
    rpo.reverse();

    let mut preds: Vec<Vec<BlockId>> = vec![Vec::new(); n];
    for block in &function.blocks {
        if !reachable.contains(&block.id) {
            continue;
        }
        for succ in &succs[block.id as usize] {
            if let Some(list) = preds.get_mut(*succ as usize) {
                list.push(block.id);
            }
        }
    }
    let all: BTreeSet<BlockId> = reachable.clone();
    let mut dom: BTreeMap<BlockId, BTreeSet<BlockId>> = BTreeMap::new();
    for block in &reachable {
        if *block == function.entry {
            let mut set = BTreeSet::new();
            set.insert(*block);
            dom.insert(*block, set);
        } else {
            dom.insert(*block, all.clone());
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for block in &rpo {
            if *block == function.entry {
                continue;
            }
            let mut new_set: Option<BTreeSet<BlockId>> = None;
            for pred in &preds[*block as usize] {
                if let Some(pred_dom) = dom.get(pred) {
                    new_set = Some(match new_set {
                        None => pred_dom.clone(),
                        Some(current) => current.intersection(pred_dom).copied().collect(),
                    });
                }
            }
            let mut new_set = new_set.unwrap_or_default();
            new_set.insert(*block);
            if dom.get(block) != Some(&new_set) {
                dom.insert(*block, new_set);
                changed = true;
            }
        }
    }
    let mut idom = BTreeMap::new();
    for block in &reachable {
        if *block == function.entry {
            continue;
        }
        let set = &dom[block];
        let mut strict: Vec<BlockId> = set.iter().copied().filter(|b| b != block).collect();
        strict.sort_by_key(|b| std::cmp::Reverse(dom[b].len()));
        if let Some(parent) = strict.first() {
            idom.insert(*block, *parent);
        }
    }
    let mut children: BTreeMap<BlockId, Vec<BlockId>> = BTreeMap::new();
    for (child, parent) in &idom {
        children.entry(*parent).or_default().push(*child);
    }
    for list in children.values_mut() {
        list.sort();
    }
    Dominators {
        reachable,
        idom,
        children,
        postorder: post,
    }
}

impl Dominators {
    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        if a == b {
            return true;
        }
        let mut current = b;
        let mut guard = 0;
        while let Some(parent) = self.idom.get(&current) {
            if *parent == a {
                return true;
            }
            current = *parent;
            guard += 1;
            if guard > 10_000 {
                return false;
            }
        }
        false
    }
}

#[derive(Clone, Debug)]
pub struct NaturalLoop {
    pub header: BlockId,
    pub blocks: BTreeSet<BlockId>,
    pub preheader: Option<BlockId>,
}

pub fn natural_loops(function: &Function, dom: &Dominators) -> Vec<NaturalLoop> {
    let mut loops: BTreeMap<BlockId, BTreeSet<BlockId>> = BTreeMap::new();
    for block in &function.blocks {
        if !dom.reachable.contains(&block.id) {
            continue;
        }
        for succ in block.successors() {
            if dom.dominates(succ, block.id) {
                // Back edge block -> succ.
                let set = loops.entry(succ).or_insert_with(BTreeSet::new);
                set.insert(succ);
                let mut stack = vec![block.id];
                while let Some(node) = stack.pop() {
                    if set.insert(node) {
                        for candidate in &function.blocks {
                            if candidate.successors().contains(&node) {
                                stack.push(candidate.id);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (header, blocks) in loops {
        let mut preheader = None;
        for block in &function.blocks {
            if !blocks.contains(&block.id) && block.successors().contains(&header) {
                preheader = Some(block.id);
                break;
            }
        }
        out.push(NaturalLoop {
            header,
            blocks,
            preheader,
        });
    }
    out
}
