#!/usr/bin/env python3
"""Run the OHOS object-store peer E2E using the HAP-packaged CLI on the HarmonyOS emulator."""
import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE"
SDK = Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony")
HDC = SDK / "toolchains/hdc"
EMULATOR = Path("/Applications/DevEco-Studio.app/Contents/tools/emulator/Emulator")
HAP = ROOT / "platforms/ohos/entry/build/default/outputs/default/entry-default-unsigned.hap"
HTTP_HELPER_SRC = ROOT / "tests/platform/ohos/ohos_http_transfer.rs"
LOADER_CACHE = Path(tempfile.gettempdir()) / "ld-musl-aarch64.so.1"
BUNDLE = "com.loremesh.ohos"
ABILITY = "EntryAbility"


def run(cmd, timeout=240):
    return subprocess.run(
        [str(item) for item in cmd],
        cwd=ROOT,
        text=True,
        capture_output=True,
        timeout=timeout,
    )


def hdc(target, *args, timeout=240):
    result = run([HDC, "-t", target, *args], timeout=timeout)
    return result.returncode, result.stdout + result.stderr


def targets():
    result = run([HDC, "list", "targets"], timeout=60)
    return [
        line.strip()
        for line in (result.stdout + result.stderr).splitlines()
        if line.strip() and not line.strip().startswith("[")
    ]


def booted(target):
    rc, out = hdc(target, "shell", "param", "get", "bootevent.boot.completed")
    return rc == 0 and out.strip() == "true"


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def recursive_field(value, key):
    if isinstance(value, dict):
        if key in value:
            return value[key]
        for child in value.values():
            found = recursive_field(child, key)
            if found is not None:
                return found
    elif isinstance(value, list):
        for child in value:
            found = recursive_field(child, key)
            if found is not None:
                return found
    return None


def json_field(output, key):
    try:
        return recursive_field(json.loads(output.strip()), key)
    except Exception:
        return None


def find_ohos_toolchain():
    rustup = Path.home() / ".rustup/toolchains"
    for toolchain in sorted(rustup.glob("*")):
        rustlib = toolchain / "lib/rustlib/aarch64-unknown-linux-ohos/lib"
        if list(rustlib.glob("libstd-*.rlib")):
            return toolchain
    raise RuntimeError("missing Rust OHOS target aarch64-unknown-linux-ohos")


