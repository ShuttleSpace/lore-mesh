# Bundle Format V1 (P2-05)

Container layout produced by `lo-bundle`: magic/header (format version, bundle id, flags), canonical CBOR manifest, ordered frames (zstd-raw or uncompressed objects), index, footer (offsets, manifest/index digests, entry counts). The manifest contains revision/link/object metadata and `requires_clone_semantics`; clone semantics are reported as `DEFERRED` because Lore has no formal public clone/import API for that path.

## Operations

- Writer streams header/manifest/frames/index/footer; Reader supports index/random object reads and full streaming verification.
- `inspect` displays manifest/index/footer; `verify` validates footer/index digests, manifest canonical hash, each object hash/length and compression bounds; `import` verifies completely before registering objects into an existing Replica store and updating refs via CAS (`expected_head` optional; conflicting current ref is not overwritten). Incomplete imports are recoverable through staging/journal (`recover_incomplete`) and never publish partially.
- Raw content SHA-256 hashes are used for object integrity. Optional Ed25519 manifest signatures and optional payload encryption are kept separate from container framing.
- Signing (`BundleSigningKey` + `BundleWriter::write_with_security`) signs canonical unsigned manifest bytes (which bind object hashes, links, revisions and encryption metadata). Readers verify the signature automatically; trust still requires the caller to pin the expected public key/key_id.
- Encryption uses a random 32-byte per-bundle data key wrapped either with X25519 + HKDF-SHA256 + ChaCha20Poly1305 or PBKDF2-HMAC-SHA256 (200,000 iterations) + ChaCha20Poly1305. Frames use ChaCha20Poly1305 with offset-derived nonces and AAD binding object id, content hash and frame offset. `BundleReader::open_with_secret` is required for encrypted bundles; missing/wrong keys fail closed.
- Multi-volume splitting is still **DEFERRED**; reader/writer support single-volume streaming and index reads only. The full standard Zstandard stream remains deferred (current compression is the bounded `zstd-raw` subset).

## Limits and malicious input checks

Frame payload/length caps, object size cap (64 MiB), compressed ratio cap (100x), manifest/index size caps, strict path validation rejecting absolute paths, `..`, backslashes and traversal; unknown/duplicate index entries rejected. Bad footer/index/manifest digest fails before object registration.
