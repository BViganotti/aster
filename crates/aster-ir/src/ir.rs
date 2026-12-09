//! Typed SSA intermediate representation.

use aster_lex::Span;
use aster_parse::{BinOp, UnOp};
use aster_types::Ty;
use std::collections::BTreeMap;
use std::fmt::Write;

pub type ValueId = u32;
pub type BlockId = u32;

#[derive(Clone, Debug, PartialEq)]
pub enum InstKind {
    ConstInt(i64),
    ConstFloat(f64),
    ConstBool(bool),
    ConstUnit,
    ConstStr(String),
    Bin {
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
    },
    Un {
        op: UnOp,
        value: ValueId,
    },
    Cast {
        value: ValueId,
        to: Ty,
    },
    Call {
        func: String,
        args: Vec<ValueId>,
    },
    Alloc {
        ty: Ty,
        size: u32,
    },
    AddrOffset {
        base: ValueId,
        offset: u32,
        ty: Ty,
    },
    Load {
        ptr: ValueId,
        ty: Ty,
    },
    Store {
        ptr: ValueId,
        value: ValueId,
    },
    EnumTag {
        base: ValueId,
    },
    SetTag {
        base: ValueId,
        tag: u32,
    },
    Copy {
        value: ValueId,
    },
    Phi {
        incoming: Vec<(BlockId, ValueId)>,
    },
}

impl InstKind {
    pub fn is_pure(&self) -> bool {
        matches!(
            self,
            InstKind::ConstInt(_)
                | InstKind::ConstFloat(_)
                | InstKind::ConstBool(_)
                | InstKind::ConstUnit
                | InstKind::ConstStr(_)
                | InstKind::Bin { .. }
                | InstKind::Un { .. }
                | InstKind::Cast { .. }
                | InstKind::AddrOffset { .. }
                | InstKind::Load { .. }
                | InstKind::Copy { .. }
                | InstKind::Phi { .. }
        )
    }

    pub fn uses(&self) -> Vec<ValueId> {
        match self {
            InstKind::Bin { lhs, rhs, .. } => vec![*lhs, *rhs],
            InstKind::Un { value, .. }
            | InstKind::Cast { value, .. }
            | InstKind::Copy { value } => vec![*value],
            InstKind::Call { args, .. } => args.clone(),
            InstKind::AddrOffset { base, .. } => vec![*base],
            InstKind::Load { ptr, .. } => vec![*ptr],
            InstKind::Store { ptr, value } => vec![*ptr, *value],
            InstKind::EnumTag { base } => vec![*base],
            InstKind::SetTag { base, .. } => vec![*base],
            InstKind::Phi { incoming } => incoming.iter().map(|(_, v)| *v).collect(),
            _ => Vec::new(),
        }
    }

