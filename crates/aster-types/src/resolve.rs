//! Declaration collection and name-resolution validation.

use aster_lex::{Diagnostic, Span};
use aster_parse::{
    EnumDecl, FnDecl, ImplDecl, ItemKind, Program, StructDecl, TraitDecl, Type,
};
use std::collections::{BTreeMap, BTreeSet};

pub struct Decls<'a> {
    pub structs: BTreeMap<String, &'a StructDecl>,
    pub enums: BTreeMap<String, &'a EnumDecl>,
    pub funcs: BTreeMap<String, &'a FnDecl>,
    pub traits: BTreeMap<String, &'a TraitDecl>,
    pub impls: Vec<&'a ImplDecl>,
}

pub fn collect(program: &Program) -> Result<Decls<'_>, Diagnostic> {
    let mut structs = BTreeMap::new();
    let mut enums = BTreeMap::new();
    let mut funcs = BTreeMap::new();
    let mut traits = BTreeMap::new();
    let mut impls = Vec::new();
    let mut type_names: BTreeMap<String, Span> = BTreeMap::new();

    for item in &program.items {
        match &item.kind {
            ItemKind::Struct(s) => {
                check_type_name(&s.name, s.name_span, &mut type_names)?;
                check_generics(&s.generics, "struct")?;
                let mut fields = BTreeSet::new();
                for field in &s.fields {
                    if !fields.insert(field.name.clone()) {
                        return Err(Diagnostic::error(
                            format!("duplicate field `{}` in struct `{}`", field.name, s.name),
                            field.name_span,
                        ));
                    }
                    if matches!(field.ty, Type::Ref { .. }) {
                        return Err(Diagnostic::error(
                            "reference fields are not supported in structs",
                            field.span,
                        ));
                    }
                }
                structs.insert(s.name.clone(), s);
            }
            ItemKind::Enum(e) => {
                check_type_name(&e.name, e.name_span, &mut type_names)?;
                check_generics(&e.generics, "enum")?;
                let mut variants = BTreeSet::new();
                for variant in &e.variants {
                    if !variants.insert(variant.name.clone()) {
                        return Err(Diagnostic::error(
                            format!(
                                "duplicate variant `{}` in enum `{}`",
                                variant.name, e.name
                            ),
                            variant.name_span,
                        ));
                    }
                    if let aster_parse::VariantFields::Named(fields) = &variant.fields {
                        let mut names = BTreeSet::new();
                        for field in fields {
                            if !names.insert(field.name.clone()) {
                                return Err(Diagnostic::error(
                                    format!(
                                        "duplicate field `{}` in variant `{}`",
                                        field.name, variant.name
                                    ),
                                    field.name_span,
                                ));
                            }
                            if matches!(field.ty, Type::Ref { .. }) {
                                return Err(Diagnostic::error(
                                    "reference fields are not supported in enums",
                                    field.span,
                                ));
                            }
                        }
                    }
                    if let aster_parse::VariantFields::Tuple(types) = &variant.fields {
                        for ty in types {
                            if matches!(ty, Type::Ref { .. }) {
                                return Err(Diagnostic::error(
                                    "reference fields are not supported in enums",
                                    ty.span(),
                                ));
                            }
                        }
                    }
                }
                enums.insert(e.name.clone(), e);
            }
            ItemKind::Fn(f) => {
                check_fn_shape(f)?;
                if let Some(prev) = funcs.insert(f.name.clone(), f) {
                    return Err(Diagnostic::error(
                        format!("duplicate function `{}`", f.name),
                        f.name_span,
                    )
                    .with_note(format!("previous definition at {}", prev.name_span)));
                }
            }
            ItemKind::Trait(t) => {
                if type_names.contains_key(&t.name) || traits.contains_key(&t.name) {
                    return Err(Diagnostic::error(
                        format!("duplicate type or trait name `{}`", t.name),
                        t.name_span,
                    ));
                }
                check_generics(&t.generics, "trait")?;
                let mut methods = BTreeSet::new();
                for method in &t.methods {
                    if !methods.insert(method.name.clone()) {
                        return Err(Diagnostic::error(
                            format!("duplicate method `{}` in trait `{}`", method.name, t.name),
                            method.name_span,
                        ));
                    }
                    let mut names = BTreeSet::new();
                    for param in &method.params {
                        if !names.insert(param.name.clone()) {
                            return Err(Diagnostic::error(
                                format!("duplicate parameter `{}`", param.name),
                                param.name_span,
                            ));
                        }
                    }
                }
                traits.insert(t.name.clone(), t);
                type_names.insert(t.name.clone(), t.name_span);
            }
            ItemKind::Impl(i) => {
                check_generics(&i.generics, "impl")?;
                let mut method_names = BTreeSet::new();
                for method in &i.methods {
                    check_fn_shape(method)?;
                    if method.body.is_none() {
                        return Err(Diagnostic::error(
                            "impl methods require a body",
                            method.name_span,
                        ));
                    }
                    if !method_names.insert(method.name.clone()) {
                        return Err(Diagnostic::error(
                            format!("duplicate method `{}` in impl", method.name),
                            method.name_span,
                        ));
                    }
                }
                impls.push(i);
            }
        }
    }

    // Trait names and generic bound names must resolve.
    for decl in traits.values() {
        check_generics(&decl.generics, "trait")?;
    }
    for decl in funcs.values() {
        check_bounds(&decl.generics, &traits)?;
    }
    for decl in structs.values() {
        check_bounds(&decl.generics, &traits)?;
    }
    for decl in enums.values() {
        check_bounds(&decl.generics, &traits)?;
    }
    for decl in &impls {
        check_bounds(&decl.generics, &traits)?;
        if let Some(trait_name) = &decl.trait_name {
            let trait_decl = traits.get(trait_name).ok_or_else(|| {
                Diagnostic::error(
                    format!("unknown trait `{trait_name}` in impl"),
                    decl.trait_span.unwrap_or(decl.span),
                )
            })?;
            if !trait_decl.generics.is_empty() {
                return Err(Diagnostic::error(
                    format!("generic trait `{trait_name}` cannot be used in an impl in this subset"),
                    decl.trait_span.unwrap_or(decl.span),
                ));
            }
            let declared: BTreeSet<&str> =
                trait_decl.methods.iter().map(|m| m.name.as_str()).collect();
            for method in &decl.methods {
                if !declared.contains(method.name.as_str()) {
                    return Err(Diagnostic::error(
                        format!(
                            "method `{}` is not declared in trait `{}`",
                            method.name, trait_name
                        ),
                        method.name_span,
                    ));
                }
            }
            for method in &trait_decl.methods {
                if !decl.methods.iter().any(|m| m.name == method.name) {
                    return Err(Diagnostic::error(
                        format!(
                            "impl of `{trait_name}` is missing method `{}`",
                            method.name
                        ),
                        decl.span,
                    ));
                }
            }
        }
    }

    Ok(Decls {
        structs,
        enums,
        funcs,
        traits,
        impls,
    })
}

