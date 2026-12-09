# Contributing

Aster is a small, self-contained compiler project. Contributions should keep
the workspace dependency-free and the test suite green.

## Ground rules

- Rust stable, standard library only. Do not add crates, vendored code, or
  downloaded assets.
- No parser generators, LLVM/Cranelift bindings, external compilers, or external
  runtimes.
- Keep the build warning-free: `cargo build --release`.
- Keep the pipeline deterministic and bounded. New parser/checker recursion
  needs a hard limit.
- Run `cargo test` and `cargo test --release` before sending changes.
- Add tests for every diagnostic, optimizer pass, and backend instruction.
- Do not weaken verification or ownership checks to make a test pass.

## Layout

See `docs/compiler.md` for the crate pipeline and `docs/testing.md` for the test
matrix. Examples live in `examples/`, microbenchmarks in `bench/`, deterministic
malformed inputs in `fuzz/`, and design limits in `LIMITATIONS.md`.

## Style

Prefer explicit, readable Rust over cleverness. Diagnostics should name the
offending value and carry a span. Optimizer passes must be verified after they
run. The browser UI must remain original, local-only, and free of external
requests.
