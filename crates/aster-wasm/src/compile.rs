//! Lower typed SSA to WebAssembly.

use crate::encoder::{
    ty_valtype, DataSegment, ExportKind, FuncType, StringPool, ValType, WasmExport, WasmFunc,
    WasmGlobal, WasmImport, WasmModule, Writer,
};
use aster_ir::ir::{BlockId, Function, Inst, InstKind, Module, Terminator, ValueId};
use aster_parse::{BinOp, UnOp};
use aster_types::Ty;
use std::collections::{BTreeMap, HashMap};

pub const IMPORT_PRINT_I32: u32 = 0;
pub const IMPORT_PRINT_I64: u32 = 1;
pub const IMPORT_PRINT_F64: u32 = 2;
pub const IMPORT_PRINT_BOOL: u32 = 3;
pub const IMPORT_PRINT_STR: u32 = 4;
pub const IMPORT_PRINT_UNIT: u32 = 5;
pub const IMPORT_SRC_LEN: u32 = 6;
pub const IMPORT_SRC_BYTE: u32 = 7;
pub const IMPORT_COUNT: u32 = 8;
pub const ALLOC_FUNC_INDEX: u32 = IMPORT_COUNT;
pub const USER_FUNC_BASE: u32 = IMPORT_COUNT + 1;
pub const MEMORY_PAGES: u32 = 64;
pub const MEMORY_LIMIT: u32 = MEMORY_PAGES * 65_536;
pub const DATA_START: u32 = 1024;

#[derive(Clone, Debug)]
pub struct WasmError {
    pub message: String,
}

impl std::fmt::Display for WasmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Debug, Default)]
pub struct WasmStats {
    pub functions: usize,
    pub code_bytes: usize,
    pub data_bytes: usize,
    pub imported_functions: usize,
}

#[derive(Clone, Debug)]
pub struct CompiledModule {
    pub bytes: Vec<u8>,
    pub entry: Option<String>,
    pub imports: Vec<String>,
    pub stats: WasmStats,
}

