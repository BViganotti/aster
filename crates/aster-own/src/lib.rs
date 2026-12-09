//! Ownership, moves, borrows, and lexical lifetime checking.

pub mod borrow;
pub mod lifetime;
pub mod moves;

pub use borrow::{check, check_function};
pub use lifetime::{Access, Loan, LoanBook, LoanId, Origin, RefInfo};
pub use moves::{merge_states, StateMap, VarState};
