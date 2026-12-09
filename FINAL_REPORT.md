# Final report

## Summary

Aster is a complete local language workbench: a statically typed language with
ADTs, pattern matching, generics, static traits, lexical ownership and borrow
checking, typed SSA with phi nodes, an optimizing compiler, a hand-written
WebAssembly backend, a tree-walking differential interpreter, tooling, and an
embedded browser Playground. The workspace has no external crates and builds with
Rust stable.

## Size

| Area | Rust LOC |
| --- | ---: |
| `aster-types` (resolution, checking, generics, traits, exhaustiveness) | 4,419 |
| `aster-wasm` (encoder, backend, host, runtime) | 2,600 |
| `aster-ir` (SSA, lowering, dominators, verifier) | 2,059 |
| `aster-parse` (AST and parser) | 1,862 |
| `aster-tools` (formatter, LSP, registry) | 1,460 |
| `aster-own` (moves, loans, lifetimes) | 1,255 |
| `aster-lex` (spans, tokens, lexer) | 1,043 |
| `aster-play` (pipeline, HTTP/SSE, assets) | 979 |
| `aster-eval` (reference interpreter) | 977 |
| `aster-opt` (fold, DCE, inline, LICM, copy) | 957 |
| `aster-self` (bootstrap harness) | 247 |
| CLI (`src`) | 234 |
| **Rust source total** | **18,092** |
| Integration tests | 1,584 |
| **All Rust files** | **19,676** |

HTML/CSS/JS assets, documentation, benchmark programs, and fuzz corpus add
roughly 2,000 more lines outside the Rust count.

## Commits

- 100+ commits at the time of this report, every one building on the tree.
- Public repository: <https://github.com/BViganotti/aster> (branch `main`).
- No CI/CD workflows; no `.github/` directory.
- Planning files (`PLAN.md`, `REQUIREMENTS.md`, `AGENT_PROMPT.md`) are kept local
  by `.gitignore` and are not part of the public project.

## Test surface

`cargo test` and `cargo test --release` pass. There are 149 test functions
across the workspace, plus generated cases inside them:

| Suite | Cases / result |
| --- | --- |
| Conformance matrix | 446 cases: 280 runtime/differential, 166 parse/type/ownership errors with span/stage checks |
| Ownership | 100 known-valid accepted, 100 known-invalid rejected with spans |
| Differential | 10,000 randomized programs; interpreter and WASM agree; every fifth optimized |
| Fuzzing | 1,005 malformed/oversized inputs; no panics, bounded reports |
| IR invariants | Every optimizer pass re-verified; dominance/type checks |
| Optimizer benchmarks | 20 programs; geometric mean **3.27x** instruction speedup; outputs equal |
| Self-hosted lexer | 14/14 bootstrap cases, deterministic WASM |
| Tools | Formatter idempotence, LSP hover/definition/rename, registry resolution |
| Playground | HTTP compile/format/interpret/SSE and headless Chrome compile+run |
| Limits | 1 MiB source, token, depth, identifier/string, and item bounds |

The differential suite runs both unoptimized and optimized modules. Benchmark
results are executed WASM instruction counts, not wall-clock claims.

## Browser demo

`tests/browser_smoke.rs` starts the embedded server, opens the page with Chrome
headless, compiles the default example, instantiates the generated WASM with the
host imports, runs `main`, and verifies the DOM markers for output (`7`) and
return value (`0`). The server uses a random token, binds only `127.0.0.1`, and
compiles assets into the binary.

`tests/playground.cjs` is an optional Playwright test (Playwright is not a
repository dependency). It was run against the local Chrome binary with
`playwright-core` in a scratch directory: it edited the editor, compiled,
verified that the SSA tab contains a phi node, ran the WASM module, and observed
`42` output with return value `3`. The checked-in cargo suite also includes a
headless Chrome smoke test that skips when Chrome is absent. See
[LIMITATIONS.md](LIMITATIONS.md) for the dependency policy.

## Self-hosting

The self-hosted subset is real but intentionally narrow: `self/lexer.aster`
counts identifier/number/whitespace/punctuation runs using host-supplied source
bytes (`src_len`, `src_byte`). The harness compiles it to WASM, checks byte
determinism across two compilations, and compares its output with an independent
Rust reference on generated and example inputs. Full stage-1/stage-2 compiler
self-hosting is not claimed and is listed as a gap.

## Build quality

- `cargo build --release`: clean, zero warnings.
- `cargo tree`: only the workspace crates.
- No LLVM, Cranelift, parser generator, external compiler, or runtime crate.
- No network access at runtime; no CDN, external fonts, or fetched assets.
- Parser, type checker, ownership checker, IR, optimizer, WASM encoder, JSON
  writer, HTTP server, SSE, and UI are original code.

## Known gaps and follow-ups

- Full NLL (field-level, arm-sensitive loan splitting) and explicit lifetimes.
- Full self-hosted compiler fixed point.
- Trait objects, associated types, and generic traits in impls.
- String heap operations, arrays/slices, closures, modules, async.
- A lossless comment-preserving formatter and a JSON-RPC LSP daemon.
- Network package registry and semantic-version resolution.
- Instrumented line coverage (no external coverage tool is used).
- Playwright-driven browser test in environments where Playwright is available.

The complete boundary list is in [LIMITATIONS.md](LIMITATIONS.md).
