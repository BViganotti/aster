//! The type checker: declaration resolution, monomorphization, traits,
//! pattern checking, and conservative exhaustiveness.

use crate::resolve::{collect, validate_impl_target, Decls};
use crate::traits::implements;
use crate::ty::{Ty, TyEnumDef, TyField, TyImpl, TyStructDef, TyVariant};
use crate::typed::*;
use crate::unify::{apply, unify, Subst};
use aster_lex::{Diagnostic, IntSuffix, Span};
use aster_parse::{
    BinOp, Block, EnumDecl, Expr, ExprKind, FnDecl, ImplDecl, MatchArm, Pattern, PatternKind,
    PatternLiteral, Program, SelfMode, StmtKind, StructDecl, TraitMethod, Type, UnOp,
    VariantFields,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type GenericSubst = HashMap<String, Ty>;

pub const MAX_TYPE_DEPTH: usize = 256;
pub const MAX_BOUND_DEPTH: usize = 64;

#[derive(Clone, Debug, Default)]
pub struct CheckOptions {
    pub require_main: bool,
}

pub fn check(program: &Program, options: &CheckOptions) -> Result<TypedProgram, Diagnostic> {
    let decls = collect(program)?;
    Checker::new(decls).run(options)
}

struct FnTask {
    key: String,
    display_name: String,
    decl: FnDecl,
    subst: GenericSubst,
    self_ty: Option<Ty>,
    trait_name: Option<String>,
    trait_method: Option<TraitMethod>,
    origin: FnOrigin,
    params: Vec<Ty>,
    ret: Ty,
}

#[derive(Clone)]
struct VarInfo {
    id: VarId,
    ty: Ty,
    mutable: bool,
}

struct FnCtx {
    scopes: Vec<HashMap<String, VarInfo>>,
    next_var: VarId,
    ret: Ty,
    loop_depth: usize,
    self_ty: Option<Ty>,
    subst: GenericSubst,
}

impl FnCtx {
    fn lookup(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn declare(&mut self, name: String, ty: Ty, mutable: bool, span: Span) -> VarId {
        let _ = span;
        let id = self.next_var;
        self.next_var += 1;
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name,
                VarInfo {
                    id,
                    ty,
                    mutable,
                },
            );
        }
        id
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
}

struct Checker<'a> {
    decls: Decls<'a>,
    structs: BTreeMap<String, TyStructDef>,
    enums: BTreeMap<String, TyEnumDef>,
    funcs: BTreeMap<String, TypedFn>,
    sigs: HashMap<String, (Vec<Ty>, Ty)>,
    checking: BTreeSet<String>,
    typed_impls: BTreeMap<(Option<String>, String), TyImpl>,
    next_ty_var: u32,
    main: Option<String>,
}

impl<'a> Checker<'a> {
    fn new(decls: Decls<'a>) -> Self {
        Self {
            decls,
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            funcs: BTreeMap::new(),
            sigs: HashMap::new(),
            checking: BTreeSet::new(),
            typed_impls: BTreeMap::new(),
            next_ty_var: 1,
            main: None,
        }
    }

    fn run(mut self, options: &CheckOptions) -> Result<TypedProgram, Diagnostic> {
        if let Some(main) = self.decls.funcs.get("main").copied() {
            self.main = Some("main".into());
            if !main.generics.is_empty() {
                return Err(Diagnostic::error(
                    "`main` cannot have generic parameters",
                    main.name_span,
                ));
            }
            if !main.params.is_empty() {
                return Err(Diagnostic::error(
                    "`main` cannot take parameters",
                    main.name_span,
                ));
            }
            let task = self.make_task(
                main,
                HashMap::new(),
                None,
                FnOrigin::Free,
                None,
                None,
            )?;
            if !matches!(task.ret, Ty::Unit | Ty::I32) {
                return Err(Diagnostic::error(
                    "`main` must return i32 or ()",
                    main.name_span,
                ));
            }
            self.check_instance(task)?;
        } else if options.require_main {
            return Err(Diagnostic::error(
                "no `main` function found",
                Span::new(0, 0),
            ));
        }

        // Check every non-generic free function, even if unused.
        let names: Vec<String> = self.decls.funcs.keys().cloned().collect();
        for name in names {
            let decl = self.decls.funcs[&name].clone();
            if !decl.generics.is_empty() {
                continue;
            }
            let task = self.make_task(&decl, HashMap::new(), None, FnOrigin::Free, None, None)?;
            self.check_instance(task)?;
        }

        // Check concrete impl methods. Generic impls are instantiated on use.
        let impls: Vec<ImplDecl> = self.decls.impls.iter().map(|i| (*i).clone()).collect();
        for imp in &impls {
            if !imp.generics.is_empty() {
                continue;
            }
            validate_impl_target(&imp.self_ty, &imp.generics, &self.decls)?;
            let self_ty = self.resolve_type(&imp.self_ty, &HashMap::new(), None, 0)?;
            if has_var(&self_ty) {
                continue;
            }
            for method in &imp.methods {
                if !method.generics.is_empty() {
                    continue;
                }
                let trait_method = imp.trait_name.as_ref().and_then(|name| {
                    self.decls
                        .traits
                        .get(name)
                        .and_then(|t| t.methods.iter().find(|m| m.name == method.name).cloned())
                });
                let task = self.make_task(
                    method,
                    HashMap::new(),
                    Some(self_ty.clone()),
                    if imp.trait_name.is_some() {
                        FnOrigin::Trait
                    } else {
                        FnOrigin::Inherent
                    },
                    imp.trait_name.clone(),
                    trait_method,
                )?;
                self.check_instance(task)?;
            }
        }

        self.structs
            .retain(|_, def| !def.args.iter().any(has_var));
        self.enums
            .retain(|_, def| !def.args.iter().any(has_var));
        let funcs: Vec<TypedFn> = self.funcs.into_values().collect();
        Ok(TypedProgram {
            structs: self.structs,
            enums: self.enums,
            funcs,
            traits: self.decls.traits.keys().cloned().collect(),
            impls: self.typed_impls.into_values().collect(),
            main: self.main,
        })
    }

    fn fresh_ty(&mut self) -> Ty {
        let id = self.next_ty_var;
        self.next_ty_var = self.next_ty_var.saturating_add(1);
        Ty::Var(id)
    }

    fn err(&self, message: impl Into<String>, span: Span) -> Diagnostic {
        Diagnostic::error(message, span)
    }

    // ------------------------------------------------------------------
    // Type resolution and instantiation
    // ------------------------------------------------------------------

