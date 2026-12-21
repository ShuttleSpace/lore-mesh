# V0.1 Support and Security Response

## Support scope (V0.1)

- Stable: macOS arm64 desktop CLI/Core/SDK and single-node Lo Server control plane on the same host, per platform-promotion matrix.
- Experimental: Windows x64/Linux x64/Linux arm64 CI-tested builds, Android ARM64 SDK (JNI/SAF only), iOS Simulator SDK, OCI server image, browser SDK, HarmonyOS spike. Experimental surfaces are not production support commitments and must not be promoted without real-device evidence.
- Out of scope: HA/multi-node consensus, zero-data-loss claims, unverified platforms/WASM capabilities, private Lore APIs.

## Support bundle / diagnostics

Collect without secrets:

```bash
lo --json version
rustc --version && cargo --version && python --version
lo-server doctor --state-dir <state>    # JSON only; does not include admin.token
sha256sum <release-artifact>            # or shasum -a 256 on macOS
docker image inspect loremesh/lo-server:0.1.0 --format '{{.Id}}'
```

Never include `admin.token`, identity tokens, private keys, repository secrets or unredacted user data in issues or support bundles. Server logs and audit metadata may still contain repository names/user ids; review before sharing.

## Security response process

1. Report vulnerability privately to the maintainers (do not open a public issue with exploit details).
2. Triage severity and affected versions using the SBOM (`docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/sbom.json`) and dependency lockfile; preserve evidence.
3. Confirm affected code path and reproduce in an isolated test state; avoid destructive testing on production.
4. Patch, add regression test/fuzz corpus input, regenerate SBOM/license/vulnerability reports (`python3 tools/security/security_gate.py`), and update release checklist.
5. Rebuild/verify artifacts; if signed release infrastructure is configured, revoke/replace previous signatures and publish advisory with fixed version. Until signing is configured, release remains blocked for production (see `artifact-signature-report.md`).
6. Rotate/revoke server identities/admin token if exposure is suspected; audit chain verify (`/v1/audit/verify`) must remain valid; restore from last COMPLETE snapshot if state integrity is lost.

## Known open release blockers

- No production artifact signing credentials/attestations.
- No physical iOS device/signing E2E; Android local VCS/sync/bundle loop not implemented on device.
- No Windows/Linux packaged release or standard-device performance baselines; only CI test/build validation.
- Security validation is suite/fuzz-corpus based; no third-party penetration test.
