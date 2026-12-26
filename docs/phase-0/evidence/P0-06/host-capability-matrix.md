# Host Capability Matrix (P0-06)

Hosts are capability descriptors with opaque handles; no contract exposes `Path`, assumes POSIX
atomic rename, assumes a resident process, or silently emulates missing capabilities.

Capabilities: `storage, file, uri, fd, bookmark, opfs, credential, network, task, runtime`.
Levels: `stable`, `partial`, `unavailable`, `unknown` (default unknown).

| Capability | native | apple-ios | android-arm64 | ohos-arm64 | browser-wasm |
|---|---|---|---|---|---|
| storage | stable | stable | stable | stable | stable |
| file | stable | stable | partial | partial | unavailable |
| uri | partial | unavailable | stable | partial | partial |
| fd | stable | partial | stable | partial | unavailable |
| bookmark | unavailable | stable | unavailable | unknown | unavailable |
| opfs | unavailable | unavailable | unavailable | unavailable | stable |
| credential | partial | stable | stable | partial | unavailable |
| network | stable | stable | stable | stable | stable |
| task | stable | stable | stable | stable | partial |
| runtime | stable | stable | stable | partial | partial |

## Contract rules

- `HostCapabilities::require(cap)` succeeds only when level is `stable`; missing/partial returns
  `CAPABILITY_UNAVAILABLE` with the actual level.
- `Host::open_uri` requires `uri`; `resolve_bookmark` requires `bookmark`; `close` requires the
  handle kind's capability.
- `HostExecutorContract::documented_default()`: foreground-only, no background support.
- `AdapterStatus` reports release level and `stable_gate: NOT_RUN` until real device stable gates pass; `to_json` clamps advertised `stable` capabilities to `partial` unless `release_level=Stable` and `stable_gate=PASS` (functional `HostCapabilities` used by operations are unchanged).
- All five platform adapters are `Experimental` or `Spike`; no adapter claims stable gate in Phase 0.