    fn resolve_type(
        &mut self,
        ty: &Type,
        subst: &GenericSubst,
        self_ty: Option<&Ty>,
        depth: usize,
    ) -> Result<Ty, Diagnostic> {
        if depth > MAX_TYPE_DEPTH {
            return Err(self.err(
                format!("type instantiation depth limit of {MAX_TYPE_DEPTH} exceeded"),
                ty.span(),
            ));
        }
        match ty {
            Type::Unit(_) => Ok(Ty::Unit),
            Type::SelfType(span) => self_ty.cloned().ok_or_else(|| {
                self.err("`Self` is only allowed inside an impl", *span)
            }),
            Type::Ref {
                mutable, inner, ..
            } => {
                let inner = self.resolve_type(inner, subst, self_ty, depth + 1)?;
                Ok(Ty::r#ref(*mutable, inner))
            }
            Type::Name { name, args, span } => {
                if let Some(ty) = subst.get(name) {
                    if !args.is_empty() {
                        return Err(self.err(
                            format!("generic parameter `{name}` cannot take type arguments"),
                            *span,
                        ));
                    }
                    return Ok(ty.clone());
                }
                match name.as_str() {
                    "i32" => self.no_args(args, span).map(|_| Ty::I32),
                    "i64" => self.no_args(args, span).map(|_| Ty::I64),
                    "f64" => self.no_args(args, span).map(|_| Ty::F64),
                    "bool" => self.no_args(args, span).map(|_| Ty::Bool),
                    "str" => self.no_args(args, span).map(|_| Ty::Str),
                    _ => {
                        if let Some(decl) = self.decls.structs.get(name).copied() {
                            if decl.generics.len() != args.len() {
                                return Err(self.err(
                                    format!(
                                        "struct `{name}` expects {} type arguments, found {}",
                                        decl.generics.len(),
                                        args.len()
                                    ),
                                    *span,
                                ));
                            }
                            let mut resolved = Vec::with_capacity(args.len());
                            for arg in args {
                                resolved.push(self.resolve_type(
                                    arg,
                                    subst,
                                    self_ty,
                                    depth + 1,
                                )?);
                            }
                            self.ensure_struct(name, &resolved, decl, depth + 1)?;
                            Ok(Ty::Struct(name.clone(), resolved))
                        } else if let Some(decl) = self.decls.enums.get(name).copied() {
                            if decl.generics.len() != args.len() {
                                return Err(self.err(
                                    format!(
                                        "enum `{name}` expects {} type arguments, found {}",
                                        decl.generics.len(),
                                        args.len()
                                    ),
                                    *span,
                                ));
                            }
                            let mut resolved = Vec::with_capacity(args.len());
                            for arg in args {
                                resolved.push(self.resolve_type(
                                    arg,
                                    subst,
                                    self_ty,
                                    depth + 1,
                                )?);
                            }
                            self.ensure_enum(name, &resolved, decl, depth + 1)?;
                            Ok(Ty::Enum(name.clone(), resolved))
                        } else {
                            Err(self.err(format!("unknown type `{name}`"), *span))
                        }
                    }
                }
            }
        }
    }

    fn no_args(&self, args: &[Type], span: &Span) -> Result<(), Diagnostic> {
        if args.is_empty() {
            Ok(())
        } else {
            Err(self.err("primitive types do not take type arguments", *span))
        }
    }

    fn ensure_struct(
        &mut self,
        name: &str,
        args: &[Ty],
        decl: &StructDecl,
        depth: usize,
    ) -> Result<String, Diagnostic> {
        if depth > MAX_TYPE_DEPTH {
            return Err(self.err(
                format!("type instantiation depth limit of {MAX_TYPE_DEPTH} exceeded"),
                decl.name_span,
            ));
        }
        let key = Ty::Struct(name.to_string(), args.to_vec()).key();
        if self.structs.contains_key(&key) {
            return Ok(key);
        }
        let mut subst = HashMap::new();
        for (param, arg) in decl.generics.iter().zip(args) {
            subst.insert(param.name.clone(), arg.clone());
        }
        // Placeholder breaks cycles through pointer-represented aggregates.
        self.structs.insert(
            key.clone(),
            TyStructDef {
                key: key.clone(),
                name: name.to_string(),
                args: args.to_vec(),
                fields: Vec::new(),
                span: decl.name_span,
            },
        );
        let mut fields = Vec::new();
        for field in &decl.fields {
            let ty = self.resolve_type(&field.ty, &subst, None, depth + 1)?;
            if matches!(ty, Ty::Ref { .. }) {
                return Err(self.err(
                    "reference fields are not supported in structs; keep borrows in locals",
                    field.span,
                ));
            }
            fields.push(TyField {
                name: field.name.clone(),
                ty,
            });
        }
        if let Some(def) = self.structs.get_mut(&key) {
            def.fields = fields;
        }
        Ok(key)
    }

    fn ensure_enum(
        &mut self,
        name: &str,
        args: &[Ty],
        decl: &EnumDecl,
        depth: usize,
    ) -> Result<String, Diagnostic> {
        if depth > MAX_TYPE_DEPTH {
            return Err(self.err(
                format!("type instantiation depth limit of {MAX_TYPE_DEPTH} exceeded"),
                decl.name_span,
            ));
        }
        let key = Ty::Enum(name.to_string(), args.to_vec()).key();
        if self.enums.contains_key(&key) {
            return Ok(key);
        }
        let mut subst = HashMap::new();
        for (param, arg) in decl.generics.iter().zip(args) {
            subst.insert(param.name.clone(), arg.clone());
        }
        self.enums.insert(
            key.clone(),
            TyEnumDef {
                key: key.clone(),
                name: name.to_string(),
                args: args.to_vec(),
                variants: Vec::new(),
                span: decl.name_span,
            },
        );
        let mut variants = Vec::new();
        for variant in &decl.variants {
            let (fields, tuple) = match &variant.fields {
                VariantFields::Unit => (Vec::new(), false),
                VariantFields::Tuple(types) => {
                    let mut fields = Vec::new();
                    for (idx, ty) in types.iter().enumerate() {
                        let resolved = self.resolve_type(ty, &subst, None, depth + 1)?;
                        if matches!(resolved, Ty::Ref { .. }) {
                            return Err(self.err(
                                "reference fields are not supported in enums",
                                ty.span(),
                            ));
                        }
                        fields.push(TyField {
                            name: idx.to_string(),
                            ty: resolved,
                        });
                    }
                    (fields, true)
                }
                VariantFields::Named(fields) => {
                    let mut resolved = Vec::new();
                    for field in fields {
                        let ty = self.resolve_type(&field.ty, &subst, None, depth + 1)?;
                        if matches!(ty, Ty::Ref { .. }) {
                            return Err(self.err(
                                "reference fields are not supported in enums",
                                field.span,
                            ));
                        }
                        resolved.push(TyField {
                            name: field.name.clone(),
                            ty,
                        });
                    }
                    (resolved, false)
                }
            };
            variants.push(TyVariant {
                name: variant.name.clone(),
                fields,
                tuple,
                span: variant.name_span,
            });
        }
        if let Some(def) = self.enums.get_mut(&key) {
            def.variants = variants;
        }
        Ok(key)
    }

    fn type_args_key(&self, subst: &GenericSubst, names: &[String]) -> String {
        let mut out = String::new();
        for name in names {
            let ty = subst.get(name).cloned().unwrap_or(Ty::Unit);
            out.push('$');
            out.push_str(&ty.key());
        }
        out
    }

    fn check_generic_bounds(
        &mut self,
        generics: &[aster_parse::GenericParam],
        subst: &GenericSubst,
        span: Span,
    ) -> Result<(), Diagnostic> {
        for generic in generics {
            let ty = subst
                .get(&generic.name)
                .cloned()
                .ok_or_else(|| self.err(format!("unbound generic `{}`", generic.name), span))?;
            if has_var(&ty) {
                return Err(self.err(
                    format!("unresolved type parameter `{}`", generic.name),
                    span,
                ));
            }
            for bound in &generic.bounds {
                if !self.implements_generic(&ty, bound, 0)? {
                    return Err(Diagnostic::error(
                        format!(
                            "type `{}` does not implement trait `{}` required by `{}`",
                            ty.display_name(),
                            bound,
                            generic.name
                        ),
                        span,
                    ));
                }
            }
        }
        Ok(())
    }

    fn implements_generic(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        depth: usize,
    ) -> Result<bool, Diagnostic> {
        if depth > MAX_BOUND_DEPTH {
            return Ok(false);
        }
        let candidates: Vec<ImplDecl> = self
            .decls
            .impls
            .iter()
            .filter(|imp| imp.trait_name.as_deref() == Some(trait_name))
            .map(|imp| (*imp).clone())
            .collect();
        for imp in candidates {
            let mut subst: GenericSubst = HashMap::new();
            let mut fresh: Vec<(String, Ty)> = Vec::new();
            for generic in &imp.generics {
                let var = self.fresh_ty();
                subst.insert(generic.name.clone(), var.clone());
                fresh.push((generic.name.clone(), var));
            }
            let self_ast_ty = self.resolve_type(&imp.self_ty, &subst, None, 0)?;
            let mut candidate = Subst::new();
            if !unify(&self_ast_ty, ty, &mut candidate) {
                continue;
            }
            let mut ok = true;
            for (_, var) in &fresh {
                if has_var(&apply(var, &candidate)) {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            let mut bounds_ok = true;
            for generic in &imp.generics {
                let var = fresh
                    .iter()
                    .find(|(name, _)| name == &generic.name)
                    .map(|(_, var)| var)
                    .unwrap_or(&Ty::Unit);
                let concrete = apply(var, &candidate);
                for bound in &generic.bounds {
                    if !self.implements_generic(&concrete, bound, depth + 1)? {
                        bounds_ok = false;
                        break;
                    }
                }
                if !bounds_ok {
                    break;
                }
            }
            if bounds_ok {
                return Ok(true);
            }
        }
        // Fully concrete typed impls, including ones already instantiated.
        Ok(implements(&self.typed_impls.values().cloned().collect::<Vec<_>>(), ty, trait_name))
    }

    // ------------------------------------------------------------------
    // Function instantiation and bodies
    // ------------------------------------------------------------------

    fn make_task(
        &mut self,
        decl: &FnDecl,
        subst: GenericSubst,
        self_ty: Option<Ty>,
        origin: FnOrigin,
        trait_name: Option<String>,
        trait_method: Option<TraitMethod>,
    ) -> Result<FnTask, Diagnostic> {
        let mut params = Vec::new();
        for param in &decl.params {
            let ty = match param.self_mode {
                SelfMode::None => {
                    self.resolve_type(&param.ty, &subst, self_ty.as_ref(), 0)?
                }
                SelfMode::Value => self_ty.clone().ok_or_else(|| {
                    self.err("`self` is only allowed in methods", param.span)
                })?,
                SelfMode::Shared => {
                    let inner = self_ty.clone().ok_or_else(|| {
                        self.err("`self` is only allowed in methods", param.span)
                    })?;
                    Ty::r#ref(false, inner)
                }
                SelfMode::Mut => {
                    let inner = self_ty.clone().ok_or_else(|| {
                        self.err("`self` is only allowed in methods", param.span)
                    })?;
                    Ty::r#ref(true, inner)
                }
            };
            params.push(ty);
        }
        let ret = self.resolve_type(&decl.ret, &subst, self_ty.as_ref(), 0)?;
        self.check_generic_bounds(&decl.generics, &subst, decl.name_span)?;
        let key = self.function_key(decl, &subst, origin, trait_name.as_deref(), self_ty.as_ref());
        Ok(FnTask {
            key,
            display_name: decl.name.clone(),
            decl: decl.clone(),
            subst,
            self_ty,
            trait_name,
            trait_method,
            origin,
            params,
            ret,
        })
    }

    fn function_key(
        &self,
        decl: &FnDecl,
        subst: &GenericSubst,
        origin: FnOrigin,
        trait_name: Option<&str>,
        self_ty: Option<&Ty>,
    ) -> String {
        let mut key = String::new();
        match origin {
            FnOrigin::Free => key.push_str(&decl.name),
            FnOrigin::Inherent => {
                key.push('@');
                key.push_str("inherent$");
                key.push_str(&self_ty.map(Ty::key).unwrap_or_else(|| "self".into()));
                key.push('$');
                key.push_str(&decl.name);
            }
            FnOrigin::Trait => {
                key.push('@');
                key.push_str("trait$");
                key.push_str(trait_name.unwrap_or("?"));
                key.push('$');
                key.push_str(&self_ty.map(Ty::key).unwrap_or_else(|| "self".into()));
                key.push('$');
                key.push_str(&decl.name);
            }
        }
        if !decl.generics.is_empty() {
            let names: Vec<String> = decl.generics.iter().map(|g| g.name.clone()).collect();
            key.push_str(&self.type_args_key(subst, &names));
        }
        key
    }

    fn check_instance(&mut self, task: FnTask) -> Result<(), Diagnostic> {
        if self.funcs.contains_key(&task.key) {
            return Ok(());
        }
        if !self.checking.insert(task.key.clone()) {
            return Ok(());
        }
        self.sigs
            .insert(task.key.clone(), (task.params.clone(), task.ret.clone()));
        let result = self.check_body(&task);
        self.checking.remove(&task.key);
        let typed = result?;
        self.funcs.insert(task.key.clone(), typed);
        Ok(())
    }

    fn check_body(&mut self, task: &FnTask) -> Result<TypedFn, Diagnostic> {
        if task.origin == FnOrigin::Trait {
            if let (Some(trait_name), Some(trait_method)) =
                (&task.trait_name, &task.trait_method)
            {
                self.validate_trait_method(task, trait_name, trait_method)?;
            }
        }
        let mut ctx = FnCtx {
            scopes: vec![HashMap::new()],
            next_var: 0,
            ret: task.ret.clone(),
            loop_depth: 0,
            self_ty: task.self_ty.clone(),
            subst: task.subst.clone(),
        };
        let mut params = Vec::new();
        for (param, ty) in task.decl.params.iter().zip(&task.params) {
            let id = ctx.declare(param.name.clone(), ty.clone(), false, param.name_span);
            params.push(TypedParam {
                id,
                name: param.name.clone(),
                ty: ty.clone(),
                self_mode: param.self_mode,
                span: param.span,
            });
        }
        let body = match &task.decl.body {
            Some(body) => body,
            None => return Err(self.err("function has no body", task.decl.name_span)),
        };
        let block = self.check_block(&mut ctx, body, Some(&task.ret))?;
        let body_ty = block.ty();
        let diverges = block
            .tail
            .as_ref()
            .map(|expr| expr.ty == Ty::Never)
            .unwrap_or(false)
            || block
                .stmts
                .last()
                .map(|stmt| matches!(&stmt.kind, TStmtKind::Expr(expr) if expr.ty == Ty::Never))
                .unwrap_or(false);
        if body_ty != Ty::Never && !diverges && !types_equal(&body_ty, &task.ret) {
            return Err(Diagnostic::error(
                format!(
                    "function `{}` returns `{}` but its body has type `{}`",
                    task.display_name,
                    task.ret.display_name(),
                    body_ty.display_name()
                ),
                task.decl.name_span,
            ));
        }
        Ok(TypedFn {
            key: task.key.clone(),
            name: task.display_name.clone(),
            params,
            ret: task.ret.clone(),
            body: block,
            span: task.decl.span,
            origin: task.origin,
            self_ty: task.self_ty.clone(),
            trait_name: task.trait_name.clone(),
        })
    }

    fn validate_trait_method(
        &mut self,
        task: &FnTask,
        trait_name: &str,
        trait_method: &TraitMethod,
    ) -> Result<(), Diagnostic> {
        let self_ty = task.self_ty.clone().ok_or_else(|| {
            self.err("trait method has no self type", task.decl.name_span)
        })?;
        if trait_method.params.len() != task.decl.params.len() {
            return Err(Diagnostic::error(
                format!(
                    "method `{}` has {} parameters but trait `{trait_name}` declares {}",
                    task.decl.name,
                    task.decl.params.len(),
                    trait_method.params.len()
                ),
                task.decl.name_span,
            ));
        }
        for (observed, declared) in task.decl.params.iter().zip(&trait_method.params) {
            if observed.self_mode != declared.self_mode {
                return Err(Diagnostic::error(
                    format!("method `{}` has a different `self` mode than the trait", task.decl.name),
                    observed.span,
                ));
            }
            if observed.self_mode != SelfMode::None {
                continue;
            }
            let expected = self.resolve_type(&declared.ty, &HashMap::new(), Some(&self_ty), 0)?;
            let actual = self.resolve_type(&observed.ty, &task.subst, Some(&self_ty), 0)?;
            if !types_equal(&expected, &actual) {
                return Err(Diagnostic::error(
                    format!(
                        "method `{}` parameter type `{}` does not match trait type `{}`",
                        task.decl.name,
                        actual.display_name(),
                        expected.display_name()
                    ),
                    observed.name_span,
                ));
            }
        }
        let expected_ret = self.resolve_type(&trait_method.ret, &HashMap::new(), Some(&self_ty), 0)?;
        if !types_equal(&expected_ret, &task.ret) {
            return Err(Diagnostic::error(
                format!(
                    "method `{}` returns `{}` but trait `{trait_name}` declares `{}`",
                    task.decl.name,
                    task.ret.display_name(),
                    expected_ret.display_name()
                ),
                task.decl.name_span,
            ));
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Blocks, statements, expressions
    // ------------------------------------------------------------------

    fn check_block(
        &mut self,
        ctx: &mut FnCtx,
        block: &Block,
        expected: Option<&Ty>,
    ) -> Result<TBlock, Diagnostic> {
        ctx.push_scope();
        let mut stmts = Vec::new();
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let {
                    mutable,
                    name,
                    name_span,
                    ty,
                    init,
                } => {
                    let declared = match ty {
                        Some(ty) => Some(self.resolve_type(ty, &ctx.subst, ctx.self_ty.as_ref(), 0)?),
                        None => None,
                    };
                    let init = self.check_expr(ctx, init, declared.as_ref())?;
                    let ty = match declared {
                        Some(ty) => {
                            let init = self.coerce(init, &ty, stmt.span)?;
                            (init, ty)
                        }
                        None => {
                            let ty = init.ty.clone();
                            if has_var(&ty) {
                                return Err(self.err(
                                    "cannot infer a concrete type for this binding",
                                    stmt.span,
                                ));
                            }
                            (init, ty)
                        }
                    };
                    let id = ctx.declare(name.clone(), ty.1.clone(), *mutable, *name_span);
                    stmts.push(TStmt {
                        kind: TStmtKind::Let {
                            id,
                            name: name.clone(),
                            mutable: *mutable,
                            ty: ty.1,
                            init: ty.0,
                        },
                        span: stmt.span,
                    });
                }
                StmtKind::Expr(expr) => {
                    let expr = self.check_expr(ctx, expr, None)?;
                    stmts.push(TStmt {
                        kind: TStmtKind::Expr(expr),
                        span: stmt.span,
                    });
                }
            }
        }
        let tail = match &block.tail {
            Some(expr) => {
                let expr = self.check_expr(ctx, expr, expected)?;
                let expr_span = expr.span;
                match expected {
                    Some(expected) => Some(Box::new(self.coerce(expr, expected, expr_span)?)),
                    None => Some(Box::new(expr)),
                }
            }
            None => None,
        };
        ctx.pop_scope();
        Ok(TBlock {
            stmts,
            tail,
            span: block.span,
        })
    }

    fn check_expr(
        &mut self,
        ctx: &mut FnCtx,
        expr: &Expr,
        expected: Option<&Ty>,
    ) -> Result<TExpr, Diagnostic> {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Int(value, suffix) => {
                let ty = match suffix {
                    Some(IntSuffix::I32) => Ty::I32,
                    Some(IntSuffix::I64) => Ty::I64,
                    None => match expected {
                        Some(Ty::I64) => Ty::I64,
                        Some(Ty::F64) => {
                            return Ok(TExpr {
                                kind: TExprKind::Float(*value as f64),
                                ty: Ty::F64,
                                span,
                            })
                        }
                        _ => Ty::I32,
                    },
                };
                if ty == Ty::I32 && i32::try_from(*value).is_err() {
                    return Err(self.err(
                        "integer literal does not fit in i32; add an `i64` suffix",
                        span,
                    ));
                }
                Ok(TExpr {
                    kind: TExprKind::Int(*value),
                    ty,
                    span,
                })
            }
            ExprKind::Float(value) => Ok(TExpr {
                kind: TExprKind::Float(*value),
                ty: Ty::F64,
                span,
            }),
            ExprKind::Bool(value) => Ok(TExpr {
                kind: TExprKind::Bool(*value),
                ty: Ty::Bool,
                span,
            }),
            ExprKind::Str(value) => Ok(TExpr {
                kind: TExprKind::Str(value.clone()),
                ty: Ty::Str,
                span,
            }),
            ExprKind::Unit => Ok(TExpr {
                kind: TExprKind::Unit,
                ty: Ty::Unit,
                span,
            }),
            ExprKind::Ident(name) => {
                if let Some(var) = ctx.lookup(name).cloned() {
                    return Ok(TExpr {
                        kind: TExprKind::Var(var.id),
                        ty: var.ty,
                        span,
                    });
                }
                if let Some((enum_key, enum_ty, variant)) =
                    self.resolve_unit_variant(name, expected, span)?
                {
                    return Ok(TExpr {
                        kind: TExprKind::EnumLit {
                            key: enum_key,
                            name: enum_ty.display_name(),
                            variant,
                            variant_name: name.clone(),
                            fields: Vec::new(),
                        },
                        ty: enum_ty,
                        span,
                    });
                }
                if self.decls.funcs.contains_key(name) {
                    return Err(self.err(
                        format!("function `{name}` cannot be used as a value"),
                        span,
                    ));
                }
                Err(self.err(format!("unknown name `{name}`"), span))
            }
            ExprKind::Unary { op, expr: inner } => {
                let inner_ty = self.check_expr(ctx, inner, None)?;
                let (ty, kind) = match op {
                    UnOp::Neg => {
                        if !inner_ty.ty.is_numeric() {
                            return Err(self.err(
                                format!("cannot negate a value of type `{}`", inner_ty.ty),
                                span,
                            ));
                        }
                        (inner_ty.ty.clone(), TExprKind::Unary {
                            op: *op,
                            expr: Box::new(inner_ty),
                        })
                    }
                    UnOp::Not => {
                        if inner_ty.ty != Ty::Bool {
                            return Err(self.err("`!` requires a bool operand", span));
                        }
                        (Ty::Bool, TExprKind::Unary {
                            op: *op,
                            expr: Box::new(inner_ty),
                        })
                    }
                    UnOp::BitNot => {
                        if !inner_ty.ty.is_integer() {
                            return Err(self.err("`~` requires an integer operand", span));
                        }
                        (inner_ty.ty.clone(), TExprKind::Unary {
                            op: *op,
                            expr: Box::new(inner_ty),
                        })
                    }
                    UnOp::Deref => match inner_ty.ty.clone() {
                        Ty::Ref { inner, .. } => ((*inner).clone(), TExprKind::Deref(Box::new(inner_ty))),
                        other => {
                            return Err(self.err(
                                format!("cannot dereference a value of type `{other}`"),
                                span,
                            ))
                        }
                    },
                };
                Ok(TExpr { kind, ty, span })
            }
            ExprKind::Binary { op, lhs, rhs } => self.check_binary(ctx, *op, lhs, rhs, span),
            ExprKind::Assign { target, op, value } => {
                self.check_assign(ctx, target, *op, value, span)
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.check_call(ctx, callee, type_args, args, span, expected),
            ExprKind::MethodCall {
                receiver,
                method,
                method_span,
                type_args,
                args,
            } => self.check_method_call(
                ctx,
                receiver,
                method,
                *method_span,
                type_args,
                args,
                span,
            ),
            ExprKind::Field {
                base,
                field,
                field_span,
            } => {
                let base = self.check_expr(ctx, base, None)?;
                self.check_field(base, field, *field_span, span)
            }
            ExprKind::StructLit {
                name,
                name_span,
                fields,
            } => self.check_struct_or_variant_lit(ctx, name, *name_span, fields, expected, span),
            ExprKind::Match { scrutinee, arms } => {
                self.check_match(ctx, scrutinee, arms, expected, span)
            }
            ExprKind::If {
                cond,
                then_block,
                else_expr,
            } => self.check_if(ctx, cond, then_block, else_expr.as_deref(), expected, span),
            ExprKind::While { cond, body } => {
                let cond = self.check_expr(ctx, cond, Some(&Ty::Bool))?;
                let cond = self.coerce(cond, &Ty::Bool, span)?;
                ctx.loop_depth += 1;
                let body = self.check_block(ctx, body, None)?;
                ctx.loop_depth -= 1;
                Ok(TExpr {
                    kind: TExprKind::While {
                        cond: Box::new(cond),
                        body,
                    },
                    ty: Ty::Unit,
                    span,
                })
            }
            ExprKind::Block(block) => {
                let block = self.check_block(ctx, block, expected)?;
                let ty = block.ty();
                Ok(TExpr {
                    kind: TExprKind::Block(block),
                    ty,
                    span,
                })
            }
            ExprKind::Borrow { mutable, expr: inner } => {
                let typed = self.check_expr(ctx, inner, None)?;
                if !is_place(&typed) {
                    return Err(self.err(
                        "cannot borrow a temporary value",
                        inner.span,
                    ));
                }
                let (mutability, ty) = self.place_info(ctx, &typed)?;
                if *mutable && !mutability {
                    return Err(self.err(
                        "cannot mutably borrow an immutable place",
                        inner.span,
                    ));
                }
                Ok(TExpr {
                    kind: TExprKind::Borrow {
                        mutable: *mutable,
                        place: Box::new(typed),
                    },
                    ty: Ty::r#ref(*mutable, ty),
                    span,
                })
            }
            ExprKind::Deref(inner) => {
                let typed = self.check_expr(ctx, inner, None)?;
                match typed.ty.clone() {
                    Ty::Ref { inner: pointee, .. } => Ok(TExpr {
                        kind: TExprKind::Deref(Box::new(typed)),
                        ty: (*pointee).clone(),
                        span,
                    }),
                    other => Err(self.err(
                        format!("cannot dereference a value of type `{other}`"),
                        span,
                    )),
                }
            }
            ExprKind::Cast { expr: inner, ty } => {
                let typed = self.check_expr(ctx, inner, None)?;
                let target = self.resolve_type(ty, &ctx.subst, ctx.self_ty.as_ref(), 0)?;
                if !typed.ty.is_numeric() || !target.is_numeric() {
                    return Err(self.err("casts are only allowed between numeric types", span));
                }
                Ok(TExpr {
                    kind: TExprKind::Cast {
                        expr: Box::new(typed),
                        to: target.clone(),
                    },
                    ty: target,
                    span,
                })
            }
            ExprKind::Return(value) => {
                let value = match value {
                    Some(value) => {
                        let ret = ctx.ret.clone();
                        let typed = self.check_expr(ctx, value, Some(&ret))?;
                        Some(Box::new(self.coerce(typed, &ret, value.span)?))
                    }
                    None => {
                        if ctx.ret != Ty::Unit {
                            return Err(self.err(
                                format!(
                                    "`return` without a value in a function returning `{}`",
                                    ctx.ret
                                ),
                                span,
                            ));
                        }
                        None
                    }
                };
                Ok(TExpr {
                    kind: TExprKind::Return(value),
                    ty: Ty::Never,
                    span,
                })
            }
            ExprKind::Break => {
                if ctx.loop_depth == 0 {
                    return Err(self.err("`break` outside of a loop", span));
                }
                Ok(TExpr {
                    kind: TExprKind::Break,
                    ty: Ty::Never,
                    span,
                })
            }
            ExprKind::Continue => {
                if ctx.loop_depth == 0 {
                    return Err(self.err("`continue` outside of a loop", span));
                }
                Ok(TExpr {
                    kind: TExprKind::Continue,
                    ty: Ty::Never,
                    span,
                })
            }
        }
    }

    // Remaining expression helpers are below.
}

impl FnCtx {
    fn var_by_id(&self, id: VarId) -> Option<&VarInfo> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|s| s.values())
            .find(|v| v.id == id)
    }
}

fn types_equal(a: &Ty, b: &Ty) -> bool {
    a == b
}

fn has_var(ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) => true,
        Ty::Ref { inner, .. } => has_var(inner),
        Ty::Struct(_, args) | Ty::Enum(_, args) => args.iter().any(has_var),
        _ => false,
    }
}

