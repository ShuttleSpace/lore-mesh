# P2-02-AUTHZ-CATALOG — 身份、Catalog、ACL 与 Branch Protection

- Phase：Phase 2  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Identity/Security Lead  
- Depends On：P2-01-SERVER-CONTROL  
- 初始状态：`NOT_STARTED`

## 目标

实现服务端身份、资源目录、角色/资源授权、分支保护、审批和审计。

## 工作范围

- OIDC/Issuer+Subject、Service Account、Device Pairing/Revoke。
- Org/Team/User/Device/Repo Catalog；稳定 Resource IDs。
- RBAC+resource scopes、Branch Protection、Policy Version、Approval。
- 发布前服务端重新检查身份撤销、策略、审批与 CAS。
- 关键操作追加式独立 Audit Ledger。

## 允许修改路径

- `apps/lo-server/**`
- `crates/lo-server-*/**`
- `contracts/openapi/**`
- `crates/lo-domain/**`
- `tests/security/**`

## 禁止事项

- Email 作为稳定身份主键
- 客户端授权作为服务器最终判断
- 审计失败时静默继续关键管理操作

## 验收标准

- [ ] 未认证/越权/撤销/过期审批发布全部拒绝。
- [ ] 审批绑定具体 Revision/Ref/Policy Version/有效期。
- [ ] 审计包含 Actor/Device/Operation/Resource/Result。
- [ ] Catalog 不存取代 Lore 的 Revision/Fragment 数据。

## 验证

- OIDC/Device Auth integration tests
- ACL matrix tests
- revoke-before-CAS race tests
- audit tamper tests

## 证据

- `authorization-matrix.csv`
- `identity-integration.log`
- `audit-integrity-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
