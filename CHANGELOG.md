# Changelog

All notable changes to Aster are documented here. The format is loosely based
on Keep a Changelog. Versions follow semantic versioning while the project is
in the 0.x series.

## [0.1.0] - 2026-12-09

### Added

- Cargo workspace scaffold with no external dependencies.
- Bounded lexer with spans, trivia, keywords, and numeric/string literals.
- Recursive-descent parser and AST.
- Type checker with structs, enums, pattern matching, generics, and traits.
- Lexical ownership and borrow checker.
- Typed SSA IR, dominator analysis, and verifier.
- Optimizer: constant folding, dead-code elimination, inlining, LICM, and copy
  propagation.
- Hand-written WebAssembly encoder, linear-memory runtime, and host bindings.
- Tree-walking reference interpreter used as a differential oracle.
- Formatter, local package registry, and LSP diagnostics/hover/definition/rename.
- Embedded Playground HTTP/SSE server with token auth and original browser UI.
- Self-hosted lexical-summary subset with a real bootstrap harness.
- 300-case conformance matrix, 100+100 ownership suite, 10,000 differential
  programs, 1,000 malformed inputs, browser smoke test, and 20 benchmarks.
- Optimizer pipeline verified after every pass, with a 3.27x geometric-mean
  instruction speedup on the included microbenchmarks.
