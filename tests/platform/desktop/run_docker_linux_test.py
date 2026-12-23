#!/usr/bin/env python3
"""Run the Linux desktop artifact in a Docker container (OrbStack) with a real lore local VCS loop."""
import argparse
import datetime
import hashlib
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / "docs/phase-3/evidence/P3-02-DESKTOP"
LORE_RELEASE = "v0.16.0"


def run(cmd, timeout=600):
    print("+", " ".join(map(str, cmd)), flush=True)
    r = subprocess.run([str(c) for c in cmd], text=True, capture_output=True, timeout=timeout)
    out = (r.stdout + r.stderr).strip()
    if out:
        print(out[-4000:], flush=True)
    assert r.returncode == 0, f"command failed ({r.returncode}): {cmd}\n{out}"
    return out


def default_artifact():
    found = sorted((ROOT / "dist/desktop").glob("lore-mesh-*-linux-*.tar.gz"))
    assert found, "no linux desktop artifact; pass --artifact"
    return found[-1]


def lore_tar(path, arch):
    if path:
        return Path(path)
    asset = f"lore-{LORE_RELEASE}-{arch}-unknown-linux-gnu.tar.gz"
    cache = Path.home() / ".cache/lo-mesh" / asset
    if not cache.exists():
        cache.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["gh", "release", "download", LORE_RELEASE, "-R", "EpicGames/lore",
                        "-p", asset, "-D", str(cache.parent), "--clobber"], check=True)
    assert cache.exists(), f"missing {cache}"
    return cache


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--artifact", default=None)
    ap.add_argument("--sha256-file", default=None)
    ap.add_argument("--lore-tar", default=None)
    ap.add_argument("--image", default="ubuntu:24.04")
    ap.add_argument("--platform", default=None)
    args = ap.parse_args()

    art = Path(args.artifact) if args.artifact else default_artifact()
    sha_file = Path(args.sha256_file) if args.sha256_file else (Path(str(art) + ".sha256") if Path(str(art) + ".sha256").exists() else None)
    expected = sha_file.read_text().split()[0] if sha_file else None
    actual = hashlib.sha256(art.read_bytes()).hexdigest()
    if expected:
        assert expected == actual, f"sha256 mismatch: {actual} != {expected}"
    arch = "aarch64" if "arm64" in art.name else "x86_64"
    plat_dir = "arm64" if arch == "aarch64" else "x64"
    docker_platform = args.platform or ("linux/arm64" if arch == "aarch64" else "linux/amd64")
    tar_dir = art.parent
    lore = lore_tar(args.lore_tar, arch)
    root = art.name.removesuffix(".tar.gz")
    log_name = f"desktop-docker-test-linux-{plat_dir}.log"

    script = f"""
set -eu
mkdir -p /work
cd /work
tar xzf /art/{art.name}
tar xzf /lore/{lore.name}
install -m755 lore /usr/local/bin/lore
export PATH="/work/{root}/bin:$PATH"
lo version
mkdir repo
cd repo
lo init
printf 'hello\\n' > a.txt
lo add a.txt
lo commit 'docker smoke commit'
lo status --scan
lo log
lo branch list
echo DOCKER_DESKTOP_PASS
"""
    out = run(["docker", "run", "--rm", "--platform", docker_platform,
               "-v", f"{tar_dir}:/art:ro", "-v", f"{lore.parent}:/lore:ro", args.image,
               "sh", "-eu", "-c", script])
    assert "DOCKER_DESKTOP_PASS" in out, out
    assert '"version":"0.1.0"' in out
    assert "Commit succeeded" in out and "docker smoke commit" in out
    assert '"path":"a.txt"' in out
    assert "Local branches:" in out and "main" in out

    EVID.mkdir(parents=True, exist_ok=True)
    log = [f"artifact={art.name} sha256={actual}", f"docker_platform={docker_platform} image={args.image}",
           f"lore={lore.name}", out]
    (EVID / log_name).write_text("\n".join(log) + "\n")
    result = {
        "schema_version": "1.0",
        "phase": "3",
        "task_id": "P3-02-DESKTOP",
        "platform": f"linux-{plat_dir}",
        "host": f"macOS + OrbStack Docker ({docker_platform}, {args.image})",
        "status": "VERIFIED_HOST",
        "generated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "artifact": {"name": art.name, "sha256": actual},
        "lore_binary": {"name": lore.name, "version": LORE_RELEASE},
        "checks": ["sha256_verify", "version_smoke", "lore_init", "lore_add", "lore_commit",
                   "lore_status_scan", "lore_log", "lore_branch_list"],
        "evidence": f"docs/phase-3/evidence/P3-02-DESKTOP/{log_name}",
    }
    out_path = EVID / f"desktop-docker-result-linux-{plat_dir}.json"
    out_path.write_text(json.dumps(result, indent=2) + "\n")
    print("DOCKER_DESKTOP PASS")
    print("DOCKER_EVIDENCE", out_path)


if __name__ == "__main__":
    main()
