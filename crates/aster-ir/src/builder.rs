//! Lower the typed AST into typed SSA.
//!
//! Local variables are represented by stack slots (allocas) so mutation and
//! borrows have stable addresses. Expression-valued control flow (`if`, `match`,
//! short-circuit operators) produces phi nodes at join blocks. Every value has a
//! type and every block is terminated.

use crate::ir::*;
use aster_lex::Span;
use aster_parse::{BinOp, UnOp};
use aster_types::ty::{Ty, TyEnumDef, TyStructDef};
use aster_types::typed::{
    TBlock, TExpr, TExprKind, TPattern, TPatternKind, TStmtKind, TypedFn, TypedProgram, VarId,
};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct BuildReport {
    pub module: Module,
}

pub fn build(program: &TypedProgram) -> Module {
    let mut funcs = Vec::new();
    for function in &program.funcs {
        funcs.push(FunctionBuilder::new(program, function).build());
    }
    Module {
        funcs,
        entry: program.main.clone(),
    }
}

struct LoopCtx {
    break_block: BlockId,
    continue_block: BlockId,
}

struct FunctionBuilder<'a> {
    program: &'a TypedProgram,
    func: Function,
    current: Option<BlockId>,
    var_slots: HashMap<VarId, ValueId>,
    loops: Vec<LoopCtx>,
}

impl<'a> FunctionBuilder<'a> {
    fn new(program: &'a TypedProgram, source: &TypedFn) -> Self {
        let mut values = Vec::new();
        let mut params = Vec::new();
        for param in &source.params {
            let id = values.len() as ValueId;
            values.push(param.ty.clone());
            params.push(id);
        }
        let entry = Block {
            id: 0,
            insts: Vec::new(),
            term: None,
        };
        Self {
            program,
            func: Function {
                key: source.key.clone(),
                name: source.name.clone(),
                params,
                ret: source.ret.clone(),
                values,
                blocks: vec![entry],
                entry: 0,
            },
            current: Some(0),
            var_slots: HashMap::new(),
            loops: Vec::new(),
        }
    }

    fn build(mut self) -> Function {
        let body = self
            .program
            .func(&self.func.key)
            .expect("function exists")
            .body
            .clone();
        // Parameters are bound to local slots so they can be mutated/borrowed.
        let source = self
            .program
            .func(&self.func.key)
            .expect("function exists")
            .clone();
        for (idx, param) in source.params.iter().enumerate() {
            let value = self.func.params[idx];
            let slot = self.alloc_slot(param.ty.clone(), param.span);
            self.store(slot, value, param.span);
            self.var_slots.insert(param.id, slot);
        }
        let tail = self.compile_block(&body);
        if let Some(block) = self.current {
            if matches!(self.func.ret, Ty::Unit | Ty::Never) {
                self.terminate(Terminator::Return(None));
            } else if let Some(value) = tail {
                self.terminate(Terminator::Return(Some(value)));
            } else {
                let _ = block;
                self.terminate(Terminator::Unreachable);
            }
        }
        self.func
    }

    // ------------------------------------------------------------------
    // Values and blocks
    // ------------------------------------------------------------------

    fn new_block(&mut self) -> BlockId {
        let id = self.func.blocks.len() as BlockId;
        self.func.blocks.push(Block {
            id,
            insts: Vec::new(),
            term: None,
        });
        id
    }

    fn ensure_block(&mut self) -> BlockId {
        if let Some(block) = self.current {
            block
        } else {
            let block = self.new_block();
            self.current = Some(block);
            block
        }
    }

    fn push(&mut self, kind: InstKind, ty: Ty, span: Span) -> ValueId {
        let block = self.ensure_block();
        let value = self.func.values.len() as ValueId;
        self.func.values.push(ty.clone());
        if let Some(block) = self.func.block_mut(block) {
            block.insts.push(Inst {
                value,
                kind,
                ty,
                span,
            });
        }
        value
    }

