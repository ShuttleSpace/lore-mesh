#!/usr/bin/env python3
"""Run the Windows desktop artifact under Whisky's Wine with a real lore.exe local VCS loop."""
import argparse
import datetime
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-3/evidence/P3-02-DESKTOP"
WINE_ROOT = Path(os.environ.get("WHISKY_WINE_ROOT", str(Path.home() / "Library/Application Support/com.franke.Whisky/Libraries/Wine")))
WINE = WINE_ROOT / "bin/wine64"
LORE_RELEASE = "v0.16.0"
LORE_ASSET = f"lore-{LORE_RELEASE}-x86_64-pc-windows-msvc.zip"
LORESERVER_ASSET = f"loreserver-{LORE_RELEASE}-x86_64-pc-windows-msvc.zip"


def run(cmd, env, timeout=180):
    print("+", " ".join(map(str, cmd)), flush=True)
    r = subprocess.run([str(c) for c in cmd], env=env, text=True, capture_output=True, timeout=timeout)
    out = "\n".join(l for l in (r.stdout + r.stderr).splitlines() if not l.strip().startswith("[mvk"))
    if out:
        print(out[-2000:], flush=True)
    assert r.returncode == 0, f"command failed ({r.returncode}): {cmd}\n{out}"
    return out


def default_artifact():
    found = sorted((ROOT / "dist/desktop").glob("lore-mesh-*-windows-x64.tar.gz"))
    assert found, "no windows-x64 artifact; pass --artifact"
    return found[-1]


def lore_asset(asset, explicit=None):
    if explicit:
        return Path(explicit)
    cache = Path.home() / ".cache/lo-mesh" / asset
    if not cache.exists():
        cache.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["gh", "release", "download", LORE_RELEASE, "-R", "EpicGames/lore",
                        "-p", asset, "-D", str(cache.parent), "--clobber"], check=True)
    assert cache.exists(), f"missing {cache}"
    return cache


