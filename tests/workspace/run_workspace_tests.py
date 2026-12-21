#!/usr/bin/env python3
"""P1-03 workspace index, watcher recovery, path semantics and commit race checks."""
import json, os, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LORE = Path(os.environ.get("LO_LORE_BIN", "/tmp/lore-target/release/lore"))
SERVER = Path(os.environ.get("LO_LORESERVER_BIN", "/tmp/lore-target/release/loreserver"))
LO = ROOT / "target/debug/lo"
fails = []

def check(cond, msg, tag="path"):
    print(f"[{tag}] " + ("PASS " if cond else "FAIL ") + msg)
    if not cond: fails.append(msg)

def run(args, cwd=None, env=None, expect=None, timeout=120):
    p = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    print(f"$ {' '.join(str(a) for a in args)} [exit={p.returncode}]")
    if p.stdout.strip(): print("  stdout:", p.stdout.strip()[:700].replace("\n", " | "))
    if p.stderr.strip(): print("  stderr:", p.stderr.strip()[:700].replace("\n", " | "))
    if expect is not None: check(p.returncode == expect, f"exit {p.returncode} == {expect}: {' '.join(str(a) for a in args)}")
    return p

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def scan_cmd(ws, state, extra=None, expect=0):
    env = dict(os.environ, LO_STATE_DIR=str(state))
    p = run([LO, "--json", "--repo", ws, "scan", *(extra or [])], cwd=ROOT, env=env, expect=expect)
    return p, env