def build_http_helper(destination):
    toolchain = find_ohos_toolchain()
    native = SDK / "native"
    sysroot = native / "sysroot"
    linker = native / "llvm/bin/aarch64-unknown-linux-ohos-clang"
    cmd = [
        toolchain / "bin/rustc",
        "--edition=2021",
        "--target=aarch64-unknown-linux-ohos",
        "-C",
        f"linker={linker}",
        "-C",
        f"link-arg=--sysroot={sysroot}",
        "-L",
        f"native={sysroot / 'usr/lib/aarch64-linux-ohos'}",
        "-o",
        destination,
        HTTP_HELPER_SRC,
    ]
    result = run(cmd, timeout=180)
    if result.returncode != 0:
        raise RuntimeError(
            "OHOS HTTP helper compilation failed:\n" + result.stdout + result.stderr
        )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--emulator", default="Mate X7")
    parser.add_argument("--timeout", type=int, default=240)
    parser.add_argument("--hap", default=str(HAP))
    parser.add_argument("--endpoint", default="http://127.0.0.1:19000")
    parser.add_argument("--host-port", default="19000")
    parser.add_argument("--target", default="s3://lore-mesh-test/p5-09-ohos")
    parser.add_argument("--repo", default=f"repo-ohos-{int(time.time())}")
    parser.add_argument(
        "--access-key-id", default=os.environ.get("LORE_MESH_AWS_ACCESS_KEY_ID", "")
    )
    parser.add_argument(
        "--secret-access-key",
        default=os.environ.get("LORE_MESH_AWS_SECRET_ACCESS_KEY", ""),
    )
    parser.add_argument("--no-save", action="store_true")
    args = parser.parse_args()
    assert args.access_key_id and args.secret_access_key, (
        "set LORE_MESH_AWS_ACCESS_KEY_ID / LORE_MESH_AWS_SECRET_ACCESS_KEY "
        "(or pass --access-key-id/--secret-access-key)"
    )
    hap = Path(args.hap)
    assert hap.exists(), f"missing HAP: {hap}; run python3 platforms/ohos/build_ohos.py"
    assert HTTP_HELPER_SRC.exists(), f"missing helper source: {HTTP_HELPER_SRC}"
    EVID.mkdir(parents=True, exist_ok=True)

    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    summary = {
        "schema_version": "1.0",
        "device": "HarmonyOS emulator",
        "endpoint": args.endpoint,
        "target": args.target,
        "repo": args.repo,
        "hap": str(hap),
        "hap_sha256": sha256_file(hap),
        "started_at": started_at,
        "checks": [],
        "passed": False,
    }
    logs = []
    tmp = Path(tempfile.mkdtemp(prefix="lo-ohos-objectstore-"))
    reverse_active = False
    target = None

    def clean(text):
        redacted = text.replace(args.access_key_id, "<redacted-access-key>")
        redacted = redacted.replace(args.secret_access_key, "<redacted-secret-key>")
        redacted = re.sub(
            r"X-Amz-Credential=[^&\s\"']+", "X-Amz-Credential=<redacted>", redacted
        )
        redacted = re.sub(r"X-Amz-Signature=[^&\s\"']+", "X-Amz-Signature=<redacted>", redacted)
        return redacted

    def record(text):
        logs.append(clean(text))

    try:
        active = targets()
        if not active:
            if not EMULATOR.exists():
                raise RuntimeError("missing HarmonyOS emulator binary")
            record(f"starting emulator {args.emulator}")
            subprocess.Popen(
                [str(EMULATOR), "-start", args.emulator, "-noWindow", "-bootMode", "coldboot"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            deadline = time.time() + args.timeout
            while time.time() < deadline and not targets():
                time.sleep(2)
            active = targets()
        assert active, "no hdc target after emulator start"
        target = active[0]
        record(f"hdc target: {target}")
        deadline = time.time() + args.timeout
        while time.time() < deadline and not booted(target):
            time.sleep(2)
        assert booted(target), "emulator boot not completed"
        rc, out = hdc(target, "shell", "param", "get", "const.product.model")
        model = out.strip()
        rc, out = hdc(target, "shell", "uname", "-m")
        arch = out.strip()
        summary["device_info"] = {"model": model, "arch": arch, "target": target}
        record(f"device: model={model} arch={arch}")
        rc, out = hdc(target, "shell", "date", "-u", "+%s")
        if rc != 0 or not out.strip().isdigit():
            raise RuntimeError(f"failed to read emulator UTC clock: {out}")
        emulator_epoch = int(out.strip())
        host_epoch = int(time.time())
        skew_seconds = emulator_epoch - host_epoch
        summary["clock_skew_seconds"] = skew_seconds
        record(
            f"clock: emulator={emulator_epoch} host={host_epoch} skew={skew_seconds}s"
        )
        if abs(skew_seconds) > 600:
            raise RuntimeError(
                f"emulator clock skew is {skew_seconds}s; restart the emulator with "
                "`Emulator -start <name> -noWindow -bootMode coldboot`"
            )

        with zipfile.ZipFile(hap) as archive:
            cli_name = "libs/arm64-v8a/liblo_cli.so"
            if cli_name not in archive.namelist():
                raise RuntimeError(f"HAP is missing {cli_name}")
            cli_bytes = archive.read(cli_name)
            packaged_cli = tmp / "liblo_cli.so"
            packaged_cli.write_bytes(cli_bytes)
        summary["packaged_cli_sha256"] = sha256_bytes(cli_bytes)
        record(
            f"HAP packaged {cli_name}: size={len(cli_bytes)} sha256={sha256_bytes(cli_bytes)}"
        )

        if not LOADER_CACHE.exists():
            rc, out = hdc(
                target, "file", "recv", "/lib/ld-musl-aarch64.so.1", str(LOADER_CACHE)
            )
            assert rc == 0 and LOADER_CACHE.exists(), out
        rc, out = hdc(
            target,
            "file",
            "send",
            str(LOADER_CACHE),
            "/data/local/tmp/ld-musl-aarch64.so.1",
        )
        assert rc == 0, out
        rc, out = hdc(
            target, "file", "send", str(packaged_cli), "/data/local/tmp/lo_ohos_cli"
        )
        assert rc == 0, out
        helper = tmp / "ohos_http_transfer"
        build_http_helper(helper)
        rc, out = hdc(
            target,
            "file",
            "send",
            str(helper),
            "/data/local/tmp/ohos_http_transfer",
        )
        assert rc == 0, out
        rc, out = hdc(
            target,
            "shell",
            "chmod",
            "755",
            "/data/local/tmp/ld-musl-aarch64.so.1",
            "/data/local/tmp/lo_ohos_cli",
            "/data/local/tmp/ohos_http_transfer",
        )
        assert rc == 0, out
        rc, out = hdc(
            target,
            "shell",
            "/data/local/tmp/ld-musl-aarch64.so.1 /data/local/tmp/lo_ohos_cli --json objectstore --help",
        )
        record(f"packaged lo objectstore help rc={rc}: {out.strip()[:300]}")
        assert rc == 0 and "objectstore" in out, out

        rc, out = hdc(target, "install", "-r", str(hap), timeout=600)
        record(f"install HAP rc={rc}: {out.strip()}")
        assert rc == 0 and "successfully" in out.lower(), out
        rc, out = hdc(target, "shell", "aa", "start", "-a", ABILITY, "-b", BUNDLE)
        record(f"start EntryAbility rc={rc}: {out.strip()}")
        assert rc == 0 and "successfully" in out.lower(), out
        time.sleep(2)

        rc, out = hdc(
            target, "rport", f"tcp:{args.host_port}", f"tcp:{args.host_port}"
        )
        record(f"hdc rport tcp:{args.host_port}: rc={rc} {out.strip()}")
        assert rc == 0, out
        reverse_active = True

        work = "/data/local/tmp/ohos-objectstore-run"
        home = f"{work}/home"
        tmpdir = f"{work}/tmp"
        seed = f"{work}/seed.txt"
        bundle = f"{work}/ohos-ostore.lbundle"
        pulled_dir = f"{work}/pulled"
        pulled_bundle = f"{pulled_dir}/ohos.lbundle"
        presigned_get = f"{work}/presigned-get.lbundle"
        hdc(target, "shell", f"rm -rf {shlex.quote(work)}")
        rc, out = hdc(
            target,
            "shell",
            f"mkdir -p {shlex.quote(home)} {shlex.quote(tmpdir)} {shlex.quote(pulled_dir)} {shlex.quote(home)}/.config",
        )
        assert rc == 0, out
        rc, out = hdc(
            target, "shell", f"printf 'ohos objectstore seed\\n' > {shlex.quote(seed)}"
        )
        assert rc == 0, out

        env = {
            "HOME": home,
            "TMPDIR": tmpdir,
            "XDG_CONFIG_HOME": f"{home}/.config",
            "LORE_MESH_AWS_ACCESS_KEY_ID": args.access_key_id,
            "LORE_MESH_AWS_SECRET_ACCESS_KEY": args.secret_access_key,
            "LO_IDENTITY": "ohos-objectstore@localhost",
        }
        env_prefix = [f"{key}={shlex.quote(value)}" for key, value in env.items()]

        def device_exec(parts, timeout=240):
            return hdc(target, "shell", " ".join(parts), timeout=timeout)

        def ohos_cli(*cli_args, timeout=240):
            return device_exec(
                [
                    *env_prefix,
                    "/data/local/tmp/ld-musl-aarch64.so.1",
                    "/data/local/tmp/lo_ohos_cli",
                    "--json",
                    *cli_args,
                ],
                timeout=timeout,
            )

        def check(ok, name, detail=""):
            summary["checks"].append({"name": name, "passed": bool(ok)})
            record(("PASS " if ok else "FAIL ") + name + (f" {detail}" if detail else ""))
            print(("PASS " if ok else "FAIL ") + name, flush=True)
            return ok

        rc, out = ohos_cli(
            "bundle",
            "export",
            "--output",
            bundle,
            "--bundle-id",
            "ohos-ostore",
            "--object",
            f"obj/seed={seed}",
        )
        record(f"bundle export rc={rc}: {out.strip()}")
        check(
            rc == 0 and '"ok":true' in out and bundle,
            "OHOS emulator bundle export for object store",
            out[-300:],
        )
        rc, out = hdc(
            target,
            "shell",
            f"/data/local/tmp/ld-musl-aarch64.so.1 /data/local/tmp/lo_ohos_cli --json bundle verify --input {shlex.quote(bundle)}",
        )
        record(f"bundle verify rc={rc}: {out.strip()}")
        check(rc == 0 and '"ok":true' in out, "OHOS emulator exported bundle verifies")
        rc, out = hdc(target, "shell", f"sha256sum {shlex.quote(bundle)}")
        bundle_sha = out.strip().split()[0] if rc == 0 and out.strip() else ""
        record(f"emulator bundle sha256={bundle_sha}")
        check(
            len(bundle_sha) == 64,
            "OHOS emulator bundle sha256 computed",
            bundle_sha,
        )

        artifact_options = [
            "--target",
            args.target,
            "--provider",
            "compatible",
            "--region",
            "us-east-1",
            "--endpoint",
            args.endpoint,
            "--path-style",
        ]
        rc, out = ohos_cli(
            "objectstore",
            "push",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
            "--input",
            bundle,
            "--name",
            "ohos.lbundle",
        )
        record(f"objectstore push rc={rc}: {out.strip()}")
        pushed_sha = json_field(out, "content_sha256") or ""
        check(
            rc == 0
            and '"published":true' in out
            and pushed_sha == bundle_sha,
            "OHOS emulator objectstore push to RustFS",
            out[-300:],
        )
        rc, out = ohos_cli(
            "objectstore",
            "list",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
        )
        record(f"objectstore list repo rc={rc}: {out.strip()}")
        check(
            rc == 0 and '"count":1' in out and args.repo in out,
            "OHOS emulator objectstore list sees pushed bundle",
        )
        rc, out = ohos_cli(
            "objectstore",
            "list",
            *artifact_options,
            "--repo-id",
            args.repo + "-other",
            "--replica",
            "replica-ohos",
        )
        record(f"objectstore list other repo rc={rc}: {out.strip()}")
        check(
            rc == 0 and '"count":0' in out,
            "OHOS emulator objectstore repository namespace isolation",
        )
        rc, out = ohos_cli(
            "objectstore",
            "pull",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
            "--output",
            pulled_dir,
        )
        record(f"objectstore pull rc={rc}: {out.strip()}")
        pulled_sha = json_field(out, "content_sha256") or ""
        rc_sha, out_sha = hdc(target, "shell", f"sha256sum {shlex.quote(pulled_bundle)}")
        remote_pulled_sha = out_sha.strip().split()[0] if rc_sha == 0 else ""
        local_pulled = tmp / "pulled.lbundle"
        hdc(target, "file", "recv", pulled_bundle, str(local_pulled))
        check(
            rc == 0
            and '"bundle_verified":true' in out
            and pulled_sha == bundle_sha
            and remote_pulled_sha == bundle_sha
            and local_pulled.exists()
            and sha256_file(local_pulled) == bundle_sha,
            "OHOS emulator objectstore pull verifies bundle bytes",
        )

        rc, out = ohos_cli(
            "objectstore",
            "presign",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
            "--name",
            "presigned.lbundle",
            "--method",
            "put",
            "--expires",
            "900",
            "--kind",
            "bundle",
        )
        put_url = json_field(out, "url") or ""
        record(
            f"objectstore presign PUT rc={rc}: method={json_field(out, 'method')} "
            f"key={json_field(out, 'key')} signature={'X-Amz-Signature=' in put_url}"
        )
        check(
            rc == 0 and "X-Amz-Signature=" in put_url,
            "OHOS emulator objectstore presign PUT URL",
        )
        rc, out = device_exec(
            [
                "/data/local/tmp/ld-musl-aarch64.so.1",
                "/data/local/tmp/ohos_http_transfer",
                "PUT",
                shlex.quote(put_url),
                shlex.quote(bundle),
            ]
        )
        record(f"emulator HTTP PUT presigned URL rc={rc}: {out.strip()}")
        check(
            rc == 0 and "OHOS_HTTP_STATUS 200" in out,
            "OHOS emulator HTTP PUT via presigned URL",
            out.strip(),
        )

        rc, out = ohos_cli(
            "objectstore",
            "presign",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
            "--name",
            "presigned.lbundle",
            "--method",
            "get",
            "--expires",
            "900",
            "--kind",
            "bundle",
        )
        get_url = json_field(out, "url") or ""
        record(
            f"objectstore presign GET rc={rc}: method={json_field(out, 'method')} "
            f"key={json_field(out, 'key')} signature={'X-Amz-Signature=' in get_url}"
        )
        check(
            rc == 0 and "X-Amz-Signature=" in get_url,
            "OHOS emulator objectstore presign GET URL",
        )
        rc, out = device_exec(
            [
                "/data/local/tmp/ld-musl-aarch64.so.1",
                "/data/local/tmp/ohos_http_transfer",
                "GET",
                shlex.quote(get_url),
                shlex.quote(presigned_get),
            ]
        )
        record(f"emulator HTTP GET presigned URL rc={rc}: {out.strip()}")
        rc_sha, out_sha = hdc(target, "shell", f"sha256sum {shlex.quote(presigned_get)}")
        presigned_sha = out_sha.strip().split()[0] if rc_sha == 0 else ""
        local_presigned = tmp / "presigned-get.lbundle"
        hdc(target, "file", "recv", presigned_get, str(local_presigned))
        check(
            rc == 0
            and "OHOS_HTTP_STATUS 200" in out
            and presigned_sha == bundle_sha
            and local_presigned.exists()
            and sha256_file(local_presigned) == bundle_sha,
            "OHOS emulator HTTP GET via presigned URL matches bundle",
        )
        rc, out = ohos_cli(
            "objectstore",
            "list",
            *artifact_options,
            "--repo-id",
            args.repo,
            "--replica",
            "replica-ohos",
        )
        record(f"objectstore list after presigned PUT rc={rc}: {out.strip()}")
        check(
            rc == 0 and '"count":2' in out,
            "OHOS emulator objectstore list sees presigned bundle",
        )
        summary["passed"] = bool(summary["checks"]) and all(
            item["passed"] for item in summary["checks"]
        )
    except Exception as error:
        summary["error"] = str(error)
        record(f"ERROR {error}")
        print(f"ERROR {error}", file=sys.stderr, flush=True)
    finally:
        if target and reverse_active:
            hdc(
                target,
                "fport",
                "rm",
                f"tcp:{args.host_port}",
                f"tcp:{args.host_port}",
            )
        summary["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        if not args.no_save:
            (EVID / "ohos-objectstore-emulator.log").write_text(
                "\n".join(logs) + "\n", encoding="utf-8"
            )
            (EVID / "ohos-objectstore-summary.json").write_text(
                json.dumps(summary, indent=2) + "\n", encoding="utf-8"
            )
        shutil.rmtree(tmp, ignore_errors=True)
    print(json.dumps(summary, indent=2))
    return 0 if summary["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
