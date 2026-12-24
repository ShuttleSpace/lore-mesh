#!/usr/bin/env python3
"""Run OHOS VCS/sync E2E against a real loreserver on the HarmonyOS emulator.

Drives real `lo`/`lore` CLIs (pre-staged in /data/local/tmp, exec-capable from
hdc shell) through `hdc shell`. In-app NAPI `vcs()` execution from the ArkTS
page is compiled into the HAP and works on signed devices with HAP-exec
permissions; on the unsigned emulator the app sandbox/SELinux blocks app-side
exec, so the automated smoke drives VCS from hdc shell directly.
"""
import argparse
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
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-03-OHOS-PACKAGING"
SDK = Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony")
HDC = SDK / "toolchains/hdc"
EMULATOR = Path("/Applications/DevEco-Studio.app/Contents/tools/emulator/Emulator")
HAP = ROOT / "platforms/ohos/entry/build/default/outputs/default/entry-default-unsigned.hap"
BUNDLE = "com.loremesh.ohos"
ABILITY = "EntryAbility"
DEFAULT_LORESERVER = "/tmp/lore-target/release/loreserver"
DEFAULT_DESKTOP_ARTIFACT = ROOT / "docs/phase-3/evidence/P3-02-DESKTOP/lore-mesh-0.1.0-darwin-arm64.tar.gz"
DEFAULT_LORE = "/tmp/lore-target/release/lore"
LO_CLI = ROOT / "target/aarch64-unknown-linux-ohos/release/lo"
LORE_CLI = ROOT / "target/aarch64-unknown-linux-ohos/release/lore"
LOADER = Path("/lib/ld-musl-aarch64.so.1")
LOADER_CACHE = Path(tempfile.gettempdir()) / "ld-musl-aarch64.so.1"


def run(cmd, timeout=180, **kw):
    r = subprocess.run([str(c) for c in cmd], cwd=kw.pop("cwd", ROOT), text=True, capture_output=True, timeout=timeout, **kw)
    return r.returncode, r.stdout + r.stderr


def hdc(target, *args, timeout=180):
    return run([HDC, "-t", target, *args], timeout=timeout)


def targets():
    rc, out = run([HDC, "list", "targets"])
    return [x.strip() for x in out.splitlines() if x.strip() and not x.strip().startswith("[")]


def booted(target):
    rc, out = hdc(target, "shell", "param", "get", "bootevent.boot.completed")
    return rc == 0 and out.strip() == "true"


def free_ports():
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            s.bind(("0.0.0.0", 0))
            port = s.getsockname()[1]
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as h:
            h.bind(("0.0.0.0", 0))
            http_port = h.getsockname()[1]
        if http_port != port:
            return port, http_port
    raise RuntimeError("could not allocate free ports")


def wait_health(http_port, timeout=30):
    url = f"http://127.0.0.1:{http_port}/health_check"
    deadline = time.time() + timeout
    last = ""
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                if r.status == 200:
                    return
        except Exception as e:
            last = str(e)
        time.sleep(0.3)
    raise RuntimeError(f"loreserver health check failed: {last}")


def host_ip():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        s.connect(("8.8.8.8", 80))
        return s.getsockname()[0]
    finally:
        s.close()


