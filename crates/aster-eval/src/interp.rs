//! A bounded tree-walking interpreter used as the differential reference.

use crate::value::{Cell, EnumVal, StructVal, Value};
use aster_lex::{Diagnostic, Span};
use aster_parse::{BinOp, UnOp};
use aster_types::ty::{Ty, TyStructDef};
use aster_types::typed::{
    TBlock, TExpr, TExprKind, TPattern, TPatternKind, TStmtKind, TypedFn, TypedProgram, VarId,
};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Limits {
    pub steps: u64,
    pub call_depth: usize,
    pub output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 2_000_000,
            call_depth: 256,
            output_bytes: 1_048_576,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeError {
    pub message: String,
    pub span: Option<Span>,
}

impl RuntimeError {
    fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span: Some(span),
        }
    }

    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic::error(self.message.clone(), self.span)
    }
}

#[derive(Clone, Debug)]
pub struct RunResult {
    pub output: String,
    pub return_value: Value,
}

enum Flow {
    Return(Value),
    Break,
    Continue,
}

struct Runner<'a> {
    program: &'a TypedProgram,
    funcs: HashMap<&'a str, &'a TypedFn>,
    env: HashMap<VarId, Cell>,
    scopes: Vec<Vec<VarId>>,
    output: String,
    steps: u64,
    limits: Limits,
    depth: usize,
}

pub fn run_main(program: &TypedProgram, limits: &Limits) -> Result<RunResult, RuntimeError> {
    let mut runner = Runner::new(program, limits.clone());
    let main = program
        .main
        .clone()
        .or_else(|| {
            program
                .funcs
                .iter()
                .find(|f| f.name == "main")
                .map(|f| f.key.clone())
        })
        .ok_or_else(|| RuntimeError {
            message: "no `main` function to run".into(),
            span: None,
        })?;
    let value = runner.call_function(&main, Vec::new(), Span::new(0, 0))?;
    Ok(RunResult {
        output: runner.output,
        return_value: value,
    })
}

impl<'a> Runner<'a> {
    fn new(program: &'a TypedProgram, limits: Limits) -> Self {
        let funcs = program
            .funcs
            .iter()
            .map(|f| (f.key.as_str(), f))
            .collect();
        Self {
            program,
            funcs,
            env: HashMap::new(),
            scopes: Vec::new(),
            output: String::new(),
            steps: 0,
            limits,
            depth: 0,
        }
    }

    fn step(&mut self, span: Span) -> Result<(), RuntimeError> {
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.limits.steps {
            return Err(RuntimeError::new(
                format!("execution step limit of {} exceeded", self.limits.steps),
                span,
            ));
        }
        Ok(())
    }

    fn struct_def(&self, key: &str) -> Option<&TyStructDef> {
        self.program.structs.get(key)
    }

    // ------------------------------------------------------------------
    // Environments
    // ------------------------------------------------------------------

    fn push_scope(&mut self) {
        self.scopes.push(Vec::new());
    }

    fn pop_scope(&mut self) {
        if let Some(ids) = self.scopes.pop() {
            for id in ids {
                self.env.remove(&id);
            }
        }
    }

