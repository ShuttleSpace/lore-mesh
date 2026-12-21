# 后续实施 Work Packages

这些任务不是 Phase -1/0 的替代品。只有前置 Gate 通过后，Orchestrator 才能发放对应任务。每个任务均有 JSON Manifest + Markdown 执行说明。

| Phase | WP | 说明 |
|---|---|---|
| Phase 1 | P1-01…P1-05 | Lore Adapter、本地 VCS、Workspace Index、CLI、恢复 |
| Phase 2 | P2-01…P2-06 | Lo Server、身份/Catalog、Data Plane、Sync、Bundle、Conflict |
| Phase 3 | P3-01…P3-06 | C ABI、Desktop、iOS、Android、Harmony/WASM Spike、TypeScript SDK |
| Phase 4 | P4-01…P4-04 | Security、Fault/Performance、Backup/DR、RC/Release |

Phase 3 的平台任务可在各自依赖满足后并行，但最终 V0.1 发布门禁必须同时审查 Desktop、iOS、Android；Stable 晋级逐平台判定。Harmony/WASM 任务仅为 Spike，不阻断 V0.1。TypeScript 远端 API SDK 是独立正式交付；Browser/WASM 本地 VCS 能力仍需单独验证，不随 TypeScript SDK 自动晋级。