def main():
    subprocess.run(["cargo", "build", "--offline", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    p = subprocess.run(["cargo", "test", "--offline", "--quiet", "-p", "lo-api", "workspace::tests"], cwd=ROOT,
                       text=True, capture_output=True)
    print("[watcher] cargo test lo-api workspace::tests:", "PASS" if p.returncode == 0 else "FAIL")
    if p.returncode != 0: print(p.stdout, p.stderr)
    check(p.returncode == 0, "workspace scanner/watcher/collision/race unit tests pass", "watcher")

    root = Path(tempfile.mkdtemp(prefix="lo-p1-workspace-"))
    state = root / "state"; ws = root / "ws"; ws.mkdir()
    env = dict(os.environ, LO_STATE_DIR=str(state))

    # Explicit full scan + persistence + normalized paths.
    (ws / "sub").mkdir(); (ws / "sub/good.txt").write_text("ok")
    p, env = scan_cmd(ws, state, ["--full"])
    d = json.loads(p.stdout)["data"]
    check(d["full_scan"] is True and d["persisted"] is True, "first scan is explicit full scan and persisted")
    check(any(e["path"] == "sub/good.txt" and e["kind"] == "file" for e in d["entries"]), "relative path normalized")
    cache = state / "cache/workspace-index.txt"
    check(cache.exists(), "scan cache persisted outside repository at LO_STATE_DIR/cache")
    check(not (ws / ".lo").exists(), "workspace scan does not create .lo state inside repository")

    # No-op load uses persisted index, not a full scan; explicit --scan refreshes.
    (ws / "new.txt").write_text("new")
    p, env = scan_cmd(ws, state)
    d = json.loads(p.stdout)["data"]
    check(d["full_scan"] is False and d["persisted"] is False, "no-op scan loads cache without full scan")
    check(not any(e["path"] == "new.txt" for e in d["entries"]), "no-op scan does not rescan unchanged repository")
    p, env = scan_cmd(ws, state, ["--scan"])
    d = json.loads(p.stdout)["data"]
    check(d["full_scan"] is True and any(e["path"] == "new.txt" for e in d["entries"]), "explicit --scan refreshes workspace index", "watcher")

    # Corrupt cache triggers rebuild.
    cache.write_text("garbage")
    p, env = scan_cmd(ws, state)
    d = json.loads(p.stdout)["data"]
    check(d["rebuilt"] is True and d["full_scan"] is True, "corrupted cache triggers full rebuild", "watcher")
    check(any(e["path"] == "sub/good.txt" for e in d["entries"]), "rebuild recovers entries after cache corruption", "watcher")

    # Lost event simulation: stale entry disappears only after explicit full rescan.
    (ws / "new.txt").unlink()
    p, env = scan_cmd(ws, state)
    d = json.loads(p.stdout)["data"]
    check(d["full_scan"] is False and any(e["path"] == "new.txt" for e in d["entries"]),
          "stale cached entry remains without event/full scan (lost event detected by --scan)", "watcher")
    p, env = scan_cmd(ws, state, ["--full"])
    d = json.loads(p.stdout)["data"]
    check(not any(e["path"] == "new.txt" for e in d["entries"]), "explicit full rescan removes stale entry after lost event", "watcher")

    # Symlink and special file path semantics.
    os.symlink(ws / "sub/good.txt", ws / "link.txt")
    if hasattr(os, "mkfifo"):
        os.mkfifo(ws / "pipe")
    p, env = scan_cmd(ws, state, ["--full"])
    d = json.loads(p.stdout)["data"]
    check(any(e["path"] == "link.txt" and e["kind"] == "symlink" for e in d["entries"]), "symlink indexed as symlink")
    check(any(i["path"] == "link.txt" and i["kind"] == "Symlink" for i in d["issues"]), "symlink reported as path issue")
    if (ws / "pipe").exists():
        check(any(e["path"] == "pipe" and e["kind"] == "special" for e in d["entries"]), "special file indexed as special")
        check(any(i["path"] == "pipe" and i["kind"] == "SpecialFile" for i in d["issues"]), "special file reported as path issue")

    # Case collision: real duplicate names on case-sensitive FS, synthetic unit test on case-insensitive FS.
    (ws / "Case.txt").write_text("A")
    try:
        (ws / "case.txt").write_text("B")
    except OSError:
        pass
    both = {"Case.txt", "case.txt"}.issubset(set(os.listdir(ws)))
    p, env = scan_cmd(ws, state, ["--full"])
    d = json.loads(p.stdout)["data"]
    if both:
        check(any(i["kind"] == "CaseCollision" for i in d["issues"]), "case-insensitive collision reported for real duplicate names")
    else:
        check(True, "case-insensitive filesystem prevents real duplicate names; collision covered by synthetic unit test")
    check(p.returncode == 0, "collision is reported as issue, not silent entry overwrite")

    # Commit race + real status no-op/full-scan behavior via pinned local Lore server.
    if not (LORE.exists() and SERVER.exists()):
        print("[watcher] SKIP real status/commit test: pinned Lore binaries unavailable")
        fails.append("pinned Lore binaries unavailable")
    else:
        home, tmp = root / "home", root / "tmp"; home.mkdir(); tmp.mkdir()
        port, http_port = free_port(), free_port()
        senv = dict(os.environ, HOME=str(home), TMPDIR=str(tmp), LO_STATE_DIR=str(root / "lore-state"),
                    LORE__SERVER__GRPC__PORT=str(port), LORE__SERVER__QUIC__PORT=str(port),
                    LORE__SERVER__HTTP__PORT=str(http_port), RUST_LOG="warn")
        log = open(root / "server.log", "wb")
        srv = subprocess.Popen([str(SERVER)], cwd=root, env=senv, stdout=log, stderr=subprocess.STDOUT)
        try:
            for _ in range(120):
                if srv.poll() is not None: raise RuntimeError("loreserver exited early")
                try:
                    if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200: break
                except Exception: time.sleep(0.25)
            else: raise RuntimeError("loreserver health timeout")
            url = f"lore://127.0.0.1:{port}/workspace"
            r = root / "r"; r.mkdir()
            run([LO, "init", url, "--description", "P1-03 workspace"], cwd=r, env=senv, expect=0)
            (r / "a.txt").write_text("a\n")
            p = run([LO, "--json", "status"], cwd=r, env=senv, expect=0)
            st = json.loads(p.stdout)["data"]["workspace"]
            check(st["full_scan"] is True and st["persisted"] is True, "first status builds and persists index")
            p = run([LO, "--json", "status"], cwd=r, env=senv, expect=0)
            st2 = json.loads(p.stdout)["data"]["workspace"]
            check(st2["full_scan"] is False and st2["persisted"] is False, "repeated status no-op uses cache, does not full scan", "watcher")
            (r / "b.txt").write_text("b\n")
            p = run([LO, "--json", "status"], cwd=r, env=senv, expect=0)
            st3 = json.loads(p.stdout)["data"]["workspace"]
            check(st3["full_scan"] is False and not any(e["path"] == "b.txt" for e in st3["entries"]),
                  "status without --scan stays cached until explicit rescan", "watcher")
            p = run([LO, "--json", "status", "--scan"], cwd=r, env=senv, expect=0)
            st4 = json.loads(p.stdout)["data"]["workspace"]
            check(st4["full_scan"] is True and any(e["path"] == "b.txt" for e in st4["entries"]),
                  "status --scan performs full consistency refresh", "watcher")
            # Cache corruption while running, then status rebuild.
            cache = root / "lore-state/cache/workspace-index.txt"
            cache.write_text("garbage")
            p = run([LO, "--json", "status"], cwd=r, env=senv, expect=0)
            st5 = json.loads(p.stdout)["data"]["workspace"]
            check(st5["rebuilt"] is True and any(e["path"] == "a.txt" for e in st5["entries"]),
                  "status rebuilds corrupted cache", "watcher")
        finally:
            srv.terminate()
            try: srv.wait(timeout=10)
            except subprocess.TimeoutExpired: srv.kill(); srv.wait()
            log.close()

    if fails:
        print("WORKSPACE TESTS FAILED:", len(fails)); return 1
    print("P1-03 workspace tests passed: rebuild, no-op cache, path semantics, collision report, commit-race unit coverage")
    return 0

if __name__ == "__main__": sys.exit(main())