fn join_numeric(a: &Ty, b: &Ty) -> Option<Ty> {
    if a == b && a.is_numeric() {
        return Some(a.clone());
    }
    match (a, b) {
        (Ty::I32, Ty::I64) | (Ty::I64, Ty::I32) => Some(Ty::I64),
        (Ty::F64, Ty::I32)
        | (Ty::I32, Ty::F64)
        | (Ty::F64, Ty::I64)
        | (Ty::I64, Ty::F64) => Some(Ty::F64),
        _ => None,
    }
}

impl<'a> Checker<'a> {
    fn coerce(
        &self,
        expr: TExpr,
        target: &Ty,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        if types_equal(&expr.ty, target) {
            return Ok(expr);
        }
        if expr.ty == Ty::Never {
            return Ok(TExpr {
                kind: expr.kind,
                ty: target.clone(),
                span: expr.span,
            });
        }
        if let TExprKind::Int(value) = &expr.kind {
            match target {
                Ty::I32 => {
                    if i32::try_from(*value).is_ok() {
                        return Ok(TExpr {
                            kind: TExprKind::Int(*value),
                            ty: Ty::I32,
                            span,
                        });
                    }
                }
                Ty::I64 => {
                    return Ok(TExpr {
                        kind: TExprKind::Int(*value),
                        ty: Ty::I64,
                        span,
                    })
                }
                Ty::F64 => {
                    return Ok(TExpr {
                        kind: TExprKind::Float(*value as f64),
                        ty: Ty::F64,
                        span,
                    })
                }
                _ => {}
            }
        }
        let numeric_ok = matches!(
            (&expr.ty, target),
            (Ty::I32, Ty::I64)
                | (Ty::I32, Ty::F64)
                | (Ty::I64, Ty::F64)
        );
        let ref_ok = matches!(
            (&expr.ty, target),
            (
                Ty::Ref {
                    mutable: true,
                    inner: a
                },
                Ty::Ref {
                    mutable: false,
                    inner: b
                }
            ) if types_equal(a, b)
        );
        if numeric_ok || ref_ok {
            return Ok(TExpr {
                kind: TExprKind::Cast {
                    expr: Box::new(expr),
                    to: target.clone(),
                },
                ty: target.clone(),
                span,
            });
        }
        Err(Diagnostic::error(
            format!(
                "expected `{}`, found `{}`",
                target.display_name(),
                expr.ty.display_name()
            ),
            span,
        ))
    }

