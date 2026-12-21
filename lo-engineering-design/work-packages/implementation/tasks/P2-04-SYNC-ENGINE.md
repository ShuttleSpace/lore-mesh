# P2-04-SYNC-ENGINE — Sync Plan、Remote 协调与 CAS 发布

- Phase：Phase 2  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Sync Engine Lead  
- Depends On：P2-02-AUTHZ-CATALOG, P2-03-DATA-TRANSFER, P1-05-LOCAL-RECOVERY  
- 初始状态：`NOT_STARTED`

## 目标

实现按需 Sync Plan、Remote 状态比较、依赖闭包、幂等恢复和最后 CAS。

## 工作范围

- Remote/Branch/Revision/Link DAG 比较。
- Plan 绑定本地/远端 Head、策略版本、能力快照。
- 执行前 revalidate；内容先传输验证，最后 CAS 更新 Ref。
- 多 Remote 独立失败；默认 integration_remote，--all 显式。
- 保留双方 Head 和部分成功结果；不实现 Remote-to-Remote Bridge。

## 允许修改路径

- `crates/lo-sync-engine/**`
- `crates/lo-api/**`
- `crates/lo-state-store/**`
- `apps/lo-cli/**`
- `tests/sync/**`

## 禁止事项

- Last-Write-Wins
- 静默 Force Push
- 服务端主动 P2P 复制
- 过期 Plan 直接发布

## 验收标准

- [ ] Plan 过期能识别并拒绝/重算。
- [ ] CAS 竞争不会覆盖远端新 Head。
- [ ] Link Closure 完整验证后才发布依赖 Ref。
- [ ] 断点恢复、取消、OUTCOME_UNKNOWN 和 PARTIAL_SUCCESS 语义通过。

## 验证

- two-client sync E2E
- divergence/concurrency tests
- remote partial failure tests
- CAS and link closure tests

## 证据

- `sync-state-matrix.md`
- `sync-e2e.log`
- `partial-success-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
