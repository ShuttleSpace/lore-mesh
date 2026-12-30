#!/usr/bin/env python3
"""Run Android object-storage peer E2E tests on a real adb-connected device."""
import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE"
ADB_DEFAULT = str(Path.home() / "Library/Android/sdk/platform-tools/adb")
TARGET = ROOT / "platforms/android/build/lo-android-target.apk"
TEST = ROOT / "platforms/android/build/lo-android-test.apk"
PKG = "com.loremesh.loandroid.demo"
RUNNER = "com.loremesh.loandroid.demo.test/com.loremesh.loandroid.demo.test.LoInstrumentation"


def run(args, timeout=240):
    r = subprocess.run([str(a) for a in args], text=True, capture_output=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--device", default=os.environ.get("ANDROID_DEVICE", "3acc2e3b"))
    ap.add_argument("--adb", default=ADB_DEFAULT)
    ap.add_argument("--endpoint", default="http://127.0.0.1:19000")
    ap.add_argument("--host-port", default="19000")
    ap.add_argument("--target", default="s3://lore-mesh-test/p5-09-android")
    ap.add_argument("--repo", default="repo-android")
    ap.add_argument("--access-key-id", default=os.environ.get("LORE_MESH_AWS_ACCESS_KEY_ID", ""))
    ap.add_argument("--secret-access-key", default=os.environ.get("LORE_MESH_AWS_SECRET_ACCESS_KEY", ""))
    ap.add_argument("--no-save", action="store_true")
    args = ap.parse_args()
    assert args.access_key_id and args.secret_access_key, (
        "set LORE_MESH_AWS_ACCESS_KEY_ID / LORE_MESH_AWS_SECRET_ACCESS_KEY "
        "(or pass --access-key-id/--secret-access-key)"
    )
    adb = [args.adb, "-s", args.device]
    rc, out = run(adb + ["get-state"])
    assert rc == 0 and "device" in out, f"Android device unavailable: {out}"
    for apk in (TARGET, TEST):
        assert apk.exists(), f"missing {apk}; run LO_ANDROID_MOBILE=1 python3 platforms/android/build_android.py"
    EVID.mkdir(parents=True, exist_ok=True)
    summary = {
        "schema_version": "1.0",
        "device": args.device,
        "endpoint": args.endpoint,
        "target": args.target,
        "repo": args.repo,
        "apks": {p.name: sha(p) for p in (TARGET, TEST)},
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "checks": [],
    }
    rc, prop = run(adb + ["shell", "getprop", "ro.product.model; getprop", "ro.build.version.release; uname -m"])
    summary["device_info"] = prop.strip().splitlines()
    log = []
    try:
        rc, out = run(adb + ["reverse", f"tcp:{args.host_port}", f"tcp:{args.host_port}"])
        log.append(f"adb reverse tcp:{args.host_port} -> tcp:{args.host_port}: rc={rc} {out.strip()}")
        assert rc == 0, out
        for apk in (TARGET, TEST):
            rc, out = run(adb + ["install", "-r", "-d", "-g", "-t", str(apk)], timeout=300)
            log.append(f"install {apk.name}: {out.strip()}")
            assert rc == 0 and "Success" in out, f"install failed for {apk}: {out}"
        cmd = adb + [
            "shell", "am", "instrument", "-w",
            "-e", "phase", "objectstore",
            "-e", "objectstore_endpoint", args.endpoint,
            "-e", "objectstore_target", args.target,
            "-e", "objectstore_repo", args.repo,
            "-e", "aws_access_key_id", args.access_key_id,
            "-e", "aws_secret_access_key", args.secret_access_key,
            RUNNER,
        ]
        rc, out = run(cmd, timeout=300)
        log.append(out)
        ok = rc == 0 and "INSTRUMENTATION_RESULT: passed=true" in out
        summary["checks"].append({"name": "android_device_objectstore", "passed": ok})
        rc2, logcat = run(adb + ["logcat", "-d", "-s", "LO_ANDROID:V"])
        log.append("== logcat ==\n" + logcat[-8000:])
        summary["passed"] = ok
    finally:
        run(adb + ["reverse", "--remove", f"tcp:{args.host_port}"])
        summary["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        if not args.no_save:
            (EVID / "android-objectstore-e2e.log").write_text("\n".join(log) + "\n")
            (EVID / "android-objectstore-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    sys.exit(0 if summary.get("passed") else 1)


if __name__ == "__main__":
    main()
