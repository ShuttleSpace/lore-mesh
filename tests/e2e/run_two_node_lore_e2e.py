#!/usr/bin/env python3
"""M5 real-Lore two-node E2E: sync, conflict resolution publication, offline recovery, bundle."""
import argparse, datetime, json, os, shutil, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVID = ROOT / "docs/phase-5/evidence/M5-TWO-NODE-LORE"


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lo", default=str(ROOT / "target/debug/lo"))
    ap.add_argument("--lore", default=None)
    ap.add_argument("--loreserver", default=None)
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()
    lo = Path(args.lo)
    if not lo.exists():
        subprocess.run(["cargo", "build", "-p", "lo-cli"], cwd=ROOT, check=True)
    lore = args.lore or ("/tmp/lore-target/release/lore" if Path("/tmp/lore-target/release/lore").exists() else shutil.which("lore"))
    loreserver = args.loreserver or ("/tmp/lore-target/release/loreserver" if Path("/tmp/lore-target/release/loreserver").exists() else shutil.which("loreserver"))
    assert lore and Path(lore).exists(), "missing lore binary (--lore)"
    assert loreserver and Path(loreserver).exists(), "missing loreserver binary (--loreserver)"

    work = Path(tempfile.mkdtemp(prefix="lo-m5-e2e-"))
    log = [f"lo={lo}", f"lore={lore}", f"loreserver={loreserver}", f"work={work}"]
    checks = []

    def record(name, ok=True):
        checks.append({"name": name, "status": "PASS" if ok else "FAIL"})

    grpc_port, http_port = free_port(), free_port()
    home, tmp = work / "home", work / "tmp"
    home.mkdir(); tmp.mkdir()
    base_env = dict(os.environ, HOME=str(home), TMPDIR=str(tmp), LO_LORE_BIN=str(lore),
                    LO_STATE_DIR=str(work / "state"),
                    LORE__SERVER__GRPC__PORT=str(grpc_port),
                    LORE__SERVER__QUIC__PORT=str(grpc_port),
                    LORE__SERVER__HTTP__PORT=str(http_port),
                    LORE__SERVER__QUIC__ENABLED="false", RUST_LOG="warn")
    server_config = work / "loreserver-config"
    server_config.mkdir()
    (server_config / "local.toml").write_text(
        "# loreserver flushes local stores asynchronously; use the shortest\n"
        "# nonzero interval so acknowledged writes are durable before crash injection.\n"
        "[immutable_store.local]\nflush_delay_seconds = 1\n\n"
        "[mutable_store.local]\nflush_delay_seconds = 1\n"
    )
    srv_log = open(work / "loreserver.log", "wb")
    srv = None

    def start_server():
        nonlocal srv
        srv = subprocess.Popen([str(loreserver), "--config", str(server_config)], cwd=work, env=base_env,
                               stdout=srv_log, stderr=subprocess.STDOUT)
        for _ in range(150):
            assert srv.poll() is None, "loreserver exited: " + (work / "loreserver.log").read_text(errors="replace")[-1500:]
            try:
                if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200:
                    break
            except Exception:
                pass
            time.sleep(0.1)
        else:
            raise AssertionError("loreserver health timeout")
        for _ in range(150):
            try:
                with socket.create_connection(("127.0.0.1", grpc_port), timeout=1):
                    return
            except OSError:
                time.sleep(0.1)
        raise AssertionError("loreserver gRPC port did not open")

    def stop_server():
        nonlocal srv
        if srv is not None and srv.poll() is None:
            srv.terminate()
            try:
                srv.wait(timeout=5)
            except subprocess.TimeoutExpired:
                srv.kill(); srv.wait(timeout=5)
        srv = None

    def run(args_list, cwd, check=True, timeout=60):
        cwd = Path(cwd)
        cwd.mkdir(parents=True, exist_ok=True)
        p = subprocess.run([str(x) for x in args_list], cwd=cwd, env=base_env,
                           text=True, capture_output=True, timeout=timeout)
        out = (p.stdout + p.stderr).strip()
        log.append(f"$ {' '.join(map(str, args_list))}\n[rc={p.returncode}]\n{out[-4000:]}")
        print(f"+ {' '.join(map(str, args_list))} (rc={p.returncode})", flush=True)
        if check and p.returncode != 0:
            raise AssertionError(f"command failed ({p.returncode}): {args_list}\n{out[-4000:]}")
        return p

    def lo_at(cwd, *argv, check=True, timeout=60):
        return run([lo, *argv], cwd, check=check, timeout=timeout)

    def lo_json(cwd, *argv, check=True):
        p = lo_at(cwd, "--json", *argv, check=check)
        return json.loads(p.stdout)["data"]

    url = f"grpc://127.0.0.1:{grpc_port}/m5-two-node"
    try:
        start_server()
        a, b = work / "node-a", work / "node-b"

        # create/commit/publish/pull/sync both directions
        lo_at(a, "init", url, "--description", "m5 two node")
        (a / "base.txt").write_text("base from A\n")
        lo_at(a, "status", "--scan")
        lo_at(a, "add", "base.txt")
        lo_at(a, "commit", "initial publish")
        p = lo_at(a, "push")
        assert "Pushed revision 1" in p.stdout, p.stdout
        lo_at(work, "--offline", "clone", url, str(b))
        assert (b / "base.txt").read_text() == "base from A\n"
        record("create_commit_publish_clone")

        (a / "a-only.txt").write_text("A update 1\n")
        lo_at(a, "status", "--scan"); lo_at(a, "add", "a-only.txt"); lo_at(a, "commit", "A publish 2"); lo_at(a, "push")
        lo_at(b, "sync")
        assert (b / "a-only.txt").read_text() == "A update 1\n"
        (b / "b-only.txt").write_text("B update 1\n")
        lo_at(b, "status", "--scan"); lo_at(b, "add", "b-only.txt"); lo_at(b, "commit", "B publish 3"); lo_at(b, "push")
        lo_at(a, "sync")
        assert (a / "b-only.txt").read_text() == "B update 1\n"
        record("two_way_sync")

        # branch merge smoke (non-conflicting)
        lo_at(a, "branch", "create", "feature")
        lo_at(a, "branch", "switch", "feature")
        (a / "feature.txt").write_text("feature branch file\n")
        lo_at(a, "status", "--scan"); lo_at(a, "add", "feature.txt"); lo_at(a, "commit", "feature change")
        lo_at(a, "branch", "switch", "main")
        lo_at(a, "merge", "feature")
        assert (a / "feature.txt").read_text() == "feature branch file\n"
        record("explicit_merge")

        # divergent edits: push conflict -> sync auto-merge -> resolve -> commit -> publish -> peer sync
        (a / "conflict.txt").write_text("base\n")
        lo_at(a, "status", "--scan"); lo_at(a, "add", "conflict.txt"); lo_at(a, "commit", "conflict base"); lo_at(a, "push")
        lo_at(b, "sync")
        (a / "conflict.txt").write_text("A side\n")
        lo_at(a, "status", "--scan"); lo_at(a, "add", "conflict.txt"); lo_at(a, "commit", "A conflict edit"); lo_at(a, "push")
        (b / "conflict.txt").write_text("B side\n")
        lo_at(b, "status", "--scan"); lo_at(b, "add", "conflict.txt"); lo_at(b, "commit", "B conflict edit")
        conflicted = lo_at(b, "push", check=False)
        combined = conflicted.stdout + conflicted.stderr
        assert conflicted.returncode == 5 and "CONFLICT" in combined, combined[-1000:]
        lo_at(b, "sync")
        markers = (b / "conflict.txt").read_text()
        assert "<<<<<<<" in markers and ">>>>>>>" in markers, markers
        lo_at(b, "resolve", "mine", "conflict.txt")
        resolved = (b / "conflict.txt").read_text()
        assert "<<<<<<<" not in resolved and ">>>>>>>" not in resolved, resolved
        lo_at(b, "commit", "resolve conflict")
        lo_at(b, "push")
        lo_at(a, "sync")
        assert (a / "conflict.txt").read_text() == resolved
        log_a = lo_at(a, "log")
        assert "resolve conflict" in (log_a.stdout + log_a.stderr) or "Revision  : 3" in (log_a.stdout + log_a.stderr)
        record("conflict_resolution_publication")

        # offline commit/push failure, recovery, acknowledged push survives abrupt crash/restart, idempotent push
        stop_server()
        (b / "offline.txt").write_text("offline recovery\n")
        lo_at(b, "--offline", "status", "--scan")
        lo_at(b, "--offline", "add", "offline.txt")
        lo_at(b, "--offline", "commit", "offline commit")
        offline_push = None
        try:
            offline_push = lo_at(b, "push", check=False, timeout=30)
        except subprocess.TimeoutExpired:
            log.append("$ lo push (offline) timed out as expected")
            offline_push = None
        assert offline_push is None or offline_push.returncode != 0, "offline push unexpectedly succeeded"
        start_server()
        lo_at(b, "push")
        lo_at(a, "sync")
        (a / "fault-ack.txt").write_text("acknowledged before crash\n")
        lo_at(a, "status", "--scan"); lo_at(a, "add", "fault-ack.txt"); lo_at(a, "commit", "fault ack commit")
        ack_push = lo_at(a, "push")
        assert "Pushed revision" in ack_push.stdout, ack_push.stdout
        log.append("fault_injection: SIGKILL loreserver after acknowledged push and configured 1s flush window")
        time.sleep(2)
        assert srv is not None
        srv.kill()
        srv.wait(timeout=5)
        start_server()
        lo_at(b, "sync")
        assert (b / "offline.txt").read_text() == "offline recovery\n"
        assert (b / "fault-ack.txt").read_text() == "acknowledged before crash\n"
        log_before = lo_at(b, "log").stdout
        lo_at(b, "push")
        log_after = lo_at(b, "log").stdout
        assert log_before == log_after, "second push changed history"
        lo_at(a, "sync")
        assert (a / "offline.txt").read_text() == "offline recovery\n"
        record("offline_recovery_and_crash_restart")
        record("idempotent_push")
        record("fault_injection_crash_restart")

        # bundle roundtrip from a real synced repo file
        bundle = work / "m5-real-repo.bundle"
        exp = lo_json(a, "bundle", "export", "--output", str(bundle), "--bundle-id", "m5-real-repo",
                      "--object", f"m5/offline.txt={a / 'offline.txt'}", "--new-head", "rev-m5")
        assert exp["exported"] and bundle.exists()
        ins = lo_json(a, "bundle", "inspect", "--input", str(bundle))
        assert ins["bundle_id"] == "m5-real-repo" and ins["objects"][0]["object_id"] == "m5/offline.txt"
        ver = lo_json(a, "bundle", "verify", "--input", str(bundle))
        assert ver["valid"] and ver["object_bytes"] == len(b"offline recovery\n")
        replica = work / "bundle-replica"; replica.mkdir()
        imp = lo_json(a, "bundle", "import", "--input", str(bundle), "--repo", str(replica),
                      "--branch", "refs/heads/main", "--new-head", "rev-m5")
        assert imp["imported"] and imp["refs_updated"] == ["refs/heads/main"]
        objs = list((replica / "objects").iterdir())
        assert len(objs) == 1 and objs[0].read_bytes() == b"offline recovery\n"
        record("bundle_roundtrip")

        EVID.mkdir(parents=True, exist_ok=True)
        (EVID / "two-node-lore-e2e.log").write_text("\n".join(log) + "\n")
        summary = {
            "schema_version": "1.0",
            "milestone": "M5-TWO-NODE-LORE",
            "status": "PASS",
            "generated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
            "lore_version": subprocess.run([str(lore), "--version"], text=True, capture_output=True).stdout.strip(),
            "loreserver_version": subprocess.run([str(loreserver), "--version"], text=True, capture_output=True).stdout.strip(),
            "transport": "grpc",
            "checks": checks,
            "evidence": "docs/phase-5/evidence/M5-TWO-NODE-LORE/two-node-lore-e2e.log",
        }
        (EVID / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
        print("M5_TWO_NODE_LORE_PASS")
        print(json.dumps(summary, indent=2))
    finally:
        stop_server()
        srv_log.close()
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