    fn terminate(&mut self, term: Terminator) {
        if let Some(block) = self.current {
            if let Some(block) = self.func.block_mut(block) {
                if block.term.is_none() {
                    block.term = Some(term);
                }
            }
        }
        self.current = None;
    }

    fn const_int(&mut self, value: i64, ty: Ty, span: Span) -> ValueId {
        self.push(InstKind::ConstInt(value), ty, span)
    }

    fn const_float(&mut self, value: f64, span: Span) -> ValueId {
        self.push(InstKind::ConstFloat(value), Ty::F64, span)
    }

    fn const_bool(&mut self, value: bool, span: Span) -> ValueId {
        self.push(InstKind::ConstBool(value), Ty::Bool, span)
    }

    fn const_unit(&mut self, span: Span) -> ValueId {
        self.push(InstKind::ConstUnit, Ty::Unit, span)
    }

    fn const_str(&mut self, value: &str, span: Span) -> ValueId {
        self.push(InstKind::ConstStr(value.to_string()), Ty::Str, span)
    }

    fn bin(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId, ty: Ty, span: Span) -> ValueId {
        self.push(InstKind::Bin { op, lhs, rhs }, ty, span)
    }

    fn alloc_slot(&mut self, ty: Ty, span: Span) -> ValueId {
        let result_ty = Ty::r#ref(true, ty.clone());
        self.push(InstKind::Alloc { ty, size: 8 }, result_ty, span)
    }

    fn alloc_heap(&mut self, ty: Ty, size: u32, span: Span) -> ValueId {
        self.push(InstKind::Alloc { ty: ty.clone(), size }, ty, span)
    }

    fn addr(&mut self, base: ValueId, index: u32, ty: Ty, span: Span) -> ValueId {
        let result = Ty::r#ref(true, ty.clone());
        self.push(
            InstKind::AddrOffset {
                base,
                offset: index * 8,
                ty,
            },
            result,
            span,
        )
    }

    fn load(&mut self, ptr: ValueId, ty: Ty, span: Span) -> ValueId {
        self.push(InstKind::Load { ptr, ty: ty.clone() }, ty, span)
    }

    fn store(&mut self, ptr: ValueId, value: ValueId, span: Span) -> ValueId {
        self.push(InstKind::Store { ptr, value }, Ty::Unit, span)
    }

    // ------------------------------------------------------------------
    // Types and layout
    // ------------------------------------------------------------------

    fn struct_def(&self, key: &str) -> Option<TyStructDef> {
        self.program.structs.get(key).cloned()
    }

    fn enum_def(&self, key: &str) -> Option<TyEnumDef> {
        self.program.enums.get(key).cloned()
    }

