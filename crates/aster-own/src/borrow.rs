//! Lexical ownership and borrow checking.
//!
//! Values are affine unless they are scalars or shared references. A move
//! invalidates the source. Borrows create loans on local variables. A loan is
//! live until the last use of the reference values that hold it, or until the
//! end of the statement for temporary borrows. Shared loans may overlap;
//! mutable loans are exclusive. References to locals cannot escape.

use crate::lifetime::{Access, LoanBook, Origin, RefInfo};
use crate::moves::{merge_many, merge_states, StateMap, VarState};
use aster_lex::{Diagnostic, Span};
use aster_types::ty::Ty;
use aster_types::typed::{
    TBlock, TExpr, TExprKind, TPattern, TPatternKind, TStmtKind, TypedFn, TypedProgram, VarId,
};
use std::collections::{BTreeMap, HashMap};

pub fn check(program: &TypedProgram) -> Vec<Diagnostic> {
    let sigs: BTreeMap<String, Vec<Ty>> = program
        .funcs
        .iter()
        .map(|f| (f.key.clone(), f.params.iter().map(|p| p.ty.clone()).collect()))
        .collect();
    let mut diagnostics = Vec::new();
    for function in &program.funcs {
        let mut checker = FuncChecker::new(function, &sigs);
        if let Err(err) = checker.run() {
            diagnostics.push(err);
        }
    }
    diagnostics
}

pub fn check_function(
    function: &TypedFn,
    sigs: &BTreeMap<String, Vec<Ty>>,
) -> Result<(), Diagnostic> {
    FuncChecker::new(function, sigs).run()
}

struct FuncChecker<'a> {
    function: &'a TypedFn,
    sigs: &'a BTreeMap<String, Vec<Ty>>,
    state: StateMap,
    scopes: Vec<Vec<VarId>>,
    loans: LoanBook,
    uses_remaining: HashMap<VarId, usize>,
    names: HashMap<VarId, String>,
    pos: usize,
}

impl<'a> FuncChecker<'a> {
    fn new(function: &'a TypedFn, sigs: &'a BTreeMap<String, Vec<Ty>>) -> Self {
        Self {
            function,
            sigs,
            state: StateMap::new(),
            scopes: Vec::new(),
            loans: LoanBook::default(),
            uses_remaining: HashMap::new(),
            names: HashMap::new(),
            pos: 0,
        }
    }

