//! A small WebAssembly runtime used for differential testing of generated
//! modules. It implements the instruction subset emitted by the backend.

use crate::encoder::{FuncType, ValType};
use crate::host::{Host, PrintHost};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct RuntimeLimits {
    pub steps: u64,
    pub call_depth: usize,
    pub output_bytes: usize,
    pub max_memory_pages: u32,
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self {
            steps: 5_000_000,
            call_depth: 512,
            output_bytes: 1_048_576,
            max_memory_pages: 1024,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeTrap {
    pub message: String,
}

impl RuntimeTrap {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RuntimeTrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WasmValue {
    I32(u32),
    I64(u64),
    F64(f64),
}

impl WasmValue {
    pub fn as_i32(self) -> Option<i32> {
        match self {
            WasmValue::I32(v) => Some(v as i32),
            _ => None,
        }
    }

    pub fn as_i64(self) -> Option<i64> {
        match self {
            WasmValue::I64(v) => Some(v as i64),
            _ => None,
        }
    }

    pub fn as_f64(self) -> Option<f64> {
        match self {
            WasmValue::F64(v) => Some(v),
            _ => None,
        }
    }

    pub fn display(self) -> String {
        match self {
            WasmValue::I32(v) => (v as i32).to_string(),
            WasmValue::I64(v) => (v as i64).to_string(),
            WasmValue::F64(v) => v.to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RunOutput {
    pub output: String,
    pub return_value: Option<WasmValue>,
    pub instructions: u64,
}

pub fn run_wasm(bytes: &[u8], limits: &RuntimeLimits) -> Result<RunOutput, RuntimeTrap> {
    let mut host = PrintHost::new(limits.output_bytes);
    run_with_host(bytes, &mut host, limits)
}

pub fn run_with_host(
    bytes: &[u8],
    host: &mut dyn Host,
    limits: &RuntimeLimits,
) -> Result<RunOutput, RuntimeTrap> {
    let module = parse_module(bytes)?;
    let mut instance = Instance::new(&module, host, limits)?;
    let (kind, index) = module
        .exports
        .get("main")
        .copied()
        .ok_or_else(|| RuntimeTrap::new("module does not export `main`"))?;
    if kind != 0 {
        return Err(RuntimeTrap::new("`main` export is not a function"));
    }
    let result = instance.call(index, Vec::new())?;
    Ok(RunOutput {
        output: instance.host.output(),
        return_value: result,
        instructions: instance.instructions,
    })
}

// ----------------------------------------------------------------------
// Module parsing
// ----------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ImportedFunc {
    name: String,
    type_idx: u32,
}

#[derive(Clone, Debug)]
struct DefinedFunc {
    type_idx: u32,
    locals: Vec<ValType>,
    code: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Module {
    types: Vec<FuncType>,
    imports: Vec<ImportedFunc>,
    funcs: Vec<DefinedFunc>,
    memory_pages: u32,
    globals: Vec<WasmValue>,
    exports: HashMap<String, (u8, u32)>,
    data: Vec<(u32, Vec<u8>)>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn u8(&mut self) -> Result<u8, RuntimeTrap> {
        let value = *self
            .data
            .get(self.pos)
            .ok_or_else(|| RuntimeTrap::new("unexpected end of wasm"))?;
        self.pos += 1;
        Ok(value)
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8], RuntimeTrap> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| RuntimeTrap::new("wasm length overflow"))?;
        if end > self.data.len() {
            return Err(RuntimeTrap::new("unexpected end of wasm"));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, RuntimeTrap> {
        let mut result: u64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            result |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                if result > u32::MAX as u64 {
                    return Err(RuntimeTrap::new("unsigned LEB128 overflow"));
                }
                return Ok(result as u32);
            }
            shift += 7;
            if shift >= 35 {
                return Err(RuntimeTrap::new("invalid unsigned LEB128"));
            }
        }
    }

    fn i32(&mut self) -> Result<i32, RuntimeTrap> {
        let mut result: i64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            result |= ((byte & 0x7f) as i64) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                if shift < 64 && byte & 0x40 != 0 {
                    result |= (!0i64) << shift;
                }
                return Ok(result as i32);
            }
            if shift >= 35 {
                return Err(RuntimeTrap::new("invalid signed LEB128"));
            }
        }
    }

    fn i64(&mut self) -> Result<i64, RuntimeTrap> {
        let mut result: i64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            result |= ((byte & 0x7f) as i64) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                if shift < 64 && byte & 0x40 != 0 {
                    result |= (!0i64) << shift;
                }
                return Ok(result);
            }
            if shift >= 70 {
                return Err(RuntimeTrap::new("invalid signed LEB128"));
            }
        }
    }

    fn f64(&mut self) -> Result<f64, RuntimeTrap> {
        let bytes = self.bytes(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(f64::from_bits(u64::from_le_bytes(array)))
    }

    fn name(&mut self) -> Result<String, RuntimeTrap> {
        let len = self.u32()? as usize;
        let bytes = self.bytes(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| RuntimeTrap::new("invalid UTF-8 name"))
    }

    fn valtype(&mut self) -> Result<ValType, RuntimeTrap> {
        match self.u8()? {
            0x7f => Ok(ValType::I32),
            0x7e => Ok(ValType::I64),
            0x7c => Ok(ValType::F64),
            other => Err(RuntimeTrap::new(format!("unsupported value type {other:#x}"))),
        }
    }
}

fn parse_module(bytes: &[u8]) -> Result<Module, RuntimeTrap> {
    if bytes.len() < 8 || &bytes[..4] != b"\0asm" {
        return Err(RuntimeTrap::new("not a WebAssembly module"));
    }
    if bytes[4..8] != [1, 0, 0, 0] {
        return Err(RuntimeTrap::new("unsupported WebAssembly version"));
    }
    let mut reader = Reader::new(&bytes[8..]);
    let mut module = Module {
        types: Vec::new(),
        imports: Vec::new(),
        funcs: Vec::new(),
        memory_pages: 0,
        globals: Vec::new(),
        exports: HashMap::new(),
        data: Vec::new(),
    };
    let mut function_types: Vec<u32> = Vec::new();
    let mut code_bodies: Vec<(Vec<ValType>, Vec<u8>)> = Vec::new();
    while !reader.done() {
        let id = reader.u8()?;
        let size = reader.u32()? as usize;
        let payload = reader.bytes(size)?;
        let mut section = Reader::new(payload);
        match id {
            0 => {}
            1 => {
                let count = section.u32()?;
                for _ in 0..count {
                    if section.u8()? != 0x60 {
                        return Err(RuntimeTrap::new("invalid function type"));
                    }
                    let params = read_valtypes(&mut section)?;
                    let results = read_valtypes(&mut section)?;
                    module.types.push(FuncType { params, results });
                }
            }
            2 => {
                let count = section.u32()?;
                for _ in 0..count {
                    let _module = section.name()?;
                    let name = section.name()?;
                    let kind = section.u8()?;
                    match kind {
                        0 => {
                            let type_idx = section.u32()?;
                            module.imports.push(ImportedFunc { name, type_idx });
                        }
                        1 => {
                            section.u8()?;
                            section.u32()?;
                            let flags = section.u8()?;
                            section.u32()?;
                            if flags & 1 != 0 {
                                section.u32()?;
                            }
                        }
                        2 => {
                            let flags = section.u8()?;
                            section.u32()?;
                            if flags & 1 != 0 {
                                section.u32()?;
                            }
                        }
                        3 => {
                            section.valtype()?;
                            section.u8()?;
                        }
                        _ => return Err(RuntimeTrap::new("unsupported import kind")),
                    }
                }
            }
            3 => {
                let count = section.u32()?;
                for _ in 0..count {
                    function_types.push(section.u32()?);
                }
            }
            5 => {
                let count = section.u32()?;
                if count > 1 {
                    return Err(RuntimeTrap::new("multiple memories are not supported"));
                }
                if count == 1 {
                    let flags = section.u8()?;
                    let min = section.u32()?;
                    if flags & 1 != 0 {
                        let _max = section.u32()?;
                    }
                    module.memory_pages = min;
                }
            }
            6 => {
                let count = section.u32()?;
                for _ in 0..count {
                    let ty = section.valtype()?;
                    let _mutable = section.u8()?;
                    let op = section.u8()?;
                    let value = match op {
                        0x41 => WasmValue::I32(section.i32()? as u32),
                        0x42 => WasmValue::I64(section.i64()? as u64),
                        0x44 => WasmValue::F64(section.f64()?),
                        _ => return Err(RuntimeTrap::new("unsupported global initializer")),
                    };
                    if ty != val_of(value) {
                        return Err(RuntimeTrap::new("global initializer type mismatch"));
                    }
                    if section.u8()? != 0x0b {
                        return Err(RuntimeTrap::new("invalid global initializer"));
                    }
                    module.globals.push(value);
                }
            }
            7 => {
                let count = section.u32()?;
                for _ in 0..count {
                    let name = section.name()?;
                    let kind = section.u8()?;
                    let index = section.u32()?;
                    module.exports.insert(name, (kind, index));
                }
            }
            10 => {
                let count = section.u32()?;
                for _ in 0..count {
                    let body_size = section.u32()? as usize;
                    let body = section.bytes(body_size)?;
                    let mut body_reader = Reader::new(body);
                    let groups = body_reader.u32()?;
                    let mut locals = Vec::new();
                    for _ in 0..groups {
                        let count = body_reader.u32()?;
                        let ty = body_reader.valtype()?;
                        if count > 100_000 {
                            return Err(RuntimeTrap::new("too many locals"));
                        }
                        for _ in 0..count {
                            locals.push(ty);
                        }
                    }
                    let code = body_reader.bytes(body.len().saturating_sub(body_reader.pos))?;
                    code_bodies.push((locals, code.to_vec()));
                }
            }
            11 => {
                let count = section.u32()?;
                for _ in 0..count {
                    let _memidx = section.u32()?;
                    let op = section.u8()?;
                    if op != 0x41 {
                        return Err(RuntimeTrap::new("unsupported data offset"));
                    }
                    let offset = section.i32()? as u32;
                    if section.u8()? != 0x0b {
                        return Err(RuntimeTrap::new("invalid data offset"));
                    }
                    let len = section.u32()? as usize;
                    let bytes = section.bytes(len)?.to_vec();
                    module.data.push((offset, bytes));
                }
            }
            _ => {}
        }
    }
    if function_types.len() != code_bodies.len() {
        return Err(RuntimeTrap::new("function and code section length mismatch"));
    }
    for (type_idx, (locals, code)) in function_types.into_iter().zip(code_bodies) {
        module.funcs.push(DefinedFunc {
            type_idx,
            locals,
            code,
        });
    }
    Ok(module)
}

fn read_valtypes(reader: &mut Reader<'_>) -> Result<Vec<ValType>, RuntimeTrap> {
    let count = reader.u32()?;
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(reader.valtype()?);
    }
    Ok(out)
}

