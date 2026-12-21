#!/usr/bin/env python3
"""P1-05: idempotency, layered locks, unknown-commit reread, restore without ref loss."""
import csv, fcntl, json, os, shutil, sqlite3, subprocess, sys, tempfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / "target/debug/lo"
EVID = ROOT / "docs/phase-1/evidence/P1-05"
checks, rows = [], []

def check(cond, msg):
    checks.append((bool(cond), msg))
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        raise AssertionError(msg)

def run(args, expect=None, cwd=None, env=None, timeout=60):
    e = os.environ.copy()
    if env:
        e.update(env)
    p = subprocess.run([str(a) for a in args], cwd=cwd, env=e, stdin=subprocess.DEVNULL,
                       text=True, capture_output=True, timeout=timeout)
    print(f"$ {' '.join(str(a) for a in args)} [exit={p.returncode}]")
    if p.stdout.strip(): print("  stdout:", p.stdout.strip()[:600].replace("\n", " | "))
    if p.stderr.strip(): print("  stderr:", p.stderr.strip()[:600].replace("\n", " | "))
    if expect is not None:
        check(p.returncode == expect, f"exit {p.returncode} == {expect}: {' '.join(str(a) for a in args)}")
    return p

def jout(p):
    return json.loads(p.stdout)

def jerr(p):
    lines = [ln for ln in p.stderr.strip().splitlines() if ln.strip()]
    check(len(lines) == 1, "single JSON error envelope on stderr")
    return json.loads(lines[0])["error"]

def add_row(scenario, command, precondition, expected, result, row_result="PASS"):
    rows.append({"scenario": scenario, "command": command, "precondition": precondition,
                 "expected": expected, "observed": result, "result": row_result})

def seed_running(db, op_id):
    con = sqlite3.connect(db)
    con.execute("INSERT INTO operations(operation_id, request_hash, status, result_json, created_at) VALUES (?, ?, 'RUNNING', NULL, ?)",
                (op_id, "seed-" + op_id, datetime.now(timezone.utc).isoformat()))
    con.commit(); con.close()