pub fn compile(module: &Module) -> Result<CompiledModule, WasmError> {
    let mut pool = StringPool::new(DATA_START);
    for function in &module.funcs {
        for block in &function.blocks {
            for inst in &block.insts {
                if let InstKind::ConstStr(value) = &inst.kind {
                    pool.intern(value);
                }
            }
        }
    }
    let (string_offsets, data, heap_start) = pool.finish();

    let mut types: Vec<FuncType> = Vec::new();
    let mut type_index: BTreeMap<FuncType, u32> = BTreeMap::new();
    let mut intern = |ty: FuncType| -> u32 {
        if let Some(index) = type_index.get(&ty) {
            return *index;
        }
        let index = types.len() as u32;
        type_index.insert(ty.clone(), index);
        types.push(ty);
        index
    };

    let print_i32 = intern(FuncType {
        params: vec![ValType::I32],
        results: vec![],
    });
    let print_i64 = intern(FuncType {
        params: vec![ValType::I64],
        results: vec![],
    });
    let print_f64 = intern(FuncType {
        params: vec![ValType::F64],
        results: vec![],
    });
    let print_unit = intern(FuncType {
        params: vec![],
        results: vec![],
    });
    let i32_to_i32 = intern(FuncType {
        params: vec![ValType::I32],
        results: vec![ValType::I32],
    });
    let unit_to_i32 = intern(FuncType {
        params: vec![],
        results: vec![ValType::I32],
    });
    let alloc_ty = i32_to_i32;

    let imports = vec![
        WasmImport {
            module: "env".into(),
            name: "print_i32".into(),
            type_idx: print_i32,
        },
        WasmImport {
            module: "env".into(),
            name: "print_i64".into(),
            type_idx: print_i64,
        },
        WasmImport {
            module: "env".into(),
            name: "print_f64".into(),
            type_idx: print_f64,
        },
        WasmImport {
            module: "env".into(),
            name: "print_bool".into(),
            type_idx: print_i32,
        },
        WasmImport {
            module: "env".into(),
            name: "print_str".into(),
            type_idx: print_i32,
        },
        WasmImport {
            module: "env".into(),
            name: "print_unit".into(),
            type_idx: print_unit,
        },
        WasmImport {
            module: "env".into(),
            name: "src_len".into(),
            type_idx: unit_to_i32,
        },
        WasmImport {
            module: "env".into(),
            name: "src_byte".into(),
            type_idx: i32_to_i32,
        },
    ];

    let mut func_indices: HashMap<String, u32> = HashMap::new();
    for (idx, function) in module.funcs.iter().enumerate() {
        func_indices.insert(function.key.clone(), USER_FUNC_BASE + idx as u32);
    }

    let mut funcs = Vec::new();
    // alloc(size) -> old heap pointer, with a hard memory cap.
    let alloc_body = {
        let mut w = Writer::new();
        // local 1 = old heap pointer
        w.u8(0x23);
        w.u32(0);
        w.u8(0x21);
        w.u32(1);
        // heap = old + size
        w.u8(0x20);
        w.u32(1);
        w.u8(0x20);
        w.u32(0);
        w.u8(0x6a);
        w.u8(0x24);
        w.u32(0);
        // if heap > limit then unreachable
        w.u8(0x23);
        w.u32(0);
        w.u8(0x41);
        w.i32(MEMORY_LIMIT as i32);
        w.u8(0x4b);
        w.u8(0x04);
        w.u8(0x40);
        w.u8(0x00);
        w.u8(0x0b);
        w.u8(0x20);
        w.u32(1);
        w
    };
    funcs.push(WasmFunc {
        type_idx: alloc_ty,
        locals: vec![ValType::I32],
        body: alloc_body.bytes,
    });

    for function in &module.funcs {
        let mut codegen = Codegen::new(function, &func_indices, &string_offsets);
        let (body, locals) = codegen.compile();
        let ty = intern(FuncType {
            params: function
                .params
                .iter()
                .map(|v| {
                    function
                        .value_ty(*v)
                        .map(ty_valtype)
                        .unwrap_or(ValType::I32)
                })
                .collect(),
            results: match &function.ret {
                Ty::Unit | Ty::Never => Vec::new(),
                ty => vec![ty_valtype(ty)],
            },
        });
        funcs.push(WasmFunc {
            type_idx: ty,
            locals,
            body,
        });
    }

    let mut exports = Vec::new();
    if let Some(entry) = &module.entry {
        if let Some(index) = func_indices.get(entry) {
            exports.push(WasmExport {
                name: "main".into(),
                kind: ExportKind::Func,
                index: *index,
            });
        }
    }
    exports.push(WasmExport {
        name: "memory".into(),
        kind: ExportKind::Memory,
        index: 0,
    });

    let stats = WasmStats {
        functions: funcs.len(),
        code_bytes: funcs.iter().map(|f| f.body.len()).sum(),
        data_bytes: data.len(),
        imported_functions: imports.len(),
    };
    let entry = module.entry.clone();
    let wasm = WasmModule {
        types,
        imports,
        funcs,
        memory_pages: MEMORY_PAGES,
        globals: vec![WasmGlobal {
            mutable: true,
            init: heap_start as i32,
        }],
        exports,
        data: vec![DataSegment {
            offset: DATA_START,
            bytes: data,
        }],
    };
    Ok(CompiledModule {
        bytes: wasm.encode(),
        entry,
        imports: vec![
            "env.print_i32".into(),
            "env.print_i64".into(),
            "env.print_f64".into(),
            "env.print_bool".into(),
            "env.print_str".into(),
            "env.print_unit".into(),
            "env.src_len".into(),
            "env.src_byte".into(),
        ],
        stats,
    })
}