fn val_of(value: WasmValue) -> ValType {
    match value {
        WasmValue::I32(_) => ValType::I32,
        WasmValue::I64(_) => ValType::I64,
        WasmValue::F64(_) => ValType::F64,
    }
}

// ----------------------------------------------------------------------
// Execution
// ----------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelKind {
    Block,
    Loop,
    If,
}

#[derive(Clone, Debug)]
struct Label {
    kind: LabelKind,
    stack_height: usize,
    start_pc: usize,
    opcode_pc: usize,
}

struct Frame {
    locals: Vec<WasmValue>,
    stack: Vec<WasmValue>,
    labels: Vec<Label>,
    pc: usize,
}

struct Instance<'a> {
    module: &'a Module,
    memory: Vec<u8>,
    globals: Vec<WasmValue>,
    host: &'a mut dyn Host,
    limits: &'a RuntimeLimits,
    instructions: u64,
    depth: usize,
}

impl<'a> Instance<'a> {
    fn new(
        module: &'a Module,
        host: &'a mut dyn Host,
        limits: &'a RuntimeLimits,
    ) -> Result<Self, RuntimeTrap> {
        if module.memory_pages > limits.max_memory_pages {
            return Err(RuntimeTrap::new("module requests too much memory"));
        }
        let size = module.memory_pages as usize * 65_536;
        let mut memory = vec![0u8; size];
        for (offset, bytes) in &module.data {
            let start = *offset as usize;
            let end = start
                .checked_add(bytes.len())
                .ok_or_else(|| RuntimeTrap::new("data segment overflow"))?;
            if end > memory.len() {
                return Err(RuntimeTrap::new("data segment out of bounds"));
            }
            memory[start..end].copy_from_slice(bytes);
        }
        let mut globals = module.globals.clone();
        while globals.len() < 1 {
            globals.push(WasmValue::I32(0));
        }
        Ok(Self {
            module,
            memory,
            globals,
            host,
            limits,
            instructions: 0,
            depth: 0,
        })
    }

