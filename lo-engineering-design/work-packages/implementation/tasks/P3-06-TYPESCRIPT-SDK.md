# P3-06 — 官方 TypeScript SDK（远端 API）

## 目标

交付正式 TypeScript SDK，覆盖 Lo Server Control Plane、长任务、事件游标和受控 Data Plane。此任务不把 Browser/WASM 本地 VCS 自动提升为 V0.1 Stable。

## 实施重点

- OpenAPI、事件 Schema、Frame Contract 是生成源；生成 DTO/Client，不手改生成文件。
- 手写 TypeScript 友好包装：显式 Client Context、凭据注入、Capability Query、Task Handle、AbortSignal。
- SSE 通过 Last-Event-ID 和稳定事件游标恢复；Replay 不触发副作用。
- Data Plane 必须经 Gateway 授权和短期 Transfer Capability；不能直连 Lore 内部接口。
- Node/Browser 等运行时能力分别测试。Browser WASM 本地 VCS、OPFS/IndexedDB 的稳定性不属于本任务默认承诺。

## 验收

见同名 JSON Manifest。至少提供真实 Lo Server 测试实例上的 Conformance 记录、运行时矩阵、生成漂移检查和版本发布清单。
