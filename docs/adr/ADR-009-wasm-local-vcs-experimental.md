# ADR-009: Experimental Lo-free WASM Local VCS Adapter

- Status: accepted (experimental)
- Date: 2026-12-21
- Owners / reviewers: Platform Integration Lead / Architecture Owner
- Related requirements / tasks: PLAT-004 follow-up, V-12

## Context
Phase 3 confirmed that `lo-ffi` cannot build for `wasm32-unknown-unknown` because bundled SQLite requires a wasm C sysroot. The product still needs a browser local VCS flow with origin-private persistence, bundle backup/restore and no arbitrary filesystem access. The spec requires Browser WASM local VCS to remain Experimental unless separately promoted.

## Decision
Add `crates/lo-wasm`, a standalone WASM Rust core, and `bindings/web`, a JS Host using OPFS for object/worktree bytes and IndexedDB for repository metadata. It implements local commit/branch/checkout/diff/bundle operations over its own format (`loremesh-wasm-bundle-v1`). It is not a Lore client, does not use Lore's data format, and provides no remote sync or merge.

## Alternatives considered
- Build `lo-ffi` with a WASI C toolchain: rejected for this iteration because SQLite/Lore storage still needs a browser storage adapter and Lore native format compatibility is unverified.
- Pure JS VCS: rejected to keep hashing, validation and state transitions in Rust/WASM for deterministic behavior.

## Consequences
- Browser local VCS is available as Experimental in Chromium; it must not be promoted to Stable or described as Lore-compatible without a separate promotion decision and storage-format/domain conformance work.
- OPFS may be evicted by the browser; bundle export is the backup/restore path.
- Admission adds `lo-wasm` with no in-repo crate dependencies and only `serde`, `serde_json`, `sha2` and `wasm-bindgen`.

## Verification
- `python3 tools/wasm/build_wasm.py`
- `node bindings/web/tests/browser.mjs` (`BROWSER_LOCAL_VCS PASS`)
- `cargo test -p lo-wasm`
- `.github/workflows/mainline.yml` job `wasm-local-vcs`