    fn call(&mut self, index: u32, args: Vec<WasmValue>) -> Result<Option<WasmValue>, RuntimeTrap> {
        let imported = self.module.imports.len() as u32;
        if index < imported {
            let import = &self.module.imports[index as usize];
            let ty = &self.module.types[import.type_idx as usize];
            if ty.params.len() != args.len() {
                return Err(RuntimeTrap::new("import argument count mismatch"));
            }
            self.call_import(&import.name, &args)?;
            return Ok(if ty.results.is_empty() {
                None
            } else {
                Some(WasmValue::I32(0))
            });
        }
        let defined = (index - imported) as usize;
        let function = self
            .module
            .funcs
            .get(defined)
            .ok_or_else(|| RuntimeTrap::new("function index out of range"))?;
        let ty = self
            .module
            .types
            .get(function.type_idx as usize)
            .ok_or_else(|| RuntimeTrap::new("function type out of range"))?;
        if ty.params.len() != args.len() {
            return Err(RuntimeTrap::new("function argument count mismatch"));
        }
        if self.depth >= self.limits.call_depth {
            return Err(RuntimeTrap::new("call depth limit exceeded"));
        }
        self.depth += 1;
        let mut locals = args;
        for ty in &function.locals {
            locals.push(match ty {
                ValType::I32 => WasmValue::I32(0),
                ValType::I64 => WasmValue::I64(0),
                ValType::F64 => WasmValue::F64(0.0),
            });
        }
        let mut frame = Frame {
            locals,
            stack: Vec::new(),
            labels: Vec::new(),
            pc: 0,
        };
        let result = self.execute(&function.code.clone(), &mut frame, ty);
        self.depth = self.depth.saturating_sub(1);
        result
    }

