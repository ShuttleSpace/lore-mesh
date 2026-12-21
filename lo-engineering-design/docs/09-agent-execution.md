# 09 — Agent 工程执行系统

## 1. 组成

- 外部 Loop Orchestrator：决定 Work Package DAG、优先级、风险、预算、重试和 Gate。
- Agent Executor：只执行已分配任务，不自行改变架构、范围或门禁。
- Rust Core + CLI：提供任务状态、执行器、审批、事件和恢复接口。
- SQLite：任务状态权威存储；Snapshot + Append-only Event Log。
- Executor Adapter：本机进程、Sandbox、容器或远程执行器统一契约。
- JSON-RPC 2.0：命令/控制；JSONL Event Stream：事件/日志/进度。

## 2. 工作包最小结构

每个 Work Package 必须包含：

- 稳定 `id`、标题、Phase、Owner Role、Priority、Risk Level。
- `depends_on` 与可并行标签。
- Objective、Non-goals、Inputs、Assumptions。
- `allowed_paths`、`forbidden_paths`、允许命令、网络出口、凭据和资源预算。
- Requirements、Acceptance Criteria、Verification Commands。
- Expected Evidence、Rollback、Handoff/Blocker Rules。
- Status：`NOT_STARTED` / `READY` / `RUNNING` / `REVIEW` / `PASSED` / `FAILED` / `BLOCKED` / `NEEDS_USER_INPUT` / `DEFERRED`。

## 3. 调度和执行

- 任务按 DAG、优先级、风险、资源预算和平台约束调度。
- 最小执行单元可独立验证；共享文件有 Owner，使用独立 Git Worktree 和集成队列。
- 每类任务有并发上限和全局预算；系统预算包括 CPU、内存、磁盘、网络、时间和模型调用。
- Capability Manifest 决定路由；不满足最小能力则拒绝或走明确 fallback。
- 风险等级决定最低模型/执行器能力和人工审批要求。
- 失败按类别重试：瞬时错误有限重试；确定性代码失败进入修复；永久阻断停下并输出证据；用户输入阻断设为 NEEDS_USER_INPUT。
- 安全 Checkpoint 持久化 Task State、变更引用、最近测试和事件游标；迁移 Agent 只在安全检查点执行。

## 4. 任务状态与事件

- SQLite 是状态权威；状态 Snapshot + Append-only Event Log。
- JSON-RPC 2.0 提供读取/创建/领取/更新/审批/取消/恢复 Work Package 的控制 API。
- JSONL Event Stream 提供 Task/Agent/Command/Log/Progress/Verification/Audit 事件。
- 至少一次传递 + Event ID 去重；不要假设 Exactly-once 网络传递。
- Process Supervision + Execution Lease 防止重复执行；Lease 过期后先恢复/检查副作用状态，不盲目重放。
- Approval Gate 持久化决策者、批准的输入 Hash、范围、时间、过期和撤销状态。

## 5. Agent 安全

- OS Native Sandbox 优先；不能提供 sandbox 时，只允许安全低风险任务或经批准降级。
- 数据与指令分离；不可信仓库内容、网页、文档和工具结果不能覆盖上层 Agent 规则。
- Command Policy 对 shell、写文件、删除、网络、构建脚本和外部发布分类授权。
- Egress Policy 默认拒绝，按域名/服务/用途批准；凭据由 Credential Broker 按任务短期注入。
- 每个 Agent 有 Trust Level、Capability Manifest、Resource Budget、Project/Task Scope。
- 变更隔离于独立 Worktree；自动测试后由独立验证 Agent/角色审查。
- Kill Switch 触发后停止新派发；取消进行中任务并查询未完成写操作的实际结果；记录 Incident State。

## 6. 可观测与回放

- 日志、Metrics、Trace、Audit/Event 关联 Project/Task/Agent/WorkPackage/Commit。
- 回放可以复现输入、命令、事件和验证路径；绝不自动重放外部副作用（发送、发布、删除、支付、审批等）。
- 自修复仅用于确定性低风险问题；高风险修复必须申请审批。

## 7. 完成定义

只有机器验收器通过且证据存在，Task 才能标记 PASSED。Phase Gate 读取 `result.json` 和原始证据清单；模型声称完成、Markdown 勾选或空测试日志均不充分。`NEEDS_USER_INPUT` 代表阶段停在交接，不授权进入下一 Phase。
