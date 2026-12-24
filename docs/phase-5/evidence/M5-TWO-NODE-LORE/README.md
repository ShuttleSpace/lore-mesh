# M5 two-node real Lore E2E

Run `python3 tests/e2e/run_two_node_lore_e2e.py` with `--lo path/to/lo` and real `lore`/`loreserver` binaries (defaults work against `/tmp/lore-target/release`).

The suite drives two independent `lo` repositories against one real `loreserver` over gRPC:

- create/publish/clone, two-way sync, explicit branch merge
- divergent edits -> push conflict -> sync merge -> resolve mine -> commit -> publish -> peer sync
- offline work via `lo --offline` (`add`/`commit`), failed push while server down, restart, publish, peer sync
- acknowledged push followed by SIGKILL and restart; peer sync keeps the acknowledged revision and a second push is idempotent
- bundle export/verify/inspect/import roundtrip

Crash-durability note: upstream `loreserver` flushes local stores asynchronously (`flush_delay_seconds` default 10s). This suite configures `flush_delay_seconds = 1` and waits 2s after the acknowledged push before SIGKILL; production deployments that require zero-loss crash semantics must account for the store flush interval (or run a store with synchronous durable persistence).