    fn call_import(&mut self, name: &str, args: &[WasmValue]) -> Result<(), RuntimeTrap> {
        match name {
            "print_i32" => self
                .host
                .print_i32(args.first().and_then(|v| v.as_i32()).unwrap_or(0)),
            "print_i64" => self
                .host
                .print_i64(args.first().and_then(|v| v.as_i64()).unwrap_or(0)),
            "print_f64" => self
                .host
                .print_f64(args.first().and_then(|v| v.as_f64()).unwrap_or(0.0)),
            "print_bool" => self
                .host
                .print_bool(args.first().and_then(|v| v.as_i32()).unwrap_or(0) != 0),
            "print_str" => {
                let ptr = args.first().and_then(|v| v.as_i32()).unwrap_or(0) as u32 as usize;
                let len = self.read_u32(ptr)? as usize;
                let start = ptr + 4;
                let end = start
                    .checked_add(len)
                    .ok_or_else(|| RuntimeTrap::new("string bounds overflow"))?;
                if end > self.memory.len() {
                    return Err(RuntimeTrap::new("string out of bounds"));
                }
                let text = String::from_utf8_lossy(&self.memory[start..end]).to_string();
                self.host.print_str(&text);
            }
            "print_unit" => self.host.print_unit(),
            other => {
                return Err(RuntimeTrap::new(format!(
                    "unknown host import `{other}`"
                )))
            }
        }
        Ok(())
    }

    fn step(&mut self) -> Result<(), RuntimeTrap> {
        self.instructions = self.instructions.saturating_add(1);
        if self.instructions > self.limits.steps {
            return Err(RuntimeTrap::new("instruction limit exceeded"));
        }
        Ok(())
    }