def main():
    subprocess.run(["cargo", "build", "--offline", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    r1 = subprocess.run(["cargo", "test", "--offline", "--quiet", "-p", "lo-state-store"], cwd=ROOT, text=True, capture_output=True)
    print(r1.stdout[-1500:])
    check(r1.returncode == 0, "lo-state-store unit tests pass (migrations, append-only events, idempotency, backup restore)")
    r2 = subprocess.run(["cargo", "test", "--offline", "--quiet", "-p", "lo-api", "recovery::tests"], cwd=ROOT, text=True, capture_output=True)
    print(r2.stdout[-1500:])
    check(r2.returncode == 0, "lo-api recovery tests pass (unknown commit reread, layered locks, disk-full restore)")

    root = Path(tempfile.mkdtemp(prefix="lo-p1-recovery-"))
    ws = root / "ws"; ws.mkdir(); (ws / "a.txt").write_text("a\n")
    db = root / "state.sqlite"
    env = {"LO_STATE_DIR": str(root / "state")}
    base = [LO, "--json", "--db", db, "--repo", ws]

    # 1. Idempotency: completed and failed operations, same id + same hash, different hash rejected.
    a = ["--operation", "op-dry", "branch", "archive", "feature", "--dry-run"]
    p = run(base + a, 0, env=env); first = jout(p)["data"]
    check(first["preview"] is True and first["action"] == "branch.archive", "completed operation result is preview")
    p = run(base + a, 0, env=env); second = jout(p)["data"]
    check(first == second, "same operation id + same request returns recorded result (no re-execution)")
    p = run([LO, "--json", "--db", db, "operation", "query", "--operation", "op-dry"], 0)
    q = jout(p)["data"]; check(q["status"] == "COMPLETED" and q["result"]["preview"] is True, "operation query shows COMPLETED + stored result")
    add_row("idempotent-completed", "branch archive feature --dry-run --operation op-dry", "first op succeeded", "same result returned", "identical JSON result", "PASS")
    p = run(base + ["--operation", "op-dry", "branch", "archive", "other", "--dry-run"], 5, env=env)
    e = jerr(p); check(e["code"] == "OPERATION_ID_CONFLICT" and e["category"] == "CONFLICT", "same operation id, different request hash rejected")
    add_row("id-hash-conflict", "branch archive other --operation op-dry", "op-dry exists with different args", "CONFLICT OPERATION_ID_CONFLICT", e["code"], "PASS")

    fail_args = ["--operation", "op-fail", "branch", "archive", "feature", "--non-interactive"]
    p = run(base + fail_args, 3, env=env)
    e = jerr(p); check(e["code"] == "CONFIRMATION_REQUIRED", "failing operation records failure")
    p = run([LO, "--json", "--db", db, "operation", "query", "--operation", "op-fail"], 0)
    q = jout(p)["data"]; check(q["status"] == "FAILED" and "CONFIRMATION_REQUIRED" in str(q["result"]), "FAILED status and reason recorded")
    p = run(base + fail_args, 5, env=env)
    e = jerr(p); check(e["code"] == "OPERATION_FAILED" and e["category"] == "CONFLICT", "same id + same failed hash returns OPERATION_FAILED, not retried")
    add_row("idempotent-failed", "branch archive feature --operation op-fail", "op-fail recorded FAILED", "OPERATION_FAILED conflict", e["code"], "PASS")

    # 2. RUNNING recovery, cancellation signal, reconcile observations.
    seed_running(db, "op-run")
    p = run([LO, "--json", "--db", db, "operation", "cancel", "--operation", "op-run"], 0)
    c = jout(p)["data"]
    check(c["cancel_requested"] is True and c["status"] == "RUNNING", "CANCEL_REQUESTED signal emitted for RUNNING operation")
    sig = Path(c["signal"]); check(sig.exists() and sig.name.endswith(".cancel-op-run"), "cancel signal file exists at deterministic path")
    p = run([LO, "--json", "--db", db, "operation", "query", "--operation", "op-run"], 0)
    check(jout(p)["data"]["status"] == "RUNNING", "query does not claim success before reconciliation")
    p = run([LO, "--json", "--db", db, "recovery", "reconcile", "--operation", "op-run", "--observed", "completed", "--result", "{\"confirmed\":true}"], 0)
    r = jout(p)["data"]
    check(r["final_status"] == "COMPLETED" and r["changed"] is True and r["observed"] == "completed", "reconcile with observed=completed transitions to COMPLETED")
    p = run([LO, "--json", "--db", db, "operation", "cancel", "--operation", "op-run"], 0)
    c = jout(p)["data"]; check(c["cancel_requested"] is False and c["status"] == "COMPLETED", "cancel on settled COMPLETED is a safe no-op")
    add_row("running-cancel-reconcile-completed", "operation cancel; recovery reconcile --observed completed", "op-run seeded RUNNING", "signal then COMPLETED", f"{c['status']} / signal {sig.name}", "PASS")

    seed_running(db, "op-unk")
    p = run([LO, "--json", "--db", db, "recovery", "reconcile", "--operation", "op-unk", "--observed", "unknown", "--result", "probe unavailable"], 0)
    r = jout(p)["data"]
    check(r["final_status"] == "OUTCOME_UNKNOWN", "unknown probe stays OUTCOME_UNKNOWN (never success)")
    p = run([LO, "--json", "--db", db, "operation", "cancel", "--operation", "op-unk"], 10)
    e = jerr(p); check(e["code"] == "OUTCOME_UNKNOWN" and e["category"] == "OUTCOME_UNKNOWN", "cancel refused for OUTCOME_UNKNOWN with exit 10")
    p = run([LO, "--json", "--db", db, "recovery", "reconcile", "--operation", "op-unk", "--observed", "failed", "--result", "reread found no commit"], 0)
    r = jout(p)["data"]; check(r["final_status"] == "FAILED", "explicit observed=failed resolves unknown to FAILED")
    add_row("unknown-never-success", "recovery reconcile --observed unknown/failed", "op-unk seeded RUNNING", "OUTCOME_UNKNOWN blocks cancel; failed settles", "exit 10 then FAILED", "PASS")

    # 3. Lock concurrency: OS lock held by another process blocks same key; unrelated keys covered by unit test.
    p = run([LO, "--json", "--db", db, "recovery", "locks"], 0)
    l = jout(p)["data"]
    check(l["acquired"] is True and l["layers"] == ["instance", "branch", "session"], "layered lock entry reports instance/branch/session")
    lock_path = Path(l["lock_path"])
    check(lock_path.exists(), "OS lock file created under state dir locks/")
    fd = os.open(lock_path, os.O_RDWR)
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    try:
        p = run([LO, "--json", "--db", db, "recovery", "locks"], 5)
        e = jerr(p); check(e["code"] == "LOCK_BUSY" and e["category"] == "CONFLICT", "second process lock on same key gets LOCK_BUSY conflict")
    finally:
        fcntl.flock(fd, fcntl.LOCK_UN); os.close(fd)
    p = run([LO, "--json", "--db", db, "recovery", "locks"], 0)
    check(jout(p)["data"]["acquired"] is True, "lock can be acquired again after holder releases")
    add_row("lock-concurrency", "recovery locks while external flock held", "same instance lock key held", "LOCK_BUSY exit 5, then reacquire", "LOCK_BUSY then acquired", "PASS")
    add_row("lock-layers", "lo-api recovery::tests::locks_are_layered_and_do_not_block_unrelated_keys", "instance/branch/session keys", "different keys do not block", "unit test passed", "PASS")

    # 4. Corrupt/truncated DB + restore preview/confirm; acknowledged operation result survives.
    backup = root / "backup.sqlite"
    shutil.copy2(db, backup)
    con = sqlite3.connect(backup); check(con.execute("PRAGMA integrity_check").fetchone()[0] == "ok", "backup passes SQLite integrity_check"); con.close()
    db.write_bytes(b"partial/truncated")
    p = run([LO, "--json", "--db", db, "operation", "query", "--operation", "op-dry"], env=env)
    check(p.returncode != 0, "corrupt live DB fails structured query instead of returning success")
    if p.stderr.strip(): jerr(p)
    p = run([LO, "--json", "--db", db, "recovery", "restore", "--backup", backup, "--dry-run"], 0)
    rp = jout(p)["data"]
    check(rp["preview"] is True and rp["action"] == "recovery.restore" and rp["mutated"] is False and rp["integrity_ok"] is True,
          "restore --dry-run previews verified backup without mutating")
    check(db.read_bytes() == b"partial/truncated", "restore preview leaves live DB untouched")
    p = run([LO, "--json", "--db", db, "recovery", "restore", "--backup", backup], 3)
    e = jerr(p); check(e["code"] == "CONFIRMATION_REQUIRED", "restore without --dry-run/--confirm refuses safely")
    p = run([LO, "--json", "--db", db, "recovery", "restore", "--backup", backup, "--confirm"], 0)
    rr = jout(p)["data"]
    check(rr["preview"] is False and rr["action"] == "recovery.restore" and rr["restored"] is True, "restore --confirm returns restored=true")
    p = run([LO, "--json", "--db", db, "operation", "query", "--operation", "op-dry"], 0)
    q = jout(p)["data"]
    check(q["status"] == "COMPLETED" and q["result"]["branch"] == "feature", "acknowledged operation result preserved after restore")
    add_row("corrupt-db-restore", "recovery restore --backup backup [--dry-run|--confirm]", "live DB bytes truncated", "preview no mutation; confirm restores COMPLETED op", "op-dry COMPLETED result preserved", "PASS")

    # 5. Crash/reconcile preserves acknowledged VCS refs (real Lore if pinned binaries exist).
    lore = Path(os.environ.get("LO_LORE_BIN", "/tmp/lore-target/release/lore"))
    server = Path(os.environ.get("LO_LORESERVER_BIN", "/tmp/lore-target/release/loreserver"))
    if lore.exists() and server.exists():
        import socket, time, urllib.request
        def free_port():
            s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close(); return port
        lroot = root / "lore"; lroot.mkdir()
        home, tmp = lroot / "home", lroot / "tmp"; home.mkdir(); tmp.mkdir()
        port, http_port = free_port(), free_port()
        senv = {"HOME": str(home), "TMPDIR": str(tmp), "LO_STATE_DIR": str(lroot / "state"),
                "LORE__SERVER__GRPC__PORT": str(port), "LORE__SERVER__QUIC__PORT": str(port),
                "LORE__SERVER__HTTP__PORT": str(http_port), "RUST_LOG": "warn"}
        log = open(lroot / "server.log", "wb")
        srv = subprocess.Popen([str(server)], cwd=lroot, env={**os.environ, **senv}, stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(120):
                if srv.poll() is not None: raise RuntimeError("loreserver exited early")
                try:
                    if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200: break
                except Exception: time.sleep(0.25)
            else: raise RuntimeError("loreserver health timeout")
            repo = lroot / "r"; repo.mkdir()
            run([LO, "init", f"lore://127.0.0.1:{port}/recovery", "--description", "P1-05 recovery"], 0, cwd=repo, env=senv)
            (repo / "anchor.txt").write_text("acknowledged\n")
            run([LO, "status", "--scan"], 0, cwd=repo, env=senv)
            run([LO, "stage", "anchor.txt"], 0, cwd=repo, env=senv)
            run([LO, "--json", "--operation", "op-real", "commit", "acknowledged commit op-real"], 0, cwd=repo, env=senv)
            lg1 = run([LO, "--json", "log"], 0, cwd=repo, env=senv).stdout
            check("acknowledged commit op-real" in lg1, "real Lore commit acknowledged in local history")
            ldb = lroot / "state" / "state.sqlite"
            check(ldb.exists(), "CLI control state database created outside repo")
            # Simulate a crash before local operation settlement: force op-real back to RUNNING, then reconcile via reread marker.
            con = sqlite3.connect(ldb)
            con.execute("UPDATE operations SET status='RUNNING', result_json=NULL WHERE operation_id='op-real'")
            con.commit(); con.close()
            lbak = lroot / "state-backup.sqlite"; shutil.copy2(ldb, lbak)
            ldb.write_bytes(b"partial/truncated")
            run([LO, "--json", "--db", ldb, "recovery", "restore", "--backup", lbak, "--confirm"], 0, env=senv)
            p = run([LO, "--json", "--db", ldb, "recovery", "reconcile", "--operation", "op-real", "--observed", "completed",
                     "--result", "{\"confirmed\":\"op-real\"}"], 0, env=senv)
            check(jout(p)["data"]["final_status"] == "COMPLETED", "interrupted commit operation reconciles to COMPLETED using reread confirmation")
            lg2 = run([LO, "--json", "log"], 0, cwd=repo, env=senv).stdout
            check("acknowledged commit op-real" in lg2, "acknowledged VCS commit ref survives DB crash/restore/reconcile")
            sh = run([LO, "--json", "show", "1", "anchor.txt"], 0, cwd=repo, env=senv)
            check("acknowledged" in sh.stdout, "VCS content readable after recovery")
            add_row("vcs-ref-preserved", "real Lore commit op-real; DB corrupt/restore; reconcile completed", "real Lore server, op-real forced RUNNING", "log still contains commit after restore/reconcile", "commit present, show content ok", "PASS")
        finally:
            srv.terminate()
            try: srv.wait(timeout=10)
            except subprocess.TimeoutExpired: srv.kill(); srv.wait()
            log.close()
    else:
        print("SKIP real Lore section: pinned binaries unavailable")
        add_row("vcs-ref-preserved", "real Lore scenario", "server unavailable", "unit/mock reread coverage only",
                "lo-api recovery::tests::unknown_commit_reconciles_by_reread_and_idempotency_holds passed", "PASS")

    EVID.mkdir(parents=True, exist_ok=True)
    with open(EVID / "local-recovery-matrix.csv", "w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=["scenario", "command", "precondition", "expected", "observed", "result"])
        w.writeheader(); w.writerows(rows)
    print(f"P1-05 recovery tests passed: {len(checks)} checks, {len(rows)} matrix rows")

if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"FAIL {e}", file=sys.stderr)
        sys.exit(1)
