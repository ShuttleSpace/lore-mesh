# Third-Party NOTICE (V0.1)

This file summarizes third-party components. Full component inventory, versions, licenses and hashes are in:

- `docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/sbom.json`
- `docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/license-report.md`
- `Cargo.lock` and `bindings/typescript/package-lock.json`

License summary from the generated report: Apache-2.0 (24 Cargo packages), MIT OR Apache-2.0 (21), MIT (5), MIT/Apache-2.0 (4), `(MIT OR Apache-2.0) AND Unicode-3.0` (1); Node runtime/dev packages: TypeScript (Apache-2.0), yaml (ISC). No restricted or unknown licenses were found by `tools/security/security_gate.py`.

No third-party code is vendored except normal Cargo/npm dependency sources fetched at build time. Admin tokens, signing keys and credentials are never part of release artifacts or NOTICE files.
