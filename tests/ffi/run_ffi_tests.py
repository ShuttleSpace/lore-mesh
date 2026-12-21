#!/usr/bin/env python3
"""Build lo-ffi, run Rust+C conformance tests, and emit ABI evidence."""
import json
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "docs/phase-3/evidence/P3-01-C-ABI"
LOG = []
FAILED = []


def run(cmd, cwd=ROOT):
    LOG.append("$ " + " ".join(str(c) for c in cmd))
    p = subprocess.run(cmd, cwd=cwd, text=True, capture_output=True)
    LOG.append(p.stdout)
    if p.stderr:
        LOG.append(p.stderr)
    LOG.append(f"[exit {p.returncode}]\n")
    if p.returncode != 0:
        FAILED.append(" ".join(str(c) for c in cmd))
    return p


def main() -> int:
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    run(["cargo", "build", "--offline", "-p", "lo-ffi"])
    run(["cargo", "test", "--offline", "-p", "lo-ffi", "--", "--quiet"])
    lib = ROOT / "target/debug/liblo_ffi.dylib"
    exe = ROOT / "target/ffi-c-abi-test"
    cc = run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror",
              "-I", str(ROOT / "contracts/c"), str(ROOT / "tests/ffi/test_c_abi.c"),
              "-L", str(ROOT / "target/debug"), "-llo_ffi",
              "-Wl,-rpath," + str(ROOT / "target/debug"), "-lpthread", "-o", str(exe)])
    if cc.returncode == 0:
        run([str(exe)])
    # C++ header compatibility compile check.
    cpp = ROOT / "tests/ffi/header_cpp_check.cpp"
    cpp.write_text('#include "lo_public.h"\nstatic_assert(LO_ABI_VERSION == 1, "abi");\nint main(){return 0;}\n')
    run(["c++", "-std=c++17", "-I", str(ROOT / "contracts/c"), str(cpp), "-o", str(ROOT / "target/ffi-cpp-header-test")])
    run([str(ROOT / "target/ffi-cpp-header-test")])
    manifest = run([sys.executable, str(ROOT / "bindings/c/generate_abi_manifest.py"), str(lib)])
    (EVIDENCE / "abi-manifest.json").write_text(manifest.stdout)
    run(["python3", "-m", "json.tool", str(EVIDENCE / "abi-manifest.json")])
    shutil.copyfile(ROOT / "contracts/c/lo_public.h", EVIDENCE / "lo.h")
    LOG.append("\nRESULT: " + ("FAIL: " + "; ".join(FAILED) if FAILED else "PASS"))
    (EVIDENCE / "ffi-conformance.log").write_text("\n".join(LOG))
    print("PASS" if not FAILED else "FAIL: " + "; ".join(FAILED))
    return 0 if not FAILED else 1


if __name__ == "__main__":
    raise SystemExit(main())
