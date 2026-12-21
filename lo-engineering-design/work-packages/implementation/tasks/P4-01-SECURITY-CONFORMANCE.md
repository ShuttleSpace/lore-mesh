# P4-01-SECURITY-CONFORMANCE — 安全、权限、扩展与供应链 Conformance

- Phase：Phase 4  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Security Lead  
- Depends On：P2-02-AUTHZ-CATALOG, P2-06-CONFLICT-SESSION, P3-01-C-ABI  
- 初始状态：`NOT_STARTED`

## 目标

完成 V0.1 安全发布门禁。

## 工作范围

- 身份、Token 轮换、设备撤销、ACL、Branch Protection、Approval、Audit。
- Bundle/parser/Frame/Fuzz、WASM/Process Sandbox、Egress、Credential Broker。
- SBOM、许可、锁文件、构建证明、签名、漏洞和依赖扫描。

## 允许修改路径

- `tests/security/**`
- `tests/fuzz/**`
- `tools/security/**`
- `docs/security/**`
- `.github/**`

## 禁止事项

- 未经批准的渗透到生产系统
- 秘密进入证据/日志
- 第三方插件自动执行

## 验收标准

- [ ] 所有关键威胁场景有证据。
- [ ] 关键审计/权限链无静默失效。
- [ ] SBOM/许可证/签名/构建来源完整。
- [ ] 高危未关闭问题阻止 RC。

## 验证

- security conformance suite
- fuzz corpus regression
- dependency/license/sbom scan
- audit tamper tests

## 证据

- `security-gate-report.md`
- `sbom.json`
- `license-report.md`
- `fuzz-regression.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
