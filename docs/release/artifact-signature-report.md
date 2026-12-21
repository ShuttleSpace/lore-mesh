# V0.1 Artifact Signature Report

- Generated: 2026-12-21
- Product version: `0.1.0`
- Artifact model: checksum + manifest traceability, **not cryptographically signed**.
- Approval: user approved deferring release signing to final unified production hardening (SA-4-01, 2026-12-21); unsigned checksum-only internal RC is allowed, public production release is not.

## Current state

| Artifact | Built/verified | Checksum/SBOM | Signature |
|---|---|---|---|
| macOS arm64 desktop release (`lore-mesh-0.1.0-darwin-arm64.tar.gz`) | Phase 3 host install/upgrade/rollback PASS | sha256 + `RELEASE_MANIFEST.json` + Cargo lock SBOM | **NOT_SIGNED** |
| OCI server image `loremesh/lo-server:0.1.0` | Local Docker build + health smoke PASS (`sha256:5562efbe38c6246f7f60949f0f56b6587b241ad44f0ed9cc837f5e060e3dc4b7`) | OCI image digest recorded; no OCI signature/attestation | **NOT_SIGNED** |
| Android AAR/APK | Phase 3 real-device install/load PASS | hashes recorded in `android-aar-traceability.json` | **NOT_SIGNED** (debug/test build; no release keystore) |
| iOS XCFramework | Simulator/device slices built | lipo/plist verified | **NOT_SIGNED** (no Apple identity) |
| TypeScript SDK package | Generated drift 0, conformance PASS | package files + checksums in release manifest | **NOT_SIGNED** (no npm publish/signing) |

## Credentials/blockers

No Apple Developer ID, Windows Authenticode certificate, Android release keystore, Sigstore/cosign key or GitHub artifact attestation permission was provided in this environment. Artifacts must not be presented as release-signed and are not published as a production V0.1 release. Under SA-4-01 they may be used only as an unsigned internal RC.

## Required before public production release

1. Provide release signing identity (platform-specific); the checksum-only internal RC policy is approved only for internal use.
2. Build release artifacts in CI and attach provenance/SBOM/signature verification output.
3. Re-run `tools/release/verify_release.py` against the signed artifacts and store results in `docs/release/`.
