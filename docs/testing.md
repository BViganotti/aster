# Testing

Aster does not use an external test oracle. Correctness is checked with internal
invariants, a tree-walking interpreter, compiled WebAssembly, and an in-repo
WASM runtime.

## Suites

| Suite | Location | What it proves |
| --- | --- | --- |
| Unit tests | each crate | lexer, parser, types, ownership, IR, optimizer, WASM runtime, server |
| Conformance | `tests/conformance.rs` | 300+ parse/type/ownership/runtime cases; error stages and spans |
| Ownership | `tests/ownership.rs` | 100 valid and 100 invalid programs with spans |
| Differential | `tests/differential.rs` | 10,000 randomized programs agree between interpreter and WASM |
| Limits | `tests/limits.rs` | source/token/depth/identifier limits fail cleanly |
| Fuzz | `tests/fuzz.rs` | 1,000 malformed inputs never panic and stay bounded |
| Optimizer | `tests/ir_passes.rs` | every pass preserves verification and dominance |
| Benchmarks | `tests/bench.rs` | 20 programs, geometric-mean instruction speedup |
| Browser | `tests/browser_smoke.rs` | headless Chrome compile/SSA/WASM run |
| Self-host | `tests/self_host.rs` | self-hosted lexical summary matches Rust reference |
| Tools | `tests/tools.rs` | formatter, LSP subset, registry |

## Interpreter/WASM differential

The interpreter operates on the typed AST with reference cells; the WASM runtime
executes the binary module. Both use the same print formatting, wrapping integer
semantics, and traps. Randomized programs cover arithmetic, control flow, calls,
loops, and short-circuit expressions. Every fifth program is optimized before
compilation, so optimizer miscompiles surface in the same suite.

## Benchmarks

The harness compiles each benchmark twice, executes both modules, checks equal
outputs, and compares executed instruction counts. The dispatcher overhead is
included, making the reported geometric mean conservative. No wall-clock
speedup is claimed.

## Running

```sh
cargo test
cargo test --release
cargo test --test differential
cargo test --test bench -- --nocapture
```
