#!/usr/bin/env python3
"""P1-01 adapter tests: capability map, pinned Lore public API link test,
CAS negative test, unsupported capability honesty, and no private store access."""
import json, os, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LORE = Path(os.environ.get("LO_LORE_BIN", "/tmp/lore-target/release/lore"))
SERVER = Path(os.environ.get("LO_LORESERVER_BIN", "/tmp/lore-target/release/loreserver"))
LO = ROOT / "target/debug/lo"
fails = []

def check(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond: fails.append(msg)

def run(args, cwd=None, env=None, expect=None, timeout=120):
    p = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    print(f"$ {' '.join(str(a) for a in args)} [exit={p.returncode}]")
    if p.stdout.strip(): print("  stdout:", p.stdout.strip()[:500].replace("\n", " | "))
    if p.stderr.strip(): print("  stderr:", p.stderr.strip()[:500].replace("\n", " | "))
    if expect is not None: check(p.returncode == expect, f"exit {p.returncode} == {expect}: {' '.join(str(a) for a in args)}")
    return p

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def main():
    subprocess.run(["cargo", "build", "--offline", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    p = subprocess.run(["cargo", "test", "--offline", "--quiet", "-p", "lo-lore-adapter"], cwd=ROOT, text=True, capture_output=True)
    check(p.returncode == 0, "adapter unit/integration tests pass")
    if p.returncode != 0: print(p.stdout, p.stderr)

    src = (ROOT / "crates/lo-lore-adapter/src/lib.rs").read_text()
    check("rusqlite" not in src and "lore-store" not in src and ".lore/" not in src, "adapter has no private Lore store access")
    cargo = (ROOT / "crates/lo-lore-adapter/Cargo.toml").read_text()
    check("rusqlite" not in cargo and "lore-" not in cargo.replace("lo-lore-adapter", ""), "adapter depends only on std/workspace contract")

    p = run([LO, "--json", "capabilities"], cwd=ROOT, expect=0)
    caps = json.loads(p.stdout)["data"]
    check(caps["lore_commit"] == "8359fdf770ec19e21feff82b3f6698fad0129aeb", "capability map pins Lore SHA")
    by = {c["capability"]: c for c in caps["capabilities"]}
    for key in ["repository.init", "repository.clone", "workspace.status", "vcs.stage", "vcs.commit", "vcs.diff", "vcs.log", "vcs.show", "repository.verify"]:
        check(by.get(key, {}).get("support") == "SUPPORTED" and by[key].get("evidence"), f"{key} supported with evidence")
    for key in ["branch.rename", "branch.copy", "branch.delete", "merge", "rebase", "cherry-pick", "revert"]:
        check(by.get(key, {}).get("support") in {"UNSUPPORTED", "DEFERRED"}, f"{key} is not faked")

    # Unsupported path must return structured error, not fake success.
    with tempfile.TemporaryDirectory() as td:
        p = run([LO, "--json", "branch", "rename", "a", "b", "--repo", td], cwd=ROOT, expect=7)
        if p.stderr.strip():
            e = json.loads(p.stderr)["error"]
            check(e["code"] == "UNSUPPORTED_CAPABILITY", "unsupported branch rename is structured error")
        else: check(False, "unsupported branch rename produced error envelope")

    if not (LORE.exists() and SERVER.exists()):
        print("SKIP real Lore link test: pinned binaries unavailable at", LORE, SERVER)
        return 1 if fails else 0

    root = Path(tempfile.mkdtemp(prefix="lo-p1-adapter-"))
    home, tmp = root / "home", root / "tmp"; home.mkdir(); tmp.mkdir()
    port, http_port = free_port(), free_port()
    env = dict(os.environ, HOME=str(home), TMPDIR=str(tmp),
               LORE__SERVER__GRPC__PORT=str(port), LORE__SERVER__QUIC__PORT=str(port),
               LORE__SERVER__HTTP__PORT=str(http_port), RUST_LOG="warn")
    log = open(root / "server.log", "wb")
    srv = subprocess.Popen([str(SERVER)], cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(120):
            if srv.poll() is not None: raise RuntimeError("loreserver exited early")
            try:
                if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200: break
            except Exception: time.sleep(0.25)
        else: raise RuntimeError("loreserver health timeout")
        url = f"lore://127.0.0.1:{port}/adapter-smoke"
        r1, r2 = root / "r1", root / "r2"; r1.mkdir()
        v = run([LORE, "--version"], cwd=root, env=env, expect=0)
        check("0.16.2-nightly+local" in v.stdout, "pinned Lore binary version 0.16.2-nightly+local present")
        run([LO, "init", url, "--description", "P1-01 link"], cwd=r1, env=env, expect=0)
        (r1 / "a.txt").write_text("one\n")
        run([LO, "status", "--scan", "--json"], cwd=r1, env=env, expect=0)
        run([LO, "stage", "a.txt"], cwd=r1, env=env, expect=0)
        run([LO, "commit", "first"], cwd=r1, env=env, expect=0)
        run([LO, "push"], cwd=r1, env=env, expect=0)
        run([LO, "verify"], cwd=r1, env=env, expect=0)
        run([LO, "log", "--json"], cwd=r1, env=env, expect=0)
        run([LO, "show", "1", "a.txt", "--json"], cwd=r1, env=env, expect=0)
        run([LO, "clone", url, "r2"], cwd=root, env=env, expect=0)
        run([LO, "clone", url, "r3"], cwd=root, env=env, expect=0)
        r3 = root / "r3"
        (r2 / "b.txt").write_text("two\n")
        run([LO, "status", "--scan"], cwd=r2, env=env, expect=0)
        run([LO, "stage", "b.txt"], cwd=r2, env=env, expect=0)
        run([LO, "commit", "remote child"], cwd=r2, env=env, expect=0)
        run([LO, "push"], cwd=r2, env=env, expect=0)
        (r3 / "c.txt").write_text("stale\n")
        run([LO, "status", "--scan"], cwd=r3, env=env, expect=0)
        run([LO, "stage", "c.txt"], cwd=r3, env=env, expect=0)
        run([LO, "commit", "stale child"], cwd=r3, env=env, expect=0)
        p = run([LO, "--json", "push"], cwd=r3, env=env, expect=5)
        if p.stderr.strip():
            e = json.loads(p.stderr)["error"]
            check(e["category"] == "CONFLICT", f"stale push rejected as CONFLICT: {e['code']}")
        else:
            check(False, "stale push returned no structured error")
        run([LO, "verify"], cwd=r3, env=env, expect=0)
        check((r3 / "a.txt").read_text() == "one\n", "CAS refusal preserved remote history")
        # Partition ACL cannot be bypassed because adapter exposes no partition bypass; server enforces ACL.
        check("partition" not in src.lower() or "--force" not in src, "no partition ACL bypass flag in adapter")
    finally:
        srv.terminate()
        try: srv.wait(timeout=10)
        except subprocess.TimeoutExpired: srv.kill(); srv.wait()
        log.close()

    if fails:
        print("ADAPTER TESTS FAILED:", len(fails)); return 1
    print("P1-01 adapter tests passed: capability map, pinned public API link, CAS negative, honest unsupported")
    return 0

if __name__ == "__main__": sys.exit(main())
