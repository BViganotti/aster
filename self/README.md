# Self-hosted frontend subset

`lexer.aster` is a real Aster program, compiled to WebAssembly by the Aster
compiler, that performs a lexical summary of a source file. The host provides
the bytes through two intrinsics:

- `src_len() -> i32`
- `src_byte(index: i32) -> i32`

The bootstrap harness in `crates/aster-self` compiles this program twice to
check deterministic output (the "stage" comparison), then runs the compiled
WASM against generated and example inputs and compares the summary with an
independent Rust reference implementation.

The full compiler is written in Rust. This repository does not claim a
self-hosted compiler fixed point; see `LIMITATIONS.md` for the exact boundary.
