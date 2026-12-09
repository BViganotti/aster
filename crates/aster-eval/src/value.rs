//! Runtime values for the reference interpreter.

use std::cell::RefCell;
use std::rc::Rc;

pub type Cell = Rc<RefCell<Value>>;

#[derive(Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Unit,
    Str(Rc<str>),
    Struct(Rc<StructVal>),
    Enum(Rc<EnumVal>),
    Ref(Cell),
}

pub struct StructVal {
    pub key: String,
    pub fields: Vec<Cell>,
}

pub struct EnumVal {
    pub key: String,
    pub variant: usize,
    pub fields: Vec<Cell>,
}

impl Value {
    pub fn int(value: i64) -> Value {
        Value::Int(value)
    }

    pub fn cell(value: Value) -> Cell {
        Rc::new(RefCell::new(value))
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn display(&self) -> String {
        match self {
            Value::Int(v) => v.to_string(),
            Value::Float(v) => v.to_string(),
            Value::Bool(v) => v.to_string(),
            Value::Unit => "()".into(),
            Value::Str(v) => v.to_string(),
            Value::Struct(v) => format!("{} {{ ... }}", v.key),
            Value::Enum(v) => format!("{}#{}", v.key, v.variant),
            Value::Ref(_) => "<ref>".into(),
        }
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display())
    }
}
