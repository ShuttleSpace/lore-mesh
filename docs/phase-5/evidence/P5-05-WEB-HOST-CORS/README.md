# P5-05-WEB-HOST-CORS

Two browser blockers from the Phase 3 web spike were advanced:

1. **Typed Rust/WASM OPFS host bridge is wired and exercised in a real browser.**
   - `lo-host-web::wasm_bridge::WebAsyncHost` is exposed from `lo-wasm` as
     `host_open_opfs`, `host_read`, `host_write`, `host_size`, `host_fsync` and
     `host_close` (numeric offsets are `f64` so JS callers pass plain numbers).
   - The async bridge accepts the declared `Partial` OPFS capability while still
     refusing `Unavailable`/`Unknown`; the synchronous `Host::open_opfs` stays an
     explicit `CAPABILITY_UNAVAILABLE` because the `Host` trait cannot await.
   - `browser-wasm.log`: headless Chromium (`bindings/web/tests/browser.mjs`)
     runs the typed open/write/fsync/size/read/close path against the host
     bridge, then the existing LocalRepo write/read/worker/bundle scenarios:
     `BROWSER_LOCAL_VCS PASS`.
   - `host-bridge-tests.log`: Node protocol tests for the JS host bridge pass.
   - `wasm-build.log`: `tools/wasm/build_wasm.py` rebuilds `bindings/web/pkg`.

2. **Lo Server has an explicit CORS allowlist for browser fetch/SSE.**
   - `ServerConfig::cors_allow_origins` (empty by default → no CORS headers, no
     behavior change). Configure with `--cors-origin <origin>` (repeatable) or
     `LO_SERVER_CORS_ORIGINS=a,b`; `*` allows any origin.
   - Allowed origins are echoed in `Access-Control-Allow-Origin` with
     `Vary: Origin`; `OPTIONS` preflights answer `204` with allow-methods
     (`GET, POST, PUT, PATCH, DELETE, OPTIONS`), echoed allow-headers and
     `Access-Control-Max-Age: 600`. Disallowed origins receive no CORS headers.
   - `cors-server-tests.log`: `cargo test -p lo-server-core --test
     server_conformance cors` — both CORS tests pass (default-off, allowlist,
     preflight, wildcard, invalid-origin rejection).

## Still open on web

- Safari remote automation (`NEEDS_USER_INPUT`) and Firefox (not installed)
  remain unverified; only headless Chromium is proven here.
- OPFS/IndexedDB quota, eviction and large-repository stress are still unmeasured.
- Browser WASM local VCS remains a Lore-free, Experimental adapter with no remote
  sync; Lo Server SSE/fetch cross-origin behavior is now configurable but has not
  been verified against a deployed HTTPS origin in this sandbox.

## Status

`REVIEW` — local machine evidence is complete; independent verification is
required before the work package may be marked `PASSED`.
