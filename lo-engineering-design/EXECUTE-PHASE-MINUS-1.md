# Agent Execution Request — Phase -1

## 目标

只完成 `lo` Phase -1 技术可行性验证，形成有原始证据的 Capability Matrix 和 Go/No-Go。不要实施 Phase 0 或任何正式产品功能。

## 阅读顺序

1. 根目录 `AGENTS.md`。
2. `docs/00-engineering-charter.md`、`docs/01-decision-register.md`、`docs/10-open-verifications.md`。
3. `docs/07-phases-and-gates.md`。
4. `work-packages/phase-minus-1/README.md`。
5. 逐个读取 `work-packages/phase-minus-1/tasks/P-1-01.json` 至 `P-1-08.json` 以及对应 Markdown。
6. 如需产品背景，读取 `source/LORE_MESH_SPEC_V2.1.md`，但新决策优先。

## 执行要求

1. 先检查当前仓库、Lore 源码和工具链是否存在。不得猜测源码路径或 Commit；记录实际定位结果。
2. 首先执行 P-1-01，固定 Lore Commit 和工具链。未固定 SHA 前，不得对 Lore 能力作结论。
3. 根据 `depends_on` 调度任务；P-1-03 与 P-1-05 可在前置完成后并行。所有任务必须在各自 `allowed_paths` 内修改。
4. 所有测试必须区分 `real_lore`、`real_host`、`mock` 和 `static_analysis`。Mock 不得作为真实 Store、设备或 Server 的 PASS 证据。
5. Android 和 iOS 必须有真实设备证据；若当前执行环境没有设备，完成全部独立安全工作后，明确标记 `BLOCKED` 或 `NEEDS_USER_INPUT`，写清需用户提供的设备/访问方式，不得伪造。
6. 绝不修改 Lore 上游源码、私有 Store、Mutable Store、Branch Latest 或内部 Fragment 序列化；不绕过 Partition ACL 和 CAS。
7. Bundle Clone 仅做正式公开 API 能力探测。无公开安全 API 则标 `DEFERRED`，不要实现私有写入 workaround。
8. 每个 Work Package 保存原始命令、退出码、日志、设备/环境信息、Commit 和证据 Hash。
9. `P-1-08` 由独立验证角色审查原始证据，形成 `docs/phase-minus-1/final/`。
10. 只允许输出 `GATE_MINUS_1: PASS`、`BLOCKED`、`NEEDS_USER_INPUT` 或 `FAIL`。只有 PASS 才授权 Phase 0。

## 不得执行

- 不得实现完整 CLI、Lo Server、正式 SDK 或同步产品代码。
- 不得自动开始 Phase 0。
- 不得更改 V0.1 范围以绕过阻塞。
- 不得把源码中存在某函数等同于 API 稳定可用。
- 不得把 `LOOP_DONE` 或 Agent 自我声明视作 Gate 通过。

## 终止与交接

如果需要用户拥有的设备、凭据、上游访问或审批：完成所有安全独立任务，创建 blocker handoff，写入 `phase-result.json`，`terminal_state=needs_user_input`，`gate_decision=NEEDS_USER_INPUT`。不得用假设替代用户决策。