    fn run(&mut self) -> Result<(), Diagnostic> {
        self.prepass_block(&self.function.body);
        self.scopes.push(Vec::new());
        for param in &self.function.params {
            let state = if matches!(param.ty, Ty::Ref { .. }) {
                VarState::reference(
                    param.ty.clone(),
                    false,
                    Vec::new(),
                    vec![Origin::Borrowed(param.id)],
                )
            } else {
                VarState::new(param.ty.clone(), false)
            };
            self.names.insert(param.id, param.name.clone());
            self.state.insert(param.id, state);
            if let Some(scope) = self.scopes.last_mut() {
                scope.push(param.id);
            }
        }
        let info = self.eval_block(&self.function.body)?;
        if matches!(self.function.ret, Ty::Ref { .. }) && info.has_local_origin() {
            return Err(Diagnostic::error(
                "function returns a reference to a local value",
                self.function.span,
            ));
        }
        for id in 0..self.loans.len() {
            self.loans.finalize_temp(id as u32, self.pos);
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Prepass: use counts and declared variable names
    // ------------------------------------------------------------------

    fn prepass_block(&mut self, block: &TBlock) {
        for stmt in &block.stmts {
            match &stmt.kind {
                TStmtKind::Let {
                    id,
                    name,
                    ty: _,
                    init,
                    ..
                } => {
                    self.names.insert(*id, name.clone());
                    self.prepass_expr(init);
                }
                TStmtKind::Expr(expr) => self.prepass_expr(expr),
            }
        }
        if let Some(tail) = &block.tail {
            self.prepass_expr(tail);
        }
    }

    fn prepass_expr(&mut self, expr: &TExpr) {
        match &expr.kind {
            TExprKind::Var(id) => {
                *self.uses_remaining.entry(*id).or_insert(0) += 1;
            }
            TExprKind::Unary { expr, .. } => self.prepass_expr(expr),
            TExprKind::Binary { lhs, rhs, .. } => {
                self.prepass_expr(lhs);
                self.prepass_expr(rhs);
            }
            TExprKind::Assign { target, value, .. } => {
                self.prepass_expr(target);
                self.prepass_expr(value);
            }
            TExprKind::Call { args, .. } => {
                for arg in args {
                    self.prepass_expr(arg);
                }
            }
            TExprKind::StructLit { fields, .. } | TExprKind::EnumLit { fields, .. } => {
                for (_, value) in fields {
                    self.prepass_expr(value);
                }
            }
            TExprKind::Field { base, .. } => self.prepass_expr(base),
            TExprKind::Borrow { place, .. } => self.prepass_expr(place),
            TExprKind::Deref(inner) => self.prepass_expr(inner),
            TExprKind::Match { scrutinee, arms } => {
                self.prepass_expr(scrutinee);
                for arm in arms {
                    self.prepass_pattern(&arm.pattern);
                    self.prepass_expr(&arm.body);
                }
            }
            TExprKind::If {
                cond,
                then_expr,
                else_expr,
            } => {
                self.prepass_expr(cond);
                self.prepass_expr(then_expr);
                if let Some(expr) = else_expr {
                    self.prepass_expr(expr);
                }
            }
            TExprKind::While { cond, body } => {
                self.prepass_expr(cond);
                self.prepass_block(body);
            }
            TExprKind::Block(block) => self.prepass_block(block),
            TExprKind::Cast { expr, .. } => self.prepass_expr(expr),
            TExprKind::Return(Some(expr)) => self.prepass_expr(expr),
            _ => {}
        }
    }

    fn prepass_pattern(&mut self, pattern: &TPattern) {
        match &pattern.kind {
            TPatternKind::Binding(id) => {
                self.names
                    .insert(*id, format!("binding{id}"));
            }
            TPatternKind::Enum { fields, .. } => {
                for field in fields {
                    self.prepass_pattern(field);
                }
            }
            TPatternKind::Struct { fields, .. } => {
                for (_, field) in fields {
                    self.prepass_pattern(field);
                }
            }
            TPatternKind::Ref { inner, .. } => self.prepass_pattern(inner),
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // State helpers
    // ------------------------------------------------------------------

    fn tick(&mut self) -> usize {
        self.pos = self.pos.saturating_add(1);
        self.pos
    }

    fn var_name(&self, id: VarId) -> String {
        self.names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("value{id}"))
    }

    fn note_use(&mut self, id: VarId) {
        let reached_zero = if let Some(remaining) = self.uses_remaining.get_mut(&id) {
            if *remaining > 0 {
                *remaining -= 1;
            }
            *remaining == 0
        } else {
            false
        };
        if reached_zero {
            if let Some(state) = self.state.get(&id).cloned() {
                for loan in state.loans {
                    self.loans.release_holder(loan, id, self.pos);
                }
            }
        }
    }

    fn release_holders(&mut self, id: VarId) {
        if let Some(state) = self.state.get(&id).cloned() {
            for loan in state.loans {
                self.loans.release_holder(loan, id, self.pos);
            }
        }
    }

    fn check_owner_use(
        &self,
        root: VarId,
        access: Access,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(loan) = self.loans.conflicts(root, self.pos, access) {
            let name = self.var_name(root);
            let message = match access {
                Access::Read => format!(
                    "cannot read `{name}` while it is {}borrowed",
                    if loan.mutable { "mutably " } else { "" }
                ),
                Access::Write => format!("cannot assign to `{name}` because it is borrowed"),
                Access::Move => format!("cannot move `{name}` because it is borrowed"),
                Access::BorrowShared => format!(
                    "cannot borrow `{name}` because it is already mutably borrowed"
                ),
                Access::BorrowMut => {
                    format!("cannot borrow `{name}` mutably while it is already borrowed")
                }
            };
            return Err(Diagnostic::error(message, span));
        }
        Ok(())
    }

    fn pop_scope(&mut self) {
        if let Some(ids) = self.scopes.pop() {
            for id in ids {
                self.release_holders(id);
                self.state.remove(&id);
            }
        }
    }

    fn declare(
        &mut self,
        id: VarId,
        ty: Ty,
        mutable: bool,
        info: RefInfo,
    ) -> Result<(), Diagnostic> {
        let state = if matches!(ty, Ty::Ref { .. }) {
            for loan in &info.loans {
                self.loans.add_holder(*loan, id);
            }
            VarState::reference(ty, mutable, info.loans, info.origins)
        } else {
            VarState::new(ty, mutable)
        };
        self.state.insert(id, state);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(id);
        }
        if self
            .uses_remaining
            .get(&id)
            .copied()
            .unwrap_or(0)
            == 0
        {
            self.release_holders(id);
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Expression evaluation
    // ------------------------------------------------------------------

    fn eval_expr(&mut self, expr: &TExpr) -> Result<RefInfo, Diagnostic> {
        self.tick();
        match &expr.kind {
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Bool(_)
            | TExprKind::Str(_)
            | TExprKind::Unit => Ok(RefInfo::default()),
            TExprKind::Var(id) => {
                let state = self.state.get(id).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        format!("internal: unknown variable {}", self.var_name(*id)),
                        expr.span,
                    )
                })?;
                if state.moved {
                    return Err(Diagnostic::error(
                        format!("use of moved value `{}`", self.var_name(*id)),
                        expr.span,
                    ));
                }
                self.check_owner_use(*id, Access::Read, expr.span)?;
                self.note_use(*id);
                if matches!(state.ty, Ty::Ref { .. }) {
                    Ok(RefInfo {
                        loans: state.loans,
                        origins: state.origins,
                    })
                } else {
                    Ok(RefInfo::default())
                }
            }
            TExprKind::Unary { op, expr: inner } => {
                let info = self.eval_expr(inner)?;
                match op {
                    aster_parse::UnOp::Deref => {
                        let ref_mutable = match &inner.ty {
                            Ty::Ref { mutable, .. } => *mutable,
                            _ => false,
                        };
                        self.check_storage(inner, Access::Read, expr.span)?;
                        let _ = ref_mutable;
                        if matches!(expr.ty, Ty::Ref { .. }) {
                            Ok(info)
                        } else {
                            Ok(RefInfo::default())
                        }
                    }
                    _ => Ok(RefInfo::default()),
                }
            }
            TExprKind::Binary { lhs, rhs, .. } => {
                self.eval_expr(lhs)?;
                self.eval_expr(rhs)?;
                Ok(RefInfo::default())
            }
            TExprKind::Assign { target, op, value } => {
                let value_info = self.consume(value)?;
                match &target.kind {
                    TExprKind::Var(id) => {
                        let state = self.state.get(id).cloned().ok_or_else(|| {
                            Diagnostic::error(
                                format!("internal: unknown variable {}", self.var_name(*id)),
                                target.span,
                            )
                        })?;
                        if state.moved {
                            return Err(Diagnostic::error(
                                format!("assignment to moved value `{}`", self.var_name(*id)),
                                target.span,
                            ));
                        }
                        self.note_use(*id);
                        if op.is_some() {
                            self.check_owner_use(*id, Access::Read, target.span)?;
                        }
                        self.check_owner_use(*id, Access::Write, target.span)?;
                        self.release_holders(*id);
                        let ty = state.ty.clone();
                        let new_state = if matches!(ty, Ty::Ref { .. }) {
                            for loan in &value_info.loans {
                                self.loans.add_holder(*loan, *id);
                            }
                            VarState::reference(
                                ty,
                                state.mutable,
                                value_info.loans.clone(),
                                value_info.origins.clone(),
                            )
                        } else {
                            VarState::new(ty, state.mutable)
                        };
                        self.state.insert(*id, new_state);
                        if self.uses_remaining.get(id).copied().unwrap_or(0) == 0 {
                            self.release_holders(*id);
                        }
                    }
                    _ => {
                        match self.place_root(target, Access::Write)? {
                            PlaceRoot::Local(root) => {
                                if op.is_some() {
                                    self.check_owner_use(root, Access::Read, target.span)?;
                                }
                                self.check_owner_use(root, Access::Write, target.span)?;
                            }
                            PlaceRoot::Borrowed(..) => {}
                            PlaceRoot::None => {
                                return Err(Diagnostic::error(
                                    "assignment target is not a place",
                                    target.span,
                                ))
                            }
                        }
                    }
                }
                Ok(RefInfo::default())
            }
            TExprKind::Call { func, args } => {
                let params = self.sigs.get(func).cloned();
                let intrinsic = func.starts_with("@print_");
                let mut ref_args = RefInfo::default();
                for (idx, arg) in args.iter().enumerate() {
                    let param = params.as_ref().and_then(|p| p.get(idx)).cloned();
                    let info = self.consume(arg)?;
                    if !intrinsic {
                        if let Some(param_ty) = param {
                            if matches!(param_ty, Ty::Ref { .. }) {
                                ref_args = ref_args.union(info);
                            }
                        }
                    }
                }
                if matches!(expr.ty, Ty::Ref { .. }) {
                    Ok(ref_args)
                } else {
                    Ok(RefInfo::default())
                }
            }
            TExprKind::StructLit { fields, .. } | TExprKind::EnumLit { fields, .. } => {
                for (_, value) in fields {
                    self.consume(value)?;
                }
                Ok(RefInfo::default())
            }
            TExprKind::Field { base, .. } => {
                self.eval_expr(base)?;
                Ok(RefInfo::default())
            }
            TExprKind::Borrow { mutable, place } => {
                self.eval_borrow(*mutable, place, expr.span)
            }
            TExprKind::Deref(inner) => {
                let info = self.eval_expr(inner)?;
                self.check_storage(inner, Access::Read, expr.span)?;
                if matches!(expr.ty, Ty::Ref { .. }) {
                    Ok(info)
                } else {
                    Ok(RefInfo::default())
                }
            }
            TExprKind::Match { scrutinee, arms } => {
                let scrutinee_info = self.eval_expr(scrutinee)?;
                let source_info = if scrutinee.ty.is_copy() {
                    scrutinee_info
                } else {
                    self.dispose(scrutinee, scrutinee_info)?
                };
                let base = self.state.clone();
                let mut arm_states = Vec::new();
                let mut result = RefInfo::default();
                for arm in arms {
                    self.state = base.clone();
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern, &source_info, false)?;
                    let info = self.eval_expr(&arm.body)?;
                    let declared = self.scopes.last().cloned().unwrap_or_default();
                    if info.has_local_in(&declared) {
                        return Err(Diagnostic::error(
                            "match arm returns a reference to a pattern binding",
                            arm.span,
                        ));
                    }
                    result = result.union(info);
                    arm_states.push(self.state.clone());
                    self.pop_scope();
                }
                self.state = if arm_states.is_empty() {
                    base
                } else {
                    merge_many(&arm_states)
                };
                Ok(result)
            }
            TExprKind::If {
                cond,
                then_expr,
                else_expr,
            } => {
                self.eval_expr(cond)?;
                let base = self.state.clone();
                let then_info = self.eval_expr(then_expr)?;
                let then_state = self.state.clone();
                self.state = base.clone();
                let (else_info, else_state) = match else_expr {
                    Some(expr) => {
                        let info = self.eval_expr(expr)?;
                        (info, self.state.clone())
                    }
                    None => (RefInfo::default(), base.clone()),
                };
                self.state = merge_states(&then_state, &else_state);
                Ok(then_info.union(else_info))
            }
            TExprKind::While { cond, body } => {
                self.eval_expr(cond)?;
                let base = self.state.clone();
                let body_expr = TExpr {
                    kind: TExprKind::Block(body.clone()),
                    ty: Ty::Unit,
                    span: body.span,
                };
                self.eval_expr(&body_expr)?;
                let body_state = self.state.clone();
                self.state = merge_states(&base, &body_state);
                Ok(RefInfo::default())
            }
            TExprKind::Block(block) => self.eval_block(block),
            TExprKind::Cast { expr: inner, to } => {
                let info = self.eval_expr(inner)?;
                if matches!(to, Ty::Ref { .. }) {
                    let from_mutable = matches!(
                        inner.ty,
                        Ty::Ref {
                            mutable: true,
                            ..
                        }
                    );
                    let to_mutable = matches!(to, Ty::Ref { mutable: true, .. });
                    if from_mutable && !to_mutable {
                        // A shared view of a mutable reference pins the
                        // reference variable until the view dies.
                        if let TExprKind::Var(id) = &inner.kind {
                            let loan = self.loans.create(*id, false, self.pos);
                            let mut info = info;
                            info.loans.push(loan);
                            return Ok(info);
                        }
                    }
                    Ok(info)
                } else {
                    Ok(RefInfo::default())
                }
            }
            TExprKind::Return(value) => {
                let info = match value {
                    Some(value) => self.consume(value)?,
                    None => RefInfo::default(),
                };
                if matches!(self.function.ret, Ty::Ref { .. }) {
                    if info.has_local_origin() {
                        return Err(Diagnostic::error(
                            "cannot return a reference to a local value",
                            expr.span,
                        ));
                    }
                    for loan in &info.loans {
                        self.loans.escape(*loan);
                    }
                }
                Ok(RefInfo::default())
            }
            TExprKind::Break | TExprKind::Continue => Ok(RefInfo::default()),
        }
    }

