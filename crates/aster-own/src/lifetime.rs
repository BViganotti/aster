//! Loan records and lexical lifetimes.
//!
//! A loan is created by a borrow expression and remains live while at least one
//! reference value holds it. Loans have a start position and an end position;
//! `usize::MAX` means "live until the holder's last use". A loan rooted at a
//! local variable blocks conflicting uses of that variable.

use aster_types::VarId;
use std::collections::BTreeSet;

pub type LoanId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// A reference derived from a local value. It must not escape the function.
    Local(VarId),
    /// A reference that came in through a reference parameter.
    Borrowed(VarId),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefInfo {
    pub loans: Vec<LoanId>,
    pub origins: Vec<Origin>,
}

impl RefInfo {
    pub fn union(mut self, other: RefInfo) -> RefInfo {
        for loan in other.loans {
            if !self.loans.contains(&loan) {
                self.loans.push(loan);
            }
        }
        for origin in other.origins {
            if !self.origins.contains(&origin) {
                self.origins.push(origin);
            }
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.loans.is_empty() && self.origins.is_empty()
    }

    pub fn has_local_origin(&self) -> bool {
        self.origins
            .iter()
            .any(|origin| matches!(origin, Origin::Local(_)))
    }

    pub fn has_local_in(&self, ids: &[VarId]) -> bool {
        self.origins.iter().any(|origin| match origin {
            Origin::Local(id) => ids.contains(id),
            Origin::Borrowed(_) => false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Move,
    BorrowShared,
    BorrowMut,
}

#[derive(Clone, Debug)]
pub struct Loan {
    pub root: VarId,
    pub mutable: bool,
    pub start: usize,
    pub end: usize,
    pub holders: BTreeSet<VarId>,
    pub escaping: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LoanBook {
    loans: Vec<Loan>,
}

impl LoanBook {
    pub fn len(&self) -> usize {
        self.loans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.loans.is_empty()
    }

    pub fn create(&mut self, root: VarId, mutable: bool, start: usize) -> LoanId {
        let id = self.loans.len() as LoanId;
        self.loans.push(Loan {
            root,
            mutable,
            start,
            end: usize::MAX,
            holders: BTreeSet::new(),
            escaping: false,
        });
        id
    }

    pub fn loan(&self, id: LoanId) -> Option<&Loan> {
        self.loans.get(id as usize)
    }

    pub fn add_holder(&mut self, id: LoanId, var: VarId) {
        if let Some(loan) = self.loans.get_mut(id as usize) {
            loan.holders.insert(var);
            loan.end = usize::MAX;
        }
    }

    pub fn release_holder(&mut self, id: LoanId, var: VarId, pos: usize) {
        if let Some(loan) = self.loans.get_mut(id as usize) {
            loan.holders.remove(&var);
            if loan.holders.is_empty() && !loan.escaping {
                loan.end = loan.end.min(pos).max(loan.start);
            }
        }
    }

    pub fn escape(&mut self, id: LoanId) {
        if let Some(loan) = self.loans.get_mut(id as usize) {
            loan.escaping = true;
            loan.end = usize::MAX;
        }
    }

    pub fn finalize_temp(&mut self, id: LoanId, pos: usize) {
        if let Some(loan) = self.loans.get_mut(id as usize) {
            if loan.holders.is_empty() && !loan.escaping {
                loan.end = loan.end.min(pos).max(loan.start);
            }
        }
    }

    pub fn finalize_from(&mut self, mark: usize, pos: usize) {
        for id in mark..self.loans.len() {
            self.finalize_temp(id as LoanId, pos);
        }
    }

    pub fn conflicts(&self, root: VarId, pos: usize, access: Access) -> Option<&Loan> {
        self.loans.iter().find(|loan| {
            loan.root == root
                && loan.start <= pos
                && pos <= loan.end
                && match access {
                    Access::Read => loan.mutable,
                    Access::BorrowShared => loan.mutable,
                    Access::Write | Access::Move | Access::BorrowMut => true,
                }
        })
    }

    pub fn active_loans(&self, pos: usize) -> impl Iterator<Item = &Loan> {
        self.loans
            .iter()
            .filter(move |loan| loan.start <= pos && pos <= loan.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holder_release_ends_loan() {
        let mut book = LoanBook::default();
        let id = book.create(1, false, 10);
        book.add_holder(id, 2);
        assert!(book.conflicts(1, 12, Access::Write).is_some());
        book.release_holder(id, 2, 20);
        assert!(book.conflicts(1, 25, Access::Write).is_none());
    }

    #[test]
    fn shared_loans_allow_reads() {
        let mut book = LoanBook::default();
        let _ = book.create(1, false, 1);
        assert!(book.conflicts(1, 5, Access::Read).is_none());
        assert!(book.conflicts(1, 5, Access::Write).is_some());
        assert!(book.conflicts(1, 5, Access::BorrowShared).is_none());
    }

    #[test]
    fn mutable_loans_are_exclusive() {
        let mut book = LoanBook::default();
        let _ = book.create(1, true, 1);
        assert!(book.conflicts(1, 5, Access::Read).is_some());
        assert!(book.conflicts(1, 5, Access::BorrowShared).is_some());
    }
}