struct Codegen<'a> {
    function: &'a Function,
    func_indices: &'a HashMap<String, u32>,
    strings: &'a BTreeMap<String, u32>,
    local: HashMap<ValueId, u32>,
    pc: u32,
    locals: Vec<ValType>,
    body: Writer,
}

impl<'a> Codegen<'a> {
    fn new(
        function: &'a Function,
        func_indices: &'a HashMap<String, u32>,
        strings: &'a BTreeMap<String, u32>,
    ) -> Self {
        let mut local = HashMap::new();
        for (index, value) in function.params.iter().enumerate() {
            local.insert(*value, index as u32);
        }
        let mut locals = Vec::new();
        let mut next = function.params.len() as u32;
        for value in 0..function.values.len() as ValueId {
            if local.contains_key(&value) {
                continue;
            }
            local.insert(value, next);
            let ty = function
                .value_ty(value)
                .map(ty_valtype)
                .unwrap_or(ValType::I32);
            locals.push(ty);
            next += 1;
        }
        let pc = next;
        locals.push(ValType::I32);
        Self {
            function,
            func_indices,
            strings,
            local,
            pc,
            locals,
            body: Writer::new(),
        }
    }

    fn local(&self, value: ValueId) -> u32 {
        self.local.get(&value).copied().unwrap_or(0)
    }

    fn get(&mut self, value: ValueId) {
        self.body.u8(0x20);
        self.body.u32(self.local(value));
    }

    fn set(&mut self, value: ValueId) {
        self.body.u8(0x21);
        self.body.u32(self.local(value));
    }

    fn const_i32(&mut self, value: i32) {
        self.body.u8(0x41);
        self.body.i32(value);
    }

    fn compile(&mut self) -> (Vec<u8>, Vec<ValType>) {
        let entry = self.function.entry;
        self.const_i32(entry as i32);
        self.body.u8(0x21);
        self.body.u32(self.pc);
        self.body.u8(0x03); // loop
        self.body.u8(0x40);
        for block in &self.function.blocks {
            self.const_i32(block.id as i32);
            self.body.u8(0x20);
            self.body.u32(self.pc);
            self.body.u8(0x46); // i32.eq
            self.body.u8(0x04); // if
            self.body.u8(0x40);
            for inst in &block.insts {
                self.inst(inst);
            }
            self.terminator(block.id, block.term.as_ref());
            self.body.u8(0x0b);
        }
        self.body.u8(0x0c); // br loop
        self.body.u32(0);
        self.body.u8(0x0b); // end loop
        self.body.u8(0x00); // unreachable fallback
        let locals = std::mem::take(&mut self.locals);
        (std::mem::take(&mut self.body.bytes), locals)
    }

    fn terminator(&mut self, block: BlockId, term: Option<&Terminator>) {
        match term {
            Some(Terminator::Jump(target)) => {
                self.edge(*target, block);
                self.body.u8(0x0c);
                self.body.u32(1);
            }
            Some(Terminator::CondBranch {
                cond,
                then_block,
                else_block,
            }) => {
                self.get(*cond);
                self.body.u8(0x04);
                self.body.u8(0x40);
                self.edge(*then_block, block);
                self.body.u8(0x0c);
                self.body.u32(1);
                self.body.u8(0x05);
                self.edge(*else_block, block);
                self.body.u8(0x0c);
                self.body.u32(1);
                self.body.u8(0x0b);
            }
            Some(Terminator::Return(value)) => {
                if !matches!(self.function.ret, Ty::Unit | Ty::Never) {
                    if let Some(value) = value {
                        self.get(*value);
                    } else {
                        self.const_i32(0);
                    }
                }
                self.body.u8(0x0f);
            }
            Some(Terminator::Unreachable) | None => {
                self.body.u8(0x00);
            }
        }
    }

