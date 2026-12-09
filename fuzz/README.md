# Fuzzing

Aster uses a deterministic, in-repo fuzzer rather than an external fuzzing
crate. `tests/fuzz.rs` mutates valid programs and appends adversarial inputs
(unbalanced delimiters, huge identifiers/numbers, unterminated comments and
strings, excessive nesting). Every case must return a bounded report without
panicking.

Run it with:

```sh
cargo test --test fuzz
```

The corpus files here are kept as readable examples and can be added to the
deterministic mutation seeds. No network, external fuzzer, or corpus download is
used.
