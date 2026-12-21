# P4-03-BACKUP-DR — Lo Server 备份、恢复、升级和运维

- Phase：Phase 4  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Server Operations Lead  
- Depends On：P2-01-SERVER-CONTROL, P2-02-AUTHZ-CATALOG, P2-04-SYNC-ENGINE  
- 初始状态：`NOT_STARTED`

## 目标

交付可靠的单节点 Lo Server 运维、备份恢复和升级流程。

## 工作范围

- 原生二进制和 OCI 镜像。
- Lore snapshot + SQLite snapshot + manifest 一致性。
- 隔离恢复、校验、受控切换、保留/异地副本。
- RPO/RTO 实测；lo server doctor、backup、restore、maintenance。
- 升级前兼容检查、备份、迁移、升级后验证；禁止错误地回滚已有新写入。

## 允许修改路径

- `apps/lo-server/**`
- `crates/lo-state-store/**`
- `tools/ops/**`
- `docs/operations/**`
- `tests/operations/**`

## 禁止事项

- V0.1 HA/多节点共识
- 复制 Lore 私有 Store 文件替代正式快照 API
- 宣称零数据丢失

## 验收标准

- [ ] 完整恢复演练成功，且验证 Repo/Ref/权限/客户端可用。
- [ ] 不一致快照被标记为不完整。
- [ ] RPO/RTO 是实测结果。
- [ ] 升级失败/回退边界明确。

## 验证

- backup/restore drill in isolated environment
- upgrade compatibility tests
- server doctor tests

## 证据

- `backup-manifest-schema.json`
- `restore-drill-report.md`
- `rpo-rto-measurement.json`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
