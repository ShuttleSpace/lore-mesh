#!/usr/bin/env python3
"""Run OHOS ArkTS/NAPI smoke on a HarmonyOS emulator (starts the configured emulator if needed)."""
import argparse
import json
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-03-OHOS-PACKAGING"
SDK = Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony")
HDC = SDK / "toolchains/hdc"
EMULATOR = Path("/Applications/DevEco-Studio.app/Contents/tools/emulator/Emulator")
HAP = ROOT / "platforms/ohos/entry/build/default/outputs/default/entry-default-unsigned.hap"
BUNDLE = "com.loremesh.ohos"
ABILITY = "EntryAbility"


def run(cmd, timeout=120):
    r = subprocess.run([str(c) for c in cmd], cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def hdc(target, *args, timeout=120):
    return run([HDC, "-t", target, *args], timeout=timeout)


def targets():
    rc, out = run([HDC, "list", "targets"])
    return [x.strip() for x in out.splitlines() if x.strip() and not x.strip().startswith("[")]


def booted(target):
    rc, out = hdc(target, "shell", "param", "get", "bootevent.boot.completed")
    return rc == 0 and out.strip() == "true"


def dump_layout(target, path):
    hdc(target, "shell", "uitest", "dumpLayout", "-p", path)
    rc, out = hdc(target, "shell", "cat", path)
    assert rc == 0, out
    return json.loads(out)


def find_text(node, needle):
    text = node.get("attributes", {}).get("text", "")
    if needle in text:
        return text, node.get("attributes", {}).get("bounds", "")
    for child in node.get("children", []):
        found = find_text(child, needle)
        if found:
            return found
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--emulator", default="Mate X7")
    ap.add_argument("--timeout", type=int, default=180)
    args = ap.parse_args()
    log = []
    run([sys.executable, "tests/platform/ohos/run_ohos_tests.py"])
    active = targets()
    if not active:
        if not EMULATOR.exists():
            print("missing HarmonyOS emulator binary")
            return 2
        log.append(f"starting emulator {args.emulator}")
        subprocess.Popen([str(EMULATOR), "-start", args.emulator, "-noWindow"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.time() + args.timeout
        while time.time() < deadline and not targets():
            time.sleep(2)
        active = targets()
    assert active, "no hdc target after emulator start"
    target = active[0]
    log.append(f"hdc target: {target}")
    deadline = time.time() + args.timeout
    while time.time() < deadline and not booted(target):
        time.sleep(2)
    assert booted(target), "emulator boot not completed"
    rc, out = hdc(target, "shell", "param", "get", "const.product.model")
    model = out.strip()
    rc, out = hdc(target, "shell", "uname", "-m")
    arch = out.strip()
    log.append(f"device: model={model} arch={arch}")
    rc, out = hdc(target, "install", "-r", str(HAP))
    log.append(out.strip())
    assert rc == 0 and "successfully" in out.lower(), out
    rc, out = hdc(target, "shell", "aa", "start", "-a", ABILITY, "-b", BUNDLE)
    log.append(out.strip())
    assert rc == 0 and "successfully" in out.lower(), out
    time.sleep(3)
    layout = dump_layout(target, "/data/local/tmp/lo_mesh_layout.json")
    caps = find_text(layout, "capabilities:")
    button = find_text(layout, "Run NAPI host smoke")
    assert caps and "ohos-arm64" in caps[0], f"capabilities not rendered: {caps}"
    assert button, "NAPI smoke button not found"
    log.append(f"capabilities rendered: {caps[0][:120]}")
    nums = [int(x) for x in re.findall(r"\d+", button[1])]
    x, y = (nums[0] + nums[2]) // 2, (nums[1] + nums[3]) // 2
    rc, out = hdc(target, "shell", "uitest", "uiInput", "click", str(x), str(y))
    log.append(f"click ({x},{y}): {out.strip()}")
    time.sleep(2)
    layout2 = dump_layout(target, "/data/local/tmp/lo_mesh_layout2.json")
    smoke = find_text(layout2, "smoke:")
    assert smoke and smoke[0] == "smoke: PASS", f"smoke failed: {smoke}"
    log.append(smoke[0])
    EVID.mkdir(parents=True, exist_ok=True)
    (EVID / "ohos-emulator-e2e.log").write_text("\n".join(log) + "\n")
    summary_path = EVID / "ohos-packaging-summary.json"
    summary = json.loads(summary_path.read_text()) if summary_path.exists() else {}
    summary["emulator"] = {
        "status": "PASS",
        "target": target,
        "model": model,
        "arch": arch,
        "device_type": "HarmonyOS emulator",
        "checks": ["unsigned HAP install", "EntryAbility launch", "NAPI getCapabilities render", "NAPI writeFile/readFile UI smoke"],
        "smoke_result": smoke[0],
        "evidence": "docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-emulator-e2e.log",
    }
    summary_path.write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary["emulator"], indent=2))


if __name__ == "__main__":
    raise SystemExit(main())
