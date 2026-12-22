# Web / WASM Capability Report (V0.1 Spike)

Status: Experimental local VCS WASM PASS in headless Chromium (Lo-free adapter); browser client smoke PARTIAL (Safari/WebKit NEEDS_USER_INPUT, Firefox not installed).

| Capability | Result | Evidence / Blocker |
|---|---|---|
| TypeScript SDK ESM import in headless Chromium | PASS | `BROWSER_SMOKE PASS`: ESM import, EventEnvelope validator, CapabilityHandle, WebCrypto SHA-256, injected-fetch client health |
| Browser WebCrypto and JSON Schema validators | PASS | `bindings/typescript/tests/runtime_browser.mjs` |
| Browser SSE/server conformance | NEEDS_USER_INPUT / NOT_VERIFIED | Lo Server does not send CORS headers; cross-origin browser fetch/SSE cannot be verified without a configured same-origin proxy or server CORS policy |
| Rust/WASM async host bridge | PASS (Experimental) | wasm-bindgen `host_call` calls the JS host bridge asynchronously; headless Chromium verifies open/write/fsync/size/read/close through OPFS bridge. |
| Browser local VCS via WASM | PASS (Experimental, Lo-free) | `crates/lo-wasm` + `bindings/web`: WASM local VCS with OPFS/IndexedDB, Worker, persistence, path validation and LMWB1 bundle roundtrip; `BROWSER_LOCAL_VCS PASS` in headless Chromium. Not Lore-compatible and not a Lore client. |
| OPFS / IndexedDB persistence | PASS (Chromium) | Browser E2E covers write/reopen, Worker access, bundle export/import, corrupted-bundle rejection and path traversal rejection. Quota/eviction stress not verified. |
| WebKit/Safari automated runtime test | NEEDS_USER_INPUT | Safari 27.0 + safaridriver exists, but WebDriver session refused: "You must enable 'Allow remote automation' in the Developer section of Safari Settings" |
| Firefox runtime test | BLOCKED | Firefox not installed on this machine |

Remaining work:
1. Keep this adapter Experimental until it is either ported to the Lore/domain API and Lore data format or explicitly approved as a separate browser runtime; document that it is not a Lore client.
2. Enable Safari Develop > Allow Remote Automation and rerun browser smoke through WebDriver.
3. Install Firefox or add a Playwright Firefox runner, then repeat the same smoke.
4. Add a same-origin test proxy (or explicit CORS configuration) for browser SSE/auth conformance.
5. Add quota/eviction and large-repository stress tests before any Stable promotion.

Current state: browser local VCS/WASM is Experimental; the TypeScript HTTP client and local VCS browser E2E are verified in Chromium only.