    fn edge(&mut self, target: BlockId, pred: BlockId) {
        if let Some(block) = self.function.blocks.get(target as usize) {
            for inst in &block.insts {
                if let InstKind::Phi { incoming } = &inst.kind {
                    if let Some((_, value)) = incoming.iter().find(|(b, _)| *b == pred) {
                        self.get(*value);
                        self.set(inst.value);
                    }
                }
            }
        }
        self.const_i32(target as i32);
        self.body.u8(0x21);
        self.body.u32(self.pc);
    }

    fn inst(&mut self, inst: &Inst) {
        match &inst.kind {
            InstKind::ConstInt(value) => {
                if inst.ty == Ty::I64 {
                    self.body.u8(0x42);
                    self.body.i64(*value);
                } else {
                    self.const_i32(*value as i32);
                }
                self.set(inst.value);
            }
            InstKind::ConstFloat(value) => {
                self.body.u8(0x44);
                self.body.f64(*value);
                self.set(inst.value);
            }
            InstKind::ConstBool(value) => {
                self.const_i32(if *value { 1 } else { 0 });
                self.set(inst.value);
            }
            InstKind::ConstUnit => {
                self.const_i32(0);
                self.set(inst.value);
            }
            InstKind::ConstStr(value) => {
                let offset = self.strings.get(value).copied().unwrap_or(DATA_START);
                self.const_i32(offset as i32);
                self.set(inst.value);
            }
            InstKind::Bin { op, lhs, rhs } => {
                self.bin(inst, *op, *lhs, *rhs);
                self.set(inst.value);
            }
            InstKind::Un { op, value } => {
                let operand_ty = self
                    .function
                    .value_ty(*value)
                    .cloned()
                    .unwrap_or(Ty::Unit);
                match op {
                    UnOp::Neg => match operand_ty {
                        Ty::I32 => {
                            self.const_i32(0);
                            self.get(*value);
                            self.body.u8(0x6b);
                        }
                        Ty::I64 => {
                            self.body.u8(0x42);
                            self.body.i64(0);
                            self.get(*value);
                            self.body.u8(0x7d);
                        }
                        Ty::F64 => {
                            self.get(*value);
                            self.body.u8(0x9a);
                        }
                        _ => {
                            self.const_i32(0);
                        }
                    },
                    UnOp::Not => {
                        self.get(*value);
                        self.body.u8(0x45);
                    }
                    UnOp::BitNot => match operand_ty {
                        Ty::I64 => {
                            self.get(*value);
                            self.body.u8(0x42);
                            self.body.i64(-1);
                            self.body.u8(0x85);
                        }
                        _ => {
                            self.get(*value);
                            self.const_i32(-1);
                            self.body.u8(0x73);
                        }
                    },
                    UnOp::Deref => {
                        self.get(*value);
                    }
                }
                self.set(inst.value);
            }
            InstKind::Cast { value, to } => {
                let from = self
                    .function
                    .value_ty(*value)
                    .cloned()
                    .unwrap_or(Ty::Unit);
                self.get(*value);
                match (&from, to) {
                    (Ty::I32, Ty::I64) => self.body.u8(0xac),
                    (Ty::I32, Ty::F64) => self.body.u8(0xb7),
                    (Ty::I64, Ty::I32) => self.body.u8(0xa7),
                    (Ty::I64, Ty::F64) => self.body.u8(0xb9),
                    (Ty::F64, Ty::I32) => self.body.u8(0xaa),
                    (Ty::F64, Ty::I64) => self.body.u8(0xb0),
                    _ => {}
                }
                self.set(inst.value);
            }
            InstKind::Call { func, args } => {
                for arg in args {
                    self.get(*arg);
                }
                let index = match func.as_str() {
                    "@print_i32" => IMPORT_PRINT_I32,
                    "@print_i64" => IMPORT_PRINT_I64,
                    "@print_f64" => IMPORT_PRINT_F64,
                    "@print_bool" => IMPORT_PRINT_BOOL,
                    "@print_str" => IMPORT_PRINT_STR,
                    "@print_unit" => IMPORT_PRINT_UNIT,
                    "@src_len" => IMPORT_SRC_LEN,
                    "@src_byte" => IMPORT_SRC_BYTE,
                    other => self.func_indices.get(other).copied().unwrap_or(ALLOC_FUNC_INDEX),
                };
                self.body.u8(0x10);
                self.body.u32(index);
                if inst.ty == Ty::Unit || inst.ty == Ty::Never {
                    self.const_i32(0);
                }
                self.set(inst.value);
            }
            InstKind::Alloc { size, .. } => {
                self.const_i32(*size as i32);
                self.body.u8(0x10);
                self.body.u32(ALLOC_FUNC_INDEX);
                self.set(inst.value);
            }
            InstKind::AddrOffset { base, offset, .. } => {
                self.get(*base);
                self.const_i32(*offset as i32);
                self.body.u8(0x6a);
                self.set(inst.value);
            }
            InstKind::Load { ptr, ty } => {
                self.get(*ptr);
                let valtype = ty_valtype(ty);
                self.body.u8(match valtype {
                    ValType::I64 => 0x29,
                    ValType::F64 => 0x2b,
                    ValType::I32 => 0x28,
                });
                self.body.u32(if valtype == ValType::I32 { 2 } else { 3 });
                self.body.u32(0);
                self.set(inst.value);
            }
            InstKind::Store { ptr, value } => {
                self.get(*ptr);
                self.get(*value);
                let ty = self
                    .function
                    .value_ty(*value)
                    .cloned()
                    .unwrap_or(Ty::Unit);
                let valtype = ty_valtype(&ty);
                self.body.u8(match valtype {
                    ValType::I64 => 0x37,
                    ValType::F64 => 0x39,
                    ValType::I32 => 0x36,
                });
                self.body.u32(if valtype == ValType::I32 { 2 } else { 3 });
                self.body.u32(0);
                self.const_i32(0);
                self.set(inst.value);
            }
            InstKind::EnumTag { base } => {
                self.get(*base);
                self.body.u8(0x28);
                self.body.u32(2);
                self.body.u32(0);
                self.set(inst.value);
            }
            InstKind::SetTag { base, tag } => {
                self.get(*base);
                self.const_i32(*tag as i32);
                self.body.u8(0x36);
                self.body.u32(2);
                self.body.u32(0);
                self.const_i32(0);
                self.set(inst.value);
            }
            InstKind::Copy { value } => {
                self.get(*value);
                self.set(inst.value);
            }
            InstKind::Phi { .. } => {}
        }
    }

