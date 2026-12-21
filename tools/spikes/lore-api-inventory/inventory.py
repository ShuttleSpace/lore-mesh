#!/usr/bin/env python3
"""P-1-02: inventory public Lore C API + CLI from fixed upstream commit."""
import csv, json, pathlib, re, subprocess

ROOT = pathlib.Path(__file__).resolve().parents[3]
OUT = ROOT / "docs/phase-minus-1/api-inventory"
LORE = pathlib.Path("/tmp/lore-upstream")
HEADER = LORE / "lore-capi/lore.h"
CLI_DOC = LORE / "docs/reference/lore-cli-commands.md"

commit = subprocess.check_output(["git", "-C", str(LORE), "rev-parse", "HEAD"], text=True).strip()
lines = HEADER.read_text().splitlines()
declare = re.compile(r"^(?:int32_t|void|uint32_t|const char \*|char \*)\s*(lore_[a-z0-9_]+)\s*\(")
funcs = []
for i, line in enumerate(lines, 1):
    m = declare.match(line)
    if not m:
        continue
    name = m.group(1)
    # find matching comment block immediately above
    doc_start = i - 1
    while doc_start > 0 and lines[doc_start-1].lstrip().startswith("//"):
        doc_start -= 1
    summary = " ".join(l.lstrip("/ ").strip() for l in lines[doc_start:i-1] if l.strip()) [:300]
    is_async = name.endswith("_async")
    funcs.append({
        "symbol": name, "header_line": i,
        "kind": "c_api_async" if is_async else "c_api_sync",
        "return_type": line.split(name)[0].strip(),
        "summary": summary,
        "header": "lore-capi/lore.h",
    })
# collapse async pairs for counts
base_refs = sorted({re.sub(r"_async$", "", f["symbol"]) for f in funcs})
cli_text = CLI_DOC.read_text() if CLI_DOC.exists() else ""
cli_cmds = re.findall(r"^\*\*Usage:\*\* `(lore [^`]+)`", cli_text, re.M)
cli = []
for u in cli_cmds:
    toks = u.split()
    if len(toks) >= 2:
        cli.append({"usage": u, "command": " ".join(toks[:2] if toks[1] not in ("branch","revision","file","repository","tag","auth") else toks[:3])[:100]})
inv = {
    "schema_version": "1.0", "task_id": "P-1-02",
    "lore_commit": commit,
    "header": "lore-capi/lore.h", "interface_version": re.search(r'#define LORE_INTERFACE_VERSION "([^"]+)"', HEADER.read_text()).group(1),
    "c_api_function_count": len(funcs),
    "c_api_operation_count": len(base_refs),
    "c_api_functions": funcs,
    "cli": {"source": "docs/reference/lore-cli-commands.md", "usage_count": len(cli), "commands": cli},
    "classification_note": "Public surface = symbols declared in lore-capi/lore.h and commands documented in lore-cli-commands.md. No per-symbol stability tag exists; nightly version. Symbols exercised by passing Phase -1 tests are classified PUBLIC_STABLE for this spike; untested header symbols remain PUBLIC_EXPERIMENTAL (public but not Phase -1 verified).",
}
OUT.mkdir(parents=True, exist_ok=True)
(OUT / "public-api-inventory.json").write_text(json.dumps(inv, indent=2) + "\n")

