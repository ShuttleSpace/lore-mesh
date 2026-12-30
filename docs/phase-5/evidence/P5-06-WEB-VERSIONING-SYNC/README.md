# P5-06-WEB-VERSIONING-SYNC

Browser WASM local VCS versioning and offline multi-device sync:

1. **Version management**
   - Merge commits carry optional `second_parent`; linear commit serialization/IDs are unchanged.
   - `merge_core` supports fast-forward, lowest-common-ancestor three-way file merge, fail-closed
     conflict reporting and explicit per-path resolutions (content or deletion).
   - `delete_branch_core` refuses the current branch and missing branches; `log_core` walks both
     parents of merge commits.
   - Checkout, merge and sync refuse dirty worktrees; checking out the current branch is a no-op.
2. **Multi-device sync**
   - `import_bundle_state_core` reconciles a same-`repo_id` bundle into an existing replica: unions
     commits, adds missing branches, fast-forwards behind tips, three-way merges the current branch,
     and reports other diverged branches.
   - `LocalRepo.merge`, `deleteBranch`, `syncBundle`, `syncFromFile` expose this in the browser;
     `importBundle` preserves `repo_id` by default so replicas remain part of the same repository.
   - OPFS directories are keyed by an origin-local `store_id` (old records fall back to `repo_id`).
   - `capabilities().bundleSync` is `true`; `remoteSync` stays `UNSUPPORTED_NO_BROWSER_GATEWAY`.

## Verified

- `cargo-wasm-tests.log`: `cargo test -p lo-wasm --offline` — 8 tests pass (merge, fast-forward,
  conflict resolution, modify/delete conflict, dirty guards, branch delete, DAG log, bundle state
  sync merge/FF/branch add/diverged branch tips/identity/dirty rejection).
- `wasm-build.log`: `tools/wasm/build_wasm.py` rebuilt `bindings/web/pkg/lo_wasm_bg.wasm`.
- `host-bridge-tests.log`: Node host bridge protocol test passes.
- `browser-wasm.log`: headless Chromium `bindings/web/tests/browser.mjs` —
  `BROWSER_LOCAL_VCS PASS` with `SYNC_PASS {"sync":"merged","resolved":"merged","back":"fast_forward","topic":"up_to_date"}`
  covering merge, three-way merge, dirty checkout/sync refusal, peer import preserving repo id,
  conflicted sync + explicit resolution, fast-forward back-sync, branch add/delete, repo-id mismatch
  rejection, diverged non-current branch resolution from the reported remote tip, and reopen/verify.
- `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`,
  `evidence-schema-tests.log`, `wp-validate.log`: repository-level required checks.

## Not verified

- Safari and Firefox real-engine behavior (Safari remote automation requires user input; Firefox is
  not installed).
- OPFS/IndexedDB quota, eviction and large-repository stress.
- Direct browser sync to Lo Server or object storage (no browser gateway/credential design; the
  browser adapter remains Lore-free/Experimental and offline bundle-based).
- Line-level merge conflict markers or binary/asset-group merge policy (file-level explicit
  resolution only).

## Status

`REVIEW` — local Chromium and Rust evidence complete; independent verification is required before
the work package may be marked `PASSED`.
