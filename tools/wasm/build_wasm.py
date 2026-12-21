#!/usr/bin/env python3
"""Build lo-wasm and generate browser wasm-bindgen package."""
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGET = "wasm32-unknown-unknown"
CRATE = "lo-wasm"
OUT = ROOT / "bindings" / "web" / "pkg"


def main() -> int:
    for tool in ("cargo", "wasm-bindgen"):
        if shutil.which(tool) is None:
            print(f"missing required tool: {tool}", file=sys.stderr)
            return 2
    subprocess.run(
        ["cargo", "build", "-p", CRATE, "--target", TARGET, "--release"],
        cwd=ROOT,
        check=True,
    )
    wasm = ROOT / "target" / TARGET / "release" / "lo_wasm.wasm"
    OUT.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            "wasm-bindgen",
            str(wasm),
            "--target",
            "web",
            "--out-dir",
            str(OUT),
            "--out-name",
            "lo_wasm",
        ],
        cwd=ROOT,
        check=True,
    )
    if not (OUT / "lo_wasm_bg.wasm").exists():
        print("wasm-bindgen did not produce lo_wasm_bg.wasm", file=sys.stderr)
        return 2
    print(f"built {OUT / 'lo_wasm_bg.wasm'} ({(OUT / 'lo_wasm_bg.wasm').stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
