#!/usr/bin/env python3
"""Drive iOS simulator auto-sync UI and background handler against a real loreserver.

The simulator cannot run BGTaskScheduler; this runner verifies the real UIKit
UI, persisted settings, foreground sync, and the same app-level handler body
used by BGAppRefreshTask via the explicit LO_IOS_SIMULATE_BG launch hook.
"""
import argparse
import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC"
IDB_DEFAULT = str(Path.home() / ".local/bin/idb")
BUNDLE = "com.loremesh.lomesh"
MARKER = "mobile-ui-sync.txt"


def run(args, timeout=240, env=None, cwd=None):
    result = subprocess.run(
        [str(item) for item in args],
        text=True,
        capture_output=True,
        timeout=timeout,
        env=env,
        cwd=cwd,
    )
    return result.returncode, (result.stdout or "") + (result.stderr or "")


def free_ports():
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as tcp:
            tcp.bind(("127.0.0.1", 0))
            port = tcp.getsockname()[1]
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as http:
            http.bind(("127.0.0.1", 0))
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


def booted_udid(simctl_cmd):
    rc, out = run([*simctl_cmd, "list", "devices", "booted"], timeout=30)
    if rc != 0:
        raise RuntimeError(out)
    for line in out.splitlines():
        if "(Booted)" in line:
            start = line.find("(") + 1
            end = line.find(")", start)
            candidate = line[start:end]
            if "-" in candidate:
                return candidate
    raise RuntimeError("no booted iOS simulator found")


