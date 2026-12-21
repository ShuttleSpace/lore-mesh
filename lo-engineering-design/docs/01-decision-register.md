# 01 — 第 1–57 轮决策登记簿（主题化合并）

> 第 1–57 轮用户均已确认。为避免把每个选择题重复抄成数百行，本文件按工程主题记录最终约束。与 V2.1 冲突时，本登记簿优先。

## A. 产品与核心架构

1. 产品名和唯一 CLI 命令为 `lo`；产品正式面为 CLI、Core、SDK，不交付 GUI，可选轻量 TUI。
2. Rust Core + 稳定 C ABI；C ABI 使用 opaque handle、固定宽度类型、显式长度/所有权、版本查询、catch-unwind 和生命周期规则。
3. Core 采用 Host 注入 Executor、Storage、Network、Credential、Lock、Clock、Task Scheduler 等能力；默认不强制全局 Tokio Runtime。
4. 公共 API 统一语义，平台适配可以优化性能和系统集成，但不得改变领域语义。
5. Core/Domain 不依赖 Lore 私有类型、平台 API 或 UI。Lore 类型转换仅在独立 `lo-lore-adapter`。
6. Lore 默认负责 VCS 内容、Revision、Fragment、Branch CAS 和原生存储；`.lo` 仅管理 Lo 控制状态、Session、Tracking Ref、配置、决策和索引。
7. SQLite 是 Lo 本地控制状态的权威存储；索引可重建；Markdown/JSON 仅供导出和诊断。
8. Eco 是默认资源档位；按仓库规模、设备能力、网络和任务动态调节，Balanced/Performance 显式可选。

## B. 领域模型、身份和一致性

1. 建立独立 Lo Domain Model；强类型 ID 至少区分 Org、Team、User、ServiceAccount、Device、Repo、Replica、Instance、Branch、Revision、Link、Session、Operation、Bundle、Plugin、Task。
2. Repository、Replica、Instance、Device 身份分离；Clone/Restore/Move/Fork 是显式操作，不能以路径或名称替代身份。
3. Branch ID 是身份；Rename 保留 ID，Copy 创建新 ID，Delete 形成 Tombstone，重建同名分支必须使用新 ID / Generation。
4. 使用显式状态机、合法转换、前置条件和终态；不允许模块自由更新状态字段。
5. Use Case Command/Query 分离；避免 V0.1 引入完整 CQRS/Event Sourcing。
6. 领域事务边界明确；跨 Lore、SQLite、网络的操作采用 Intent + stable Operation ID + 幂等 + Reconcile，不假设跨存储全局原子事务。
7. 结构化错误统一包含错误码、类别、可重试性、恢复建议、关联 OperationId 和可选底层来源。
8. Domain Event、进度事件、审计事件分离；重要状态持久化，字节进度合并/节流。
9. Domain Conformance Suite 验证状态转换、不变量、幂等性和 Adapter 一致性。
10. 本地追加式 Ref Change Journal 记录重要引用变更；不提供绕过 Lore 的 reflog 数据写入。

## C. 本地工作区、Stage 与冲突

1. Watcher 只优化；持久化扫描索引可重建，正确性由 Lore 和实际内容决定，并提供全量 `--scan`。
2. `add` 是熟悉的命令入口，`stage` 表达 Lore 原生 Stage 语义；不维护 Git Index 式影子对象数据库。
3. Commit 必须检测文件读取期间变化；无法保证同一提交快照一致性时中止。
4. Commit 完成后仅清除本次成功且版本匹配的 Stage 项，不能清掉并发新增/修改。
5. Stash / Worktree 是基础工作流，须尊重多 Instance 隔离；Stash Apply 冲突时保留原 Stash。
6. `lo lock` 是协作提示，不是强制互斥；远端强制 Lease Lock 不属于已承诺 V0.1 功能。
7. Asset Group 使用显式父子/依赖关系、DAG 与静态重叠检查；不隐式继承。候选推断只建议，不自动加入规则。
8. Conflict Resolution Session 持久化 Base/Local/Remote、候选、决策、规则 Hash、Validator 版本/配置、审批和发布结果；会话版本用于并发控制。
9. 二进制冲突默认完整 Base/Ours/Theirs 文件版本选择；混合选择需要可信 Validator 成功和显式批准。
10. Resolver/插件只产出候选，Host 负责验证、Stage、Merge 和 CAS；插件不得直接写 Lore Store。

## D. 同步与 Remote

