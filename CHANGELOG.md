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
- Hand-written WebAssembly encoder and linear-memory runtime.
- Tree-walking reference interpreter.
- Formatter, package registry, and LSP subset.
- Embedded Playground server with SSE and a browser UI.
- Self-hosted frontend subset and bootstrap harness.
- Conformance, differential, ownership, fuzz, optimizer, and HTTP tests.
