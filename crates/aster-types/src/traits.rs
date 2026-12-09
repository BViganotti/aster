//! Trait and impl helpers that operate on typed impl records.

use crate::ty::{Ty, TyImpl};

/// Does `ty` have an impl of `trait_name`? Generic impl matching is handled by
/// the checker; this helper covers already-instantiated impls.
pub fn implements(impls: &[TyImpl], ty: &Ty, trait_name: &str) -> bool {
    impls
        .iter()
        .any(|imp| imp.trait_name.as_deref() == Some(trait_name) && &imp.self_ty == ty)
}

pub fn find_method<'a>(
    impls: &'a [TyImpl],
    ty: &Ty,
    method: &str,
) -> Option<(&'a TyImpl, &'a str)> {
    for imp in impls {
        if &imp.self_ty == ty {
            if let Some((_, key)) = imp.methods.iter().find(|(name, _)| name == method) {
                return Some((imp, key.as_str()));
            }
        }
    }
    None
}