    fn check_binary(
        &mut self,
        ctx: &mut FnCtx,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let lhs_ty = self.check_expr(ctx, lhs, None)?;
        let rhs_ty = self.check_expr(ctx, rhs, Some(&lhs_ty.ty))?;
        match op {
            BinOp::And | BinOp::Or => {
                let lhs_ty = self.coerce(lhs_ty, &Ty::Bool, lhs.span)?;
                let rhs_ty = self.coerce(rhs_ty, &Ty::Bool, rhs.span)?;
                Ok(TExpr {
                    kind: TExprKind::Binary {
                        op,
                        lhs: Box::new(lhs_ty),
                        rhs: Box::new(rhs_ty),
                    },
                    ty: Ty::Bool,
                    span,
                })
            }
            BinOp::Eq | BinOp::Ne => {
                let operand_ty = if types_equal(&lhs_ty.ty, &rhs_ty.ty) {
                    lhs_ty.ty.clone()
                } else if let Some(ty) = join_numeric(&lhs_ty.ty, &rhs_ty.ty) {
                    ty
                } else {
                    return Err(self.err(
                        format!(
                            "cannot compare `{}` with `{}`",
                            lhs_ty.ty.display_name(),
                            rhs_ty.ty.display_name()
                        ),
                        span,
                    ));
                };
                if !matches!(
                    operand_ty,
                    Ty::I32 | Ty::I64 | Ty::F64 | Ty::Bool | Ty::Unit
                ) {
                    return Err(self.err(
                        format!(
                            "type `{}` does not support equality in this subset",
                            operand_ty.display_name()
                        ),
                        span,
                    ));
                }
                let lhs_ty = self.coerce(lhs_ty, &operand_ty, lhs.span)?;
                let rhs_ty = self.coerce(rhs_ty, &operand_ty, rhs.span)?;
                Ok(TExpr {
                    kind: TExprKind::Binary {
                        op,
                        lhs: Box::new(lhs_ty),
                        rhs: Box::new(rhs_ty),
                    },
                    ty: Ty::Bool,
                    span,
                })
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let operand_ty = join_numeric(&lhs_ty.ty, &rhs_ty.ty).ok_or_else(|| {
                    self.err(
                        format!(
                            "cannot order `{}` and `{}`",
                            lhs_ty.ty.display_name(),
                            rhs_ty.ty.display_name()
                        ),
                        span,
                    )
                })?;
                let lhs_ty = self.coerce(lhs_ty, &operand_ty, lhs.span)?;
                let rhs_ty = self.coerce(rhs_ty, &operand_ty, rhs.span)?;
                Ok(TExpr {
                    kind: TExprKind::Binary {
                        op,
                        lhs: Box::new(lhs_ty),
                        rhs: Box::new(rhs_ty),
                    },
                    ty: Ty::Bool,
                    span,
                })
            }
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Rem => {
                let operand_ty = join_numeric(&lhs_ty.ty, &rhs_ty.ty).ok_or_else(|| {
                    self.err(
                        format!(
                            "arithmetic requires numeric operands, found `{}` and `{}`",
                            lhs_ty.ty.display_name(),
                            rhs_ty.ty.display_name()
                        ),
                        span,
                    )
                })?;
                let lhs_ty = self.coerce(lhs_ty, &operand_ty, lhs.span)?;
                let rhs_ty = self.coerce(rhs_ty, &operand_ty, rhs.span)?;
                Ok(TExpr {
                    kind: TExprKind::Binary {
                        op,
                        lhs: Box::new(lhs_ty),
                        rhs: Box::new(rhs_ty),
                    },
                    ty: operand_ty,
                    span,
                })
            }
            BinOp::BitAnd
            | BinOp::BitOr
            | BinOp::BitXor
            | BinOp::Shl
            | BinOp::Shr => {
                let operand_ty = join_numeric(&lhs_ty.ty, &rhs_ty.ty).ok_or_else(|| {
                    self.err(
                        format!(
                            "bitwise operators require integer operands, found `{}` and `{}`",
                            lhs_ty.ty.display_name(),
                            rhs_ty.ty.display_name()
                        ),
                        span,
                    )
                })?;
                if !operand_ty.is_integer() {
                    return Err(self.err("bitwise operators require integer operands", span));
                }
                let lhs_ty = self.coerce(lhs_ty, &operand_ty, lhs.span)?;
                let rhs_ty = self.coerce(rhs_ty, &operand_ty, rhs.span)?;
                Ok(TExpr {
                    kind: TExprKind::Binary {
                        op,
                        lhs: Box::new(lhs_ty),
                        rhs: Box::new(rhs_ty),
                    },
                    ty: operand_ty,
                    span,
                })
            }
        }
    }

    fn check_assign(
        &mut self,
        ctx: &mut FnCtx,
        target: &Expr,
        op: Option<BinOp>,
        value: &Expr,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let target_ty = self.check_expr(ctx, target, None)?;
        let (mutable, place_ty) = self.place_info(ctx, &target_ty)?;
        if !mutable {
            return Err(self.err("cannot assign to an immutable place", target.span));
        }
        let value_ty = self.check_expr(ctx, value, Some(&place_ty))?;
        if let Some(op) = op {
            let numeric = matches!(place_ty, Ty::I32 | Ty::I64 | Ty::F64)
                && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem);
            let bitwise = place_ty.is_integer()
                && matches!(
                    op,
                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr
                );
            if !numeric && !bitwise {
                return Err(self.err(
                    format!(
                        "operator `{}` is not valid for assignment to `{}`",
                        op.text(),
                        place_ty.display_name()
                    ),
                    span,
                ));
            }
            let value_ty = self.coerce(value_ty, &place_ty, value.span)?;
            Ok(TExpr {
                kind: TExprKind::Assign {
                    target: Box::new(target_ty),
                    op: Some(op),
                    value: Box::new(value_ty),
                },
                ty: Ty::Unit,
                span,
            })
        } else {
            let value_ty = self.coerce(value_ty, &place_ty, value.span)?;
            Ok(TExpr {
                kind: TExprKind::Assign {
                    target: Box::new(target_ty),
                    op: None,
                    value: Box::new(value_ty),
                },
                ty: Ty::Unit,
                span,
            })
        }
    }

    fn place_info(&self, ctx: &FnCtx, expr: &TExpr) -> Result<(bool, Ty), Diagnostic> {
        match &expr.kind {
            TExprKind::Var(id) => {
                let var = ctx.var_by_id(*id).ok_or_else(|| {
                    Diagnostic::error(format!("internal: unknown variable {id}"), expr.span)
                })?;
                Ok((var.mutable, var.ty.clone()))
            }
            TExprKind::Field { base, .. } => {
                let (mutable, _) = self.place_info(ctx, base)?;
                Ok((mutable, expr.ty.clone()))
            }
            TExprKind::Deref(inner) => match &inner.ty {
                Ty::Ref { mutable, inner } => Ok((*mutable, inner.as_ref().clone())),
                _ => Ok((false, expr.ty.clone())),
            },
            _ => Ok((false, expr.ty.clone())),
        }
    }

    fn check_field(
        &mut self,
        base: TExpr,
        field: &str,
        field_span: Span,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let mut base = base;
        while let Ty::Ref { inner, .. } = base.ty.clone() {
            let inner_ty = (*inner).clone();
            base = TExpr {
                kind: TExprKind::Deref(Box::new(base)),
                ty: inner_ty,
                span,
            };
        }
        match base.ty.clone() {
            Ty::Struct(name, args) => {
                let key = Ty::Struct(name.clone(), args.clone()).key();
                let def = self.structs.get(&key).ok_or_else(|| {
                    self.err(format!("internal: missing layout for `{}`", base.ty), span)
                })?;
                let field_ty = def
                    .fields
                    .iter()
                    .find(|f| f.name == field)
                    .map(|f| f.ty.clone())
                    .ok_or_else(|| {
                        Diagnostic::error(
                            format!(
                                "struct `{}` has no field `{}`",
                                def.name, field
                            ),
                            field_span,
                        )
                    })?;
                Ok(TExpr {
                    kind: TExprKind::Field {
                        base: Box::new(base),
                        field: field.to_string(),
                    },
                    ty: field_ty,
                    span,
                })
            }
            other => Err(Diagnostic::error(
                format!("type `{}` has no field `{}`", other.display_name(), field),
                field_span,
            )),
        }
    }
}

impl<'a> Checker<'a> {
    fn check_call(
        &mut self,
        ctx: &mut FnCtx,
        callee: &Expr,
        type_args: &[Type],
        args: &[Expr],
        span: Span,
        expected: Option<&Ty>,
    ) -> Result<TExpr, Diagnostic> {
        let name = match &callee.kind {
            ExprKind::Ident(name) => name.clone(),
            _ => {
                return Err(self.err(
                    "only named functions and enum variants can be called",
                    callee.span,
                ))
            }
        };
        if ctx.lookup(&name).is_some() {
            return Err(self.err(
                format!("`{name}` is a variable, not a function"),
                callee.span,
            ));
        }
        if name == "src_len" {
            if !type_args.is_empty() || !args.is_empty() {
                return Err(self.err("`src_len` takes no arguments", span));
            }
            return Ok(TExpr {
                kind: TExprKind::Call {
                    func: "@src_len".into(),
                    args: Vec::new(),
                },
                ty: Ty::I32,
                span,
            });
        }
        if name == "src_byte" {
            if !type_args.is_empty() || args.len() != 1 {
                return Err(self.err("`src_byte` takes exactly one i32 argument", span));
            }
            let index = self.check_expr(ctx, &args[0], Some(&Ty::I32))?;
            let index = self.coerce(index, &Ty::I32, args[0].span)?;
            return Ok(TExpr {
                kind: TExprKind::Call {
                    func: "@src_byte".into(),
                    args: vec![index],
                },
                ty: Ty::I32,
                span,
            });
        }
        if name == "print" {
            if !type_args.is_empty() {
                return Err(self.err("`print` does not take type arguments", span));
            }
            if args.len() != 1 {
                return Err(self.err(
                    format!("`print` expects 1 argument, found {}", args.len()),
                    span,
                ));
            }
            let value = self.check_expr(ctx, &args[0], None)?;
            if !value.ty.is_printable() {
                return Err(self.err(
                    format!("cannot print a value of type `{}`", value.ty.display_name()),
                    args[0].span,
                ));
            }
            return Ok(TExpr {
                kind: TExprKind::Call {
                    func: format!("@print_{}", value.ty.key()),
                    args: vec![value],
                },
                ty: Ty::Unit,
                span,
            });
        }
        if let Some(decl) = self.decls.funcs.get(&name).copied() {
            return self.check_free_call(ctx, decl, type_args, args, span);
        }
        self.check_variant_call(ctx, &name, callee.span, type_args, args, span, expected)
    }

