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
summary. `aster bootstrap` runs the self-hosted lexical-summary harness. The
default command starts the Playground, which is the product.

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
- output and host source-byte intrinsics (`print`, `src_len`, `src_byte`);
- a self-hosted lexical-summary subset compiled to WebAssembly.

See [docs/](docs/README.md) for the language reference, compiler internals, IR,
WASM ABI, Playground, tools, testing, and the exact self-hosting boundary.

## Repository layout

| Path | Purpose |
| --- | --- |
| `crates/aster-lex` | spans, tokens, trivia, bounded lexer |
| `crates/aster-parse` | AST and bounded recursive-descent parser |
| `crates/aster-types` | resolution, type checking, traits, exhaustiveness |
| `crates/aster-own` | moves, borrows, lexical lifetimes |
| `crates/aster-ir` | typed SSA, blocks, phi nodes, dominators, verifier |
| `crates/aster-opt` | folding, DCE, inlining, LICM, copy propagation, instance report |
| `crates/aster-wasm` | WebAssembly encoder, runtime, host bindings |
| `crates/aster-eval` | reference tree-walking interpreter |
| `crates/aster-tools` | formatter, local package registry, LSP subset |
| `crates/aster-play` | embedded HTTP/SSE server and Playground assets |
| `crates/aster-self` | self-hosted lexer subset and bootstrap harness |
| `self/` | Aster source for the self-hosted lexical summary |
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

The suite includes a 300-case conformance matrix, 100 valid and 100 invalid
ownership programs, 10,000 randomized interpreter/WASM differential programs,
1,000 malformed inputs, IR verifier invariants after every pass, 20 benchmark
programs, formatter/LSP/package tests, Playground HTTP/SSE tests, a headless
browser smoke test, and the self-hosted lexer bootstrap. The benchmark suite
measures a geometric-mean instruction speedup of 3.27x over unoptimized
WebAssembly; the full report is in [FINAL_REPORT.md](FINAL_REPORT.md).

## Guarantees and non-goals

- No external crates and no network access at runtime.
- Hard limits on source size, token count, nesting, and diagnostics.
- No panics on malformed input within the enforced limits.
- No native code generation, macros, async, threads, or full Rust-style NLL.
- Not a full self-hosted compiler; the exact subset is documented in
  [LIMITATIONS.md](LIMITATIONS.md).
- No AI features, code completion, or telemetry.

## License

MIT. See [LICENSE](LICENSE).
