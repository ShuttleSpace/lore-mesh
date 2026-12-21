#!/usr/bin/env python3
"""Deterministic contract generator and compatibility linter for Phase 0."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
GEN_VERSION = "1.0.0"
CONTRACT_VERSION = "1.0.0"
GENERATED_MANIFEST = ROOT / "bindings/generated/contract-manifest.json"
GENERATED_CATALOG = ROOT / "bindings/generated/catalog.json"
GENERATED_RUST = ROOT / "bindings/generated/rust/src/lib.rs"
BASELINE = ROOT / "contracts/compat/baseline-v1.json"


def source_files() -> list[Path]:
    files = []
    for p in sorted((ROOT / "contracts").rglob("*")):
        if p.is_file() and "compat" not in p.parts:
            files.append(p)
    return files


def normalized_bytes(path: Path) -> bytes:
    return path.read_text(encoding="utf-8").replace("\r\n", "\n").encode("utf-8")


def sha256(path: Path) -> str:
    return hashlib.sha256(normalized_bytes(path)).hexdigest()


def rel(path: Path) -> str:
    return path.relative_to(ROOT).as_posix()


def lint_sources() -> list[str]:
    errors: list[str] = []
    sources = source_files()
    required = {
        "contracts/openapi/lo-control-plane-v1.yaml",
        "contracts/protobuf/lo_data_plane.proto",
        "contracts/wit/lo-extension.wit",
        "contracts/c/lo_public.h",
    }
    present = {rel(p) for p in sources}
    for miss in sorted(required - present):
        errors.append(f"missing required contract source: {miss}")
    for p in sources:
        text = p.read_text(encoding="utf-8")
        name = rel(p)
        if not text.strip():
            errors.append(f"empty source: {name}")
        if p.suffix == ".json":
            try:
                obj = json.loads(text)
            except json.JSONDecodeError as exc:
                errors.append(f"invalid JSON {name}: {exc}")
                continue
            if "$schema" not in obj:
                errors.append(f"missing $schema in {name}")
            if "x-contract-version" not in obj and "$id" not in obj:
                errors.append(f"missing contract version marker in {name}")
        elif p.suffix == ".yaml":
            if "version: 1.0.0" not in text or "x-contract-version" not in text:
                errors.append(f"missing version marker in {name}")
        elif p.suffix == ".proto":
            if "format_version" not in text:
                errors.append(f"missing version field in {name}")
        elif p.suffix == ".wit":
            if "@1.0.0" not in text:
                errors.append(f"missing version marker in {name}")
        elif p.suffix == ".h":
            if "LO_ABI_VERSION 1" not in text or "LO_CONTRACT_VERSION" not in text:
                errors.append(f"missing ABI version marker in {name}")
        for forbidden in ("lore_private", "LoreStore", "struct lore_"):
            if forbidden in text:
                errors.append(f"forbidden Lore internal symbol {forbidden!r} in {name}")
    return errors


def openapi_required_fields(text: str) -> dict[str, list[str]]:
    out: dict[str, list[str]] = {}
    current = None
    for line in text.splitlines():
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        if indent == 4 and stripped.endswith(":"):
            current = stripped[:-1].strip()
        elif current and indent == 6 and stripped.startswith("required:"):
            value = stripped.split("required:", 1)[1].strip()
            if value.startswith("[") and value.endswith("]"):
                out[current] = [
                    item.strip().strip('"') for item in value[1:-1].split(",") if item.strip()
                ]
    return out


def metadata() -> dict:
    required: dict[str, list[str]] = {}
    for p in source_files():
        if p.name == "lo-control-plane-v1.yaml":
            for schema, fields in openapi_required_fields(p.read_text(encoding="utf-8")).items():
                required[f"{p.name}:{schema}"] = fields
        elif p.suffix == ".json":
            try:
                obj = json.loads(p.read_text(encoding="utf-8"))
            except Exception:
                continue
            if isinstance(obj.get("required"), list):
                required[f"{p.name}:{obj.get('title', p.stem)}"] = list(obj["required"])
    return {
        "contract_version": CONTRACT_VERSION,
        "sources": [rel(p) for p in source_files()],
        "required_fields": {k: sorted(v) for k, v in sorted(required.items())},
    }


def check_compat(current: dict, baseline: dict) -> tuple[bool, list[str]]:
    errors: list[str] = []
    cur_v = current.get("contract_version", "0.0.0")
    base_v = baseline.get("contract_version", "0.0.0")
    cur_major = cur_v.split(".")[0]
    base_major = base_v.split(".")[0]
    if cur_major != base_major:
        return True, []  # major bump permits breaking changes
    for src in baseline.get("sources", []):
        if src not in current.get("sources", []):
            errors.append(f"source removed without major bump: {src}")
    for key, fields in baseline.get("required_fields", {}).items():
        cur = current.get("required_fields", {}).get(key)
        if cur is None:
            errors.append(f"schema removed without major bump: {key}")
            continue
        for field in fields:
            if field not in cur:
                errors.append(f"required field removed without major bump: {key}.{field}")
    return not errors, errors


def generated_content() -> dict[str, str]:
    sources = {rel(p): sha256(p) for p in source_files()}
    manifest = {
        "schema_version": "1.0",
        "generator": "contract-gen",
        "generator_version": GEN_VERSION,
        "contract_version": CONTRACT_VERSION,
        "sources": sources,
        "outputs": [
            "bindings/generated/contract-manifest.json",
            "bindings/generated/catalog.json",
            "bindings/generated/rust/src/lib.rs",
        ],
        "compat_baseline": "contracts/compat/baseline-v1.json",
    }
    catalog = {
        "schema_version": "1.0",
        "contract_version": CONTRACT_VERSION,
        "contracts": [
            {"kind": "openapi", "path": "contracts/openapi/lo-control-plane-v1.yaml"},
            {"kind": "protobuf", "path": "contracts/protobuf/lo_data_plane.proto"},
            {"kind": "wit", "path": "contracts/wit/lo-extension.wit"},
            {"kind": "c-header", "path": "contracts/c/lo_public.h"},
        ] + [
            {"kind": "json-schema", "path": rel(p)}
            for p in source_files() if p.suffix == ".json"
        ],
    }
    manifest_text = json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    catalog_text = json.dumps(catalog, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    manifest_hash = hashlib.sha256(manifest_text.encode()).hexdigest()
    entries = ",\n".join(f'    ("{k}", "{v}")' for k, v in sorted(sources.items()))
    rust = (
        "// GENERATED by tools/contract-gen/contract_gen.py. DO NOT EDIT.\n"
        f'pub const CONTRACT_VERSION: &str = "{CONTRACT_VERSION}";\n'
        f'pub const GENERATOR_VERSION: &str = "{GEN_VERSION}";\n'
        f'pub const MANIFEST_SHA256: &str = "{manifest_hash}";\n'
        "pub const SOURCE_HASHES: &[(&str, &str)] = &[\n"
        f"{entries}\n"
        "];\n\n"
        "pub fn source_hash(path: &str) -> Option<&'static str> {\n"
        "    SOURCE_HASHES.iter().find(|(p, _)| *p == path).map(|(_, h)| *h)\n"
        "}\n"
    )
    return {
        "bindings/generated/contract-manifest.json": manifest_text,
        "bindings/generated/catalog.json": catalog_text,
        "bindings/generated/rust/src/lib.rs": rust,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--check", action="store_true")
    group.add_argument("--lint", action="store_true")
    args = parser.parse_args(argv)

    errors = lint_sources()
    if BASELINE.exists() and not errors:
        ok, compat_errors = check_compat(metadata(), json.loads(BASELINE.read_text()))
        if not ok:
            errors.extend(compat_errors)
    if errors:
        for e in errors:
            print(f"CONTRACT LINT ERROR: {e}", file=sys.stderr)
        return 3
    if args.lint:
        print("contract lint passed")
        return 0

    expected = generated_content()
    if args.check:
        drift = []
        for rel_path, content in expected.items():
            path = ROOT / rel_path
            actual = path.read_text(encoding="utf-8") if path.exists() else None
            if actual != content:
                drift.append(rel_path)
        if drift:
            for d in drift:
                print(f"GENERATED DRIFT: {d}", file=sys.stderr)
            return 3
        print("contract codegen deterministic: no drift")
        return 0
    for rel_path, content in expected.items():
        path = ROOT / rel_path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    print("contract codegen wrote 3 deterministic artifacts")
    return 0


if __name__ == "__main__":
    sys.exit(main())
