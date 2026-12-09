//! Semantic type representation and layout helpers.

use aster_lex::Span;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    I32,
    I64,
    F64,
    Bool,
    Unit,
    Str,
    Never,
    Struct(String, Vec<Ty>),
    Enum(String, Vec<Ty>),
    Ref {
        mutable: bool,
        inner: Box<Ty>,
    },
    /// Only exists while checking generics. It must never escape into a
    /// TypedProgram.
    Var(u32),
}

impl Ty {
    pub fn unit() -> Ty {
        Ty::Unit
    }

    pub fn r#ref(mutable: bool, inner: Ty) -> Ty {
        Ty::Ref {
            mutable,
            inner: Box::new(inner),
        }
    }

    pub fn is_copy(&self) -> bool {
        match self {
            Ty::I32 | Ty::I64 | Ty::F64 | Ty::Bool | Ty::Unit | Ty::Str => true,
            Ty::Ref { mutable, .. } => !*mutable,
            Ty::Struct(..) | Ty::Enum(..) | Ty::Never | Ty::Var(_) => false,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64 | Ty::F64)
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Ty::I32 | Ty::I64)
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::F64)
    }

    pub fn is_printable(&self) -> bool {
        matches!(
            self,
            Ty::I32 | Ty::I64 | Ty::F64 | Ty::Bool | Ty::Str | Ty::Unit
        )
    }

    /// Strip any number of reference layers, returning the innermost type.
    pub fn peel_refs(&self) -> &Ty {
        let mut ty = self;
        while let Ty::Ref { inner, .. } = ty {
            ty = inner;
        }
        ty
    }

    pub fn key(&self) -> String {
        match self {
            Ty::I32 => "i32".into(),
            Ty::I64 => "i64".into(),
            Ty::F64 => "f64".into(),
            Ty::Bool => "bool".into(),
            Ty::Unit => "unit".into(),
            Ty::Str => "str".into(),
            Ty::Never => "never".into(),
            Ty::Struct(name, args) => {
                let mut s = format!("S${name}");
                for arg in args {
                    s.push('$');
                    s.push_str(&arg.key());
                }
                s
            }
            Ty::Enum(name, args) => {
                let mut s = format!("E${name}");
                for arg in args {
                    s.push('$');
                    s.push_str(&arg.key());
                }
                s
            }
            Ty::Ref { mutable, inner } => {
                format!("ref{}{}", if *mutable { "mut" } else { "" }, inner.key())
            }
            Ty::Var(id) => format!("?{id}"),
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            Ty::I32 => "i32".into(),
            Ty::I64 => "i64".into(),
            Ty::F64 => "f64".into(),
            Ty::Bool => "bool".into(),
            Ty::Unit => "()".into(),
            Ty::Str => "str".into(),
            Ty::Never => "!".into(),
            Ty::Struct(name, args) | Ty::Enum(name, args) => {
                if args.is_empty() {
                    name.clone()
                } else {
                    let args: Vec<String> = args.iter().map(Ty::display_name).collect();
                    format!("{name}<{}>", args.join(", "))
                }
            }
            Ty::Ref { mutable, inner } => {
                if *mutable {
                    format!("&mut {}", inner.display_name())
                } else {
                    format!("&{}", inner.display_name())
                }
            }
            Ty::Var(id) => format!("?{id}"),
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_name())
    }
}

#[derive(Clone, Debug)]
pub struct TyField {
    pub name: String,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub struct TyStructDef {
    pub key: String,
    pub name: String,
    pub args: Vec<Ty>,
    pub fields: Vec<TyField>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TyVariant {
    pub name: String,
    pub fields: Vec<TyField>,
    pub tuple: bool,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TyEnumDef {
    pub key: String,
    pub name: String,
    pub args: Vec<Ty>,
    pub variants: Vec<TyVariant>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TyImpl {
    pub trait_name: Option<String>,
    pub self_ty: Ty,
    pub methods: Vec<(String, String)>,
}

impl TyEnumDef {
    pub fn variant_index(&self, name: &str) -> Option<usize> {
        self.variants.iter().position(|v| v.name == name)
    }

    pub fn payload_slots(&self) -> usize {
        self.variants
            .iter()
            .map(|v| v.fields.len())
            .max()
            .unwrap_or(0)
    }
}

impl TyStructDef {
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }
}
