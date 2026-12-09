# The Aster language

Aster is a small, statically typed, expression-oriented language. The compiler
is strict: programs must type check and pass ownership checking before they are
lowered to SSA or WebAssembly.

## Items

```rust
fn name<T: Trait>(param: T) -> i32 { ... }
struct Name<T> { field: T }
enum Name<T> { Unit, Tuple(T), Named { value: T } }
trait Name { fn method(self) -> i32; }
impl Trait for Type { fn method(self) -> i32 { ... } }
impl Type { fn inherent(self) -> i32 { ... } }
```

Functions and impl methods require bodies. Trait methods are signatures ending
in `;`. There are no modules, visibility modifiers, macros, or `use`
declarations in v1.

## Types

- `i32`, `i64`, `f64`, `bool`, `str`, and `()`;
- structs and enums, including generic instantiations;
- shared and mutable references: `&T`, `&mut T`.

`i32`, `i64`, `f64`, `bool`, `str`, `()`, and shared references are `Copy`.
Structs, enums, and mutable references are affine: they move.

References may not be stored in struct or enum fields. This keeps lifetimes
lexical and avoids aggregate lifetime tracking.

## Expressions and statements

```rust
let x: i32 = 1;
let mut y = x + 2;
y = y * 3;
if y > 4 { print(y); } else { print(0); }
while y < 20 { y = y + 1; }
match maybe { Some(v) => v, None => 0 }
```

`if`, `match`, blocks, and `while` are expressions. `if` and `match` may produce
values; `while` has type `()`. `break` and `continue` are supported inside
loops. Integer literals default to `i32`; use `i64`/`i32` suffixes or a cast.

Numeric operators use wrapping `i32`/`i64` addition, subtraction, and
multiplication. Integer division and remainder trap on zero; division also traps
on `MIN / -1`. Float remainder is lowered without a host call. Comparisons
produce `bool`; `&&` and `||` short-circuit.

When a block-like expression (an `if`, `while`, `match`, or bare block) is
followed by another expression in the same block, terminate it with `;` to avoid
the parser treating the following operator as a binary operator.

## Generics and traits

Generic functions, structs, and enums are monomorphized. Type arguments are
inferred from call or constructor arguments, or supplied with turbofish syntax
(`identity::<i32>(1)`). A type parameter that cannot be inferred is an error.

Trait dispatch is static. `impl Trait for Type` registers methods for a concrete
type; method calls resolve to the impl at compile time. Trait bounds on generic
parameters are checked at instantiation. There are no trait objects or dynamic
vtables. Impl and method generic parameters must have distinct names.

## Ownership and borrows

- Moving a non-`Copy` value invalidates the source.
- `&place` creates a shared loan; `&mut place` creates an exclusive loan.
- Shared loans may overlap and allow reads of the owner.
- Mutable loans are exclusive and conflict with every other access.
- A loan is held by reference values until their last use, or until the end of
  the statement for temporary borrows.
- Moving or mutating an owner while a conflicting loan is live is an error.
- Borrows of locals cannot escape the function or the block owning the local.
- A reference parameter may be returned; a reference to a value parameter may
  not.
- Moving out of a dereference is rejected; non-`Copy` pattern bindings behind a
  reference pattern are rejected.

The checker is intentionally conservative around aggregates: borrowing one
field treats the whole variable as borrowed.

## Intrinsics

| Intrinsic | Type | Meaning |
| --- | --- | --- |
| `print(x)` | printable scalar/`str`/`()` -> `()` | host output line |
| `src_len()` | `() -> i32` | host source length (self-host harness) |
| `src_byte(i)` | `i32 -> i32` | host source byte (self-host harness) |

The Playground supplies `src_len`/`src_byte` from the editor buffer. The CLI
and default runtime host return `0`/`-1` unless a custom host provides bytes.

## Limits

The front end enforces a 1 MiB source limit, a 200,000 token limit, 128 levels
of parser nesting, bounded item/parameter/field/statement counts, 255-byte
identifiers, and 64 KiB string/comment limits. Every limit produces a
diagnostic, never a panic.