    fn eval_block(&mut self, block: &TBlock) -> Result<RefInfo, Diagnostic> {
        self.scopes.push(Vec::new());
        for stmt in &block.stmts {
            let mark = self.loans.len();
            match &stmt.kind {
                TStmtKind::Let {
                    id,
                    name,
                    mutable,
                    ty,
                    init,
                } => {
                    self.names.entry(*id).or_insert_with(|| name.clone());
                    let info = self.consume(init)?;
                    self.declare(*id, ty.clone(), *mutable, info)?;
                }
                TStmtKind::Expr(expr) => {
                    self.eval_expr(expr)?;
                }
            }
            self.loans.finalize_from(mark, self.pos);
        }
        let info = match &block.tail {
            Some(tail) => self.eval_expr(tail)?,
            None => RefInfo::default(),
        };
        let declared = self.scopes.last().cloned().unwrap_or_default();
        if info.has_local_in(&declared) {
            return Err(Diagnostic::error(
                "reference escapes the block that owns the borrowed value",
                block.span,
            ));
        }
        self.pop_scope();
        Ok(info)
    }

    fn eval_borrow(
        &mut self,
        mutable: bool,
        place: &TExpr,
        span: Span,
    ) -> Result<RefInfo, Diagnostic> {
        let access = if mutable {
            Access::BorrowMut
        } else {
            Access::BorrowShared
        };
        match self.place_root(place, access)? {
            PlaceRoot::Local(root) => {
                let state = self.state.get(&root).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        format!("internal: unknown variable {}", self.var_name(root)),
                        span,
                    )
                })?;
                if state.moved {
                    return Err(Diagnostic::error(
                        format!("cannot borrow moved value `{}`", self.var_name(root)),
                        span,
                    ));
                }
                if mutable && !state.mutable {
                    return Err(Diagnostic::error(
                        format!("cannot mutably borrow immutable `{}`", self.var_name(root)),
                        span,
                    ));
                }
                self.check_owner_use(root, access, span)?;
                let loan = self.loans.create(root, mutable, self.pos);
                Ok(RefInfo {
                    loans: vec![loan],
                    origins: vec![Origin::Local(root)],
                })
            }
            PlaceRoot::Borrowed(info, ref_mutable) => {
                if !mutable && ref_mutable {
                    return Err(Diagnostic::error(
                        "shared reborrow of a mutable reference is not supported",
                        span,
                    ));
                }
                if mutable && !ref_mutable {
                    return Err(Diagnostic::error(
                        "cannot mutably reborrow a shared reference",
                        span,
                    ));
                }
                Ok(info)
            }
            PlaceRoot::None => Err(Diagnostic::error(
                "borrow target is not a place",
                span,
            )),
        }
    }

    fn consume(&mut self, expr: &TExpr) -> Result<RefInfo, Diagnostic> {
        let info = self.eval_expr(expr)?;
        self.dispose(expr, info)
    }

    fn dispose(&mut self, expr: &TExpr, info: RefInfo) -> Result<RefInfo, Diagnostic> {
        if expr.ty.is_copy() {
            return Ok(info);
        }
        match &expr.kind {
            TExprKind::Var(id) => {
                let state = self.state.get(id).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        format!("internal: unknown variable {}", self.var_name(*id)),
                        expr.span,
                    )
                })?;
                if state.moved {
                    return Err(Diagnostic::error(
                        format!("use of moved value `{}`", self.var_name(*id)),
                        expr.span,
                    ));
                }
                self.check_owner_use(*id, Access::Move, expr.span)?;
                self.release_holders(*id);
                if let Some(state) = self.state.get_mut(id) {
                    state.moved = true;
                    state.loans.clear();
                    state.origins.clear();
                }
                Ok(info)
            }
            TExprKind::Field { .. } => {
                if let Some(root) = root_local(expr) {
                    self.check_owner_use(root, Access::Move, expr.span)?;
                    self.release_holders(root);
                    if let Some(state) = self.state.get_mut(&root) {
                        state.moved = true;
                        state.loans.clear();
                        state.origins.clear();
                    }
                    Ok(info)
                } else {
                    Err(Diagnostic::error(
                        "cannot move out of borrowed content",
                        expr.span,
                    ))
                }
            }
            TExprKind::Deref(_) => Err(Diagnostic::error(
                "cannot move out of borrowed content",
                expr.span,
            )),
            _ => Ok(info),
        }
    }

    fn check_storage(
        &self,
        expr: &TExpr,
        access: Access,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(id) = storage_var(expr) {
            self.check_owner_use(id, access, span)?;
        }
        Ok(())
    }

    fn place_root(
        &mut self,
        expr: &TExpr,
        access: Access,
    ) -> Result<PlaceRoot, Diagnostic> {
        match &expr.kind {
            TExprKind::Var(id) => {
                let state = self.state.get(id).cloned().ok_or_else(|| {
                    Diagnostic::error(
                        format!("internal: unknown variable {}", self.var_name(*id)),
                        expr.span,
                    )
                })?;
                if state.moved {
                    return Err(Diagnostic::error(
                        format!("use of moved value `{}`", self.var_name(*id)),
                        expr.span,
                    ));
                }
                self.note_use(*id);
                Ok(PlaceRoot::Local(*id))
            }
            TExprKind::Field { base, .. } => self.place_root(base, access),
            TExprKind::Deref(inner) => {
                let info = self.eval_expr(inner)?;
                let ref_mutable = match &inner.ty {
                    Ty::Ref { mutable, .. } => *mutable,
                    _ => {
                        return Err(Diagnostic::error(
                            "cannot dereference a non-reference place",
                            expr.span,
                        ))
                    }
                };
                self.check_storage(inner, access, expr.span)?;
                Ok(PlaceRoot::Borrowed(info, ref_mutable))
            }
            _ => Ok(PlaceRoot::None),
        }
    }

    fn bind_pattern(
        &mut self,
        pattern: &TPattern,
        source: &RefInfo,
        behind_ref: bool,
    ) -> Result<(), Diagnostic> {
        match &pattern.kind {
            TPatternKind::Wildcard => Ok(()),
            TPatternKind::Binding(id) => {
                if behind_ref && !pattern.ty.is_copy() {
                    return Err(Diagnostic::error(
                        "cannot move a non-Copy value out of a borrowed pattern",
                        pattern.span,
                    ));
                }
                if matches!(pattern.ty, Ty::Ref { .. }) {
                    self.declare(
                        *id,
                        pattern.ty.clone(),
                        false,
                        source.clone(),
                    )
                } else {
                    self.declare(*id, pattern.ty.clone(), false, RefInfo::default())
                }
            }
            TPatternKind::Enum { fields, .. } => {
                for field in fields {
                    self.bind_pattern(field, source, behind_ref)?;
                }
                Ok(())
            }
            TPatternKind::Struct { fields, .. } => {
                for (_, field) in fields {
                    self.bind_pattern(field, source, behind_ref)?;
                }
                Ok(())
            }
            TPatternKind::Ref { inner, .. } => {
                self.bind_pattern(inner, source, true)
            }
            TPatternKind::Int(_) | TPatternKind::Bool(_) | TPatternKind::Str(_) => Ok(()),
        }
    }
}