    fn resolve_params(
        &mut self,
        decl: &FnDecl,
        subst: &GenericSubst,
        self_ty: Option<&Ty>,
    ) -> Result<Vec<Ty>, Diagnostic> {
        let mut params = Vec::new();
        for param in &decl.params {
            let ty = match param.self_mode {
                SelfMode::None => self.resolve_type(&param.ty, subst, self_ty, 0)?,
                SelfMode::Value => self_ty
                    .cloned()
                    .ok_or_else(|| self.err("`self` outside a method", param.span))?,
                SelfMode::Shared => Ty::r#ref(
                    false,
                    self_ty
                        .cloned()
                        .ok_or_else(|| self.err("`self` outside a method", param.span))?,
                ),
                SelfMode::Mut => Ty::r#ref(
                    true,
                    self_ty
                        .cloned()
                        .ok_or_else(|| self.err("`self` outside a method", param.span))?,
                ),
            };
            params.push(ty);
        }
        Ok(params)
    }

    fn check_free_call(
        &mut self,
        ctx: &mut FnCtx,
        decl: &FnDecl,
        type_args: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        if args.len() != decl.params.len() {
            return Err(self.err(
                format!(
                    "function `{}` expects {} arguments, found {}",
                    decl.name,
                    decl.params.len(),
                    args.len()
                ),
                span,
            ));
        }
        if decl.generics.is_empty() {
            if !type_args.is_empty() {
                return Err(self.err(
                    format!("function `{}` is not generic", decl.name),
                    span,
                ));
            }
            let params = self.resolve_params(decl, &HashMap::new(), None)?;
            let mut typed_args = Vec::new();
            for (arg, param_ty) in args.iter().zip(&params) {
                let typed = self.check_expr(ctx, arg, Some(param_ty))?;
                typed_args.push(self.coerce(typed, param_ty, arg.span)?);
            }
            let task = self.make_task(decl, HashMap::new(), None, FnOrigin::Free, None, None)?;
            let ret = task.ret.clone();
            self.check_instance(task)?;
            return Ok(TExpr {
                kind: TExprKind::Call {
                    func: decl.name.clone(),
                    args: typed_args,
                },
                ty: ret,
                span,
            });
        }

        let mut subst: GenericSubst = HashMap::new();
        if !type_args.is_empty() {
            if type_args.len() != decl.generics.len() {
                return Err(self.err(
                    format!(
                        "function `{}` expects {} type arguments, found {}",
                        decl.name,
                        decl.generics.len(),
                        type_args.len()
                    ),
                    span,
                ));
            }
            for (generic, ty) in decl.generics.iter().zip(type_args) {
                let resolved = self.resolve_type(ty, &ctx.subst, ctx.self_ty.as_ref(), 0)?;
                subst.insert(generic.name.clone(), resolved);
            }
        }
        for generic in &decl.generics {
            if !subst.contains_key(&generic.name) {
                let var = self.fresh_ty();
                subst.insert(generic.name.clone(), var);
            }
        }
        let mut type_vars = Subst::new();
        let params = self.resolve_params(decl, &subst, None)?;
        let mut typed_args = Vec::new();
        for (arg, param_ty) in args.iter().zip(&params) {
            let typed = self.check_expr(ctx, arg, Some(param_ty))?;
            if typed.ty != Ty::Never {
                if !unify(param_ty, &typed.ty, &mut type_vars) {
                    return Err(self.err(
                        format!(
                            "argument type `{}` does not match parameter type `{}`",
                            typed.ty.display_name(),
                            apply(param_ty, &type_vars).display_name()
                        ),
                        arg.span,
                    ));
                }
            }
            typed_args.push(typed);
        }
        let mut concrete: GenericSubst = HashMap::new();
        for generic in &decl.generics {
            let value = subst.get(&generic.name).cloned().unwrap_or(Ty::Unit);
            let value = apply(&value, &type_vars);
            if has_var(&value) {
                return Err(self.err(
                    format!(
                        "cannot infer type parameter `{}` for function `{}`; add a turbofish",
                        generic.name, decl.name
                    ),
                    span,
                ));
            }
            concrete.insert(generic.name.clone(), value);
        }
        let key = self.function_key(decl, &concrete, FnOrigin::Free, None, None);
        let task = self.make_task(decl, concrete, None, FnOrigin::Free, None, None)?;
        let ret = task.ret.clone();
        let params = task.params.clone();
        self.check_instance(task)?;
        for (typed, param_ty) in typed_args.iter_mut().zip(&params) {
            let body = typed.clone();
            *typed = self.coerce(body, param_ty, span)?;
        }
        Ok(TExpr {
            kind: TExprKind::Call {
                func: key,
                args: typed_args,
            },
            ty: ret,
            span,
        })
    }

    fn check_variant_call(
        &mut self,
        ctx: &mut FnCtx,
        name: &str,
        name_span: Span,
        type_args: &[Type],
        args: &[Expr],
        span: Span,
        expected: Option<&Ty>,
    ) -> Result<TExpr, Diagnostic> {
        let mut candidates: Vec<(EnumDecl, Vec<Ty>)> = Vec::new();
        if let Some(Ty::Enum(enum_name, enum_args)) = expected {
            if let Some(decl) = self.decls.enums.get(enum_name).copied() {
                candidates.push((decl.clone(), enum_args.clone()));
            }
        }
        if candidates.is_empty() {
            for decl in self.decls.enums.values().copied() {
                if decl.variants.iter().any(|v| v.name == name) {
                    candidates.push((decl.clone(), Vec::new()));
                }
            }
        }
        if candidates.is_empty() {
            return Err(self.err(
                format!("no function or enum variant named `{name}`"),
                name_span,
            ));
        }
        let mut matches = Vec::new();
        let mut last_error = None;
        for (decl, fixed_args) in candidates {
            match self.try_variant_call(ctx, &decl, fixed_args, name, type_args, args, span) {
                Ok(expr) => matches.push(expr),
                Err(err) => last_error = Some(err),
            }
        }
        if matches.len() == 1 {
            return Ok(matches.remove(0));
        }
        if matches.len() > 1 {
            return Err(self.err(
                format!("enum variant `{name}` is ambiguous; add a type annotation"),
                name_span,
            ));
        }
        Err(last_error.unwrap_or_else(|| {
            self.err(format!("enum variant `{name}` cannot be constructed here"), span)
        }))
    }

    fn try_variant_call(
        &mut self,
        ctx: &mut FnCtx,
        decl: &EnumDecl,
        fixed_args: Vec<Ty>,
        name: &str,
        type_args: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let variant_index = decl
            .variants
            .iter()
            .position(|v| v.name == name)
            .ok_or_else(|| {
                self.err(
                    format!("enum `{}` has no variant `{name}`", decl.name),
                    span,
                )
            })?;
        let variant = &decl.variants[variant_index];
        let tys = match &variant.fields {
            VariantFields::Unit => Vec::new(),
            VariantFields::Tuple(tys) => tys.clone(),
            VariantFields::Named(fields) => {
                if !args.is_empty() || type_args.is_empty() {
                    return Err(self.err(
                        format!("variant `{name}` has named fields; use `{name} {{ ... }}`"),
                        span,
                    ));
                }
                fields.iter().map(|f| f.ty.clone()).collect()
            }
        };
        if tys.len() != args.len() {
            return Err(self.err(
                format!(
                    "variant `{name}` expects {} fields, found {}",
                    tys.len(),
                    args.len()
                ),
                span,
            ));
        }
        let mut subst: GenericSubst = HashMap::new();
        if !fixed_args.is_empty() {
            if fixed_args.len() != decl.generics.len() {
                return Err(self.err("enum type argument count mismatch", span));
            }
            for (generic, ty) in decl.generics.iter().zip(fixed_args) {
                subst.insert(generic.name.clone(), ty);
            }
        } else if !type_args.is_empty() {
            if type_args.len() != decl.generics.len() {
                return Err(self.err(
                    format!(
                        "enum `{}` expects {} type arguments, found {}",
                        decl.name,
                        decl.generics.len(),
                        type_args.len()
                    ),
                    span,
                ));
            }
            for (generic, ty) in decl.generics.iter().zip(type_args) {
                let ty = self.resolve_type(ty, &ctx.subst, ctx.self_ty.as_ref(), 0)?;
                subst.insert(generic.name.clone(), ty);
            }
        }
        for generic in &decl.generics {
            if !subst.contains_key(&generic.name) {
                let var = self.fresh_ty();
                subst.insert(generic.name.clone(), var);
            }
        }
        let mut type_vars = Subst::new();
        let mut typed_args = Vec::new();
        for (arg, field_ty) in args.iter().zip(&tys) {
            let field_ty = self.resolve_type(field_ty, &subst, None, 0)?;
            let typed = self.check_expr(ctx, arg, Some(&field_ty))?;
            if typed.ty != Ty::Never && !unify(&field_ty, &typed.ty, &mut type_vars) {
                return Err(self.err(
                    format!(
                        "variant field type `{}` does not match argument type `{}`",
                        field_ty.display_name(),
                        typed.ty.display_name()
                    ),
                    arg.span,
                ));
            }
            typed_args.push(typed);
        }
        let mut concrete = Vec::new();
        for generic in &decl.generics {
            let value = apply(
                subst.get(&generic.name).unwrap_or(&Ty::Unit),
                &type_vars,
            );
            if has_var(&value) {
                return Err(self.err(
                    format!(
                        "cannot infer type parameter `{}` for enum `{}`",
                        generic.name, decl.name
                    ),
                    span,
                ));
            }
            concrete.push(value);
        }
        let mut concrete_subst = subst.clone();
        for (idx, generic) in decl.generics.iter().enumerate() {
            concrete_subst.insert(generic.name.clone(), concrete[idx].clone());
        }
        self.check_generic_bounds(&decl.generics, &concrete_subst, span)?;
        let key = self.ensure_enum(&decl.name, &concrete, decl, 0)?;
        let def = self.enums.get(&key).ok_or_else(|| {
            self.err(format!("internal: missing enum layout `{}`", decl.name), span)
        })?;
        let variant_fields = def.variants[variant_index].fields.clone();
        let mut fields = Vec::new();
        for (idx, arg) in typed_args.into_iter().enumerate() {
            let field_name = variant_fields
                .get(idx)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| idx.to_string());
            let field_ty = variant_fields
                .get(idx)
                .map(|f| f.ty.clone())
                .unwrap_or(Ty::Unit);
            fields.push((field_name, self.coerce(arg, &field_ty, span)?));
        }
        Ok(TExpr {
            kind: TExprKind::EnumLit {
                key,
                name: decl.name.clone(),
                variant: variant_index,
                variant_name: name.to_string(),
                fields,
            },
            ty: Ty::Enum(decl.name.clone(), concrete),
            span,
        })
    }

    fn resolve_unit_variant(
        &mut self,
        name: &str,
        expected: Option<&Ty>,
        span: Span,
    ) -> Result<Option<(String, Ty, usize)>, Diagnostic> {
        if let Some(Ty::Enum(enum_name, enum_args)) = expected {
            if let Some(decl) = self.decls.enums.get(enum_name).copied() {
                let idx = match decl.variants.iter().position(|v| v.name == name) {
                    Some(idx) => idx,
                    None => return Ok(None),
                };
                let variant = &decl.variants[idx];
                if !matches!(variant.fields, VariantFields::Unit) {
                    return Err(self.err(
                        format!(
                            "variant `{name}` expects fields; use a call or struct literal"
                        ),
                        span,
                    ));
                }
                self.check_generic_bounds(&decl.generics, &enum_args_subst(decl, enum_args), span)?;
                let key = self.ensure_enum(enum_name, enum_args, decl, 0)?;
                return Ok(Some((
                    key,
                    Ty::Enum(enum_name.clone(), enum_args.clone()),
                    idx,
                )));
            }
        }
        let mut found: Vec<(EnumDecl, usize)> = Vec::new();
        let mut generic_seen = None;
        for decl in self.decls.enums.values().copied() {
            if let Some(idx) = decl.variants.iter().position(|v| v.name == name) {
                if !matches!(decl.variants[idx].fields, VariantFields::Unit) {
                    continue;
                }
                if decl.generics.is_empty() {
                    found.push((decl.clone(), idx));
                } else {
                    generic_seen = Some(decl.name.clone());
                }
            }
        }
        if found.len() > 1 {
            return Err(self.err(
                format!("unit variant `{name}` is ambiguous; add a type annotation"),
                span,
            ));
        }
        if let Some((decl, idx)) = found.pop() {
            let key = self.ensure_enum(&decl.name, &[], &decl, 0)?;
            return Ok(Some((key, Ty::Enum(decl.name, Vec::new()), idx)));
        }
        if let Some(enum_name) = generic_seen {
            return Err(self.err(
                format!(
                    "cannot infer type arguments for generic enum `{enum_name}`; add a type annotation"
                ),
                span,
            ));
        }
        Ok(None)
    }

    fn check_struct_or_variant_lit(
        &mut self,
        ctx: &mut FnCtx,
        name: &str,
        name_span: Span,
        fields: &[aster_parse::FieldInit],
        expected: Option<&Ty>,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let mut seen = BTreeSet::new();
        for field in fields {
            if !seen.insert(field.name.clone()) {
                return Err(self.err(
                    format!("duplicate field `{}` in literal", field.name),
                    field.name_span,
                ));
            }
        }
        if let Some(decl) = self.decls.structs.get(name).copied() {
            let args = match expected {
                Some(Ty::Struct(expected_name, args)) if expected_name == name => args.clone(),
                _ => {
                    if decl.generics.is_empty() {
                        Vec::new()
                    } else {
                        (0..decl.generics.len()).map(|_| self.fresh_ty()).collect()
                    }
                }
            };
            if args.len() != decl.generics.len() {
                return Err(self.err(
                    format!(
                        "struct `{name}` expects {} type arguments, found {}",
                        decl.generics.len(),
                        args.len()
                    ),
                    name_span,
                ));
            }
            let mut subst: GenericSubst = HashMap::new();
            for (generic, arg) in decl.generics.iter().zip(&args) {
                subst.insert(generic.name.clone(), arg.clone());
            }
            let mut type_vars = Subst::new();
            let declared: BTreeSet<String> =
                decl.fields.iter().map(|f| f.name.clone()).collect();
            for field in fields {
                if !declared.contains(&field.name) {
                    return Err(self.err(
                        format!("struct `{name}` has no field `{}`", field.name),
                        field.name_span,
                    ));
                }
            }
            let mut typed_fields = Vec::new();
            for field_def in &decl.fields {
                let init = fields
                    .iter()
                    .find(|f| f.name == field_def.name)
                    .ok_or_else(|| {
                        self.err(
                            format!(
                                "missing field `{}` in literal for `{}`",
                                field_def.name, name
                            ),
                            name_span,
                        )
                    })?;
                let field_ty = self.resolve_type(&field_def.ty, &subst, None, 0)?;
                let value = self.check_expr(ctx, &init.value, Some(&field_ty))?;
                if has_var(&field_ty) {
                    if value.ty != Ty::Never && !unify(&field_ty, &value.ty, &mut type_vars) {
                        return Err(self.err(
                            format!(
                                "field `{}` expects `{}`, found `{}`",
                                field_def.name,
                                apply(&field_ty, &type_vars).display_name(),
                                value.ty.display_name()
                            ),
                            init.value.span,
                        ));
                    }
                    typed_fields.push((field_def.name.clone(), value));
                } else {
                    typed_fields.push((
                        field_def.name.clone(),
                        self.coerce(value, &field_ty, init.value.span)?,
                    ));
                }
            }
            let mut concrete = Vec::new();
            for generic in &decl.generics {
                let value = apply(
                    subst.get(&generic.name).unwrap_or(&Ty::Unit),
                    &type_vars,
                );
                if has_var(&value) {
                    return Err(self.err(
                        format!(
                            "cannot infer type parameter `{}` for struct `{}`",
                            generic.name, name
                        ),
                        name_span,
                    ));
                }
                concrete.push(value);
            }
            let mut concrete_subst = subst.clone();
            for (idx, generic) in decl.generics.iter().enumerate() {
                concrete_subst.insert(generic.name.clone(), concrete[idx].clone());
            }
            self.check_generic_bounds(&decl.generics, &concrete_subst, name_span)?;
            let key = self.ensure_struct(name, &concrete, decl, 0)?;
            let def = self.structs.get(&key).ok_or_else(|| {
                self.err(format!("internal: missing struct layout `{name}`"), span)
            })?;
            let layout_fields = def.fields.clone();
            for (field_name, value) in typed_fields.iter_mut() {
                let field_ty = layout_fields
                    .iter()
                    .find(|f| &f.name == field_name)
                    .map(|f| f.ty.clone())
                    .unwrap_or(Ty::Unit);
                let body = value.clone();
                *value = self.coerce(body, &field_ty, span)?;
            }
            return Ok(TExpr {
                kind: TExprKind::StructLit {
                    key,
                    name: name.to_string(),
                    fields: typed_fields,
                },
                ty: Ty::Struct(name.to_string(), concrete),
                span,
            });
        }

        // Named enum variant literal.
        let mut candidates: Vec<(EnumDecl, Vec<Ty>)> = Vec::new();
        if let Some(Ty::Enum(enum_name, enum_args)) = expected {
            if let Some(decl) = self.decls.enums.get(enum_name).copied() {
                candidates.push((decl.clone(), enum_args.clone()));
            }
        }
        if candidates.is_empty() {
            for decl in self.decls.enums.values().copied() {
                if let Some(v) = decl.variants.iter().find(|v| v.name == name) {
                    if matches!(v.fields, VariantFields::Named(_)) {
                        candidates.push((decl.clone(), Vec::new()));
                    }
                }
            }
        }
        let mut successes = Vec::new();
        let mut last_error = None;
        for (decl, fixed_args) in candidates {
            match self.try_named_variant_lit(
                ctx,
                &decl,
                fixed_args,
                name,
                fields,
                span,
            ) {
                Ok(expr) => successes.push(expr),
                Err(err) => last_error = Some(err),
            }
        }
        match successes.len() {
            1 => Ok(successes.remove(0)),
            0 => Err(last_error.unwrap_or_else(|| {
                self.err(format!("unknown struct or enum variant `{name}`"), name_span)
            })),
            _ => Err(self.err(
                format!("enum variant `{name}` is ambiguous; add a type annotation"),
                name_span,
            )),
        }
    }

    fn try_named_variant_lit(
        &mut self,
        ctx: &mut FnCtx,
        decl: &EnumDecl,
        fixed_args: Vec<Ty>,
        name: &str,
        fields: &[aster_parse::FieldInit],
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let variant_index = decl
            .variants
            .iter()
            .position(|v| v.name == name)
            .ok_or_else(|| self.err(format!("enum `{}` has no variant `{name}`", decl.name), span))?;
        let declared = match &decl.variants[variant_index].fields {
            VariantFields::Named(fields) => fields.clone(),
            _ => {
                return Err(self.err(
                    format!("variant `{name}` does not have named fields"),
                    span,
                ))
            }
        };
        let mut names = BTreeSet::new();
        for field in &declared {
            names.insert(field.name.clone());
        }
        for field in fields {
            if !names.contains(&field.name) {
                return Err(self.err(
                    format!("variant `{name}` has no field `{}`", field.name),
                    field.name_span,
                ));
            }
        }
        let mut subst: GenericSubst = HashMap::new();
        if !fixed_args.is_empty() {
            for (generic, ty) in decl.generics.iter().zip(fixed_args) {
                subst.insert(generic.name.clone(), ty);
            }
        }
        for generic in &decl.generics {
            if !subst.contains_key(&generic.name) {
                let var = self.fresh_ty();
                subst.insert(generic.name.clone(), var);
            }
        }
        let mut type_vars = Subst::new();
        let mut typed_fields = Vec::new();
        for field_def in &declared {
            let init = fields
                .iter()
                .find(|f| f.name == field_def.name)
                .ok_or_else(|| {
                    self.err(
                        format!("missing field `{}` in variant `{name}`", field_def.name),
                        span,
                    )
                })?;
            let field_ty = self.resolve_type(&field_def.ty, &subst, None, 0)?;
            let value = self.check_expr(ctx, &init.value, Some(&field_ty))?;
            if value.ty != Ty::Never && !unify(&field_ty, &value.ty, &mut type_vars) {
                return Err(self.err(
                    format!(
                        "field `{}` expects `{}`, found `{}`",
                        field_def.name,
                        apply(&field_ty, &type_vars).display_name(),
                        value.ty.display_name()
                    ),
                    init.value.span,
                ));
            }
            typed_fields.push((field_def.name.clone(), value));
        }
        let mut concrete = Vec::new();
        for generic in &decl.generics {
            let value = apply(
                subst.get(&generic.name).unwrap_or(&Ty::Unit),
                &type_vars,
            );
            if has_var(&value) {
                return Err(self.err(
                    format!(
                        "cannot infer type parameter `{}` for enum `{}`",
                        generic.name, decl.name
                    ),
                    span,
                ));
            }
            concrete.push(value);
        }
        let mut concrete_subst = subst.clone();
        for (idx, generic) in decl.generics.iter().enumerate() {
            concrete_subst.insert(generic.name.clone(), concrete[idx].clone());
        }
        self.check_generic_bounds(&decl.generics, &concrete_subst, span)?;
        let key = self.ensure_enum(&decl.name, &concrete, decl, 0)?;
        return Ok(TExpr {
            kind: TExprKind::EnumLit {
                key,
                name: decl.name.clone(),
                variant: variant_index,
                variant_name: name.to_string(),
                fields: typed_fields,
            },
            ty: Ty::Enum(decl.name.clone(), concrete),
            span,
        });
    }
}

