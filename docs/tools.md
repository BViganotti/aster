# Tools

## Formatter

`aster format file.aster [--check]` or `aster_tools::format_source` prints a
canonical AST. It is idempotent and round-trippable, but does not preserve
comments or original blank lines in v1. The lexer retains trivia so a lossless
formatter can be added later.

## LSP subset

`aster_tools::lsp` exposes:

- diagnostics (parse, type, ownership) with ranges;
- hover for items, variants, methods, parameters, and `let` bindings;
- go-to-definition for names in the same function or translation unit;
- rename for all identifier tokens with the same spelling, with keyword and
  identifier validation.

It is a library subset, not a JSON-RPC daemon. It is suitable for editor
integration and is exercised by unit and integration tests.

## Package manifest and registry

The manifest is a small line-oriented format:

```text
name = "app"
version = "0.1.0"
[dependencies]
util = "../util"
```

Dependencies are local paths. Resolution is deterministic, rejects cycles and
name mismatches, and emits a lock text. A `LocalRegistry` stores
`name<TAB>version<TAB>path` in an index under a caller-provided directory.

There is no network fetch and no semantic-version solver; this is a deliberate
local-first package subset.
