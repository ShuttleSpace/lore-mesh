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
OUT = PROJECT / "entry" / "libs" / "arm64-v8a" / "liblo_ohos.so"
HAP = PROJECT / "entry" / "build" / "default" / "outputs" / "default" / "entry-default-unsigned.hap"


def find_toolchain_with_target() -> Path | None:
    rustup = Path.home() / ".rustup" / "toolchains"
    for tc in sorted(rustup.glob("*")):
        if list((tc / "lib" / "rustlib" / TARGET / "lib").glob("libstd-*.rlib")):
            return tc
    return None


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
        expected = {"libs/arm64-v8a/liblo_ohos.so", "ets/modules.abc", "module.json"}
        missing = expected - names
        if missing:
            raise SystemExit(f"HAP missing entries: {sorted(missing)}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib-only", action="store_true", help="skip ArkTS HAP packaging")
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
    env = dict(os.environ)
    env["PATH"] = f"{tc / 'bin'}:{env.get('PATH', '')}"
    env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER"] = str(linker)
    flags = f"-L native={native / 'sysroot' / 'usr' / 'lib' / 'aarch64-linux-ohos'} -C link-arg=-lace_napi.z"
    env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " " + flags).strip()
    subprocess.run(
        ["cargo", "build", "-p", "lo-napi-ohos", "--target", TARGET, "--release"],
        cwd=ROOT, env=env, check=True,
    )
    built = ROOT / "target" / TARGET / "release" / "liblo_napi_ohos.so"
    OUT.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built, OUT)
    print(f"staged {OUT} ({OUT.stat().st_size} bytes)")
    if not args.lib_only:
        build_hap()
        print(f"packaged {HAP} ({HAP.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
