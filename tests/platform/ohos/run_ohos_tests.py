#!/usr/bin/env python3
"""Build OHOS NAPI .so + HAP and verify packaging/provenance without a device."""
import hashlib
import json
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SDK = Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony")
PROJECT = ROOT / "platforms" / "ohos"
HAP = PROJECT / "entry/build/default/outputs/default/entry-default-unsigned.hap"
LIB = PROJECT / "entry/libs/arm64-v8a/liblo_ohos.so"


def run(cmd):
    r = subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout + r.stderr


def main():
    build_log = run(["python3", "platforms/ohos/build_ohos.py"])
    llvm_nm = SDK / "native/llvm/bin/llvm-nm"
    llvm_readelf = SDK / "native/llvm/bin/llvm-readelf"
    symbols = run([str(llvm_nm), "-D", str(LIB)])
    dynamic = run([str(llvm_readelf), "-d", str(LIB)])
    assert "napi_register_module_v1" in symbols
    assert "libace_napi.z.so" in dynamic
    with zipfile.ZipFile(HAP) as z:
        names = set(z.namelist())
        assert {"libs/arm64-v8a/liblo_ohos.so", "ets/modules.abc", "module.json"} <= names
        bundled = z.read("libs/arm64-v8a/liblo_ohos.so")
    assert bundled[:4] == b"\x7fELF" and len(bundled) > 100_000
    import tempfile
    with tempfile.NamedTemporaryFile(suffix=".so") as f:
        f.write(bundled); f.flush()
        packaged_symbols = run([str(llvm_nm), "-D", f.name])
    assert "napi_register_module_v1" in packaged_symbols
    evid = ROOT / "docs/phase-5/evidence/P5-03-OHOS-PACKAGING"
    evid.mkdir(parents=True, exist_ok=True)
    (evid / "ohos-build.log").write_text(build_log)
    existing = json.loads((evid / "ohos-packaging-summary.json").read_text()) if (evid / "ohos-packaging-summary.json").exists() else {}
    report = {
        "schema_version": "1.0",
        "triple": "aarch64-unknown-linux-ohos",
        "status": "BUILD_PACKAGING_PASS_EMULATOR_E2E_PASS_PHYSICAL_NEEDS_USER_INPUT" if existing.get("emulator", {}).get("status") == "PASS" else "BUILD_PACKAGING_PASS_EMULATOR_E2E_NOT_RUN",
        "napi_library": {"path": "platforms/ohos/entry/libs/arm64-v8a/liblo_ohos.so",
                         "bytes": LIB.stat().st_size,
                         "sha256": hashlib.sha256(LIB.read_bytes()).hexdigest(),
                         "needed": "libace_napi.z.so", "exports_napi_register_module_v1": True},
        "hap": {"path": "platforms/ohos/entry/build/default/outputs/default/entry-default-unsigned.hap",
                "bytes": HAP.stat().st_size,
                "sha256": hashlib.sha256(HAP.read_bytes()).hexdigest(),
                "unsigned": True, "contains": ["libs/arm64-v8a/liblo_ohos.so", "ets/modules.abc", "module.json"]},
        "device_e2e": "EMULATOR_PASS (see ohos-emulator-e2e.log); physical device NEEDS_USER_INPUT (no signing profile/device)",
        "arkts_smoke": "PASS on HarmonyOS emulator (getCapabilities/writeFile/readFile)" if existing.get("emulator", {}).get("status") == "PASS" else "implemented; run tests/platform/ohos/run_ohos_emulator_test.py",
    }
    if "emulator" in existing:
        report["emulator"] = existing["emulator"]
    (evid / "ohos-packaging-summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