fn check_type_name(name: &str, span: Span, seen: &mut BTreeMap<String, Span>) -> Result<(), Diagnostic> {
    if matches!(name, "i32" | "i64" | "f64" | "bool" | "str" | "Self") {
        return Err(Diagnostic::error(
            format!("cannot redefine built-in type `{name}`"),
            span,
        ));
    }
    if seen.insert(name.to_string(), span).is_some() {
        return Err(Diagnostic::error(
            format!("duplicate type name `{name}`"),
            span,
        ));
    }
    Ok(())
}

fn check_generics(
    generics: &[aster_parse::GenericParam],
    owner: &str,
) -> Result<(), Diagnostic> {
    let mut seen = BTreeSet::new();
    for g in generics {
        if !seen.insert(g.name.clone()) {
            return Err(Diagnostic::error(
                format!("duplicate generic parameter `{}` in {owner}", g.name),
                g.span,
            ));
        }
    }
    Ok(())
}

fn check_bounds(
    generics: &[aster_parse::GenericParam],
    traits: &BTreeMap<String, &TraitDecl>,
) -> Result<(), Diagnostic> {
    for g in generics {
        for bound in &g.bounds {
            if !traits.contains_key(bound) {
                return Err(Diagnostic::error(
                    format!("unknown trait `{bound}` in bound for `{}`", g.name),
                    g.span,
                ));
            }
        }
    }
    Ok(())
}

fn check_fn_shape(f: &FnDecl) -> Result<(), Diagnostic> {
    check_generics(&f.generics, "function")?;
    let mut names = BTreeSet::new();
    for param in &f.params {
        if !names.insert(param.name.clone()) {
            return Err(Diagnostic::error(
                format!("duplicate parameter `{}`", param.name),
                param.name_span,
            ));
        }
    }
    Ok(())
}

/// Validate that an impl target type mentions only declared type names and
/// generic parameters. This runs before the main checker so errors point at
/// the impl header.
pub fn validate_impl_target(
    ty: &Type,
    generics: &[aster_parse::GenericParam],
    decls: &Decls<'_>,
) -> Result<(), Diagnostic> {
    match ty {
        Type::Unit(_) | Type::SelfType(_) => Ok(()),
        Type::Ref { inner, .. } => validate_impl_target(inner, generics, decls),
        Type::Name { name, args, span } => {
            if generics.iter().any(|g| &g.name == name) {
                if !args.is_empty() {
                    return Err(Diagnostic::error(
                        "generic parameters cannot take type arguments",
                        *span,
                    ));
                }
                return Ok(());
            }
            if matches!(name.as_str(), "i32" | "i64" | "f64" | "bool" | "str") {
                if !args.is_empty() {
                    return Err(Diagnostic::error(
                        "primitive types do not take type arguments",
                        *span,
                    ));
                }
                return Ok(());
            }
            let known = decls.structs.contains_key(name) || decls.enums.contains_key(name);
            if !known {
                return Err(Diagnostic::error(format!("unknown type `{name}`"), *span));
            }
            for arg in args {
                validate_impl_target(arg, generics, decls)?;
            }
            Ok(())
        }
    }
}
