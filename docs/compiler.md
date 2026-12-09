# Compiler architecture

Aster is a Cargo workspace with no external crates. The pipeline is:

```text
source
  -> aster-lex        spans, trivia, tokens
  -> aster-parse      bounded recursive-descent parser, AST
  -> aster-types      resolution, type checking, monomorphization, traits
  -> aster-own        moves, borrows, lexical last-use loans
  -> aster-ir         typed SSA, blocks, phi nodes, dominators, verifier
  -> aster-opt        folding, DCE, inlining, copy propagation, LICM
  -> aster-wasm       encoder, SSA lowering, host ABI, runtime
  -> aster-eval       reference interpreter (differential oracle)
```

`aster-play` owns the shared `pipeline` used by the launcher and headless CLI.
`aster-tools` provides the formatter, local registry, and LSP subset.
`aster-self` compiles and runs the self-hosted lexical summary.

## Determinism

Declaration maps are sorted (`BTreeMap`), function instances are keyed by
mangled concrete keys, string data is interned, and optimizer passes are
deterministic. Compiling the same source twice produces byte-identical
WebAssembly; the bootstrap harness checks this property.

## Errors and limits

Each stage returns the first diagnostic with a byte span. The Playground renders
the source line and caret. Type and ownership diagnostics are actionable:
unknown names, arity/type mismatches, non-exhaustive matches, moves, and borrow
conflicts all name the offending value.

The parser tracks nesting depth; the lexer tracks source/token/trivia sizes.
The type checker bounds recursive type instantiation and trait-bound depth.
The runtime bounds instructions, call depth, output bytes, and memory pages.

## SSA and optimizer

Local variables are stack slots (allocas) so assignments and borrows have stable
addresses. Expression temporaries are SSA values. Control-flow joins receive
phi nodes for expression results. The verifier runs after construction and after
each optimizer pass. See [ir.md](ir.md).

## WebAssembly

The backend emits a binary module with an internal linear memory, a bump
allocator, host print imports, and a dispatcher loop over basic blocks. The
in-repo runtime executes the emitted subset for differential tests. See
[wasm.md](wasm.md).
