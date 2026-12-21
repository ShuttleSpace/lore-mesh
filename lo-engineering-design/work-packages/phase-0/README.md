# Phase 0 — 工程基础、Contract 和 Domain Freeze

**前置条件：** Gate -1 = PASS。若 Gate -1 为 BLOCKED/NEEDS_USER_INPUT，不得开始本阶段产品代码工作；可做不触及决策与代码的文档准备，但不得标记 Phase 0 已启动。

## 任务 DAG

```text
P0-01 Scaffold/Toolchain ──► P0-02 Contract Source ──► P0-03 Architecture Lint
          │                         │
          │                         ▼
          ├──────────────────────► P0-04 Domain Model ──► P0-05 LoContext/API
          │                                                   │
          └──────────────────────────────────────────────────▼
                                                      P0-06 Host Contract
P0-04 + P0-05 ─► P0-07 SQLite State Store
P0-04 + P0-05 ─► P0-08 Error/Event Contract
P0-02/04/05/06/07/08 ─► P0-09 Conformance Kit ─► P0-10 CI/Agent Loop
```

## 任务列表

| ID | 任务 | 依赖 | 初始状态 |
|---|---|---|---|
| P0-01 | Monorepo、工具链、lo-dev | P-1-08 | NOT_STARTED |
| P0-02 | Contract Source 和生成 | P0-01 | NOT_STARTED |
| P0-03 | 架构边界自动检查 | P0-01/02 | NOT_STARTED |
| P0-04 | Domain Model / IDs / State Machines | P0-02 | NOT_STARTED |
| P0-05 | LoContext / Use Case / Task Handle | P0-04 | NOT_STARTED |
| P0-06 | Host Contract / Adapter 骨架 | P0-01/04/05 | NOT_STARTED |
| P0-07 | SQLite Schema / Journal / Recovery | P0-04/05 | NOT_STARTED |
| P0-08 | Error/Event/Audit Contract | P0-04/05 | NOT_STARTED |
| P0-09 | Conformance Kit / Fixtures | P0-02/04/05/06/07/08 | NOT_STARTED |
| P0-10 | CI/CD / AGENTS / WP Loop | P0-01…09 | NOT_STARTED |

## Gate 0

最小工程可编译、Contract 生成无漂移、依赖 DAG 自动检查通过、Domain 状态机测试通过、SQLite 迁移/恢复通过、Host Contract conformance 可执行、CI 从干净环境运行、Agent 可执行并完成一个 Work Package 的 PASS 或 NEEDS_USER_INPUT 交接。
