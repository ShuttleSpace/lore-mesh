# 06 — 平台能力、SDK 与发布策略

## 1. 平台矩阵

| 平台 | V0.1 位置 | 交付形态 | Stable 门禁 |
|---|---|---|---|
| Windows x64 | V0.1 Release Train | CLI / Rust Library / C ABI | 真实 Host、安装升级、持久化、文件语义、凭据、完整测试 |
| macOS ARM64 | V0.1 Release Train | CLI / Rust Library / C ABI | APFS、Keychain、签名/公证、真实端到端 |
| Linux x64/ARM64 | V0.1 Release Train | CLI / Rust Library / C ABI | glibc 基线、文件权限、Secret Service 可用/不可用、安装恢复 |
| iOS ARM64 | V0.1 Release Train | XCFramework 静态库 + Swift SDK | 真机链接、App Sandbox、Keychain、文件授权、任务恢复 |
| Android ARM64 | V0.1 Release Train | JNI `.so` + AAR + Kotlin SDK | 真机 JNI、SAF、Keystore、进程恢复、WorkManager/前台限制 |
| HarmonyOS / OpenHarmony | Spike，后续独立晋级 | OHOS staticlib + NAPI `.so` + ArkTS SDK | SDK/NDK/真机/文件授权/凭据/Ability 生命周期 |
| Browser WASM | Spike，后续独立晋级 | WASM + TypeScript SDK + OPFS/IndexedDB | 双引擎、配额、存储清理、Worker、Fetch Streaming |

Desktop、Android、iOS 同属 V0.1 Release Train，但各自独立晋级 Stable。一个平台未通过真实测试，不得因其他平台发布而标记 Stable。

## 2. 工具链

- Rust toolchain、Cargo、Lore Commit、C/C++ Toolchain、Xcode/SDK、Android NDK、Harmony SDK/NDK、WASM/JS 工具链和 Code Generator 均纳入版本化 Toolchain Manifest。
- CI 使用精确版本或明确兼容区间；依赖 Lockfile 入库。
- 固定环境构建可复现；无法复现时必须记录差异理由、供应链来源、SBOM 和签名证明。
- 提供统一 `lo-dev` 入口封装 setup/check/build/test/codegen/lint/doctor；各平台命令可以实现差异但输出结构统一。

## 3. Host Contract

Host 显式报告：

- Storage: `NATIVE_FILESYSTEM`、`DOCUMENT_PROVIDER`、`ORIGIN_STORAGE`、`READ_ONLY` 等等级。
- File: range read、stream read/write、stat、enumerate、atomic replace、durability、lock、symlink、case semantics。
- Credential: secure store、session-only、unavailable。
- Network: HTTPS、HTTP/2、streaming、proxy、TLS trust、cancellation。
- Task: foreground/background/best-effort/resume/suspend support。
- Runtime: executor injection、thread affinity、callback dispatcher、memory/CPU budget。

Host 能力不同可以拒绝某些操作或使用安全降级；不能假装普通 POSIX Path、后台常驻线程或原子 rename 在所有平台都存在。

## 4. iOS / Android 注意点

- iOS 默认静态库集成 XCFramework；静态库不是绕过签名、Provisioning、Entitlement、审核或侧载要求的方式。
- Android 首要 ARM64； SAF `content://` 是 URI/授权能力，不等于 POSIX Path；通过 ContentResolver/FD/Host API 读写。
- Android / iOS 进程可被系统终止；不能依赖退出回调；依靠持久化 Intent/Checkpoint/Operation State 恢复。
- 移动端同步优先用户前台触发；后台只在系统批准范围内 best effort，不承诺常驻。

## 5. HarmonyOS / Browser

- HarmonyOS 先做真实 NDK/SDK 与 ArkTS NAPI Spike；没有真机和工具链证据不能标 Stable。
- Browser 不提供 Server/Listener，不可访问宿主任意路径；通过 OPFS 保存内容、IndexedDB 保存元数据，用户选择文件需明确授权。
- Browser Remote 需要 Lo Server Browser-compatible HTTPS Fetch Streaming / SSE；若暂缺，则提供本地 VCS/Bundle，Remote 明确 Unsupported。
- Web SDK 是官方 API 消费面，但 WASM Runtime 的发布级别可独立为 Experimental。

## 6. 官方 SDK

- Rust SDK：原生 Core 和 Server 内部/外部调用。
- C SDK：稳定 ABI。
- Swift：iOS。
- Kotlin：Android。
- ArkTS：HarmonyOS。
- TypeScript：正式远端 API SDK，覆盖 Control Plane、Operation/Task、事件游标和受控 Data Plane；Node/Browser 运行时分别做 Conformance。Browser/WASM 本地 VCS 与 OPFS/IndexedDB 能力单独保持 Experimental/Spike，不能因 TypeScript SDK 发布而自动晋级。
- Flutter/Dart 和 React Native 不提供官方 SDK；提供桥接指南、最小示例和 Conformance。

SDK 以 Use Case API 为主，Domain API 为辅，Extension API 单独治理。`LoContext` 显式注入 Config、Host Adapter、Credential Provider、Executor 和 Resource Budget。长任务返回 Task Handle，支持 progress/events/cancel/query/resume。Value/Handle/Resource 生命周期和释放规则需逐语言明确。

## 7. 发布级别与兼容

发布级别：Stable、LTS、Experimental、Deprecated、Unsupported。Platform、SDK、ABI、Protocol、Config、Bundle Schema 和 Plugin ABI 独立版本管理。Stable API/ABI 删除/破坏性变更走 Major；Stable API deprecation 至少跨两个 Stable Train；协议保留明确 read range；Bundle 读兼容长期治理。安全修复可缩短常规弃用周期，但必须记录兼容影响。
