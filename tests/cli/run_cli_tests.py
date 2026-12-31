#!/usr/bin/env python3
"""P1-04: validate CLI JSON/JSONL envelopes against JSON Schema and exit codes."""
import json, os, sqlite3, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / "target/debug/lo"
ENVELOPE = ROOT / "contracts/json-schema/errors/cli-envelope.schema.json"
DATA = ROOT / "contracts/json-schema/cli/cli-data.schema.json"
EXIT_CODES = ROOT / "contracts/json-schema/errors/exit-codes.json"
OUT = ROOT / "docs/phase-1/evidence/P1-04/json-schema-report.json"
checks, validations = [], []

def check(cond, msg):
    checks.append((bool(cond), msg))
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        raise AssertionError(msg)

class SchemaError(Exception):
    pass

class Validator:
    def __init__(self, schema_path):
        self.base = Path(schema_path).parent
        self.schema = json.loads(Path(schema_path).read_text())

    def resolve(self, ref):
        if ref.startswith("#/"):
            node = self.schema
            for part in ref[2:].split("/"):
                node = node[part.replace("~1", "/").replace("~0", "~")]
            return node, self.base, self.schema
        file_part, _, frag = ref.partition("#")
        target = (self.base / file_part).resolve()
        raw = json.loads(target.read_text())
        node = raw
        if frag:
            for part in frag.strip("/").split("/"):
                node = node[part]
        return node, target.parent, raw

    def validate(self, inst, schema=None, path="$", base=None):
        if schema is None:
            schema = self.schema
        if base is None:
            base = self.base
        if isinstance(schema, bool):
            if not schema:
                raise SchemaError(f"{path}: schema false")
            return
        if "$ref" in schema:
            node, nbase, root = self.resolve(schema["$ref"])
            saved = (self.schema, self.base)
            self.schema, self.base = root, nbase
            try:
                self.validate(inst, node, path)
            finally:
                self.schema, self.base = saved
            return
        if "oneOf" in schema:
            ok = 0
            for branch in schema["oneOf"]:
                try:
                    self.validate(inst, branch, path)
                    ok += 1
                except SchemaError:
                    pass
            if ok != 1:
                raise SchemaError(f"{path}: oneOf matched {ok} branches")
        if "const" in schema and inst != schema["const"]:
            raise SchemaError(f"{path}: expected const {schema['const']!r}, got {inst!r}")
        if "enum" in schema and inst not in schema["enum"]:
            raise SchemaError(f"{path}: {inst!r} not in enum")
        t = schema.get("type")
        if t is not None:
            allowed = t if isinstance(t, list) else [t]
            def is_type(v, name):
                return {
                    "object": isinstance(v, dict),
                    "array": isinstance(v, list),
                    "string": isinstance(v, str),
                    "integer": isinstance(v, int) and not isinstance(v, bool),
                    "number": isinstance(v, (int, float)) and not isinstance(v, bool),
                    "boolean": isinstance(v, bool),
                    "null": v is None,
                }[name]
            if not any(is_type(inst, n) for n in allowed):
                raise SchemaError(f"{path}: type {type(inst).__name__} not in {allowed}")
        if isinstance(inst, dict):
            for req in schema.get("required", []):
                if req not in inst:
                    raise SchemaError(f"{path}: missing required {req}")
            props = schema.get("properties", {})
            if schema.get("additionalProperties") is False:
                extra = set(inst) - set(props)
                if extra:
                    raise SchemaError(f"{path}: unexpected properties {sorted(extra)}")
            for k, v in inst.items():
                if k in props:
                    self.validate(v, props[k], f"{path}.{k}")
        if isinstance(inst, list) and "items" in schema:
            for i, item in enumerate(inst):
                self.validate(item, schema["items"], f"{path}[{i}]")
        if isinstance(inst, str) and "minLength" in schema and len(inst) < schema["minLength"]:
            raise SchemaError(f"{path}: shorter than {schema['minLength']}")
        if isinstance(inst, (int, float)) and not isinstance(inst, bool):
            if "minimum" in schema and inst < schema["minimum"]:
                raise SchemaError(f"{path}: below minimum {schema['minimum']}")
            if "maximum" in schema and inst > schema["maximum"]:
                raise SchemaError(f"{path}: above maximum {schema['maximum']}")

env_validator = Validator(ENVELOPE)
data_validator = Validator(DATA)
codes = json.loads(EXIT_CODES.read_text())