    fn execute(
        &mut self,
        code: &[u8],
        frame: &mut Frame,
        ty: &FuncType,
    ) -> Result<Option<WasmValue>, RuntimeTrap> {
        while frame.pc < code.len() {
            self.step()?;
            let opcode_pc = frame.pc;
            let op = code[frame.pc];
            frame.pc += 1;
            match op {
                0x00 => return Err(RuntimeTrap::new("unreachable executed")),
                0x01 => {}
                0x02 | 0x03 | 0x04 => {
                    // block / loop / if blocktype
                    let blocktype = *code
                        .get(frame.pc)
                        .ok_or_else(|| RuntimeTrap::new("missing block type"))?;
                    frame.pc += 1;
                    if blocktype != 0x40 && !matches!(blocktype, 0x7f | 0x7e | 0x7c) {
                        return Err(RuntimeTrap::new("unsupported block type"));
                    }
                    if op == 0x04 {
                        let condition = frame
                            .stack
                            .pop()
                            .and_then(|v| v.as_i32())
                            .ok_or_else(|| RuntimeTrap::new("if condition missing"))?;
                        let end_pc = self.find_end(code, opcode_pc)?;
                        if condition != 0 {
                            frame.labels.push(Label {
                                kind: LabelKind::If,
                                stack_height: frame.stack.len(),
                                start_pc: frame.pc,
                                opcode_pc,
                            });
                        } else if let Some(else_pc) = self.find_else(code, opcode_pc)? {
                            frame.labels.push(Label {
                                kind: LabelKind::If,
                                stack_height: frame.stack.len(),
                                start_pc: else_pc + 1,
                                opcode_pc,
                            });
                            frame.pc = else_pc + 1;
                        } else {
                            frame.pc = end_pc + 1;
                        }
                    } else {
                        frame.labels.push(Label {
                            kind: if op == 0x03 {
                                LabelKind::Loop
                            } else {
                                LabelKind::Block
                            },
                            stack_height: frame.stack.len(),
                            start_pc: frame.pc,
                            opcode_pc,
                        });
                    }
                }
                0x05 => {
                    // else: only reachable on the true path of an if.
                    let label = frame
                        .labels
                        .pop()
                        .ok_or_else(|| RuntimeTrap::new("else without if"))?;
                    let end_pc = self.find_end(code, label.opcode_pc)?;
                    frame.pc = end_pc + 1;
                }
                0x0b => {
                    if frame.labels.pop().is_none() {
                        break;
                    }
                }
                0x0c => {
                    let depth = read_u32(code, &mut frame.pc)? as usize;
                    self.branch(frame, code, depth)?;
                }
                0x0d => {
                    let depth = read_u32(code, &mut frame.pc)? as usize;
                    let condition = frame
                        .stack
                        .pop()
                        .and_then(|v| v.as_i32())
                        .ok_or_else(|| RuntimeTrap::new("br_if condition missing"))?;
                    if condition != 0 {
                        self.branch(frame, code, depth)?;
                    }
                }
                0x0f => {
                    let value = if ty.results.is_empty() {
                        None
                    } else {
                        Some(frame.stack.pop().ok_or_else(|| {
                            RuntimeTrap::new("return value missing")
                        })?)
                    };
                    return Ok(value);
                }
                0x10 => {
                    let index = read_u32(code, &mut frame.pc)?;
                    let callee_ty = self.function_type(index)?;
                    let mut args = Vec::new();
                    for _ in 0..callee_ty.params.len() {
                        args.push(
                            frame
                                .stack
                                .pop()
                                .ok_or_else(|| RuntimeTrap::new("call argument missing"))?,
                        );
                    }
                    args.reverse();
                    if let Some(value) = self.call(index, args)? {
                        frame.stack.push(value);
                    }
                }
                0x1a => {
                    frame.stack.pop();
                }
                0x20 => {
                    let index = read_u32(code, &mut frame.pc)? as usize;
                    let value = *frame
                        .locals
                        .get(index)
                        .ok_or_else(|| RuntimeTrap::new("local index out of range"))?;
                    frame.stack.push(value);
                }
                0x21 => {
                    let index = read_u32(code, &mut frame.pc)? as usize;
                    let value = frame
                        .stack
                        .pop()
                        .ok_or_else(|| RuntimeTrap::new("local.set stack underflow"))?;
                    *frame
                        .locals
                        .get_mut(index)
                        .ok_or_else(|| RuntimeTrap::new("local index out of range"))? = value;
                }
                0x22 => {
                    let index = read_u32(code, &mut frame.pc)? as usize;
                    let value = *frame
                        .stack
                        .last()
                        .ok_or_else(|| RuntimeTrap::new("local.tee stack underflow"))?;
                    *frame
                        .locals
                        .get_mut(index)
                        .ok_or_else(|| RuntimeTrap::new("local index out of range"))? = value;
                }
                0x23 => {
                    let index = read_u32(code, &mut frame.pc)? as usize;
                    let value = *self
                        .globals
                        .get(index)
                        .ok_or_else(|| RuntimeTrap::new("global index out of range"))?;
                    frame.stack.push(value);
                }
                0x24 => {
                    let index = read_u32(code, &mut frame.pc)? as usize;
                    let value = frame
                        .stack
                        .pop()
                        .ok_or_else(|| RuntimeTrap::new("global.set stack underflow"))?;
                    *self
                        .globals
                        .get_mut(index)
                        .ok_or_else(|| RuntimeTrap::new("global index out of range"))? = value;
                }
                0x28 | 0x29 | 0x2b => {
                    let _align = read_u32(code, &mut frame.pc)?;
                    let _offset = read_u32(code, &mut frame.pc)?;
                    let address = frame
                        .stack
                        .pop()
                        .and_then(|v| v.as_i32())
                        .ok_or_else(|| RuntimeTrap::new("load address missing"))? as u32
                        as usize;
                    let value = match op {
                        0x28 => WasmValue::I32(self.read_u32(address)?),
                        0x29 => WasmValue::I64(self.read_u64(address)?),
                        0x2b => WasmValue::F64(f64::from_bits(self.read_u64(address)?)),
                        _ => unreachable!(),
                    };
                    frame.stack.push(value);
                }
                0x36 | 0x37 | 0x39 => {
                    let _align = read_u32(code, &mut frame.pc)?;
                    let _offset = read_u32(code, &mut frame.pc)?;
                    let value = frame
                        .stack
                        .pop()
                        .ok_or_else(|| RuntimeTrap::new("store value missing"))?;
                    let address = frame
                        .stack
                        .pop()
                        .and_then(|v| v.as_i32())
                        .ok_or_else(|| RuntimeTrap::new("store address missing"))? as u32
                        as usize;
                    match op {
                        0x36 => self.write_u32(address, value.as_i32().unwrap_or(0) as u32)?,
                        0x37 => self.write_u64(address, value.as_i64().unwrap_or(0) as u64)?,
                        0x39 => self.write_u64(
                            address,
                            value.as_f64().unwrap_or(0.0).to_bits(),
                        )?,
                        _ => unreachable!(),
                    }
                }
                0x41 => {
                    let value = read_i32(code, &mut frame.pc)?;
                    frame.stack.push(WasmValue::I32(value as u32));
                }
                0x42 => {
                    let value = read_i64(code, &mut frame.pc)?;
                    frame.stack.push(WasmValue::I64(value as u64));
                }
                0x44 => {
                    let value = read_f64(code, &mut frame.pc)?;
                    frame.stack.push(WasmValue::F64(value));
                }
                0x45 => {
                    let value = pop_i32(frame)?;
                    frame.stack.push(WasmValue::I32((value == 0) as u32));
                }
                0x46 | 0x47 | 0x48 | 0x49 | 0x4a | 0x4b | 0x4c | 0x4d | 0x4e | 0x4f => {
                    let b = pop_u32(frame)?;
                    let a = pop_u32(frame)?;
                    let result = match op {
                        0x46 => a == b,
                        0x47 => a != b,
                        0x48 => (a as i32) < (b as i32),
                        0x49 => a < b,
                        0x4a => (a as i32) > (b as i32),
                        0x4b => a > b,
                        0x4c => (a as i32) <= (b as i32),
                        0x4d => a <= b,
                        0x4e => (a as i32) >= (b as i32),
                        0x4f => a >= b,
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::I32(result as u32));
                }
                0x50 => {
                    let value = pop_i64(frame)?;
                    frame.stack.push(WasmValue::I32((value == 0) as u32));
                }
                0x51..=0x5a => {
                    let b = pop_u64(frame)?;
                    let a = pop_u64(frame)?;
                    let result = match op {
                        0x51 => a == b,
                        0x52 => a != b,
                        0x53 => (a as i64) < (b as i64),
                        0x54 => a < b,
                        0x55 => (a as i64) > (b as i64),
                        0x56 => a > b,
                        0x57 => (a as i64) <= (b as i64),
                        0x58 => a <= b,
                        0x59 => (a as i64) >= (b as i64),
                        0x5a => a >= b,
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::I32(result as u32));
                }
                0x61..=0x66 => {
                    let b = pop_f64(frame)?;
                    let a = pop_f64(frame)?;
                    let result = match op {
                        0x61 => a == b,
                        0x62 => a != b,
                        0x63 => a < b,
                        0x64 => a > b,
                        0x65 => a <= b,
                        0x66 => a >= b,
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::I32(result as u32));
                }
                0x6a | 0x6b | 0x6c | 0x6d | 0x6f | 0x71 | 0x72 | 0x73 | 0x74 | 0x75 | 0x76 => {
                    let b = pop_u32(frame)?;
                    let a = pop_u32(frame)?;
                    let value = match op {
                        0x6a => a.wrapping_add(b),
                        0x6b => a.wrapping_sub(b),
                        0x6c => a.wrapping_mul(b),
                        0x6d => {
                            if b == 0 {
                                return Err(RuntimeTrap::new("integer divide by zero"));
                            }
                            if a == i32::MIN as u32 && b == (-1i32) as u32 {
                                return Err(RuntimeTrap::new("integer division overflow"));
                            }
                            ((a as i32) / (b as i32)) as u32
                        }
                        0x6f => {
                            if b == 0 {
                                return Err(RuntimeTrap::new("integer remainder by zero"));
                            }
                            if b == (-1i32) as u32 {
                                0
                            } else {
                                ((a as i32) % (b as i32)) as u32
                            }
                        }
                        0x71 => a & b,
                        0x72 => a | b,
                        0x73 => a ^ b,
                        0x74 => a.wrapping_shl(b & 31),
                        0x75 => ((a as i32) >> (b & 31)) as u32,
                        0x76 => a >> (b & 31),
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::I32(value));
                }
                0x7c | 0x7d | 0x7e | 0x7f | 0x81 | 0x83 | 0x84 | 0x85 | 0x86 | 0x87 => {
                    let b = pop_u64(frame)?;
                    let a = pop_u64(frame)?;
                    let value = match op {
                        0x7c => a.wrapping_add(b),
                        0x7d => a.wrapping_sub(b),
                        0x7e => a.wrapping_mul(b),
                        0x7f => {
                            if b == 0 {
                                return Err(RuntimeTrap::new("integer divide by zero"));
                            }
                            if a == i64::MIN as u64 && b == (-1i64) as u64 {
                                return Err(RuntimeTrap::new("integer division overflow"));
                            }
                            ((a as i64) / (b as i64)) as u64
                        }
                        0x81 => {
                            if b == 0 {
                                return Err(RuntimeTrap::new("integer remainder by zero"));
                            }
                            if b == (-1i64) as u64 {
                                0
                            } else {
                                ((a as i64) % (b as i64)) as u64
                            }
                        }
                        0x83 => a & b,
                        0x84 => a | b,
                        0x85 => a ^ b,
                        0x86 => a.wrapping_shl((b & 63) as u32),
                        0x87 => ((a as i64) >> (b & 63)) as u64,
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::I64(value));
                }
                0x9a => {
                    let value = pop_f64(frame)?;
                    frame.stack.push(WasmValue::F64(-value));
                }
                0x9d => {
                    let value = pop_f64(frame)?;
                    frame.stack.push(WasmValue::F64(value.trunc()));
                }
                0xa0 | 0xa1 | 0xa2 | 0xa3 => {
                    let b = pop_f64(frame)?;
                    let a = pop_f64(frame)?;
                    let value = match op {
                        0xa0 => a + b,
                        0xa1 => a - b,
                        0xa2 => a * b,
                        0xa3 => a / b,
                        _ => unreachable!(),
                    };
                    frame.stack.push(WasmValue::F64(value));
                }
                0xac => {
                    let value = pop_i32(frame)?;
                    frame.stack.push(WasmValue::I64(value as i64 as u64));
                }
                0xae => {
                    let value = pop_f64(frame)?;
                    if !value.is_finite() || value < i64::MIN as f64 || value > i64::MAX as f64 {
                        return Err(RuntimeTrap::new("f64 to i64 conversion overflow"));
                    }
                    frame.stack.push(WasmValue::I64(value as i64 as u64));
                }
                0xb7 => {
                    let value = pop_u64(frame)?;
                    frame.stack.push(WasmValue::I32(value as u32));
                }
                0xb8 => {
                    let value = pop_f64(frame)?;
                    if !value.is_finite() || value < i32::MIN as f64 || value > i32::MAX as f64 {
                        return Err(RuntimeTrap::new("f64 to i32 conversion overflow"));
                    }
                    frame.stack.push(WasmValue::I32(value as i32 as u32));
                }
                0xbb => {
                    let value = pop_i32(frame)?;
                    frame.stack.push(WasmValue::F64(value as f64));
                }
                0xbd => {
                    let value = pop_i64(frame)?;
                    frame.stack.push(WasmValue::F64(value as f64));
                }
                0xbe => {
                    let value = pop_f64(frame)?;
                    if !value.is_finite() || value < i64::MIN as f64 || value > i64::MAX as f64 {
                        return Err(RuntimeTrap::new("f64 to i64 conversion overflow"));
                    }
                    frame.stack.push(WasmValue::I64(value as i64 as u64));
                }
                other => {
                    return Err(RuntimeTrap::new(format!(
                        "unsupported opcode {other:#x} at {}",
                        opcode_pc
                    )))
                }
            }
        }
        if ty.results.is_empty() {
            Ok(None)
        } else {
            Ok(Some(
                frame.stack.pop().ok_or_else(|| {
                    RuntimeTrap::new(format!(
                        "function ended without a result (pc {}, code len {}, labels {})",
                        frame.pc,
                        code.len(),
                        frame.labels.len()
                    ))
                })?,
            ))
        }
    }

