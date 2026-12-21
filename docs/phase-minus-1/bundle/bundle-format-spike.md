# P-1-06 — Bundle Format Spike Report

- Task: P-1-06
- Source kind: real_lore public CLI (repository dump/status) + isolated prototype container; no `.lore` private files read or written
- Result: create/inspect/verify/roundtrip PASS; malformed-input rejection PASS; import into existing same-identity replica SCOPE-ADJUSTED (Option C approved: exempt for V0.1); clone from bundle DEFERRED.

## Prototype format (`lo-bundle-spike/1`)

Implemented in `tools/spikes/bundle/bundle_spike.py` and exercised by `tests/spikes/bundle/run_bundle_tests.py`.

All integers little-endian, all data frames chunked at 64 KiB:

1. Manifest frame: `u32 length + JSON manifest` containing `bundle_format`, `repository_id`, `branch`, `revision`, `files[]` (path/size), `identity_snapshot` (source public CLI dump + fixed Lore commit).
2. Data frames: each `u32 length + raw bytes`; each file has one or more frames.
3. Index frame: `u32 length + JSON {files:[{path,size,sha256,frames:[{id,offset,length,sha256}]}]}`.
4. Footer (76 bytes): magic `LOB1` + `u64 manifest_offset` + `u64 manifest_len` + `u64 index_offset` + `u64 index_len` + `u64 total_size` + `32-byte sha256(manifest+data+index)`.

Limits: `MAX_FRAME=1 MiB`, `MAX_MANIFEST=4 MiB`, `MAX_INDEX=16 MiB`; paths reject empty, absolute, backslash, `.`/`..` segments. Verify reads and hashes frames before extraction; malformed inputs are rejected before extraction.

## Evidence

- `roundtrip-test.log`: create exit 0 (3 files, 2,101,170 bytes, 34 frames, revision `40ddc778e13fec2d9cb0b5490ea9c0a56bd9a45d415492366335995fa7f4ddbf`); inspect exit 0; verify exit 0 `verify=PASS`; every extracted file matched worktree SHA-256 (`roundtrip_files=3 roundtrip_HASH_MATCH=PASS`).
- `malformed-input-tests.log`: all rejected: truncated footer, bad magic, bundle hash mismatch, unsafe path `../evil`, oversize frame, duplicate frame id; path traversal test confirmed no `evil` file created.
- `bundle-capability.json`: machine-readable result; `import_into_existing_same_identity_replica=SCOPE_ADJUSTED` (at pinned Lore API it remains BLOCKED; Option C approved for V0.1), `clone_from_bundle=DEFERRED`.
- `api-probes.log`: `lore repository import --help` exit 2 (`error: unrecognized subcommand 'import'`); `lore clone --help` accepts `<url> [path]` and no bundle input (full help truncated in probe log, but public `lore clone` expects a remote URL; no bundle API symbol exists in `../api-inventory/public-api-inventory.json`).

## Import-to-existing-replica scope decision

At the fixed Lore commit there is no public bundle import API/CLI, and no bundle symbol in `lore-capi/lore.h` inventory. The prototype can only emit/inspect/verify a container; it cannot register imported content into an existing Replica while preserving Repository/Branch/Revision identity without forbidden private Store writes or rewriting IDs/hashes. The user approved **Option C** (m01414): V0.1 bundle scope is export/inspect/verify/transfer only; identity-preserving import into an existing Replica is explicitly exempted from V0.1. This is a scope adjustment recorded in `phase-result.json` and ADR-004/ADR-008, not a PASS claim for import. Clone remains DEFERRED (see `clone-api-decision.md` and `../api-inventory/api-gap-register.md` GAP-01).

## Limitations

- Container format is a spike prototype (`lo-bundle-spike/1`), not the final Lo Bundle V1 contract; no claim about future wire compatibility.
- Tests use a temporary isolated worktree and public `lore repository dump`/`status`; no private `.lore` file was edited.
- Roundtrip proves file content/hash closure only; history/ref import and Link dependency import into a Replica remain unverified and outside V0.1 scope under the approved Option C adjustment; public import API is absent at the pinned commit.

## Detailed import analysis

See `import-to-existing-replica-analysis.md` for the public-API inventory, what Bundle V1 must contain to preserve identity, why the pinned commit blocks true import, and the concrete options (materialize as new revision / wait for public API / scope adjustment).
