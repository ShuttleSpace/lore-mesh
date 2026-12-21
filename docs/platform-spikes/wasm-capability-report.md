# Web / WASM Capability Report (V0.1 Spike)

Status: BLOCKED for local VCS WASM; browser client smoke PARTIAL (Chromium PASS, Safari/WebKit NEEDS_USER_INPUT, Firefox not installed).

| Capability | Result | Evidence / Blocker |
|---|---|---|
| TypeScript SDK ESM import in headless Chromium | PASS | `BROWSER_SMOKE PASS`: ESM import, EventEnvelope validator, CapabilityHandle, WebCrypto SHA-256, injected-fetch client health |
| Browser WebCrypto and JSON Schema validators | PASS | `bindings/typescript/tests/runtime_browser.mjs` |
| Browser SSE/server conformance | NEEDS_USER_INPUT / NOT_VERIFIED | Lo Server does not send CORS headers; cross-origin browser fetch/SSE cannot be verified without a configured same-origin proxy or server CORS policy |
| Browser local VCS via WASM | BLOCKED | `lo-ffi` wasm32-unknown-unknown build fails in bundled SQLite C compile: `sqlite3.c: fatal error: 'stdio.h' file not found` (missing wasm C sysroot/headers) |
| OPFS / IndexedDB persistence | DEFERRED | Depends on WASM local runtime and persistence adapter spike |
| WebKit/Safari automated runtime test | NEEDS_USER_INPUT | Safari 27.0 + safaridriver exists, but WebDriver session refused: "You must enable 'Allow remote automation' in the Developer section of Safari Settings" |
| Firefox runtime test | BLOCKED | Firefox not installed on this machine |

Plan to close:
1. Provide a wasm-capable C toolchain/sysroot (WASI SDK or emscripten) and build SQLite-free or WASI-compatible local store boundary before claiming WASM VCS.
2. Enable Safari Develop > Allow Remote Automation and rerun the browser smoke through WebDriver.
3. Install Firefox or add a Playwright Firefox runner, then repeat the same smoke.
4. Add a same-origin test proxy (or explicit CORS configuration) for browser SSE/auth conformance.

Until closed, browser local VCS/WASM is Experimental/DEFERRED; only the TypeScript HTTP client in Chromium smoke is verified.
