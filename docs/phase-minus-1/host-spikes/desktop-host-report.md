# P-1-05 — Desktop Host Spike Report

- Task: P-1-05 (`platforms/spikes/desktop/**`)
- Host: macOS 26.7 arm64 (Darwin 25.6.0), Rust target `aarch64-apple-darwin`
- Source kind: real_host
- Result: PASS for real filesystem persistence, fsync/rename atomicity, abrupt-exit recovery and persisted lock observation; NOT_RUN for credential interface and full Lore-core loading (see Limitations)

## Environment

- Rust: rustc/cargo 1.100.1; Apple clang 21.0.0; Xcode 27.3; macOS 26.7 arm64.
- Raw build log: `raw-logs/desktop-build.log` — `cargo build --release` exit 0; non-fatal `rust-objcopy`/`libLLVM.dylib` warning.
- Probe source: `platforms/spikes/desktop/src/main.rs`
- Probe binary: `platforms/spikes/desktop/target/release/lo-host-probe` (copied to `platforms/spikes/desktop/bin/lo-host-probe`).

## Execution evidence

Command: `platforms/spikes/desktop/target/release/lo-host-probe <command> /tmp/lo-desktop-spike`

From `raw-logs/desktop-probe.log`:
- `roundtrip`: exit 0, `{"op":"roundtrip","path":"/tmp/lo-desktop-spike/state.txt","persisted":true,"value":"desktop-persisted-v1"}`.
- `write-crash`: abrupt `process::exit(9)` after writing lock marker and `pending` state; `crash_exit=9`.
- `recover` (new process): exit 0, `persisted_state=pending`, `lock_present=true`, `recovered=true`.

## Capability statement

| Capability | Result |
|---|---|
| Real filesystem create/write/read | PASS |
| fsync + atomic rename | PASS (probe calls `File::sync_all` then `rename`) |
| Persisted state observed after process kill | PASS (new process reads `pending`; lock marker observable) |
| Credential interface probe | NOT_RUN (no OS credential store probe in this spike) |
| Full Lore Rust Core entry load via host | NOT_RUN (probe is a minimal Rust host entry; Lore core is linked/validated separately by C API/Lore CLI probes) |

## Limitations / Gate impact

Desktop is the only platform with runtime host evidence in Phase -1. It does not establish credential-store, GUI/file-authorization, or full Lore-core host integration semantics. Gate -1 overall cannot pass until Android and iOS real-device evidence is supplied.