enum PlaceRoot {
    Local(VarId),
    Borrowed(RefInfo, bool),
    None,
}

fn root_local(expr: &TExpr) -> Option<VarId> {
    match &expr.kind {
        TExprKind::Var(id) => Some(*id),
        TExprKind::Field { base, .. } => root_local(base),
        _ => None,
    }
}

fn storage_var(expr: &TExpr) -> Option<VarId> {
    match &expr.kind {
        TExprKind::Var(id) => Some(*id),
        TExprKind::Field { base, .. } => storage_var(base),
        TExprKind::Cast { expr, .. } => storage_var(expr),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aster_parse::parse_file;
    use aster_types::{check as type_check, CheckOptions};

    fn ownership(src: &str) -> Vec<Diagnostic> {
        let parsed = parse_file("test.aster", src).unwrap();
        let typed = type_check(
            &parsed.program,
            &CheckOptions {
                require_main: false,
            },
        )
        .unwrap();
        crate::check(&typed)
    }

    #[test]
    fn move_and_use_is_rejected() {
        let diags = ownership(
            "struct P { x: i32 }\n\
             fn main() -> i32 { let p = P { x: 1 }; let q = p; p.x }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn copy_values_can_be_reused() {
        let diags = ownership(
            "fn main() -> i32 { let x = 1; let y = x; x + y }",
        );
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn use_after_move_is_rejected() {
        let diags = ownership(
            "struct P { x: i32 }\n\
             fn main() -> i32 { let p = P { x: 1 }; let q = p; q.x + p.x }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn mutable_borrow_conflicts_with_read() {
        let diags = ownership(
            "fn main() -> i32 { let mut x = 1; let r = &mut x; let y = x; *r = 2; y }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn shared_borrow_allows_reads_but_not_writes() {
        let diags = ownership(
            "fn main() -> i32 { let mut x = 1; let r = &x; let y = x; *(&mut x) = 2; y + *r }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn last_use_ends_borrow() {
        let diags = ownership(
            "fn main() -> i32 { let mut x = 1; let r = &x; let y = *r; x = 3; x + y }",
        );
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn returning_local_reference_is_rejected() {
        let diags = ownership(
            "fn bad() -> &i32 { let x = 1; &x }\nfn main() -> i32 { 0 }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn returning_param_reference_is_allowed() {
        let diags = ownership(
            "fn pick(x: &i32) -> &i32 { x }\nfn main() -> i32 { let x = 1; let y = pick(&x); *y }",
        );
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn mutable_borrow_is_exclusive() {
        let diags = ownership(
            "fn main() -> i32 { let mut x = 1; let a = &mut x; let b = &mut x; *a + *b }",
        );
        assert!(!diags.is_empty());
    }

    #[test]
    fn nested_borrow_through_reference() {
        let diags = ownership(
            "fn main() -> i32 { let mut x = 1; let r = &mut x; let y = &mut *r; *y = 2; *y }",
        );
        assert!(diags.is_empty(), "{diags:?}");
    }
}
