# WebAssembly backend and ABI

The backend writes a WebAssembly 1.0 binary by hand: type, import, function,
memory, global, export, code, and data sections with LEB128 integers. No
external encoder is used.

## Representation

| Aster type | WASM representation |
| --- | --- |
| `i32`, `bool` | `i32` (0/1 for bool) |
| `i64` | `i64` |
| `f64` | `f64` |
| `str` | `i32` pointer to `u32 length` + UTF-8 bytes |
| struct/enum | `i32` pointer to a heap block |
| reference | `i32` pointer to an eight-byte cell |
| `()` | no result on function boundaries; `i32` 0 internally |

Struct fields and enum payloads occupy eight-byte slots. An enum stores a tag at
offset 0 and payload fields at `8 * (1 + index)`. There is no deallocation in
v1.

## Memory

- 64 pages (4 MiB) are reserved; allocation beyond 4 MiB traps.
- String data starts at offset 1024.
- A mutable global holds the bump pointer.
- The generated `alloc(size)` checks the hard limit and returns the old pointer.
- Loads and stores bounds-check in the reference runtime; the browser engine
  traps on out-of-bounds access.

## Control flow

Each function has a dispatcher loop and a `pc` local. Every basic block compiles
to `if pc == i { ... }`. Jumps set `pc`, copy phi values to their result locals,
and branch back to the dispatcher. `if`/`else` are used for conditional edges.
This keeps arbitrary CFGs valid without a relooper.

## Imports and exports

Host imports:

```text
env.print_i32(i32)   env.print_i64(i64)   env.print_f64(f64)
env.print_bool(i32)  env.print_str(i32)   env.print_unit()
env.src_len() -> i32 env.src_byte(i32) -> i32
```

The module exports `main` (when present) and `memory`. User functions are
internal and called by index.

## Runtime subset

`aster-wasm::runtime` parses and executes the emitted instruction subset,
including structured control flow, calls, locals/globals, memory operations,
casts, and host imports. It is the differential oracle for compiled output.
Float remainder is emitted as `a - trunc(a / b) * b` because WASM has no
`f64.rem`. The runtime implements the same sequence.

## Validation

The browser smoke test loads produced modules with `WebAssembly.instantiate` in
headless Chrome. The in-repo runtime independently parses the binary, so malformed
encoding is caught without relying on an external test oracle.
