# ADR-010: Standard Zstandard Compression in lo-bundle

- Status: Accepted
- Date: 2026-12-22
- Owner: Bundle Lead
- Scope: `lo-bundle` external dependency `zstd` (`=0.13.3`)

## Context

Bundle format v1 originally shipped only the bounded `zstd-raw` subset and deferred the
standard Zstandard frame stream. Review remediation requires standard `zstd` bundle
compression while retaining read compatibility for `zstd-raw`.

## Decision

Admit the `zstd` crate directly for `lo-bundle`. All decoding remains bounded by
`max_frame_uncompressed_bytes`, the manifest declared length and
`max_decompression_ratio`; `zstd-raw` remains readable.

## Consequences

- Bundle writers may emit `compression: "zstd"` in addition to `none` and `zstd-raw`.
- Dependency policy allows the edge `lo-bundle -> zstd`.
- Malformed and compression-bomb cases must remain rejected by tests.
