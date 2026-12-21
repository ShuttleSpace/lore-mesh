# 00 — 工程章程与规范基线

## 1. 产品定义

`lo` 是建立在 Epic Games Lore 之上的跨平台版本管理产品。对外正式面是 **CLI、Core、SDK**；不建设 GUI，不交付桌面 GUI 客户端。可提供可选轻量 TUI，但 TUI 不得进入 Domain/Core 的依赖链。

Lore 负责真实 VCS 数据、Revision DAG、Fragment、Partition、Store、Branch CAS 和原生复制语义。`lo` 提供 Git-like 命令体验、统一领域用例 API、Host 适配、Remote 编排、Bundle、权限/策略外层和各语言 SDK。禁止修改 Lore 上游代码或复制私有实现。

## 2. 规范权威与冲突解决

以下顺序具有规范效力：

1. 用户在本项目中明确批准的范围与安全约束。
2. 第 1–57 轮已批准的设计决策（按主题汇总在 `01-decision-register.md`）。
3. 本工程包中明确标记为 Normative 的架构、协议、数据模型、平台、阶段和安全规范。
4. 原始 `LORE_MESH_SPEC_V2.1.md` 中与以上内容不冲突的规定。
5. 实际代码、测试、注释、示例和 Agent 假设。

V2.1 保留为来源文件，不静默覆盖。冲突项以本包为准。若 V2.1 中描述了本决策包已明确延后的能力，需在实现任务和文档中标记 `DEFERRED`，不能保留为 V0.1 MUST。

实际 Lore API、平台 SDK 和 Host 能力以固定 Commit 下的源码、导出符号、真实链接和测试证据为事实依据。实测发现能力不存在时，记录 `BLOCKED`/`DEFERRED` 并提交 ADR；不能通过私有 Store 写入或改变产品安全边界来“修复”。

## 3. V0.1 产品范围

### 3.1 必须交付

- 一个 Rust Core、稳定 C ABI 和统一 Use Case API。
- `lo` CLI：本地 VCS 核心工作流、结构化 JSON/JSONL、稳定退出码、非交互模式和安全预览。
- 一个可靠的单节点 Lo Server：统一远端 Repository API、认证、授权、Catalog、Transfer、审计和维护接口。
- 一个 Integration Remote 默认规则和多 Remote 独立结果；`sync --all` 显式执行全部配置 Remote。
- Push / Fetch / Pull / Sync 的 Sync Plan、Ref 版本校验、Fragment 传输、内容验证和最后 CAS。
- Bundle V1：版本化容器、Manifest、压缩 Frame、签名能力、可选加密、流式读写、inspect/verify/import；导入到已有 Replica 的操作须通过正式 Lore API。Bundle Clone 若 Lore 无公开安全能力则延后。
- 文本差异/三方合并及核心二进制完整版本选择；基础 Asset Group 一致性规则。高级格式 Provider 不作为 V0.1 必需范围。
- Rust、C、Swift、Kotlin、ArkTS、TypeScript 的 SDK/绑定按平台能力和独立发布级别提供；不提供官方 Flutter/Dart 或 React Native SDK，仅提供集成指南、示例与 Conformance 规则。
- Desktop、Android、iOS 属于同一个 V0.1 发布列车；每个平台必须独立通过真实 Host/设备门禁后才可晋级 Stable。一个平台先 Stable 不代表其他平台自动 Stable。
- 安全、权限、审计、备份恢复、故障注入、性能基线、兼容性门禁和可诊断性。

### 3.2 V0.1 明确不做

- GUI；可选 TUI 仅提供辅助体验。
- Remote-to-Remote Bridge、跨 Server 中继和任何客户端 Mesh Listener。
- 常驻 Mesh Daemon、Peer 定时发现、DHT、自动后台 P2P 复制。
- Lo Server 高可用集群/多节点共识；V0.1 仅可靠单节点。
- 不同 Repository ID 的自动历史联邦或重写 Revision Hash。
- 无法由 Lore 正式 API 支撑的 Bundle Clone/空仓库 Replica 创建。
- 任意二进制格式自动 Merge、Fragment 级语义合并、未经验证的资产混合选择。
- V0.1 第三方插件下载/安装/执行；仅内置插件或内置能力。
- 官方 Flutter/RN SDK。

### 3.3 平台发布

Desktop、Android、iOS 共同构成 V0.1 Release Train。平台 Stable 晋级独立：构建、加载、真实持久化、工作区授权、取消/恢复、完整本地 VCS 与远端闭环必须通过该平台自己的 Host Conformance。HarmonyOS 与 Browser/WASM 在 V0.1 先做 Spike、能力矩阵和阻塞分析，不成为 V0.1 必须 Stable 的阻断项；后续独立晋级。

## 4. 架构决策原则

- Rust 是 Core 实现语言；稳定 C ABI 是跨语言底层边界。
- 默认采用 C 混合 Runtime 兼容路线：Executor、Storage 和平台能力由 Host 注入；不得让 Core 强制启动无法由宿主管理的全局运行时。
- 公共 API 统一语义，Host Bridge 允许平台优化，但不得改变领域结果和错误语义。
- Lore 默认是内容存储与 VCS 权威；仅在正式 Lore API 有缺口时评估 Host Storage Adapter，并需 ADR 与真实一致性验证。
- 优先自适应性能；Eco 为默认资源档位，Balanced/Performance 显式可选。
- Repository / Replica / Instance / Device 是不同身份实体；不能混为一谈。
- 用例 API 以 Use Case 为主、Domain API 为辅、Extension API 独立；不暴露 Lore 内部类型。
- 本地 SQLite 是 Lo 控制状态权威；Markdown/JSON 为导出/诊断格式，不可反向作为并发写入权威。

## 5. 运行状态与术语

- **PASS**：真实证据支持通过。
- **FAIL**：执行过，验收不满足。
- **NOT_RUN**：尚未执行。
- **BLOCKED**：有明确外部/上游/硬件/权限阻塞。
- **DEFERRED**：有意不纳入本版本。
- **NEEDS_USER_INPUT**：安全独立工作已完成，下一步确实需要用户提供决策、凭据、设备或审批。

“设计已经确定”与“能力已经验证”是两个不同状态。第 1–57 轮的设计选择已经冻结，但所有依赖真实 Lore/Host/Server 行为的能力仍必须由 Phase -1 验证。
