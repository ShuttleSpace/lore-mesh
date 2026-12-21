# P1-02-LOCAL-VCS — 本地 VCS Use Case 闭环

- Phase：Phase 1  
- 优先级：P0  
- 风险：HIGH  
- Owner Role：Core VCS Lead  
- Depends On：P1-01-LORE-ADAPTER, P0-05  
- 初始状态：`NOT_STARTED`

## 目标

实现本地 Repository/Instance/Branch/Revision Use Case 和高频 VCS 流程。

## 工作范围

- init/open/clone（按 Lore API 能力）/status/add/stage/commit/diff/log/show。
- branch create/rename/copy/delete/archive/switch 的身份语义。
- Merge/Rebase/Cherry-pick/Revert 仅在 Lore API 能安全支撑时启用。
- 命令行为与 Lore Stage 非 Git Index 语义一致。

## 允许修改路径

- `crates/lo-api/**`
- `crates/lo-domain/**`
- `crates/lo-lore-adapter/**`
- `apps/lo-cli/**`
- `tests/local-vcs/**`

## 禁止事项

- 第二套 Git Object/Index
- 猜测实现缺失 Lore 操作
- 静默覆盖工作区或分支引用

## 验收标准

- [ ] 本地核心用例端到端通过。
- [ ] 多 Instance 各自 Stage/工作区隔离。
- [ ] 所有有缺口的 Git-like 命令显示 Unsupported/Deferred。
- [ ] 无网络可完成本地提交和查看历史。

## 验证

- local VCS integration suite
- multi-instance tests
- offline test suite

## 证据

- `local-vcs-conformance.log`
- `command-behavior-matrix.md`
- `multi-instance-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