1. 同步为当前 `lo` 进程按需执行；不引入 `lo-meshd`、常驻 Mesh Listener、DHT、自动 Peer Discovery 或服务端后台 P2P 调度。
2. Lo Server 是统一远端托管服务入口；内部管理/代理 Lore 后端；V0.1 单节点，不做 HA。
3. 每个 Branch 有一个默认 `integration_remote`；多 Remote 的 `sync --all` 中各 Remote 独立成败，默认不做 Remote-to-Remote Bridge。
4. 先生成 Sync Plan，绑定本地/远端 Ref 版本、能力、策略和依赖快照；执行前重新验证。
5. 先传输缺失内容，再完整性验证与 Link Closure，最后通过 Lore CAS 更新 Ref。
6. 本地继续修改不混入已生成的 Revision 快照；进入下一次同步。
7. 双方分歧时保留所有 Head；不采用 LWW、不静默覆盖、不自动做未经批准的 Merge。
8. Fragment 级进度检查点可恢复；子 Fragment checkpoint 仅在 Lore 有稳定、可验证 offset API 时使用；区分已发送与远端确认。
9. Operation ID 幂等：相同 ID + 相同请求 Hash 返回/恢复原操作；同 ID 不同 Hash 拒绝。
10. Cancel 为合作式取消；发布中结果未知时先查询最终 Ref，不得宣称已取消或重复发布。
11. 重要事件有单调序列号和游标；事件重放不得重放副作用。
12. 同步结果按 Remote/Branch/Revision/Link/Operation 单元返回，允许 PARTIAL_SUCCESS，并显示验证状态。

## E. Bundle、Git 互通与存储维护

1. Bundle 是独立版本化容器：Header、Canonical CBOR Manifest、Frame、Index、Footer；JSON 仅用于展示/诊断。
2. Frame 按需 Zstandard 或不压缩；内容 Hash 基于原始内容；Reader 支持顺序读取和索引读取，扫描可恢复。
3. V1 支持分卷、流式、资源预算与断点续传；V1 不要求增量 Bundle。
4. Bundle 签名与可选加密独立；每个 Bundle 使用随机 Data Key，可由密码或接收方公钥封装；不宣称 E2EE。
5. 导出固定 Repo/Branch/Revision/Link 闭包快照；导入先 Inspect/Verify/Plan，验证通过后通过 Lore API 注册数据和发布引用。
6. Lore 不支持 Clone API 时，V0.1 仅支持导入到已有 Replica；Clone 延后，不得操作私有 Store。
7. Git 互通只做单向 Import/Export，不做双向桥接；全历史可达性、Ref 映射和 provenance 必须显式记录；Lossy 转换需显式开关。
8. `verify` V0.1 只读；Repair 仅通过 Lore 正式 API；GC 只由 Lore 负责；`lo gc --dry-run` 可用于建议与审查。
9. 本地缓存清理与 Lore GC 分离；Repo Archive/Delete/Purge 有独立生命周期、预览、审批和审计。

## F. Server、协议和控制面

1. Server 分 Control Plane 与 Data Plane；Control Plane REST/JSON + HTTPS + OpenAPI。
2. Data Plane 优先 HTTP/2 + gRPC streaming；Browser 使用 HTTPS Fetch Streaming；QUIC 只有通过性能、安全和可部署性验证后才可启用。
3. Data Frame 是版本化传输协议，包含 Operation/Session/Frame ID、Sequence、Frame Type、Length、Hash、Compression、Binary Payload、Ack State；不暴露 Lore 私有序列化。
4. Gateway 对每次传输颁发短时、限范围 Transfer Capability，绑定 Subject、Repo/Object Scope、方向、大小、TTL、Operation ID。
5. 流控采用有界 Credit/Window 和 Backpressure；禁止无界缓冲。
6. 事件使用 SSE + 持久化 Sequence/Cursor、Last-Event-ID，必要时 Polling fallback。
7. 反向代理必须保留 HTTP/2、SSE/streaming、正确的 timeout / no-buffering / trusted proxy headers；安全校验 Host/Origin，防 SSRF/CSRF。
8. API、Protobuf、Frame、SSE Event Schema 分别版本化；自动生成 DTO/Client/常量/基础绑定，语言友好包装手写。
9. Server 资源层级覆盖 Org/Team/User/ServiceAccount/Device/Repo/Replica/Branch/Revision/Link/Session/Operation；Lo Catalog 只保存控制面身份和目录，Lore 保持 VCS 数据权威。
10. Catalog API 使用稳定 Resource ID、分页 Cursor、ETag/If-Match、幂等 Operation ID + Request Hash、长操作资源和配额/背压。