    fn declare(&mut self, id: VarId, cell: Cell) {
        self.env.insert(id, cell);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(id);
        }
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn call_function(
        &mut self,
        key: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if let Some(intrinsic) = key.strip_prefix("@print_") {
            let value = args.into_iter().next().unwrap_or(Value::Unit);
            let text = match (intrinsic, value) {
                ("str", Value::Str(s)) => s.to_string(),
                ("unit", _) => "()".into(),
                (_, value) => value.display(),
            };
            if self.output.len() + text.len() + 1 > self.limits.output_bytes {
                return Err(RuntimeError::new(
                    format!("output limit of {} bytes exceeded", self.limits.output_bytes),
                    span,
                ));
            }
            self.output.push_str(&text);
            self.output.push('\n');
            return Ok(Value::Unit);
        }
        let function = self
            .funcs
            .get(key)
            .copied()
            .ok_or_else(|| RuntimeError::new(format!("unknown function `{key}`"), span))?;
        if self.depth >= self.limits.call_depth {
            return Err(RuntimeError::new(
                format!("call depth limit of {} exceeded", self.limits.call_depth),
                span,
            ));
        }
        if args.len() != function.params.len() {
            return Err(RuntimeError::new("argument count mismatch", span));
        }
        self.depth += 1;
        let saved_env = self.env.clone();
        let saved_scopes = self.scopes.len();
        self.push_scope();
        for (param, value) in function.params.iter().zip(args) {
            self.declare(param.id, Value::cell(value));
        }
        let result = match self.eval_block(&function.body) {
            Ok(value) => Ok(value),
            Err(Error::Flow(Flow::Return(value))) => Ok(value),
            Err(Error::Flow(_)) => Err(RuntimeError::new(
                "control flow escaped a function",
                function.span,
            )),
            Err(Error::Trap(err)) => Err(err),
        };
        self.env = saved_env;
        self.scopes.truncate(saved_scopes);
        self.depth = self.depth.saturating_sub(1);
        result
    }

    // ------------------------------------------------------------------
    // Blocks and statements
    // ------------------------------------------------------------------

    fn eval_block(&mut self, block: &TBlock) -> Result<Value, Error> {
        self.push_scope();
        for stmt in &block.stmts {
            self.step(stmt.span).map_err(Error::Trap)?;
            match &stmt.kind {
                TStmtKind::Let { id, init, .. } => {
                    let value = self.eval_expr(init)?;
                    self.declare(*id, Value::cell(value));
                }
                TStmtKind::Expr(expr) => {
                    self.eval_expr(expr)?;
                }
            }
        }
        let result = match &block.tail {
            Some(tail) => self.eval_expr(tail),
            None => Ok(Value::Unit),
        };
        self.pop_scope();
        result
    }

    // ------------------------------------------------------------------
    // Places
    // ------------------------------------------------------------------

    fn place(&mut self, expr: &TExpr) -> Result<Cell, Error> {
        match &expr.kind {
            TExprKind::Var(id) => self
                .env
                .get(id)
                .cloned()
                .ok_or_else(|| {
                    Error::Trap(RuntimeError::new(
                        "internal: missing variable",
                        expr.span,
                    ))
                }),
            TExprKind::Field { base, field } => {
                let value = self.eval_expr(base)?;
                match value {
                    Value::Struct(data) => {
                        let key = data.key.clone();
                        let index = self
                            .struct_def(&key)
                            .and_then(|def| def.fields.iter().position(|f| &f.name == field))
                            .ok_or_else(|| {
                                Error::Trap(RuntimeError::new(
                                    format!("struct `{key}` has no field `{field}`"),
                                    expr.span,
                                ))
                            })?;
                        data.fields
                            .get(index)
                            .cloned()
                            .ok_or_else(|| {
                                Error::Trap(RuntimeError::new(
                                    "field index out of range",
                                    expr.span,
                                ))
                            })
                    }
                    _ => Err(Error::Trap(RuntimeError::new(
                        "field access on a non-struct value",
                        expr.span,
                    ))),
                }
            }
            TExprKind::Deref(inner) => {
                let value = self.eval_expr(inner)?;
                match value {
                    Value::Ref(cell) => Ok(cell),
                    _ => Err(Error::Trap(RuntimeError::new(
                        "dereference of a non-reference",
                        expr.span,
                    ))),
                }
            }
            _ => Err(Error::Trap(RuntimeError::new(
                "expression is not a place",
                expr.span,
            ))),
        }
    }