    fn bin(&mut self, _inst: &Inst, op: BinOp, lhs: ValueId, rhs: ValueId) {
        let operand_ty = self
            .function
            .value_ty(lhs)
            .cloned()
            .unwrap_or(Ty::Unit);
        if operand_ty == Ty::F64 && op == BinOp::Rem {
            let mut w = Writer::new();
            w.u8(0x20);
            w.u32(self.local(lhs));
            w.u8(0x20);
            w.u32(self.local(lhs));
            w.u8(0x20);
            w.u32(self.local(rhs));
            w.u8(0xa3);
            w.u8(0x9d); // f64.trunc
            w.u8(0x20);
            w.u32(self.local(rhs));
            w.u8(0xa2);
            w.u8(0xa1);
            self.body.bytes.extend_from_slice(&w.bytes);
            return;
        }
        self.get(lhs);
        self.get(rhs);
        match (&operand_ty, op) {
            (Ty::I32, BinOp::Add) => self.body.u8(0x6a),
            (Ty::I32, BinOp::Sub) => self.body.u8(0x6b),
            (Ty::I32, BinOp::Mul) => self.body.u8(0x6c),
            (Ty::I32, BinOp::Div) => self.body.u8(0x6d),
            (Ty::I32, BinOp::Rem) => self.body.u8(0x6f),
            (Ty::I32, BinOp::Eq) => self.body.u8(0x46),
            (Ty::I32, BinOp::Ne) => self.body.u8(0x47),
            (Ty::I32, BinOp::Lt) => self.body.u8(0x48),
            (Ty::I32, BinOp::Gt) => self.body.u8(0x4a),
            (Ty::I32, BinOp::Le) => self.body.u8(0x4c),
            (Ty::I32, BinOp::Ge) => self.body.u8(0x4e),
            (Ty::I32, BinOp::BitAnd) | (Ty::I32, BinOp::And) => self.body.u8(0x71),
            (Ty::I32, BinOp::BitOr) | (Ty::I32, BinOp::Or) => self.body.u8(0x72),
            (Ty::I32, BinOp::BitXor) => self.body.u8(0x73),
            (Ty::I32, BinOp::Shl) => self.body.u8(0x74),
            (Ty::I32, BinOp::Shr) => self.body.u8(0x75),
            (Ty::I64, BinOp::Add) => self.body.u8(0x7c),
            (Ty::I64, BinOp::Sub) => self.body.u8(0x7d),
            (Ty::I64, BinOp::Mul) => self.body.u8(0x7e),
            (Ty::I64, BinOp::Div) => self.body.u8(0x7f),
            (Ty::I64, BinOp::Rem) => self.body.u8(0x81),
            (Ty::I64, BinOp::Eq) => self.body.u8(0x51),
            (Ty::I64, BinOp::Ne) => self.body.u8(0x52),
            (Ty::I64, BinOp::Lt) => self.body.u8(0x53),
            (Ty::I64, BinOp::Gt) => self.body.u8(0x55),
            (Ty::I64, BinOp::Le) => self.body.u8(0x57),
            (Ty::I64, BinOp::Ge) => self.body.u8(0x59),
            (Ty::I64, BinOp::BitAnd) | (Ty::I64, BinOp::And) => self.body.u8(0x83),
            (Ty::I64, BinOp::BitOr) | (Ty::I64, BinOp::Or) => self.body.u8(0x84),
            (Ty::I64, BinOp::BitXor) => self.body.u8(0x85),
            (Ty::I64, BinOp::Shl) => self.body.u8(0x86),
            (Ty::I64, BinOp::Shr) => self.body.u8(0x87),
            (Ty::F64, BinOp::Add) => self.body.u8(0xa0),
            (Ty::F64, BinOp::Sub) => self.body.u8(0xa1),
            (Ty::F64, BinOp::Mul) => self.body.u8(0xa2),
            (Ty::F64, BinOp::Div) => self.body.u8(0xa3),
            (Ty::F64, BinOp::Eq) => self.body.u8(0x61),
            (Ty::F64, BinOp::Ne) => self.body.u8(0x62),
            (Ty::F64, BinOp::Lt) => self.body.u8(0x63),
            (Ty::F64, BinOp::Gt) => self.body.u8(0x64),
            (Ty::F64, BinOp::Le) => self.body.u8(0x65),
            (Ty::F64, BinOp::Ge) => self.body.u8(0x66),
            (Ty::Bool, BinOp::Eq) => self.body.u8(0x46),
            (Ty::Bool, BinOp::Ne) => self.body.u8(0x47),
            (Ty::Bool, BinOp::And) => self.body.u8(0x71),
            (Ty::Bool, BinOp::Or) => self.body.u8(0x72),
            (Ty::Unit, BinOp::Eq) => self.body.u8(0x46),
            (Ty::Unit, BinOp::Ne) => self.body.u8(0x47),
            (Ty::Str, BinOp::Eq) => self.body.u8(0x46),
            (Ty::Str, BinOp::Ne) => self.body.u8(0x47),
            _ => {
                self.body.u8(0x45);
            }
        }
    }
}
