# P4-01 Security, Permission, Extension and Supply-Chain Gate Report

- Date: 2026-12-21
- Host: Darwin arm64
- Security suite: PASS (`security-suite.log`)
- Fuzz corpus regression: PASS (`fuzz-regression.log`; deterministic 34 bundle corpus + 5 malformed HTTP/frame requests, not coverage-guided)
- SBOM: generated (`sbom.json`), Cargo=55 Node=2
- License report: PASS (no unknown/restricted) (`license-report.md`)
- Vulnerability scan (OSV crates.io batch): PASS (0 findings) (`vulnerability-scan.json`)
- Artifact signing: DEFERRED_APPROVED_INTERNAL_RC (`artifact-signature-status.json`)
- Build provenance: local `RELEASE_MANIFEST.json` + sha256 from desktop release; no hardware-backed signing/attestation service.

## Gate
- Independent automated checks overall: PASS
- Release scope: unsigned checksum-only internal RC allowed by user approval; public production release still requires signing and deferred risk closure
- Threat coverage is limited to the implemented security suite + malformed corpus regression; third-party penetration test deferred by user-approved scope adjustment (SA-4-02).