    fn read_place(&mut self, expr: &TExpr) -> Result<Value, Error> {
        let cell = self.place(expr)?;
        let value = cell.borrow().clone();
        Ok(value)
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn eval_expr(&mut self, expr: &TExpr) -> Result<Value, Error> {
        self.step(expr.span).map_err(Error::Trap)?;
        match &expr.kind {
            TExprKind::Int(value) => Ok(match expr.ty {
                Ty::I32 => Value::Int(*value as i32 as i64),
                _ => Value::Int(*value),
            }),
            TExprKind::Float(value) => Ok(Value::Float(*value)),
            TExprKind::Bool(value) => Ok(Value::Bool(*value)),
            TExprKind::Str(value) => Ok(Value::Str(Rc::from(value.as_str()))),
            TExprKind::Unit => Ok(Value::Unit),
            TExprKind::Var(id) => {
                let cell = self.env.get(id).cloned().ok_or_else(|| {
                    Error::Trap(RuntimeError::new(
                        "internal: missing variable",
                        expr.span,
                    ))
                })?;
                let value = cell.borrow().clone();
                Ok(value)
            }
            TExprKind::Unary { op, expr: inner } => {
                let value = self.eval_expr(inner)?;
                match op {
                    UnOp::Neg => match value {
                        Value::Int(v) if expr.ty == Ty::I32 => {
                            Ok(Value::Int((v as i32).wrapping_neg() as i64))
                        }
                        Value::Int(v) => Ok(Value::Int(v.wrapping_neg())),
                        Value::Float(v) => Ok(Value::Float(-v)),
                        _ => Err(Error::Trap(RuntimeError::new(
                            "negation of a non-numeric value",
                            expr.span,
                        ))),
                    },
                    UnOp::Not => match value {
                        Value::Bool(v) => Ok(Value::Bool(!v)),
                        _ => Err(Error::Trap(RuntimeError::new(
                            "logical not on a non-bool",
                            expr.span,
                        ))),
                    },
                    UnOp::BitNot => match value {
                        Value::Int(v) if expr.ty == Ty::I32 => {
                            Ok(Value::Int(!(v as i32) as i64))
                        }
                        Value::Int(v) => Ok(Value::Int(!v)),
                        _ => Err(Error::Trap(RuntimeError::new(
                            "bitwise not on a non-integer",
                            expr.span,
                        ))),
                    },
                    UnOp::Deref => self.read_place(inner),
                }
            }
            TExprKind::Binary { op, lhs, rhs } => {
                let left = self.eval_expr(lhs)?;
                if matches!(op, BinOp::And) {
                    return match left {
                        Value::Bool(false) => Ok(Value::Bool(false)),
                        Value::Bool(true) => self.eval_expr(rhs),
                        _ => Err(Error::Trap(RuntimeError::new(
                            "logical and on a non-bool",
                            expr.span,
                        ))),
                    };
                }
                if matches!(op, BinOp::Or) {
                    return match left {
                        Value::Bool(true) => Ok(Value::Bool(true)),
                        Value::Bool(false) => self.eval_expr(rhs),
                        _ => Err(Error::Trap(RuntimeError::new(
                            "logical or on a non-bool",
                            expr.span,
                        ))),
                    };
                }
                let right = self.eval_expr(rhs)?;
                self.binary(*op, left, right, &expr.ty, expr.span)
            }
            TExprKind::Assign { target, op, value } => {
                let cell = self.place(target)?;
                let new_value = if let Some(op) = op {
                    let old = cell.borrow().clone();
                    let rhs = self.eval_expr(value)?;
                    self.binary(*op, old, rhs, &target.ty, expr.span)?
                } else {
                    self.eval_expr(value)?
                };
                *cell.borrow_mut() = new_value;
                Ok(Value::Unit)
            }
            TExprKind::Call { func, args } => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.eval_expr(arg)?);
                }
                self.call_function(func, values, expr.span).map_err(Error::Trap)
            }
            TExprKind::StructLit { key, fields, .. } => {
                let expected_fields = self
                    .struct_def(key)
                    .map(|def| def.fields.len())
                    .ok_or_else(|| {
                        Error::Trap(RuntimeError::new(
                            format!("missing struct definition `{key}`"),
                            expr.span,
                        ))
                    })?;
                let mut values = Vec::new();
                for (name, value_expr) in fields {
                    let value = self.eval_expr(value_expr)?;
                    let _ = name;
                    values.push(Value::cell(value));
                }
                if values.len() != expected_fields {
                    return Err(Error::Trap(RuntimeError::new(
                        "struct field count mismatch",
                        expr.span,
                    )));
                }
                Ok(Value::Struct(Rc::new(StructVal {
                    key: key.clone(),
                    fields: values,
                })))
            }
            TExprKind::EnumLit {
                key,
                variant,
                fields,
                ..
            } => {
                let mut values = Vec::new();
                for (_, value_expr) in fields {
                    values.push(Value::cell(self.eval_expr(value_expr)?));
                }
                Ok(Value::Enum(Rc::new(EnumVal {
                    key: key.clone(),
                    variant: *variant,
                    fields: values,
                })))
            }
            TExprKind::Field { .. } => self.read_place(expr),
            TExprKind::Borrow { place, .. } => {
                let cell = self.place(place)?;
                Ok(Value::Ref(cell))
            }
            TExprKind::Deref(_) => self.read_place(expr),
            TExprKind::Match { scrutinee, arms } => {
                let value = self.eval_expr(scrutinee)?;
                for arm in arms {
                    let mut bindings = Vec::new();
                    if self.pattern_matches(&arm.pattern, &value, &mut bindings)? {
                        self.push_scope();
                        for (id, cell) in bindings {
                            self.declare(id, cell);
                        }
                        let result = self.eval_expr(&arm.body);
                        self.pop_scope();
                        return result;
                    }
                }
                Err(Error::Trap(RuntimeError::new(
                    "non-exhaustive match at runtime",
                    expr.span,
                )))
            }
            TExprKind::If {
                cond,
                then_expr,
                else_expr,
            } => {
                let condition = self.eval_expr(cond)?;
                match condition {
                    Value::Bool(true) => self.eval_expr(then_expr),
                    Value::Bool(false) => match else_expr {
                        Some(expr) => self.eval_expr(expr),
                        None => Ok(Value::Unit),
                    },
                    _ => Err(Error::Trap(RuntimeError::new(
                        "if condition is not a bool",
                        expr.span,
                    ))),
                }
            }
            TExprKind::While { cond, body } => {
                loop {
                    let condition = self.eval_expr(cond)?;
                    match condition {
                        Value::Bool(false) => break,
                        Value::Bool(true) => match self.eval_block(body) {
                            Ok(_) => {}
                            Err(Error::Flow(Flow::Break)) => break,
                            Err(Error::Flow(Flow::Continue)) => continue,
                            Err(other) => return Err(other),
                        },
                        _ => {
                            return Err(Error::Trap(RuntimeError::new(
                                "while condition is not a bool",
                                expr.span,
                            )))
                        }
                    }
                }
                Ok(Value::Unit)
            }
            TExprKind::Block(block) => self.eval_block(block),
            TExprKind::Cast { expr: inner, to } => {
                let value = self.eval_expr(inner)?;
                cast_value(value, to, expr.span)
            }
            TExprKind::Return(value) => {
                let value = match value {
                    Some(value) => self.eval_expr(value)?,
                    None => Value::Unit,
                };
                Err(Error::Flow(Flow::Return(value)))
            }
            TExprKind::Break => Err(Error::Flow(Flow::Break)),
            TExprKind::Continue => Err(Error::Flow(Flow::Continue)),
        }
    }

    fn binary(
        &mut self,
        op: BinOp,
        left: Value,
        right: Value,
        ty: &Ty,
        span: Span,
    ) -> Result<Value, Error> {
        match (op, left, right) {
            (BinOp::Add, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(a.wrapping_add(b) as i32 as i64))
            }
            (BinOp::Sub, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(a.wrapping_sub(b) as i32 as i64))
            }
            (BinOp::Mul, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(a.wrapping_mul(b) as i32 as i64))
            }
            (BinOp::Add, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.wrapping_add(b))),
            (BinOp::Sub, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.wrapping_sub(b))),
            (BinOp::Mul, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.wrapping_mul(b))),
            (BinOp::Div, Value::Int(_), Value::Int(0)) => Err(Error::Trap(
                RuntimeError::new("integer division by zero", span),
            )),
            (BinOp::Rem, Value::Int(_), Value::Int(0)) => Err(Error::Trap(
                RuntimeError::new("integer remainder by zero", span),
            )),
            (BinOp::Div, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                let a = a as i32;
                let b = b as i32;
                if a == i32::MIN && b == -1 {
                    return Err(Error::Trap(RuntimeError::new(
                        "integer division overflow",
                        span,
                    )));
                }
                Ok(Value::Int((a / b) as i64))
            }
            (BinOp::Rem, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                let a = a as i32;
                let b = b as i32;
                Ok(Value::Int(if b == -1 { 0 } else { (a % b) as i64 }))
            }
            (BinOp::Div, Value::Int(a), Value::Int(b)) => {
                if a == i64::MIN && b == -1 {
                    return Err(Error::Trap(RuntimeError::new(
                        "integer division overflow",
                        span,
                    )));
                }
                Ok(Value::Int(a / b))
            }
            (BinOp::Rem, Value::Int(a), Value::Int(b)) => {
                Ok(Value::Int(if b == -1 { 0 } else { a % b }))
            }
            (BinOp::Add, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a + b)),
            (BinOp::Sub, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a - b)),
            (BinOp::Mul, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a * b)),
            (BinOp::Div, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a / b)),
            (BinOp::Rem, Value::Float(a), Value::Float(b)) => Ok(Value::Float(a % b)),
            (BinOp::Eq, a, b) => Ok(Value::Bool(values_equal(&a, &b, span)?)),
            (BinOp::Ne, a, b) => Ok(Value::Bool(!values_equal(&a, &b, span)?)),
            (BinOp::Lt, a, b) => compare(a, b, span, |o| o.is_lt()),
            (BinOp::Le, a, b) => compare(a, b, span, |o| o.is_le()),
            (BinOp::Gt, a, b) => compare(a, b, span, |o| o.is_gt()),
            (BinOp::Ge, a, b) => compare(a, b, span, |o| o.is_ge()),
            (BinOp::BitAnd, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(((a as i32) & (b as i32)) as i64))
            }
            (BinOp::BitOr, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(((a as i32) | (b as i32)) as i64))
            }
            (BinOp::BitXor, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(((a as i32) ^ (b as i32)) as i64))
            }
            (BinOp::BitAnd, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a & b)),
            (BinOp::BitOr, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a | b)),
            (BinOp::BitXor, Value::Int(a), Value::Int(b)) => Ok(Value::Int(a ^ b)),
            (BinOp::Shl, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(((a as i32).wrapping_shl(b as u32 & 31)) as i64))
            }
            (BinOp::Shr, Value::Int(a), Value::Int(b)) if ty == &Ty::I32 => {
                Ok(Value::Int(((a as i32).wrapping_shr(b as u32 & 31)) as i64))
            }
            (BinOp::Shl, Value::Int(a), Value::Int(b)) => {
                Ok(Value::Int(a.wrapping_shl(b as u32 & 63)))
            }
            (BinOp::Shr, Value::Int(a), Value::Int(b)) => {
                Ok(Value::Int(a.wrapping_shr(b as u32 & 63)))
            }
            (BinOp::And, Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a && b)),
            (BinOp::Or, Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(a || b)),
            _ => Err(Error::Trap(RuntimeError::new(
                "operator applied to incompatible values",
                span,
            ))),
        }
    }

    fn pattern_matches(
        &mut self,
        pattern: &TPattern,
        value: &Value,
        bindings: &mut Vec<(VarId, Cell)>,
    ) -> Result<bool, Error> {
        match &pattern.kind {
            TPatternKind::Wildcard => Ok(true),
            TPatternKind::Binding(id) => {
                bindings.push((*id, Value::cell(value.clone())));
                Ok(true)
            }
            TPatternKind::Int(expected) => match value {
                Value::Int(actual) => {
                    let actual = if pattern.ty == Ty::I32 {
                        *actual as i32 as i64
                    } else {
                        *actual
                    };
                    Ok(actual == *expected)
                }
                _ => Ok(false),
            },
            TPatternKind::Bool(expected) => match value {
                Value::Bool(actual) => Ok(actual == expected),
                _ => Ok(false),
            },
            TPatternKind::Str(expected) => match value {
                Value::Str(actual) => Ok(actual.as_ref() == expected),
                _ => Ok(false),
            },
            TPatternKind::Enum { variant, fields, .. } => match value {
                Value::Enum(data) => {
                    if data.variant != *variant {
                        return Ok(false);
                    }
                    for (pat, cell) in fields.iter().zip(&data.fields) {
                        let field_value = cell.borrow().clone();
                        if !self.pattern_matches(pat, &field_value, bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                _ => Ok(false),
            },
            TPatternKind::Struct { key, fields } => match value {
                Value::Struct(data) => {
                    if &data.key != key {
                        return Ok(false);
                    }
                    for ((_, pat), cell) in fields.iter().zip(&data.fields) {
                        let field_value = cell.borrow().clone();
                        if !self.pattern_matches(pat, &field_value, bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                _ => Ok(false),
            },
            TPatternKind::Ref { inner, .. } => match value {
                Value::Ref(cell) => {
                    let inner_value = cell.borrow().clone();
                    self.pattern_matches(inner, &inner_value, bindings)
                }
                _ => Ok(false),
            },
        }
    }
}

enum Error {
    Trap(RuntimeError),
    Flow(Flow),
}

fn values_equal(a: &Value, b: &Value, span: Span) -> Result<bool, Error> {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => Ok(a == b),
        (Value::Float(a), Value::Float(b)) => Ok(a == b),
        (Value::Bool(a), Value::Bool(b)) => Ok(a == b),
        (Value::Unit, Value::Unit) => Ok(true),
        (Value::Str(a), Value::Str(b)) => Ok(a == b),
        _ => Err(Error::Trap(RuntimeError::new(
            "equality on incompatible values",
            span,
        ))),
    }
}

fn compare(
    a: Value,
    b: Value,
    span: Span,
    pred: impl Fn(std::cmp::Ordering) -> bool,
) -> Result<Value, Error> {
    let ordering = match (a, b) {
        (Value::Int(a), Value::Int(b)) => a.cmp(&b),
        (Value::Float(a), Value::Float(b)) => a
            .partial_cmp(&b)
            .ok_or_else(|| Error::Trap(RuntimeError::new("float comparison with NaN", span)))?,
        _ => {
            return Err(Error::Trap(RuntimeError::new(
                "ordering on incompatible values",
                span,
            )))
        }
    };
    Ok(Value::Bool(pred(ordering)))
}

fn cast_value(value: Value, to: &Ty, span: Span) -> Result<Value, Error> {
    match (value, to) {
        (value @ Value::Ref(_), Ty::Ref { .. }) => Ok(value),
        (Value::Int(v), Ty::I32) => Ok(Value::Int(v as i32 as i64)),
        (Value::Int(v), Ty::I64) => Ok(Value::Int(v)),
        (Value::Int(v), Ty::F64) => Ok(Value::Float(v as f64)),
        (Value::Float(v), Ty::F64) => Ok(Value::Float(v)),
        (Value::Float(v), Ty::I32) => {
            if !v.is_finite() || v < i32::MIN as f64 || v > i32::MAX as f64 {
                return Err(Error::Trap(RuntimeError::new(
                    "float to i32 conversion is out of range",
                    span,
                )));
            }
            Ok(Value::Int(v as i32 as i64))
        }
        (Value::Float(v), Ty::I64) => {
            if !v.is_finite() || v < i64::MIN as f64 || v > i64::MAX as f64 {
                return Err(Error::Trap(RuntimeError::new(
                    "float to i64 conversion is out of range",
                    span,
                )));
            }
            Ok(Value::Int(v as i64))
        }
        _ => Err(Error::Trap(RuntimeError::new(
            "invalid numeric cast",
            span,
        ))),
    }
}
