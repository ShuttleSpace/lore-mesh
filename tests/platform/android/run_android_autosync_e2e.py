#!/usr/bin/env python3
"""Drive Android mobile auto-sync UI plus JobScheduler against a real loreserver."""
import argparse
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC"
ADB_DEFAULT = str(Path.home() / "Library/Android/sdk/platform-tools/adb")
TARGET_APK = ROOT / "platforms/android/build/lo-android-target.apk"
TEST_APK = ROOT / "platforms/android/build/lo-android-test.apk"
PKG = "com.loremesh.loandroid.demo"
RUNNER = "com.loremesh.loandroid.demo.test/com.loremesh.loandroid.demo.test.LoInstrumentation"
MARKER = "mobile-ui-sync.txt"
JOB_ID = "5101"


def run(args, timeout=240, env=None, cwd=None):
    result = subprocess.run(
        [str(item) for item in args],
        text=True,
        capture_output=True,
        timeout=timeout,
        env=env,
        cwd=cwd,
    )
    return result.returncode, result.stdout + result.stderr


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def host_ip():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.connect(("8.8.8.8", 80))
        return sock.getsockname()[0]
    finally:
        sock.close()


def free_ports():
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as tcp:
            tcp.bind(("0.0.0.0", 0))
            port = tcp.getsockname()[1]
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as http:
            http.bind(("0.0.0.0", 0))
            http_port = http.getsockname()[1]
        if http_port != port:
            return port, http_port
    raise RuntimeError("could not allocate free ports")