    pub fn replace_uses(&mut self, from: ValueId, to: ValueId) {
        let replace = |v: &mut ValueId| {
            if *v == from {
                *v = to;
            }
        };
        match self {
            InstKind::Bin { lhs, rhs, .. } => {
                replace(lhs);
                replace(rhs);
            }
            InstKind::Un { value, .. }
            | InstKind::Cast { value, .. }
            | InstKind::Copy { value } => replace(value),
            InstKind::Call { args, .. } => {
                for arg in args {
                    replace(arg);
                }
            }
            InstKind::AddrOffset { base, .. } => replace(base),
            InstKind::Load { ptr, .. } => replace(ptr),
            InstKind::Store { ptr, value } => {
                replace(ptr);
                replace(value);
            }
            InstKind::EnumTag { base } => replace(base),
            InstKind::SetTag { base, .. } => replace(base),
            InstKind::Phi { incoming } => {
                for (_, value) in incoming {
                    replace(value);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inst {
    pub value: ValueId,
    pub kind: InstKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Terminator {
    Jump(BlockId),
    CondBranch {
        cond: ValueId,
        then_block: BlockId,
        else_block: BlockId,
    },
    Return(Option<ValueId>),
    Unreachable,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub id: BlockId,
    pub insts: Vec<Inst>,
    pub term: Option<Terminator>,
}

impl Block {
    pub fn successors(&self) -> Vec<BlockId> {
        match &self.term {
            Some(Terminator::Jump(target)) => vec![*target],
            Some(Terminator::CondBranch {
                then_block,
                else_block,
                ..
            }) => vec![*then_block, *else_block],
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Function {
    pub key: String,
    pub name: String,
    pub params: Vec<ValueId>,
    pub ret: Ty,
    pub values: Vec<Ty>,
    pub blocks: Vec<Block>,
    pub entry: BlockId,
}

impl Function {
    pub fn value_ty(&self, value: ValueId) -> Option<&Ty> {
        self.values.get(value as usize)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.get(id as usize)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        self.blocks.get_mut(id as usize)
    }

    pub fn stats(&self) -> Stats {
        let insts = self.blocks.iter().map(|b| b.insts.len()).sum();
        Stats {
            blocks: self.blocks.len(),
            insts,
            values: self.values.len(),
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let params: Vec<String> = self
            .params
            .iter()
            .map(|v| {
                format!(
                    "v{}: {}",
                    v,
                    self.value_ty(*v)
                        .map(|t| t.display_name())
                        .unwrap_or_else(|| "?".into())
                )
            })
            .collect();
        let _ = writeln!(
            out,
            "fn {} @{}({}) -> {}",
            self.name,
            self.key,
            params.join(", "),
            self.ret.display_name()
        );
        for block in &self.blocks {
            let _ = writeln!(out, "  bb{}:", block.id);
            for inst in &block.insts {
                let _ = writeln!(
                    out,
                    "    v{}: {} = {}",
                    inst.value,
                    inst.ty.display_name(),
                    render_inst(&inst.kind)
                );
            }
            let term = match &block.term {
                Some(Terminator::Jump(t)) => format!("jump bb{t}"),
                Some(Terminator::CondBranch {
                    cond,
                    then_block,
                    else_block,
                }) => format!("branch v{cond}, bb{then_block}, bb{else_block}"),
                Some(Terminator::Return(Some(v))) => format!("return v{v}"),
                Some(Terminator::Return(None)) => "return".into(),
                Some(Terminator::Unreachable) | None => "unreachable".into(),
            };
            let _ = writeln!(out, "    {term}");
        }
        out
    }
}

fn render_inst(kind: &InstKind) -> String {
    match kind {
        InstKind::ConstInt(v) => format!("const i32 {v}"),
        InstKind::ConstFloat(v) => format!("const f64 {v}"),
        InstKind::ConstBool(v) => format!("const bool {v}"),
        InstKind::ConstUnit => "const unit".into(),
        InstKind::ConstStr(v) => format!("const str {:?}", v),
        InstKind::Bin { op, lhs, rhs } => format!("{} v{}, v{}", op.text(), lhs, rhs),
        InstKind::Un { op, value } => format!("{:?} v{}", op, value),
        InstKind::Cast { value, to } => format!("cast v{} to {}", value, to.display_name()),
        InstKind::Call { func, args } => {
            let args: Vec<String> = args.iter().map(|a| format!("v{a}")).collect();
            format!("call {func}({})", args.join(", "))
        }
        InstKind::Alloc { ty, size } => {
            format!("alloc {} bytes for {}", size, ty.display_name())
        }
        InstKind::AddrOffset { base, offset, ty } => {
            format!("addr v{} + {offset} as &{}", base, ty.display_name())
        }
        InstKind::Load { ptr, ty } => format!("load {} from v{}", ty.display_name(), ptr),
        InstKind::Store { ptr, value } => format!("store v{} to v{}", value, ptr),
        InstKind::EnumTag { base } => format!("enum tag of v{}", base),
        InstKind::SetTag { base, tag } => format!("set tag {tag} on v{}", base),
        InstKind::Copy { value } => format!("copy v{}", value),
        InstKind::Phi { incoming } => {
            let inc: Vec<String> = incoming
                .iter()
                .map(|(b, v)| format!("bb{b}:v{v}"))
                .collect();
            format!("phi {}", inc.join(", "))
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub funcs: Vec<Function>,
    pub entry: Option<String>,
}

impl Module {
    pub fn func(&self, key: &str) -> Option<&Function> {
        self.funcs.iter().find(|f| f.key == key)
    }

    pub fn stats(&self) -> Stats {
        let mut total = Stats::default();
        for func in &self.funcs {
            let s = func.stats();
            total.blocks += s.blocks;
            total.insts += s.insts;
            total.values += s.values;
        }
        total
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for func in &self.funcs {
            out.push_str(&func.render());
            out.push('\n');
        }
        out
    }

    pub fn func_index_map(&self) -> BTreeMap<String, usize> {
        self.funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.key.clone(), i))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub blocks: usize,
    pub insts: usize,
    pub values: usize,
}
