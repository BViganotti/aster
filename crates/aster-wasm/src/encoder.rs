//! Hand-written WebAssembly binary encoder.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ValType {
    I32,
    I64,
    F64,
}

impl ValType {
    pub fn byte(self) -> u8 {
        match self {
            ValType::I32 => 0x7f,
            ValType::I64 => 0x7e,
            ValType::F64 => 0x7c,
        }
    }
}

pub fn ty_valtype(ty: &aster_types::Ty) -> ValType {
    match ty {
        aster_types::Ty::I64 => ValType::I64,
        aster_types::Ty::F64 => ValType::F64,
        _ => ValType::I32,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

#[derive(Clone, Debug, Default)]
pub struct WasmModule {
    pub types: Vec<FuncType>,
    pub imports: Vec<WasmImport>,
    pub funcs: Vec<WasmFunc>,
    pub memory_pages: u32,
    pub globals: Vec<WasmGlobal>,
    pub exports: Vec<WasmExport>,
    pub data: Vec<DataSegment>,
}

#[derive(Clone, Debug)]
pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub type_idx: u32,
}

#[derive(Clone, Debug)]
pub struct WasmFunc {
    pub type_idx: u32,
    pub locals: Vec<ValType>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct WasmGlobal {
    pub mutable: bool,
    pub init: i32,
}

#[derive(Clone, Debug)]
pub struct WasmExport {
    pub name: String,
    pub kind: ExportKind,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Func,
    Memory,
}

#[derive(Clone, Debug)]
pub struct DataSegment {
    pub offset: u32,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn u32(&mut self, mut value: u32) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            self.bytes.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    pub fn i32(&mut self, value: i32) {
        self.signed(value as i64, 32);
    }

    pub fn i64(&mut self, value: i64) {
        self.signed(value, 64);
    }

    fn signed(&mut self, mut value: i64, bits: u32) {
        let mut more = true;
        while more {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            let sign = byte & 0x40 != 0;
            more = !((value == 0 && !sign) || (value == -1 && sign));
            if more {
                byte |= 0x80;
            }
            self.bytes.push(byte);
        }
        let _ = bits;
    }

    pub fn f64(&mut self, value: f64) {
        self.bytes.extend_from_slice(&value.to_bits().to_le_bytes());
    }

    pub fn name(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.bytes.extend_from_slice(value.as_bytes());
    }

    pub fn section(&mut self, id: u8, content: &[u8]) {
        self.u8(id);
        self.u32(content.len() as u32);
        self.bytes.extend_from_slice(content);
    }
}

impl WasmModule {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.bytes.extend_from_slice(b"\0asm");
        out.bytes.extend_from_slice(&[1, 0, 0, 0]);

        let mut types = Writer::new();
        types.u32(self.types.len() as u32);
        for ty in &self.types {
            types.u8(0x60);
            types.u32(ty.params.len() as u32);
            for param in &ty.params {
                types.u8(param.byte());
            }
            types.u32(ty.results.len() as u32);
            for result in &ty.results {
                types.u8(result.byte());
            }
        }
        out.section(1, &types.bytes);

        if !self.imports.is_empty() {
            let mut imports = Writer::new();
            imports.u32(self.imports.len() as u32);
            for import in &self.imports {
                imports.name(&import.module);
                imports.name(&import.name);
                imports.u8(0);
                imports.u32(import.type_idx);
            }
            out.section(2, &imports.bytes);
        }

        let mut functions = Writer::new();
        functions.u32(self.funcs.len() as u32);
        for function in &self.funcs {
            functions.u32(function.type_idx);
        }
        if !self.funcs.is_empty() {
            out.section(3, &functions.bytes);
        }

        let mut memory = Writer::new();
        memory.u32(1);
        memory.u8(0);
        memory.u32(self.memory_pages);
        out.section(5, &memory.bytes);

        if !self.globals.is_empty() {
            let mut globals = Writer::new();
            globals.u32(self.globals.len() as u32);
            for global in &self.globals {
                globals.u8(ValType::I32.byte());
                globals.u8(if global.mutable { 1 } else { 0 });
                globals.u8(0x41);
                globals.i32(global.init);
                globals.u8(0x0b);
            }
            out.section(6, &globals.bytes);
        }

        let mut exports = Writer::new();
        exports.u32(self.exports.len() as u32);
        for export in &self.exports {
            exports.name(&export.name);
            exports.u8(match export.kind {
                ExportKind::Func => 0,
                ExportKind::Memory => 2,
            });
            exports.u32(export.index);
        }
        if !self.exports.is_empty() {
            out.section(7, &exports.bytes);
        }

        let mut code = Writer::new();
        code.u32(self.funcs.len() as u32);
        for function in &self.funcs {
            let mut body = Writer::new();
            let mut groups: Vec<(ValType, u32)> = Vec::new();
            for local in &function.locals {
                match groups.last_mut() {
                    Some((ty, count)) if ty == local => *count += 1,
                    _ => groups.push((*local, 1)),
                }
            }
            body.u32(groups.len() as u32);
            for (ty, count) in groups {
                body.u32(count);
                body.u8(ty.byte());
            }
            body.bytes.extend_from_slice(&function.body);
            body.u8(0x0b);
            code.u32(body.bytes.len() as u32);
            code.bytes.extend_from_slice(&body.bytes);
        }
        out.section(10, &code.bytes);

        if !self.data.is_empty() {
            let mut data = Writer::new();
            data.u32(self.data.len() as u32);
            for segment in &self.data {
                data.u32(0);
                data.u8(0x41);
                data.i32(segment.offset as i32);
                data.u8(0x0b);
                data.u32(segment.bytes.len() as u32);
                data.bytes.extend_from_slice(&segment.bytes);
            }
            out.section(11, &data.bytes);
        }

        out.bytes
    }
}

/// String pool: length-prefixed UTF-8 blobs aligned to eight bytes.
#[derive(Clone, Debug, Default)]
pub struct StringPool {
    pub offsets: BTreeMap<String, u32>,
    pub data: Vec<u8>,
    pub next_offset: u32,
    pub heap_start: u32,
}

impl StringPool {
    pub fn new(start: u32) -> Self {
        Self {
            offsets: BTreeMap::new(),
            data: Vec::new(),
            next_offset: start,
            heap_start: start,
        }
    }

    pub fn intern(&mut self, value: &str) -> u32 {
        if let Some(offset) = self.offsets.get(value) {
            return *offset;
        }
        let offset = self.next_offset;
        let blob_start = self.data.len();
        let bytes = value.as_bytes();
        self.data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.data.extend_from_slice(bytes);
        while (self.data.len() % 8) != 0 {
            self.data.push(0);
        }
        let blob_len = self.data.len() - blob_start;
        self.next_offset += blob_len as u32;
        self.heap_start = (self.next_offset + 7) & !7;
        self.offsets.insert(value.to_string(), offset);
        offset
    }

    pub fn finish(mut self) -> (BTreeMap<String, u32>, Vec<u8>, u32) {
        self.heap_start = (self.next_offset + 7) & !7;
        (self.offsets, self.data, self.heap_start)
    }
}
