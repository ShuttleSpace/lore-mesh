# P1-01-LORE-ADAPTER — Lore Adapter 与能力协商

- Phase：Phase 1  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Lore Adapter Lead  
- Depends On：GATE_0, GATE_MINUS_1  
- 初始状态：`NOT_STARTED`

## 目标

基于 Phase -1 结论实现 Lo 对 Lore 的唯一正式适配边界。

## 工作范围

- 实现稳定 Port/Adapter、能力查询、错误映射、进度与取消。
- 只使用已被 Phase -1 证明的 Lore 公共 API/C API。
- 内部 Rust API 仅在已有批准 ADR 下使用并固定 Commit。
- 加入 Adapter Contract Tests。

## 允许修改路径

- `crates/lo-lore-adapter/**`
- `contracts/lore-capability-map/**`
- `tests/adapter/**`
- `docs/adapter/**`

## 禁止事项

- 修改 Lore 上游
- 其他 Crate 直接依赖 Lore 私有 crate
- 绕过 Partition ACL/Ref CAS/Revision Verify

## 验收标准

- [ ] 所有调用映射到 API Inventory 的具体证据。
- [ ] 无私有 Store 访问。
- [ ] 能力不足返回结构化错误而非伪成功。
- [ ] Adapter Conformance 通过。

## 验证

- Adapter unit/integration tests
- 固定 Lore SHA 下 public API link tests
- Partition/CAS negative tests

## 证据

- `adapter-capability-map.json`
- `adapter-conformance.log`
- `public-api-call-trace.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