fn enum_args_subst(decl: &EnumDecl, args: &[Ty]) -> GenericSubst {
    let mut subst = GenericSubst::new();
    for (generic, arg) in decl.generics.iter().zip(args) {
        subst.insert(generic.name.clone(), arg.clone());
    }
    subst
}


fn join_types(a: &Ty, b: &Ty, span: Span) -> Result<Ty, Diagnostic> {
    if types_equal(a, b) {
        return Ok(a.clone());
    }
    if a == &Ty::Never {
        return Ok(b.clone());
    }
    if b == &Ty::Never {
        return Ok(a.clone());
    }
    if let Some(ty) = join_numeric(a, b) {
        return Ok(ty);
    }
    Err(Diagnostic::error(
        format!(
            "incompatible branch types `{}` and `{}`",
            a.display_name(),
            b.display_name()
        ),
        span,
    ))
}

impl<'a> Checker<'a> {
    fn check_if(
        &mut self,
        ctx: &mut FnCtx,
        cond: &Expr,
        then_block: &Block,
        else_expr: Option<&Expr>,
        expected: Option<&Ty>,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let cond_ty = self.check_expr(ctx, cond, Some(&Ty::Bool))?;
        let cond_ty = self.coerce(cond_ty, &Ty::Bool, cond.span)?;
        if else_expr.is_none() {
            let then_block_typed = self.check_block(ctx, then_block, None)?;
            let then_ty = then_block_typed.ty();
            if !matches!(then_ty, Ty::Unit | Ty::Never) {
                return Err(self.err(
                    format!(
                        "`if` without `else` has type `{}`; add an else branch or discard the value",
                        then_ty.display_name()
                    ),
                    span,
                ));
            }
            let then_expr = TExpr {
                kind: TExprKind::Block(then_block_typed),
                ty: then_ty,
                span: then_block.span,
            };
            return Ok(TExpr {
                kind: TExprKind::If {
                    cond: Box::new(cond_ty),
                    then_expr: Box::new(then_expr),
                    else_expr: None,
                },
                ty: Ty::Unit,
                span,
            });
        }
        let then_block_typed = self.check_block(ctx, then_block, expected)?;
        let then_ty = then_block_typed.ty();
        let then_expr = TExpr {
            kind: TExprKind::Block(then_block_typed),
            ty: then_ty.clone(),
            span: then_block.span,
        };
        let else_ast = else_expr.expect("checked above");
        let else_typed = self.check_expr(ctx, else_ast, expected)?;
        let result_ty = join_types(&then_ty, &else_typed.ty, span)?;
        let then_expr = self.coerce(then_expr, &result_ty, span)?;
        let else_typed = self.coerce(else_typed, &result_ty, else_ast.span)?;
        Ok(TExpr {
            kind: TExprKind::If {
                cond: Box::new(cond_ty),
                then_expr: Box::new(then_expr),
                else_expr: Some(Box::new(else_typed)),
            },
            ty: result_ty,
            span,
        })
    }

    fn check_match(
        &mut self,
        ctx: &mut FnCtx,
        scrutinee: &Expr,
        arms: &[MatchArm],
        expected: Option<&Ty>,
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let scrutinee_ty = self.check_expr(ctx, scrutinee, None)?;
        if has_var(&scrutinee_ty.ty) {
            return Err(self.err(
                "cannot infer a concrete type for the match scrutinee",
                scrutinee.span,
            ));
        }
        let mut typed_arms = Vec::new();
        let mut result_ty: Option<Ty> = None;
        for arm in arms {
            ctx.push_scope();
            let pattern = self.check_pattern(ctx, &arm.pattern, scrutinee_ty.ty.clone())?;
            let body = self.check_expr(ctx, &arm.body, expected)?;
            ctx.pop_scope();
            result_ty = Some(match result_ty {
                None => body.ty.clone(),
                Some(previous) => join_types(&previous, &body.ty, arm.body.span)?,
            });
            typed_arms.push(TArm {
                pattern,
                body,
                span: arm.span,
            });
        }
        let result_ty = result_ty.unwrap_or(Ty::Never);
        for arm in &mut typed_arms {
            let body = arm.body.clone();
            arm.body = self.coerce(body, &result_ty, arm.span)?;
        }
        self.check_exhaustive(&scrutinee_ty.ty, &typed_arms, span)?;
        Ok(TExpr {
            kind: TExprKind::Match {
                scrutinee: Box::new(scrutinee_ty),
                arms: typed_arms,
            },
            ty: result_ty,
            span,
        })
    }

