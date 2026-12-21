# P2-05-BUNDLE-V1 — Bundle V1 容器与离线导入导出

- Phase：Phase 2  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Bundle Lead  
- Depends On：P1-01-LORE-ADAPTER, P2-03-DATA-TRANSFER, P1-05-LOCAL-RECOVERY  
- 初始状态：`NOT_STARTED`

## 目标

交付规范化 Bundle 格式和安全离线交换流程。

## 工作范围

- Header + canonical CBOR Manifest + Frames + Index + Footer。
- Zstd/无压缩、原始内容 Hash、流式、分卷、检查点。
- 签名与可选加密分离；每 Bundle 随机 Data Key。
- inspect/verify/import 到已存在 Replica；先 Verify 再注册对象/发布引用。
- Clone 只有 Lore 正式 API 支持并经 ADR 批准才能实现。

## 允许修改路径

- `crates/lo-bundle/**`
- `contracts/bundle/**`
- `apps/lo-cli/**`
- `tests/bundle/**`

## 禁止事项

- 直接修改 Lore Store
- 重写历史 Hash/Repo ID 假造 Replica
- Verify 前发布 Ref
- 默认声称 E2EE

## 验收标准

- [ ] Reader/Writer 支持流式与索引读取。
- [ ] 坏 Hash、截断、压缩炸弹、路径穿越、超额资源被拒绝。
- [ ] Import 失败可恢复且不会覆盖现有引用。
- [ ] Bundle Clone 无正式 API 时明确 DEFERRED。

## 验证

- bundle roundtrip tests
- malicious bundle corpus
- volume/resume tests
- signature/encryption tests

## 证据

- `bundle-format-v1.md`
- `bundle-conformance.log`
- `malformed-bundle-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
