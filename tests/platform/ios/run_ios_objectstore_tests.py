#!/usr/bin/env python3
"""Run the Swift LoVcs object-store peer against local RustFS on the booted iOS simulator."""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE"


def run(args, **kwargs):
    kwargs.setdefault("text", True)
    kwargs.setdefault("capture_output", True)
    print("+", " ".join(map(str, args)), flush=True)
    return subprocess.run(args, **kwargs)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", default=str(ROOT / "target/release/lo"))
    parser.add_argument("--endpoint", default="http://127.0.0.1:19000")
    parser.add_argument("--target", default="s3://lore-mesh-test/p5-09-ios")
    parser.add_argument("--repo", default=f"repo-ios-{int(time.time())}")
    parser.add_argument(
        "--access-key-id", default=os.environ.get("LORE_MESH_AWS_ACCESS_KEY_ID", ""))
    parser.add_argument(
        "--secret-access-key", default=os.environ.get("LORE_MESH_AWS_SECRET_ACCESS_KEY", ""))
    parser.add_argument("--keep-temp", action="store_true")
    parser.add_argument("--no-save", action="store_true")
    args = parser.parse_args()
    assert args.access_key_id and args.secret_access_key, (
        "set LORE_MESH_AWS_ACCESS_KEY_ID / LORE_MESH_AWS_SECRET_ACCESS_KEY "
        "(or pass --access-key-id/--secret-access-key)"
    )
    cli = Path(args.cli)
    assert cli.exists(), f"missing CLI: {cli}; build with cargo build --release -p lo-cli --bin lo --offline"
    EVID.mkdir(parents=True, exist_ok=True)

    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    summary = {
        "schema_version": "1.0",
        "device": "booted iOS simulator",
        "endpoint": args.endpoint,
        "target": args.target,
        "repo": args.repo,
        "cli": str(cli),
        "cli_sha256": sha256(cli),
        "started_at": started_at,
        "checks": [],
        "passed": False,
    }
    logs = []
    tmp = Path(tempfile.mkdtemp(prefix="lo-ios-objectstore-"))
    try:
        booted = run(["xcrun", "simctl", "list", "devices", "booted"])
        logs.append("$ xcrun simctl list devices booted\n" + booted.stdout + booted.stderr)
        if booted.returncode != 0 or "(Booted)" not in booted.stdout:
            raise RuntimeError("no booted iOS simulator available")
        summary["device_info"] = [
            line.strip() for line in booted.stdout.splitlines() if "(Booted)" in line
        ]

        sdk = run(["xcrun", "--sdk", "iphonesimulator", "--show-sdk-path"])
        logs.append("$ xcrun --sdk iphonesimulator --show-sdk-path\n" + sdk.stdout + sdk.stderr)
        if sdk.returncode != 0:
            raise RuntimeError("failed to locate iphonesimulator SDK")
        sdk_path = sdk.stdout.strip()

        src = tmp / "swift-src"
        src.mkdir()
        shutil.copy2(ROOT / "bindings/swift/Sources/Lo/LoVcs.swift", src / "LoVcs.swift")
        shutil.copy2(ROOT / "tests/platform/ios/ios_objectstore_smoke.swift", src / "main.swift")
        binary = tmp / "ios_objectstore_smoke"
        compile_args = [
            "xcrun", "swiftc", "-sdk", sdk_path,
            "-target", "arm64-apple-ios17.0-simulator",
            str(src / "LoVcs.swift"), str(src / "main.swift"),
            "-o", str(binary),
        ]
        compiled = run(compile_args)
        logs.append(
            "$ " + " ".join(compile_args) + "\n" + compiled.stdout + compiled.stderr
        )
        if compiled.returncode != 0:
            raise RuntimeError("Swift simulator test compilation failed")

        home = tmp / "ios-home"
        work = tmp / "ios-work"
        home.mkdir()
        work.mkdir()
        env = dict(
            os.environ,
            SIMCTL_CHILD_LO_VCS_CLI=str(cli),
            SIMCTL_CHILD_LO_VCS_HOME=str(home),
            SIMCTL_CHILD_LO_VCS_WORK=str(work),
            SIMCTL_CHILD_LO_VCS_TARGET=args.target,
            SIMCTL_CHILD_LO_VCS_ENDPOINT=args.endpoint,
            SIMCTL_CHILD_LO_VCS_REPO=args.repo,
            SIMCTL_CHILD_LORE_MESH_AWS_ACCESS_KEY_ID=args.access_key_id,
            SIMCTL_CHILD_LORE_MESH_AWS_SECRET_ACCESS_KEY=args.secret_access_key,
        )
        spawn_args = ["xcrun", "simctl", "spawn", "booted", str(binary)]
        executed = run(spawn_args, env=env, timeout=300)
        child_output = executed.stdout + executed.stderr
        logs.append(
            "$ " + " ".join(spawn_args) + f" (exit {executed.returncode})\n" + child_output
        )
        for line in child_output.splitlines():
            stripped = line.strip()
            if stripped.startswith("PASS "):
                summary["checks"].append({"name": stripped[5:], "passed": True})
            elif stripped.startswith("FAIL "):
                summary["checks"].append({"name": stripped[5:], "passed": False})
        summary["passed"] = (
            executed.returncode == 0
            and "IOS_OBJECTSTORE_SMOKE PASS" in child_output
            and bool(summary["checks"])
            and all(check["passed"] for check in summary["checks"])
        )
        print(child_output, end="", flush=True)
    except Exception as error:
        summary["error"] = str(error)
        logs.append(f"ERROR {error}")
        print(f"ERROR {error}", file=sys.stderr, flush=True)
    finally:
        summary["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        if not args.no_save:
            (EVID / "ios-objectstore-simulator.log").write_text(
                "\n".join(logs) + "\n", encoding="utf-8"
            )
            (EVID / "ios-objectstore-summary.json").write_text(
                json.dumps(summary, indent=2) + "\n", encoding="utf-8"
            )
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)
    print(json.dumps(summary, indent=2))
    return 0 if summary["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
