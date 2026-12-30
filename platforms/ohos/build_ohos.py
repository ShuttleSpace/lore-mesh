#!/usr/bin/env python3
"""Build the HarmonyOS NAPI library, stage it, and package the ArkTS HAP."""
import argparse
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SDK = Path(os.environ.get("OHOS_SDK", "/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony"))
TARGET = "aarch64-unknown-linux-ohos"
PROJECT = ROOT / "platforms" / "ohos"
LIBDIR = PROJECT / "entry" / "libs" / "arm64-v8a"
OUT = LIBDIR / "liblo_ohos.so"
HAP = PROJECT / "entry" / "build" / "default" / "outputs" / "default" / "entry-default-unsigned.hap"
LO_SOURCE = Path(os.environ.get("LO_OHOS_LORE_SOURCE", "/tmp/lore-upstream-ohos"))
PATCH = PROJECT / "patches" / "lore-ohos.patch"


def find_toolchain_with_target() -> Path | None:
    rustup = Path.home() / ".rustup" / "toolchains"
    for tc in sorted(rustup.glob("*")):
        if list((tc / "lib" / "rustlib" / TARGET / "lib").glob("libstd-*.rlib")):
            return tc
    return None


def ohos_env(tc: Path, native: Path, extra_rustflags: str = "") -> dict:
    linker = native / "llvm" / "bin" / "aarch64-unknown-linux-ohos-clang"
    sysroot = native / "sysroot"
    env = dict(os.environ)
    env["PATH"] = f"{tc / 'bin'}:{native / 'llvm' / 'bin'}:{env.get('PATH', '')}"
    env["RUSTC"] = str(tc / "bin" / "rustc")
    env["CC_aarch64_unknown_linux_ohos"] = str(linker)
    env["CXX_aarch64_unknown_linux_ohos"] = str(native / "llvm" / "bin" / "aarch64-unknown-linux-ohos-clang++")
    env["CFLAGS_aarch64_unknown_linux_ohos"] = f"--sysroot={sysroot} -I{sysroot / 'usr/include/aarch64-linux-ohos'}"
    env["CXXFLAGS_aarch64_unknown_linux_ohos"] = env["CFLAGS_aarch64_unknown_linux_ohos"]
    env["AR_aarch64_unknown_linux_ohos"] = str(native / "llvm" / "bin" / "llvm-ar")
    env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER"] = str(linker)
    flags = f"-L native={sysroot / 'usr/lib/aarch64-linux-ohos'} -C link-arg=--sysroot={sysroot}"
    if extra_rustflags:
        flags += " " + extra_rustflags
    env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " " + flags).strip()
    return env


def ensure_lore_patch() -> None:
    """Apply nanolize's tracked OHOS compatibility patch to the upstream Lore checkout once."""
    if not PATCH.exists():
        return
    already = subprocess.run(
        ["git", "-C", str(LO_SOURCE), "apply", "--reverse", "--check", str(PATCH)],
        capture_output=True, text=True,
    )
    if already.returncode == 0:
        return
    subprocess.run(["git", "-C", str(LO_SOURCE), "apply", "--check", str(PATCH)], check=True)
    subprocess.run(["git", "-C", str(LO_SOURCE), "apply", str(PATCH)], check=True)


def build_lo_cli(tc: Path, native: Path) -> None:
    """Cross-compile the Lo CLI and bundle it for object-store and VCS commands."""
    env = ohos_env(tc, native)
    subprocess.run(
        ["cargo", "build", "-p", "lo-cli", "--bin", "lo", "--target", TARGET, "--release"],
        cwd=ROOT, env=env, check=True,
    )
    shutil.copy2(ROOT / "target" / TARGET / "release" / "lo", LIBDIR / "liblo_cli.so")
    (LIBDIR / "liblo_cli.so").chmod(0o755)
    print(f"staged {LIBDIR / 'liblo_cli.so'} ({(LIBDIR / 'liblo_cli.so').stat().st_size} bytes)")


def build_lore_cli(tc: Path, native: Path) -> None:
    """Cross-compile the upstream Lore CLI and bundle it for OHOS VCS/sync."""
    if not LO_SOURCE.exists():
        raise SystemExit(f"missing Lore source for OHOS VCS build: {LO_SOURCE}")
    ensure_lore_patch()
    env = ohos_env(tc, native)
    subprocess.run(
        ["cargo", "build", "-p", "lore-client", "--bin", "lore", "--target", TARGET, "--release",
         "--manifest-path", str(LO_SOURCE / "Cargo.toml")],
        cwd=ROOT, env=env, check=True,
    )
    shutil.copy2(ROOT / "target" / TARGET / "release" / "lore", LIBDIR / "liblore_cli.so")
    (LIBDIR / "liblore_cli.so").chmod(0o755)
    print(f"staged {LIBDIR / 'liblore_cli.so'} ({(LIBDIR / 'liblore_cli.so').stat().st_size} bytes)")


def build_hap() -> None:
    deveco = SDK.parents[2] / "tools"
    node = deveco / "node" / "bin" / "node"
    hvigor = deveco / "hvigor" / "bin" / "hvigorw.js"
    if not node.exists() or not hvigor.exists():
        raise SystemExit(f"missing DevEco hvigor tools under {deveco}")
    env = dict(os.environ)
    env.setdefault("DEVECO_SDK_HOME", str(SDK.parents[1]))
    subprocess.run(
        [str(node), str(hvigor), "assembleHap", "--mode", "module",
         "-p", "product=default", "-p", "module=entry@default", "--no-daemon"],
        cwd=PROJECT, env=env, check=True,
    )
    if not HAP.exists():
        raise SystemExit(f"missing HAP output: {HAP}")
    with zipfile.ZipFile(HAP) as z:
        names = set(z.namelist())
        expected = {
            "libs/arm64-v8a/liblo_ohos.so",
            "libs/arm64-v8a/liblo_cli.so",
            "ets/modules.abc",
            "module.json",
        }
        missing = expected - names
        if missing:
            raise SystemExit(f"HAP missing entries: {sorted(missing)}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib-only", action="store_true", help="skip ArkTS HAP packaging")
    ap.add_argument(
        "--vcs",
        action="store_true",
        help="also build and bundle the upstream Lore CLI for VCS/sync",
    )
    args = ap.parse_args()
    native = SDK / "native"
    linker = native / "llvm" / "bin" / "aarch64-unknown-linux-ohos-clang"
    if not linker.exists():
        print(f"missing OHOS clang: {linker}", file=sys.stderr)
        return 2
    tc = find_toolchain_with_target()
    if tc is None:
        print(f"missing Rust target {TARGET}; install with rustup target add {TARGET}", file=sys.stderr)
        return 2
    env = ohos_env(tc, native, "-C link-arg=-lace_napi.z")
    subprocess.run(
        ["cargo", "build", "-p", "lo-napi-ohos", "--target", TARGET, "--release"],
        cwd=ROOT, env=env, check=True,
    )
    built = ROOT / "target" / TARGET / "release" / "liblo_napi_ohos.so"
    LIBDIR.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built, OUT)
    print(f"staged {OUT} ({OUT.stat().st_size} bytes)")
    if args.vcs:
        build_lore_cli(tc, native)
    if not args.lib_only:
        build_lo_cli(tc, native)
        build_hap()
        print(f"packaged {HAP} ({HAP.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
