# Malformed Bundle Report (P2-05)

`crates/lo-bundle` negative tests (`rejects_bad_hash_truncation_path_traversal_bomb_and_limits`) construct and assert rejection for:

1. Corrupted object bytes/hash mismatch.
2. Truncated header/manifest/frame/footer.
3. Compression bomb (declared/actual ratio over 100x or over 64 MiB).
4. Path traversal (`..`, absolute path, backslash/segment tricks) in manifest entries.
5. Oversized frame/object/manifest over resource limits.

`zstd_raw_roundtrip_and_import_preserves_refs_on_failure_and_recovers` verifies import failure leaves existing refs/objects intact, then successful recovery/import registers objects and updates ref with CAS.

CLI test `tests/bundle/run_bundle_tests.py` confirms truncated bundle `verify` and `import` exit nonzero and existing `refs.toml`/object files remain unchanged; stale `--expected-head` import is rejected without overwriting the ref; re-import of identical head is idempotent; `clone` returns `status: DEFERRED`.