    fn check_pattern(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &Pattern,
        ty: Ty,
    ) -> Result<TPattern, Diagnostic> {
        let span = pattern.span;
        match &pattern.kind {
            PatternKind::Wildcard => Ok(TPattern {
                kind: TPatternKind::Wildcard,
                ty,
                span,
            }),
            PatternKind::Ident(name) => {
                if let Ty::Enum(enum_name, enum_args) = &ty {
                    let key = Ty::Enum(enum_name.clone(), enum_args.clone()).key();
                    if let Some(def) = self.enums.get(&key) {
                        if let Some(idx) = def.variant_index(name) {
                            if !def.variants[idx].fields.is_empty() {
                                return Err(self.err(
                                    format!(
                                        "variant `{name}` has {} fields; use a pattern with fields",
                                        def.variants[idx].fields.len()
                                    ),
                                    span,
                                ));
                            }
                            return Ok(TPattern {
                                kind: TPatternKind::Enum {
                                    key,
                                    variant: idx,
                                    fields: Vec::new(),
                                },
                                ty,
                                span,
                            });
                        }
                    }
                }
                let id = ctx.declare(name.clone(), ty.clone(), false, span);
                Ok(TPattern {
                    kind: TPatternKind::Binding(id),
                    ty,
                    span,
                })
            }
            PatternKind::Literal(literal) => match literal {
                PatternLiteral::Int(value, _) => {
                    if !ty.is_integer() {
                        return Err(self.err(
                            format!(
                                "integer pattern cannot match a value of type `{}`",
                                ty.display_name()
                            ),
                            span,
                        ));
                    }
                    if ty == Ty::I32 && i32::try_from(*value).is_err() {
                        return Err(self.err("integer pattern does not fit in i32", span));
                    }
                    Ok(TPattern {
                        kind: TPatternKind::Int(*value),
                        ty,
                        span,
                    })
                }
                PatternLiteral::Bool(value) => {
                    if ty != Ty::Bool {
                        return Err(self.err("bool pattern requires a bool scrutinee", span));
                    }
                    Ok(TPattern {
                        kind: TPatternKind::Bool(*value),
                        ty,
                        span,
                    })
                }
                PatternLiteral::Str(value) => {
                    if ty != Ty::Str {
                        return Err(self.err("string pattern requires a str scrutinee", span));
                    }
                    Ok(TPattern {
                        kind: TPatternKind::Str(value.clone()),
                        ty,
                        span,
                    })
                }
            },
            PatternKind::TupleStruct {
                name,
                name_span,
                args,
            } => {
                let (key, def) = match &ty {
                    Ty::Enum(enum_name, enum_args) => {
                        let key = Ty::Enum(enum_name.clone(), enum_args.clone()).key();
                        let def = self
                            .enums
                            .get(&key)
                            .cloned()
                            .ok_or_else(|| {
                                self.err(
                                    format!("internal: missing enum layout `{enum_name}`"),
                                    *name_span,
                                )
                            })?;
                        (key, def)
                    }
                    other => {
                        return Err(self.err(
                            format!(
                                "tuple struct pattern cannot match a value of type `{}`",
                                other.display_name()
                            ),
                            span,
                        ))
                    }
                };
                let idx = def.variant_index(name).ok_or_else(|| {
                    self.err(
                        format!("enum `{}` has no variant `{name}`", def.name),
                        *name_span,
                    )
                })?;
                let variant = &def.variants[idx];
                if variant.fields.len() != args.len() {
                    return Err(self.err(
                        format!(
                            "variant `{name}` has {} fields, pattern binds {}",
                            variant.fields.len(),
                            args.len()
                        ),
                        span,
                    ));
                }
                let mut fields = Vec::new();
                for (pat, field) in args.iter().zip(&variant.fields) {
                    fields.push(self.check_pattern(ctx, pat, field.ty.clone())?);
                }
                Ok(TPattern {
                    kind: TPatternKind::Enum {
                        key,
                        variant: idx,
                        fields,
                    },
                    ty,
                    span,
                })
            }
            PatternKind::Struct {
                name,
                name_span,
                fields,
            } => {
                let mut seen = BTreeSet::new();
                for (field, fspan, _) in fields {
                    if !seen.insert(field.clone()) {
                        return Err(Diagnostic::error(
                            format!("duplicate field `{field}` in pattern"),
                            *fspan,
                        ));
                    }
                }
                match &ty {
                    Ty::Struct(struct_name, struct_args) => {
                        if struct_name != name {
                            return Err(self.err(
                                format!("pattern names struct `{name}` but value is `{struct_name}`"),
                                *name_span,
                            ));
                        }
                        let key = Ty::Struct(struct_name.clone(), struct_args.clone()).key();
                        let def = self.structs.get(&key).cloned().ok_or_else(|| {
                            self.err(
                                format!("internal: missing struct layout `{struct_name}`"),
                                *name_span,
                            )
                        })?;
                        let declared: BTreeSet<String> =
                            def.fields.iter().map(|f| f.name.clone()).collect();
                        for (field, fspan, _) in fields {
                            if !declared.contains(field) {
                                return Err(Diagnostic::error(
                                    format!("struct `{name}` has no field `{field}`"),
                                    *fspan,
                                ));
                            }
                        }
                        let mut typed = Vec::new();
                        for field_def in &def.fields {
                            let (_, fspan, pat) = fields
                                .iter()
                                .find(|(name, _, _)| name == &field_def.name)
                                .ok_or_else(|| {
                                    self.err(
                                        format!(
                                            "pattern for `{name}` is missing field `{}`",
                                            field_def.name
                                        ),
                                        span,
                                    )
                                })?;
                            let _ = fspan;
                            typed.push((
                                field_def.name.clone(),
                                self.check_pattern(ctx, pat, field_def.ty.clone())?,
                            ));
                        }
                        Ok(TPattern {
                            kind: TPatternKind::Struct { key, fields: typed },
                            ty,
                            span,
                        })
                    }
                    Ty::Enum(enum_name, enum_args) => {
                        let key = Ty::Enum(enum_name.clone(), enum_args.clone()).key();
                        let def = self.enums.get(&key).cloned().ok_or_else(|| {
                            self.err(
                                format!("internal: missing enum layout `{enum_name}`"),
                                *name_span,
                            )
                        })?;
                        let idx = def.variant_index(name).ok_or_else(|| {
                            self.err(
                                format!("enum `{}` has no variant `{name}`", def.name),
                                *name_span,
                            )
                        })?;
                        let variant = &def.variants[idx];
                        if variant.tuple {
                            return Err(self.err(
                                format!("variant `{name}` has tuple fields; use `{name}(...)`"),
                                span,
                            ));
                        }
                        let declared: BTreeSet<String> =
                            variant.fields.iter().map(|f| f.name.clone()).collect();
                        for (field, fspan, _) in fields {
                            if !declared.contains(field) {
                                return Err(Diagnostic::error(
                                    format!("variant `{name}` has no field `{field}`"),
                                    *fspan,
                                ));
                            }
                        }
                        let mut typed = Vec::new();
                        for field_def in &variant.fields {
                            let (_, _, pat) = fields
                                .iter()
                                .find(|(name, _, _)| name == &field_def.name)
                                .ok_or_else(|| {
                                    self.err(
                                        format!(
                                            "pattern for `{name}` is missing field `{}`",
                                            field_def.name
                                        ),
                                        span,
                                    )
                                })?;
                            typed.push((
                                field_def.name.clone(),
                                self.check_pattern(ctx, pat, field_def.ty.clone())?,
                            ));
                        }
                        Ok(TPattern {
                            kind: TPatternKind::Enum {
                                key,
                                variant: idx,
                                fields: typed.into_iter().map(|(_, p)| p).collect(),
                            },
                            ty,
                            span,
                        })
                    }
                    other => Err(self.err(
                        format!(
                            "struct pattern cannot match a value of type `{}`",
                            other.display_name()
                        ),
                        span,
                    )),
                }
            }
            PatternKind::Ref { mutable, inner } => match &ty {
                Ty::Ref {
                    mutable: ref_mut,
                    inner: ref_inner,
                } => {
                    if mutable != ref_mut {
                        return Err(self.err(
                            "reference pattern mutability does not match the scrutinee",
                            span,
                        ));
                    }
                    let inner =
                        self.check_pattern(ctx, inner, ref_inner.as_ref().clone())?;
                    Ok(TPattern {
                        kind: TPatternKind::Ref {
                            mutable: *mutable,
                            inner: Box::new(inner),
                        },
                        ty,
                        span,
                    })
                }
                other => Err(self.err(
                    format!(
                        "reference pattern cannot match a value of type `{}`",
                        other.display_name()
                    ),
                    span,
                )),
            },
        }
    }

