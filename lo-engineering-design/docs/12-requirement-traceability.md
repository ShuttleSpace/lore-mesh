# 12 — 需求与 Work Package 追踪矩阵

本目录下 `contracts/requirements.json` 是机器可读需求索引。每个 Work Package 的 `requirements` 必须引用已登记的 Requirement ID；禁止孤立需求或无追踪任务。

| Requirement ID | 需求 | Work Package |
|---|---|---|
| `FEAS-001` | 固定 Lore Commit、依赖状态与可复现工具链 | `P-1-01` |
| `FEAS-002` | Lore 公共 API 能力盘点 | `P-1-02` |
| `FEAS-003` | 真实 Lore Store 生命周期 | `P-1-03` |
| `FEAS-004` | Fragment、Link Closure 与 Ref CAS | `P-1-04` |
| `FEAS-005` | 真实跨平台 Host 能力 | `P-1-05` |
| `FEAS-006` | Bundle V1 真实闭环 | `P-1-06` |
| `FEAS-007` | 故障注入与恢复证据 | `P-1-07` |
| `FEAS-008` | Phase -1 Go/No-Go | `P-1-08` |
| `ENG-001` | Monorepo 与可复现工具链 | `P0-01` |
| `ENG-002` | Contract Source of Truth | `P0-02` |
| `ENG-003` | 架构边界自动检查 | `P0-03` |
| `ENG-004` | Domain Model 与状态机 | `P0-04` |
| `ENG-005` | LoContext 与 Use Case API | `P0-05` |
| `ENG-006` | Host Capability Contract | `P0-06` |
| `ENG-007` | SQLite 控制状态与恢复 | `P0-07` |
| `ENG-008` | 错误、事件与审计契约 | `P0-08` |
| `ENG-009` | Conformance Kit 与 Fixtures | `P0-09` |
| `ENG-010` | CI 与 Agent Work Package Loop | `P0-10` |
| `CORE-001` | Lore Adapter 正式 API 集成 | `P1-01-LORE-ADAPTER` |
| `CORE-002` | 本地 VCS 用例 | `P1-02-LOCAL-VCS` |
| `CORE-003` | 工作区索引与文件语义 | `P1-03-WORKSPACE-INDEX` |
| `CORE-004` | CLI 与机器接口 | `P1-04-CLI-AUTOMATION` |
| `CORE-005` | 本地操作恢复与维护 | `P1-05-LOCAL-RECOVERY` |
| `SRV-001` | Lo Server Control Plane | `P2-01-SERVER-CONTROL` |
| `SRV-002` | 身份、授权与 Catalog | `P2-02-AUTHZ-CATALOG` |
| `SRV-003` | 受控 Data Plane | `P2-03-DATA-TRANSFER` |
| `SYNC-001` | Sync Plan 与 CAS 发布 | `P2-04-SYNC-ENGINE` |
| `BND-001` | Bundle V1 | `P2-05-BUNDLE-V1` |
| `CON-001` | Conflict Resolution Session | `P2-06-CONFLICT-SESSION` |
| `ABI-001` | 稳定 C ABI | `P3-01-C-ABI` |
| `PLAT-001` | Desktop 真实 Host 与发布 | `P3-02-DESKTOP` |
| `PLAT-002` | iOS Host 与 Swift SDK | `P3-03-IOS` |
| `PLAT-003` | Android Host 与 Kotlin SDK | `P3-04-ANDROID` |
| `PLAT-004` | HarmonyOS / Browser WASM Spike | `P3-05-HARMONY-WASM-SPIKES` |
| `SDK-TS-001` | 官方 TypeScript 远端 API SDK | `P3-06-TYPESCRIPT-SDK` |
| `SEC-001` | 安全与供应链 Conformance | `P4-01-SECURITY-CONFORMANCE` |
| `QUAL-001` | 故障、耐久性和性能门槛 | `P4-02-FAULT-PERFORMANCE` |
| `OPS-001` | 服务端备份、恢复和升级 | `P4-03-BACKUP-DR` |
| `REL-001` | RC 与 V0.1 发布 Gate | `P4-04-RC-RELEASE` |

## 追踪规则

- 需求定义来自已批准的决策登记簿和规范文档，不是新增产品范围。
- 每个需求至少映射一个 Work Package；每个 Work Package 至少引用一个需求。
- 验收证据必须能回溯到 Requirement ID、Work Package ID、Commit 和原始测试输出。
- 范围变更必须更新需求索引、Work Package 和 ADR，并经过 Approval Gate。
