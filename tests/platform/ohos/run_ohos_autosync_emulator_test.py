#!/usr/bin/env python3
"""Run OHOS auto-sync UI/WorkScheduler + CLI sync E2E on a HarmonyOS emulator.

The unsigned emulator blocks app-sandbox exec of bundled CLIs (SELinux EACCES),
so this runner verifies WorkScheduler registration, UI persistence, taskpool
NAPI invocation/error reporting, and separately proves OHOS CLI sync via hdc.
"""
import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC"
SDK = Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony")
HDC = SDK / "toolchains/hdc"
EMULATOR = Path("/Applications/DevEco-Studio.app/Contents/tools/emulator/Emulator")
HAP = ROOT / "platforms/ohos/entry/build/default/outputs/default/entry-default-unsigned.hap"
LO_CLI = ROOT / "platforms/ohos/entry/libs/arm64-v8a/liblo_cli.so"
LORE_CLI = ROOT / "platforms/ohos/entry/libs/arm64-v8a/liblore_cli.so"
BUNDLE = "com.loremesh.ohos"
ABILITY = "EntryAbility"
WORK_ABILITY = "SyncWorkAbility"
WORK_ID = "5102"
MARKER = "ohos-autosync-marker.txt"
SANDBOX_REPO = "/data/storage/el2/base/haps/entry/files/autosync-home/repo"
DEVICE_REPO = "/data/local/tmp/ohos-autosync-home/repo"


def run(cmd, timeout=180, env=None, cwd=None):
    result = subprocess.run(
        [str(item) for item in cmd],
        text=True,
        capture_output=True,
        timeout=timeout,
        env=env,
        cwd=cwd,
    )
    return result.returncode, (result.stdout or "") + (result.stderr or "")


def hdc(target, *args, timeout=180):
    return run([HDC, "-t", target, *args], timeout=timeout)


def targets():
    rc, out = run([HDC, "list", "targets"], timeout=30)
    return [line.strip() for line in out.splitlines() if line.strip() and not line.startswith("[")]


def booted(target):
    rc, out = hdc(target, "shell", "param", "get", "bootevent.boot.completed", timeout=15)
    return rc == 0 and out.strip() == "true"


def free_ports():
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as tcp:
            tcp.bind(("0.0.0.0", 0))
            port = tcp.getsockname()[1]
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as http:
            http.bind(("0.0.0.0", 0))
            http_port = http.getsockname()[1]
        if http_port != port:
            return port, http_port
    raise RuntimeError("could not allocate free ports")


def wait_health(http_port, timeout=30):
    deadline = time.time() + timeout
    last = ""
    url = f"http://127.0.0.1:{http_port}/health_check"
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as response:
                if response.status == 200:
                    return
        except Exception as error:
            last = str(error)
        time.sleep(0.3)
    raise RuntimeError(f"loreserver health check failed: {last}")


def host_ip():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.connect(("8.8.8.8", 80))
        return sock.getsockname()[0]
    finally:
        sock.close()


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def find_node(layout, *, identifier=None, text=None):
    matches = []

    def walk(node):
        attrs = node.get("attributes", {})
        if identifier is not None and attrs.get("id") == identifier:
            matches.append(attrs)
        if text is not None and attrs.get("text") == text:
            matches.append(attrs)
        for child in node.get("children", []):
            walk(child)

    walk(layout)
    return matches[0] if matches else None