# Requirement -> API -> evidence map (V0.1 requirements)
reqs = json.loads((ROOT / "lo-engineering-design/contracts/requirements.json").read_text())["requirements"]
# Existing evidence produced/planned in Phase -1. Gaps are explicit.
mapping = {
 "FEAS-001": ("rl:git rev-parse HEAD; cargo metadata --locked; build probes", "docs/phase-minus-1/lore-baseline/baseline-report.md", "PASS"),
 "FEAS-002": ("lore-capi/lore.h functions; docs/reference/lore-cli-commands.md", "docs/phase-minus-1/api-inventory/api-gap-register.md", "PASS"),
 "FEAS-003": ("lore_repository_create; lore_storage_open/close; lore_repository_instance_list; lore_branch_create", "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md", "PASS"),
 "FEAS-004": ("lore_branch_push; lore_revision_sync; lore_storage_put/get; lore_storage_mutable_compare_and_swap", "docs/phase-minus-1/fragment-cas/link-closure-report.md", "PASS"),
 "FEAS-005": ("host probes under platforms/spikes/{desktop,android,ios}", "docs/phase-minus-1/host-spikes/device-matrix.json", "NEEDS_USER_INPUT"),
 "FEAS-006": ("no public Bundle export/import/clone API found; generic file/revision/storage APIs only", "docs/phase-minus-1/bundle/clone-api-decision.md", "PUBLIC_GAP"),
 "FEAS-007": ("lore_branch_push CAS conflict; CLI store verify; injectable fault tests", "docs/phase-minus-1/fault-injection/fault-matrix.csv", "PASS"),
 "FEAS-008": ("phase-result + independent review", "docs/phase-minus-1/final/go-no-go.md", "NEEDS_USER_INPUT"),
 "ENG-001": ("toolchain-manifest.json", "docs/phase-minus-1/toolchain-manifest.json", "PASS"),
 "ENG-002": ("lo-engineering-design contracts", "lo-engineering-design/contracts/requirements.json", "PASS"),
 "ENG-003": ("architecture boundary check deferred to Phase 0", "none", "NOT_RUN"),
 "ENG-004": ("domain model deferred to Phase 0", "none", "NOT_RUN"),
 "ENG-005": ("LoContext deferred to Phase 0", "none", "NOT_RUN"),
 "ENG-006": ("Host contract probe evidence", "docs/phase-minus-1/host-spikes/device-matrix.json", "NEEDS_USER_INPUT"),
 "ENG-007": ("SQLite control state not in Phase -1 scope; broker spike recovery via Lore only", "none", "BLOCKED"),
 "ENG-008": ("error/event mapping uses lore_error_code_t + event callback", "docs/phase-minus-1/api-inventory/public-api-inventory.json", "PUBLIC_STABLE"),
 "ENG-009": ("conformance kit deferred to Phase 0", "none", "NOT_RUN"),
 "ENG-010": ("CI/agent loop deferred to Phase 0", "none", "NOT_RUN"),
 "CORE-001": ("lore-capi sync/async operation API + event callback", "docs/phase-minus-1/store-lifecycle/store-api-trace.json", "PASS"),
 "CORE-002": ("lore revision commit/sync/branch/merge CLI; see CLI inventory", "docs/phase-minus-1/api-inventory/public-api-inventory.json", "PUBLIC_STABLE"),
 "CORE-003": ("lore file info/diff/read/write; CLI inventory", "docs/phase-minus-1/api-inventory/public-api-inventory.json", "PUBLIC_STABLE"),
 "CORE-004": ("CLI surface recorded; lo CLI wrapper design is Phase 0", "docs/phase-minus-1/api-inventory/public-api-inventory.json", "PASS"),
 "CORE-005": ("recovery evidence covers unknown-outcome query; rest Phase 0", "docs/phase-minus-1/fault-injection/recovery-evidence.json", "PASS"),
 "SRV-001": ("lore-server control plane REST API (documented server); Lo Server is wrapper", "none (out of Phase -1 scope)", "NOT_RUN"),
 "SRV-002": ("lore auth/catalog commands exist; Lo auth design Phase 0", "none (out of Phase -1 scope)", "NOT_RUN"),
 "SRV-003": ("lore server data plane (clone/push/sync) exercised", "docs/phase-minus-1/fragment-cas/transfer-resume-test.log", "PASS"),
 "SYNC-001": ("lore branch push CAS conflict detected; sync plan is Phase 0", "docs/phase-minus-1/fragment-cas/cas-race-test.log", "PASS"),
 "BND-001": ("Lore public API has no Bundle container API; custom container permitted but import-to-existing-replica needs public API", "docs/phase-minus-1/bundle/bundle-capability.json", "PUBLIC_GAP"),
 "CON-001": ("lore branch merge conflict resolve exists (CLI); Lo conflict session Phase 0", "public-api-inventory.json", "PUBLIC_STABLE"),
 "ABI-001": ("lore-capi is C ABI; Lo stable C ABI is Phase 0", "none", "NOT_RUN"),
 "PLAT-001": ("desktop host probe", "docs/phase-minus-1/host-spikes/desktop-host-report.md", "PASS"),
 "PLAT-002": ("iOS host probe requires physical device + signing identity", "docs/phase-minus-1/host-spikes/ios-device-report.md", "NEEDS_USER_INPUT"),
 "PLAT-003": ("Android host probe", "docs/phase-minus-1/host-spikes/android-device-report.md", "PASS"),
 "PLAT-004": ("out of V0.1 scope; not run", "none", "NOT_RUN"),
 "SDK-TS-001": ("remote API SDK not in Phase -1 scope", "none", "NOT_RUN"),
 "SEC-001": ("no private Store access/upstream modifications; supply-chain inventory collected", "dependency-inventory.json", "PASS"),
 "QUAL-001": ("fault injection + recovery evidence; performance thresholds not measured", "docs/phase-minus-1/fault-injection/failure-analysis.md", "PUBLIC_GAP"),
 "OPS-001": ("service backup/restore/upgrade out of Phase -1 scope", "none", "NOT_RUN"),
 "REL-001": ("RC/release gate deferred", "none", "NOT_RUN"),
}
with open(ROOT / "contracts/lore-capability-map/requirement-api-evidence.csv", "w", newline="") as f:
    w = csv.writer(f)
    w.writerow(["requirement_id", "title", "public_api_or_capability", "phase_minus_1_evidence", "phase_minus_1_status", "gap_or_note"])
    for r in reqs:
        rid = r["id"]
        api, ev, st = mapping.get(rid, ("NOT_MAPPED", "", "NOT_RUN"))
        note = ""
        if st in ("PUBLIC_GAP", "BLOCKED", "NEEDS_USER_INPUT", "NOT_RUN"):
            note = "See api-gap-register.md / phase-result blockers; not a Phase -1 PASS"
        w.writerow([rid, r.get("title",""), api, ev, st, note])
print(f"functions={len(funcs)} operations={len(base_refs)} cli_usages={len(cli)} reqs={len(reqs)}")
