# P3-01-C-ABI — 稳定 C ABI 与跨语言生命周期

- Phase：Phase 3  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：FFI Lead  
- Depends On：P0-05, P0-06, P0-08, P1-02-LOCAL-VCS  
- 初始状态：`NOT_STARTED`

## 目标

交付独立于 Lore C API 的稳定 Lo C ABI。

## 工作范围

- opaque handles/fixed-width types/version query/explicit release。
- FFI panic catch、字符串/Buffer 长度、回调线程、取消、重复 close。
- ABI additive/major breaking policy and compatibility tests。

## 允许修改路径

- `crates/lo-ffi/**`
- `contracts/c/**`
- `bindings/c/**`
- `tests/ffi/**`

## 禁止事项

- 跨 ABI 暴露 Rust 内存布局/String/Vec/泛型
- panic 穿越 C 边界
- 使用 Lore C ABI 直接替代 Lo 稳定 ABI

## 验收标准

- [ ] C API header 是唯一源；ABI symbol tests 通过。
- [ ] 内存/生命周期/线程/取消测试通过。
- [ ] ABI Version Query 与兼容测试可自动化。

## 验证

- C header compile tests
- FFI lifecycle fuzz/integration tests
- ABI compatibility tests

## 证据

- `lo.h`
- `abi-manifest.json`
- `ffi-conformance.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
