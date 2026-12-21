# P3-04-ANDROID — Android JNI/AAR 与 Kotlin SDK

- Phase：Phase 3  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Android Platform Lead  
- Depends On：P3-01-C-ABI, P0-06, P2-04-SYNC-ENGINE  
- 初始状态：`NOT_STARTED`

## 目标

完成 Android ARM64 JNI/AAR、Kotlin SDK 和真实设备集成。

## 工作范围

- JNI opaque handles、线程安全、suspend/Flow、取消、重复释放。
- SAF URI/FD、Keystore、WorkManager/前台限制和进程终止恢复。
- 真实端到端 local VCS/sync/bundle tests。

## 允许修改路径

- `platforms/android/**`
- `bindings/kotlin/**`
- `tests/platform/android/**`

## 禁止事项

- 把 content:// 当 POSIX Path
- 依赖常驻后台进程
- 未测试 ABI 宣称支持

## 验收标准

- [ ] ARM64 真机完成端到端闭环。
- [ ] JNI 生命周期/线程/异常/取消测试通过。
- [ ] SAF 授权和撤销行为通过。
- [ ] AAR 产物可追溯并可由测试 App 加载。

## 验证

- instrumentation tests on real devices
- JNI lifetime tests
- AAR packaging/install tests

## 证据

- `android-device-matrix.json`
- `android-sdk-conformance.log`
- `aar-build-load.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