    fn branch(&mut self, frame: &mut Frame, code: &[u8], depth: usize) -> Result<(), RuntimeTrap> {
        if depth >= frame.labels.len() {
            return Err(RuntimeTrap::new("branch depth out of range"));
        }
        let target_index = frame.labels.len() - 1 - depth;
        let label = frame.labels[target_index].clone();
        frame.stack.truncate(label.stack_height);
        match label.kind {
            LabelKind::Loop => {
                frame.labels.truncate(target_index + 1);
                frame.pc = label.start_pc;
            }
            LabelKind::Block | LabelKind::If => {
                let end = self.find_end(code, label.opcode_pc)?;
                frame.labels.truncate(target_index);
                frame.pc = end + 1;
            }
        }
        Ok(())
    }

    fn function_type(&self, index: u32) -> Result<&FuncType, RuntimeTrap> {
        let imported = self.module.imports.len() as u32;
        let type_idx = if index < imported {
            self.module.imports[index as usize].type_idx
        } else {
            self.module
                .funcs
                .get((index - imported) as usize)
                .ok_or_else(|| RuntimeTrap::new("function index out of range"))?
                .type_idx
        };
        self.module
            .types
            .get(type_idx as usize)
            .ok_or_else(|| RuntimeTrap::new("function type out of range"))
    }