## G. 身份、安全与插件

1. IdP 可插拔；身份映射使用稳定 Issuer + Subject，不以 Email 为主键。支持 CLI/Device Auth。
2. Access Token 短期有效，Refresh Token 轮换并检测重放；Service Account 独立于人类身份。
3. Device 采用本地密钥对，用户授权配对；可选组织审批；支持撤销和设备生命周期。
4. 敏感发布操作和 Ref CAS 前重新检查撤销状态；撤销后禁止发布，但不擅自删除不可变 Fragment。
5. BYOD 设备撤销默认不承诺远程擦除；托管设备可擦本地缓存/数据密钥，但离线擦除不能保证。
6. Key Domain 分离：Device Auth、User Signing、Org Trust Root、Repo Data、Bundle Signing；密钥轮换、恢复和撤销有独立审计。
7. 本地设备事件链追加签名，服务端另有独立确认审计账本；客户端日志不等同服务端事实。
8. 关键管理操作审计失败时阻止操作或要求显式签名本地审计；非关键事件可 Best Effort。
9. 插件能力以 WIT / Component Model 为规范 ABI；第三方 WASM Sandbox、Native 外部进程 + OS Sandbox、平台 Native Adapter；内置 Rust 插件直连 Core。
10. Capability 拆分为 FormatDetector、AssetInspector、DiffProvider、AssetGroupValidator、MergeResolver、WorkspaceAction。默认只读、无网络、无写入。
11. V0.1 仅启用内置插件；Manifest/权限/ABI/Conformance 形成稳定基础，但不自动下载、安装或执行第三方代码。
12. Plugin Lock 精确记录版本、Hash、ABI、签名者；Repo 只能声明依赖，不能驱动安装和执行。
13. 信任分 Built-in / Verified / User Trusted / Untrusted；Untrusted 沙箱运行，不能授权 Merge。

## H. SDK、Agent 与交付体系

1. 官方 SDK：Rust、C、Swift、Kotlin、ArkTS、TypeScript；Flutter/RN 只给集成指南、示例和 Conformance，不提供官方 SDK。
2. SDK 以 Use Case API 为主、Domain API 为辅、Extension API 独立；不暴露 Lore 私有类型。
3. 长任务统一返回 Task Handle，支持进度、取消、查询、恢复；显式 LoContext 注入 Host、配置、凭据和资源预算。
4. Value / Handle / Resource 所有权和释放规则明确；批量 API 支持预检、部分失败、取消和幂等。
5. Capability Query 覆盖版本、平台、Host、Repo、Server 层级；SDK 独立版本发布与兼容范围协商。
6. CLI 有统一顶层高频命令和分组管理子命令；`--json` / `--jsonl`、稳定退出码、`--non-interactive`、Dry Run 和 Operation ID。
7. 工程是单 Monorepo、严格 Cargo Workspace DAG、集中 Contract Source、Trunk-Based Development、分层 CI。
8. Agent Harness 是 Rust Core + CLI、SQLite 权威任务状态、Snapshot + Append-only Event Log、Executor Adapter、JSON-RPC 2.0 + JSONL Event Stream、At-least-once + Event ID 去重、Process Supervision + Execution Lease、Approval Gate。
9. 外部 Loop Orchestrator 安排工作；Agent 执行。最小任务单位是独立可验证 Work Package；阶段以 DAG、优先级、风险和资源预算调度。
10. Agent 安全采用 OS Sandbox 优先、显式 Trust Level、数据/指令分离、Credential Broker、Command Policy、Egress Policy、隔离变更 + 独立验证和 Kill Switch 状态机。
11. 可观测性关联 Project/Task/Agent/Work Package/Commit，包含结构化日志、指标、追踪和事件；Replay 不自动重执行副作用。

## I. 轮次范围定位

- R1–R35：产品边界、Lore 集成、数据与安全基础、CLI/Bundle/平台/扩展治理等已定方向。
- R36–R44：Server 协议、Monorepo、Agent 工程执行与安全、可观测性等工程化决策。
- R45–R46：Phase DAG、Phase -1 Lore 技术验证和 Go/No-Go。
- R47–R50：工程初始化、领域模型、SDK API、Host 生命周期。
- R51–R55：CLI、Sync、Bundle、本地工作区和冲突流程。
- R56–R57：权限/分支保护、Server 部署/备份/灾难恢复。

所有 57 轮已确认；工程包现在进入实施与证据验证，不再开启新一轮决策题。
