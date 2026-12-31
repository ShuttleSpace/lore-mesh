#!/usr/bin/env python3
"""Build and optionally install the iOS simulator auto-sync app bundle."""
import argparse
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP_SRC = ROOT / "platforms/ios/LoMeshMobile"
BUILD = ROOT / "platforms/ios/build"
APP = BUILD / "LoMeshMobile.app"
BUNDLE_ID = "com.loremesh.lomesh"


def run(args, **kw):
    print("+", " ".join(map(str, args)), flush=True)
    return subprocess.run(args, check=True, text=True, **kw)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--install", action="store_true")
    parser.add_argument("--bundle-cli", action="store_true")
    parser.add_argument("--cli", default=str(ROOT / "target/release/lo"))
    parser.add_argument("--lore", default="/tmp/lore-target/release/lore")
    args = parser.parse_args()
    BUILD.mkdir(parents=True, exist_ok=True)
    if APP.exists():
        shutil.rmtree(APP)
    APP.mkdir(parents=True)
    sdk = run(["xcrun", "--sdk", "iphonesimulator", "--show-sdk-path"],
              capture_output=True).stdout.strip()
    sources = [
        ROOT / "bindings/swift/Sources/Lo/LoVcs.swift",
        APP_SRC / "main.swift",
        APP_SRC / "AppDelegate.swift",
        APP_SRC / "MainViewController.swift",
        APP_SRC / "AutoSync.swift",
        APP_SRC / "BackgroundSync.swift",
    ]
    run([
        "xcrun", "swiftc", "-sdk", sdk,
        "-target", "arm64-apple-ios17.0-simulator",
        "-module-name", "LoMeshMobile",
        "-framework", "UIKit", "-framework", "BackgroundTasks",
        "-o", str(APP / "LoMeshMobile"),
        *[str(s) for s in sources],
    ])
    shutil.copy2(APP_SRC / "Info.plist", APP / "Info.plist")
    if args.bundle_cli:
        for name, source in (("lo", args.cli), ("lore", args.lore)):
            src = Path(source)
            if not src.exists():
                raise SystemExit(f"missing simulator CLI for bundling: {src}")
            dst = APP / name
            shutil.copy2(src, dst)
            os.chmod(dst, 0o755)
            run(["codesign", "--force", "--sign", "-", str(dst)])
    run([
        "codesign", "--force", "--sign", "-", str(APP),
    ])
    if args.install:
        run(["xcrun", "simctl", "install", "booted", str(APP)])
    print(APP)


if __name__ == "__main__":
    main()