    fn find_end(&mut self, code: &[u8], opcode_pc: usize) -> Result<usize, RuntimeTrap> {
        let mut depth = 0usize;
        let mut pc = opcode_pc + 1;
        if matches!(code.get(opcode_pc), Some(0x02 | 0x03 | 0x04)) {
            pc += 1;
        }
        while pc < code.len() {
            let op = code[pc];
            if matches!(op, 0x02 | 0x03 | 0x04) {
                depth += 1;
                pc += 2;
                continue;
            }
            if op == 0x0b {
                if depth == 0 {
                    return Ok(pc);
                }
                depth -= 1;
                pc += 1;
                continue;
            }
            pc += instruction_size(code, pc)?;
        }
        Err(RuntimeTrap::new("unterminated block"))
    }

    fn find_else(&mut self, code: &[u8], opcode_pc: usize) -> Result<Option<usize>, RuntimeTrap> {
        let mut depth = 0usize;
        let mut pc = opcode_pc + 2;
        while pc < code.len() {
            let op = code[pc];
            if matches!(op, 0x02 | 0x03 | 0x04) {
                depth += 1;
                pc += 2;
                continue;
            }
            if op == 0x0b {
                if depth == 0 {
                    return Ok(None);
                }
                depth -= 1;
                pc += 1;
                continue;
            }
            if op == 0x05 && depth == 0 {
                return Ok(Some(pc));
            }
            pc += instruction_size(code, pc)?;
        }
        Err(RuntimeTrap::new("unterminated if"))
    }

