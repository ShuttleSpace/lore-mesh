# P3-05-HARMONY-WASM-SPIKES — HarmonyOS / Browser WASM 技术 Spike

- Phase：Phase 3  
- 优先级：P1  
- 风险：HIGH  
- Owner Role：Cross-platform Research Lead  
- Depends On：P0-06, P3-01-C-ABI  
- 初始状态：`NOT_STARTED`

## 目标

为 HarmonyOS 与 Browser/WASM 提供可行性证据和后续晋级建议，不阻断 V0.1。

## 工作范围

- HarmonyOS SDK/NDK、staticlib/NAPI/ArkTS async callbacks、真机存储/凭据。
- Browser wasm-bindgen、OPFS/IndexedDB、Worker、Fetch Streaming/SSE、配额和崩溃恢复。
- 维护 capability matrix 与 blocker report。

## 允许修改路径

- `platforms/harmonyos/**`
- `platforms/web/**`
- `bindings/harmony-arkts/**`
- `bindings/typescript/**`
- `docs/platform-spikes/**`

## 禁止事项

- 未经真实测试标 Stable
- 浏览器任意路径/监听 Server
- 将 Mock Browser 当真实引擎测试

## 验收标准

- [ ] 输出每个平台 Capability Matrix。
- [ ] 所有未通过能力标 BLOCKED/DEFERRED。
- [ ] 至少覆盖真实 Harmony 设备和两个浏览器引擎的测试计划/证据；不能访问时明确 NEEDS_USER_INPUT。
- [ ] 不阻断 V0.1 Gate。

## 验证

- OHOS toolchain/device probes
- two-engine browser persistence tests
- WASM memory/quota tests

## 证据

- `harmony-capability-report.md`
- `wasm-capability-report.md`
- `platform-blocker-register.json`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
