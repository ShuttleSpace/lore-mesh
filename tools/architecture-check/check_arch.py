#!/usr/bin/env python3
"""Architecture DAG, forbidden dependency and crate admission checker."""
from __future__ import annotations

import argparse
import datetime as dt
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


def validate_policy(policy: dict) -> list[str]:
    errors = []
    approved = policy.get("approved_crates", {})
    for name, meta in approved.items():
        if not meta.get("owner") or not meta.get("phase") or not meta.get("admission_adr"):
            errors.append(f"policy: crate {name} missing owner/phase/admission_adr")
    return errors


def validate_suppressions(suppressions: list[dict], today: dt.date | None = None) -> tuple[list[str], set[tuple[str, str]]]:
    today = today or dt.date.today()
    errors = []
    valid: set[tuple[str, str]] = set()
    for i, s in enumerate(suppressions):
        if not all(s.get(k) for k in ("crate", "dependency", "owner", "reason", "expires")):
            errors.append(f"suppression[{i}]: owner, reason and expiry are mandatory")
            continue
        try:
            exp = dt.date.fromisoformat(s["expires"])
        except ValueError:
            errors.append(f"suppression[{i}]: invalid expires date")
            continue
        if exp < today:
            errors.append(f"suppression[{i}]: expired on {exp.isoformat()}")
            continue
        valid.add((s["crate"], s["dependency"]))
    return errors, valid


def evaluate(metadata: dict, policy: dict, suppressions: list[dict],
             today: dt.date | None = None) -> list[str]:
    errors = validate_policy(policy)
    sup_errors, valid_sup = validate_suppressions(suppressions, today)
    errors.extend(sup_errors)

    package_names = sorted(pkg["name"] for pkg in metadata.get("packages", []))
    approved = policy.get("approved_crates", {})
    allowed_edges = policy.get("allowed_edges", {})
    forbidden = policy.get("forbidden_dependencies", {})

    for name in package_names:
        if name not in approved:
            errors.append(f"unapproved crate in workspace: {name} (requires admission ADR + policy entry)")
        if name not in allowed_edges:
            errors.append(f"missing allowed_edges entry for crate: {name}")

    graph: dict[str, list[str]] = {}
    for pkg in metadata.get("packages", []):
        name = pkg["name"]
        deps = sorted({d["name"] for d in pkg.get("dependencies", [])})
        graph[name] = deps
        allowed = set(allowed_edges.get(name, []))
        for dep in deps:
            if dep.startswith("lore") and "lo-" not in dep:
                errors.append(f"forbidden Lore dependency: {name} -> {dep}")
            for forbidden_set in (forbidden.get("*", []), forbidden.get(name, [])):
                if dep in forbidden_set and (name, dep) not in valid_sup:
                    errors.append(f"forbidden dependency: {name} -> {dep}")
            is_internal = dep in package_names
            if is_internal and dep not in allowed:
                errors.append(f"disallowed internal edge: {name} -> {dep} (allowed: {sorted(allowed)})")
            if not is_internal and dep not in allowed and dep not in set(forbidden.get("*", [])):
                # external dependency must be explicitly allowed for this crate
                if name in approved:
                    errors.append(f"unapproved external dependency: {name} -> {dep}")

    # Cycle detection
    state: dict[str, int] = {n: 0 for n in package_names}
    cycle_found = False
    def dfs(node: str, path: list[str]) -> None:
        nonlocal cycle_found
        state[node] = 1
        for dep in graph.get(node, []):
            if dep not in state:
                continue
            if state[dep] == 1:
                errors.append("dependency cycle: " + " -> ".join(path + [node, dep]))
                cycle_found = True
            elif state[dep] == 0:
                dfs(dep, path + [node])
        state[node] = 2
    for node in package_names:
        if state[node] == 0:
            dfs(node, [])
    return errors


def load_workspace_metadata() -> dict:
    out = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    return json.loads(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--metadata-json", help="test fixture metadata JSON")
    parser.add_argument("--policy", default=str(ROOT / "tools/architecture-check/crate-admission-policy.json"))
    parser.add_argument("--suppressions", default=str(ROOT / "tools/architecture-check/suppressions.json"))
    args = parser.parse_args(argv)
    metadata = json.loads(Path(args.metadata_json).read_text()) if args.metadata_json else load_workspace_metadata()
    policy = json.loads(Path(args.policy).read_text())
    suppressions = json.loads(Path(args.suppressions).read_text())
    errors = evaluate(metadata, policy, suppressions)
    if errors:
        for e in errors:
            print(f"ARCH ERROR: {e}", file=sys.stderr)
        return 3
    print(f"architecture check passed: {len(metadata.get('packages', []))} workspace crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
