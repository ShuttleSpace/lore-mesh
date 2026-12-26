# ADR-015: Bundle Clone Semantics Deferred in V0.1

- Status: Accepted
- Date: 2026-12-26
- Scope: `lo-bundle`, `lo bundle import/export`, Bundle V1 format

## Context

Bundle V1 manifests carry `requires_clone_semantics`, and the CLI exposes `lo bundle clone`. However the pinned Lore public API has no formal Bundle clone operation, and Lo does not define repository-creation semantics for importing a bundle into a new replica. Importing such a bundle as ordinary object/ref updates could silently invent target identity, trust, and lifecycle behavior that the manifest requires the consumer to honor.

## Decision

1. Clone semantics remain **DEFERRED** in V0.1. `lo bundle clone` returns `{"status":"DEFERRED",...}` and does not create or modify any repository.
2. `lo bundle inspect` and `verify` may read and verify a bundle with `requires_clone_semantics=true`; this only establishes container integrity and does not claim clone support.
3. `BundleImporter::import` rejects `requires_clone_semantics=true` bundles with `BundleError::UnsupportedSemantics` before staging objects or changing refs. V0.1 import only applies object/ref updates to an existing Replica.
4. This is revised only by a new ADR that names the supported Lore public API, target repository/replica creation rules, trust/identity handling, and conformance evidence for full clone round trips.

## Consequences

- No fake or lossy clone path exists; callers get an explicit fail-closed error instead of partial import.
- Existing bundles with the field set to `false` remain importable under the existing verify-then-CAS behavior.
- Tests cover the refusal and ensure target refs/objects are untouched (`clone_semantics_bundle_is_verifiable_but_import_fails_closed`).

## Related

- `docs/phase-2/evidence/P2-05-BUNDLE-V1/bundle-format-v1.md`
- `crates/lo-bundle/src/lib.rs`
