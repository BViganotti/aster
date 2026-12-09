# Aster

Aster is a small, statically typed programming language and a local language
workbench. It is written from scratch in safe Rust with only the standard
library. The compiler pipeline includes a lexer, a recursive-descent parser, a
type checker with algebraic data types and generics, lexical ownership and
borrow checking, a typed SSA intermediate representation, an optimizer, and a
hand-written WebAssembly backend.

The product is a browser Playground served from an embedded HTTP/SSE server on
`127.0.0.1`. It shows source, tokens, types, SSA, optimizer output, generated
WebAssembly, and program output. A tree-walking interpreter is included so the
test suite can compare interpreted results against compiled WebAssembly.

## Status

Aster is a v1 research-quality workbench. The language subset is intentionally
small; see [LIMITATIONS.md](LIMITATIONS.md) for the exact boundaries. Everything
in the repository is original code. There are no external crates, parser
generators, LLVM bindings, or runtime downloads.

## Quick start

```sh
cargo run --release
```

The launcher binds a random port on `127.0.0.1`, opens the Playground in the
default browser, and serves the embedded UI. The API requires a random token
that is part of the launch URL.

Headless compilation is available through the library crates and the
`aster` binary:

```sh
cargo run --release -- compile examples/hello.aster
cargo run --release -- run examples/hello.aster
cargo run --release -- wasm examples/hello.aster -o hello.wasm
```

`run` uses the interpreter; `wasm` emits a binary WebAssembly module that can
be executed by any conforming engine. `compile` prints diagnostics and a
summary.

## Language tour

```rust
struct Point { x: i32, y: i32 }

enum Option<T> { Some(T), None }

fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() -> i32 {
    let p = Point { x: 2, y: 3 };
    let mut total = add(p.x, p.y);
    while total < 20 {
        total = total + 1;
    }
    print(total);
    0
}
```

Features:

- scalar types `i32`, `i64`, `f64`, `bool`, `str`, and unit;
- functions, recursion, structs, enums, and pattern matching;
- generics by monomorphization;
- traits and static method dispatch;
- affine values, moves, shared and mutable borrows with lexical lifetimes;
- `if`, `while`, `match`, and blocks as expressions;
- a small set of intrinsics for output.

## Repository layout

| Path | Purpose |
| --- | --- |
| `crates/aster-lex` | spans, tokens, trivia, bounded lexer |
| `crates/aster-parse` | AST and bounded recursive-descent parser |
| `crates/aster-types` | resolution, type checking, traits, exhaustiveness |
| `crates/aster-own` | moves, borrows, lexical lifetimes |
| `crates/aster-ir` | typed SSA, blocks, phi nodes, dominators, verifier |
| `crates/aster-opt` | folding, DCE, inlining, LICM, copy propagation, monomorphization |
| `crates/aster-wasm` | WebAssembly encoder, runtime, host bindings |
| `crates/aster-eval` | reference tree-walking interpreter |
| `crates/aster-tools` | formatter, local package registry, LSP subset |
| `crates/aster-play` | embedded HTTP/SSE server and Playground assets |
| `crates/aster-self` | self-hosted frontend subset and bootstrap harness |
| `examples/` | sample programs |
| `tests/` | conformance, differential, ownership, fuzz, and Playground tests |
| `fuzz/` | deterministic malformed-input corpus drivers |
| `bench/` | optimizer and runtime benchmarks |
| `docs/` | language and compiler documentation |

## Testing

```sh
cargo test
cargo test --release
```

The suite includes parser and type conformance cases, ownership accept/reject
cases, IR verifier invariants, differential execution between the interpreter
and compiled WebAssembly, optimizer checks, malformed-input fuzzing, formatter
and package tests, and HTTP endpoint tests.

## Guarantees and non-goals

- No external crates and no network access at runtime.
- Hard limits on source size, token count, nesting, and diagnostics.
- No panics on malformed input.
- No native code generation, macros, async, threads, or full Rust-style NLL.
- No AI features, code completion, or telemetry.

## License

MIT. See [LICENSE](LICENSE).