def simctl_get(simctl_cmd, *args, timeout=60):
    rc, out = run([*simctl_cmd, *args], timeout=timeout)
    if rc != 0:
        raise RuntimeError(f"simctl {' '.join(args)} failed: {out}")
    return out.strip()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--udid", default="")
    parser.add_argument("--simctl", default="xcrun")
    parser.add_argument("--idb", default=IDB_DEFAULT)
    parser.add_argument("--loreserver", default="/tmp/lore-target/release/loreserver")
    parser.add_argument("--lore", default="/tmp/lore-target/release/lore")
    parser.add_argument("--cli", default=str(ROOT / "target/release/lo"))
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--keep-temp", action="store_true")
    parser.add_argument("--no-save", action="store_true")
    args = parser.parse_args()

    app_bundle = ROOT / "platforms/ios/build/LoMeshMobile.app"
    for path in (Path(args.loreserver), Path(args.lore), Path(args.cli)):
        assert path.exists(), f"missing {path}"
    assert Path(args.idb).exists(), f"missing idb at {args.idb}"

    simctl = args.simctl
    if simctl == "xcrun":
        simctl_cmd = ["xcrun", "simctl"]
    else:
        simctl_cmd = [simctl]

    def simctl(*cli_args, timeout=120, env=None):
        return run([*simctl_cmd, *cli_args], timeout=timeout, env=env)

    tmp = Path(tempfile.mkdtemp(prefix="lo-ios-autosync-"))
    server = None
    logs = []
    checks = []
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
                [
                    sys.executable,
                    str(ROOT / "platforms/ios/build_ios_autosync.py"),
                    "--bundle-cli",
                    "--cli",
                    args.cli,
                    "--lore",
                    args.lore,
                ],
                timeout=600,
            )
            record(f"build iOS app rc={rc}\n{out[-4000:]}")
            assert rc == 0 and app_bundle.exists(), out
        assert app_bundle.exists(), f"missing app bundle {app_bundle}"

        udid = args.udid or booted_udid(simctl_cmd)

        # Reinstall for a clean app data container and deterministic toggle state.
        simctl("uninstall", "booted", BUNDLE)
        rc, out = simctl("install", "booted", str(app_bundle))
        record(f"install iOS app rc={rc}: {out.strip()}")
        assert rc == 0, out
        data_container = simctl_get(simctl_cmd, "get_app_container", "booted", BUNDLE, "data")
        app_container = simctl_get(simctl_cmd, "get_app_container", "booted", BUNDLE, "app")
        home = Path(data_container) / "Documents" / "autosync-home"
        home.mkdir(parents=True, exist_ok=True)
        repo = home / "repo"

        # Copy the installed simulator CLIs to a host temp path so simctl spawn
        # can execute them outside the CoreSimulator data mount.
        sim_bin = tmp / "sim-bin"
        sim_bin.mkdir()
        for name in ("lo", "lore"):
            source = Path(app_container) / name
            assert source.exists(), f"missing bundled simulator {name}"
            destination = sim_bin / name
            shutil.copy2(source, destination)
            destination.chmod(0o755)
        record(f"app={app_container}")
        record(f"data={data_container}")
        record(f"repo={repo}")

        def simulator_lo(*cli_args, repo_path=None, timeout=180):
            sim_env = dict(
                os.environ,
                SIMCTL_CHILD_HOME=str(home),
                SIMCTL_CHILD_TMPDIR=str(home),
                SIMCTL_CHILD_LO_LORE_BIN=str(sim_bin / "lore"),
                SIMCTL_CHILD_LO_IDENTITY="ios-autosync-setup@localhost",
            )
            full = ["--json"]
            if repo_path is not None:
                full += ["--repo", str(repo_path)]
            full += list(cli_args)
            rc, out = run(
                [*simctl_cmd, "spawn", "booted", str(sim_bin / "lo"), *full],
                timeout=timeout,
                env=sim_env,
            )
            record(f"$ simulator lo {' '.join(full)} -> rc={rc}\n{out[-2000:]}")
            return rc, out

        server_dir = tmp / "server"
        server_dir.mkdir()
        server_home = tmp / "server-home"
        server_home.mkdir()
        port, http_port = free_ports()
        server_log = server_dir / "loreserver.log"
        server_env = dict(
            os.environ,
            HOME=str(server_home),
            TMPDIR=str(server_dir),
            LORE__SERVER__GRPC__HOST="127.0.0.1",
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
        check(True, "real loreserver starts for iOS simulator autosync")

        repo_url = f"grpc://127.0.0.1:{port}/ios-autosync-{int(time.time())}"
        host_home = tmp / "host-home"
        host_home.mkdir()
        host_env = dict(
            os.environ,
            HOME=str(host_home),
            TMPDIR=str(tmp),
            LO_LORE_BIN=args.lore,
            LO_IDENTITY="ios-autosync-host@localhost",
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
        assert rc == 0 and '"ok":true' in out, f"host init failed: {out}"
        marker = host_repo / MARKER
        marker.write_text("seed-v1")
        rc, out = host_lo("stage", MARKER)
        assert rc == 0 and '"ok":true' in out, f"host stage failed: {out}"
        rc, out = host_lo("commit", "ios autosync seed")
        assert rc == 0 and '"ok":true' in out, f"host commit failed: {out}"
        rc, out = host_lo("push")
        assert rc == 0 and '"ok":true' in out, f"host push failed: {out}"
        check(True, "host publishes initial repository revision")

        rc, out = simulator_lo("clone", repo_url, str(repo))
        check(
            rc == 0 and '"ok":true' in out and (repo / ".lore").exists(),
            "booted iOS simulator CLI clones shared repository into app container",
        )
        assert (repo / ".lore").exists(), out

        # Launch the real app UI (no background hook).
        rc, out = simctl("launch", "booted", BUNDLE)
        record(f"launch app rc={rc}: {out.strip()}")
        assert rc == 0, out
        time.sleep(2)

        def describe_nodes():
            rc, out = run(
                [args.idb, "ui", "describe-all", "--udid", udid, "--api", "ax"],
                timeout=30,
            )
            if rc != 0:
                return {}
            try:
                start = out.index("[")
                data = json.loads(out[start:])
            except Exception:
                return {}
            return {
                node.get("AXUniqueId"): node
                for node in data
                if node.get("AXUniqueId")
            }

        def wait_node(identifier, timeout=20, predicate=None):
            deadline = time.time() + timeout
            last = None
            while time.time() < deadline:
                nodes = describe_nodes()
                last = nodes.get(identifier)
                if last is not None and (predicate is None or predicate(last)):
                    return last
                time.sleep(0.5)
            raise RuntimeError(f"timed out waiting for {identifier}: {last}")

        def node_value(node):
            value = node.get("AXValue")
            if value is not None and str(value) != "":
                return str(value)
            return str(node.get("AXLabel") or "")

        def tap_marker(identifier):
            rc, out = run(
                [
                    args.idb,
                    "ui",
                    "tap",
                    "--udid",
                    udid,
                    "--api",
                    "ax",
                    "--match-key",
                    "AXUniqueId",
                    identifier,
                ],
                timeout=30,
            )
            record(f"idb tap {identifier} -> rc={rc} {out.strip()}")
            assert rc == 0, out

        def set_field(identifier, value):
            tap_marker(identifier)
            rc, out = run(
                [
                    args.idb,
                    "ui",
                    "set-value",
                    "--udid",
                    udid,
                    "--api",
                    "ax",
                    "--match-key",
                    "AXUniqueId",
                    "--value",
                    value,
                    identifier,
                ],
                timeout=30,
            )
            record(f"idb set-value {identifier} -> rc={rc} {out.strip()}")
            assert rc == 0, out

        wait_node("repo_path_input")
        set_field("repo_path_input", str(repo))
        field = wait_node(
            "repo_path_input",
            predicate=lambda node: node_value(node) == str(repo),
        )
        check(node_value(field) == str(repo), "iOS UI accepts repository path")

        switch_node = wait_node("enable_auto_sync")
        if node_value(switch_node) != "1":
            tap_marker("enable_auto_sync")
        switch_node = wait_node(
            "enable_auto_sync",
            predicate=lambda node: node_value(node) == "1",
        )
        check(node_value(switch_node) == "1", "iOS UI enables automatic sync toggle")

        tap_marker("save_schedule_button")
        time.sleep(1.5)
        schedule_node = wait_node("sync_schedule")
        detail_node = wait_node("sync_detail")
        schedule_text = node_value(schedule_node)
        detail_text = node_value(detail_node)
        record(f"schedule_text={schedule_text}")
        record(f"detail_text={detail_text}")
        scheduler_available = "SCHEDULED" in schedule_text and "NOT SCHEDULED" not in schedule_text
        if scheduler_available:
            check(True, "iOS app submits BGAppRefreshTask when scheduler is available")
        else:
            check(
                "BGTaskScheduler" in detail_text
                and ("not available" in detail_text or "rejected" in detail_text),
                "iOS simulator honestly reports BGTaskScheduler unavailable",
            )

        marker.write_text("foreground-v2")
        rc, out = host_lo("stage", MARKER)
        assert rc == 0 and '"ok":true' in out, out
        rc, out = host_lo("commit", "foreground v2")
        assert rc == 0 and '"ok":true' in out, out
        rc, out = host_lo("push")
        assert rc == 0 and '"ok":true' in out, out
        check(True, "host publishes foreground-v2")

        tap_marker("sync_now_button")
        foreground_ok = False
        deadline = time.time() + 90
        last_status = ""
        while time.time() < deadline:
            nodes = describe_nodes()
            status = node_value(nodes.get("sync_status", {}))
            last_status = status
            content = (repo / MARKER).read_text() if (repo / MARKER).exists() else ""
            if status == "SUCCEEDED" and content == "foreground-v2":
                foreground_ok = True
                break
            time.sleep(0.5)
        nodes = describe_nodes()
        record(
            f"foreground status={last_status} "
            f"detail={node_value(nodes.get('sync_detail', {}))} "
            f"content={(repo / MARKER).read_text() if (repo / MARKER).exists() else ''}"
        )
        check(foreground_ok, "iOS UI Sync now updates repository and renders SUCCEEDED")

        time.sleep(1.0)
        rc, out = simctl("terminate", "booted", BUNDLE)
        record(f"terminate app rc={rc}: {out.strip()}")
        time.sleep(1.0)
        rc, out = simctl("launch", "booted", BUNDLE)
        record(f"relaunch app rc={rc}: {out.strip()}")
        assert rc == 0, out
        time.sleep(2.0)
        persisted = False
        deadline = time.time() + 30
        while time.time() < deadline:
            nodes = describe_nodes()
            if not nodes:
                time.sleep(0.5)
                continue
            if (
                node_value(nodes.get("sync_status", {})) == "SUCCEEDED"
                and node_value(nodes.get("repo_path_input", {})) == str(repo)
                and node_value(nodes.get("enable_auto_sync", {})) == "1"
            ):
                persisted = True
                break
            time.sleep(0.5)
        check(persisted, "iOS UI persists status, repository path and auto-sync toggle")

        marker.write_text("background-v3")
        rc, out = host_lo("stage", MARKER)
        assert rc == 0 and '"ok":true' in out, out
        rc, out = host_lo("commit", "background v3")
        assert rc == 0 and '"ok":true' in out, out
        rc, out = host_lo("push")
        assert rc == 0 and '"ok":true' in out, out
        check(True, "host publishes background-v3")

        rc, out = simctl("terminate", "booted", BUNDLE)
        record(f"terminate before background hook rc={rc}: {out.strip()}")
        time.sleep(1.0)
        bg_env = dict(os.environ, SIMCTL_CHILD_LO_IOS_SIMULATE_BG="1")
        rc, out = simctl("launch", "booted", BUNDLE, env=bg_env)
        record(f"launch with LO_IOS_SIMULATE_BG=1 rc={rc}: {out.strip()}")
        assert rc == 0, out
        background_ok = False
        deadline = time.time() + 90
        last_content = ""
        while time.time() < deadline:
            last_content = (repo / MARKER).read_text() if (repo / MARKER).exists() else ""
            if last_content == "background-v3":
                background_ok = True
                break
            time.sleep(0.5)
        record(f"background content={last_content}")
        check(
            background_ok,
            "iOS app-level background handler applies background-v3 without a UI tap",
        )
        bg_ui_ok = False
        deadline = time.time() + 30
        while time.time() < deadline:
            nodes = describe_nodes()
            if node_value(nodes.get("sync_status", {})) == "SUCCEEDED":
                bg_ui_ok = True
                break
            time.sleep(0.5)
        check(bg_ui_ok, "iOS UI reflects persisted background handler success")

        png = tmp / "ios-autosync-ui.png"
        rc, out = simctl("io", "booted", "screenshot", str(png), timeout=30)
        record(f"screenshot rc={rc}: {out.strip()}")
        if png.exists() and png.read_bytes().startswith(b"\x89PNG") and png.stat().st_size > 10_000:
            check(True, "iOS UI screenshot captured")
        else:
            check(False, "iOS UI screenshot captured")

        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
            server = None
        if server_log.exists():
            record("== loreserver.log ==\n" + server_log.read_text()[-4000:])

        passed = all(item["passed"] for item in checks)
        summary = {
            "schema_version": "1.0",
            "device_type": "iOS Simulator",
            "udid": udid,
            "bundle_id": BUNDLE,
            "remote": repo_url,
            "marker": MARKER,
            "checks": checks,
            "passed": passed,
            "foreground_sync": {
                "verified": foreground_ok,
                "revision_marker": "foreground-v2",
                "ui_state": last_status,
            },
            "persistence": {
                "verified": persisted,
                "across_terminate_relaunch": True,
            },
            "background_sync": {
                "handler_verified": background_ok,
                "ui_reflected": bg_ui_ok,
                "revision_marker": "background-v3",
                "trigger": "LO_IOS_SIMULATE_BG=1 app-level handler on didFinishLaunching",
                "os_bg_task_scheduler_available": scheduler_available,
                "os_bg_task_scheduler_verified": False,
                "limitation": (
                    "BGTaskScheduler is unavailable on iOS Simulator. The app registers "
                    "BGAppRefreshTask and submits com.loremesh.lomesh.sync.refresh; OS-scheduled "
                    "background wakeup remains a physical-device validation item."
                ),
            },
            "started_at": started_at,
            "finished_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "artifacts": {
                "app_bundle": str(app_bundle),
                "app_binary_sha256": hashlib.sha256(
                    (app_bundle / "LoMeshMobile").read_bytes()
                ).hexdigest(),
                "lo_sha256": hashlib.sha256((app_bundle / "lo").read_bytes()).hexdigest(),
                "lore_sha256": hashlib.sha256((app_bundle / "lore").read_bytes()).hexdigest(),
            },
        }
        if not args.no_save:
            EVID.mkdir(parents=True, exist_ok=True)
            (EVID / "ios-autosync-e2e.log").write_text("\n".join(logs) + "\n")
            (EVID / "ios-autosync-summary.json").write_text(
                json.dumps(summary, indent=2) + "\n"
            )
            if png.exists():
                shutil.copy2(png, EVID / "ios-autosync-ui.png")
        print(json.dumps(summary, indent=2))
        return 0 if passed else 1
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