    fn check_exhaustive(
        &self,
        ty: &Ty,
        arms: &[TArm],
        span: Span,
    ) -> Result<(), Diagnostic> {
        let patterns: Vec<&TPattern> = arms.iter().map(|arm| &arm.pattern).collect();
        if self.patterns_exhaustive(ty, &patterns) {
            return Ok(());
        }
        if let Ty::Enum(enum_name, enum_args) = ty {
            let key = Ty::Enum(enum_name.clone(), enum_args.clone()).key();
            if let Some(def) = self.enums.get(&key) {
                let mut missing = Vec::new();
                for (idx, variant) in def.variants.iter().enumerate() {
                    let matching: Vec<&TPattern> = patterns
                        .iter()
                        .copied()
                        .filter(|pattern| {
                            matches!(
                                &pattern.kind,
                                TPatternKind::Enum { variant: v, .. } if *v == idx
                            )
                        })
                        .collect();
                    if !self.variant_covered(&def.variants[idx], &matching) {
                        missing.push(variant.name.clone());
                    }
                }
                if !missing.is_empty() {
                    return Err(Diagnostic::error(
                        format!(
                            "non-exhaustive match; missing variant{} {}",
                            if missing.len() == 1 { "" } else { "s" },
                            missing
                                .iter()
                                .map(|name| format!("`{name}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        span,
                    ));
                }
            }
        }
        Err(Diagnostic::error(
            "non-exhaustive match; add a wildcard pattern",
            span,
        ))
    }

    fn patterns_exhaustive(&self, ty: &Ty, patterns: &[&TPattern]) -> bool {
        if patterns.iter().any(|pattern| self.irrefutable(pattern, ty)) {
            return true;
        }
        match ty {
            Ty::Never => true,
            Ty::Bool => {
                let mut seen_true = false;
                let mut seen_false = false;
                for pattern in patterns {
                    match pattern.kind {
                        TPatternKind::Bool(true) => seen_true = true,
                        TPatternKind::Bool(false) => seen_false = true,
                        _ => {}
                    }
                }
                seen_true && seen_false
            }
            Ty::Enum(enum_name, enum_args) => {
                let key = Ty::Enum(enum_name.clone(), enum_args.clone()).key();
                let Some(def) = self.enums.get(&key) else {
                    return false;
                };
                def.variants.iter().enumerate().all(|(idx, variant)| {
                    let matching: Vec<&TPattern> = patterns
                        .iter()
                        .copied()
                        .filter(|pattern| {
                            matches!(
                                &pattern.kind,
                                TPatternKind::Enum { variant: v, .. } if *v == idx
                            )
                        })
                        .collect();
                    self.variant_covered(variant, &matching)
                })
            }
            Ty::Struct(struct_name, struct_args) => {
                let key = Ty::Struct(struct_name.clone(), struct_args.clone()).key();
                let Some(def) = self.structs.get(&key) else {
                    return false;
                };
                let matching: Vec<&TPattern> = patterns
                    .iter()
                    .copied()
                    .filter(|pattern| matches!(&pattern.kind, TPatternKind::Struct { .. }))
                    .collect();
                if matching.is_empty() {
                    return false;
                }
                if def.fields.len() == 1 {
                    let field_ty = &def.fields[0].ty;
                    let field_patterns: Vec<&TPattern> = matching
                        .iter()
                        .filter_map(|pattern| match &pattern.kind {
                            TPatternKind::Struct { fields, .. } => fields.first().map(|(_, p)| p),
                            _ => None,
                        })
                        .collect();
                    return self.patterns_exhaustive(field_ty, &field_patterns);
                }
                false
            }
            Ty::Ref { inner, .. } => {
                let inner_patterns: Vec<&TPattern> = patterns
                    .iter()
                    .filter_map(|pattern| match &pattern.kind {
                        TPatternKind::Ref { inner, .. } => Some(inner.as_ref()),
                        _ => None,
                    })
                    .collect();
                if inner_patterns.is_empty() {
                    false
                } else {
                    self.patterns_exhaustive(inner, &inner_patterns)
                }
            }
            Ty::I32 | Ty::I64 | Ty::F64 | Ty::Str | Ty::Unit | Ty::Var(_) => false,
        }
    }

    fn variant_covered(&self, variant: &TyVariant, matching: &[&TPattern]) -> bool {
        if matching.is_empty() {
            return false;
        }
        if matching.iter().any(|pattern| {
            matches!(
                &pattern.kind,
                TPatternKind::Enum { fields, .. }
                    if fields
                        .iter()
                        .zip(&variant.fields)
                        .all(|(pat, field)| self.irrefutable(pat, &field.ty))
            )
        }) {
            return true;
        }
        if variant.fields.len() == 1 {
            let field_ty = &variant.fields[0].ty;
            let field_patterns: Vec<&TPattern> = matching
                .iter()
                .filter_map(|pattern| match &pattern.kind {
                    TPatternKind::Enum { fields, .. } => fields.first(),
                    _ => None,
                })
                .collect();
            return self.patterns_exhaustive(field_ty, &field_patterns);
        }
        false
    }

    fn irrefutable(&self, pattern: &TPattern, ty: &Ty) -> bool {
        match &pattern.kind {
            TPatternKind::Wildcard | TPatternKind::Binding(_) => true,
            TPatternKind::Ref { inner, .. } => match ty {
                Ty::Ref {
                    inner: ref_inner, ..
                } => self.irrefutable(inner, ref_inner),
                _ => false,
            },
            TPatternKind::Struct { key, fields } => {
                let Some(def) = self.structs.get(key) else {
                    return false;
                };
                fields
                    .iter()
                    .zip(&def.fields)
                    .all(|((_, pat), field)| self.irrefutable(pat, &field.ty))
            }
            TPatternKind::Enum {
                key,
                variant,
                fields,
            } => {
                let Some(def) = self.enums.get(key) else {
                    return false;
                };
                if def.variants.len() != 1 || *variant != 0 {
                    return false;
                }
                fields
                    .iter()
                    .zip(&def.variants[0].fields)
                    .all(|(pat, field)| self.irrefutable(pat, &field.ty))
            }
            TPatternKind::Int(_) | TPatternKind::Bool(_) | TPatternKind::Str(_) => false,
        }
    }

    fn check_method_call(
        &mut self,
        ctx: &mut FnCtx,
        receiver: &Expr,
        method: &str,
        method_span: Span,
        type_args: &[Type],
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, Diagnostic> {
        let recv = self.check_expr(ctx, receiver, None)?;
        if has_var(&recv.ty) {
            return Err(self.err(
                "cannot infer the receiver type of this method call",
                receiver.span,
            ));
        }
        let impls: Vec<ImplDecl> = self.decls.impls.iter().map(|i| (*i).clone()).collect();
        let mut order: Vec<usize> = Vec::new();
        for (idx, imp) in impls.iter().enumerate() {
            if imp.trait_name.is_none() {
                order.push(idx);
            }
        }
        for (idx, imp) in impls.iter().enumerate() {
            if imp.trait_name.is_some() {
                order.push(idx);
            }
        }
        for idx in order {
            let imp = &impls[idx];
            let mut generics: GenericSubst = HashMap::new();
            let mut type_vars = Subst::new();
            for generic in &imp.generics {
                let var = self.fresh_ty();
                generics.insert(generic.name.clone(), var);
            }
            let impl_self_ast = self.resolve_type(&imp.self_ty, &generics, None, 0)?;
            if !unify(&impl_self_ast, &recv.ty, &mut type_vars) {
                continue;
            }
            let method_decl = match imp.methods.iter().find(|m| m.name == method) {
                Some(decl) => decl.clone(),
                None => continue,
            };
            let self_mode = match method_decl.params.first() {
                Some(param) => param.self_mode,
                None => {
                    return Err(Diagnostic::error(
                        format!("method `{method}` has no `self` receiver"),
                        method_span,
                    ))
                }
            };
            if self_mode == SelfMode::None {
                return Err(Diagnostic::error(
                    format!("method `{method}` cannot be called with dot syntax"),
                    method_span,
                ));
            }
            if method_decl.generics.len() != type_args.len() && !type_args.is_empty() {
                return Err(Diagnostic::error(
                    format!(
                        "method `{method}` expects {} type arguments, found {}",
                        method_decl.generics.len(),
                        type_args.len()
                    ),
                    span,
                ));
            }
            for (i, generic) in method_decl.generics.iter().enumerate() {
                if generics.contains_key(&generic.name) {
                    return Err(Diagnostic::error(
                        format!(
                            "generic parameter `{}` is declared by both the impl and the method",
                            generic.name
                        ),
                        generic.span,
                    ));
                }
                let value = if let Some(ty) = type_args.get(i) {
                    self.resolve_type(ty, &ctx.subst, ctx.self_ty.as_ref(), 0)?
                } else {
                    self.fresh_ty()
                };
                generics.insert(generic.name.clone(), value);
            }
            let self_ty = apply(&impl_self_ast, &type_vars);
            if has_var(&self_ty) {
                continue;
            }
            let mut params = Vec::new();
            for (i, param) in method_decl.params.iter().enumerate() {
                let ty = if i == 0 {
                    match param.self_mode {
                        SelfMode::Value => self_ty.clone(),
                        SelfMode::Shared => Ty::r#ref(false, self_ty.clone()),
                        SelfMode::Mut => Ty::r#ref(true, self_ty.clone()),
                        SelfMode::None => Ty::Unit,
                    }
                } else {
                    self.resolve_type(&param.ty, &generics, Some(&self_ty), 0)?
                };
                params.push(ty);
            }
            let receiver_arg = match self_mode {
                SelfMode::Value => {
                    if !types_equal(&recv.ty, &self_ty) {
                        return Err(self.err(
                            format!(
                                "method `{method}` takes `self` by value; found receiver type `{}`",
                                recv.ty.display_name()
                            ),
                            receiver.span,
                        ));
                    }
                    recv.clone()
                }
                SelfMode::Shared => {
                    let target = Ty::r#ref(false, self_ty.clone());
                    if types_equal(&recv.ty, &target) {
                        recv.clone()
                    } else if types_equal(&recv.ty, &Ty::r#ref(true, self_ty.clone())) {
                        self.coerce(recv.clone(), &target, span)?
                    } else if types_equal(&recv.ty, &self_ty) {
                        if !is_place(&recv) {
                            return Err(self.err(
                                "cannot take `&self` from a temporary value",
                                receiver.span,
                            ));
                        }
                        TExpr {
                            kind: TExprKind::Borrow {
                                mutable: false,
                                place: Box::new(recv.clone()),
                            },
                            ty: target,
                            span,
                        }
                    } else {
                        return Err(self.err(
                            format!(
                                "method `{method}` expects `&{}`, found `{}`",
                                self_ty.display_name(),
                                recv.ty.display_name()
                            ),
                            receiver.span,
                        ));
                    }
                }
                SelfMode::Mut => {
                    let target = Ty::r#ref(true, self_ty.clone());
                    if types_equal(&recv.ty, &target) {
                        recv.clone()
                    } else if types_equal(&recv.ty, &self_ty) {
                        if !is_place(&recv) {
                            return Err(self.err(
                                "cannot take `&mut self` from a temporary value",
                                receiver.span,
                            ));
                        }
                        let (mutable, _) = self.place_info(ctx, &recv)?;
                        if !mutable {
                            return Err(self.err(
                                "cannot take `&mut self` from an immutable place",
                                receiver.span,
                            ));
                        }
                        TExpr {
                            kind: TExprKind::Borrow {
                                mutable: true,
                                place: Box::new(recv.clone()),
                            },
                            ty: target,
                            span,
                        }
                    } else {
                        return Err(self.err(
                            format!(
                                "method `{method}` expects `&mut {}`, found `{}`",
                                self_ty.display_name(),
                                recv.ty.display_name()
                            ),
                            receiver.span,
                        ));
                    }
                }
                SelfMode::None => unreachable!(),
            };
            if args.len() != params.len().saturating_sub(1) {
                return Err(self.err(
                    format!(
                        "method `{method}` expects {} arguments, found {}",
                        params.len().saturating_sub(1),
                        args.len()
                    ),
                    span,
                ));
            }
            let mut typed_args = Vec::new();
            for (arg, param_ty) in args.iter().zip(params.iter().skip(1)) {
                let typed = self.check_expr(ctx, arg, Some(param_ty))?;
                if typed.ty != Ty::Never && !unify(param_ty, &typed.ty, &mut type_vars) {
                    return Err(self.err(
                        format!(
                            "argument type `{}` does not match parameter type `{}`",
                            typed.ty.display_name(),
                            param_ty.display_name()
                        ),
                        arg.span,
                    ));
                }
                typed_args.push(typed);
            }
            let mut concrete: GenericSubst = HashMap::new();
            for generic in imp.generics.iter().chain(method_decl.generics.iter()) {
                let value = apply(
                    generics.get(&generic.name).unwrap_or(&Ty::Unit),
                    &type_vars,
                );
                if has_var(&value) {
                    return Err(self.err(
                        format!(
                            "cannot infer type parameter `{}` for method `{method}`",
                            generic.name
                        ),
                        span,
                    ));
                }
                concrete.insert(generic.name.clone(), value);
            }
            self.check_generic_bounds(&imp.generics, &concrete, span)?;
            self.check_generic_bounds(&method_decl.generics, &concrete, span)?;
            let trait_method = imp.trait_name.as_ref().and_then(|name| {
                self.decls
                    .traits
                    .get(name)
                    .and_then(|t| t.methods.iter().find(|m| m.name == method).cloned())
            });
            let origin = if imp.trait_name.is_some() {
                FnOrigin::Trait
            } else {
                FnOrigin::Inherent
            };
            let task = self.make_task(
                &method_decl,
                concrete,
                Some(self_ty.clone()),
                origin,
                imp.trait_name.clone(),
                trait_method,
            )?;
            let key = task.key.clone();
            let ret = task.ret.clone();
            let params = task.params.clone();
            self.check_instance(task)?;
            let receiver_arg = self.coerce(receiver_arg, &params[0], span)?;
            let mut call_args = vec![receiver_arg];
            for (typed, param_ty) in typed_args.into_iter().zip(params.iter().skip(1)) {
                call_args.push(self.coerce(typed, param_ty, span)?);
            }
            let entry = self
                .typed_impls
                .entry((imp.trait_name.clone(), self_ty.key()))
                .or_insert_with(|| TyImpl {
                    trait_name: imp.trait_name.clone(),
                    self_ty: self_ty.clone(),
                    methods: Vec::new(),
                });
            if !entry.methods.iter().any(|(name, _)| name == method) {
                entry.methods.push((method.to_string(), key.clone()));
            }
            return Ok(TExpr {
                kind: TExprKind::Call {
                    func: key,
                    args: call_args,
                },
                ty: ret,
                span,
            });
        }
        Err(Diagnostic::error(
            format!(
                "no method `{method}` found for receiver type `{}`",
                recv.ty.display_name()
            ),
            method_span,
        ))
    }
}

fn is_place(expr: &TExpr) -> bool {
    matches!(
        expr.kind,
        TExprKind::Var(_) | TExprKind::Field { .. } | TExprKind::Deref(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aster_parse::parse_file;

    fn check_src(src: &str) -> Result<TypedProgram, Diagnostic> {
        let parsed = parse_file("test.aster", src).map_err(|e| e)?;
        check(
            &parsed.program,
            &CheckOptions {
                require_main: false,
            },
        )
    }

    #[test]
    fn checks_arithmetic_and_prints() {
        let p = check_src(
            "fn main() -> i32 { let x = 1 + 2 * 3; print(x); x }",
        )
        .unwrap();
        assert!(p.func("main").is_some());
    }

    #[test]
    fn checks_structs_and_fields() {
        let p = check_src(
            "struct P { x: i32, y: i32 }\n\
             fn main() -> i32 { let p = P { x: 1, y: 2 }; p.x + p.y }",
        )
        .unwrap();
        assert!(p.structs.contains_key("S$P"));
    }

    #[test]
    fn rejects_missing_and_duplicate_fields() {
        assert!(check_src(
            "struct P { x: i32, y: i32 }\nfn main() -> i32 { let p = P { x: 1 }; 0 }"
        )
        .is_err());
        assert!(check_src(
            "struct P { x: i32 }\nfn main() -> i32 { let p = P { x: 1, x: 2 }; 0 }"
        )
        .is_err());
    }

    #[test]
    fn checks_enums_and_match() {
        let p = check_src(
            "enum Option<T> { Some(T), None }\n\
             fn main() -> i32 { let x: Option<i32> = Some(3);\n\
               match x { Some(v) => v, None => 0 } }",
        )
        .unwrap();
        assert!(p.enums.contains_key("E$Option$i32"));
    }

    #[test]
    fn rejects_non_exhaustive_match() {
        let err = check_src(
            "enum E { A, B }\nfn main() -> i32 { let e: E = A; match e { A => 1 } }",
        )
        .unwrap_err();
        assert!(err.message.contains("non-exhaustive"));
    }

    #[test]
    fn checks_generic_functions_by_monomorphization() {
        let p = check_src(
            "fn id<T>(x: T) -> T { x }\n\
             fn main() -> i32 { let a = id(1); let b = id(2i64); a }",
        )
        .unwrap();
        assert!(p.func("id$i32").is_some());
        assert!(p.func("id$i64").is_some());
    }

    #[test]
    fn rejects_uninferable_generics() {
        let err = check_src("fn make<T>() -> i32 { 0 }\nfn main() -> i32 { make() }")
            .unwrap_err();
        assert!(err.message.contains("cannot infer"));
    }

    #[test]
    fn checks_generic_structs() {
        let p = check_src(
            "struct Box<T> { value: T }\n\
             fn main() -> i32 { let b: Box<i64> = Box { value: 3 }; b.value as i32 }",
        )
        .unwrap();
        assert!(p.structs.contains_key("S$Box$i64"));
    }

    #[test]
    fn checks_traits_and_methods() {
        let p = check_src(
            "trait Show { fn show(self) -> i32; }\n\
             impl Show for i32 { fn show(self) -> i32 { self } }\n\
             struct P { x: i32 }\n\
             impl P { fn get(&self) -> i32 { self.x } }\n\
             fn main() -> i32 { let p = P { x: 4 }; print(3.show()); p.get() }",
        )
        .unwrap();
        assert!(p.impls.iter().any(|i| i.trait_name.as_deref() == Some("Show")));
    }

    #[test]
    fn rejects_trait_bound_violation() {
        let err = check_src(
            "trait Show { fn show(self) -> i32; }\n\
             impl Show for i32 { fn show(self) -> i32 { self } }\n\
             fn use_show<T: Show>(x: T) -> i32 { x.show() }\n\
             fn main() -> i32 { use_show(true) }",
        )
        .unwrap_err();
        assert!(err.message.contains("does not implement"));
    }

    #[test]
    fn checks_mutable_borrows_and_assignments() {
        let p = check_src(
            "fn inc(x: &mut i32) { *x = *x + 1; }\n\
             fn main() -> i32 { let mut n = 1; inc(&mut n); n }",
        )
        .unwrap();
        assert!(p.func("inc").is_some());
    }

    #[test]
    fn rejects_shared_borrow_mutation() {
        let err = check_src(
            "fn bad(x: &i32) { *x = 1; }\nfn main() -> i32 { 0 }",
        )
        .unwrap_err();
        assert!(err.message.contains("immutable"));
    }

    #[test]
    fn checks_nested_generics() {
        let p = check_src(
            "enum Option<T> { Some(T), None }\n\
             fn main() -> i32 { let x: Option<Option<i32>> = Some(None); 0 }",
        )
        .unwrap();
        assert!(p.enums.contains_key("E$Option$E$Option$i32"));
    }

    #[test]
    fn main_must_have_valid_signature() {
        let parsed = parse_file("t.aster", "fn main(x: i32) -> i32 { 0 }").unwrap();
        let err = check(
            &parsed.program,
            &CheckOptions {
                require_main: true,
            },
        )
        .unwrap_err();
        assert!(err.message.contains("main"));
    }

    #[test]
    fn missing_return_is_reported() {
        let err = check_src("fn f() -> i32 { print(1); }\nfn main() -> i32 { f() }")
            .unwrap_err();
        assert!(err.message.contains("body has type") || err.message.contains("returns"));
    }

    #[test]
    fn lexical_scopes_and_shadowing() {
        check_src(
            "fn main() -> i32 { let x = 1; { let x = true; print(x); } x }",
        )
        .unwrap();
    }

    #[test]
    fn while_body_and_assignment() {
        check_src(
            "fn main() -> i32 { let mut x = 0; while x < 3 { x = x + 1; } x }",
        )
        .unwrap();
    }
}
