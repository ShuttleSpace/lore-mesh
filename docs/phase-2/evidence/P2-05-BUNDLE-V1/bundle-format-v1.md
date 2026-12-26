# Bundle Format V1 (P2-05)

Container layout produced by `lo-bundle`: magic/header (format version, bundle id, flags), canonical CBOR manifest, ordered frames (`zstd`, legacy `zstd-raw`, or uncompressed objects), index, footer (offsets, manifest/index digests, entry counts). The manifest contains revision/link/object metadata and `requires_clone_semantics`; clone semantics are reported as `DEFERRED` because Lore has no formal public clone/import API for that path (see `ADR-015`). Bundles with `requires_clone_semantics=true` remain inspectable and verifiable, but V0.1 `import` rejects them with `UnsupportedSemantics` before modifying objects or refs.

## Operations

- Writer streams header/manifest/frames/index/footer; Reader supports index/random object reads and full streaming verification.
- `inspect` displays manifest/index/footer; `verify` validates footer/index digests, manifest canonical hash, each object hash/length and compression bounds; `import` rejects clone-semantics bundles, then verifies completely before registering objects into an existing Replica store and updating refs via CAS (`expected_head` optional; conflicting current ref is not overwritten). Incomplete imports are recoverable through staging/journal (`recover_incomplete`) and never publish partially.
- Raw content SHA-256 hashes are used for object integrity. Optional Ed25519 manifest signatures and optional payload encryption are kept separate from container framing.
- Signing (`BundleSigningKey` + `BundleWriter::write_with_security`) signs canonical unsigned manifest bytes (which bind object hashes, links, revisions and encryption metadata). Readers verify the signature automatically; trust still requires the caller to pin the expected public key/key_id.
- Encryption uses a random 32-byte per-bundle data key wrapped either with X25519 + HKDF-SHA256 + ChaCha20Poly1305 or PBKDF2-HMAC-SHA256 (200,000 iterations) + ChaCha20Poly1305. Frames use ChaCha20Poly1305 with offset-derived nonces and AAD binding object id, content hash and frame offset. `BundleReader::open_with_secret` is required for encrypted bundles; missing/wrong keys fail closed.
- New CLI-exported bundles default to standard `zstd` (decoded with bounded output/ratio checks); legacy `zstd-raw` remains readable and `none` is still supported.
- Multi-volume splitting is supported as a backward-compatible container feature. The manifest `volumes` table lists `index`, `count`, `bytes` and `sha256` for each frame-payload volume; volumes are split deterministically at frame boundaries. Volume 0 contains header+manifest+chunk 0, middle volumes hold chunks, and the last volume contains chunk N-1+index+footer. `BundleWriter::write_volumes` produces `.part000...` files; `BundleReader::open_volumes` requires the manifest volume table, rejects missing/duplicate/swapped/corrupted volumes and verifies hashes across all volumes. Single-volume `open` explicitly rejects multi-volume bundles; single-volume bundles with no `volumes` table remain unchanged.

## Limits and malicious input checks

Frame payload/length caps, object size cap (64 MiB), compressed ratio cap (100x), manifest/index size caps, strict path validation rejecting absolute paths, `..`, backslashes and traversal; unknown/duplicate index entries rejected. Bad footer/index/manifest digest fails before object registration.
