# Design notes and tradeoffs

## Soundness over surface area

- Every parser and type-checker recursion has a hard depth or item bound.
- The IR verifier runs after every optimizer pass.
- WebAssembly allocation has a hard memory cap and the runtime has instruction,
  call-depth, and output caps.
- Fuzzing and differential execution are part of the default test suite.

## Conservative choices

- References cannot be stored in aggregates. This avoids aggregate lifetime
  inference and keeps loans rooted at locals.
- Exhaustiveness is recursive for single-field variants (for example nested
  `Option`) but conservative for multi-field product coverage. A wildcard arm is
  the escape hatch.
- Trait dispatch is static and impls are matched structurally. There are no trait
  objects.
- Borrows of one field conservatively borrow the root variable.
- The borrow checker is lexical with last-use holder release, not full NLL. It
  does not split loans across match arms or fields.
- Strings are static/printed values; there is no concatenation or indexing in
  v1.
- There is no deallocation. Programs are bounded by the WASM memory cap.
- Integers wrap; division traps. Floats use IEEE-754 and Rust/JS formatting.

## Monomorphization

The type checker instantiates generic functions and types on demand, inferring
type arguments with unification. This is why `aster-opt::mono` reports instances
rather than rewriting the AST; instantiation already happened before IR.

## Inlining

Only single-block callees without self-recursion are inlined. Every inlined call
still passes through IR verification, including call signature checks. The
optimizer is not allowed to trade correctness for benchmark numbers.

## No external oracle

The reference interpreter and the in-repo WASM runtime are independent execution
paths over the same program. Differential tests never ask an external compiler
or runtime for expected results.