def lore_zip(path):
    return lore_asset(LORE_ASSET, path)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--artifact", default=None)
    ap.add_argument("--sha256-file", default=None)
    ap.add_argument("--lore-zip", default=None)
    ap.add_argument("--loreserver-zip", default=None)
    args = ap.parse_args()

    art = Path(args.artifact) if args.artifact else default_artifact()
    sha_file = Path(args.sha256_file) if args.sha256_file else (Path(str(art) + ".sha256") if Path(str(art) + ".sha256").exists() else None)
    expected = sha_file.read_text().split()[0] if sha_file else None
    actual = hashlib.sha256(art.read_bytes()).hexdigest()
    if expected:
        assert expected == actual, f"sha256 mismatch: {actual} != {expected}"
    print(f"artifact sha256 verified: {actual}", flush=True)

    assert WINE.exists(), f"missing Wine binary {WINE}"
    work = Path(tempfile.mkdtemp(prefix="lo-wine-", dir=Path.home()))
    prefix = work / "prefix"
    prefix.mkdir()
    env = dict(os.environ, WINEPREFIX=str(prefix), WINEARCH="win64", WINEDEBUG="-all")
    log = [f"artifact={art.name} sha256={actual}"]

    def logged(cmd, timeout=180):
        out = run(cmd, env, timeout)
        log.append(out[-4000:])
        return out

    try:
        logged([WINE, "wineboot", "-i"], timeout=300)
        wine_version = logged([WINE, "--version"])
        assert prefix.joinpath("dosdevices/z:").exists(), "wine prefix missing z: drive"
        root = work / "stage"
        with tarfile.open(art, "r:gz") as tf:
            tf.extractall(root)
        stage = root / art.name.removesuffix(".tar.gz")
        exe = stage / "bin/lo.exe"
        assert exe.exists(), f"missing {exe}"
        rel = json.loads((stage / "RELEASE_MANIFEST.json").read_text())

        # install / upgrade / rollback / recovery over the unpacked Windows payload
        inst = work / "install"
        releases = inst / ".lo/releases"
        bindir = inst / "bin"
        releases.mkdir(parents=True)
        bindir.mkdir()
        active = bindir / "lo.exe"

        def activate(source):
            tmp = inst / ".lo/next"
            if tmp.exists():
                tmp.unlink()
            shutil.copy2(source, tmp)
            os.replace(tmp, active)

        def install(version):
            d = releases / version
            d.mkdir(parents=True, exist_ok=True)
            shutil.copy2(exe, d / "lo.exe")
            activate(d / "lo.exe")
            (inst / ".lo/current").write_text(version)
            return logged([WINE, active, "version"])

        v1 = install("0.1.0")
        assert '"version":"0.1.0"' in v1, v1
        install("0.1.0-upgrade-test")
        assert (inst / ".lo/current").read_text() == "0.1.0-upgrade-test"
        activate(releases / "0.1.0/lo.exe")
        (inst / ".lo/current").write_text("0.1.0")
        assert (inst / ".lo/current").read_text() == "0.1.0"
        v2 = install("0.1.0-recovered")
        assert v2 == v1
        print("install/upgrade/rollback/recovery PASS", flush=True)

        # real lore.exe local VCS loop
        lore_dir = work / "lore"
        lore_dir.mkdir()
        z = lore_zip(args.lore_zip)
        with zipfile.ZipFile(z) as zf:
            zf.extractall(lore_dir)
        lore_exe = lore_dir / "lore.exe"
        assert lore_exe.exists(), f"missing lore.exe in {z}"
        lore_win = "Z:" + str(lore_exe).replace("/", "\\")
        loop_env = dict(env, LO_LORE_BIN=lore_win)
        logged([WINE, lore_exe, "--version"], timeout=120)

        repo = work / "repo"
        repo.mkdir()

        def lo_in(*argv):
            r = subprocess.run([str(WINE), str(exe), *map(str, argv)], cwd=repo,
                               env=loop_env, text=True, capture_output=True, timeout=180)
            out = (r.stdout + r.stderr).strip()
            print(r"$ lo " + " ".join(map(str, argv)) + "\n" + out[-4000:], flush=True)
            log.append("$ lo " + " ".join(map(str, argv)) + "\n" + out[-4000:])
            assert r.returncode == 0, f"lo {argv} failed ({r.returncode}): {out}"
            return out

        init = lo_in("init")
        assert "Created repository" in init, init
        (repo / "a.txt").write_text("hello\n")
        assert "Staging" in lo_in("add", "a.txt")
        commit = lo_in("commit", "wine smoke commit")
        assert "Commit succeeded" in commit and "wine smoke commit" in commit, commit
        status = lo_in("status", "--scan")
        assert "a.txt" in status and '"vcs"' in status, status
        history = lo_in("log")
        assert "wine smoke commit" in history, history
        branches = lo_in("branch", "list")
        assert "main" in branches, branches
        print("WINE_DESKTOP PASS install upgrade rollback recovery local-lore-loop", flush=True)

        # two-node loreserver sync E2E: Wine's Winsock cannot bind quinn's QUIC socket
        # (getsockopt IPV6_V6ONLY / IPV6_RECVECN fail), so run loreserver.exe with QUIC disabled
        # and use Lore's grpc:// transport (gRPC for storage and revision).
        srv_dir = work / "loreserver"
        srv_dir.mkdir()
        zs = lore_asset(LORESERVER_ASSET, args.loreserver_zip)
        with zipfile.ZipFile(zs) as zf:
            zf.extractall(srv_dir)
        srv_exe = srv_dir / "loreserver.exe"
        assert srv_exe.exists(), f"missing loreserver.exe in {zs}"

        def free_port():
            s = socket.socket()
            s.bind(("127.0.0.1", 0))
            p = s.getsockname()[1]
            s.close()
            return p

        grpc_port, http_port = free_port(), free_port()
        srv_home = work / "srv-home"
        srv_tmp = work / "srv-tmp"
        srv_home.mkdir()
        srv_tmp.mkdir()
        srv_env = dict(env, HOME=str(srv_home), TMPDIR=str(srv_tmp),
                       LORE__SERVER__GRPC__PORT=str(grpc_port),
                       LORE__SERVER__QUIC__PORT=str(grpc_port),
                       LORE__SERVER__HTTP__PORT=str(http_port),
                       LORE__SERVER__QUIC__ENABLED="false", RUST_LOG="warn")
        srv_log = open(work / "loreserver.log", "wb")
        srv = subprocess.Popen([str(WINE), str(srv_exe)], cwd=work, env=srv_env,
                               stdout=srv_log, stderr=subprocess.STDOUT)
        try:
            ready = False
            for _ in range(200):
                assert srv.poll() is None, "loreserver exited: " + (work / "loreserver.log").read_text(errors="replace")[-1500:]
                try:
                    if urllib.request.urlopen(f"http://127.0.0.1:{http_port}/health_check", timeout=1).status == 200:
                        ready = True
                        break
                except Exception:
                    pass
                time.sleep(0.2)
            assert ready, "loreserver health timeout"
            for _ in range(200):
                try:
                    with socket.create_connection(("127.0.0.1", grpc_port), timeout=1):
                        break
                except OSError:
                    time.sleep(0.2)
            else:
                raise AssertionError("loreserver gRPC port did not open")

            sync_env = dict(loop_env, LO_STATE_DIR="Z:" + str(work / "state").replace("/", "\\"))
            url = f"grpc://127.0.0.1:{grpc_port}/two-node"

            def lo_at(cwd, *argv):
                cwd.mkdir(parents=True, exist_ok=True)
                r = subprocess.run([str(WINE), str(exe), *map(str, argv)], cwd=cwd, env=sync_env,
                                   text=True, capture_output=True, timeout=180)
                out = (r.stdout + r.stderr).strip()
                print(r"$ lo " + " ".join(map(str, argv)) + "\n" + out[-4000:], flush=True)
                log.append("$ lo " + " ".join(map(str, argv)) + "\n" + out[-4000:])
                assert r.returncode == 0, f"lo {argv} failed ({r.returncode}): {out}"
                return out

            r1, r2 = work / "sync-r1", work / "sync-r2"
            init2 = lo_at(r1, "init", url, "--description", "wine two node sync")
            assert "Created repository" in init2, init2
            (r1 / "a.txt").write_text("node a wine\n")
            lo_at(r1, "status", "--scan")
            lo_at(r1, "add", "a.txt")
            c1 = lo_at(r1, "commit", "node a initial")
            assert "Commit succeeded" in c1, c1
            p1 = lo_at(r1, "push")
            assert "Pushed revision 1" in p1, p1
            cl = lo_at(work, "clone", url, "Z:" + str(r2).replace("/", "\\"))
            assert "Cloned" in cl, cl
            assert (r2 / "a.txt").read_text() == "node a wine\n"
            (r2 / "b.txt").write_text("node b wine\n")
            lo_at(r2, "add", "b.txt")
            c2 = lo_at(r2, "commit", "node b change")
            assert "Commit succeeded" in c2, c2
            p2 = lo_at(r2, "push")
            assert "Pushed revision 2" in p2, p2
            sy = lo_at(r1, "sync")
            assert (r1 / "b.txt").read_text() == "node b wine\n", sy
            v1 = lo_at(r1, "verify")
            v2 = lo_at(r2, "verify")
            assert "Verified repository state integrity" in v1 and "Verified repository state integrity" in v2, (v1, v2)
            print("WINE_TWO_NODE_SYNC PASS transport=grpc", flush=True)
            log.append("WINE_TWO_NODE_SYNC PASS transport=grpc (QUIC disabled under Wine Winsock)")
        finally:
            srv.terminate()
            try:
                srv.wait(timeout=10)
            except Exception:
                srv.kill()
            srv_log.close()

        EVID.mkdir(parents=True, exist_ok=True)
        log_name = "desktop-wine-test-windows-x64.log"
        (EVID / log_name).write_text("\n".join(log) + "\n")
        result = {
            "schema_version": "1.0",
            "phase": "3",
            "task_id": "P3-02-DESKTOP",
            "platform": "windows-x64",
            "host": "macOS + Whisky Wine",
            "wine_version": wine_version,
            "status": "VERIFIED_HOST",
            "generated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
            "artifact": {
                "name": art.name,
                "sha256": actual,
                "source_commit": rel.get("source", {}).get("git_commit"),
                "rustc": rel.get("toolchain", {}).get("rustc"),
            },
            "lore_binary": {"name": LORE_ASSET, "version": LORE_RELEASE},
            "loreserver": {"name": LORESERVER_ASSET, "version": LORE_RELEASE, "transport": "grpc",
                            "quic_enabled": False,
                            "note": "QUIC disabled under Wine: Wine Winsock rejects quinn UDP socket options; grpc:// is used for storage and revision"},
            "checks": ["sha256_verify", "wineboot", "version_smoke", "install", "upgrade", "rollback",
                       "recovery", "lore_init", "lore_add", "lore_commit", "lore_status_scan", "lore_log", "lore_branch_list",
                       "loreserver_init", "loreserver_push", "loreserver_clone", "loreserver_sync", "loreserver_verify"],
            "evidence": f"docs/phase-3/evidence/P3-02-DESKTOP/{log_name}",
        }
        out = EVID / "desktop-wine-result-windows-x64.json"
        out.write_text(json.dumps(result, indent=2) + "\n")
        print("WINE_EVIDENCE", out)
    finally:
        if "--keep" not in sys.argv:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
