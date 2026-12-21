#!/usr/bin/env python3
"""Checks the P-1-03 evidence bundle; run after run_lifecycle.py."""
import json, pathlib, sys
out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else 'docs/phase-minus-1/store-lifecycle')
required = ['store-lifecycle-report.md','store-api-trace.json','multi-instance-test.log','crash-recovery-test.log','test-fixtures/fixture-summary.txt']
for name in required:
    p = out / name
    assert p.exists() and p.stat().st_size > 0, f'missing/empty {p}'
trace = json.loads((out/'store-api-trace.json').read_text())
steps = trace['steps']
assert len(steps) >= 40, f'too few trace steps: {len(steps)}'
failed = [s['step'] for s in steps if s['exit_code'] != 0 and 'expect-fail' not in s['step'] and not s['step'].startswith('race-push') and s['step'] != 'c2-push-cas-expect-fail']
assert not failed, f'unexpected failed steps: {failed}'
multi = (out/'multi-instance-test.log').read_text()
for needle in ['stage_isolation=PASS','worktree_isolation_before_sync=PASS','concurrent_ref_update_cas=PASS','multi_instance_visibility_after_sync=PASS','branch_create_switch_push_clone=PASS','close_restart_local_reopen=PASS','server_store_restart_persistence=PASS','remote_cas_race=PASS']:
    assert needle in multi, f'missing {needle}'
crash = (out/'crash-recovery-test.log').read_text()
for needle in ['SIGKILL','reopen_status_exit=0','reopen_verify_exit=0','post_recovery_verify=PASS','big_file_roundtrip_sha_match=PASS']:
    assert needle in crash, f'missing {needle}'
print(f'P-1-03 evidence OK: {len(steps)} public API trace steps, all assertions present')
