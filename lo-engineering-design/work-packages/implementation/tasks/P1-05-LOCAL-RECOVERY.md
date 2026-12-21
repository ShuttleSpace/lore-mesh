# P1-05-LOCAL-RECOVERY — 本地操作 Journal、锁与恢复

- Phase：Phase 1  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Reliability Lead  
- Depends On：P1-02-LOCAL-VCS, P0-07  
- 初始状态：`NOT_STARTED`

## 目标

实现跨 Lore/SQLite 的操作意图、幂等、崩溃恢复和细粒度锁。

## 工作范围

- Intent + Operation ID + Request Hash；崩溃后 reconcile。
- Instance OS Lock、SQLite transaction、Branch CAS、Session Lock 分层。
- 提交中断、文件变更、磁盘不足、SQLite 损坏恢复。
- 安全撤销与 Restore 命令预览。

## 允许修改路径

- `crates/lo-state-store/**`
- `crates/lo-api/**`
- `crates/lo-domain/**`
- `tests/recovery/**`

## 禁止事项

- 仓库全局长锁
- 无核验删除可能已提交的数据
- 用时间戳代替 CAS/版本 Token

## 验收标准

- [ ] 重复操作幂等；同 ID 不同 Hash 拒绝。
- [ ] 锁不能阻塞无关 Instance/Branch。
- [ ] 提交未知结果可通过重读状态确认。
- [ ] 恢复不会丢失已成功提交的引用。

## 验证

- crash matrix tests
- concurrent instance tests
- disk-full tests
- idempotency tests

## 证据

- `local-recovery-matrix.csv`
- `crash-recovery.log`
- `lock-concurrency.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
