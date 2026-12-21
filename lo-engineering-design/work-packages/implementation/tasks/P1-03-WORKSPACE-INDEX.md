# P1-03-WORKSPACE-INDEX — Workspace Index、Watcher 与一致性扫描

- Phase：Phase 1  
- 优先级：P0  
- 风险：HIGH  
- Owner Role：Workspace Engineer  
- Depends On：P1-02-LOCAL-VCS  
- 初始状态：`NOT_STARTED`

## 目标

建立可重建的工作区扫描索引和增量状态查询。

## 工作范围

- 实现 Watcher 增量优化、持久化扫描索引和显式全量 --scan。
- 规范路径编码、大小写碰撞、符号链接和特殊文件处理。
- 按平台 Storage Capability 进行安全降级。
- 提交前检测读取期间变化。

## 允许修改路径

- `crates/lo-api/**`
- `crates/lo-domain/**`
- `crates/lo-state-store/**`
- `crates/lo-host-*/**`
- `tests/workspace/**`

## 禁止事项

- 把 Watcher 当作正确性来源
- 跟随/写穿未授权 symlink
- 依赖所有平台原子 rename 相同

## 验收标准

- [ ] 索引损坏/丢事件可全量重建。
- [ ] status no-op 不扫描全仓。
- [ ] 大小写/路径碰撞能被稳定拒绝或报告。
- [ ] 提交期间变更不会生成不一致 Revision。

## 验证

- workspace scanner tests
- watcher-drop event simulation
- path semantics matrix
- commit-race tests

## 证据

- `workspace-index-report.md`
- `path-conformance.log`
- `watcher-recovery.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
