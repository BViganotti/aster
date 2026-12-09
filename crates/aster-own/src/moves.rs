//! Per-variable ownership state and path merging.

use crate::lifetime::{LoanId, Origin};
use aster_types::ty::Ty;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct VarState {
    pub ty: Ty,
    pub mutable: bool,
    pub moved: bool,
    pub loans: Vec<LoanId>,
    pub origins: Vec<Origin>,
}

impl VarState {
    pub fn new(ty: Ty, mutable: bool) -> Self {
        Self {
            ty,
            mutable,
            moved: false,
            loans: Vec::new(),
            origins: Vec::new(),
        }
    }

    pub fn reference(ty: Ty, mutable: bool, loans: Vec<LoanId>, origins: Vec<Origin>) -> Self {
        Self {
            ty,
            mutable,
            moved: false,
            loans,
            origins,
        }
    }

    pub fn alive(&self) -> bool {
        !self.moved
    }
}

pub type StateMap = BTreeMap<u32, VarState>;

fn union_vecs<T: Clone + PartialEq>(a: &[T], b: &[T]) -> Vec<T> {
    let mut out = a.to_vec();
    for item in b {
        if !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

/// Merge two control-flow paths. A variable is alive after the join only if it
/// is alive on both paths. Reference loans are unioned conservatively.
pub fn merge_states(a: &StateMap, b: &StateMap) -> StateMap {
    let mut out = StateMap::new();
    for (id, left) in a {
        if let Some(right) = b.get(id) {
            let mut state = left.clone();
            state.moved = left.moved || right.moved;
            state.loans = union_vecs(&left.loans, &right.loans);
            state.origins = union_vecs(&left.origins, &right.origins);
            out.insert(*id, state);
        }
    }
    out
}

/// Merge many arm states (match arms, for example).
pub fn merge_many(states: &[StateMap]) -> StateMap {
    match states.split_first() {
        None => StateMap::new(),
        Some((first, rest)) => rest
            .iter()
            .fold(first.clone(), |acc, next| merge_states(&acc, next)),
    }
}

pub fn unique_loans(states: &StateMap) -> BTreeSet<LoanId> {
    states
        .values()
        .flat_map(|state| state.loans.iter().copied())
        .collect()
}
