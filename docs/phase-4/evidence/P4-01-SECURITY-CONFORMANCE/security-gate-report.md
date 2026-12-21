# P4-01 Security, Permission, Extension and Supply-Chain Gate Report

- Date: 2026-12-21
- Host: Darwin arm64
- Security suite: PASS (`security-suite.log`)
- Fuzz corpus regression: PASS (`fuzz-regression.log`; deterministic 34 bundle corpus + 5 malformed HTTP/frame requests, not coverage-guided)
- SBOM: generated (`sbom.json`), Cargo=55 Node=2
- License report: PASS (no unknown/restricted) (`license-report.md`)
- Vulnerability scan (OSV crates.io batch): PASS (0 findings) (`vulnerability-scan.json`)
- Artifact signing: NOT_CONFIGURED (`artifact-signature-status.json`)
- Build provenance: local `RELEASE_MANIFEST.json` + sha256 from desktop release; no hardware-backed signing/attestation service.

## Gate
- Independent automated checks overall: PASS
- Open blocker: release signing credential and signed artifact evidence are absent; do not claim a signed V0.1 RC.
- Threat coverage is limited to the implemented security suite + malformed corpus regression; no third-party penetration test was performed.
