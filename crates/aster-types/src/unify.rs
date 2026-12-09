//! Small structural unification used for generic inference.

use crate::ty::Ty;
use std::collections::HashMap;

pub type Subst = HashMap<u32, Ty>;

/// Resolve the outermost type variable. Does not deep-substitute.
pub fn shallow(ty: &Ty, subst: &Subst) -> Ty {
    let mut current = ty.clone();
    let mut guard = 0;
    while let Ty::Var(id) = current {
        guard += 1;
        if guard > 128 {
            break;
        }
        match subst.get(&id) {
            Some(next) => current = next.clone(),
            None => break,
        }
    }
    current
}

pub fn apply(ty: &Ty, subst: &Subst) -> Ty {
    match shallow(ty, subst) {
        Ty::Ref { mutable, inner } => Ty::Ref {
            mutable,
            inner: Box::new(apply(&inner, subst)),
        },
        Ty::Struct(name, args) => {
            Ty::Struct(name, args.iter().map(|a| apply(a, subst)).collect())
        }
        Ty::Enum(name, args) => Ty::Enum(name, args.iter().map(|a| apply(a, subst)).collect()),
        other => other,
    }
}

fn occurs(id: u32, ty: &Ty, subst: &Subst) -> bool {
    match apply(ty, subst) {
        Ty::Var(other) => other == id,
        Ty::Ref { inner, .. } => occurs(id, &inner, subst),
        Ty::Struct(_, args) | Ty::Enum(_, args) => {
            args.iter().any(|arg| occurs(id, arg, subst))
        }
        _ => false,
    }
}

pub fn unify(a: &Ty, b: &Ty, subst: &mut Subst) -> bool {
    let a = shallow(a, subst);
    let b = shallow(b, subst);
    match (&a, &b) {
        (Ty::Var(x), Ty::Var(y)) if x == y => true,
        (Ty::Var(x), other) | (other, Ty::Var(x)) => {
            if matches!(other, Ty::Var(_)) {
                return false;
            }
            if occurs(*x, other, subst) {
                return false;
            }
            subst.insert(*x, other.clone());
            true
        }
        (Ty::I32, Ty::I32)
        | (Ty::I64, Ty::I64)
        | (Ty::F64, Ty::F64)
        | (Ty::Bool, Ty::Bool)
        | (Ty::Unit, Ty::Unit)
        | (Ty::Str, Ty::Str)
        | (Ty::Never, Ty::Never) => true,
        (Ty::Struct(an, aa), Ty::Struct(bn, ba)) | (Ty::Enum(an, aa), Ty::Enum(bn, ba)) => {
            an == bn
                && aa.len() == ba.len()
                && aa.iter().zip(ba).all(|(x, y)| unify(x, y, subst))
        }
        (
            Ty::Ref {
                mutable: am,
                inner: ai,
            },
            Ty::Ref {
                mutable: bm,
                inner: bi,
            },
        ) => am == bm && unify(ai, bi, subst),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_type_variables() {
        let mut s = Subst::new();
        assert!(unify(
            &Ty::Struct("Box".into(), vec![Ty::Var(0)]),
            &Ty::Struct("Box".into(), vec![Ty::I32]),
            &mut s
        ));
        assert_eq!(s.get(&0), Some(&Ty::I32));
    }

    #[test]
    fn occurs_check_prevents_cycles() {
        let mut s = Subst::new();
        assert!(!unify(
            &Ty::Var(0),
            &Ty::Struct("Box".into(), vec![Ty::Var(0)]),
            &mut s
        ));
    }

    #[test]
    fn refs_must_match_mutability() {
        let mut s = Subst::new();
        assert!(!unify(
            &Ty::r#ref(true, Ty::I32),
            &Ty::r#ref(false, Ty::I32),
            &mut s
        ));
    }
}
