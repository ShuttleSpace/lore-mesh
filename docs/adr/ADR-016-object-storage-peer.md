# ADR-016: Object-Storage Peer for Bundle Exchange

- Status: Accepted
- Date: 2026-12-30
- Scope: `lo-remote-objectstore`, `lo objectstore`, `lo bundle`
- Related: ADR-012 (Lore boundary), ADR-015 (bundle clone deferred)

## Context

Lore clients can only address `lore://` remotes: `lore shared-store create` rejects
`s3://` and `https://`, and the upstream AWS store plugin runs inside `loreserver`
where it needs DynamoDB tables alongside the bucket. So when `loreserver` or the LAN
is unreachable, there is no Lore-native way to park a replica's changes in object
storage and relay them later.

Lo already has a verified, content-addressed, signed/encrypted exchange artifact:
Bundle V1 (`lo-bundle`). Bundles are written by `lo bundle export`, verified by
`lo bundle verify`, and applied to an existing replica by `lo bundle import`
(clone semantics stay deferred per ADR-015).

## Decision

1. Add a new crate `lo-remote-objectstore` that implements an object-storage peer
   for lore-mesh. **A bucket + prefix is a multi-repository backend**: one target
   can host bundles for any number of repositories; each repository owns its own
   namespace, and each replica of a repository owns a sub-namespace.
2. The peer protocol is deliberately minimal: immutable bundle objects at
   `<prefix>/lore-mesh/v1/repos/<repo_id>/replicas/<replica_id>/bundles/<name>`,
   discovered by `ListObjectsV2` on the replica prefix. **The publish unit is one
   Bundle V1 object for one `(repo_id, replica_id)` pair.** No mutable index
   object is coordinated, so concurrent publishers cannot clobber each other and
   different repositories are isolated by path.
3. Every object records the SHA-256 of its bytes in
   `x-amz-meta-lore-mesh-content-sha256`; `fetch_bundle` recomputes the hash and
   fails closed on mismatch. `lo objectstore pull` additionally runs
   `BundleReader::verify_all` before reporting success.
4. Requests are signed with AWS SigV4, which S3, Cloudflare R2, Alibaba OSS and
   Tencent COS all accept. Providers are configured with `--provider`, `--region`,
   `--endpoint` and `--path-style`/`--virtual-host`; credentials come from
   `LORE_MESH_AWS_*` or `AWS_*` environment variables and are never logged.
5. The peer is a bundle transport, not a second source of truth or a sync engine:
   it does not merge revisions, does not create repositories, and does not
   replace `lo-sync-engine`'s per-remote CAS publication.
6. `lo-remote-objectstore` depends only on `sha2`, `rustls` and `webpki-roots`.
   It stays free of Tokio and of `lo-*` dependencies so the CLI and embedded
   hosts can use it without pulling a runtime.

## Consequences

- Offline workflow: `lo bundle export` -> `lo objectstore push`; when connectivity
  returns another peer runs `lo objectstore pull` -> `lo bundle import`.
- Only bundle-sized objects are moved; no object-level dedupe or S3-native
  repository layout is claimed (that remains the upstream `loreserver` AWS plugin's
  job, with its DynamoDB requirement).
- The peer adds no merge or clone semantics; `requires_clone_semantics=true`
  bundles are still refused by `BundleImporter`.

## Evidence

- `docs/phase-5/evidence/P5-04-OBJECT-STORE-PEER/README.md`
- `crates/lo-remote-objectstore/tests/object_store_peer.rs`