    fn aggregate_size(&self, ty: &Ty) -> u32 {
        match ty {
            Ty::Struct(name, args) => {
                let key = Ty::Struct(name.clone(), args.clone()).key();
                self.struct_def(&key)
                    .map(|d| d.fields.len() as u32 * 8)
                    .unwrap_or(8)
            }
            Ty::Enum(name, args) => {
                let key = Ty::Enum(name.clone(), args.clone()).key();
                self.enum_def(&key)
                    .map(|d| (1 + d.payload_slots()) as u32 * 8)
                    .unwrap_or(16)
            }
            _ => 8,
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn compile_block(&mut self, block: &TBlock) -> Option<ValueId> {
        for stmt in &block.stmts {
            match &stmt.kind {
                TStmtKind::Let { id, ty, init, .. } => {
                    let value = self.compile_expr(init);
                    let slot = self.alloc_slot(ty.clone(), stmt.span);
                    self.store(slot, value, stmt.span);
                    self.var_slots.insert(*id, slot);
                }
                TStmtKind::Expr(expr) => {
                    self.compile_expr(expr);
                }
            }
        }
        block.tail.as_ref().map(|expr| self.compile_expr(expr))
    }

    fn compile_expr(&mut self, expr: &TExpr) -> ValueId {
        let span = expr.span;
        match &expr.kind {
            TExprKind::Int(value) => self.const_int(*value, expr.ty.clone(), span),
            TExprKind::Float(value) => self.const_float(*value, span),
            TExprKind::Bool(value) => self.const_bool(*value, span),
            TExprKind::Str(value) => self.const_str(value, span),
            TExprKind::Unit => self.const_unit(span),
            TExprKind::Var(id) => {
                let slot = self.var_slots.get(id).copied().unwrap_or_else(|| {
                    self.alloc_slot(expr.ty.clone(), span)
                });
                self.load(slot, expr.ty.clone(), span)
            }
            TExprKind::Unary { op, expr: inner } => {
                if matches!(op, UnOp::Deref) {
                    let ptr = self.compile_expr(inner);
                    return self.load(ptr, expr.ty.clone(), span);
                }
                let value = self.compile_expr(inner);
                self.push(
                    InstKind::Un { op: *op, value },
                    expr.ty.clone(),
                    span,
                )
            }
            TExprKind::Binary { op, lhs, rhs } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    return self.compile_short_circuit(*op, lhs, rhs, span);
                }
                let left = self.compile_expr(lhs);
                let right = self.compile_expr(rhs);
                self.bin(*op, left, right, expr.ty.clone(), span)
            }
            TExprKind::Assign { target, op, value } => {
                let addr = self.place_addr(target);
                if let Some(op) = op {
                    let old = self.load(addr, target.ty.clone(), span);
                    let rhs = self.compile_expr(value);
                    let new_value = self.bin(*op, old, rhs, target.ty.clone(), span);
                    self.store(addr, new_value, span);
                } else {
                    let rhs = self.compile_expr(value);
                    self.store(addr, rhs, span);
                }
                self.const_unit(span)
            }
            TExprKind::Call { func, args } => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.compile_expr(arg));
                }
                self.push(
                    InstKind::Call {
                        func: func.clone(),
                        args: values,
                    },
                    expr.ty.clone(),
                    span,
                )
            }
            TExprKind::StructLit { key, fields, .. } => {
                let def = match self.struct_def(key) {
                    Some(def) => def,
                    None => return self.const_unit(span),
                };
                let size = self.aggregate_size(&expr.ty);
                let base = self.alloc_heap(expr.ty.clone(), size, span);
                for (idx, field) in fields.iter().enumerate() {
                    let field_ty = def
                        .fields
                        .get(idx)
                        .map(|f| f.ty.clone())
                        .unwrap_or(Ty::Unit);
                    let value = self.compile_expr(&field.1);
                    let addr = self.addr(base, idx as u32, field_ty, span);
                    self.store(addr, value, span);
                }
                base
            }
            TExprKind::EnumLit {
                key,
                variant,
                fields,
                ..
            } => {
                let def = match self.enum_def(key) {
                    Some(def) => def,
                    None => return self.const_unit(span),
                };
                let size = self.aggregate_size(&expr.ty);
                let base = self.alloc_heap(expr.ty.clone(), size, span);
                self.push(
                    InstKind::SetTag {
                        base,
                        tag: *variant as u32,
                    },
                    Ty::Unit,
                    span,
                );
                for (idx, field) in fields.iter().enumerate() {
                    let field_ty = def
                        .variants
                        .get(*variant)
                        .and_then(|v| v.fields.get(idx))
                        .map(|f| f.ty.clone())
                        .unwrap_or(Ty::Unit);
                    let value = self.compile_expr(&field.1);
                    let addr = self.addr(base, 1 + idx as u32, field_ty, span);
                    self.store(addr, value, span);
                }
                base
            }
            TExprKind::Field { base, field } => {
                let base_value = self.compile_expr(base);
                let (idx, field_ty) = match &base.ty {
                    Ty::Struct(name, args) => {
                        let key = Ty::Struct(name.clone(), args.clone()).key();
                        self.struct_def(&key)
                            .and_then(|d| {
                                d.fields
                                    .iter()
                                    .position(|f| &f.name == field)
                                    .map(|i| (i as u32, d.fields[i].ty.clone()))
                            })
                            .unwrap_or((0, expr.ty.clone()))
                    }
                    _ => (0, expr.ty.clone()),
                };
                let addr = self.addr(base_value, idx, field_ty.clone(), span);
                self.load(addr, field_ty, span)
            }
            TExprKind::Borrow { place, .. } => {
                let addr = self.place_addr(place);
                if self.func.value_ty(addr) != Some(&expr.ty) {
                    self.push(
                        InstKind::Cast {
                            value: addr,
                            to: expr.ty.clone(),
                        },
                        expr.ty.clone(),
                        span,
                    )
                } else {
                    addr
                }
            }
            TExprKind::Deref(inner) => {
                let ptr = self.compile_expr(inner);
                self.load(ptr, expr.ty.clone(), span)
            }
            TExprKind::Match { scrutinee, arms } => {
                self.compile_match(scrutinee, arms, expr.ty.clone(), span)
            }
            TExprKind::If {
                cond,
                then_expr,
                else_expr,
            } => self.compile_if(cond, then_expr, else_expr.as_deref(), expr.ty.clone(), span),
            TExprKind::While { cond, body } => {
                self.compile_while(cond, body, span);
                self.const_unit(span)
            }
            TExprKind::Block(block) => self
                .compile_block(block)
                .unwrap_or_else(|| self.const_unit(span)),
            TExprKind::Cast { expr: inner, to } => {
                let value = self.compile_expr(inner);
                self.push(
                    InstKind::Cast {
                        value,
                        to: to.clone(),
                    },
                    to.clone(),
                    span,
                )
            }
            TExprKind::Return(value) => {
                let value = value.as_ref().map(|expr| self.compile_expr(expr));
                self.terminate(Terminator::Return(value));
                self.const_unit(span)
            }
            TExprKind::Break => {
                if let Some(ctx) = self.loops.last() {
                    let target = ctx.break_block;
                    self.terminate(Terminator::Jump(target));
                } else {
                    self.terminate(Terminator::Unreachable);
                }
                self.const_unit(span)
            }
            TExprKind::Continue => {
                if let Some(ctx) = self.loops.last() {
                    let target = ctx.continue_block;
                    self.terminate(Terminator::Jump(target));
                } else {
                    self.terminate(Terminator::Unreachable);
                }
                self.const_unit(span)
            }
        }
    }

    fn place_addr(&mut self, place: &TExpr) -> ValueId {
        match &place.kind {
            TExprKind::Var(id) => self.var_slots.get(id).copied().unwrap_or_else(|| {
                self.alloc_slot(place.ty.clone(), place.span)
            }),
            TExprKind::Field { base, field } => {
                let base_value = self.compile_expr(base);
                let (idx, field_ty) = match &base.ty {
                    Ty::Struct(name, args) => {
                        let key = Ty::Struct(name.clone(), args.clone()).key();
                        self.struct_def(&key)
                            .and_then(|d| {
                                d.fields
                                    .iter()
                                    .position(|f| &f.name == field)
                                    .map(|i| (i as u32, d.fields[i].ty.clone()))
                            })
                            .unwrap_or((0, place.ty.clone()))
                    }
                    _ => (0, place.ty.clone()),
                };
                self.addr(base_value, idx, field_ty, place.span)
            }
            TExprKind::Deref(inner) => self.compile_expr(inner),
            _ => self.alloc_slot(place.ty.clone(), place.span),
        }
    }

    fn compile_short_circuit(
        &mut self,
        op: BinOp,
        lhs: &TExpr,
        rhs: &TExpr,
        span: Span,
    ) -> ValueId {
        let left = self.compile_expr(lhs);
        let rhs_block = self.new_block();
        let short_block = self.new_block();
        let join = self.new_block();
        let (then_block, else_block, short_value) = if op == BinOp::And {
            (rhs_block, short_block, false)
        } else {
            (short_block, rhs_block, true)
        };
        self.terminate(Terminator::CondBranch {
            cond: left,
            then_block,
            else_block,
        });
        let mut incoming = Vec::new();
        self.current = Some(short_block);
        let short = self.const_bool(short_value, span);
        self.terminate(Terminator::Jump(join));
        incoming.push((short_block, short));
        self.current = Some(rhs_block);
        let right = self.compile_expr(rhs);
        let pred = self.current;
        self.terminate(Terminator::Jump(join));
        if let Some(pred) = pred {
            incoming.push((pred, right));
        }
        self.current = Some(join);
        let phi = self.push(
            InstKind::Phi {
                incoming: incoming.clone(),
            },
            Ty::Bool,
            span,
        );
        let _ = phi;
        phi
    }

    fn compile_if(
        &mut self,
        cond: &TExpr,
        then_expr: &TExpr,
        else_expr: Option<&TExpr>,
        result_ty: Ty,
        span: Span,
    ) -> ValueId {
        let cond_value = self.compile_expr(cond);
        let then_block = self.new_block();
        let else_block = self.new_block();
        let join = self.new_block();
        self.terminate(Terminator::CondBranch {
            cond: cond_value,
            then_block,
            else_block,
        });
        let mut incoming = Vec::new();
        self.current = Some(then_block);
        let then_value = self.compile_expr(then_expr);
        if let Some(pred) = self.current {
            self.terminate(Terminator::Jump(join));
            incoming.push((pred, then_value));
        }
        self.current = Some(else_block);
        let (else_value, else_pred) = match else_expr {
            Some(expr) => {
                let value = self.compile_expr(expr);
                let pred = self.current;
                (Some(value), pred)
            }
            None => (None, Some(else_block)),
        };
        if let Some(pred) = else_pred {
            if let Some(value) = else_value {
                self.terminate(Terminator::Jump(join));
                incoming.push((pred, value));
            } else {
                let unit = self.const_unit(span);
                self.terminate(Terminator::Jump(join));
                incoming.push((pred, unit));
            }
        }
        self.current = Some(join);
        if matches!(result_ty, Ty::Unit | Ty::Never) || incoming.is_empty() {
            let unit = self.const_unit(span);
            if matches!(result_ty, Ty::Never) {
                self.terminate(Terminator::Unreachable);
            }
            let _ = unit;
            self.const_unit(span)
        } else {
            self.push(InstKind::Phi { incoming }, result_ty, span)
        }
    }

    fn compile_while(&mut self, cond: &TExpr, body: &TBlock, span: Span) {
        let header = self.new_block();
        let body_block = self.new_block();
        let exit = self.new_block();
        self.terminate(Terminator::Jump(header));
        self.current = Some(header);
        let cond_value = self.compile_expr(cond);
        self.terminate(Terminator::CondBranch {
            cond: cond_value,
            then_block: body_block,
            else_block: exit,
        });
        self.loops.push(LoopCtx {
            break_block: exit,
            continue_block: header,
        });
        self.current = Some(body_block);
        self.compile_block(body);
        if self.current.is_some() {
            self.terminate(Terminator::Jump(header));
        }
        self.loops.pop();
        self.current = Some(exit);
        let _ = span;
    }

    fn compile_match(
        &mut self,
        scrutinee: &TExpr,
        arms: &[aster_types::typed::TArm],
        result_ty: Ty,
        span: Span,
    ) -> ValueId {
        let value = self.compile_expr(scrutinee);
        let join = self.new_block();
        let mut incoming = Vec::new();
        self.current = Some(self.ensure_block());
        for (idx, arm) in arms.iter().enumerate() {
            self.ensure_block();
            let mut bindings = Vec::new();
            let condition = self.pattern_test(&arm.pattern, value, &mut bindings, span);
            let arm_block = self.new_block();
            let next_block = self.new_block();
            self.terminate(Terminator::CondBranch {
                cond: condition,
                then_block: arm_block,
                else_block: next_block,
            });
            self.current = Some(arm_block);
            for (id, binding_ty, binding_value) in bindings {
                let slot = self.alloc_slot(binding_ty, arm.span);
                self.store(slot, binding_value, arm.span);
                self.var_slots.insert(id, slot);
            }
            let arm_value = self.compile_expr(&arm.body);
            if let Some(pred) = self.current {
                self.terminate(Terminator::Jump(join));
                incoming.push((pred, arm_value));
            }
            self.current = Some(next_block);
            let _ = idx;
        }
        self.terminate(Terminator::Unreachable);
        self.current = Some(join);
        if matches!(result_ty, Ty::Unit | Ty::Never) || incoming.is_empty() {
            if matches!(result_ty, Ty::Never) {
                self.terminate(Terminator::Unreachable);
            }
            self.const_unit(span)
        } else {
            self.push(InstKind::Phi { incoming }, result_ty, span)
        }
    }

    fn pattern_test(
        &mut self,
        pattern: &TPattern,
        value: ValueId,
        bindings: &mut Vec<(VarId, Ty, ValueId)>,
        span: Span,
    ) -> ValueId {
        match &pattern.kind {
            TPatternKind::Wildcard => self.const_bool(true, span),
            TPatternKind::Binding(id) => {
                bindings.push((*id, pattern.ty.clone(), value));
                self.const_bool(true, span)
            }
            TPatternKind::Int(pattern_value) => {
                let literal = self.const_int(*pattern_value, pattern.ty.clone(), span);
                self.bin(
                    BinOp::Eq,
                    value,
                    literal,
                    Ty::Bool,
                    span,
                )
            }
            TPatternKind::Bool(pattern_value) => {
                let literal = self.const_bool(*pattern_value, span);
                self.bin(BinOp::Eq, value, literal, Ty::Bool, span)
            }
            TPatternKind::Str(pattern_value) => {
                let literal = self.const_str(pattern_value, span);
                self.bin(BinOp::Eq, value, literal, Ty::Bool, span)
            }
            TPatternKind::Enum {
                key,
                variant,
                fields,
            } => {
                let _ = key;
                let tag = self.push(
                    InstKind::EnumTag { base: value },
                    Ty::I32,
                    span,
                );
                let expected = self.const_int(*variant as i64, Ty::I32, span);
                let mut condition = self.bin(BinOp::Eq, tag, expected, Ty::Bool, span);
                let def = match &pattern.ty {
                    Ty::Enum(name, args) => {
                        let key = Ty::Enum(name.clone(), args.clone()).key();
                        self.enum_def(&key)
                    }
                    _ => None,
                };
                for (idx, field_pattern) in fields.iter().enumerate() {
                    let field_ty = def
                        .as_ref()
                        .and_then(|d| d.variants.get(*variant))
                        .and_then(|v| v.fields.get(idx))
                        .map(|f| f.ty.clone())
                        .unwrap_or(field_pattern.ty.clone());
                    let addr = self.addr(value, 1 + idx as u32, field_ty.clone(), span);
                    let field_value = self.load(addr, field_ty, span);
                    let field_cond =
                        self.pattern_test(field_pattern, field_value, bindings, span);
                    condition = self.bin(
                        BinOp::And,
                        condition,
                        field_cond,
                        Ty::Bool,
                        span,
                    );
                }
                condition
            }
            TPatternKind::Struct { key, fields } => {
                let def = self.struct_def(key);
                let mut condition = self.const_bool(true, span);
                for (idx, (_, field_pattern)) in fields.iter().enumerate() {
                    let field_ty = def
                        .as_ref()
                        .and_then(|d| d.fields.get(idx))
                        .map(|f| f.ty.clone())
                        .unwrap_or(field_pattern.ty.clone());
                    let addr = self.addr(value, idx as u32, field_ty.clone(), span);
                    let field_value = self.load(addr, field_ty, span);
                    let field_cond =
                        self.pattern_test(field_pattern, field_value, bindings, span);
                    condition = self.bin(
                        BinOp::And,
                        condition,
                        field_cond,
                        Ty::Bool,
                        span,
                    );
                }
                condition
            }
            TPatternKind::Ref { inner, .. } => {
                let inner_ty = inner.ty.clone();
                let loaded = self.load(value, inner_ty, span);
                self.pattern_test(inner, loaded, bindings, span)
            }
        }
    }
}