def run(args, expect=None, env=None, timeout=20, stdin=subprocess.DEVNULL):
    e = os.environ.copy()
    if env:
        e.update(env)
    p = subprocess.run([str(LO)] + args, env=e, stdin=stdin, text=True, capture_output=True, timeout=timeout)
    if expect is not None:
        check(p.returncode == expect, f"exit {p.returncode} == {expect}: lo {' '.join(args)}")
    return p

def parse_envelope(p, stream="stdout"):
    text = getattr(p, stream).strip()
    lines = [ln for ln in text.splitlines() if ln.strip()]
    check(len(lines) == 1, f"{stream} has exactly one JSON/JSONL envelope line for: {p.args[3:] if len(p.args) > 3 else p.args}")
    obj = json.loads(lines[0])
    env_validator.validate(obj)
    return obj

def record(name, obj, schema, p):
    data_validator.validate(obj["data"], {"$ref": f"#/definitions/{schema}"})
    validations.append({"check": name, "command": " ".join(p.args), "data_schema": schema, "exit_code": p.returncode, "valid": True})
    print(f"PASS envelope+schema ({schema}): {name}")

def main():
    subprocess.run(["cargo", "build", "--offline", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    tmp = Path(tempfile.mkdtemp(prefix="lo-p1-cli-"))
    ws = tmp / "ws"; ws.mkdir(); (ws / "a.txt").write_text("a\n")
    state = tmp / "state"
    env = {"LO_STATE_DIR": str(state)}

    # Success / schema validation for data variants.
    p = run(["--json", "version"], 0); obj = parse_envelope(p)
    check(obj["ok"] is True and obj["error"] is None, "success envelope has ok=true, error=null")
    record("version", obj, "version", p)

    p = run(["--json", "doctor"], 0); obj = parse_envelope(p)
    record("doctor", obj, "doctor", p)

    p = run(["--json", "task-status", "RUNNING"], 0); obj = parse_envelope(p)
    check(obj["data"]["terminal"] is False, "RUNNING task is non-terminal")
    record("task-status RUNNING", obj, "task_status", p)

    p = run(["--json", "task-status", "OUTCOME_UNKNOWN"], 0); obj = parse_envelope(p)
    check(obj["data"]["must_query_before_retry"] is True, "OUTCOME_UNKNOWN requires query before retry")
    record("task-status OUTCOME_UNKNOWN", obj, "task_status", p)

    p = run(["--json", "capabilities"], 0); obj = parse_envelope(p)
    record("capabilities", obj, "capabilities", p)

    p = run(["--json", "--repo", str(ws), "scan"], 0, env=env); obj = parse_envelope(p)
    record("scan", obj, "scan", p)

    (ws / ".lore").mkdir()
    (ws / ".lore" / "object.bin").write_bytes(b"l" * 256)
    (ws / "worktree.bin").write_bytes(b"w" * 128)
    p = run(["--json", "--repo", str(ws), "storage"], 0, env=env); obj = parse_envelope(p)
    storage = obj["data"]
    check(storage["measurement"] == "logical-file-bytes", "storage uses logical file byte measurement")
    check(storage["lore"]["present"] is True and storage["lore"]["bytes"] >= 256, "storage counts .lore files")
    check(storage["worktree"]["bytes"] >= 130, "storage counts worktree files excluding .lore")
    check(storage["control_state"]["scope"] == "shared" and storage["control_state"]["included_in_total"] is False,
          "shared LO_STATE_DIR state is reported but not attributed to one repository")
    check(storage["local_total_bytes"] == storage["lore"]["bytes"] + storage["worktree"]["bytes"],
          "shared storage total excludes non-attributable state DB bytes")
    with sqlite3.connect(state / "state.sqlite") as db:
        repo_row = db.execute(
            "SELECT version, state_json FROM domain_aggregates WHERE kind='repository' AND aggregate_id=?",
            (storage["repo_id"],),
        ).fetchone()
    check(repo_row is not None and repo_row[0] == storage["metadata"]["aggregate_version"], "storage metadata advances repository aggregate version")
    persisted_repo = json.loads(repo_row[1])
    check(persisted_repo["storage_usage"]["local_total_bytes"] == storage["local_total_bytes"],
          "storage usage is persisted as a repository metadata property")
    record("storage shared-state", obj, "storage_usage", p)

    dedicated_env = {"LO_STATE_DIR": "", "XDG_STATE_HOME": str(tmp / "xdg-state")}
    p = run(["--json", "--repo", str(ws), "storage"], 0, env=dedicated_env); obj = parse_envelope(p)
    dedicated = obj["data"]
    check(dedicated["control_state"]["scope"] == "repository" and dedicated["control_state"]["included_in_total"] is True,
          "per-repository state directory is attributed to the repository")
    check(dedicated["control_state"]["bytes"] > 0, "per-repository control state has measured bytes")
    check(dedicated["local_total_bytes"] == dedicated["lore"]["bytes"] + dedicated["worktree"]["bytes"] + dedicated["control_state"]["bytes"],
          "dedicated storage total includes lore, worktree and state")
    record("storage repository-state", obj, "storage_usage", p)

    custom_env = {"LO_STATE_DIR": "", "LO_STATE_DB": str(tmp / "custom.sqlite")}
    p = run(["--json", "--repo", str(ws), "storage"], 0, env=custom_env); obj = parse_envelope(p)
    custom = obj["data"]
    check(custom["control_state"]["scope"] == "custom" and custom["control_state"]["included_in_total"] is True,
          "LO_STATE_DB override is reported as an explicit custom state database")
    check(custom["control_state"]["bytes"] > 0, "custom state database has measured bytes")
    record("storage explicit-db", obj, "storage_usage", p)

    p = run(["--json", "--repo", str(ws), "task", "create", "task-cli"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "CREATED", "durable task create persists CREATED")
    record("task create", obj, "task_record", p)

    p = run(["--json", "--repo", str(ws), "task", "transition", "task-cli", "VALIDATING"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "VALIDATING", "durable task transitions to VALIDATING")
    record("task transition", obj, "task_record", p)

    p = run(["--json", "--repo", str(ws), "task", "show", "task-cli"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "VALIDATING", "durable task readback survives process restart")
    record("task show", obj, "task_record", p)

    p = run(["--json", "--repo", str(ws), "task", "list"], 0, env=env); obj = parse_envelope(p)
    check(any(t["task_id"] == "task-cli" for t in obj["data"]["tasks"]), "task list includes durable task")
    record("task list", obj, "task_list", p)

    p = run(["--json", "--repo", str(ws), "task", "cancel", "task-cli"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "CANCELLED" and obj["data"]["terminal"] is True, "durable task cancel reaches terminal state")
    record("task cancel", obj, "task_record", p)

    for job, expected in [("echo", "COMPLETED"), ("fail", "FAILED_PERMANENT"), ("unknown", "OUTCOME_UNKNOWN")]:
        tid = f"task-run-{job}"
        p = run(["--json", "--repo", str(ws), "task", "create", tid], 0, env=env)
        check(parse_envelope(p)["data"]["state"] == "CREATED", f"durable task {job} created")
        p = run(["--json", "--repo", str(ws), "task", "run", tid, job], 0, env=env); obj = parse_envelope(p)
        check(obj["data"]["state"] == expected, f"durable task run {job} reaches {expected} through host executor")
        record(f"task run {job}", obj, "task_record", p)

    p = run(["--json", "--repo", str(ws), "task", "create", "task-run-background"], 0, env=env)
    check(parse_envelope(p)["data"]["state"] == "CREATED", "background task created")
    p = run(["--json", "--repo", str(ws), "task", "run", "task-run-background", "echo", "--background"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["task_id"] == "task-run-background", "background task submission returns immediately")
    record("task run background", obj, "task_record", p)
    deadline = time.time() + 5
    state = None
    while time.time() < deadline:
        p = run(["--json", "--repo", str(ws), "task", "show", "task-run-background"], 0, env=env)
        state = parse_envelope(p)["data"]["state"]
        if state == "COMPLETED":
            break
        time.sleep(0.05)
    check(state == "COMPLETED", "background task completes through detached host worker")

    p = run(["--json", "--repo", str(ws), "task", "run", "task-run-echo", "echo"], 5, env=env)
    check(parse_envelope(p, "stderr")["error"]["code"] == "TASK_NOT_RUNNABLE", "durable task run rejects already-terminal task")

    workflow_file = tmp / "workflow.json"
    workflow_file.write_text(json.dumps({"steps": [
        {"argv": ["task", "create", "workflow-task"]},
        {"argv": ["task", "transition", "workflow-task", "VALIDATING"]},
        {"argv": ["task", "show", "workflow-task"]},
    ]}))
    p = run(["--json", "--repo", str(ws), "workflow", str(workflow_file)], 0, env=env); obj = parse_envelope(p)
    check(len(obj["data"]["steps"]) == 3 and obj["data"]["steps"][2]["result"]["state"] == "VALIDATING", "JSON workflow runs ordered CLI commands")
    record("workflow", obj, "workflow", p)
    bad_workflow = tmp / "workflow-bad.json"
    bad_workflow.write_text(json.dumps({"steps": [{"argv": ["task", "transition", "workflow-task", "BOGUS"]}]}))
    p = run(["--json", "--repo", str(ws), "workflow", str(bad_workflow)], 3, env=env)
    check(parse_envelope(p, "stderr")["error"]["code"] == "WORKFLOW_STEP_FAILED", "workflow stops at first failing step")

    aggregate_workflow = tmp / "workflow-aggregates.json"
    aggregate_workflow.write_text(json.dumps({"steps": [
        {"argv": ["conflict", "create", "cfs-wf", "rev-a", "rev-b"]},
        {"argv": ["sync-session", "create", "ss-wf", "remote-1", "replica-1", "caps-1", "policy-1", "deps-1"]},
        {"argv": ["conflict", "show", "cfs-wf"]},
    ]}))
    p = run(["--json", "--repo", str(ws), "--branch", "feature-test", "workflow", str(aggregate_workflow)], 0, env=env)
    obj = parse_envelope(p)
    wsteps = obj["data"]["steps"]
    check(wsteps[0]["result"]["state"] == "OPEN" and wsteps[1]["result"]["state"] == "PLANNED" and wsteps[2]["result"]["state"] == "OPEN", "workflow DSL persists conflict and sync aggregates")
    check(wsteps[0]["result"]["branch_id"].endswith("-feature-test") and wsteps[1]["result"]["branch_id"].endswith("-feature-test"), "workflow DSL inherits branch selection")
    with sqlite3.connect(tmp / "state" / "state.sqlite") as db:
        wrows = db.execute("SELECT kind FROM domain_aggregates WHERE aggregate_id IN ('cfs-wf','ss-wf')").fetchall()
    check(sorted(k for (k,) in wrows) == ["conflict_session", "sync_session"], "workflow DSL aggregates persist in state store")

    batch_file = tmp / "batch.json"
    batch_file.write_text(json.dumps({
        "operation_id": "batch-cli",
        "request_hash": "hash-batch-cli",
        "allow_partial": True,
        "items": [
            {"key": "batch-task-a", "payload": "VALIDATING"},
            {"key": "batch-task-b", "payload": "BOGUS"},
        ],
    }))
    p = run(["--json", "--repo", str(ws), "batch", "preview", "--input", str(batch_file)], 0, env=env); obj = parse_envelope(p)
    check(obj["data"] == {"total": 2, "executable": 2, "rejected": 0}, "batch preview counts items")
    record("batch preview", obj, "batch_preview", p)

    p = run(["--json", "--repo", str(ws), "batch", "submit", "--operation", "batch-cli", "--input", str(batch_file)], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["partial"] is True and len(obj["data"]["results"]) == 2, "batch submit persists partial results")
    record("batch submit", obj, "batch_result", p)

    p = run(["--json", "--repo", str(ws), "batch", "show", "--operation", "batch-cli"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["operation_id"] == "batch-cli" and obj["data"]["partial"] is True, "batch show replays durable result")
    record("batch show", obj, "batch_result", p)

    bad_batch = tmp / "batch-bad.json"
    bad_batch.write_text(json.dumps({
        "operation_id": "batch-cli",
        "request_hash": "different-hash",
        "allow_partial": True,
        "items": [{"key": "batch-task-a", "payload": "VALIDATING"}],
    }))
    p = run(["--json", "--repo", str(ws), "batch", "submit", "--operation", "batch-cli", "--input", str(bad_batch)], 5, env=env)
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "IDEMPOTENCY_CONFLICT", "durable batch rejects conflicting request hash")
    env_validator.validate(obj)

    p = run(["--json", "--repo", str(ws), "branch", "archive", "feature", "--dry-run"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["preview"] is True and obj["data"]["mutated"] is False, "archive --dry-run is non-mutating preview")
    record("branch archive --dry-run", obj, "archive_preview", p)

    fake_lore = tmp / "lore"
    fake_lore.write_text("#!/bin/sh\nexit 0\n")
    fake_lore.chmod(0o755)
    branch_env = dict(env, LO_LORE_BIN=str(fake_lore))
    run(["--json", "--repo", str(ws), "branch", "create", "feature-test"], 0, env=branch_env)
    run(["--json", "--repo", str(ws), "branch", "archive", "feature-test", "--confirm"], 0, env=branch_env)
    with sqlite3.connect(tmp / "state" / "state.sqlite") as db:
        row = db.execute("SELECT aggregate_id, version, state_json FROM domain_aggregates WHERE kind='branch' AND aggregate_id LIKE '%/feature-test'").fetchone()
        repo_row = db.execute("SELECT state_json FROM domain_aggregates WHERE kind='repository' AND aggregate_id=?", (row[0].split('/', 1)[0],)).fetchone() if row else None
    check(row is not None and row[1] == 2 and '"state":"ARCHIVED"' in row[2], "branch lifecycle persists through domain branch aggregate")
    check(repo_row is not None and '"state":"ACTIVE"' in repo_row[0], "branch lifecycle ensures repository aggregate exists")

    p = run(["--json", "--repo", str(ws), "--branch", "feature-test", "conflict", "create", "cfs-cli-test", "rev-local", "rev-remote", "rev-base"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "OPEN" and obj["data"]["branch_id"].endswith("-feature-test") and obj["data"]["version"] == 1, "conflict create persists open session")
    p = run(["--json", "--repo", str(ws), "conflict", "resolve", "cfs-cli-test", "merged", "rev-merged", "rule-1", "validator", "1.0", "cfg-1"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "RESOLVED" and obj["data"]["decision"]["kind"] == "MERGED" and obj["data"]["version"] == 2, "conflict resolve records decision and validator")
    p = run(["--json", "--repo", str(ws), "conflict", "publish", "cfs-cli-test"], 5, env=env); obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "CONFLICT_STATE", "merged conflict publish requires approval")
    p = run(["--json", "--repo", str(ws), "conflict", "approve", "cfs-cli-test", "approval-1"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["approval"] == "approval-1" and obj["data"]["version"] == 3, "conflict approve records approval")
    p = run(["--json", "--repo", str(ws), "conflict", "publish", "cfs-cli-test"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "PUBLISHED" and obj["data"]["published_revision"] == "rev-merged" and obj["data"]["version"] == 4, "conflict publish records published revision")
    p = run(["--json", "--repo", str(ws), "conflict", "show", "cfs-cli-test"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "PUBLISHED" and len(obj["data"]["validator"]) == 3, "conflict show reloads durable session")
    record("conflict show", obj, "conflict_session", p)
    p = run(["--json", "--repo", str(ws), "conflict", "create", "cfs-cli-cancel", "rev-local-2", "rev-remote-2"], 0, env=env); parse_envelope(p)
    p = run(["--json", "--repo", str(ws), "conflict", "cancel", "cfs-cli-cancel"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "CANCELLED" and obj["data"]["version"] == 2, "conflict cancel closes open session")
    p = run(["--json", "--repo", str(ws), "conflict", "list"], 0, env=env); obj = parse_envelope(p)
    listed = sorted(s["session_id"] for s in obj["data"]["sessions"])
    check(listed == ["cfs-cli-cancel", "cfs-cli-test", "cfs-wf"], "conflict list returns repository sessions")
    record("conflict list", obj, "conflict_list", p)
    with sqlite3.connect(tmp / "state" / "state.sqlite") as db:
        crows = db.execute("SELECT aggregate_id, version, state_json FROM domain_aggregates WHERE kind='conflict_session'").fetchall()
    check(len(crows) == 3 and any(r[0] == "cfs-cli-test" and r[1] == 4 and '"state":"PUBLISHED"' in r[2] for r in crows), "conflict lifecycle persists through conflict_session aggregate")

    p = run(["--json", "--repo", str(ws), "--branch", "feature-test", "sync-session", "create", "ss-cli-test", "remote-1", "replica-1", "caps-1", "policy-1", "deps-1", "rev-local", "rev-remote"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "PLANNED" and obj["data"]["version"] == 1 and obj["data"]["local_head"] == "rev-local" and obj["data"]["branch_id"].endswith("-feature-test"), "sync-session create persists planned session")
    p = run(["--json", "--repo", str(ws), "sync-session", "start", "ss-cli-test"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "TRANSFERRING" and obj["data"]["version"] == 2, "sync-session start enters transferring")
    for expected, state in [(3, "VERIFYING"), (4, "APPLYING"), (5, "COMPLETED")]:
        p = run(["--json", "--repo", str(ws), "sync-session", "transition", "ss-cli-test", state.lower()], 0, env=env); obj = parse_envelope(p)
        check(obj["data"]["state"] == state and obj["data"]["version"] == expected, f"sync-session transition reaches {state}")
    p = run(["--json", "--repo", str(ws), "sync-session", "transition", "ss-cli-test", "APPLYING"], 5, env=env); obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "SYNC_STATE", "sync-session rejects invalid transition")
    p = run(["--json", "--repo", str(ws), "sync-session", "show", "ss-cli-test"], 0, env=env); obj = parse_envelope(p)
    check(obj["data"]["state"] == "COMPLETED" and obj["data"]["version"] == 5, "sync-session show reloads durable session")
    record("sync-session show", obj, "sync_session", p)
    with sqlite3.connect(tmp / "state" / "state.sqlite") as db:
        srows = db.execute("SELECT aggregate_id, version, state_json FROM domain_aggregates WHERE kind='sync_session'").fetchall()
    check(len(srows) == 2 and any(r[0] == "ss-cli-test" and r[1] == 5 and '"state":"COMPLETED"' in r[2] for r in srows), "sync lifecycle persists through sync_session aggregate")

    # JSONL: same envelope shape, single line on stdout.
    p = run(["--jsonl", "version"], 0); check(p.stdout.count("\n") == 1, "jsonl stdout is one line")
    obj = parse_envelope(p); record("jsonl version", obj, "version", p)
    check(all(c["schema_version"] == "1.0" for c in [obj]), "envelope schema_version 1.0")

    # Error envelopes and exit-code mapping.
    p = run(["--json", "task-status", "BOGUS"], 3); obj = parse_envelope(p, "stderr")
    check(obj["ok"] is False and obj["error"]["category"] == "VALIDATION", "validation error envelope")
    env_validator.validate(obj)

    p = run(["--json", "--repo", str(ws), "--non-interactive", "branch", "archive", "feature"], 3, env=env)
    check(p.returncode == codes["categories"]["VALIDATION"], "non-interactive archive without confirm is exit 3")
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "CONFIRMATION_REQUIRED" and obj["error"]["retryable"] is False,
          "non-interactive archive requires confirmation, no hang")
    env_validator.validate(obj)

    p = run(["--json", "--repo", str(ws), "--non-interactive", "--force", "branch", "archive", "feature"], 3, env=env)
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "CONFIRMATION_REQUIRED", "--force does not bypass safety confirmation")
    env_validator.validate(obj)

    p = run(["--json", "--repo", str(ws), "branch", "rename", "a", "b"], 7, env=env)
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["category"] == "UNSUPPORTED", "unsupported capability maps to UNSUPPORTED")
    check(p.returncode == codes["categories"]["UNSUPPORTED"], "UNSUPPORTED exit code matches contract")
    env_validator.validate(obj)

    p = run(["--json", "nonesuch"], 3)
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "UNKNOWN_COMMAND", "unknown command error")
    env_validator.validate(obj)

    p = run(["--json", "--definitely-unknown-option", "version"], 2)
    lines = p.stderr.strip().splitlines(); check(len(lines) == 1, "parse error emits one JSON usage envelope on stderr")
    obj = json.loads(lines[0]); env_validator.validate(obj)
    check(obj["error"]["code"] == "USAGE_ERROR" and p.returncode == codes["usage"], "parse error is USAGE_ERROR exit 2")
    env_validator.validate(obj)

    # Git-style grouped, localized help.
    p = run(["--help"], 0, env={"LO_LANG": "en"})
    check("usage: lo" in p.stdout and "start a working area" in p.stdout and "work on the current change" in p.stdout,
          "help is git-style grouped with English descriptions")
    check(p.stdout.count("\n") > 20, "help is multi-line grouped output, not a one-line command list")
    check("init" in p.stdout and "Create a local Lo repository" in p.stdout, "help includes command descriptions")
    p = run(["--lang", "zh", "--help"], 0, env={"LO_LANG": "en"})
    check("用法: lo" in p.stdout and "开始工作区" in p.stdout and "创建一个本地 Lo 仓库" in p.stdout,
          "--lang zh renders grouped Chinese help")
    p = run(["--help"], 0, env={"LO_LANG": "zh_CN.UTF-8"})
    check("开始工作区" in p.stdout and "处理当前更改" in p.stdout, "LO_LANG locale selects Chinese help")
    p = run(["help", "commit"], 0, env={"LO_LANG": "en"})
    check("usage: lo commit <message>" in p.stdout and "Record staged changes" in p.stdout, "help <command> shows command usage")
    p = run(["commit", "--help"], 0, env={"LO_LANG": "zh"})
    check("用法: lo commit <message>" in p.stdout and "将暂存更改记录到仓库" in p.stdout, "<command> --help shows localized command usage")
    p = run(["--json", "--lang", "zh", "help", "init"], 0, env={"LO_LANG": "en"})
    obj = parse_envelope(p)
    check(obj["ok"] is True and obj["data"]["language"] == "zh" and "用法: lo init" in obj["data"]["usage"],
          "JSON help envelope carries localized usage and language")
    p = run(["--json", "--lang", "zh", "help", "nonesuch"], 2, env={"LO_LANG": "en"})
    obj = parse_envelope(p, "stderr")
    check(obj["error"]["code"] == "USAGE_ERROR", "unknown help topic is USAGE_ERROR")
    # Every command with subcommands exposes grouped, localized subcommand help.
    for parent, expected in [
        ("branch", "Create a branch"),
        ("fragment", "Query metadata for a fragment"),
        ("recovery", "Restore the state database"),
        ("operation", "Request cancellation"),
        ("server", "Start the local Lo Server"),
        ("bundle", "Import a Bundle"),
        ("conflict", "Create an open conflict session"),
        ("sync-session", "Create a planned sync session"),
    ]:
        p = run([parent, "--help"], 0, env={"LO_LANG": "en"})
        check("usage: lo " + parent in p.stdout and "Subcommands are:" in p.stdout and expected in p.stdout,
              f"lo {parent} --help lists grouped subcommands")
    p = run(["--lang", "zh", "help", "server"], 0, env={"LO_LANG": "en"})
    check("子命令如下：" in p.stdout and "初始化" in p.stdout and "生命周期" in p.stdout and "在前台运行 Lo Server" in p.stdout,
          "lo help server renders grouped Chinese subcommands")
    p = run(["--lang", "zh", "branch", "create", "--help"], 0, env={"LO_LANG": "en"})
    check("用法: lo branch create <name>" in p.stdout and "创建分支" in p.stdout and "选项:" in p.stdout,
          "lo branch create --help renders localized leaf subcommand usage and options")
    p = run(["--json", "--lang", "zh", "help", "server", "config", "validate"], 0, env={"LO_LANG": "en"})
    obj = parse_envelope(p)
    check(obj["ok"] is True and "用法: lo server config validate" in obj["data"]["usage"] and "校验服务器配置文件" in obj["data"]["usage"],
          "lo help can target nested subcommands and JSON carries localized usage")
    p = run(["--help"], 0, env={"LO_LANG": "en"})
    check("Run 'lo help <command> [<subcommand>]" in p.stdout,
          "top-level help points to subcommand help")

    # Contract file consistency and non-interactive safety.
    check(codes["success"] == 0 and codes["usage"] == 2, "exit-codes table success=0, usage=2")
    start = time.monotonic()
    p = run(["--json", "--repo", str(ws), "--non-interactive", "branch", "archive", "feature"], 3, env=env, timeout=5)
    elapsed = time.monotonic() - start
    check(elapsed < 5, f"non-interactive refusal returns in {elapsed:.2f}s without waiting for input")
    check(p.stdout == "", "non-interactive refusal writes nothing to stdout")

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps({
        "result": "PASS",
        "schemas": [str(ENVELOPE.relative_to(ROOT)), str(DATA.relative_to(ROOT)), str(EXIT_CODES.relative_to(ROOT))],
        "exit_codes_verified": {"success": 0, "usage": 2, "validation": 3, "unsupported": 7},
        "jsonl_verified": True,
        "non_interactive_safe": True,
        "force_does_not_bypass_confirmation": True,
        "validations": validations,
        "checks_passed": len(checks),
    }, indent=2) + "\n")
    print(f"P1-04 CLI tests passed: {len(checks)} checks, {len(validations)} schema validations")

if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"FAIL {e}", file=sys.stderr)
        sys.exit(1)
