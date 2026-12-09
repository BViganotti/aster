# Typed SSA IR

A module contains functions. A function contains:

- typed SSA values (`ValueId -> Ty`);
- basic blocks with instructions and exactly one terminator;
- an entry block and a parameter list.

```text
fn main @main() -> i32
  bb0:
    v0: i32 = const i32 1
    v1: i32 = const i32 2
    v2: i32 = + v0, v1
    return v2
```

## Instructions

`Const*`, `Bin`, `Un`, `Cast`, `Call`, `Alloc`, `AddrOffset`, `Load`, `Store`,
`EnumTag`, `SetTag`, `Copy`, and `Phi`. Aggregates are pointers to heap blocks;
stack slots are eight-byte cells. `Deref` is lowered to `Load`; field access
becomes `AddrOffset` plus `Load`.

## Phi nodes

Join blocks have phi instructions for value-producing `if`/`match` and for
short-circuit `&&`/`||`. Each incoming edge names a predecessor block and a
value defined in or dominating that predecessor. The verifier checks that every
reachable predecessor appears exactly once and that types match.

## Dominators

`dom.rs` computes reachability, reverse postorder, dominator sets, immediate
dominators, children, and natural loops (back edges plus reverse reachability).
LICM uses the natural-loop preheader.

## Verifier

The verifier checks:

- unique value definitions and valid parameter values;
- uses are defined before use, or dominated by their definition;
- phi incoming sets match predecessors and dominance;
- terminator targets and types;
- arithmetic, comparison, cast, allocation, load/store, tag, call, and phi
  types;
- call argument arity/types and result types against the callee signature;
- return types.

Every optimizer pass fails the pipeline if verification fails after it runs.
