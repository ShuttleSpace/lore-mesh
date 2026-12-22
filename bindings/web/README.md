# @loremesh/local-wasm (Experimental)

Lo-free browser local VCS runtime built with Rust/WASM, OPFS and IndexedDB. This is an experimental
browser-only adapter for the local VCS flow. It is **not** a Lore client, does not read or write
Lore native formats, and does not provide remote sync/merge or the full Lo Server data plane.

## Build and test

```bash
python3 tools/wasm/build_wasm.py
node bindings/web/tests/browser.mjs
```

`build_wasm.py` requires the `wasm32-unknown-unknown` Rust target and `wasm-bindgen` CLI matching
the `wasm-bindgen` crate version (`0.2.130`). The browser test requires Chrome/Chromium; set
`CHROME_PATH` when it is not in a standard location.

## API

`bindings/web/src/index.js` exports `LocalRepo`, storage helpers and `initWasm`.

- `LocalRepo.create(name, options)` / `LocalRepo.open(name)` / `LocalRepo.exists(name)` / `LocalRepo.remove(name)`
- `writeFile`, `readFile`, `readText`, `deleteFile`, `stage`, `stageAll`, `unstage`, `commit`
- `status`, `diff`, `branches`, `createBranch`, `checkout`, `log`, `show`, `showText`, `verify`
- `exportBundle`, `exportBundleFile`, `importBundle`, `importFromFile`, `pickBundleFile`
- `capabilities`, `requestPersistentStorage`

Repository metadata (state, refs, index) is in IndexedDB; object bytes and the materialized worktree
are in OPFS under the origin's private storage. Writes persist objects/worktree before metadata, and
`open()` reconciles the worktree against the recorded state. The bundle format (`LMWB1`) is a
self-contained manifest + object-byte container; import verifies every object hash and referenced
object, and supports export/restore as the backup path.

## Known limits

- OPFS is origin-private and may be cleared under storage pressure or private browsing. Export
  bundles for backups; `requestPersistentStorage()` is best-effort.
- `showSaveFilePicker`/`showOpenFilePicker` need a user gesture and supported browsers; otherwise
  the implementation falls back to download and file-input.
- No arbitrary local filesystem paths, no native processes, no sockets, no background execution
  when the page/worker is closed.
- No remote sync or Lore gateway; `capabilities().remoteSync` is `UNSUPPORTED_NO_BROWSER_GATEWAY`.
- Safari/Firefox and large-repository/quota stress tests are not verified yet.

## Host bridge

`src/host_bridge.js` provides the browser-side OPFS Host bridge scaffold (`createWebHostBridge`, `createOpfsWebHostBridge`, `installWebHostBridge`) with handle-based read/write/seek/fsync/lock/atomic-replace/close operations and a Promise-based `call(method, args)` protocol. Run `npm run test:host` for the Node protocol test. The Rust/WASM async adapter that forwards `lo-host-web` calls into this bridge is still pending.
