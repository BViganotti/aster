# Limitations

Aster prioritizes soundness and bounded behavior over feature breadth. The
following boundaries are deliberate and are enforced by the compiler or the
runtime.

## Self-hosting

There is no full self-hosted compiler and no Aster-in-Aster fixed point. The
repository contains a real self-hosted **lexical summary** (`self/lexer.aster`)
compiled to WebAssembly and checked against an independent Rust reference. The
harness also requires byte-identical WASM from two compilations, but the Rust
compiler cannot compile itself. Type checking, ownership, IR, optimization, and
code generation remain Rust implementations.

## Ownership and borrows

- Borrow checking is lexical with last-use holder release, not full Rust NLL.
  Loans are not split across match arms or struct fields.
- Borrowing one field conservatively borrows the whole root variable.
- References cannot be stored in struct or enum fields.
- Moving out of a dereference is rejected.
- Non-`Copy` pattern bindings behind a reference pattern are rejected.
- Direct shared reborrowing of a mutable reference (`&*r`) is rejected; mutable
  reborrowing is supported. Automatic shared method receivers on `&mut` values
  are supported.
- There are no explicit lifetimes or lifetime parameters.

## Types and language

- No trait objects, dynamic dispatch, associated types, or generic traits in
  impls. Trait dispatch is static.
- No macros, modules, visibility, `use`, closures, arrays, slices, tuples
  (other than unit), or first-class functions.
- `str` is a printable literal value; there is no concatenation, indexing, or
  heap string library.
- No `async`, threads, or concurrency.
- Exhaustiveness is recursive for single-field variants, but conservative for
  multi-field product coverage; a wildcard arm may be required.
- Generic function bodies are checked per concrete instantiation. An unused
  generic function is not type checked until instantiated.
- Empty or library-only sources compile to modules without a `main`; running
  them reports that `main` is missing.

## Runtime

- There is no deallocation; programs are bounded by a 4 MiB WASM heap cap.
- Integer arithmetic wraps; division traps on zero and `MIN / -1`.
- Float-to-integer casts trap outside the representable range, matching WASM.
- Output, instruction counts, call depth, and memory are capped.
- The in-repo WASM runtime is a test oracle for the emitted subset, not a
  general-purpose WebAssembly engine.
- Browser float formatting follows JavaScript's `Number#toString`, which can
  differ from Rust formatting for some extreme values. Differential tests use
  the Rust runtime and avoid those values.

## Tooling

- The formatter is AST-based and does not preserve comments or original blank
  lines.
- The LSP implementation is a library subset (diagnostics, hover, definition,
  rename), not a JSON-RPC daemon. Rename is spelling-based within a file.
- The package format is a local-path subset with no registry network access,
  semantic-version solver, or checksum verification.
- Playwright is not a repository dependency. An optional Playwright script
  (`tests/playground.cjs`) was run against the local Chrome binary to verify the
  edit/compile/SSA/run flow; the default cargo suite also includes a headless
  Chrome smoke test that is skipped when Chrome is absent.

## Testing and coverage

- The 10,000-program differential suite runs compiled WASM in the in-repo
  runtime, not in a browser. The browser test covers a smaller end-to-end case.
- Coverage is reported as suites and case counts rather than an instrumented
  line percentage; `cargo-llvm-cov`/`tarpaulin` are external tools and are not
  used.
- The benchmark suite is a set of microbenchmarks designed to exercise
  constant folding, dead pure expression elimination, inlining, and LICM. The
  speedup is measured in executed WASM instructions, not wall-clock time.

## Build and process

- No CI/CD workflows are included by design.
- No external crates, vendored code, network assets, or downloaded fonts.
- Very deep left-associated expression chains can require a larger thread stack
  than the 2 MiB default in some debug test harnesses. Parser/token/source limits
  bound the worst case, and the Playground compiler runs on an 8 MiB handler
  stack.