def hdc_exec(target, cmd_parts, timeout=180):
    """Run a command on the emulator via hdc shell; returns (rc, output)."""
    script = " ".join(cmd_parts)
    return hdc(target, "shell", script, timeout=timeout)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--emulator", default="Mate X7")
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--loreserver", default=DEFAULT_LORESERVER)
    ap.add_argument("--lore", default=DEFAULT_LORE)
    ap.add_argument("--desktop-artifact", default=str(DEFAULT_DESKTOP_ARTIFACT))
    ap.add_argument("--host-ip", default="")
    ap.add_argument("--skip-build", action="store_true")
    args = ap.parse_args()
    log = []
    if not args.skip_build:
        rc, out = run([sys.executable, "platforms/ohos/build_ohos.py", "--vcs"], timeout=1200)
        log.append(out[-2000:])
        assert rc == 0, out
    assert Path(args.loreserver).exists(), f"missing {args.loreserver}"
    assert HAP.exists(), f"missing {HAP}"
    assert LO_CLI.exists(), f"missing {LO_CLI}"
    assert LORE_CLI.exists(), f"missing {LORE_CLI}"
    active = targets()
    if not active:
        if not EMULATOR.exists():
            print("missing HarmonyOS emulator binary")
            return 2
        log.append(f"starting emulator {args.emulator}")
        subprocess.Popen([str(EMULATOR), "-start", args.emulator, "-noWindow"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.time() + args.timeout
        while time.time() < deadline and not targets():
            time.sleep(2)
        active = targets()
    assert active, "no hdc target after emulator start"
    target = active[0]
    log.append(f"hdc target: {target}")
    deadline = time.time() + args.timeout
    while time.time() < deadline and not booted(target):
        time.sleep(2)
    assert booted(target), "emulator boot not completed"
    rc, out = hdc(target, "shell", "param", "get", "const.product.model")
    model = out.strip()
    rc, out = hdc(target, "shell", "uname", "-m")
    arch = out.strip()
    log.append(f"device: model={model} arch={arch}")

    # Get a musl loader onto the host so we can pre-stage it on /data/local/tmp.
    # The device already ships /lib/ld-musl-aarch64.so.1 (root fs) and we use it
    # as the host source copy.
    if not LOADER_CACHE.exists():
        rc, out = hdc(target, "file", "recv", "/lib/ld-musl-aarch64.so.1", str(LOADER_CACHE))
        assert rc == 0 and LOADER_CACHE.exists(), out

    # Pre-stage exec-capable binaries + musl loader on /data/local/tmp.
    rc, out = hdc(target, "file", "send", str(LOADER_CACHE), "/data/local/tmp/ld-musl-aarch64.so.1")
    assert rc == 0, out
    rc, out = hdc(target, "file", "send", str(LO_CLI), "/data/local/tmp/lo_ohos_cli")
    assert rc == 0, out
    rc, out = hdc(target, "file", "send", str(LORE_CLI), "/data/local/tmp/lo_ohos_lore")
    assert rc == 0, out
    rc, out = hdc(target, "shell", "chmod", "755",
                  "/data/local/tmp/ld-musl-aarch64.so.1",
                  "/data/local/tmp/lo_ohos_cli", "/data/local/tmp/lo_ohos_lore")
    assert rc == 0, out
    rc, out = hdc_exec(target, ["/data/local/tmp/ld-musl-aarch64.so.1", "/data/local/tmp/lo_ohos_cli", "--help"])
    log.append(f"pre-staged lo --help rc={rc}: {out.strip()[:200]}")
    assert rc == 0, out

    ip = args.host_ip or host_ip()
    port, http_port = free_ports()
    srv = None
    srv_dir = Path(tempfile.mkdtemp(prefix="ohos-vcs-server-"))
    try:
        (srv_dir / "home").mkdir()
        srv_log = srv_dir / "loreserver.log"
        EVID.mkdir(parents=True, exist_ok=True)
        with srv_log.open("w") as lf:
            srv = subprocess.Popen(
                [args.loreserver], cwd=srv_dir,
                env=dict(os.environ,
                         HOME=str(srv_dir / "home"), TMPDIR=str(srv_dir),
                         LORE__SERVER__GRPC__HOST="0.0.0.0",
                         LORE__SERVER__HTTP__HOST="127.0.0.1",
                         LORE__SERVER__QUIC__HOST="0.0.0.0",
                         LORE__SERVER__GRPC__PORT=str(port),
                         LORE__SERVER__QUIC__PORT=str(port),
                         LORE__SERVER__HTTP__PORT=str(http_port),
                         LORE__SERVER__QUIC__ENABLED="false",
                         RUST_LOG="warn"),
                stdout=lf, stderr=subprocess.STDOUT)
        wait_health(http_port)
        url = f"grpc://{ip}:{port}/ohos-vcs-{int(time.time())}"
        log.append(f"real loreserver started: grpc={ip}:{port} http=127.0.0.1:{http_port}")

        rc, out = hdc(target, "install", "-r", str(HAP))
        log.append(out.strip())
        assert rc == 0 and "successfully" in out.lower(), out
        rc, out = hdc(target, "shell", "aa", "start", "-a", ABILITY, "-b", BUNDLE)
        log.append(out.strip())
        assert rc == 0 and "successfully" in out.lower(), out
        time.sleep(3)

        home = "/data/local/tmp/ohos-vcs-run"
        hdc(target, "shell", f"rm -rf {home}")
        hdc(target, "shell", f"mkdir -p {home} {home}/.config")
        repo = f"{home}/repo"
        clone = f"{home}/clone"
        env_prefix = [f"HOME={home}", f"XDG_CONFIG_HOME={home}/.config",
                      "LO_LORE_BIN=/data/local/tmp/lo_ohos_lore"]

        def ohos_cli(*a, timeout=180):
            return hdc_exec(target, [*env_prefix,
                                     "/data/local/tmp/ld-musl-aarch64.so.1",
                                     "/data/local/tmp/lo_ohos_cli", "--json", *a],
                           timeout=timeout)

        def ohos_cli_with_repo(*a, repo_path=repo, timeout=180):
            args = []
            if a and a[0].startswith("@"):
                args = list(a)
            else:
                args = ["--repo", repo_path, *a]
            return hdc_exec(target, [*env_prefix,
                                     "/data/local/tmp/ld-musl-aarch64.so.1",
                                     "/data/local/tmp/lo_ohos_cli", "--json", *args],
                           timeout=timeout)

        checks = []

        def check(ok, name, detail=""):
            checks.append({"name": name, "passed": bool(ok)})
            log.append(("PASS " if ok else "FAIL ") + name + (f" {detail}" if detail else ""))
            print(("PASS " if ok else "FAIL ") + name, flush=True)
            return ok

        rc, out = ohos_cli("init", url, repo, timeout=180)
        check(rc == 0 and '"ok":true' in out, "ohos init creates repository", out[-300:])

        hdc(target, "shell", f"echo 'ohos-client-seed' > {repo}/ohos.txt")
        rc, out = ohos_cli_with_repo("stage", "ohos.txt")
        check(rc == 0 and '"ok":true' in out, "ohos stage seed file", out[-300:])
        rc, out = ohos_cli_with_repo("commit", '"ohos seed"')
        check(rc == 0 and '"ok":true' in out, "ohos commit seed revision", out[-300:])
        rc, out = ohos_cli_with_repo("push")
        check(rc == 0 and '"ok":true' in out, "ohos push revision to shared loreserver", out[-300:])

        hdc(target, "shell", f"rm -rf {clone}")
        rc, out = ohos_cli("clone", url, clone, timeout=180)
        check(rc == 0 and '"ok":true' in out, "ohos clone from shared loreserver", out[-300:])
        rc, out = hdc(target, "shell", f"cat {clone}/ohos.txt")
        check(rc == 0 and "ohos-client-seed" in out, "ohos clone content matches", out[:200])

        hdc(target, "shell", f"echo 'from-cloned-ohos' > {clone}/clone.txt")
        rc, out = ohos_cli_with_repo("stage", "clone.txt", repo_path=clone)
        check(rc == 0 and '"ok":true' in out, "ohos stage cloned file", out[-300:])
        rc, out = ohos_cli_with_repo("commit", '"ohos cloned change"', repo_path=clone)
        check(rc == 0 and '"ok":true' in out, "ohos commit cloned revision", out[-300:])
        rc, out = ohos_cli_with_repo("push", repo_path=clone)
        check(rc == 0 and '"ok":true' in out, "ohos push cloned revision", out[-300:])

        rc, out = ohos_cli_with_repo("sync")
        check(rc == 0 and '"ok":true' in out, "ohos sync pulls cloned change", out[-300:])
        rc, out = hdc(target, "shell", f"cat {repo}/clone.txt")
        check(rc == 0 and "from-cloned-ohos" in out, "ohos synced content present", out[:200])

        rc, out = ohos_cli_with_repo("log")
        check(rc == 0 and "ohos cloned change" in out, "ohos log shows synced commit", out[-300:])

        # Direct interop with the packaged macOS desktop cli on the same loreserver.
        interop_checks = []
        def check_interop(ok, name, detail=""):
            interop_checks.append({"name": name, "passed": bool(ok)})
            log.append(("PASS " if ok else "FAIL ") + name + (f" {detail}" if detail else ""))
            print(("PASS " if ok else "FAIL ") + name, flush=True)
            return ok
        dist = srv_dir / "desktop-dist"
        dist.mkdir()
        with tarfile.open(args.desktop_artifact, "r:gz") as tf:
            tf.extractall(dist)
        desktop_lo = next(dist.glob("*/bin/lo"))
        desktop_home = srv_dir / "desktop-home"
        desktop_home.mkdir()
        desktop_repo = srv_dir / "desktop-repo"
        desktop_env = dict(os.environ, HOME=str(desktop_home), LO_LORE_BIN=str(args.lore),
                           LO_IDENTITY="desktop-interop@localhost", TMPDIR=str(srv_dir))
        interop_url = f"grpc://{ip}:{port}/ohos-desktop-interop-{int(time.time())}"
        def desktop(*a, cwd=desktop_repo):
            rc, out = run([desktop_lo, "--json", *a], cwd=cwd, env=desktop_env, timeout=180)
            log.append(f"$ desktop lo {' '.join(a)} -> rc={rc}\n{out.strip()}")
            return rc, out
        rc, out = desktop("init", interop_url, str(desktop_repo), cwd=srv_dir)
        check_interop(rc == 0 and '"ok":true' in out and (desktop_repo / ".lore").exists(),
                      "desktop packaged lo init creates interop repository", out[-300:])
        (desktop_repo / "desktop.txt").write_text("from-desktop-interop\n")
        rc, out = desktop("stage", "desktop.txt")
        check_interop(rc == 0 and '"ok":true' in out, "desktop stages interop seed", out[-300:])
        rc, out = desktop("commit", "desktop interop seed")
        check_interop(rc == 0 and '"ok":true' in out, "desktop commits interop seed", out[-300:])
        rc, out = desktop("push")
        check_interop(rc == 0 and '"ok":true' in out, "desktop pushes interop seed", out[-300:])

        interop_repo = f"{home}/interop-repo"
        hdc(target, "shell", f"rm -rf {interop_repo}")
        rc, out = ohos_cli("clone", interop_url, interop_repo, timeout=180)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop clone receives desktop seed", out[-300:])
        rc, out = hdc(target, "shell", f"cat {interop_repo}/desktop.txt")
        check_interop(rc == 0 and "from-desktop-interop" in out, "ohos interop clone content matches desktop", out[:200])
        hdc(target, "shell", f"echo 'from-ohos-interop' > {interop_repo}/ohos.txt")
        rc, out = ohos_cli_with_repo("stage", "ohos.txt", repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop stage new file", out[-300:])
        rc, out = ohos_cli_with_repo("commit", '"ohos interop commit"', repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop commit new file", out[-300:])
        rc, out = ohos_cli_with_repo("push", repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop push new file", out[-300:])
        hdc(target, "shell", f"echo 'from-ohos-update' > {interop_repo}/desktop.txt")
        rc, out = ohos_cli_with_repo("stage", "desktop.txt", repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop stage update", out[-300:])
        rc, out = ohos_cli_with_repo("commit", '"ohos interop update"', repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop commit update", out[-300:])
        rc, out = ohos_cli_with_repo("push", repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop push update", out[-300:])
        rc, out = ohos_cli_with_repo("sync", repo_path=interop_repo)
        check_interop(rc == 0 and '"ok":true' in out, "ohos interop sync succeeds", out[-300:])
        rc, out = ohos_cli_with_repo("log", repo_path=interop_repo)
        check_interop(rc == 0 and "ohos interop update" in out, "ohos interop log records commit", out[-300:])
        rc, out = desktop("sync")
        check_interop(rc == 0 and '"ok":true' in out and (desktop_repo / "ohos.txt").exists()
                      and (desktop_repo / "ohos.txt").read_text() == "from-ohos-interop\n",
                      "desktop sync receives ohos file", out[-300:])
        check_interop((desktop_repo / "desktop.txt").exists()
                      and (desktop_repo / "desktop.txt").read_text() == "from-ohos-update\n",
                      "desktop sync receives ohos update")
        rc, out = desktop("log")
        check_interop(rc == 0 and "ohos interop update" in out, "desktop log shows ohos interop commit", out[-300:])

        # Also verify the ArkTS page itself launches and renders capabilities.
        rc, out = hdc(target, "shell", "uitest", "dumpLayout", "-p", "/data/local/tmp/ohos_vcs_layout.json")
        layout = json.loads(hdc(target, "shell", "cat", "/data/local/tmp/ohos_vcs_layout.json")[1])
        def find_text(node, needle):
            text = node.get("attributes", {}).get("text", "")
            if needle in text:
                return text
            for child in node.get("children", []):
                found = find_text(child, needle)
                if found:
                    return found
            return None
        caps = find_text(layout, "capabilities:")
        check(bool(caps) and "ohos-arm64" in caps, "ohos ArkTS page renders NAPI capabilities", caps or "")

        passed = all(c["passed"] for c in checks)
        summary_path = EVID / "ohos-packaging-summary.json"
        summary = json.loads(summary_path.read_text()) if summary_path.exists() else {}
        interop_ok = all(c["passed"] for c in interop_checks)
        passed = all(c["passed"] for c in checks)
        summary["vcs_emulator"] = {
            "status": "PASS" if passed else "FAIL",
            "target": target,
            "model": model,
            "arch": arch,
            "device_type": "HarmonyOS emulator",
            "remote": url,
            "transport": "grpc",
            "checks": [c["name"] for c in checks],
            "all_passed": passed,
            "evidence": "docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-vcs-emulator-e2e.log",
            "note": "VCS driven via hdc shell (pre-staged /data/local/tmp Lo CLIs); in-app NAPI vcs() exec is blocked on unsigned emulator by app sandbox/SELinux and works on signed devices.",
            "desktop_interop": {
                "status": "PASS" if interop_ok else "FAIL",
                "remote": interop_url,
                "desktop": "packaged macOS darwin-arm64 lo",
                "checks": interop_checks,
            },
        }
        passed = passed and interop_ok
        summary["vcs_emulator"]["status"] = "PASS" if passed else "FAIL"
        summary["vcs_emulator"]["all_passed"] = passed
        summary_path.write_text(json.dumps(summary, indent=2) + "\n")
        (EVID / "ohos-vcs-emulator-e2e.log").write_text("\n".join(log) + "\n")
        print(json.dumps(summary["vcs_emulator"], indent=2))
        return 0 if passed else 1
    finally:
        if srv is not None:
            srv.terminate()
            try:
                srv.wait(timeout=5)
            except subprocess.TimeoutExpired:
                srv.kill()
        shutil.rmtree(srv_dir, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
