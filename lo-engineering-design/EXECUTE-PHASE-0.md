# Agent Execution Request — Phase 0

## 前置条件

只有 `docs/phase-minus-1/final/phase-result.json` 经独立验证为 `terminal_state=passed` 且 `gate_decision=PASS` 时才能执行。否则立即停止，不得开始 Phase 0 代码任务。

## 目标

建立可复现 Monorepo、Contract Source、Domain Model、LoContext、Host Capability Contract、SQLite 状态库、统一错误/事件、Conformance Kit、分层 CI 和 Agent Work Package 执行闭环。不得实现完整 VCS 产品功能。

## 阅读顺序

1. `AGENTS.md`。
2. `docs/00-engineering-charter.md`、`docs/01-decision-register.md`、`docs/02-architecture.md` 至 `docs/09-agent-execution.md`。
3. `work-packages/phase-0/README.md`。
4. 逐个读取 `work-packages/phase-0/tasks/P0-01.json` 至 `P0-10.json` 和对应 Markdown。
5. 读取 Phase -1 通过报告、Lore SHA、Toolchain Manifest 和 API Gap Register。

## 执行规则

- 按任务 DAG 执行；每个任务在独立 Worktree/文件所有权范围内运行。
- 不得自行调整 Cargo crate 边界、API Contract、DB 语义、Toolchain Policy 或 V0.1 范围；变更需 ADR + 授权。
- Contract 源文件为权威；生成物不得手改，CI 检查无漂移。
- `lo-domain` 不依赖 Lore、平台 API、Tokio、SQLite 或 UI。
- Host Adapter 不假装所有系统具有 POSIX Path、原子 rename、后台常驻和相同文件锁行为。
- SQLite 只保存 Lo 控制状态，不复制 Lore VCS 数据。
- 只有实际执行的测试可以标 PASS；未运行项为 NOT_RUN。
- 最终由独立验证角色审查 Gate 0 证据。

## Gate 0

最小工程从 clean checkout 编译；工具链锁定；Contract 代码生成重复执行无 diff；架构边界自动检查通过；Domain 状态机/不变量测试通过；SQLite 迁移/备份/恢复通过；Host Contract Conformance 可运行；分层 CI 可执行；一个真实 Work Package 可经历领取、执行、验证、审批/阻塞和持久化结果。

## 禁止推进

Phase 0 完成不等于开始 Phase 1。只有 Gate 0 PASS 后才允许发放 Phase 1 任务。
