#!/usr/bin/env python3
"""Derive the ABI symbol manifest from the single-source C header and the built library."""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HEADER = ROOT / "contracts/c/lo_public.h"


def exported_symbols(lib: Path) -> set[str]:
    out = subprocess.check_output(["nm", "-gU", str(lib)], text=True)
    symbols = set()
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 3 and parts[1] in ("T", "t"):
            name = parts[2].lstrip("_")
            if name.startswith("lo_"):
                symbols.add(name)
    return symbols


def main() -> int:
    lib = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target/debug/liblo_ffi.dylib"
    text = HEADER.read_text()
    # Function declarations in the public header (exclude callback typedef).
    declared = sorted(set(re.findall(r"(?m)^(?:uint32_t|const char\s*\*|void|lo_status_t)\s*\*?\s*(lo_[a-z0-9_]+)\s*\(", text)))
    exported = exported_symbols(lib)
    missing = sorted(set(declared) - exported)
    unexpected = sorted(exported - set(declared))
    manifest = {
        "schema_version": "1.0",
        "abi_version": 1,
        "contract_version": "1.0.0",
        "header": "contracts/c/lo_public.h",
        "header_sha256": hashlib.sha256(HEADER.read_bytes()).hexdigest(),
        "symbols": declared,
        "exported_symbols": sorted(exported),
        "missing_symbols": missing,
        "unexpected_lo_symbols": unexpected,
        "compatibility_policy": "additive symbols and minor versions only; breaking changes require a new ABI major version",
    }
    print(json.dumps(manifest, indent=2, sort_keys=True))
    return 0 if not missing and not unexpected else 1


if __name__ == "__main__":
    raise SystemExit(main())
