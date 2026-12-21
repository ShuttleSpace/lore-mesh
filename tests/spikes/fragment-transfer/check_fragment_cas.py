#!/usr/bin/env python3
import json, pathlib, sys
out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else 'docs/phase-minus-1/fragment-cas')
for n in ['fragment-api-capability.json','link-closure-report.md','cas-race-test.log','transfer-resume-test.log','partition-boundary-test.log']:
    p=out/n; assert p.exists() and p.stat().st_size>0, f'missing {p}'
cap=json.loads((out/'fragment-api-capability.json').read_text())
assert cap['semantic_states']['RECEIVED']['status']=='API_GAP'
assert 'PASS' in cap['cas_support']['branch_push_cas']
link=(out/'link-closure-report.md').read_text()
for needle in ['link-add exit=0','link_closure_fresh_clone_data_bin_roundtrip=True','link-update exit=0','app small after link update: lib-v2']:
    assert needle in link, f'missing {needle}'
cas=(out/'cas-race-test.log').read_text()
assert 'cas_exactly_one_winner=True' in cas
res=(out/'transfer-resume-test.log').read_text()
for needle in ['kill=SIGKILL','resume_after_interrupt_roundtrip=True','duplicate_sync_idempotent=PASS']:
    assert needle in res, f'missing {needle}'
part=(out/'partition-boundary-test.log').read_text()
assert '"status":2,"payload":false' in part and '"remote":true,"status":3,"payload":false' in part
print('P-1-04 evidence OK')
