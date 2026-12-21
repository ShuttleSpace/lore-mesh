# P-1-01 — Lore Baseline & Reproducible Toolchain Report

- Task: P-1-01
- Source kind: real_lore + static/toolchain collection
- Result: PASS (with recorded non-blocking build warnings and non-hermetic dependency download limitation)

## Fixed upstream baseline

| Field | Value | Evidence |
|---|---|---|
| Repository | `https://github.com/EpicGames/lore.git` | `lore-commit.txt`, `raw/git-status.txt` |
| Commit | `8359fdf770ec19e21feff82b3f6698fad0129aeb` | `lore-commit.txt`, `raw/git-head.txt` |
| Commit subject/date | `lore: stop file reset and file write at a cancel` / `2026-12-20T10:50:50Z` | `raw/git-head.txt` |
| Working tree | detached, clean (`dirty=0`), 0 submodules | `lore-commit.txt`, `raw/git-status.txt`, `raw/git-submodules.txt` |
| Source preserved | `/tmp/lore-upstream` (not modified) | `lore-commit.txt` |
| Cargo.lock SHA-256 | `be554cd25f27113f182758583066b659d16e7d39b177913844d7965ada2f602e` | `dependency-inventory.json` |
| Dependency inventory | 469 packages (license/source/rust_version collected) | `dependency-inventory.json` |

## Toolchain manifest

Recorded in `../toolchain-manifest.json` and raw output `raw/toolchain-raw.txt`:

- rustc 1.100.1, cargo 1.100.1, rustup 1.29.0; installed targets include `aarch64-apple-darwin`, `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-linux-android`, `armv7-linux-androideabi`, `i686-linux-android`, `x86_64-apple-ios`, `x86_64-linux-android`.
- Apple clang 21.0.0 / Xcode 27.3 (27C47); iOS SDK 27.3; iOS Simulator SDK 27.3.
- cmake 4.1.6, ninja 1.13.2, Python 3.14.7, Node v24.22.0, OpenJDK 21, Gradle 8.14.4.
- Android SDK/NDK: NDK `27.1.12297006`; build-tools 36/37 per manifest inventory.
- Host: macOS 26.7 arm64.

## Build probes

| Probe | Result | Evidence |
|---|---|---|
| Upstream Lore CLI/server release build | PASS, exit 0; finished in 7m09s | `build-probe-cli.log` (`/tmp/lore-target/release/lore`, `loreserver`) |
| Upstream Lore C API release build | PASS, exit 0; finished in 7m10s | `build-probe-capi.log` (`/tmp/lore-target-capi/release/liblore.dylib`, `liblore.a`, `lore.h`) |
| C API smoke (`tools/spikes/lore-baseline/capi-smoke.c`) | PASS (`LORE_INTERFACE_VERSION=0.16.2-nightly`, `lore_version=0.16.2-nightly+local`, `thread_limit_rc=0`, `shutdown_rc=0`) | `raw/capi-smoke.log` |
| API/CLI help capture | captured | `raw/lore-help.txt`, `raw/lore-subcommand-help.txt`, `raw/lore-markdown-help.txt` |

Build warning (non-fatal): `rust-objcopy` failed with SIGABRT because `libLLVM.dylib` is not present in the rustup toolchain; cargo continued and produced the targets. This is a reproducibility caveat, not a build failure.

## Reproduction

Commands:

```bash
tools/spikes/lore-baseline/collect-baseline.sh /tmp/lore-upstream docs/phase-minus-1/lore-baseline
python3 tools/spikes/lore-baseline/make-manifest.py
# build probes were run with cargo:
cargo build --release --locked --bin lore --bin loreserver
cargo build --release --locked -p lore-capi
```

The upstream checkout is fixed by commit and lockfile, and dependency metadata is retained. Limitation: dependencies were fetched from the configured crates mirror; the probe is not yet a fully hermetic offline rebuild. All target triple builds were not rebuilt in this task (only host macOS targets for probes); the manifest records installed targets.

## Acceptance

- [x] Fixed Lore commit, clean tree and dependency state recorded.
- [x] Reproducible toolchain manifest and raw collection logs recorded.
- [x] Real CLI/server and C API build probes passed; smoke invocation of C API passed.
- [ ] Full hermetic/offline build and every platform target build — not run in P-1-01 (deferred; no claim of PASS).
