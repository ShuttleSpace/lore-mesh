#!/usr/bin/env python3
"""Verify V0.1 release evidence: artifact checksums, SBOM, signatures status, and promotion matrix."""
import hashlib, json, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def main():
    errors = []
    checks = []
    sbom_path = ROOT / 'docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/sbom.json'
    if not sbom_path.is_file() or sbom_path.stat().st_size == 0:
        errors.append('missing SBOM')
    else:
        sbom = json.loads(sbom_path.read_text())
        if not sbom.get('packages'):
            errors.append('SBOM has no packages')
        checks.append({'check': 'sbom', 'ok': True, 'packages': len(sbom.get('packages', []))})
    sig = json.loads((ROOT / 'docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/artifact-signature-status.json').read_text())
    checks.append({'check': 'signature_status', 'value': sig.get('status'), 'blocks_release': sig.get('status') != 'SIGNED'})
    if sig.get('status') != 'SIGNED':
        errors.append('artifact signing not configured')
    matrix = json.loads((ROOT / 'docs/release/platform-promotion-matrix.json').read_text())
    stable = [p['platform'] for p in matrix.get('platforms', []) if p.get('support_level') == 'Stable']
    if 'windows-x64' in stable or 'linux-x64' in stable:
        errors.append('unverified desktop platform promoted to Stable')
    checks.append({'check': 'platform_matrix', 'stable': stable})
    release_dir = ROOT / 'dist/desktop'
    artifacts = sorted(release_dir.glob('*.tar.gz')) if release_dir.exists() else []
    for artifact in artifacts:
        sha_file = artifact.with_suffix(artifact.suffix + '.sha256')
        if not sha_file.exists():
            errors.append(f'missing sha256 for {artifact}')
            continue
        expected = sha_file.read_text().split()[0]
        actual = hashlib.sha256(artifact.read_bytes()).hexdigest()
        if expected != actual:
            errors.append(f'checksum mismatch for {artifact}')
        checks.append({'check': 'desktop_artifact_checksum', 'artifact': str(artifact.relative_to(ROOT)), 'ok': expected == actual})
    checklist = ROOT / 'docs/release/v0.1-release-checklist.md'
    if not checklist.exists():
        errors.append('missing release checklist')
    report = {'schema_version': '1.0', 'checks': checks, 'errors': errors, 'release_allowed': not errors}
    out = ROOT / 'docs/phase-4/evidence/P4-04-RC-RELEASE/release-verification.json'
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report))
    return 0 if not errors else 1


if __name__ == '__main__':
    raise SystemExit(main())
