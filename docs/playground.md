# Playground

Run the launcher with no arguments:

```sh
cargo run --release
```

It binds `127.0.0.1` on a random port, creates a random token, opens the default
browser, and serves the embedded UI. The terminal is never used for interaction.
Pass `play --no-open` to print the URL without opening a browser.

## Authentication

Every API request requires the token from the launch URL, either as the `token`
query parameter or the `x-aster-token` header. The page itself is only served
with a valid token. CSS, JS, and the favicon are static assets and contain no
private data.

## UI

- source editor with Tab insertion and Cmd/Ctrl+Enter compile-and-run;
- examples covering functions, loops, structs, enums, generics, traits, and
  borrows;
- tabs for output, diagnostics, tokens, types, SSA, optimized SSA, pass
  statistics, and a WASM byte preview;
- diagnostics with span rendering;
- in-browser WebAssembly execution with host print imports;
- SSE connection status and compile events.

The UI is original HTML/CSS/JS compiled into the binary with `include_str!`; it
loads no fonts, scripts, or assets from the network.

## Endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/` | Playground shell |
| GET | `/style.css`, `/app.js`, `/favicon.svg` | embedded assets |
| GET | `/health` | liveness |
| GET | `/events` | SSE: `ready` and `compile` events |
| POST | `/api/compile?optimize=1` | source body; JSON report with diagnostics, types, SSA, passes, base64 WASM |
| POST | `/api/format` | source body; canonical formatted text |
| POST | `/api/interpret` | source body; JSON output and return value |

## Browser test

`tests/browser_smoke.rs` starts the server, opens the page in headless Chrome,
compiles and runs the default example, and checks DOM markers containing the
output and return value. When Chrome is not installed the test skips. A
Playwright harness would use the same URL and visible controls; Playwright is not
a build dependency of this repository.
