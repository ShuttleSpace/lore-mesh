#!/usr/bin/env python3
"""P1-02 local VCS integration: real Lore public API end-to-end, multi-instance
stage isolation, offline local commit/history, and honest Unsupported/Deferred."""
import json, os, shutil, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / "target/debug/lo"
LORE = Path(os.environ.get("LO_LORE_BIN", "/tmp/lore-target/release/lore"))
SERVER = Path(os.environ.get("LO_LORESERVER_BIN", "/tmp/lore-target/release/loreserver"))
fails = []

def check(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond: fails.append(msg)

def run(args, cwd=None, env=None, expect=None, timeout=120):
    p = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    print(f"$ {' '.join(str(a) for a in args)} [exit={p.returncode}]")
    if p.stdout.strip(): print("  stdout:", p.stdout.strip()[:450].replace("\n", " | "))
    if p.stderr.strip(): print("  stderr:", p.stderr.strip()[:450].replace("\n", " | "))
    if expect is not None: check(p.returncode == expect, f"exit {p.returncode} == {expect}: {' '.join(str(a) for a in args)}")
    return p

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def main():
    subprocess.run(["cargo", "build", "--offline", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    p = subprocess.run(["cargo", "test", "--offline", "--quiet", "-p", "lo-api"], cwd=ROOT, text=True, capture_output=True)
    check(p.returncode == 0, "lo-api integration tests pass")
    if p.returncode != 0: print(p.stdout, p.stderr)

    if not (LORE.exists() and SERVER.exists()):
        print("SKIP real Lore local VCS test: pinned binaries unavailable")
        return 1 if fails else 0

    root = Path(tempfile.mkdtemp(prefix="lo-p1-localvcs-"))
    home, tmp = root / "home", root / "tmp"; home.mkdir(); tmp.mkdir()
    port, http_port = free_port(), free_port()
    env = dict(os.environ, HOME=str(home), TMPDIR=str(tmp),
               LORE__SERVER__GRPC__PORT=str(port), LORE__SERVER__QUIC__PORT=str(port),
               LORE__SERVER__HTTP__PORT=str(http_port), RUST_LOG="warn")
    local_dir = root / "local-init"; local_dir.mkdir()
    run([LO, "init", "."], cwd=local_dir, env=env, expect=0)
    check((local_dir / ".lore").is_dir(), "lo init . creates a local Lore repository in the current directory")
    local_dir2 = root / "local-init-flag"; local_dir2.mkdir()
    run([LO, "init", ".", "--offline"], cwd=local_dir2, env=env, expect=0)
    check((local_dir2 / ".lore").is_dir(), "lo init . --offline is accepted")

    log = open(root / "server.log", "wb")
    srv = subprocess.Popen([str(SERVER)], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(120):
            if srv.poll() is not None: raise RuntimeError("loreserver exited early")
            try:
                if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200: break
            except Exception: time.sleep(0.25)
        else: raise RuntimeError("loreserver health timeout")
        url = f"lore://127.0.0.1:{port}/local-vcs"
        r1, r2 = root / "r1", root / "r2"; r1.mkdir()
        run([LO, "init", url, "--description", "P1-02 local vcs"], cwd=r1, env=env, expect=0)
        (r1 / "base.txt").write_text("base\n")
        (r1 / "one.txt").write_text("one\n")
        run([LO, "status", "--scan"], cwd=r1, env=env, expect=0)
        run([LO, "stage", "base.txt", "one.txt"], cwd=r1, env=env, expect=0)
        run([LO, "commit", "base commit"], cwd=r1, env=env, expect=0)
        run([LO, "push"], cwd=r1, env=env, expect=0)
        run([LO, "clone", url, "r2"], cwd=root, env=env, expect=0)
        sh = run([LO, "show", "1", "base.txt", "--json"], cwd=r1, env=env, expect=0)
        check(json.loads(sh.stdout)["data"]["content"] == "base\n", "show reads revision content via Lore public API")

        run([LO, "branch", "create", "feature"], cwd=r1, env=env, expect=0)
        run([LO, "branch", "switch", "feature"], cwd=r1, env=env, expect=0)
        run([LO, "branch", "list"], cwd=r1, env=env, expect=0)
        p = run([LO, "branch", "archive", "feature"], cwd=r1, env=env, expect=3)
        check("CONFIRMATION_REQUIRED" in p.stderr, "archive without confirmation refuses safely")
        p = run([LO, "branch", "archive", "feature", "--dry-run"], cwd=r1, env=env, expect=0)
        check(json.loads(p.stdout)["preview"] is True, "archive dry-run previews without mutation")
        run([LO, "branch", "switch", "main"], cwd=r1, env=env, expect=0)
        run([LO, "branch", "archive", "feature", "--confirm"], cwd=r1, env=env, expect=0)
        # Multi-instance: staging/worktree must be isolated before sync.
        (r1 / "r1-only.txt").write_text("r1\n")
        (r2 / "r2-only.txt").write_text("r2\n")
        run([LO, "status", "--scan"], cwd=r1, env=env, expect=0)
        run([LO, "stage", "r1-only.txt"], cwd=r1, env=env, expect=0)
        run([LO, "status", "--scan"], cwd=r2, env=env, expect=0)
        run([LO, "stage", "r2-only.txt"], cwd=r2, env=env, expect=0)
        s1 = json.loads(run([LO, "--json", "status"], cwd=r1, env=env, expect=0).stdout)["data"]["vcs"]["stdout"]
        s2 = json.loads(run([LO, "--json", "status"], cwd=r2, env=env, expect=0).stdout)["data"]["vcs"]["stdout"]
        check("r1-only.txt" in s1 and "r2-only.txt" not in s1, "instance r1 stage excludes r2 changes")
        check("r2-only.txt" in s2 and "r1-only.txt" not in s2, "instance r2 stage excludes r1 changes")
        check(not (r1 / "r2-only.txt").exists() and (r2 / "r2-only.txt").exists(), "instance worktrees isolated")


    finally:
        srv.terminate()
        try: srv.wait(timeout=10)
        except subprocess.TimeoutExpired: srv.kill(); srv.wait()
        log.close()

    # Server is now offline: local commit, diff, history and show must still work.
    (r1 / "offline.txt").write_text("offline-local\n")
    run([LO, "status", "--scan"], cwd=r1, env=env, expect=0)
    run([LO, "stage", "offline.txt"], cwd=r1, env=env, expect=0)
    run([LO, "commit", "offline local commit"], cwd=r1, env=env, expect=0)
    lg = run([LO, "log", "--json"], cwd=r1, env=env, expect=0)
    check("offline local commit" in lg.stdout and "base commit" in lg.stdout, "offline history includes local and base commits")
    df = run([LO, "diff", "--json"], cwd=r1, env=env, expect=0)
    check(df.returncode == 0, "offline diff works")
    # Honest gaps and branch identity operations.
    for cmd in [["branch", "rename", "main", "x"], ["branch", "copy", "main", "x"], ["branch", "delete", "main"],
                ["merge", "main"], ["rebase", "main"], ["cherry-pick", "1"], ["revert", "1"]]:
        p = run([LO, "--json", *cmd, "--repo", r1], cwd=ROOT, env=env, expect=7)
        if p.stderr.strip():
            e = json.loads(p.stderr)["error"]
            check(e["code"] == "UNSUPPORTED_CAPABILITY", f"{' '.join(cmd)} returns UNSUPPORTED_CAPABILITY")
        else: check(False, f"{' '.join(cmd)} returned no structured error")
    if fails:
        print("LOCAL VCS TESTS FAILED:", len(fails)); return 1
    print("P1-02 local VCS tests passed: e2e, multi-instance isolation, offline commit/history, unsupported/deferred honesty")
    return 0

if __name__ == "__main__": sys.exit(main())
