# ADR-014: gRPC/HTTP2 Streaming Data Plane in `lo-server-core`

- Status: Accepted
- Date: 2026-12-25
- Scope: `lo-server-core`, `apps/lo-server`, `contracts/protobuf/lo_data_plane.proto`

## Context

The remediation plan requires a real HTTP/2 + gRPC streaming data plane with bounded flow control, cancellation and resume. The control-plane HTTP listener is blocking/thread-per-connection, while `tonic` provides standard gRPC framing, HTTP/2 flow-control windows, streaming backpressure, cancellation via request drops and status/metadata handling.

The architecture policy forbids `tokio` by default so async runtimes do not spread across crates. Directly depending on `tokio` from `lo-server-core` requires an explicit, time-bounded exception.

## Decision

- `lo-server-core` owns a private Tokio runtime for the gRPC transport only (`Server::serve_grpc`); no Tokio types leak into `lo-api`, `lo-server-core`'s public blocking API, CLI or other crates.
- Services and messages are generated from `contracts/protobuf/lo_data_plane.proto` via tonic/prost checked-in artifacts. Frame validation, auth metadata (`authorization: Bearer`), window configuration (256 KiB stream / 512 KiB connection), max concurrent streams (64), bounded outbound channel (8 events), cancellation and session resume are enforced by `GrpcDataPlane`.
- `tools/architecture-check/suppressions.json` records a time-bounded `lo-server-core -> tokio` exception owned by Platform Lead, expiring 2027-12-31. `tonic`, `tonic-prost`, `prost`, `tokio` and `tokio-stream` are explicitly listed in `allowed_edges` for `lo-server-core`. Revisit before expiry: either continue as the supported server transport (renew with evidence) or graduate the policy.

## Consequences

- gRPC streaming uses standard HTTP/2 flow control and cancellation instead of a custom framing loop; transfer frames reuse the existing authenticated transfer-session/checksum/ACK handlers.
- Tokio remains forbidden globally and for every other crate; `lo-domain` keeps its dependency restrictions.
- The tokio exception expires, so CI forces a review of the runtime decision no later than 2027-12-31.
