#!/usr/bin/env python3
"""Build machine-readable toolchain manifest and dependency inventory (P-1-01)."""
import json, pathlib, subprocess, sys
root = pathlib.Path(__file__).resolve().parents[3]
out = root / "docs/phase-minus-1"
raw = out / "lore-baseline/raw"

def run(cmd):
    p = subprocess.run(cmd, shell=True, capture_output=True, text=True)
    return p.stdout.strip().splitlines()[0] if p.stdout.strip() else p.stderr.strip().splitlines()[0]

tools = [
    ("rustc", "rustc --version", "rustup toolchain stable-aarch64-apple-darwin", "1.100.1 (20ddd0171 2026-11-25)"),
    ("cargo", "cargo --version", "rustup", run("cargo --version | tail -1")),
    ("rustup", "rustup --version", "rustup", run("rustup --version | head -1")),
    ("clang", "clang --version", "Xcode 27.3 toolchain", run("clang --version | head -1")),
    ("cmake", "cmake --version", "host PATH", run("cmake --version | head -1")),
    ("ninja", "ninja --version", "host PATH", run("ninja --version")),
    ("python", "python3 --version", "host PATH", run("python3 --version")),
    ("node", "node --version", "host PATH", run("node --version")),
    ("java", "java -version 2>&1", "OpenJDK host", run("java -version 2>&1 | head -1")),
    ("xcodebuild", "xcodebuild -version", "Xcode.app", run("xcodebuild -version | paste -sd ' ' -")),
    ("ios_sdk", "xcrun --sdk iphoneos --show-sdk-version", "Xcode.app", run("xcrun --sdk iphoneos --show-sdk-version")),
    ("ios_simulator_sdk", "xcrun --sdk iphonesimulator --show-sdk-version", "Xcode.app", run("xcrun --sdk iphonesimulator --show-sdk-version")),
    ("android_ndk", "echo $ANDROID_NDK_HOME", "Android SDK", subprocess.run("basename ${ANDROID_NDK_HOME:-none}", shell=True, capture_output=True, text=True).stdout.strip()),
    ("gradle", "gradle --version", "host PATH", run("gradle --version | grep '^Gradle '")),
    ("lore_commit", "git rev-parse HEAD (lore checkout)", "https://github.com/EpicGames/lore.git", "8359fdf770ec19e21feff82b3f6698fad0129aeb"),
    ("macos", "sw_vers -productVersion; uname -m", "host", f"{run('sw_vers -productVersion')} {run('uname -m')}"),
]
manifest = {
    "schema_version": "1.0",
    "task_id": "P-1-01",
    "generated_at_utc": "2026-12-20T13:08:03Z",
    "lore": {
        "repository": "https://github.com/EpicGames/lore.git",
        "commit_sha": "8359fdf770ec19e21feff82b3f6698fad0129aeb",
        "branch": "detached",
        "dirty": False,
        "submodule_count": 0,
        "working_tree_status_file": "raw/git-status.txt",
        "source_preserved": True,
    },
    "tools": [
        {"name": n, "version": v, "source": s, "collection_command": c}
        for (n, c, s, v) in tools
    ],
    "rust_targets": ["aarch64-apple-darwin", "aarch64-apple-ios", "aarch64-apple-ios-sim", "aarch64-linux-android", "armv7-linux-androideabi", "i686-linux-android", "x86_64-apple-ios", "x86_64-linux-android"],
    "raw_output": "raw/toolchain-raw.txt",
    "reproduce": "tools/spikes/lore-baseline/collect-baseline.sh /tmp/lore-upstream docs/phase-minus-1/lore-baseline",
}
(out / "toolchain-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")

meta = json.loads((raw / "cargo-metadata.json").read_text())
pkgs = []
for p in sorted(meta["packages"], key=lambda x: (x["name"], x["version"])):
    pkgs.append({
        "name": p["name"], "version": p["version"], "source": p.get("source"),
        "license": p.get("license"), "license_file": p.get("license_file"),
        "repository": p.get("repository"),
        "rust_version": p.get("rust_version"),
    })
inv = {
    "schema_version": "1.0",
    "task_id": "P-1-01",
    "lore_commit": manifest["lore"]["commit_sha"],
    "lockfile": {"path": "Cargo.lock", "sha256": subprocess.run("sha256sum /tmp/lore-upstream/Cargo.lock 2>/dev/null || shasum -a 256 /tmp/lore-upstream/Cargo.lock", shell=True, capture_output=True, text=True).stdout.split()[0]},
    "workspace_members": sorted(meta["workspace_members"]),
    "package_count": len(pkgs),
    "packages": pkgs,
    "c_cpp": {"language": "C11/C++17 via Apple clang", "third_party": "workspace `vendor/` contains header-only vendored sources; see upstream LICENSE/notices", "license_files": ["LICENSE", "notices", "vendor"]},
    "platform_sdks": {"ios": "iphoneos27.3 / iphonesimulator27.3", "android": "NDK 27.1.12297006, API 37 device, build-tools 36/37", "desktop": "macOS 26.7 arm64"},
}
(out / "dependency-inventory.json").write_text(json.dumps(inv, indent=2) + "\n")
print(f"wrote manifest with {len(tools)} tools and inventory with {len(pkgs)} packages")