def wait_health(http_port, timeout=30):
    deadline = time.time() + timeout
    last = ""
    url = f"http://127.0.0.1:{http_port}/health_check"
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as response:
                if response.status == 200:
                    return
        except Exception as error:
            last = str(error)
        time.sleep(0.3)
    raise RuntimeError(f"loreserver health check failed: {last}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--device", default=os.environ.get("ANDROID_DEVICE", "3acc2e3b"))
    parser.add_argument("--adb", default=ADB_DEFAULT)
    parser.add_argument("--loreserver", default="/tmp/lore-target/release/loreserver")
    parser.add_argument("--lore", default="/tmp/lore-target/release/lore")
    parser.add_argument("--cli", default=str(ROOT / "target/release/lo"))
    parser.add_argument("--host-ip", default="")
    parser.add_argument("--keep-temp", action="store_true")
    parser.add_argument("--no-save", action="store_true")
    args = parser.parse_args()
    for path in (TARGET_APK, TEST_APK, Path(args.loreserver), Path(args.lore), Path(args.cli)):
        assert path.exists(), f"missing {path}"
    adb = [args.adb, "-s", args.device]
    rc, state = run(adb + ["get-state"], timeout=20)
    assert rc == 0 and state.strip() == "device", f"Android device unavailable: {state}"

    ip = args.host_ip or host_ip()
    port, http_port = free_ports()
    tmp = Path(tempfile.mkdtemp(prefix="lo-android-autosync-"))
    server = None
    logs = []
    checks = []
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())

    def record(text):
        logs.append(text)

    def check(ok, name):
        checks.append({"name": name, "passed": bool(ok)})
        record(("PASS " if ok else "FAIL ") + name)
        print(("PASS " if ok else "FAIL ") + name, flush=True)
        return ok

    def instrument(phase, extras):
        cmd = adb + ["shell", "am", "instrument", "-w", "-e", "phase", phase]
        for key, value in extras.items():
            cmd += ["-e", key, value]
        cmd.append(RUNNER)
        rc, out = run(cmd, timeout=300)
        record(f"$ adb am instrument phase={phase} -> rc={rc}\n{out}")
        return rc == 0 and "INSTRUMENTATION_RESULT: passed=true" in out, out

    try:
        server_dir = tmp / "server"
        server_dir.mkdir()
        server_home = tmp / "server-home"
        server_home.mkdir()
        server_log = server_dir / "loreserver.log"
        server_env = dict(
            os.environ,
            HOME=str(server_home),
            TMPDIR=str(server_dir),
            LORE__SERVER__GRPC__PORT=str(port),
            LORE__SERVER__QUIC__PORT=str(port),
            LORE__SERVER__HTTP__PORT=str(http_port),
        )
        with server_log.open("w") as sink:
            server = subprocess.Popen(
                [args.loreserver],
                cwd=server_dir,
                env=server_env,
                stdout=sink,
                stderr=subprocess.STDOUT,
            )
        wait_health(http_port)
        check(True, "real loreserver starts for Android autosync")

        host_home = tmp / "host-home"
        host_home.mkdir()
        host_env = dict(
            os.environ,
            HOME=str(host_home),
            TMPDIR=str(tmp),
            LO_LORE_BIN=args.lore,
            LO_IDENTITY="android-autosync-host@localhost",
        )
        repo = tmp / "host-repo"
        repo_url = f"lore://{ip}:{port}/android-autosync-{int(time.time())}"

        def host_lo(*cli_args):
            rc, out = run(
                [args.cli, "--json", *cli_args],
                cwd=repo if repo.exists() else tmp,
                env=host_env,
            )
            record(f"$ host lo {' '.join(cli_args)} -> rc={rc}\n{out}")
            return rc, out

        rc, out = host_lo("init", repo_url, str(repo))
        check(rc == 0 and '"ok":true' in out, "host initializes shared repository")
        marker = repo / MARKER
        marker.write_text("seed-v1")
        rc, out = host_lo("stage", MARKER)
        check(rc == 0 and '"ok":true' in out, "host stages initial marker")
        rc, out = host_lo("commit", "android autosync seed")
        check(rc == 0 and '"ok":true' in out, "host commits initial marker")
        rc, out = host_lo("push")
        check(rc == 0 and '"ok":true' in out, "host pushes initial revision")

        for apk in (TARGET_APK, TEST_APK):
            rc, out = run(adb + ["install", "-r", "-d", "-g", "-t", str(apk)], timeout=300)
            record(f"install {apk.name}: {out.strip()}")
            assert rc == 0 and "Success" in out, f"install failed: {out}"
        check(True, "Android target and instrumentation APKs installed")
        run(adb + ["shell", "am", "force-stop", PKG])

        ok, _ = instrument(
            "autosync_setup",
            {
                "sync_repo_url": repo_url,
                "sync_seed_file": MARKER,
                "sync_seed_content": "seed-v1",
            },
        )
        check(ok, "Android UI configures repository and schedules periodic JobScheduler work")

        marker.write_text("foreground-v2")
        host_lo("stage", MARKER)
        tmp_rc, tmp_out = host_lo("commit", "foreground v2")
        check(tmp_rc == 0 and '"ok":true' in tmp_out, "host publishes foreground-v2")
        tmp_rc, tmp_out = host_lo("push")
        check(tmp_rc == 0 and '"ok":true' in tmp_out, "host pushes foreground-v2")
        ok, _ = instrument(
            "autosync_ui",
            {"sync_marker_file": MARKER, "sync_marker_content": "foreground-v2"},
        )
        check(ok, "Android UI Sync now updates repository and renders SUCCEEDED")
        rc, out = run(adb + ["shell", "am", "start", "-W", "-n", f"{PKG}/.MainActivity"], timeout=60)
        record(f"$ adb shell am start -W {PKG}/.MainActivity -> rc={rc}\n{out}")
        time.sleep(2)

        marker.write_text("background-v3")
        host_lo("stage", MARKER)
        tmp_rc, tmp_out = host_lo("commit", "background v3")
        check(tmp_rc == 0 and '"ok":true' in tmp_out, "host publishes background-v3")
        tmp_rc, tmp_out = host_lo("push")
        check(tmp_rc == 0 and '"ok":true' in tmp_out, "host pushes background-v3")

        run(adb + ["shell", "input", "keyevent", "KEYCODE_HOME"])
        time.sleep(1)
        rc, dump = run(adb + ["shell", "dumpsys", "jobscheduler"])
        pending = f"{PKG}/.SyncJobService" in dump
        record(f"jobscheduler dump contains pending service={pending}")
        check(pending, "periodic SyncJobService is registered with JobScheduler")
        rc, out = run(adb + ["shell", "cmd", "jobscheduler", "run", "-f", PKG, JOB_ID], timeout=60)
        record(f"$ adb shell cmd jobscheduler run -f {PKG} {JOB_ID} -> rc={rc}\n{out}")
        check(rc == 0 and "Running job" in out, "Android system starts periodic job for background sync")

        remote_content = ""
        deadline = time.time() + 90
        while time.time() < deadline:
            rc, content = run(
                adb + ["shell", "run-as", PKG, "cat", f"files/autosync-ui/repo/{MARKER}"],
                timeout=20,
            )
            remote_content = content.strip()
            if rc == 0 and remote_content == "background-v3":
                break
            time.sleep(1)
        check(remote_content == "background-v3",
              "background SyncJobService applies background-v3 without the app UI")

        ok, _ = instrument(
            "autosync_verify",
            {"sync_marker_file": MARKER, "sync_marker_content": "background-v3"},
        )
        check(ok, "Android UI shows persisted background success and periodic schedule")

        png = tmp / "android-autosync-ui.png"
        shot = subprocess.run(adb + ["exec-out", "screencap", "-p"], capture_output=True, timeout=30)
        if shot.returncode == 0 and shot.stdout.startswith(b"\x89PNG"):
            png.write_bytes(shot.stdout)
            check(png.stat().st_size > 10_000, "Android UI screenshot captured")
        else:
            check(False, "Android UI screenshot captured")

        rc, logcat = run(
            adb + [
                "logcat", "-d", "-s",
                "LO_ANDROID:V", "LO_AUTOSYNC:V", "JobScheduler:V", "ActivityManager:I",
            ]
        )
        record("== logcat ==\n" + logcat[-12_000:])

        passed = all(item["passed"] for item in checks)
        summary = {
            "schema_version": "1.0",
            "device": args.device,
            "remote": repo_url,
            "marker": MARKER,
            "phases": ["autosync_setup", "autosync_ui", "jobservice", "autosync_verify"],
            "checks": checks,
            "passed": passed,
            "started_at": started_at,
            "finished_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "artifacts": {
                "target_apk_sha256": sha256(TARGET_APK),
                "test_apk_sha256": sha256(TEST_APK),
            },
        }
        if not args.no_save:
            EVID.mkdir(parents=True, exist_ok=True)
            (EVID / "android-autosync-e2e.log").write_text("\n".join(logs) + "\n")
            (EVID / "android-autosync-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
            if png.exists():
                shutil.copy2(png, EVID / "android-autosync-ui.png")
        print(json.dumps(summary, indent=2))
        return 0 if passed else 1
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
