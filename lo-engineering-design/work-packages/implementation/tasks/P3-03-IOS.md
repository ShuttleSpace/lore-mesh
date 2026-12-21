# P3-03-IOS — iOS XCFramework 与 Swift SDK

- Phase：Phase 3  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：iOS Platform Lead  
- Depends On：P3-01-C-ABI, P0-06, P2-04-SYNC-ENGINE  
- 初始状态：`NOT_STARTED`

## 目标

完成 iOS 真机/Simulator XCFramework、Swift SDK 和宿主生命周期集成。

## 工作范围

- ARM64 device + simulator slices。
- Swift Context/Task Handle/Flow/Cancel/Resource lifecycle。
- Keychain、Sandbox、Document Picker、安全授权与取消/恢复。
- 真实端到端 VCS/sync/bundle 测试。

## 允许修改路径

- `platforms/ios/**`
- `bindings/swift/**`
- `tests/platform/ios/**`

## 禁止事项

- 把静态库描述为绕过签名/审核/侧载
- 依赖 iOS 退出回调保证数据保存
- 未经授权访问任意本地路径

## 验收标准

- [ ] 至少一台真实 iOS 设备完成端到端。
- [ ] Simulator/device 包链接正确。
- [ ] 文件授权 revoke/应用终止恢复行为通过。
- [ ] Stable 与 Experimental 状态有实际依据。

## 验证

- XCTest/device integration tests
- XCFramework lipo/arch checks
- file authorization and cancellation tests

## 证据

- `ios-device-matrix.json`
- `ios-sdk-conformance.log`
- `xcframework-build.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