def bounds_center(bounds):
    numbers = [int(value) for value in re.findall(r"\d+", bounds)]
    if len(numbers) < 4:
        raise RuntimeError(f"invalid bounds: {bounds}")
    return (numbers[0] + numbers[2]) // 2, (numbers[1] + numbers[3]) // 2


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--emulator", default="Mate X7")
    parser.add_argument("--loreserver", default="/tmp/lore-target/release/loreserver")
    parser.add_argument("--lore", default="/tmp/lore-target/release/lore")
    parser.add_argument("--cli", default=str(ROOT / "target/release/lo"))
    parser.add_argument("--host-ip", default="")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--skip-hap-install", action="store_true")
    parser.add_argument("--keep-temp", action="store_true")
    parser.add_argument("--no-save", action="store_true")
    args = parser.parse_args()

    for path in (Path(args.loreserver), Path(args.lore), Path(args.cli)):
        assert path.exists(), f"missing {path}"

    tmp = Path(tempfile.mkdtemp(prefix="lo-ohos-autosync-"))
    server = None
    logs = []
    checks = []
    saved_log = False
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())

    def record(text):
        logs.append(text)

    def check(ok, name):
        checks.append({"name": name, "passed": bool(ok)})
        record(("PASS " if ok else "FAIL ") + name)
        print(("PASS " if ok else "FAIL ") + name, flush=True)
        return ok

    try:
        if not args.skip_build:
            rc, out = run(
                [sys.executable, str(ROOT / "platforms/ohos/build_ohos.py")],
                timeout=1200,
                cwd=ROOT,
            )
            record(f"build HAP rc={rc}\n{out[-4000:]}")
            assert rc == 0 and HAP.exists(), out
        assert HAP.exists(), f"missing HAP {HAP}"
        assert LO_CLI.exists() and LORE_CLI.exists(), "missing staged OHOS CLIs"

        with zipfile.ZipFile(HAP) as archive:
            names = set(archive.namelist())
            module = json.loads(archive.read("module.json"))
            extensions = module.get("module", {}).get("extensionAbilities", [])
            sync_extension = [
                item for item in extensions
                if item.get("name") == WORK_ABILITY and item.get("type") == "workScheduler"
            ]
            required = {
                "libs/arm64-v8a/liblo_ohos.so",
                "libs/arm64-v8a/liblo_cli.so",
                "libs/arm64-v8a/liblore_cli.so",
                "ets/modules.abc",
            }
            check(
                bool(sync_extension) and required.issubset(names),
                "OHOS HAP contains WorkScheduler extension and bundled CLIs",
            )

        active = targets()
        if not active:
            if not EMULATOR.exists():
                raise RuntimeError("missing HarmonyOS emulator binary")
            record(f"starting emulator {args.emulator}")
            subprocess.Popen(
                [str(EMULATOR), "-start", args.emulator, "-noWindow"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            deadline = time.time() + 180
            while time.time() < deadline and not targets():
                time.sleep(2)
            active = targets()
        assert active, "no hdc target after emulator start"
        target = active[0]
        record(f"hdc target: {target}")
        deadline = time.time() + 240
        while time.time() < deadline and not booted(target):
            time.sleep(2)
        assert booted(target), "emulator boot not completed"
        rc, out = hdc(target, "shell", "param", "get", "const.product.model")
        model = out.strip()
        rc, out = hdc(target, "shell", "uname", "-m")
        arch = out.strip()
        record(f"device: model={model} arch={arch}")

        # Stage exec-capable CLIs for the hdc-driven sync proof.
        loader_cache = Path(tempfile.gettempdir()) / "ld-musl-aarch64.so.1"
        if not loader_cache.exists():
            rc, out = hdc(target, "file", "recv", "/lib/ld-musl-aarch64.so.1", str(loader_cache))
            assert rc == 0 and loader_cache.exists(), out
        for source, destination in (
            (loader_cache, "/data/local/tmp/ld-musl-aarch64.so.1"),
            (LO_CLI, "/data/local/tmp/lo_ohos_cli"),
            (LORE_CLI, "/data/local/tmp/lo_ohos_lore"),
        ):
            rc, out = hdc(target, "file", "send", str(source), destination)
            assert rc == 0, out
        rc, out = hdc(
            target,
            "shell",
            "chmod",
            "755",
            "/data/local/tmp/ld-musl-aarch64.so.1",
            "/data/local/tmp/lo_ohos_cli",
            "/data/local/tmp/lo_ohos_lore",
        )
        assert rc == 0, out

        ip = args.host_ip or host_ip()
        port, http_port = free_ports()
        server_dir = tmp / "server"
        server_dir.mkdir()
        server_home = tmp / "server-home"
        server_home.mkdir()
        server_log = server_dir / "loreserver.log"
        server_env = dict(
            os.environ,
            HOME=str(server_home),
            TMPDIR=str(server_dir),
            LORE__SERVER__GRPC__HOST="0.0.0.0",
            LORE__SERVER__HTTP__HOST="127.0.0.1",
            LORE__SERVER__QUIC__ENABLED="false",
            LORE__SERVER__GRPC__PORT=str(port),
            LORE__SERVER__QUIC__PORT=str(port),
            LORE__SERVER__HTTP__PORT=str(http_port),
            RUST_LOG="warn",
        )
        with server_log.open("w") as sink:
            server = subprocess.Popen(
                [args.loreserver],
                cwd=server_dir,
                env=server_env,
                stdout=sink,
                stderr=subprocess.STDOUT,
            )
        wait_health(http_port)
        check(True, "real loreserver starts for OHOS emulator autosync")

        repo_url = f"grpc://{ip}:{port}/ohos-autosync-{int(time.time())}"
        host_home = tmp / "host-home"
        host_home.mkdir()
        host_env = dict(
            os.environ,
            HOME=str(host_home),
            TMPDIR=str(tmp),
            LO_LORE_BIN=args.lore,
            LO_IDENTITY="ohos-autosync-host@localhost",
        )
        host_repo = tmp / "host-repo"

        def host_lo(*cli_args, cwd=None):
            rc, out = run(
                [args.cli, "--json", *cli_args],
                cwd=cwd if cwd is not None else (host_repo if host_repo.exists() else tmp),
                env=host_env,
                timeout=180,
            )
            record(f"$ host lo {' '.join(cli_args)} -> rc={rc}\n{out[-2000:]}")
            return rc, out

        rc, out = host_lo("init", repo_url, str(host_repo))
        assert rc == 0 and '"ok":true' in out, out
        marker = host_repo / MARKER
        marker.write_text("seed-v1")
        for cli_args in (("stage", MARKER), ("commit", "ohos autosync seed"), ("push",)):
            rc, out = host_lo(*cli_args)
            assert rc == 0 and '"ok":true' in out, out
        check(True, "host publishes initial repository revision")

        # HDC-driven OHOS CLI proof against the same loreserver.
        device_home = "/data/local/tmp/ohos-autosync-home"
        hdc(target, "shell", f"mkdir -p {device_home} {device_home}/.config")

        def device_cli(*cli_args, repo_path=None, timeout=180):
            command = [
                f"HOME={device_home}",
                f"XDG_CONFIG_HOME={device_home}/.config",
                "LO_LORE_BIN=/data/local/tmp/lo_ohos_lore",
                "/data/local/tmp/ld-musl-aarch64.so.1",
                "/data/local/tmp/lo_ohos_cli",
                "--json",
            ]
            if repo_path is not None:
                command += ["--repo", repo_path]
            command += list(cli_args)
            script = " ".join(
                part if index < 3 and "=" in part and not part.startswith("/") else shlex.quote(part)
                for index, part in enumerate(command)
            )
            rc, out = hdc(target, "shell", script, timeout=timeout)
            record(f"$ device {script} -> rc={rc}\n{out[-2000:]}")
            return rc, out

        rc, out = device_cli("clone", repo_url, DEVICE_REPO)
        dc_clone_ok = rc == 0 and '"ok":true' in out
        check(dc_clone_ok, "OHOS CLI clones shared repository via hdc")
        rc, out = hdc(target, "shell", f"cat {DEVICE_REPO}/{MARKER}")
        check(out.strip() == "seed-v1", "OHOS CLI clone content matches seed")

        marker.write_text("emulator-v2")
        for cli_args in (("stage", MARKER), ("commit", "emulator v2"), ("push",)):
            rc, out = host_lo(*cli_args)
            assert rc == 0 and '"ok":true' in out, out
        rc, out = device_cli("sync", repo_path=DEVICE_REPO)
        dc_sync_ok = rc == 0 and '"ok":true' in out
        check(dc_sync_ok, "OHOS CLI sync pulls new revision via hdc")
        rc, out = hdc(target, "shell", f"cat {DEVICE_REPO}/{MARKER}")
        check(out.strip() == "emulator-v2", "OHOS CLI sync applies emulator-v2 content")

        # Install clean app data and launch the real UI.
        rc, out = hdc(target, "install", "-r", str(HAP), timeout=300)
        record(f"install HAP rc={rc}: {out.strip()}")
        assert rc == 0 and "successfully" in out.lower(), out
        hdc(target, "shell", "aa", "force-stop", BUNDLE)
        rc, out = hdc(target, "shell", "bm", "clean", "-n", BUNDLE, "-d")
        record(f"clean app data rc={rc}: {out.strip()}")
        assert rc == 0 and "successfully" in out.lower(), out
        time.sleep(1)
        rc, out = hdc(target, "shell", "aa", "start", "-a", ABILITY, "-b", BUNDLE)
        record(f"start EntryAbility rc={rc}: {out.strip()}")
        assert rc == 0, out
        time.sleep(3)

        def layout():
            remote = "/data/local/tmp/ohos-autosync-layout.json"
            hdc(target, "shell", "uitest", "dumpLayout", "-p", remote)
            rc, out = hdc(target, "shell", "cat", remote)
            if rc != 0 or "{" not in out:
                return {}
            try:
                return json.loads(out[out.index("{"):])
            except Exception:
                return {}

        def click_xy(x, y):
            rc, out = hdc(
                target, "shell", "uitest", "uiInput", "click", str(x), str(y), timeout=30
            )
            if rc != 0:
                return False
            if "No Error" in out:
                return True
            return "error" not in out.lower() and "fail" not in out.lower()

        def click_node(identifier=None, text=None):
            tree = layout()
            node = find_node(tree, identifier=identifier, text=text)
            assert node is not None, f"missing UI node id={identifier} text={text}"
            x, y = bounds_center(node["bounds"])
            assert click_xy(x, y), f"click failed for id={identifier} text={text}"
            time.sleep(0.6)

        def type_into(identifier, value):
            tree = layout()
            node = find_node(tree, identifier=identifier)
            assert node is not None, f"missing text input {identifier}"
            x, y = bounds_center(node["bounds"])
            assert click_xy(x, y)
            time.sleep(0.4)
            rc, out = hdc(
                target,
                "shell",
                "uitest",
                "uiInput",
                "inputText",
                str(x),
                str(y),
                value,
                timeout=30,
            )
            record(f"inputText {identifier} rc={rc} {out.strip()}")
            time.sleep(0.4)
            hdc(target, "shell", "uitest", "uiInput", "keyEvent", "Back", timeout=30)
            time.sleep(0.6)

        tree = layout()
        caps = find_node(tree, identifier="capabilities_probe")
        if caps is None:
            caps = find_node(tree, text="capabilities:")
        if caps is None:
            # capabilities text is dynamically formatted; locate by prefix.
            def find_caps(node):
                attrs = node.get("attributes", {})
                if str(attrs.get("text", "")).startswith("capabilities:"):
                    return attrs
                for child in node.get("children", []):
                    found = find_caps(child)
                    if found:
                        return found
                return None

            caps = find_caps(tree)
        check(
            caps is not None and "ohos-arm64" in caps.get("text", ""),
            "OHOS UI renders NAPI capabilities",
        )
        required_ids = [
            "repo_path_input",
            "enable_auto_sync",
            "save_schedule_button",
            "sync_now_button",
            "sync_status",
            "sync_detail",
            "sync_schedule",
        ]
        present_ids = [item for item in required_ids if find_node(tree, identifier=item)]
        check(
            len(present_ids) == len(required_ids),
            "OHOS UI renders repository, toggle, buttons and sync status controls",
        )

        # Existing NAPI host smoke remains functional.
        click_node(text="Run NAPI host smoke")
        time.sleep(1.5)
        smoke = find_node(layout(), text="smoke: PASS")
        check(smoke is not None, "OHOS NAPI host smoke still passes")

        type_into("repo_path_input", SANDBOX_REPO)
        repo_node = find_node(layout(), identifier="repo_path_input")
        check(
            repo_node is not None and repo_node.get("text") == SANDBOX_REPO,
            "OHOS UI accepts repository path",
        )

        toggle = find_node(layout(), identifier="enable_auto_sync")
        if toggle is None or str(toggle.get("checked", "")).lower() != "true":
            click_node(identifier="enable_auto_sync")
        time.sleep(0.8)
        toggle = find_node(layout(), identifier="enable_auto_sync")
        check(
            toggle is not None and str(toggle.get("checked", "")).lower() == "true",
            "OHOS UI enables automatic sync toggle",
        )

        click_node(identifier="save_schedule_button")
        scheduled = False
        schedule_text = ""
        detail_text = ""
        deadline = time.time() + 15
        while time.time() < deadline:
            tree = layout()
            schedule = find_node(tree, identifier="sync_schedule")
            detail = find_node(tree, identifier="sync_detail")
            schedule_text = schedule.get("text", "") if schedule else ""
            detail_text = detail.get("text", "") if detail else ""
            if "SCHEDULED" in schedule_text and WORK_ID in schedule_text:
                scheduled = True
                break
            time.sleep(0.5)
        check(
            scheduled,
            "OHOS WorkScheduler registers periodic work and UI reports SCHEDULED",
        )
        check(
            "Automatic sync scheduled" in detail_text,
            "OHOS UI records scheduling confirmation",
        )

        rc, config_raw = hdc(
            target,
            "shell",
            "cat",
            f"/data/app/el2/100/base/{BUNDLE}/haps/entry/files/autosync-config.json",
        )
        config_ok = False
        try:
            config = json.loads(config_raw.strip())
            config_ok = config.get("repoPath") == SANDBOX_REPO and config.get("autoSync") is True
        except Exception:
            config_ok = False
        check(config_ok, "OHOS persisted repository path and auto-sync setting")

        rc, bundle_dump = hdc(target, "shell", "bm", "dump", "-n", BUNDLE)
        check(
            WORK_ABILITY in bundle_dump and "workScheduler" in bundle_dump,
            "OHOS bundle registers SyncWorkAbility as a workScheduler extension",
        )

        # Persistence across force-stop/relaunch.
        hdc(target, "shell", "aa", "force-stop", BUNDLE)
        time.sleep(1)
        rc, out = hdc(target, "shell", "aa", "start", "-a", ABILITY, "-b", BUNDLE)
        assert rc == 0, out
        time.sleep(3)
        persisted = False
        deadline = time.time() + 20
        while time.time() < deadline:
            tree = layout()
            repo_node = find_node(tree, identifier="repo_path_input")
            toggle = find_node(tree, identifier="enable_auto_sync")
            schedule = find_node(tree, identifier="sync_schedule")
            if (
                repo_node is not None
                and repo_node.get("text") == SANDBOX_REPO
                and toggle is not None
                and str(toggle.get("checked", "")).lower() == "true"
                and schedule is not None
                and "SCHEDULED" in schedule.get("text", "")
            ):
                persisted = True
                break
            time.sleep(0.5)
        check(
            persisted,
            "OHOS UI persists path, toggle and WorkScheduler state across relaunch",
        )

        # Exercise the taskpool -> NAPI sync path. On the unsigned emulator the
        # app sandbox denies exec, so the expected result is a clear FAILED state.
        click_node(identifier="sync_now_button")
        sync_status = ""
        sync_detail = ""
        sandbox_exec_blocked = False
        deadline = time.time() + 30
        while time.time() < deadline:
            tree = layout()
            status = find_node(tree, identifier="sync_status")
            detail = find_node(tree, identifier="sync_detail")
            sync_status = status.get("text", "") if status else ""
            sync_detail = detail.get("text", "") if detail else ""
            if "FAILED" in sync_status or "SUCCEEDED" in sync_status:
                sandbox_exec_blocked = (
                    "Permission denied" in sync_detail or "os error 13" in sync_detail
                )
                break
            time.sleep(0.5)
        record(f"sync_now status={sync_status} detail={sync_detail}")
        check(
            "FAILED" in sync_status and sync_detail.strip() != "",
            "OHOS taskpool Sync now runs NAPI and reports an explicit failure state",
        )
        check(
            sandbox_exec_blocked,
            "OHOS unsigned-emulator sync failure is the known sandbox exec denial",
        )

        # Screenshot the final UI state.
        remote_png = "/data/local/tmp/ohos-autosync-ui.jpeg"
        rc, out = hdc(target, "shell", "snapshot_display", "-f", remote_png)
        record(f"snapshot_display rc={rc}: {out.strip()}")
        png = tmp / "ohos-autosync-ui.jpeg"
        rc, out = hdc(target, "file", "recv", remote_png, str(png))
        record(f"file recv screenshot rc={rc}: {out.strip()}")
        if png.exists() and png.read_bytes().startswith(b"\xff\xd8\xff") and png.stat().st_size > 10_000:
            check(True, "OHOS UI screenshot captured")
        else:
            check(False, "OHOS UI screenshot captured")

        # Verify the extension process can be launched by the system.
        rc, out = hdc(target, "shell", "aa", "start", "-a", WORK_ABILITY, "-b", BUNDLE)
        record(f"start WorkScheduler extension rc={rc}: {out.strip()}")
        time.sleep(1.5)
        rc, processes = hdc(target, "shell", "ps", "-ef")
        extension_process = f"{BUNDLE}:workScheduler" in processes
        check(
            extension_process,
            "OHOS WorkScheduler extension process launches on emulator",
        )

        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
            server = None
        if server_log.exists():
            record("== loreserver.log ==\n" + server_log.read_text()[-3000:])

        passed = all(item["passed"] for item in checks)
        summary = {
            "schema_version": "1.0",
            "device_type": "HarmonyOS emulator",
            "target": target,
            "model": model,
            "arch": arch,
            "remote": repo_url,
            "marker": MARKER,
            "checks": checks,
            "passed": passed,
            "hap": {
                "path": str(HAP),
                "sha256": sha256(HAP),
                "extension_abilities": extensions,
                "size": HAP.stat().st_size,
            },
            "ui": {
                "repo_path": SANDBOX_REPO,
                "auto_sync": True,
                "schedule_text": schedule_text,
                "sync_status": sync_status,
                "sync_detail": sync_detail,
                "persisted_across_relaunch": persisted,
                "screenshot": "ohos-autosync-ui.jpeg",
            },
            "work_scheduler": {
                "work_id": int(WORK_ID),
                "ability_name": WORK_ABILITY,
                "extension_type": "workScheduler",
                "repeat_cycle_ms": 1200000,
                "is_repeat": True,
                "is_persisted": True,
                "registered_and_queryable": scheduled,
                "extension_process_started": extension_process,
                "system_callback_verified": False,
                "limitation": (
                    "Unsigned emulator policy blocks app-sandbox exec of bundled/ad-hoc "
                    "OHOS CLIs (SELinux EACCES), so WorkScheduler registration and extension "
                    "process launch are verified, but an OS-triggered onWorkStart sync cannot "
                    "complete until a signed HAP/device with exec permission is available."
                ),
            },
            "hdc_cli_sync": {
                "verified": dc_clone_ok and dc_sync_ok,
                "transport": "grpc",
                "exec_path": "hdc shell pre-staged /data/local/tmp CLIs",
                "revisions": ["seed-v1", "emulator-v2"],
            },
            "started_at": started_at,
            "finished_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "not_verified": [
                "OS-triggered WorkScheduler onWorkStart completion on the unsigned emulator "
                "(app-sandbox exec blocked by SELinux; requires signed HAP/device)",
                "physical HarmonyOS device",
            ],
        }
        if not args.no_save:
            EVID.mkdir(parents=True, exist_ok=True)
            (EVID / "ohos-autosync-e2e.log").write_text("\n".join(logs) + "\n")
            saved_log = True
            (EVID / "ohos-autosync-summary.json").write_text(
                json.dumps(summary, indent=2) + "\n"
            )
            if png.exists():
                shutil.copy2(png, EVID / "ohos-autosync-ui.jpeg")
        print(json.dumps(summary, indent=2))
        return 0 if passed else 1
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
        if not args.no_save and not saved_log and logs:
            EVID.mkdir(parents=True, exist_ok=True)
            (EVID / "ohos-autosync-e2e.log").write_text("\n".join(logs) + "\n")
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
