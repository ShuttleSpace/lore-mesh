# P4-04-RC-RELEASE — RC 冻结、全链路验收与 V0.1 发布

- Phase：Phase 4  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Release Owner / Independent Verifier  
- Depends On：P4-01-SECURITY-CONFORMANCE, P4-02-FAULT-PERFORMANCE, P4-03-BACKUP-DR, P3-02-DESKTOP, P3-03-IOS, P3-04-ANDROID  
- 初始状态：`NOT_STARTED`

## 目标

执行 Feature Freeze、RC、独立全链路验收并发布 V0.1。

## 工作范围

- 建立 RC 冻结清单；只接收严重缺陷、安全/数据完整性/发布阻断问题。
- 跨 Desktop/Android/iOS 验证 CLI/Core/SDK/Server/Sync/Bundle/Conflict/Recovery。
- 验证协议/ABI/Schema/Bundle 兼容和升级路径。
- 打包签名、SBOM、NOTICE、发布说明、Doctor/支持包与安全补丁流程。

## 允许修改路径

- `docs/release/**`
- `tools/release/**`
- `.github/workflows/**`
- `tests/e2e/**`

## 禁止事项

- 门禁未通过强行发布
- 把 Experimental 平台标 Stable
- 未批准的范围扩大

## 验收标准

- [ ] 所有必需 Gate PASS 或有用户批准且不损害安全/数据完整性的范围调整。
- [ ] 三平台发布级别分别记录。
- [ ] 产物/源码/工具链/Lore SHA 可追溯。
- [ ] 回滚、迁移、支持和安全响应文档齐全。

## 验证

- full cross-platform E2E
- release artifact verification
- independent release review

## 证据

- `v0.1-release-checklist.md`
- `platform-promotion-matrix.json`
- `artifact-signature-report.md`
- `independent-release-review.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