    fn read_u32(&self, address: usize) -> Result<u32, RuntimeTrap> {
        let end = address
            .checked_add(4)
            .ok_or_else(|| RuntimeTrap::new("memory address overflow"))?;
        if end > self.memory.len() {
            return Err(RuntimeTrap::new("out-of-bounds memory load"));
        }
        let mut bytes = [0u8; 4];
        bytes.copy_from_slice(&self.memory[address..end]);
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_u64(&self, address: usize) -> Result<u64, RuntimeTrap> {
        let end = address
            .checked_add(8)
            .ok_or_else(|| RuntimeTrap::new("memory address overflow"))?;
        if end > self.memory.len() {
            return Err(RuntimeTrap::new("out-of-bounds memory load"));
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&self.memory[address..end]);
        Ok(u64::from_le_bytes(bytes))
    }

    fn write_u32(&mut self, address: usize, value: u32) -> Result<(), RuntimeTrap> {
        let end = address
            .checked_add(4)
            .ok_or_else(|| RuntimeTrap::new("memory address overflow"))?;
        if end > self.memory.len() {
            return Err(RuntimeTrap::new("out-of-bounds memory store"));
        }
        self.memory[address..end].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn write_u64(&mut self, address: usize, value: u64) -> Result<(), RuntimeTrap> {
        let end = address
            .checked_add(8)
            .ok_or_else(|| RuntimeTrap::new("memory address overflow"))?;
        if end > self.memory.len() {
            return Err(RuntimeTrap::new("out-of-bounds memory store"));
        }
        self.memory[address..end].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
}

fn instruction_size(code: &[u8], pc: usize) -> Result<usize, RuntimeTrap> {
    let op = *code
        .get(pc)
        .ok_or_else(|| RuntimeTrap::new("truncated instruction"))?;
    Ok(match op {
        0x02 | 0x03 | 0x04 => 2,
        0x0c | 0x0d | 0x10 | 0x20 | 0x21 | 0x22 | 0x23 | 0x24 => {
            1 + leb_len(code, pc + 1)?
        }
        0x28..=0x3e => {
            let align_len = leb_len(code, pc + 1)?;
            let offset_len = leb_len(code, pc + 1 + align_len)?;
            1 + align_len + offset_len
        }
        0x41 => 1 + sleb_len(code, pc + 1, 5)?,
        0x42 => 1 + sleb_len(code, pc + 1, 10)?,
        0x44 => 9,
        _ => 1,
    })
}

fn leb_len(code: &[u8], mut pc: usize) -> Result<usize, RuntimeTrap> {
    let start = pc;
    loop {
        let byte = *code
            .get(pc)
            .ok_or_else(|| RuntimeTrap::new("truncated LEB128"))?;
        pc += 1;
        if byte & 0x80 == 0 {
            return Ok(pc - start);
        }
        if pc - start > 5 {
            return Err(RuntimeTrap::new("invalid LEB128"));
        }
    }
}

fn sleb_len(code: &[u8], mut pc: usize, max: usize) -> Result<usize, RuntimeTrap> {
    let start = pc;
    loop {
        let byte = *code
            .get(pc)
            .ok_or_else(|| RuntimeTrap::new("truncated LEB128"))?;
        pc += 1;
        if byte & 0x80 == 0 {
            return Ok(pc - start);
        }
        if pc - start > max {
            return Err(RuntimeTrap::new("invalid LEB128"));
        }
    }
}

fn read_u32(code: &[u8], pc: &mut usize) -> Result<u32, RuntimeTrap> {
    let mut result: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = *code
            .get(*pc)
            .ok_or_else(|| RuntimeTrap::new("truncated LEB128"))?;
        *pc += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok(result as u32);
        }
        shift += 7;
        if shift >= 35 {
            return Err(RuntimeTrap::new("invalid LEB128"));
        }
    }
}

fn read_i32(code: &[u8], pc: &mut usize) -> Result<i32, RuntimeTrap> {
    let mut result: i64 = 0;
    let mut shift = 0;
    loop {
        let byte = *code
            .get(*pc)
            .ok_or_else(|| RuntimeTrap::new("truncated LEB128"))?;
        *pc += 1;
        result |= ((byte & 0x7f) as i64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                result |= (!0i64) << shift;
            }
            return Ok(result as i32);
        }
        if shift >= 35 {
            return Err(RuntimeTrap::new("invalid LEB128"));
        }
    }
}

fn read_i64(code: &[u8], pc: &mut usize) -> Result<i64, RuntimeTrap> {
    let mut result: i64 = 0;
    let mut shift = 0;
    loop {
        let byte = *code
            .get(*pc)
            .ok_or_else(|| RuntimeTrap::new("truncated LEB128"))?;
        *pc += 1;
        result |= ((byte & 0x7f) as i64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                result |= (!0i64) << shift;
            }
            return Ok(result);
        }
        if shift >= 70 {
            return Err(RuntimeTrap::new("invalid LEB128"));
        }
    }
}

fn read_f64(code: &[u8], pc: &mut usize) -> Result<f64, RuntimeTrap> {
    let end = pc
        .checked_add(8)
        .ok_or_else(|| RuntimeTrap::new("f64 length overflow"))?;
    if end > code.len() {
        return Err(RuntimeTrap::new("truncated f64"));
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&code[*pc..end]);
    *pc = end;
    Ok(f64::from_bits(u64::from_le_bytes(bytes)))
}

fn pop_i32(frame: &mut Frame) -> Result<i32, RuntimeTrap> {
    frame
        .stack
        .pop()
        .and_then(|v| v.as_i32())
        .ok_or_else(|| RuntimeTrap::new("stack underflow (i32)"))
}

fn pop_u32(frame: &mut Frame) -> Result<u32, RuntimeTrap> {
    match frame.stack.pop() {
        Some(WasmValue::I32(value)) => Ok(value),
        _ => Err(RuntimeTrap::new("stack underflow (i32)")),
    }
}

fn pop_i64(frame: &mut Frame) -> Result<i64, RuntimeTrap> {
    match frame.stack.pop() {
        Some(WasmValue::I64(value)) => Ok(value as i64),
        _ => Err(RuntimeTrap::new("stack underflow (i64)")),
    }
}

fn pop_u64(frame: &mut Frame) -> Result<u64, RuntimeTrap> {
    match frame.stack.pop() {
        Some(WasmValue::I64(value)) => Ok(value),
        _ => Err(RuntimeTrap::new("stack underflow (i64)")),
    }
}

fn pop_f64(frame: &mut Frame) -> Result<f64, RuntimeTrap> {
    match frame.stack.pop() {
        Some(WasmValue::F64(value)) => Ok(value),
        _ => Err(RuntimeTrap::new("stack underflow (f64)")),
    }
}
