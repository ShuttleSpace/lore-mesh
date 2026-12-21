# Platform Capability Matrix

| Platform | Capability | Status | Notes |
|---|---|---|---|
| HarmonyOS | Rust cross-compile + ABI symbols | VERIFIED_BUILD_ONLY | `liblo_ffi.so` aarch64 OHOS |
| HarmonyOS | HAP build / device E2E | NEEDS_USER_INPUT | no hdc target/emulator connected |
| Browser (Chromium) | TS SDK ESM / schema / crypto / fetch | VERIFIED_SMOKE | headless Chrome smoke passes |
| Browser (WebKit/Safari) | TS SDK smoke | NEEDS_USER_INPUT | enable Safari Allow Remote Automation |
| Browser (Firefox) | TS SDK smoke | BLOCKED | Firefox not installed |
| Browser (any) | cross-origin SSE/server conformance | NOT_VERIFIED | no CORS/same-origin test proxy yet |
| Web WASM | local VCS / OPFS / IndexedDB | DEFERRED | SQLite C build lacks wasm stdio.h sysroot |
| Desktop (macOS host) | Rust/TS CLI | VERIFIED | Phase 2/3 host tests |
| Desktop (Windows/Linux) | cross-platform runners | BLOCKED | no Windows/Linux runner on this machine |
