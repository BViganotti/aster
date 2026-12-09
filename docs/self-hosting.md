# Self-hosting status

Aster has a real self-hosted **frontend subset**:

- `self/lexer.aster` is written in Aster;
- the Rust compiler compiles it to WebAssembly;
- a host supplies source bytes through `src_len` and `src_byte`;
- the compiled program produces a lexical summary (identifier runs, number runs,
  whitespace bytes, punctuation bytes);
- `crates/aster-self` compares that output with an independent Rust reference
  implementation on generated and checked-in inputs.

The harness compiles the lexer twice and requires byte-identical WASM. This is a
determinism/fixed-point check for the generated artifact, not a self-hosted
compiler fixed point.

## Boundary

The full compiler frontend is written in Rust, not Aster. There is no stage-1 /
stage-2 compiler written in Aster, no Aster implementation of the type checker,
borrow checker, IR, optimizer, or backend, and no claim that the Rust compiler
can compile itself. Full self-hosting is out of scope for this release and is
listed in `LIMITATIONS.md`.

The subset was chosen because it exercises the backend, host file I/O, loops,
conditionals, short-circuit expressions, and the WASM runtime without requiring
strings, arrays, or a standard library in the self-hosted program.
