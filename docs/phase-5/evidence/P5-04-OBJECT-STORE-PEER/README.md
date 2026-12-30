# P5-04-OBJECT-STORE-PEER

Object storage as a lore-mesh peer: an S3-compatible bucket carries immutable
Bundle V1 artifacts so a replica can publish while `loreserver` is unreachable
and another peer can pull and import when connectivity returns.

Granularity: the bucket + prefix is **multi-repository**; the key namespace is
`<prefix>/lore-mesh/v1/repos/<repo_id>/replicas/<replica_id>/bundles/<name>`, so
the sync unit is one immutable bundle for one `(repo_id, replica_id)` pair.

## What was verified

- `rfc4231-sigv4-tests.log`: `cargo test -p lo-remote-objectstore` — SigV4 HMAC
  vectors (RFC 4231), the documented AWS GET Object canonical request, key
  derivation, timestamp formatting and URI encoding, plus in-process peer tests
  (publish/list/fetch, missing object, path traversal rejection).
- `object-store-peer-e2e.log`: real HTTP round-trip through `lo bundle export`
  and `lo objectstore push|list|pull` against a local fake S3 server. Push and
  pull sha256 match; `bundle_verified=true`; every request carried an
  `AWS4-HMAC-SHA256` Authorization header.
- `../P5-08-RUSTFS-OBJECTSTORE-E2E/`: local Docker RustFS (real S3-compatible
  server) push/list/pull and presigned PUT/GET verification. This exposed and
  fixed a list-path bug (`/bucket/prefix/?list-type=2` → `/bucket?list-type=2&prefix=...`)
  and 404 `NoSuchBucket`/`NoSuchKey` error mapping that the lenient fake S3
  server had masked.

## Not verified

- Real AWS S3 / R2 / OSS / COS accounts and TLS endpoints: no credentials were
  provided, and the local sandbox cannot reach external networks.
- `lo bundle import` after pull is the existing import path (verified in
  `M5-TWO-NODE-LORE/bundle_roundtrip`); this task does not change it.

## Status

`REVIEW` — implementation and local machine evidence are complete; independent
verification is required before the work package may be marked `PASSED`.

## Usage

```bash
# Publish an exported bundle while lore-server / LAN is unreachable
lo bundle export --output demo.lbundle --bundle-id demo --object a.txt=./a.txt
lo objectstore push --target s3://my-bucket/prefix --repo-id repo-1 --replica replica-a \
  --input demo.lbundle --name demo.lbundle

# Later, from another peer: list, pull, verify, import
lo objectstore list --target s3://my-bucket/prefix --repo-id repo-1 --replica replica-a
lo objectstore pull --target s3://my-bucket/prefix --repo-id repo-1 --replica replica-a --output ./pulled
lo bundle import --input ./pulled/demo.lbundle --new-head <revision>
```

Provider selection: `--provider aws|r2|oss|cos|compatible`, `--region`,
`--endpoint`, `--path-style`/`--virtual-host`; credentials come from
`LORE_MESH_AWS_ACCESS_KEY_ID` / `LORE_MESH_AWS_SECRET_ACCESS_KEY` (or the
standard `AWS_*` variables).
