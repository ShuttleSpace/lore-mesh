# `lo` — 基于 Lore 的全平台版本管理工具与按需分布式复制规范

> 工程规范 / 架构基线 / 实施计划（V2.1，中文主文档）  
> 更新日期：2026-12-19  
> 基础：用户提供的 `LORE_MESH_SPEC.md`，结合 Git 工作流审查、iOS / Android / HarmonyOS / WASM 平台目标及二进制冲突方案更新。  
> 核心约束：不修改 Epic Games Lore 上游源码，不改变 Lore 既有存储格式、Fragment 格式与 Revision 格式。  
> 产品目标：以 Lore 为底层版本管理引擎，提供 Git-like、全平台、API-first 的 `lo`。

---

## 0. 文档说明与架构决策

本文档是 `lo` 项目的唯一规范基线。它定义的不是一个独立 Mesh 产品，而是一个基于 Epic Games Lore 的全平台版本管理工具。用户只接触 `lo` 命令、原生 SDK 或 Web SDK；Lore 与复制引擎作为内部实现。

- 对外统一产品名与命令名为 **`lo`**。
- `lo` 覆盖本地版本管理、远端管理、按需同步、二进制资产冲突处理、服务端管理和跨平台 SDK。
- Lore 是底层 VCS / 内容存储引擎；`lo` 通过 Adapter 调用 Lore，不复制或 Fork Lore 核心实现。
- Lore Mesh 保留为“多 Remote 复制与同步”的内部概念。**不部署独立 Mesh Server、Sidecar 或常驻 Mesh 同步代理**；同步协调始终由发起操作的 `lo` 当前进程执行。
- 远程托管仓库统一使用 **Lo Server** 作为唯一公开服务入口。Lo Server 是仓库托管服务与统一 API Gateway / Facade：对外提供 `lo` 版本化远端 API，对内管理或代理 Lore 原生 Repository / Revision / Storage 能力。
- Lo Server 可在托管仓库的机器上长期运行，这是远程仓库在线可访问的必要条件；它不是常驻 Mesh 同步引擎，不会主动扫描 Peer、定时复制或协调其他 Remote。客户端执行 `lo sync` 时按需连接 Lo Server，完成后客户端同步进程退出。
- Lore 原生 `loreserver` 降为 Lo Server 的内部后端实现。普通用户不需要单独安装、启动或配置它；仅在高级诊断、兼容旧部署和开发调试时暴露受控入口。
- V2.1 默认 Remote 指向 Lo Server。现有纯 Lore Server 可通过显式 `lore-native` 兼容模式接入，但属于高级/迁移用途，不作为普通用户的默认操作路径。
- 如果远端没有可访问的 Lo Server / 兼容 Lore Endpoint，则网络 Fetch / Push / Pull / Sync 不可执行；本地版本管理仍可离线使用，设备之间可通过完整 Repo Bundle 交换历史和内容。
- Desktop CLI、iOS、Android、HarmonyOS 和 Browser WASM 共用领域模型与用例 API；各平台使用各自 Host Adapter 与交付形态。

### 0.1 本次更新的关键决策

| # | 决策 | V2.1 结论 |
|---|---|---|
| D1 | 产品入口 | `lo` 是唯一公开 CLI；所有 UI / SDK 调用统一 `lo-api`；Mesh 不作为独立产品或命令 |
| D2 | Remote 模型 | 显式 Peer Endpoint + 仓库级 Remote；Peer 是连接配置/信任别名，不要求远端运行 Mesh 代理 |
| D3 | 同步方式 | 按需、前台、一次性执行；不部署长期运行的 Mesh 同步代理、Sidecar 或 `lo-meshd` |
| D4 | 远端服务入口 | `lo server` 是唯一公开远端服务入口；统一 Lo API Gateway / Facade 对内管理或代理 Lore Server |
| D5 | Lore 后端兼容 | Lore Server 作为 Lo Server 的内部后端；直连旧 Lore Server 仅通过显式 `--backend lore-native` 高级兼容模式 |
| D6 | 信任引导 | Lo Server 对外统一使用 TLS / 认证；公网 CA 正常校验；自签证书显式确认 SHA-256 指纹；不另造 Mesh 专属 CA |
| D7 | 凭据 | OS 安全凭据库优先；浏览器采用受 Origin 隔离的会话凭据能力；配置仅保存引用 |
| D8 | 配置与状态 | `.lo/config.toml` 提交共享逻辑配置；`.lo/state.sqlite`、锁、缓存不提交；各平台路径由 Host Adapter 决定 |
| D9 | 分支身份 | 以 Lore Branch ID 为准；同名不同 Branch ID 不自动关联；跨分支集成需显式映射 |
| D10 | `pull` 语义 | `pull = fetch + 保守集成`；默认只 Fast-forward；生成 Merge Revision 必须显式允许或执行 `lo integrate` |
| D11 | 裸命令 | 仓库内 `lo` 可按配置执行安全 `sync --all`；仓库外显示帮助 |
| D12 | 多 Remote | 每个本地分支指定唯一 `integration_remote`；其他 Remote 只更新 Tracking Ref，不自动改写当前工作分支 |
| D13 | 冲突 | 文本使用 Lore 三方合并；二进制按完整文件版本选择；跨文件相关资产默认按 Asset Group 原子选择并验证 |
| D14 | 二进制 Diff | Diff 与 Merge 分离；优先格式感知预览，未知格式退化为元数据 / Hash / 有限字节视图；Fragment 差异不能直接当作语义合并 |
| D15 | 文件锁 | Lore 当前文件锁属于协作提示，不视为强制互斥；正确性由分支策略、CAS、冲突检测和资产组验证保证 |
| D16 | 仓库并发 | 按 Lore Instance / 工作树 / 分支同步会话粒度加锁；不得用单一仓库全局锁阻塞独立 Instance |
| D17 | 重试 | 一次性命令默认有限退避；已确认 Fragment / Session 进度持久化，重跑可恢复；无限等待必须显式指定 |
| D18 | 后台同步 | 无内置常驻 Mesh daemon；用户可由系统调度器定时调用 `lo sync`；移动端遵守 OS 后台任务配额 |
| D19 | 服务监听 | 只有托管仓库的 Lo Server 需要监听；默认 loopback；对外监听必须显式配置；Lore 后端默认只绑定内部通道；不开放 Mesh 专属端口 |
| D20 | 协议 | 不新增独立 Mesh Control gRPC / Peer Listener；Lo Server 提供统一远端 Repository API；复制协调由本地 `lo` 进程执行 |
| D21 | 版本迁移 | 配置、SQLite Schema、FFI ABI、Web SDK 与 Lore Adapter 各自版本化；迁移只向前，迁移前备份 |
| D22 | 状态保留 | 孤儿 Fragment 交给 Lore GC；本地 Session/Event 有保留期；冲突决策与资产来源记录至少保留到 Merge 完成 |
| D23 | 性能 | No-op Sync 不扫描工作树；只传缺失 Fragment；流式 I/O；移动端与 WASM 设置内存和传输预算 |
| D24 | CLI 输出 | 人读默认输出；支持 `--json` / `--jsonl`；进度走 stderr；非 TTY 禁止交互阻塞；退出码稳定 |
| D25 | Lore API 集成 | API-first；优先 Lore Library / C API；CLI 子进程只作为过渡回退，不作为跨平台核心接口 |
| D26 | iOS | 静态链接为默认交付，XCFramework 包含静态库切片并由 App 链接；最终 App 仍须按 Apple 规则签名。静态库不是绕过签名或侧载限制的手段 |
| D27 | Android | Rust 核心静态链接进 JNI Native `.so`，通过 AAR 提供 Kotlin API；Native 库随 App 打包签名 |
| D28 | HarmonyOS | 支持 HarmonyOS / OpenHarmony；Rust 使用 `*-unknown-linux-ohos` 目标，优先构建静态库，再链接进 Node-API NAPI `.so`，向 ArkTS 提供 SDK |
| D29 | Browser | `wasm32-unknown-unknown` + JS/TS SDK；OPFS 存 Repository 内容，IndexedDB 存元数据；不提供原生 Server、任意路径访问或常驻后台能力 |
| D30 | 平台能力 | “全平台”指共同 VCS 语义与 API，不表示所有平台均提供相同 Server、后台、文件系统或网络能力；能力必须显式查询与降级 |
| D31 | 统一远端服务 | 普通用户只使用 `lo server init/start/stop/status/logs`；该服务对外提供统一 Lo API，对内管理/代理 Lore Server；不单独暴露 Mesh Server 与 Lore Server 两套服务 |
| D32 | 即时同步与托管服务区分 | `lo fetch/push/pull/sync` 在客户端按需执行；托管 Remote 的 Lo Server 必须在线。Lo Server 可常驻，但不运行自动 Mesh 同步调度或 Peer-to-Peer 后台复制 |
| D33 | 旧 Lore Server 兼容 | 默认 Remote 使用 Lo Server Endpoint；已有 Lore Server 通过 `--backend lore-native` / `lo debug backend lore-server` 进入高级兼容和诊断路径 |
| D34 | 离线仓库交换 | V1 支持 `lo bundle create/inspect/verify/import/clone`；Bundle 携带完整 Revision Closure、所需 Fragment、Ref 清单与 Link 依赖；导入先验证完整性，再通过 Lore API 注册内容和更新引用 |
| D35 | 离线优先原则 | 本地 VCS 操作不依赖 Remote；远端不可达时显示 `UNKNOWN` 与最后已知状态，不回滚本地提交；多 Remote 独立失败；Bundle 提供无网络设备间迁移 |

### 0.2 实现承诺分级

- **必须支持（Core）**：平台无关的数据模型、状态机、文本/二进制冲突语义、Branch / Revision 操作、Remote 同步用例。
- **平台适配（Host）**：文件系统、凭据、网络、锁、后台调度、工作区权限和持久化路径。
- **按平台提供（Capability）**：桌面 CLI / Lo Server 管理、移动端原生 SDK、HarmonyOS ArkTS SDK、浏览器 WASM SDK。
- **暂不承诺（Future）**：浏览器作为监听型 Server、移动端常驻 Mesh 服务、任意二进制格式自动合并、未经用户授权访问任意本地目录。

### 0.3 本次更新摘要

1. Mesh 同步协调由 `lo` 当前进程按需执行；不需要常驻 Mesh 同步引擎、Mesh Listener、独立 Mesh mTLS、Mesh Control gRPC 或 `lo-meshd`。
2. 引入唯一公开的 Lo Server 远端服务入口：它统一呈现仓库 API，并在内部管理/代理 Lore Server。普通用户只操作 `lo server`，不直接操作 `loreserver`。
3. 远程 Fetch / Push / Pull / Sync 要求目标 Lo Server 在线；离线工作通过本地 Lore 操作和 Repo Bundle 保证。
4. 平台目标包括 Windows、macOS、Linux、iOS、Android、HarmonyOS / OpenHarmony、Browser WASM。
5. 新增 `lo-domain` / `lo-api` / `lo-host-*` / `lo-ffi` / `lo-wasm` 架构和平台交付规范。
6. 新增二进制冲突模型、格式感知 Diff、完整文件版本选择、Asset Group 原子解决和 Validator。
7. 补充 Git-like 命令覆盖矩阵，并明确 Lore Stage 与 Git Index 的语义差异。
8. 将全仓库粗锁改为 Instance / Session / Branch 细粒度协调。
9. 新增完整 Repo Bundle 离线交换、完整性校验、Link 依赖闭包、Replica 导入与部分发布恢复流程。

## 1. 背景、Lore 基础与产品边界

### 1.1 产品定位

`lo` 是基于 Lore 的全平台版本管理工具，目标体验接近 Git，但底层保留 Lore 的内容寻址、Fragment 级去重、Lazy Hydration、Partition 安全边界和 Revision DAG。

- 本地版本管理：`init`、`clone`、`add`、`commit`、`status`、`diff`、`log`、`branch`、`switch`、`merge`、`rebase`、`cherry-pick`、`revert`、`tag`、`stash`、`worktree`、`restore`、`reflog`。
- 远端协作：`remote`、`fetch`、`push`、`pull`、`sync`、`integrate`。
- 二进制资产：格式感知 Diff、完整版本选择、Asset Group 原子解决、验证器和文件锁提示。
- 平台形态：桌面 CLI、iOS 静态库 SDK、Android AAR、HarmonyOS ArkTS / NAPI SDK、浏览器 WASM / JS SDK。

所有前端调用同一 `lo-api` 领域用例。命令名可以借鉴 Git，但不要求 Git 对象格式、Git Wire Protocol 或 Git Index 语义兼容。

### 1.2 Lore 已具备的基础

以所固定的 Lore 上游 commit 为准，当前公开设计和源码已提供：

- BLAKE3 内容寻址、Immutable Store / Mutable Store 分离、Fragment 分块与去重。
- Revision Merkle DAG；普通 Revision 与双父 Merge Revision。
- Branch ID 与 Branch Name 分离。
- Stage、Commit、Branch、Merge、Rebase、Cherry-pick、Diff、History、Sync、Links 等 C Header API。
- 文件系统工作树 API，以及 Storage / Revision Tree / Revision Graph 等 API 面。
- Sparse / Lazy Hydration、Shared Store 与多个独立 Instance。
- Lore Push / Sync 中的缺失 Fragment 查询、内容传输、验证与 CAS 发布。
- 文本文件的三方合并；二进制文件冲突通过显式选择版本解决。

Lore 当前公开 FAQ 列出的预构建平台是 Windows、macOS ARM64、Linux x86-64 / ARM64。iOS、Android、HarmonyOS 和 Browser WASM 是 `lo` 项目的扩展目标，不应写成 Lore 上游已经正式支持的平台。

### 1.3 `lo` 需要补齐的能力

- 统一 CLI / SDK / FFI / WASM API 和平台 Host 抽象。
- Git-like 命令门面与工作流完整性。
- 多 Remote 配置、Tracking Ref、远端选择和按需复制编排。
- 不依赖常驻 Mesh 进程的多端同步与失败恢复。
- 文本与二进制冲突工作流，特别是相关二进制文件的成组一致性。
- 移动端、HarmonyOS、浏览器的文件系统、凭据、网络和后台能力适配。
- 统一的 Diff Provider / Merge Resolver 扩展接口。

### 1.4 必须尊重的 Lore 约束

**A. Partition 是安全边界。** 知道 Fragment Hash 不代表有权从其他 Partition 读取或注册它。必须通过 Lore 认可的 Get / Put / Copy / Push API 和目标端校验完成数据复制，不得绕过 Partition ACL 直接写存储。

**B. Revision Hash 不可改写。** 修改父 Revision、Repository ID、Tree 或 Metadata 引用都会改变 Hash。Replica 必须是同一 Lore Repository 的真实副本；不同 Repository ID 不能伪装成同一历史。独立仓库联邦与快照导入留待后续版本。

**C. Branch ID 才是身份。** Branch Name 只用于显示和规则匹配。同名不同 Branch ID 默认是不同分支。

**D. Lore Push / Sync 不只是传字节。** 它包含 Revision Closure、Fragment、Link 依赖、Branch 状态和 CAS。`lo` 必须调用 Lore 原生流程，不重写底层算法。

**E. Lore Stage 不等价于 Git Index。** Lore 的 Stage 记录“下一次提交要纳入哪些路径”的意图，文件内容通常在 Commit 时读取；Git Index 通常冻结 `git add` 时的内容快照。因此 `lo add` 可以采用 Git 风格命令名，但必须明确其 Lore 语义，不得承诺与 Git Index 完全相同的快照行为。若未来实现 Snapshot Staging，必须通过正式 Lore API / 扩展实现，不得维护绕开 Lore 的影子对象库。

**F. 二进制 Fragment 不是语义对象。** Lore 的 chunk / Fragment 用于存储、去重和传输。Fragment 边界不能直接代表模型、图片、音视频或资产包内部的可合并边界；不得把 Fragment 拼接/挑选当作默认二进制 Merge 算法。

**G. 多 Instance 不应被仓库级粗锁阻塞。** Lore 允许多个 Instance 共享内容存储，但拥有独立工作树、Branch 和 Stage State。`lo` 的锁应尊重 Instance 边界，并依赖 Lore CAS 保护共享 Branch 元数据。

## 2. 目标与非目标

### 2.1 Goals

1. 一套 VCS 领域模型与用例 API 覆盖桌面、iOS、Android、HarmonyOS 和 Browser WASM。
2. 桌面用户只安装一个 `lo` CLI；移动与 Web 用户通过对应 SDK 使用相同版本管理语义。
3. 本地 `status`、`diff`、`stage`、`commit`、`branch`、`merge` 等操作在可用本地存储上离线工作，不依赖网络往返。
4. 一个 `lo` 进程可连接多个 Lo Server / Remote，完成 fetch、push、pull、sync 和必要的 Remote-to-Remote 中继；旧 Lore Server 仅通过显式兼容模式接入。
5. Mesh 复制按需执行，不依赖常驻 Mesh Server、Sidecar、DHT 或广播发现。
6. 只传输目标端缺少的 Fragment；大文件以流式方式传输并可在进程退出后恢复。
7. 多节点并发提交时保留双方 Revision 历史，冲突显式展示，禁止静默覆盖。
8. 文本冲突提供三方合并；二进制冲突提供完整版本比较、格式感知预览、版本选择和资产组完整性验证。
9. 默认不 Force Push，不自动生成不可复现的 Merge Revision，不覆盖脏工作树。
10. `lo` 与 Lore 上游保持松耦合；Lore API 变化集中在 Adapter。

### 2.2 Non-goals（V1）

- Git Wire Protocol、Git Object Database、Git Packfile 或 Git Index 兼容。
- 全局强一致性、Raft / Paxos 共识或全局唯一主节点。
- 任意二进制文件自动字节级三方合并。
- 未经验证的跨文件混合选择；不保证自动推断所有资产依赖。
- 修改 Lore Fragment、Revision、Merkle Tree 序列化格式。
- 在 iOS / Android / HarmonyOS / Browser 上运行常驻 Mesh Server。
- 浏览器 WASM 直接访问任意本地路径、启动进程或原生监听 Socket。
- 移动端第一阶段不运行 Lo Server；移动端只提供本地客户端与主动同步。
- 自动转换不同 Repository ID 的全部历史并保持原始 Revision Hash。
- V1 实现所有 Git 命令、所有 Diff 格式或所有第三方资产编辑器插件。

## 3. 总体架构：API-first、按需同步、平台 Host Adapter

### 3.1 组件关系

```text
          Desktop CLI / Swift / Kotlin / ArkTS / JavaScript UI
                               │
                               ▼
                         lo-api（统一用例）
                               │
                  ┌────────────┴────────────┐
                  ▼                         ▼
             lo-domain                 lo-sync-engine
       Branch / Revision / Diff       Remote / DAG / Transfer
                  │                         │
                  └────────────┬────────────┘
                               ▼
                        lo-lore-adapter
                     Lore Library / C API
                               │
                 ┌─────────────┴──────────────┐
                 ▼                            ▼
           Lore Local Store             Lore Remote API
           本地工作树/实例                已存在的 Lore Server

      lo-host-native / ios / android / ohos / web
      文件、凭据、网络、锁、路径、异步任务、预览能力
```

- 领域层：纯版本管理语义，不依赖平台路径、系统进程或某一种网络运行时。
- 用例层：`lo-api` 协调 Stage / Commit / Merge / Diff / Remote Sync / Conflict Resolution。
- Lore Adapter：唯一直接耦合 Lore API 的层；转换 Lore 类型、错误、事件和能力。
- Host Adapter：注入文件系统、凭据、网络、锁、时间、任务调度和用户交互能力。
- 同步协调器：由调用 `lo sync` 的当前进程创建；执行结束后释放资源并退出。Session 和 Fragment 进度写入本地状态库，供下次命令继续。

### 3.2 统一 Lo Server：一个公开服务入口，Lore Server 作为内部后端

V2.1 将服务端用户体验统一为 **Lo Server**。这不代表重新实现 Lore 存储，也不意味着引入一个负责后台复制的 Mesh Daemon。Lo Server 只承担“远端仓库托管 + 统一 API 入口”的职责：

- 对客户端公开一个稳定的 Lo Endpoint / Repository API，统一认证、仓库发现、能力协商、远端引用访问和数据传输入口。
- 对内调用 Lore Library / C API；如果固定 Lore 版本暂不支持稳定嵌入，则由 Lo Server Runtime 监督启动 `loreserver` 子进程，并通过正式 Lore Protocol / API 访问它。
- Lo Server 是一个对外可部署的服务单元。底层 `loreserver` 可以是子进程，也可以在未来改成稳定 Library 集成；这个选择不改变用户命令、Endpoint 和数据格式。
- Lo Server 不运行 Peer 定时发现、不主动同步多个 Remote、不维护跨节点共识、不充当 Mesh 调度中心。所有 Fetch / Push / Pull / Sync 的复制决策由发起端 `lo` 进程完成。
- 不提供独立的 `lo mesh server` 命令，也不要求客户端安装 Mesh Listener / Sidecar / `lo-meshd`。

```text
Remote Client（桌面 / iOS / Android / HarmonyOS / Browser）
        │
        │ lo:// 或 HTTPS Endpoint（统一对外入口）
        ▼
┌────────────────────────────────────────────┐
│ Lo Server Runtime                           │
│                                            │
│  Unified Lo API / Gateway / Auth            │
│       │                                    │
│       ├── Repository / Branch API           │
│       ├── Fetch / Push / Bundle API          │
│       └── Capability / Access Control       │
│       │                                    │
│  Lore Adapter                               │
│       │                                    │
│  Lore Server Backend（受监督或嵌入）         │
└────────────────────────────────────────────┘
        │
        ▼
 Lore Immutable / Mutable Store
```

| 场景 | 需要什么在线 | 说明 |
|---|---|---|
| 本地 VCS：`add/commit/diff/log/branch/merge` | 不需要 | 只访问本地 Lore Repository / Instance |
| 访问托管在远端的仓库 | 远端 Lo Server | Lo Server 必须在线并可达；只需要一个统一 Endpoint |
| 普通客户端同步 | 发起端 `lo` + 目标 Lo Server | `lo` 是一次性进程；Lo Server 是远端仓库服务 |
| Remote A → Remote B | A、B 两端 Lo Server + 发起端 `lo` | 客户端作为临时有界流 Bridge；服务端不互相主动同步 |
| 移动端 / Browser 同步 | 远端 Lo Server | 客户端在前台或系统允许的任务中主动连接；不充当 Server |
| 完全离线设备交换 | 不需要 Server | 使用 `lo bundle create/import` 搬运完整仓库历史与内容 |
| 已有纯 Lore Server | Lore Server | 仅通过显式 `lore-native` 兼容模式接入；推荐迁移到 Lo Server 统一入口 |

**用户操作只保留一套：**

```bash
# 仓库托管机器：一次初始化并启动 Lo Server
lo server init --data-dir /srv/lo
lo server start --listen 0.0.0.0:7443
lo server status
lo repo create my-project

# 普通客户端：克隆或添加统一 Lo Server Endpoint
lo clone https://vcs.example.com/my-project
# 或在已有仓库中
lo remote add origin https://vcs.example.com/my-project
lo sync
```

Lo Server 默认安全监听策略仍应避免未经配置暴露公网。`lo server init` 默认建立本机可用配置；要让其他设备访问，用户必须显式配置对外地址、TLS 证书、身份认证、仓库 ACL 和防火墙。具体是否使用单一外部端口、内部是否保留 Lore gRPC / QUIC 端口，由 Gateway 实现和部署模式决定；对客户端只公开一个逻辑 Endpoint。

### 3.2.1 现有 Lore Server 的定位

- `loreserver` 不再是普通用户需要理解的一级命令或单独安装步骤。
- 默认安装包由 `lo` 提供兼容版本的 Lore Server 后端，`lo server start` 统一启动 Lo Server Runtime，并监督后端生命周期。
- 如果 Lore Library / Server API 稳定支持嵌入运行，优先在 Lo Server Runtime 内集成；否则先将 `loreserver` 作为私有子进程。不得复制 Lore Server 的存储实现。
- 普通用户不接触后端端口、后端配置目录和后端进程名；`lo server status/logs/doctor` 展示统一视图。
- 高级诊断入口：`lo debug backend lore-server status|config|logs`。该入口用于排查底层 Lore Server，不作为日常部署指引。
- 已部署的纯 Lore Server 可以由 `lo remote add ... --backend lore-native` 显式连接。`lo doctor` 应标记为 Legacy Lore Endpoint，并提示 Lo Server 的统一 API 能力差异；不得自动把未知 Lore Endpoint 当作 Lo Server。

### 3.3 即时同步执行模型

```text
用户执行 lo sync --all
          │
          ▼
读取 .lo/config.toml 与本地状态
          │
          ▼
并发连接各 Lo Server Remote（旧 Lore Endpoint 仅兼容模式）
          │
          ▼
读取 Branch / Revision 状态并计算 DAG 差异
          │
          ▼
生成 Transfer Plan（缺失 Fragment + Link 依赖）
          │
          ▼
流式传输并校验目标端内容
          │
          ▼
Lore 原生 CAS 发布 / 更新 Tracking Ref
          │
          ▼
按策略做 Fast-forward 或保留 Divergence
          │
          ▼
持久化结果、输出摘要、退出
```

网络中断、用户取消或 App 被系统终止时，当前 Session 保留已确认进度。再次运行 `lo sync --continue` 或普通 `lo sync` 时重新 Query 目标端状态，跳过已经存在的 Fragment，不盲目重放旧 CAS。

### 3.4 与 Lore 的集成边界

只允许通过 Lore 公开 Repository / Branch / Revision / Storage API、Lore C Header 定义的 C API、Lore 原生 QUIC / gRPC Storage Protocol；兼容回退时调用固定版本 Lore CLI，且不得写私有 Store。Lo Server 的 Gateway / Facade 也必须通过这些正式 API 代理和管理 Lore 后端。

禁止直接解析或修改 `.lore` 私有文件、拼装 Mutable Store 内部 Key、直接改 Branch Latest 绕过 CAS、把源 Partition Hash 当作目标端已注册 Fragment、复制 Lore 核心实现，或要求客户端运行 `lo-meshd`。Lo Server 可作为仓库托管服务长期运行，但不执行后台 Mesh 复制调度。

## 4. 身份、Remote 信任与凭据

### 4.1 Peer 是 Endpoint 配置，不是必须在线的 Mesh Node

V2.1 不要求每台设备都拥有 Mesh Node Identity，也不要求客户端启动 Mesh Agent。`Peer` 是当前用户配置的远端 Lo Server Endpoint 别名。默认 Endpoint 指向 Lo Server 统一 API；仅高级兼容配置可指向纯 Lore Server：

```rust
pub struct PeerEndpoint {
    pub peer_id: Uuid,
    pub name: String,
    pub endpoint: Url,
    pub tls_policy: TlsPolicy,
    pub fingerprint_sha256: Option<String>,
    pub credential_ref: Option<String>,
}
```

Peer ID 是本地配置标识，不代表 Lore Server 内部 Node ID。默认 Endpoint 指向 Lo Server 的统一 API；Lo Server 内部再映射到 Lore Repository / Storage API。同一 Peer 可被多个仓库 Remote 引用；不需要节点广播、Node Advertisement、Peer Subscribe 或独立 Mesh 握手。使用 `lore-native` 兼容后端时，Endpoint 才直接指向 Lore Server 的 API / Storage 地址。

### 4.2 TLS 与服务端身份验证

- 默认由 Lo Server 统一负责 TLS 终止、服务身份验证与客户端认证；后端 Lore Server 默认只在本机回环地址或受保护的内部通道监听。
- 对于 `lore-native` 兼容 Remote，才直接使用 Lore Server 自身的 TLS / 认证方式。
- 使用受信任 CA 的证书时执行标准证书链和主机名校验。
- 使用自签证书或私有 CA 时，首次配置必须显式提供 SHA-256 指纹或 CA 信任根；不默认 TOFU。
- 指纹变化默认拒绝连接，并提示用户通过 `lo peer trust` 显式更新。
- `lo server init` 为 Lo Server 对外 Endpoint 生成/导入服务证书；默认不生成独立 Mesh CA。
- Lo Server 到 Lore 后端的内部连接应优先使用 loopback / Unix Domain Socket / 进程内 API；若跨主机部署后端，则使用受信任的 TLS / mTLS 内部链路。
- 不创建独立 Mesh Control Listener。Lo Server 的统一 API 是仓库服务入口，不是 Mesh Peer 后台协调协议。

### 4.3 凭据管理

- Desktop：macOS Keychain、Windows Credential Manager、Linux Secret Service 等平台凭据库。
- iOS：Keychain；Android：Keystore / 平台凭据 API；HarmonyOS：使用平台支持的安全凭据存储；Browser：优先短期会话凭据，避免把长期密码明文放入 IndexedDB。
- CI / Headless 可由环境变量或标准输入提供短期 Token，不写入项目配置，不写入日志。
- `.lo/config.toml` 只存凭据引用，不存 Token、私钥、刷新 Token 或本机绝对路径。

### 4.4 凭据与能力失败

无凭据库的平台必须显式报告能力差异，不得静默将长期凭据明文保存。浏览器存储可能被清理，移动端 App 可能被卸载；重要数据必须同步到远端或由用户执行备份。

## 5. 仓库、Ref、Remote 与策略模型

### 5.1 Repository Binding 与 Remote

- **Peer**（全局）：Endpoint、名称、TLS 指纹/信任策略、凭据引用。它只是连接配置，不需要远端 Mesh 节点进程。
- **Remote**（仓库级，`.lo/config.toml`）：引用一个 Peer，绑定 `replica_set_id`、`lore_repo_id`、传输方向、分支过滤、Branch 映射、同步策略和 `integration_remote`。
- 对用户提供 Git 风格简化命令：`lo remote add origin <url>`。如仓库 ID 无法可靠查询，再要求显式参数或交互选择。

```text
Remote {
  name: String,
  peer_id: Uuid,
  replica_set_id: Uuid,
  lore_repo_id: LoreRepositoryId,
  backend: LoServer | LoreNativeCompatibility,
  mode: Bidirectional | FetchOnly | PushOnly,
  branch_include: Vec<Glob>,
  branch_exclude: Vec<Glob>,
  branch_map: Map<LocalBranchId, RemoteBranchId>,
  integration_source: bool,
}
```

V1 只接受 `Replica`：远端与本地必须是同一 Lore Repository Identity 的副本。`federated` / `imported` 不允许伪装成 Replica；不同 Repository ID 的联邦与快照导入推迟。`replica_set_id` 是 `lo` 层逻辑复制集合 ID；`lore_repo_id` 是 Lore 真实仓库身份，必须通过查询或显式配置校验。

### 5.2 Branch Identity 与映射

```text
RemoteBranchRef {
  peer_id: Uuid,
  replica_set_id: Uuid,
  lore_branch_id: [u8; 16],
  branch_name: String,
  head_revision: Hash256,
  generation: u64,
  archived: bool,
  deleted: bool,
  observed_at: Timestamp,
}
```

- 主键 `(peer_id, replica_set_id, lore_branch_id)`，不能只用 Branch Name。
- 同名但不同 Branch ID 是不同分支；不自动合并。
- 本地与远端 Branch ID 不同但确实需要协作时，必须在 Remote 中显式映射或使用 `lo integrate`。
- Remote Tracking Ref 保存在 `.lo/state.sqlite`，不写入 Lore Mutable Store 的本地 Branch 空间。

### 5.3 引用类型

1. **Local Branch**：Lore 原生 Branch，用户实际提交的分支。
2. **Remote Tracking Ref**：`lo` 本地状态库中记录的远端 Branch Snapshot，不改变本地工作分支。
3. **Integration Target**：显式选择集成的远端来源；默认每个本地 Branch 只有一个 `integration_remote`。

### 5.4 策略

| 策略 | 含义 | 默认行为 |
|---|---|---|
| `single-writer` | 指定 Remote 是唯一写入来源 | 其他来源只跟踪 |
| `multi-writer-manual` | 多端可独立提交 | Diverged 时保留全部 Head，等待人工集成 |
| `tracking-only` | 只获取远端历史 | 不修改工作分支 |
| `mirror-source-wins` | 明确的一端权威镜像 | 必须二次确认，不作为默认 |
| `merge-coordinator` | 由指定工作站负责集成 | V1 只记录策略，不自动创建 Merge |

策略优先级：Branch ID 精确规则 > 分支名 Glob > Remote 默认 > 仓库默认。`integration_remote` 是唯一可以触发当前分支自动 FF 的 Remote。

### 5.5 多 Remote 与分支收敛

- `lo` 裸命令 / `lo sync --all` 并发访问多个 Remote；单个 Remote 失败不阻塞其他 Remote。
- 只有当前 Branch 明确配置的 `integration_remote` 可以在满足全部安全条件时 FF 当前分支。
- 其他 Remote 的新 Head 只更新 Tracking Ref，并报告 `REMOTE_AHEAD` / `DIVERGED`。
- 不使用 LWW 覆盖多写入者 Head；保留每个来源的候选 Revision，Merge 后再收敛。

### 5.6 删除与 Generation

如果远端 API 支持可靠 Branch 删除/归档状态，记录 Tombstone，不因远端删除自动删除本地 Branch。`generation` 是否可用以 Lore 上游 API 为准；若上游没有等价字段，`lo` 仅可记录本地 observation sequence，不得把它当作远端 CAS Token。

## 6. 按需同步流程与算法

### 6.1 基本操作

| 操作 | 行为 | 是否修改本地工作分支 |
|---|---|---|
| `fetch` | 获取指定 Remote 的 refs、Revision 历史与所需内容 | 否 |
| `push` | 将本地指定 Branch 发布到 Remote | 否 |
| `pull` | Fetch + 保守集成 | 仅满足安全条件时 FF |
| `sync` | Fetch、比较 DAG，并按策略执行允许的 Push / FF | 仅满足安全条件时 FF |
| `replicate` / `relay` | 当前 `lo` 进程从来源 Remote 读取并向目标 Remote 写入 | 否；不要求第三方运行服务 |
| `integrate` | 将 Tracking Ref 集成到本地 Branch | 是，调用 Lore Merge |
| `status` | 展示本地、各 Remote Head、领先/落后/分歧 | 否 |

### 6.2 连接和能力检查

不做独立 Mesh Peer RPC 握手。`lo` 先连接 Remote 的 Lo Server 统一 Endpoint，校验 TLS / 服务身份、客户端凭据、Lo API 版本和服务能力，再由 Lo Server 通过 Lore Adapter 调用后端 Lore API。必须检查 Repository ID、Partition / Branch 权限、Fragment Query / Get / Put / Copy / Push / Merge 能力及 Link 依赖可达性。若 Remote 是显式 `lore-native` 兼容模式，则由客户端 Adapter 直接连接 Lore Server。能力不足时返回 `LORE_CAPABILITY_UNAVAILABLE` / `LO_SERVER_CAPABILITY_UNAVAILABLE`，不得静默降级为直接写 Store。

### 6.3 Ref Negotiation

比较每个 Branch 的 Head：

- Hash 相同：`UP_TO_DATE`
- Remote Head 是 Local Head 祖先：`LOCAL_AHEAD`
- Local Head 是 Remote Head 祖先：`REMOTE_AHEAD`
- 双方互不为祖先：`DIVERGED`
- 无共同历史：`UNRELATED`
- 远端不存在 / 已删除：`NOT_FOUND` / `REMOTE_DELETED`

祖先关系调用 Lore Revision History / Branch Point 等正式 API，不能基于时间戳或 Revision 序号猜测。

### 6.4 Fetch

```text
1. 打开 Peer Endpoint；默认使用 Lo Server Client，`lore-native` 兼容模式才使用 Lore Client
2. 读取 Repo / Branch Refs
3. 比较本地 Tracking Ref 与 Remote Head
4. 计算缺失 Revision / Fragment Closure
5. 按 Lore API 查询目标端已有 Fragment
6. 只传输缺失 Fragment（流式传输）
7. 校验 Fragment Hash、Revision 引用和 Link Dependencies
8. 持久化 Remote Tracking Ref
9. 标记 Session 完成
```

### 6.5 Push

```text
1. 读取本地 Branch Head
2. 读取 Remote 当前 Head / CAS 前置条件
3. 检查本地历史是否包含 Remote 最新状态
4. 生成 Lore Push Plan
5. 查询目标端缺失 Fragment
6. 传输缺失内容并验证
7. 校验 Revision Closure 与 Link Dependencies
8. 调用 Lore 原生 Push / CAS 发布
9. 重新读取 Remote 实际 Head
10. 写入 Session / Tracking Ref 记录
```

### 6.6 Remote-to-Remote 复制（临时 Bridge）

从 A 到 B 复制时，当前 `lo` 进程同时建立 A 的只读连接与 B 的写入连接。数据通过本机内存中的有界流缓冲从 A 读取、向 B 写入；严禁一次性把大型文件或整个仓库读入内存。

- 调用端必须拥有 A 的读取权限和 B 的写入权限。
- 目标端必须通过 Lore Put / Push API 注册与校验 Fragment。
- 若 Lore 能提供授权的服务端 Copy，可复用；否则使用客户端流式桥接。
- 同步完成或进程退出后，不留下 Mesh 监听端口或后台服务。

### 6.7 同步决策

| DAG 状态 | `fetch` | `push` | `pull` / `sync` |
|---|---|---|---|
| `UP_TO_DATE` | 无操作 | 无操作 | 无操作 |
| `LOCAL_AHEAD` | 更新 Tracking Ref | 策略允许时 Push | 策略允许时 Push |
| `REMOTE_AHEAD` | 获取历史 | 不可直接覆盖 | 工作树干净且是 integration remote 时可 FF |
| `DIVERGED` | 保留远端 Head | 拒绝非 FF 覆盖 | 保留两端 Head，报告冲突 |
| `UNRELATED` | 拒绝普通复制 | 拒绝 | 提示仓库身份不一致 |
| `REMOTE_DELETED` | 写 Tombstone | 默认拒绝 | 不删除本地 Branch |

### 6.8 保守集成条件

只有以下条件全部满足才可自动 Fast-forward 当前工作分支：目标是当前 Checkout Branch；Remote 是该 Branch 的 `integration_remote`；Tracking Head 是 Local Head 的后代；Working Tree 干净且无会被覆盖的未跟踪文件；不处于 Detached HEAD / 冲突 / 另一 Instance 占用状态；对应 Instance / Branch Session 锁可用。否则只更新 Tracking Ref 并说明原因。生成 Merge Revision 必须显式执行 `lo integrate` 或 `lo pull --allow-merge`。

### 6.9 Link / Layer 依赖

- Revision 可引用 Link Repository；同步前枚举依赖 Repo / Revision。
- 按依赖顺序复制 Link Repo；缺少依赖或无权限时不发布引用。
- Layer 是本地覆盖配置，不应误同步成远端 Branch。
- Sparse / Lazy Hydration 状态不得被复制流程无意转换为完整物化；只有 Merge / Diff 需要内容时才按需 Hydrate。

### 6.10 一次性重试和恢复

- 默认有限指数退避 + jitter：初始 1 秒、倍率 2、最大间隔 30 秒、默认最多 5 次，之后返回可恢复错误。
- `--retry-until-success` 允许用户显式在当前前台进程等待，不创建后台服务。
- Ctrl-C / App 任务取消时，持久化已确认 Fragment、Session 阶段和最新远端 Head。
- 再次执行 `lo sync --continue` 或原命令时重新 Query 目标端；跳过已存在 Fragment，不盲目重放旧 Push Plan。
- 一次命令必须有清晰取消方式、超时与最终退出状态。


### 6.11 离线仓库交换：Repo Bundle

Repo Bundle 用于两台设备无法直接联网、现场网络隔离、移动设备迁移或远端服务暂时不可用时，离线交换 Lore 仓库历史与完整内容。它是 V1 必须支持的基础能力，不是单纯压缩工作目录。

**命令：**

```bash
# 从本地仓库导出所有可见分支及其可达历史
lo bundle create ./project.lobundle --all

# 只导出指定分支与历史；默认包含必要父 Revision
lo bundle create ./feature.lobundle --branch feature/login

# 检查包内容、来源 Repo、refs、依赖和大小
lo bundle inspect ./project.lobundle

# 验证文件结构、签名（如存在）、Fragment Hash、Revision Closure 与依赖
lo bundle verify ./project.lobundle

# 导入到已有的相同 Lore Repository Identity 副本
lo bundle import ./project.lobundle

# 在新设备上从 Bundle 创建一个新的本地 Replica（保持源 Repo ID）
lo bundle clone ./project.lobundle ./project

# 导入后查看跟踪引用，并显式集成到当前分支
lo refs --bundle
lo integrate bundle/<branch> --into main
```

**Bundle 内容模型：**

- `manifest`：Bundle 格式版本、Lore 格式/能力版本、来源 `lore_repo_id`、导出时间、导出者标识（若有）、包含的 Branch ID / Name / Head、Revision Closure 根、依赖列表、对象清单与大小。
- `revisions`：所选 Ref 可达的所有必要 Revision、Tree、Metadata 和其他 Lore 不可变对象。
- `fragments`：Revision Closure 所需的完整 Fragment Payload；按 Lore 原生 Hash / Fragment 身份去重。
- `dependencies`：Link Repository / Revision 的递归依赖清单；默认完整打包所有必需依赖，或明确引用目标端已存在且经验证的依赖。
- `refs`：源端 Branch ID、名称、Head 和状态快照；导入后写为 Bundle Tracking Refs，不直接覆盖当前工作分支。
- `integrity`：每个条目的长度、Hash、格式版本；可选来源签名与加密元数据。

**创建规则：**

1. 默认导出完整可达历史与所需 Fragment，不只导出当前工作树文件。
2. Lazy / Sparse Instance 若缺少必要 Fragment，创建完整 Bundle 必须失败并报告缺失对象；只有未来显式 `--metadata-only` 模式可输出不完整包，且不得作为可导入完整仓库的 Bundle。
3. Link 依赖默认递归纳入 Bundle；Bundle Manifest 为每个依赖仓库记录其独立 `lore_repo_id`、Revision 和 mount path。导入端逐个创建/复用同 ID Replica；若用户选择不打包依赖，必须声明依赖 Repo ID / Revision，并要求导入端事先拥有完全匹配且验证通过的依赖，否则拒绝发布引用。
4. 不修改 Lore Revision / Fragment 格式，不自行序列化或拼装 Lore 私有 Store；所有对象通过 Lore 正式 Export / Get / Put / Import API 或由 Adapter 调用正式 API 完成。
5. 导出采用流式 I/O 和有界内存；支持取消与临时文件清理。

**导入规则：**

1. 先将 Bundle 写入隔离临时区，验证容器路径、条目长度、Hash、签名（若要求）、Revision 引用闭包和 Link 依赖；防止路径穿越、重复条目、超大膨胀与资源耗尽。
2. 主仓库导入必须匹配源 `lore_repo_id`。`lo bundle clone` 可从空目标创建新的本地 Replica，但必须由 Lore 正式 API 创建并保留源 `lore_repo_id` / Branch ID；Phase -1 必须验证上游是否支持该初始化路径。若不支持，不能通过改写 Revision / Branch 私有数据伪造副本，必须将完整离线 Clone 标记为阻塞并提出上游 API 需求。不同 Repo ID 不得静默改写；独立仓库导入留待 Federation / Snapshot Import 设计。
3. 校验完成后，通过 Lore 正式 API 将对象注册到目标 Partition；先导入并验证不可变内容，再逐个通过 CAS 写入 Bundle Tracking Ref。
4. 多 Branch Ref 发布不能假定 Lore 提供跨分支原子事务。若中途失败，已成功发布的 Ref 保留，Journal 标记 `PARTIAL_PUBLISH`；再次执行 `lo bundle import --continue` 时重新读取各 Branch Head 并安全续传，不回滚有效历史。
5. 默认导入不 Checkout、不修改工作树、不覆盖本地 Branch；用户通过 `lo integrate` 或显式 `--checkout` 决定下一步。
6. 任何依赖缺失、Hash 不匹配或验证失败都不得发布对应 Ref；失败后留下的未引用对象交由 Lore GC。

**安全与便携：**

- Bundle 文件视为不可信输入；验证器必须限制压缩比、条目数、单条目大小、总大小、路径深度和解析资源。
- Hash 验证保障内容完整性，不自动证明来源可信。可选签名用于验证导出者身份；可选加密保护离线介质上的机密内容。
- Bundle 不包含用户 Token、Peer 私钥、设备路径、Keychain / Keystore 引用或 `.lo/state.sqlite`。
- Bundle 可包含多个 Repository 的依赖闭包：主仓库和每个 Link Repository 都保留各自原始 `lore_repo_id`；导入端逐个创建/复用对应 Repo Replica，不能把多个 Repo 合并成一个 ID。
- `lo bundle verify` 必须可在无网络环境运行；不下载缺失内容、不修改仓库。
- iOS / Android / HarmonyOS 通过系统文件选择器导入/导出；Browser 通过 File Picker / Download API；平台 Host Adapter 负责 URI、FD 与临时文件生命周期。

### 6.12 离线与远端可达性原则

| 操作/状态 | 远端是否必须在线 | 行为 |
|---|---|---|
| `add / stage / commit / status / diff / log / branch / merge / restore` | 否 | 只访问本地可用 Repository / Instance；本地数据完整性不足时明确报告 Hydration 缺失 |
| `fetch / push / pull / sync / replicate` | 是 | 连接对应 Lo Server；`lore-native` 兼容 Remote 连接纯 Lore Server |
| `bundle create / inspect / verify / import` | 否 | 完全本地执行；完整性和依赖按 Bundle 规则验证 |
| Remote 不可达 | 不适用 | 标记 `UNREACHABLE`，远端实时状态为 `UNKNOWN`，同时显示最后成功观察值和时间 |
| 部分 Remote 失败 | 不适用 | 其他 Remote 继续执行；整体返回部分失败状态和退出码 |
| 同步失败 | 不适用 | 不回滚、不删除本地提交；Session 持久化，重试时重新协商远端 Head / CAS |

必须遵循：**本地版本管理优先离线可用；远端操作要求远端服务在线；离线 Repo Bundle 是跨设备交换的标准路径。** `lo status` 不得将最后一次成功 Fetch 的 Head 冒充当前 Remote Head，也不得把网络失败解释成远端分支已删除。

## 7. Lo Server 统一协议与 Lore 后端代理

### 7.1 只有一个公开 Server API，不再有 Mesh Server / Lore Server 两套用户概念

V2.1 不创建独立 `lo-meshd`、Mesh Listener 或后台 Peer-to-Peer 复制服务。远端托管机器只需要运行 `lo server` 这一套公开服务。

Lo Server 对外提供稳定、版本化的 **Lo Repository API**（实现内部可称 `lo-server-api` / `lo-server-runtime`）：

- 认证、用户/机器身份和 Repository Catalog；
- Repository / Instance / Branch / Revision 元数据访问；
- Lore Fragment 的 Query / Get / Put / Verify / Copy 与流式读写；
- Lore Push / Fetch / Sync / CAS 的受控调用；
- Remote 能力查询、版本协商、错误映射、速率限制与审计；
- Repo Bundle 的上传、下载或流式导入导出（可由客户端执行数据打包，服务端只提供对象 API）。

Lo Server 不负责定时扫描、自动连接其他 Peer、后台同步多个 Remote 或生成 Merge。同步图计算、Remote-to-Remote Bridge 和集成策略依旧由发起端 `lo` 执行。

### 7.2 Lore Server 后端关系

默认拓扑：

```text
Client lo
   │
   │ Unified Lo Endpoint
   ▼
Lo Server Runtime
   ├── Lo API / Auth / Repository Catalog
   ├── Lore Adapter
   └── Lore Server Backend
          └── Lore Storage / Revision / Repository API
```

后端实现顺序：

1. **优先嵌入**：若固定 Lore commit 提供稳定、可安全嵌入的 Server / Library API，Lo Server Runtime 可直接管理其服务生命周期。
2. **兼容监督**：如果嵌入接口不存在或不稳定，`lo server` 启动私有 `loreserver` 子进程，并将它绑定在 loopback / UDS 等内部通道；对外只暴露 Lo Endpoint。
3. **禁止重写**：Lo Server 不复制 Lore Immutable / Mutable Store、Push、Merge、Fragment 编码或 CAS 实现。
4. **高级诊断**：底层命令通过 `lo debug backend lore-server ...` 暴露；普通帮助与快速入门不要求用户了解 `loreserver`。

### 7.3 统一外部 Endpoint 与传输

- 普通用户 Remote 使用一个 Lo Server Endpoint / URL，例如 `https://vcs.example.com/<repo>`；Peer Endpoint 与仓库路径可以由 `lo remote add` 自动发现/选择。
- 对客户端只承诺一个逻辑 Endpoint。Lo Server 可以在内部使用 Lore 的 gRPC / QUIC / HTTP 传输，也可以通过 Gateway 做协议映射；具体物理端口由部署配置决定。
- Native 客户端优先使用 Lo Server 支持的高效二进制/流式通道；Browser 使用同一 Endpoint 下的 HTTPS / gRPC-Web / Fetch 兼容路径。浏览器不能直接调用普通原生 QUIC 或任意 TCP Socket。
- 如果暂时没有 Browser 兼容 Gateway，Browser Remote Sync 必须标记不支持；不得让用户直接连接内部 Lore Server 端口来规避浏览器限制。
- `lo remote add` 默认识别 Lo Server；直接连接已有纯 Lore Server 必须显式指定 `--backend lore-native`，该兼容模式不保证未来支持所有 Lo 扩展 API。

### 7.4 Lo Server CLI 与生命周期

```bash
# 在托管仓库的桌面 / 服务器上
lo server init --data-dir /srv/lo
lo server start --listen 0.0.0.0:7443
lo server status
lo server logs --follow

# 容器 / systemd / launchd 使用前台模式
lo server run --foreground --config /etc/lo/server.toml

# 普通客户端只使用 Lo Endpoint
lo remote add origin https://vcs.example.com/my-project
lo sync

# 纯 Lore Server 高级兼容，不是默认使用方式
lo remote add legacy https://legacy.example.com:41337/my-project --backend lore-native
lo debug backend lore-server status
```

- `lo server init` 负责创建持久化目录、认证配置、TLS 证书/导入指引、后端配置和仓库目录；首次初始化不使用临时存储作为持久化默认值。
- `lo server start` 启动一个 Lo Server Runtime 服务单元，并监督内部 Lore 后端；停止 Lo Server 时先优雅停止对外请求，再停止后端。
- `lo server run --foreground` 是容器和 OS Service 的标准入口。`start/stop/status/logs` 是统一管理入口。
- 对外监听默认关闭或 loopback；公网部署必须显式配置 TLS、认证、ACL、备份和防火墙。
- Lo Server 可长期在线，因为它托管远端仓库；它不代表 Mesh 同步引擎常驻，也不代表每个客户端设备都要运行服务。

### 7.5 版本与兼容

Lo Server API、Lo CLI、Lore API / Storage Protocol 各自版本化。Lo Server 必须声明其 Lore 后端能力；客户端根据 capability 判断是否可进行 Fetch / Push / Bundle / Link 依赖操作。版本不兼容时返回明确错误，不得静默降级为直接操作后端 Store。
## 8. 本地持久状态与 SQLite Schema

同步和冲突状态由当前设备的 `lo` 管理，独立于 Lore Fragment Store。SQLite 仅保存控制面元数据，不保存 Fragment Payload。浏览器端可用 IndexedDB 实现同构数据模型；若使用 SQLite/WASM，必须单独验证 OPFS VFS 的可靠性与浏览器兼容性。

### 8.1 表设计（逻辑 Schema）

| 表 | 核心字段 | 用途 |
|---|---|---|
| `peers` | `peer_id`, `name`, `endpoint`, `tls_policy`, `fingerprint`, `credential_ref` | 本机 Peer Endpoint 配置缓存；权威配置为全局配置 |
| `remote_refs` | `peer_id`, `repo_id`, `branch_id`, `head_hash`, `generation`, `deleted`, `observed_at` | 远端 Tracking Ref |
| `branch_policies` | `repo_id`, `branch_id`, `policy`, `integration_remote` | 解析后的 Branch 策略缓存 |
| `sync_sessions` | `session_id`, `operation_id`, `peer_id`, `repo_id`, `direction`, `phase`, `state`, `last_error` | 持久化同步任务 |
| `transfer_items` | `session_id`, `fragment_hash`, `fragment_context`, `state`, `bytes_transferred` | Fragment 传输进度，不存 Payload |
| `sync_events` | `event_id`, `session_id`, `event_type`, `payload_json`, `created_at` | 本地同步历史和诊断 |
| `operations` | `operation_id`, `request_hash`, `result_status`, `result_payload`, `expires_at` | 幂等操作记录 |
| `conflict_sets` | `conflict_id`, `base_revision`, `ours_revision`, `theirs_revision`, `state` | 一次 Merge 的冲突集合 |
| `binary_conflicts` | `conflict_id`, `path`, `base_hash`, `ours_hash`, `theirs_hash`, `group_id`, `resolution` | 二进制文件级冲突与决策 |
| `group_validations` | `conflict_id`, `group_id`, `validator_id`, `result`, `report_json` | 资产组完整性验证记录 |

不再创建 `mesh_node`、Mesh Server 端 `peer_acl` / `branch_acl` 表。远端访问授权由 Lore Server 的 Partition / Repository ACL 强制执行；本地 Branch Policy 只能约束当前 `lo` 的行为，不能替代服务端 ACL。

### 8.2 Session 状态机

```text
CREATED -> CONNECTING -> READING_REFS -> NEGOTIATING -> PLANNED
        -> TRANSFERRING -> VERIFYING -> PUBLISHING -> COMPLETED

可恢复错误：RETRYABLE_FAILED / PAUSED
永久错误：FAILED_PERMANENT
用户取消：CANCELLED（保留可续传状态）
```

### 8.3 恢复规则

- 新进程启动时不自动扫描并后台运行所有旧 Session；用户执行 `lo sync --continue` 或原命令时恢复。
- 已传输 Fragment 重新 Query；目标端已存在对象不再传输。
- `PUBLISHING` 必须重新读取远端 Head，再决定是否执行 CAS。
- 失败的二进制冲突决策不能标记为已解决；Group Validator 未通过时不得提交最终 Merge Revision。

### 8.4 锁模型

- **Instance 锁**：Stage、Commit、Checkout、Restore 等修改单个工作树 / Stage State 的操作。
- **Branch CAS**：跨 Instance 的 Branch Head 更新由 Lore 原生 CAS 保护。
- **Sync Session 锁**：粒度为 `(本地 Repo, Remote, Branch)` 或同一传输 Session；不能因 A Instance 工作树修改阻塞 B Instance 对不同 Branch 的操作。
- **Repository Metadata 短锁**：只用于配置迁移、实例注册等短时操作。
- 锁文件含 PID、进程启动标识和随机 Token；崩溃回收必须校验进程身份，不可仅按 PID 判断。

### 8.5 清理和保留

- 孤儿 Fragment 由 Lore GC 管理，`lo` 不直接删除 Lore 内容。
- 完成的 Session / Event 默认保留 30 天，可配置。
- 未解决 Conflict Set、源 Revision 和决策记录不能在 Merge 完成前清理。
- Remote Tracking Ref 和已删除分支 Tombstone 按用户可恢复策略保留；不得未经提示清理。
- SQLite / IndexedDB 备份与 Lore Repository 数据备份分开说明一致性窗口。

## 9. Rust Workspace、平台适配与 API 设计

### 9.1 推荐 Crate 结构

```text
lo/
├── crates/
│   ├── lo-domain/                 # Repository / Branch / Revision / Conflict 领域模型
│   ├── lo-api/                    # 所有前端共用的用例 API
│   ├── lo-config/                 # 配置解析、迁移、校验
│   ├── lo-lore-adapter/           # 唯一直接依赖 Lore Library / C API 的边界
│   ├── lo-host/                   # FS、Credential、Network、Lock、Clock 等 Host Trait
│   ├── lo-host-native/            # Windows / macOS / Linux
│   ├── lo-host-apple/             # iOS Sandbox、Keychain、任务生命周期
│   ├── lo-host-android/           # Android Sandbox、SAF、Keystore
│   ├── lo-host-ohos/              # HarmonyOS 文件、凭据、ArkTS 事件桥接
│   ├── lo-host-web/               # OPFS、IndexedDB、Fetch、Worker
│   ├── lo-sync-engine/            # DAG 比较、Remote Sync、Transfer Plan、CAS 策略
│   ├── lo-sync-store/             # SQLite / IndexedDB 与 Session Journal
│   ├── lo-diff-core/              # 文本/二进制 Diff 抽象、Conflict Set
│   ├── lo-diff-providers/         # Image/Audio/Video/3D/Archive 格式 Provider
│   ├── lo-merge-core/             # Text Merge / Binary Choice / Asset Group Resolver
│   ├── lo-ffi/                    # 稳定 C ABI
│   ├── lo-wasm/                   # wasm-bindgen 导出与 JS/TS SDK
│   ├── lo-cli/                    # 唯一公开命令：lo
│   ├── lo-server-api/             # Lo Server 对外统一 Repository API / 协议
│   ├── lo-server-runtime/         # 统一服务生命周期、Gateway、认证与 Lore 后端监督
│   ├── lo-server-manager/         # `lo server` CLI 管理层；不直接暴露 loreserver
│   └── lo-testkit/                # 多平台、多 Remote、冲突和故障注入测试
├── bindings/{swift,kotlin,harmony-arkts,typescript}/
└── docs/{SPEC,PLATFORM,BINARY_CONFLICTS,GIT_PARITY}.md
```

依赖规则：`lo-domain` 不依赖 Lore / Tokio / OS API / UI；`lo-api` 不依赖具体平台；`lo-sync-engine` 只依赖 Adapter 稳定接口；`lo-host-*` 实现 Host Trait；`lo-ffi` 不暴露 Rust 内部布局；`lo-wasm` 使用 wasm-bindgen / JS Host，不绕经 Native C ABI；`lo-server-runtime` / `lo-server-manager` 只在支持托管服务的平台构建；客户端 SDK 不依赖 Server Runtime。

### 9.2 Lore Adapter Trait

`lo-api` / `lo-sync-engine` 不直接依赖 Lore 类型。逻辑接口至少包括 Repository Info、Branch List / Head、Ancestor 查询、Revision Closure Fetch / Push、Merge、Conflict List / File Resolution、Revision Verify、进度与取消。具体函数签名必须以固定 Lore commit 的 `lore.h` 为准；本文是逻辑契约，不是上游 API 签名承诺。

### 9.3 Lore 集成优先级

1. Lore 稳定的 Library API / C API 语义。
2. 必要能力只有内部 Rust crate 可用时，只在 Adapter 内固定 commit 并封装。
3. 过渡期可由 Worker 调用固定版本 Lore CLI，但只作为桌面/服务器兼容回退。
4. 不复制 Lore Push、Merge、Fragment 编码和 Store 实现。
5. 上游 `lore-capi` 当前提供 `staticlib` / `cdylib` 构建形态，但仍处于 0.x 演进期；`lo-ffi` 必须再提供自己的稳定外部 ABI。

### 9.4 Host 能力

至少抽象文件 range read / streaming write / stat / enumerate、凭据读写、任务取消、进度报告、文件授权和持久化状态。真实实现需考虑平台 API 的同步/异步差异，不得假设所有 Host 都有 POSIX 路径、后台线程、原生 Socket 或永久文件 Watcher。

## 10. `lo` CLI 与跨语言 API 契约

### 10.1 通用规则

- Desktop / Server 平台公开 `lo` 一个可执行命令；Native SDK 和 Web SDK 调用同一 `lo-api` 用例。
- 默认人类可读输出；支持 `--json` 和 `--jsonl`；进度写 stderr。
- 非 TTY 禁止交互阻塞；向导必须支持完整参数或 `--yes`。
- 所有文件、Branch 或同步修改遵守对应 Instance / Session 锁。

退出码：0 成功；1 内部错误；2 参数/配置错误；3 部分成功；4 冲突待处理；5 认证/授权失败；6 资源忙；7 平台能力不支持；8 完整性/资产组验证失败。

### 10.2 命令树（目标形态）

```text
lo                         # 仓库内：安全 sync-all；仓库外：帮助
lo init                    # 本地 / 连接远端 / 离线初始化
lo clone <url> [path]
lo status [--scan]
lo add <paths...>          # Git 风格入口；内部遵循 Lore Stage 语义
lo stage <paths...>        # Lore 显式 Stage 语义
lo unstage <paths...>
lo dirty <paths...>
lo rm <paths...>
lo mv <src> <dst>
lo commit -m <message>
lo show [<revision>]
lo log [--oneline] [--graph]
lo diff [--staged] [<rev-a> <rev-b>] [paths...] [--binary]
lo branch [list|create|delete|rename]
lo switch <branch>
lo merge <branch-or-revision>
lo rebase <upstream>
lo cherry-pick <revision>
lo revert <revision>
lo tag [list|create|delete|show]
lo stash [push|list|show|apply|pop|drop]
lo worktree [list|add|remove|prune]
lo reflog [show|expire]
lo restore <paths...>
lo reset <paths...>
lo ignore <paths...>
lo clean --dry-run

lo peer add <name> <endpoint> [--fingerprint <sha256>]
lo peer list|show|remove|trust
lo remote add <name> <url-or-peer> [--repo-id <id>] [--mode bidirectional|fetch-only|push-only]
lo remote list|show|set|remove|map
lo repo create <name> [--description <text>]
lo repo list|show|delete <name>
lo fetch [remote] [branch]
lo pull [remote] [branch] [--allow-merge]
lo push [remote] [branch]
lo sync [remote|--all] [--dry-run] [--continue] [--abort] [--allow-merge]
lo replicate <source-remote> --to <target-remote> [branch]
lo bundle create <file.lobundle> [--all|--branch <name>]
lo bundle inspect <file.lobundle>
lo bundle verify <file.lobundle>
lo bundle import <file.lobundle> [--continue]
lo bundle clone <file.lobundle> [path]
lo integrate <remote-or-bundle>/<branch-or-id> --into <local-branch>
lo refs [--remote|--bundle]
lo replication status|history|policy
lo sessions [--failed] [--json]

lo conflicts [list|show|validate]
lo resolve <path> --ours|--theirs|--base
lo resolve --group <group-id> --ours|--theirs
lo resolve --group <group-id> --mixed --validate
lo lock <path> [--message <text>]
lo unlock <path>

lo server init [--data-dir <path>]
lo server start [--listen <addr>]
lo server stop|restart|status|logs
lo server run --foreground [--config <path>]
lo server config validate|show
lo server doctor
lo debug backend lore-server status|config|logs   # 高级兼容/诊断入口
lo doctor [--repo <path>]
lo logs [--follow] [--level <level>]
lo config validate|show
lo version
```

`lo daemon` 不属于 V2 核心命令。需要周期同步时，由用户的系统调度器调用 `lo sync --all`；`lo` 不安装后台常驻 Mesh 服务。

### 10.3 命令实现归属

| 命令 | 归属 | 初期实现 |
|---|---|---|
| add/stage/commit/status/branch/merge/diff/log | VCS façade | Lore CLI 过渡委托，优先迁至 Library/C API |
| rebase/cherry-pick/revert/tag/stash/worktree/reflog | VCS façade | 先核验 Lore API；缺失时明确标记未支持，不伪造非原子操作 |
| peer/remote | 配置与 Endpoint | `.lo/config.toml` + 全局配置 + 凭据引用 |
| fetch/push/pull/sync/replicate | Sync Engine | Lo Server 统一 API + 当前进程 Bridge；旧 Lore Server 仅显式兼容 |
| conflicts/resolve | Merge / Diff 层 | Lore Merge API + `lo-merge-core` + Diff Providers |
| server | Lo Server Runtime | 对外统一 Lo API；内部嵌入或监督 `loreserver`，不启动后台 Mesh 复制服务 |
| doctor/config/version | Runtime / Config | 平台能力、版本、配置、Lore Adapter 自检 |

### 10.4 `lo init` 模式

1. 连接远端：提供 Lo Server Endpoint、凭据、Repo 名称/ID、初始 Branch；可顺手添加 Remote。纯 Lore Endpoint 仅允许显式选择高级兼容模式。
2. 本地离线仓库：使用 Lore 本地模式建立 Repository / Instance，不要求 Server 或网络。
3. 本机 Lo Server：仅桌面/服务器平台支持；初始化 Lo Server Runtime（内部管理 Lore Server 后端），再创建/绑定 Repo。普通用户不需要分别操作 Lore Server。

非 TTY 必须通过 `--mode connect|offline|local-server` 等参数明确选择；移动端和浏览器调用 SDK 初始化，不执行命令向导。

### 10.5 API-first 执行策略

- Stage A：固定 Lore commit，通过 Library / C API 实现；桌面 CLI 子进程只用作功能过渡。
- Stage B：构建稳定 `lo-api` 和 `lo-ffi`；Swift / Kotlin / ArkTS 只依赖稳定 C ABI 或 NAPI Wrapper。
- Stage C：WASM 使用 `wasm-bindgen` + JS Host，不依赖 Native C ABI，也不假设 Lore 文件系统 API 可直接访问 OPFS。
- 所有平台能力由 Host Feature Query 暴露；不支持的命令返回 `UNSUPPORTED_PLATFORM_CAPABILITY`，不生成假成功。

## 11. 配置、仓库状态与平台存储布局

### 11.1 设计原则

1. Lore 的 `.lore` 目录及其文件格式完全归 Lore 上游管理；`lo` 不解释、不改写其私有结构。
2. `.lo` 只保存 `lo` 自己的配置、远端跟踪状态、同步 Journal、冲突决策和资产组规则。
3. 可共享、可协作的逻辑配置可以提交到仓库；设备路径、凭据、缓存、锁、运行日志不得提交。
4. 路径不是跨平台抽象。核心层使用 `RepositoryHandle` / `InstanceHandle` / `StorageHandle`，由 Host Adapter 解析实际路径、URI、书签或 OPFS Handle。
5. 同一 Repository 可以有多个 Lore Instance / 工作树；状态库需要明确区分 Repository、Instance、工作树和设备，不能把 `.lo/state.sqlite` 中所有状态视为单一工作目录状态。

### 11.2 仓库内布局

```text
<workspace>/
├── .lore/                         # Lore 原生数据/配置，lo 不修改其私有格式
└── .lo/
    ├── config.toml                # 可提交：remotes、branch map、共享策略
    ├── merge-rules.toml           # 可提交：Asset Group 与验证规则
    ├── excludes                   # 可提交或用户级覆盖：lo 专用忽略规则
    ├── .gitignore                 # 忽略本地状态与缓存
    ├── state.sqlite               # 不提交：tracking refs、sessions、冲突状态
    ├── locks/                     # 不提交：Instance / Session 锁
    └── cache/                     # 可丢弃缓存；不得成为唯一数据副本
```

`.lo/config.toml` 与 `.lo/merge-rules.toml` 是面向团队共享的配置；需要避免写入个人绝对路径、Token、密钥、私有 Endpoint 或设备特定 URI。机密与设备状态必须拆到用户级配置和系统凭据库。

建议初始化时生成 `.lo/.gitignore`：

```gitignore
state.sqlite
state.sqlite-*
locks/
cache/
logs/
*.tmp
```

### 11.3 跨平台状态目录

由 `lo-host-*` 使用平台惯例目录，不在核心代码中硬编码 `~/.config` 等 Unix 路径。

| 平台 | 配置与凭据 | Repository 内容 | 本地状态 / 缓存 | 工作区访问模型 |
|---|---|---|---|---|
| Windows | Roaming/Local AppData；Credential Manager | NTFS/ReFS 或用户选定目录 | Local AppData | Win32 Handle / 路径 |
| macOS | Application Support / Keychain | APFS、外置卷或用户选择目录 | Application Support / Caches | POSIX 路径、文件协调 |
| Linux | XDG Config / Data / State；Secret Service | 常规文件系统 | XDG State / Cache | POSIX 路径、inotify 等可选 Watcher |
| iOS | App Sandbox / Keychain | App Container；通过 Document Picker 授权外部目录 | App Container | URL、Security-Scoped Bookmark / File Coordinator，不能假设永久路径 |
| Android | App-specific Storage / Keystore | App Sandbox；SAF 授权的 Document URI | App-specific Cache | Content URI / ParcelFileDescriptor，不应强转成普通路径 |
| HarmonyOS | 应用沙箱 / 系统安全凭据能力 | 应用文件目录；通过系统文件选择能力访问用户文件 | 应用沙箱 | ArkTS URI / NDK FD / 平台文件 API，按 API 版本实现 |
| Browser WASM | Origin 存储；短期会话凭据 | OPFS | IndexedDB / Cache API | File System Access API（有权限时）或导入导出，不保证任意本地目录 |

浏览器的 OPFS 属于 Origin 私有存储，可能受到配额、浏览器清理、隐私模式和用户清理站点数据的影响。WASM 仓库必须提供导出/备份能力，不能把 OPFS 视为唯一可靠备份。IndexedDB 保存索引、配置和事务元数据；大体积 Fragment 优先放 OPFS。高性能同步文件访问仅可在支持的 Worker 上使用相应同步句柄；其他浏览器走异步接口。

### 11.4 HarmonyOS / OpenHarmony 目录与构建差异

- Rust 首要验证目标为 `aarch64-unknown-linux-ohos`（当前 Rust 平台表将其列为 Tier 2 with Host Tools）；`armv7` / `x86_64` 作为按设备/模拟器需要评估的次级目标。Tier 2 只说明 Rust 工具链提供相应支持，不代表 Lore 的全部依赖或目标设备已经通过验证。
- Rust 产物推荐 `staticlib`，由 HarmonyOS NDK 的 C/C++ 工程链接进 Node-API `.so`，再通过 ArkTS `import` 使用。
- 文件、网络、密钥、后台任务权限均由 HarmonyOS Host Adapter 提供；不能用桌面 POSIX 路径假设替代平台 URI / FD 能力。
- NAPI 的 `env`、`napi_value` 等对象遵循 ArkTS/Node-API 线程与生命周期规则；Rust worker 不得持有或跨线程操作失效的 NAPI 值。异步任务通过 `ThreadSafeFunction` 或经验证的 NAPI async work 桥接，UI 回调回到合法线程。
- HarmonyOS SDK/NDK 本身不等于 Rust 编译工具链；需要单独配置 Rust OHOS target、Clang/sysroot 与链接器。当前 Rust OHOS Cargo 工具链还要求准备 `ohos-openssl`。NDK 的 C/C++ 编译能力不意味着全部 Rust/C 依赖自动可用；OpenSSL、SQLite、压缩库、TLS、系统调用和 libc 兼容性必须逐项做真机链接测试。

### 11.5 浏览器 WASM 存储适配

WASM 不应直接依赖 Lore 原生路径型文件系统接口。Phase -1 必须验证 Lore Storage API 是否能注入自定义 Storage Backend / Host IO；若不能，则为 `lo-wasm` 实现受控的 `lo-lore-wasm-adapter`，将 Lore 文件操作映射到 OPFS/IndexedDB，而不是在内存中模拟完整 POSIX 文件系统。

- Fragment Payload：OPFS 文件或可流式访问的 OPFS 对象。
- Repository / Branch / Revision 元数据：Lore 自身格式中的对象仍由 Lore Adapter 管理；`lo` 专属索引与 Remote Tracking Ref 放 IndexedDB。
- 写事务：先写临时对象并校验，再原子更新元数据指针；浏览器崩溃后能识别并清理未引用临时对象。
- 文件导入：经 File Picker / File 对象导入；工作区导出：生成用户下载包或写入已授权目录。
- 配额不足：提前估算、请求持久存储权限（如可用）、返回 `STORAGE_QUOTA_EXCEEDED`，绝不能报告虚假成功。
- 浏览器不提供原生 `lo server`、任意 TCP Listener、普通进程管理或常驻 Mesh Worker。

### 11.6 共享配置示例

```toml
version = 2

[defaults]
sync_on_bare_command = true
default_policy = "tracking-only"

[remotes.origin]
url = "https://vcs.example.com/my-project"  # 默认指向 Lo Server 统一 Endpoint
backend = "lo-server"                       # 默认值；旧 Lore Endpoint 才显式写 lore-native
repo_id = "<stable-lore-repository-id>"
replica_set_id = "11111111-1111-7111-8111-111111111111"
mode = "bidirectional"
integration_source = true

[remotes.origin.branches]
include = ["main", "release/*"]
exclude = ["scratch/*"]

[remotes.backup]
url = "https://backup-vcs.example.com/my-project"
backend = "lo-server"
repo_id = "<same-lore-repository-id>"
replica_set_id = "11111111-1111-7111-8111-111111111111"
mode = "fetch-only"

[[policy_rules]]
branch = "main"
policy = "multi-writer-manual"
integration_remote = "origin"
protected = true
```

### 11.7 Asset Group 规则文件

`.lo/merge-rules.toml` 是团队共享规则，描述跨文件的逻辑资产集合。它不改变 Lore Revision 或 Fragment 格式。

```toml
version = 1

[[asset_groups]]
id = "scene-main"
description = "场景文件、材质与贴图必须来自同一版本"
mode = "atomic"
resolution = "same-origin-snapshot"
patterns = [
  "Scenes/Main.scene",
  "Materials/Main/**",
  "Textures/Main/**"
]
validator = "builtin:manifest-and-reference-check"
depends_on = ["scene-textures"]

[[asset_groups]]
id = "video-project-01"
description = "剪辑工程及其媒体依赖"
mode = "atomic"
resolution = "same-origin-snapshot"
patterns = ["Video/Project01/**", "Video/Media/Project01/**"]
validator = "plugin:trusted-video-project-validator"
```

规则优先级：显式 path membership > 精确 glob > 通配规则；同一个文件匹配多个 atomic group 时，配置校验默认报错，除非显式声明可嵌套关系并定义统一验证器。`depends_on` 表示跨组资源依赖，必须构成无环图；执行混合选择时，所有可达依赖组一并进入验证集合。模式必须确定、可测试、无歧义。验证器 ID 不等于允许仓库内任意执行脚本；具体执行信任见 §12。

### 11.8 全局配置、版本和迁移

全局配置存放在平台原生配置目录，只存 Node 名称、Peer Endpoint、凭据引用、缓存限制、默认行为。OS 凭据库保存秘密；不支持安全凭据库的平台必须提示风险并允许用户选择短期会话凭据，而不是悄悄明文写入。

`.lo/config.toml`、`merge-rules.toml`、全局配置、SQLite/IndexedDB Schema、FFI ABI、WASM JS API 各自版本化。发现更高版本时拒绝写入并提示升级。迁移只向前；迁移前备份；迁移失败保留原数据。跨平台配置采用 UTF-8、正斜杠逻辑路径和明确 URI Scheme，不在共享配置内保存 OS 特有绝对路径。

## 12. 安全设计

### 12.1 Remote 身份与授权

- 默认使用 Lo Server 的 TLS / 服务端身份认证与 Repository / Partition ACL；Lo Server 在服务端内部调用 Lore 权限校验，不能以 Gateway ACL 替代 Lore Partition ACL。
- 纯 Lore Server 的直接连接仅属于 `lore-native` 兼容模式；`lo` 的 Peer 名称只是本地别名，不是权限主体。
- 公网 CA 必须校验证书链和 Hostname；自签或私有 CA 采用用户显式指纹/根证书信任。证书发生变化时默认拒绝，用户需显式重新信任。
- 不建立额外 Mesh CA、Mesh mTLS Listener 或 Mesh ACL Server。客户端本地策略不能代替远端授权。
- A → B 临时 Bridge 时，发起端必须分别持有 A 的读取权限与 B 的写入权限。A 的凭据不能转发给 B，B 的凭据不能转发给 A；转发的数据仅限调用者有权读取且目标有权写入的 Revision Closure。
- 默认禁止 Force Push、覆盖他人 Head、删除受保护 Branch。所有 Ref 更新使用 Lore 原生 CAS。

### 12.2 数据与文件完整性

- Fragment Hash、Revision 引用、Link Dependencies 必须由 Lore 验证；`lo` 在发布目标 Branch 前检查完整 Closure。
- 不允许通过 Hash 探测或读取未授权 Partition 内容。
- Asset Group 同源快照选择至少必须通过完整文件 Hash / Fragment Closure、组成员恢复和 Lore 引用校验；若配置了语义 Validator，则必须通过。跨来源 Mixed Selection 必须存在可信 Validator 并通过，否则阻止生成最终 Merge Revision。
- 文件名、路径、压缩包条目必须防止路径穿越、符号链接逃逸、大小膨胀和解压炸弹；从远端拉取的路径不得写出授权工作区。
- 二进制预览器采用沙箱或独立受限进程/Worker，限制 CPU、内存、解码尺寸、递归深度和文件大小；不信任远端文件的 MIME 声明。

### 12.3 Validator / Diff Provider 执行安全

- 内置 Validator 由 `lo` 发布并随包签名；第三方 Provider 必须由用户/管理员显式安装和信任。
- 不默认执行仓库中的 `validate.sh`、Python、Node 或任意可执行脚本。仓库只声明 `validator_id` 和输入清单，程序必须在本机信任策略允许时解析到已安装的 Validator。
- Validator 输入只读，输出结构化报告；默认不得访问网络、写入工作树或修改其他资产。需要写操作的 Resolver 必须声明并经过单独授权。
- 所有自动 Diff/Validator 输出都应视为提示，不作为绝对安全结论；未知格式标记为 `UNSUPPORTED` / `UNVERIFIED`。

### 12.4 平台安全

- iOS / Android / HarmonyOS 的二进制库与 App 一起打包并通过平台规定的签名流程交付；静态链接不绕过代码签名、应用审核、Entitlement 或安装策略。
- 移动端只访问 App 沙箱或用户通过系统 Picker 显式授权的文件/URI；授权撤销后返回可恢复错误，不缓存假定永久可访问的路径。
- Browser 使用 Origin 隔离、HTTPS、安全上下文和适当 CORS；凭据优先短期化，不把长期服务密码明文存 IndexedDB/localStorage；OPFS 配额/清理风险必须提供导出备份路径。
- HarmonyOS NAPI 回调、句柄和 ArkTS 对象遵守平台线程/生命周期要求；不跨线程持有无效 `napi_value`。
- 日志脱敏，不写 Token、私钥、完整敏感 URI 或文件内容；崩溃报告可关闭并可配置脱敏。

### 12.5 Server 与本地文件权限

- 仅桌面/服务器平台可选运行 Lo Server；默认只监听 loopback，对外监听需显式配置 TLS / 认证 / ACL。Lore Server 后端默认只允许 loopback / UDS / 进程内访问，不作为普通客户端的公开入口。
- 数据目录权限遵循平台安全模型；Unix 默认目录 0700、秘密文件 0600；Windows 使用用户 ACL；移动端使用应用沙箱；浏览器由 Origin 存储隔离。
- `lo server stop` 必须先优雅停止 Lo API 请求，再停止内部 Lore 后端；必须校验进程身份，不能只按 PID 杀进程。卸载 `lo` 不删除仓库或 Server 数据，除非用户显式确认 destructive cleanup。

## 13. 性能、可靠性要求与默认限制

### 13.1 通用要求

1. No-op Sync 不扫描完整工作树，只交换必要的 Repository / Branch / DAG 元数据。
2. 只传输目标缺失的 Fragment；由 Lore 内容寻址去重。
3. 大文件和 Revision Closure 必须流式 I/O；不一次性载入完整仓库、媒体文件或 Fragment Closure。
4. 传输与 Ref Publish 分离；目标内容验证成功后才 CAS 发布。
5. `lo` 客户端进程负责一次性同步；退出前持久化已确认 Session / Transfer 状态，不留下 Mesh Server、Mesh Listener 或常驻 Worker。托管端 Lo Server 可持续运行，但不执行后台 Peer 同步。
6. 重试默认有限次数：初始 1 秒、倍率 2、最大间隔 30 秒、默认最多 5 次并加入 jitter；`--retry-until-success` 只能由用户显式选择。取消后可重跑恢复。
7. 各 Host 提供内存、并发、超时和传输预算；不能把桌面默认值直接用于移动端 / WASM。
8. 预览、Diff、Validator 与同步数据传输使用独立的资源配额，避免大媒体文件阻塞交互线程。

### 13.2 平台资源预算

| 平台 | 执行模型 | 默认内存策略 | 同步限制与降级 |
|---|---|---|---|
| Desktop | Native async / CLI | 可配置并发与流缓冲 | 支持大文件流式传输、多 Remote 并行 |
| iOS | App 内任务 / OS Background Task | 小缓冲、可取消、可恢复 | 后台执行时间不保证；任务被系统终止后靠 Journal 恢复 |
| Android | App 内任务 / WorkManager | 小缓冲、前台长任务可选 | WorkManager 是延迟/约束任务，不假设永久运行 |
| HarmonyOS | ArkTS Ability / Task lifecycle | NAPI 异步桥接、可取消 | 以具体系统版本后台配额为准；App 生命周期结束后恢复 |
| Browser WASM | Worker + OPFS | 严格内存预算、分块 | 页面关闭后不保证运行；再次打开由用户继续；存储受配额限制 |

### 13.3 默认限制示例

以下为桌面初始配置基线，移动端 / Web 必须由 Host Capability Profile 覆盖：

```toml
[limits.desktop]
max_parallel_remotes = 4
max_parallel_fragment_transfers = 16
max_inflight_bytes = 67108864
rpc_timeout_seconds = 30
retry_max_attempts = 5
retry_initial_ms = 1000
retry_multiplier = 2
retry_max_interval_ms = 30000
session_retention_days = 30

[limits.mobile]
max_parallel_remotes = 1
max_parallel_fragment_transfers = 2
max_inflight_bytes = 8388608
retry_max_attempts = 2

[limits.browser]
max_parallel_remotes = 1
max_parallel_fragment_transfers = 2
max_inflight_bytes = 4194304
retry_max_attempts = 2
```

这些数字只是可运行的初始默认值，必须通过真实设备压测校准，不能作为吞吐承诺。

### 13.4 失败场景

| 故障 | 预期行为 |
|---|---|
| 网络中断 | 保留 Journal；命令有限重试后退出；下次运行恢复 |
| 目标已收到部分 Fragment | 重新 Query 并跳过已存在内容 |
| 上传后、Ref 发布前进程退出 | 重启后重新读目标 Head、验证 Closure，再决定是否 CAS |
| CAS 失败 | 重新读取 Remote Head 并重新计算 DAG，不盲目重放旧 Push Plan |
| Peer 身份变化 | 拒绝连接，要求用户重新信任 |
| Repo ID 不一致 | Replica 模式拒绝 |
| Link Repo 缺失 | 不发布依赖该 Link 的主 Repo Revision |
| Fragment Hash 错误 | 终止 Session，记录完整性错误，不发布 Ref |
| 本地状态库损坏 | 停止修改操作，尝试只读诊断与从 Lore/Remote 重建可重建的缓存；不伪造同步成功 |
| 移动端被系统暂停/终止 | 保存可持久化进度；下次 App 运行继续，不声称后台任务必定完成 |
| Browser 配额不足/OPFS 被清理 | 返回明确存储错误；优先提示导入备份/重新 Clone |
| 二进制 Asset Group 验证失败 | 不允许标记冲突解决完成或发布最终 Merge |
| Validator 不存在/不受信任 | 标记 `UNVERIFIED`；按规则阻止或要求显式接受未验证结果 |
| 用户撤销 SAF/Document Picker 权限 | 暂停受影响操作，提示重新授权 |
| Harmony NAPI/NDK 依赖不兼容 | 构建或运行时明确失败，不做静默降级 |

## 14. 测试与验收

### 14.1 本地版本管理测试

- `init / clone / add / stage / commit / status / diff / log / show` 完成本地闭环。
- Branch Create / Rename / Delete / Switch / Archive / Restore。
- Text Merge、Rebase、Cherry-pick、Revert 的成功与冲突路径。
- Tag 创建、删除、签名验证（若实现）。
- Stash、Worktree / 多 Instance、Reflog / Recover（按支持矩阵）。
- Lore Stage 语义验证：Stage 后继续编辑，Commit 使用哪一时刻的文件内容必须明确且测试；不能误报为 Git Index 快照。
- `rm / mv / restore / reset / clean` 对未跟踪、已暂存、Lazy Hydration 文件的行为。
- Sparse / Lazy Hydration、Shared Store、多 Instance 隔离与并发。

### 14.2 Lo Server / Remote 同步测试（无需 Mesh 同步常驻服务）

1. 两个 Lo Server 各自托管同一 Repository 的副本，可双向 Fetch / Push；另测 `lore-native` 高级兼容连接。
2. A → B Remote-to-Remote 通过单个 `lo` 临时 Bridge 完成；A、B 均不部署 Mesh Agent。
3. A / B 同时提交后显示 DIVERGED，不丢失任何 Head。
4. Merge 后传播到所有 Remote，重复同步幂等。
5. 传输中终止当前 `lo` 进程；下次执行恢复，不存在残留 Mesh 监听端口或常驻进程。
6. 一个 Remote 不可用，不阻塞其他 Remote；多 Remote 部分失败退出码正确。
7. 所有 Link 依赖先满足再发布 Branch Head。
8. 未授权 Repository / Partition 无法被读取或写入。
9. `lo sync --all` no-op 不扫描完整工作树。
10. `--retry-until-success` 是显式选择；默认重试次数有限。
11. 普通用户只需 `lo server init/start` 即可托管仓库，不需要分别启动 `loreserver` 或 Mesh 服务。
12. Lo Server 对外只暴露统一 Lo Endpoint；Lore 后端只在内部通道可达，不绕过 Partition ACL。
13. 停止 Lo Server 后，Remote Fetch / Push / Pull / Sync 返回 `REMOTE_UNREACHABLE`；本地 Add / Commit / Diff / Log 仍正常。
14. 纯 Lore Server 只能在显式 `--backend lore-native` 下连接，并在状态中标记 Legacy。

### 14.3 Repo Bundle 离线交换测试

- 完整 Bundle 能包含指定 refs 的 Revision Closure、Fragment Payload 与多层 Link Repo 依赖；每个依赖 Repo 保留自己的 Repo ID。
- 缺少 Lazy / Sparse Fragment 时完整 Bundle 创建失败并列出缺失对象。
- 无网络环境可以 inspect / verify / import / clone Bundle。
- `lo bundle clone` 在空目标创建 Replica 后，主 Repo 和每个 Link Repo 的 Repository ID、Branch ID、Revision Hash 均与 Bundle 来源一致。
- Hash 错误、签名不可信（策略要求签名时）、路径穿越、压缩炸弹、重复条目和大小超限均被拒绝。
- Repo ID 不匹配时拒绝 Replica 导入；不得改写 Revision Hash。
- Bundle 导入先完整校验对象，再通过 Lore API Put / Import；在内容验证完成前不发布任何 Ref。
- 多 Ref 发布中断后进入 `PARTIAL_PUBLISH`，可安全 `--continue`；不会丢失已发布历史。
- 导入默认只建立 Bundle Tracking Refs，不覆盖当前分支或工作树；显式 Integrate 后才更新本地工作分支。
- Bundle 中缺失 Link 依赖且目标端也没有对应 Revision 时，拒绝发布依赖它的 Ref。
- iOS / Android / HarmonyOS / Browser 通过各自文件选择器导入导出；大文件采用流式处理和取消恢复。

### 14.4 二进制 Diff 与冲突测试

- 已知格式：图像 side-by-side / overlay / pixel diff；音频 waveform / metadata；视频 metadata / contact sheet；3D 模型结构、材质和纹理引用；归档文件条目树。
- 未知格式：显示 Base / Ours / Theirs 的 Hash、大小、格式猜测和有限字节视图；不自动合并。
- 二进制冲突默认只能选择完整 Base / Ours / Theirs 文件快照；不得把 Fragment 片段选择当作文件语义合并。
- 选择某一侧后，目标 Revision 的完整 Fragment Closure 可被 Hydrate，内容 Hash 与 Lore 校验通过。
- Asset Group 原子选择：当一组内任一成员冲突，默认所有成员从同一个源 Revision Snapshot 选择；不能跨来源混选。
- Asset Group mixed 选择：只有显式启用 `--mixed`，且可信 Validator 成功后才允许提交；没有 Validator 或报告不确定时默认阻止。
- Validator 找不到引用资源、资源格式不兼容、路径缺失或依赖版本不匹配时，Merge 保持未解决。
- Merge 决策可审计：记录 group id、源 Peer、源 Revision、每个路径选择、Validator 版本和结果。
- 测试压缩包路径穿越、畸形媒体、超大图片尺寸、递归资源引用和恶意文件。

### 14.5 平台构建与真机验收矩阵

| 平台 | 构建产物 | 必测项目 |
|---|---|---|
| Windows x86_64 | `lo.exe` / Native lib | NTFS、文件锁、凭据、长路径、打包升级 |
| macOS ARM64 | CLI / Library | APFS、Keychain、签名/公证、Apple Silicon |
| Linux x86_64 / ARM64 | CLI / Library | XDG、Secret Service 可用/不可用、文件权限 |
| iOS ARM64 | Rust `.a` + XCFramework + Swift SDK | 真机链接、Simulator 链接、签名 App、Sandbox、Keychain、Document Picker、任务取消/恢复 |
| Android ARM64（必要时 x86_64） | `liblo.so` + AAR / Kotlin SDK | JNI 生命周期、SAF URI、Keystore、WorkManager、前台任务、ABI 包装 |
| HarmonyOS ARM64 | Rust OHOS staticlib + NAPI `.so` + ArkTS SDK | OpenHarmony SDK/NDK、真机签名安装、文件 URI/FD、NAPI 线程、安全凭据、Ability 生命周期 |
| Browser WASM | `.wasm` + JS/TS Package | OPFS 写入/重开/崩溃恢复、IndexedDB、Worker、配额、File Picker、CORS、HTTPS、取消 |

**通过标准不是“Cargo check 成功”。** 每个平台必须完成真实链接、宿主加载、执行一次 `init → add → commit → status → diff → clone/fetch` 的端到端测试；移动端必须有真机测试，浏览器必须覆盖至少两个主流浏览器引擎并有配额/清理测试。

### 14.6 运维与安全验收

- 安装后桌面只需 `lo` 在 PATH；用户不必单独调用 `lore` / `loreserver`。
- 普通用户只操作 Lo Server；后端 Lore Server 由 Lo Server Runtime 嵌入或监督管理。
- 执行 `lo sync` 后客户端不存在 Mesh 常驻进程 / Listener；托管端只运行 Lo Server 仓库服务，不运行后台 Mesh 复制调度。
- 证书指纹变化、凭据撤销、Repo ACL 拒绝均按预期失败。
- FFI panic 不跨边界；内存释放、回调线程、取消和重复 close 安全。
- WASM 不访问宿主任意路径；Harmony NAPI 不跨生命周期保存句柄。
- 并发 Instance 不因仓库级粗锁互相阻塞；相同 Branch / Sync Session 冲突可检测。
- 配置/状态升级、损坏恢复、备份恢复和卸载保留用户数据。

## 15. 分阶段实施 Plan

### Phase -1 — Lore API 与全平台可行性 Spike（最高优先级）

目标：先证明同一 Lore 版本管理核心可以被各 Host 加载，不在此阶段开发完整 CLI / Mesh。

1. 固定 EpicGames/Lore commit SHA，提取 `lore.h` 与 C API 导出清单。
2. Windows / macOS / Linux：验证 Rust Library API、C API 的构建与调用。
3. iOS：构建 `aarch64-apple-ios` 静态库与 XCFramework Device/Simulator slices；由 Swift Demo 真正链接并调用 Repository / Stage / Commit。
4. Android：构建 Android Rust target，链接 `liblo.so`，由最小 AAR / Kotlin Demo 通过 JNI 调用。
5. HarmonyOS：构建 `aarch64-unknown-linux-ohos`；将 staticlib 链入 NDK Node-API `.so`，由 ArkTS Demo 调用 Stage / Commit。
6. Browser：构建 `wasm32-unknown-unknown`；先验证最小 Hash / Fragment IO，再验证 OPFS Host Storage。确认 Lore 的核心 Store 能否被注入 Host Backend；如不能，形成 `lo-lore-wasm-adapter` 设计，不以 Emscripten POSIX FS 假装已适配 OPFS。
7. 对各平台 C/C++ 依赖逐项做链接检查：TLS/OpenSSL、SQLite、压缩、线程、随机数、系统文件 API、DNS/网络。
8. 构建二进制冲突原型：Base/Ours/Theirs 完整版本选择、Asset Group 同源选择和最小 Validator。
9. 验证 Lo Server Runtime 是否能作为统一入口监督/嵌入 Lore Server；验证一个外部 Endpoint 是否能覆盖 Repository、Revision、Fragment 流式传输与 TLS / 认证。
10. 验证 Repo Bundle Export / Import；重点验证在空目标创建保持同一 Repository ID / Branch ID 的 Replica，并验证多层 Link Repo 依赖能否完整导入。

交付：平台可行性矩阵、最小运行 Demo、C ABI 列表、Lore API 缺口、WASM Storage 决策 ADR、Harmony NDK 依赖报告、Lo Server 后端集成 ADR、Bundle Replica 创建 Spike。退出条件：桌面/iOS/Android/HarmonyOS/WASM 至少完成最小宿主调用；Lo Server Gateway 通过真实 Lore 后端完成读写；Bundle 能否初始化空 Replica 得到明确结论；无法通过的目标必须给出明确阻塞项和替代方案。

### Phase 0 — 领域模型、统一 API 与 Host 抽象

- 建立 `lo-domain`、`lo-api`、`lo-config`、`lo-host`、`lo-lore-adapter`。
- 定义 Repository / Instance / Branch / Revision / Conflict / Asset Group 模型。
- 定义 Host FS / Credential / Network / Storage / Lock / Clock / Task / Preview 能力。
- 定义稳定错误码、进度事件、取消语义、API 版本和平台 Capability Query。
- CI 开启所有 target 的最小编译矩阵，Lore API 演进在 Adapter 收敛。

### Phase 1 — Desktop Local VCS 闭环

- 完成 `lo` CLI 与 Lore API-first Adapter。
- 实现 init / clone / add / status / diff / commit / log / show / branch / switch / merge。
- 清楚区分 Lore Stage 意图与 Git Index Snapshot 语义。
- 实现 tag、revert、rebase、cherry-pick 等有 Lore API 支撑的功能；不支持项明确标记，不以脚本拼凑破坏原子性。
- 完成 Instance 级锁和多工作树并发测试。

### Phase 2 — 文本/二进制 Diff 与冲突处理

- `lo-diff-core`、`lo-diff-providers`、`lo-merge-core`。
- 文本三方合并与冲突标记。
- 二进制元数据 Diff、格式 Provider、完整文件版本选择。
- Asset Group 配置、原子同源选择、Validator Registry、验证状态机。
- `lo conflicts` / `lo resolve` 工作流和 Merge 前验证门禁。

### Phase 3 — Lo Server 统一远端服务 + 单 Remote 同步

- 实现 `lo-server-runtime` / `lo-server-api`：对外一个统一 Lo Endpoint，对内通过 Lore Adapter 使用 Lore API。
- `lo server init/start/stop/status/logs/run --foreground` 管理统一服务单元；默认安装内置版本匹配的 Lore Server 后端，普通用户无需单独配置 `loreserver`。
- 优先验证 Lore Server 嵌入 API；不可用时通过监督子进程运行 `loreserver`，后端仅走 loopback / UDS。
- 默认 Remote 连接 Lo Server；纯 Lore Server 通过显式 `--backend lore-native` 保持高级兼容。
- 单 Remote Fetch / Push / Pull / Sync、缺失 Fragment 流式传输、CAS、Session Journal、有限重试、取消和恢复。
- 断网时本地 VCS 不受影响，Remote 状态为 UNKNOWN；不得把 Last Known Ref 当作实时远端状态。

### Phase 4 — 多 Remote、临时 Bridge、离线 Bundle 与分歧集成

- 多 Remote、Branch 映射、Tracking Ref、`integration_remote`。
- `lo replicate A --to B` 由单个客户端做有界流式 Bridge；Lo Server 不后台互相复制。
- `lo bundle create/inspect/verify/import/clone`：完整 Revision Closure、Fragment、Refs、多层 Link 依赖、签名/校验与中断恢复。
- Fast-forward、Diverged、多候选 Head、Tombstone 和手动 Integrate。
- 三节点、离线介质交换、Bundle 损坏/不完整、网络中断故障测试；多 Remote 独立成败。

### Phase 5 — Native Mobile / HarmonyOS SDK

- iOS XCFramework 静态库 + Swift SDK。
- Android JNI `.so` + AAR + Kotlin SDK。
- HarmonyOS OHOS staticlib + NAPI `.so` + ArkTS SDK。
- 平台文件 Picker、URI/FD、Keychain/Keystore/安全凭据、任务生命周期。
- 真机端到端 VCS 与前台/系统允许的后台同步恢复。

### Phase 6 — Browser WASM / Web SDK

- wasm-bindgen 导出、TypeScript SDK、Worker。
- OPFS Host Storage、IndexedDB 元数据、事务和崩溃恢复。
- File Picker、导入/导出、浏览器配额和持久化权限处理。
- Browser Remote Client 通过 Lo Server 统一 HTTPS / 浏览器兼容 API 访问远端，不提供 Listener / Server；无网络时使用 Bundle 导入导出。

### Phase 7 — Git Parity 扩展与生产加固

- stash / worktree / reflog / blame / bisect / grep / hooks / attributes / bundle 等按需求与 Lore 能力逐项实现。
- Diff Provider 安全、插件签名、Asset Validator 生态。
- 大仓库、大文件、10+ Remote、低内存移动端、WASM 配额压力测试并设置数值门槛。
- Fuzzing、备份恢复、签名发布、更新器、平台兼容矩阵、灾备文档。
- 可选系统调度器集成：仅注册外部计划任务调用 `lo sync --all`，不引入 Mesh 常驻服务器。

### Phase 8 — 独立 Repository Federation（非 V1）

- `federate-separate` 保留不同 Repository Identity。
- `import-snapshot` 记录 provenance，不篡改既有 Revision Hash。
- 完成独立仓库关联、跨仓库引用和迁移语义后再实施。

## 16. Lore 上游持续同步与平台兼容策略

- 不长期 Fork Lore 核心源码；`lo` 独立维护，Lore 作为固定版本依赖。
- 所有 Lore Workspace crate 固定到同一上游 commit SHA；`Cargo.lock` 入库，不分别跟踪浮动 `main`。
- 以 Lore `lore.h` / C API 语义作为跨语言契约参考；`lo-ffi` 自己提供版本化、稳定、不会直接暴露 Lore 内部布局的 ABI。
- 每次升级 Lore SHA，执行 Adapter 编译、C API 契约、Revision / Fragment 向后读取、Stage / Commit / Merge、Fetch / Push / CAS、Link 依赖与中断恢复测试。
- 平台 CI 至少包括 Desktop Linux/macOS/Windows、iOS device/simulator、Android ABI、HarmonyOS OHOS target、wasm32；每次 Lore 依赖升级必须重新跑目标矩阵。
- 对上游不支持的 target，不允许通过 `cfg` 假装支持；必须定位阻塞依赖并提交独立 ADR。
- 所有 Lore 类型映射、版本差异、平台 workaround 收敛在 `lo-lore-adapter` 或 `lo-host-*`；`lo-domain` / `lo-api` 不出现 Lore 私有类型。
- 更新流程：升级 SHA → 编译 Adapter → C API ABI/行为测试 → 平台链接测试 → 本地 VCS 测试 → 二节点 Remote 同步 → Binary Conflict / Asset Group 测试 → 全量回归 → 发布。

## 17. 主要风险与处理

| 风险 | 影响 | 处理方案 |
|---|---|---|
| Lore 仍处于 0.x，API / 存储行为变化 | Adapter 频繁调整 | 固定 SHA、C API 契约测试、变更只收敛在 Adapter |
| Lore 依赖不能编译到 iOS/Android/OHOS | 原生 SDK 阻塞 | Phase -1 对每个 C/C++ 依赖做交叉编译；必要时替换可选依赖或暂缓对应平台 |
| Lo Server Gateway 与 Lore 后端语义不一致 | 客户端状态 / 权限异常 | Gateway 仅做 API 门面与协议适配；所有数据与 Ref 写入最终由 Lore API / CAS 校验；建立端到端契约测试 |
| Lo Server 被误认为 Mesh Daemon | 用户部署混淆 | 统一命名为 Lo Server；文档强调它只托管仓库，不主动同步 Remote；客户端同步仍按需执行 |
| 远端 Lo Server 离线 | Fetch / Push 无法进行 | 本地操作继续；显示 UNKNOWN / last-known 状态；Bundle 用于离线设备交换 |
| Bundle 缺少 Link / Fragment 依赖 | 导入后历史不可用 | 默认完整闭包导出；导入先验证依赖和 Hash，再逐个 CAS 发布 Ref |
| Lore 原生文件系统不适配 OPFS | Browser 无法可靠持久化 | 验证 Host Storage 注入；不能注入则单独做 WASM Storage Adapter，不绕过 Lore 格式 |
| HarmonyOS NDK / Rust target 不一致 | ArkTS 无法加载 Rust 核心 | Rust OHOS staticlib + C/C++ Node-API wrapper，真机验证 ABI、TLS 与 libc |
| iOS 静态库被误认为可绕过侧载限制 | 分发方案不合规 | 静态链接只作为集成方式；App 本身仍需合法签名、Entitlements 与安装渠道 |
| 移动端后台被系统暂停 | 同步未完成 | 前台优先、保存 Session；后台只做 best-effort，重新打开继续 |
| Browser Origin 存储被清理 | 本地版本数据丢失 | OPFS 配额检查、导出备份、远端同步；明确 Browser 本地数据不是备份 |
| Lore Stage 不是 Git Index 快照 | 用户误解 add 后内容状态 | 命令说明、状态展示与专门测试；不伪造 Git Index |
| 多个 Lore Instance 被粗粒度锁阻塞 | 并行工作树体验变差 | Instance 锁、Branch CAS、Sync Session 锁分层 |
| 二进制冲突仅选单文件导致资产不完整 | 项目无法打开或运行 | Asset Group 原子同源选择；Validator 成功才允许混合选择 |
| 无法推断所有跨文件依赖 | 未声明资产组仍可能不完整 | 默认提示依赖完整性有限；团队维护 merge-rules；未知组可要求人工确认 |
| 第三方 Validator 执行不可信代码 | 任意代码执行 | 禁止隐式运行仓库脚本；可信安装、签名、隔离、权限声明 |
| 二进制预览解析器存在漏洞 | 文件触发崩溃/资源耗尽 | 沙箱、资源限制、格式 Provider 可独立禁用 |
| Remote 网络不稳定 | 同步反复失败 | 有限重试、Journal、显式持续重试、重新协商 CAS |
| Bridge 传输内存占用过高 | 大文件 OOM | 流式有界 Buffer、back-pressure、限速、取消 |
| Repo / Link 不完整 | 新 Ref 无法读取 | 先验证完整依赖闭包再发布 CAS |
| FFI ABI / 回调生命周期错误 | 跨语言崩溃或内存泄漏 | opaque handle、显式释放、panic catch、线程规则、ABI versioning |

## 18. V0.1 MVP 范围与明确不做事项

### 18.1 V0.1 必须交付

- 唯一公开产品入口 `lo`；核心以 API-first 实现。
- Desktop Native 的本地版本管理闭环：init / clone / add / status / diff / commit / log / branch / switch / merge。
- 对 Lore Stage 与 Git Index 语义差异有明确 CLI 帮助、状态输出和测试。
- 基础文本 Diff / 三方合并；二进制元数据 Diff、完整 Base/Ours/Theirs 文件选择。
- Asset Group 规则与最小原子同源选择；无 Validator 时禁止未验证 mixed merge。
- 一个 Lo Server Remote 的 Fetch / Push / Pull / Sync；客户端一次性前台执行、Session 持久化、有限重试和恢复。
- `lo server init/start/stop/status/logs/run --foreground` 提供统一远端托管服务；内部嵌入或监督 Lore Server，用户不直接操作 `loreserver`。
- 纯 Lore Server 直连作为显式 `lore-native` 高级兼容模式，不作为快速入门默认路径。
- 多 Remote 的配置模型与基础 `sync --all`；每个 Remote 独立成败。
- `lo bundle create/inspect/verify/import/clone` 的基础完整历史离线交换；包含所需 Fragment 与 Link 依赖，导入先验证再发布 Tracking Ref；`clone` 必须在 Phase -1 证明可保留源 Repo / Branch Identity。
- C ABI 最小接口与至少一个 iOS / Android / HarmonyOS / WASM 平台 Spike；各平台完整交付可按 Phase 5/6 分别发布。
- 平台 Capability Query、稳定错误码、JSON 输出和非交互 CLI。

### 18.2 暂不纳入 V0.1

- 独立 Mesh Server / Mesh Listener / `lo-meshd` / 后台 Peer-to-Peer 复制调度，以及独立 Mesh TLS / Mesh Control gRPC。Lo Server 仓库托管服务不属于此 non-goal。
- 自动 Peer 广播发现、DHT、动态 Relay Agent。
- 任何平台的常驻 Mesh 服务；移动端和 Browser 不充当 Mesh Listener。
- 任意二进制格式自动内容合并；Fragment 级混合不视为语义合并。
- 无 Validator 的跨 Asset Group 混合版本自动接受。
- Git Wire Protocol、Git Object 格式兼容和 Git Index 完整语义。
- 所有 Git 命令的完全覆盖；仅实现 Lore 语义可支撑且用户价值明确的命令。
- 不同 Lore Repository ID 的透明历史转换。
- 依赖仓库脚本自动执行的 Validator / Hook。

### 18.3 发布门槛

V0.1 不能以“能编译”作为平台支持声明。支持某平台必须有实际 Host 调用、读写持久化数据、错误恢复和端到端测试。尚未跑过真机/真浏览器的 target 标记为 Experimental，而不是 Stable。

## 19. 待验证问题与实现前决策

1. 固定 Lore commit 的 C API 是否完整支持所有平台需要的 Repository / Instance / Stage / Commit / Merge / Diff / History / Fetch / Push / Fragment streaming；缺失项按何种 Adapter 实现。
2. Lore Storage API 能否注入 Host 文件系统 / 自定义 Storage Backend；如果不能，WASM 是否需要独立 `lo-lore-wasm-adapter`，以及能否保持 Lore 原生数据格式和一致性。
3. Lore 的 Fragment Closure 是否能提供稳定的进度、取消和按目标端 Query 的流式 API，移动端内存预算如何设置。
4. iOS 最低部署版本、Device / Simulator Slice、静态库与 XCFramework 的包管理方式，以及文件协调 / Security-Scoped Bookmark 生命周期。
5. Android 最低 API Level、ABI 集合、NDK / JNI / SAF URI 生命周期和后台同步策略。
6. HarmonyOS 目标系统版本、SDK/NDK 版本、`aarch64-unknown-linux-ohos` 工具链、TLS/SQLite/压缩库构建方式，以及 ArkTS NAPI 的异步 API、权限和文件 URI 映射。
7. Browser OPFS 在目标浏览器下的配额、持久化申请、同步句柄支持、WASM 内存与多线程配置；是否需要 SharedArrayBuffer / COOP/COEP。
8. Asset Group 是否要支持包含关系、互斥关系和跨层级继承；多个 Group 重叠的规则如何拒绝或化简。
9. 各种资产格式的内置 Diff Provider 范围；图片、音视频、3D、CAD、游戏引擎资源的格式许可和第三方库成本。
10. Validator 插件 ABI（WASM Component / Native Plugin / 外部进程）选择、签名信任、沙箱和资源限制。
11. 对于未声明 Asset Group 的隐藏依赖，是否提供项目级依赖清单模板或由专用 Provider 推断；不能保证自动发现所有隐式依赖。
12. `lo add` 的默认扫描/Stage 范围，是否提供显式 Snapshot Staging 体验；必须与 Lore 原生 Stage 的语义边界一致。
13. Lore 当前 Lock 是否只是提示锁；若如此，`lo lock` 在 UI/CLI 中只作协作提醒，不作为并发安全保证。
14. 多 Instance 与共享 Store 下，Lore 原生 Branch CAS、工作树占用检测和 Stage 状态隔离的具体 API。
15. Lore API 是否提供完整 Bundle Export / Import 原语；如果没有，如何在不解析私有 Store 的前提下通过公开 Fragment / Revision API 实现完整闭包。需要验证 Link Repo 递归依赖、签名、加密与多 Ref 部分发布恢复。
16. 各平台打包、签名、公证、应用商店要求、自动更新与旧版本回滚策略。
17. Lo Server API 的认证模型、用户/机器人凭据、Repository Catalog、速率限制、审计与服务端 ACL 映射。
18. Bundle 容器格式选用自定义流式容器还是 TAR/Zstd；签名清单、可选加密、分卷/断点续传与压缩炸弹防护门槛。
19. Lo Server 是否需要支持旧 Lore Server 的平滑迁移工具；如何迁移持久化目录、证书、Repo Catalog 与 Endpoint，不重写 Lore 内容。
20. Lore 是否提供从 Bundle 初始化空 Replica、保留源 Repository ID / Branch ID 的正式 API；这是 `lo bundle clone` 的发布阻断项，不能用私有 Store 写入规避。

## 20. 平台目标与构建交付规范

### 20.1 平台能力矩阵

| 平台 | 核心运行形态 | 本地 VCS | Remote Client | Lo Server Hosting | Mesh Listener |
|---|---|---|---|---|---|
| Windows | Native Rust / CLI | 支持目标 | 支持目标 | 可选 | 不提供 |
| macOS | Native Rust / CLI / SDK | 支持目标 | 支持目标 | 可选 | 不提供 |
| Linux | Native Rust / CLI / SDK | 支持目标 | 支持目标 | 可选 | 不提供 |
| iOS | Rust staticlib + XCFramework + Swift | 支持目标，受 Sandbox 授权 | 支持目标 | 不托管 | 不提供 |
| Android | Rust JNI `.so` + AAR + Kotlin | 支持目标，受 Sandbox/SAF 授权 | 支持目标 | 不托管 | 不提供 |
| HarmonyOS | OHOS staticlib + NAPI `.so` + ArkTS | 支持目标，受应用沙箱/系统 URI 权限 | 支持目标 | 不托管 | 不提供 |
| Browser | WASM + JS/TS + OPFS | 支持目标，受 Origin 存储限制 | 支持目标，主动连接 | 不提供 | 不提供 |

“支持目标”不等于 Lore 上游已支持。每一平台只有通过 Phase -1、§14.4 和正式发布门槛后才能标记 Stable。

### 20.2 iOS：静态库与 XCFramework

推荐链路：

```text
Rust lo-core / lo-lore-adapter
          │
          ▼
      lo-ffi (C ABI)
          │
          ▼
 Rust staticlib (.a)
          │
          ▼
 XCFramework (device + simulator slices + headers)
          │
          ▼
 Swift / Objective-C wrapper
          │
          ▼
      iOS App
```

首要 Rust Target：

- `aarch64-apple-ios`（真机）
- `aarch64-apple-ios-sim`（Apple Silicon Simulator）
- `x86_64-apple-ios`（若支持 Intel Simulator）

静态库的作用是将 Rust 代码链接进 App / Framework，减少独立动态库加载复杂度；它不绕过 iOS 应用代码签名、Provisioning、Entitlement、审核或侧载规则。正确嵌入、签名的动态 Framework 也属于 Apple 支持的形式，静态链接是本项目的默认工程取舍，而非平台合规捷径。

C ABI 要求：Opaque Handle、固定宽度整数、显式 Buffer/字符串长度、错误对象释放、回调线程约定、取消句柄、ABI Version Query；禁止 Rust `String` / `Vec` / 泛型或内部结构体直接跨 ABI。所有 FFI 边界 catch_unwind，禁止 panic 穿越 C ABI。

### 20.3 Android：JNI / AAR

```text
Rust staticlib / cdylib
          │
          ▼
 JNI / C ABI bridge → liblo.so
          │
          ▼
 AAR + Kotlin API (suspend / Flow)
          │
          ▼
      Android App
```

按实际设备范围构建 ARM64，必要时增加 x86_64 / armeabi-v7a。工作区既可能是 App Sandbox 路径，也可能是 SAF `content://` Uri；Host Adapter 负责通过 ContentResolver / FileDescriptor 提供读写，不把 Uri 假定为 POSIX Path。

### 20.4 HarmonyOS / OpenHarmony：Node-API / ArkTS

```text
Rust lo-core / lo-lore-adapter
          │
          ▼
 Rust staticlib (aarch64-unknown-linux-ohos)
          │
          ▼
 HarmonyOS NDK C/C++ Node-API wrapper (.so)
          │
          ▼
 ArkTS SDK / import native module
          │
          ▼
 HarmonyOS App
```

- 首要支持 OHOS ARM64；其他 ABI 根据目标设备和 SDK 情况增加。
- C/C++ NAPI Wrapper 负责 ArkTS 对象、异步任务、错误转换和回调；Rust 核心只接收稳定 C ABI 类型。
- Rust 工作线程不直接操作 ArkTS `napi_value`；使用 NAPI 支持的线程安全回调机制回传进度和结果。
- 文件和凭据通过 Host Adapter，网络优先用 Lore 支持的协议；C TLS 依赖要针对 OHOS 交叉编译。
- 发布包应包含正确 ABI 的 `.so`，由 HarmonyOS App 按平台规则签名打包；不要求设备安装 Rust 工具链。

Rust 官方平台列表包含 `*-unknown-linux-ohos` Tier 2 host-tools 支持，但 Tier 2 并不等于本项目依赖链和所有目标设备已验证。NDK、OpenSSL、SQLite、压缩库和实际设备仍要完成 CI + 真机验证。

### 20.5 Browser：WASM / JavaScript SDK

```text
lo-domain / lo-api / lo-sync-engine (WASM-compatible subset)
                     │
                     ▼
             wasm-bindgen exports
                     │
                     ▼
      TypeScript SDK / Web Worker
          │          │          │
          ▼          ▼          ▼
        OPFS     IndexedDB    Fetch/WebSocket
```

- Target：`wasm32-unknown-unknown`；使用 wasm-bindgen / wasm-pack 或等价构建链。
- 不依赖 Native C ABI、普通 POSIX 路径、Process、TCP Listener 或桌面 Daemon。
- 耗时 Hash、Diff、Fragment I/O 放 Worker；UI 线程只处理命令和事件。
- OPFS 保存大内容；IndexedDB 保存索引/状态；File System Access API 仅在浏览器支持且用户授权时使用。
- 浏览器不能直接使用任意原生 TCP / QUIC 客户端 API。Browser SDK 默认连接 Lo Server 提供的 HTTPS / Fetch / gRPC-Web 兼容入口；Lo Server 在内部将请求映射到 Lore API / Storage Protocol。不要要求普通用户另行部署一个名字含糊的 Mesh Proxy。若 Lo Server 的 Browser Gateway 尚未实现，则 Browser 版本提供本地 VCS 与 Bundle 导入/导出，Remote Sync 明确标记 Unsupported。WebSocket / WebTransport 只在 Lo Server 明确提供对应 Endpoint 时使用，不能假设 Lore Server 原生默认支持。
- 多线程/SharedArrayBuffer 需要 COOP/COEP 时，必须作为部署约束明确写出；没有跨源隔离时仍应有单线程 fallback。
- 浏览器刷新、关闭或休眠会中断任务；持久化 Journal 使用户重启后继续，而不是承诺后台执行。

### 20.6 桌面平台

桌面平台优先提供 `lo` CLI、Rust Library SDK 和 Lo Server 管理。Watcher 只用于状态提示/增量扫描优化；正确性不能依赖 watcher 事件永不丢失。必须提供手动 `--scan` / 全量一致性检查。

## 21. 二进制文件 Diff、冲突与资产完整性规范

### 21.1 核心原则

二进制文件的冲突处理与文本三方合并不同。文本可以按行或语法结构合并；图片、音频、视频、3D 模型、压缩包、游戏资源和设计工程通常不能通过任意字节拼接得到有效文件。Lore Fragment 是存储与去重单元，不代表图像图层、音轨、视频帧或模型组件等语义单元。

因此 V2 采用以下规则：

1. 二进制 Diff 与二进制 Merge 分离。
2. 默认以完整文件版本为选择单位：Base / Ours / Theirs。
3. 不能仅凭 Fragment 不同就尝试逐块混合。
4. 单个文件的完整性不等于一组相关文件的项目完整性；相关资产必须通过 Asset Group 规则建立一致性边界。
5. 混合选择不同来源的相关文件，必须经过显式授权的 Validator；验证未知或失败时默认不允许完成 Merge。
6. 无法识别格式、无法推断依赖或未配置 Asset Group 时，明确显示风险，不声称已验证完整。

### 21.2 Binary Conflict 数据模型

```rust
pub struct BinaryConflict {
    pub conflict_id: ConflictId,
    pub path: RepoPath,
    pub base: Option<BinaryVersion>,
    pub ours: BinaryVersion,
    pub theirs: BinaryVersion,
    pub detected_format: Option<FormatId>,
    pub group_id: Option<AssetGroupId>,
    pub classification: BinaryChangeKind,
    pub resolution: Option<BinaryResolution>,
    pub validation: ValidationState,
}

pub struct BinaryVersion {
    pub revision_id: RevisionId,
    pub content_hash: ContentHash,
    pub size_bytes: u64,
    pub media_type: Option<String>,
    pub extension: Option<String>,
    pub fragment_closure: FragmentClosureId,
}

pub enum BinaryResolution {
    TakeBase,
    TakeOurs,
    TakeTheirs,
    TakeRevision(RevisionId),
    CustomResolver { resolver_id: String, output_hash: ContentHash },
}
```

每个候选必须指向不可变 Revision Snapshot 和完整内容 Hash。冲突解决时从选定 Snapshot Hydrate 完整文件，验证 Fragment Closure / Hash，再通过 Lore 正式 Stage / Merge API 写入结果。

### 21.3 Binary Diff 分级

| 级别 | 显示内容 | 适用范围 |
|---|---|---|
| L0 元数据 Diff | 路径、大小、Hash、扩展名、MIME、修改类型 | 所有二进制 |
| L1 结构 Diff | 文件容器条目、元数据字段、资源引用树 | ZIP、部分工程文件、结构化容器 |
| L2 视觉 / 信号 Diff | 图片并排/叠加/像素差；音频波形；视频缩略图序列 | 对应 Provider 支持的格式 |
| L3 领域 Diff | 3D 节点/网格/材质引用、CAD 实体、游戏场景对象、时间线片段 | 安装了专用 Provider 的格式 |
| L4 自定义 Diff | 可信插件提供专用视图 | 明确安装和信任的 Provider |

未知类型只提供 L0，必要时提供受限 Hex 视图；不自动将 Hex 差异解释为可合并内容。

### 21.4 格式 Provider 接口

```rust
pub trait BinaryDiffProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn detect(&self, sample: &[u8], path: &RepoPath) -> DetectionResult;
    async fn inspect(&self, input: ReadOnlyAsset) -> Result<AssetSummary>;
    async fn diff(
        &self,
        base: Option<ReadOnlyAsset>,
        ours: ReadOnlyAsset,
        theirs: ReadOnlyAsset,
        budget: ResourceBudget,
    ) -> Result<BinaryDiffReport>;
}

pub trait AssetGroupValidator: Send + Sync {
    fn id(&self) -> ValidatorId;
    async fn validate(
        &self,
        group: AssetGroupSnapshot,
        budget: ResourceBudget,
    ) -> Result<ValidationReport>;
}
```

Provider 只能对自己声明支持的格式执行解析；输入只读并受资源预算限制。Provider 未安装、检测置信度不足或文件畸形时退化为 L0。

### 21.5 Asset Group：跨文件一致性边界

典型问题：

- 3D 场景文件引用一组材质，材质再引用贴图；只从 Ours 选择模型、从 Theirs 选择材质可能导致引用丢失。
- 视频工程文件引用剪辑媒体、音频、字幕和 LUT；跨来源混选可能使用不兼容的时间线/媒体版本。
- 游戏引擎资源之间通过 GUID、资源路径、材质槽位和序列化引用连接；单文件 Hash 正确不代表资源图完整。
- 设计工程可能引用外部字体、图像、组件库或原型资源。

因此项目维护者应在 `.lo/merge-rules.toml` 明确声明组成员和验证方式。`mode = "atomic"` 的组在有冲突时，默认整组从同一 Snapshot 来源选择。整组选择不是只覆盖冲突文件：系统必须以被选中的 Base/Ours/Theirs Revision 为依据，重新计算该组在该快照中的完整路径集合，并把新增、删除、未直接冲突的成员一并恢复到该快照状态。这样可能撤销另一侧对组内非冲突文件的改动，这是 Atomic 语义的预期行为，必须在 UI 中预览：

```text
Asset Group: scene-main
  Base Snapshot:   R10
  Ours Snapshot:   R12
  Theirs Snapshot: R13

默认决策：
  [Take Ours]   → 组内所有成员从 R12 恢复
  [Take Theirs] → 组内所有成员从 R13 恢复
  [Take Base]   → 组内所有成员从 R10 恢复

不允许默认：
  model.scene ← Ours
  material.mat ← Theirs
  albedo.png ← Base

```

同一个 Merge 中，互不依赖的两个 Asset Group 可以分别选择不同来源（例如场景组取 Theirs、音频组取 Ours）；但若组间存在引用或版本耦合，应合并为一个更大的 atomic group，或声明跨组依赖并由同一 Validator 一起验证。若用户确实需要在同一 Asset Group 内混合不同来源，使用 `lo resolve --group scene-main --mixed`，然后要求相应 Validator 检查引用闭包、格式兼容、资源存在性和版本约束。验证成功后显示报告并允许生成 Merge；验证失败保留冲突；Validator 缺失或结果 `UNKNOWN` 时标记 `UNVERIFIED`，默认阻止提交。

### 21.6 Validator 规则与边界

Validator 可以验证：

- 文件/资源引用是否存在。
- 引用路径、GUID、Asset ID 是否可解析。
- 资源类型、版本、编码和依赖约束是否兼容。
- 组合后的工程是否通过格式级结构检查。
- 是否缺少必需的附属文件。

Validator 不能在通用层保证：

- 应用运行时表现正确。
- 美术语义、色彩、动画或声音质量符合预期。
- 未被项目声明、未被格式 Provider 识别的隐式依赖一定被发现。
- 游戏/设计/视频编辑器的所有私有行为完全兼容。

因此 `PASS` 表示“该 Validator 覆盖范围内通过”，不是数学意义上的整个项目无缺陷。报告必须包含 Validator 名称、版本、覆盖范围、输入 Revision 和时间。

### 21.7 冲突解决命令与 UI 流程

```bash
# 查看当前冲突
lo conflicts list
lo conflicts show <conflict-id>

# 单个二进制文件取完整版本
lo resolve Assets/model.bin --ours
lo resolve Assets/model.bin --theirs
lo resolve Assets/model.bin --base

# 对一个相关资产组整体取同一来源
lo resolve --group scene-main --ours
lo resolve --group scene-main --theirs

# 用户显式混合，必须验证
lo resolve --group scene-main --mixed --validate

# 单独运行验证并查看报告
lo conflicts validate --group scene-main
```

图形界面应显示三个完整版本的缩略图/元数据/格式预览和资产组关系图，并明确标示当前选择来源。整组选择需提供“一键采用 Ours / Theirs / Base”；混合选择需显示每个成员来源及 Validator 状态。

Merge 状态机：

```text
CONFLICT_DETECTED
   -> CANDIDATES_INSPECTED
   -> USER_RESOLVED
   -> GROUP_VALIDATING
        -> VALIDATED -> READY_TO_COMMIT
        -> FAILED    -> CONFLICT_UNRESOLVED
        -> UNKNOWN   -> UNVERIFIED (默认禁止提交)
```

所有冲突路径、选择、来源 Revision、Asset Group、Validator 结果都写入可审计的本地决策记录；最终 Merge Revision 必须能追溯选择来源。

### 21.8 没有 Asset Group 时的安全策略

无法通用地从任意二进制文件推断跨文件语义依赖。没有规则时：

- 单文件可以选择 Base / Ours / Theirs 完整版本；这只能保证该文件自身完整，不保证其他文件或整个项目与它兼容。
- 同一目录下多文件同时冲突时，UI 提示“可能存在未声明的跨文件依赖”，但目录不自动等价于 Asset Group。
- `lo doctor` 可提示同时变更的同目录资产尚未配置一致性规则。
- 对用户显式确认的 Mixed Selection 记录 `UNVERIFIED`；团队策略可禁止覆盖此状态。对跨文件依赖不明确的文件，应优先建议用户建立 Asset Group，而不是把目录名自动当成依赖图。
- 不允许宣称系统自动保证未知格式资产组合完整。

### 21.9 Lore Fragment 与二进制 Merge 的边界

Lore Fragment 用于内容寻址、传输和去重，不能直接作为通用语义 Merge 单元。默认选择完整文件版本，不允许用户选择“从 Ours 取 Fragment 1、从 Theirs 取 Fragment 2”来构成新文件，除非未来某个格式 Provider 明确定义了语义容器级 Resolver、输出新的完整文件并通过 Validator。这样的 Resolver 属于格式专用扩展，不能成为通用行为。


## 22. Git 功能对照与范围

### 22.1 Git-like 不等于 Git 兼容

`lo` 的目标是覆盖 Git 用户熟悉的核心工作流，但不实现 Git Object Format、Packfile、Git Wire Protocol 或 Git Index 的隐式兼容。命令名可以相同，语义差异必须在帮助和文档中明确。

### 22.2 命令能力优先级

| 优先级 | 功能 | 建议命令 | 设计要求 |
|---|---|---|---|
| P0 | 本地工作流 | init / clone / add / status / diff / commit / log / show | 首个版本闭环 |
| P0 | 分支与合并 | branch / switch / merge / rebase / cherry-pick / revert | 以 Lore API 能力为准，冲突语义统一 |
| P0 | 远端 | remote / fetch / push / pull / sync | 按需执行，无常驻 Mesh 服务 |
| P0 | 资产冲突 | conflicts / resolve / diff --binary | 完整文件与 Asset Group 验证 |
| P1 | 标签与恢复 | tag / reflog / recover | 保存重要引用历史，防止误操作不可恢复 |
| P1 | 暂存与并行工作 | stash / worktree | 需要与 Lore Instance / Shared Store 模型对齐 |
| P1 | 文件操作 | rm / mv / restore / reset / clean | 明确对 Stage、Lazy Hydration、未跟踪文件的影响 |
| P1 | 代码审查 | blame / grep / shortlog | 可以由 Revision History 和文件索引提供 |
| P2 | 自动化 | hooks / attributes / custom diff-merge drivers | 插件签名、执行信任、跨平台一致性 |
| P0 | 离线交换 | bundle create / inspect / verify / import / clone | V1 必须支持完整 Revision / Fragment / Link 依赖闭包和校验 |
| P2 | 高级诊断 | bisect / fsck / verify / gc | 复用 Lore 的验证/GC，不另造底层算法 |

### 22.3 不应机械照搬的 Git 概念

- Git Index：Lore Stage 当前不是严格的内容快照索引；除非 Lore API 支持，否则不在 `.lo` 私自维护第二套对象索引。
- Git LFS：优先使用 Lore Fragment / 大文件和去重能力，不另建一套 LFS 指针格式。
- Git Submodule：Lore Links 已提供跨仓库引用能力，应提供更自然的 Link 管理体验，而不是照搬 `.gitmodules`。
- Git Daemon / SSH Server：远端统一使用 Lo Server；Lore Server 是其内部后端，高级用户可显式连接旧 Lore Endpoint；客户端 Mesh 同步引擎不常驻。
- Git Hooks：可提供 Hook API，但不得默认执行仓库内任意脚本；移动端和 WASM 上应有明确的 Unsupported Capability。

### 22.4 后续产品化能力

- GUI 冲突解决器：文本 Diff + 二进制预览 + Asset Group 依赖图。
- IDE / 编辑器插件：VS Code、JetBrains、游戏引擎、3D/设计工具。
- 文件格式 Provider SDK 与 Validator SDK。
- Repo Bundle / Offline Transfer：V1 基础支持，用于移动设备、离线现场和大文件仓库迁移；后续扩展分卷、增量 Bundle 和更丰富的加密策略。
- 签名提交、签名 Tag、可审计操作记录。
- 跨设备配置同步，但秘密不随仓库配置同步。


## 23. 参考资料

### Lore

- Lore Repository: https://github.com/EpicGames/lore
- Lore README: https://github.com/EpicGames/lore/blob/main/README.md
- Lore System Design: https://github.com/EpicGames/lore/blob/main/docs/explanation/system-design.md
- Lore FAQ / Platform Support: https://github.com/EpicGames/lore/blob/main/docs/faq.md
- Lore Roadmap: https://github.com/EpicGames/lore/blob/main/docs/roadmap.md
- `lore-capi`: https://github.com/EpicGames/lore/tree/main/lore-capi
- `lore-storage` public exports: https://github.com/EpicGames/lore/blob/main/lore-storage/src/lib.rs
- `lore-revision` modules: https://github.com/EpicGames/lore/blob/main/lore-revision/src/lib.rs
- Branch Push: https://github.com/EpicGames/lore/blob/main/lore-revision/src/branch/push.rs
- Revision Sync: https://github.com/EpicGames/lore/blob/main/lore-revision/src/revision/sync.rs
- Lore Server Config: https://epicgames.github.io/lore/reference/lore-server-config/
- Deploy Local Lore Server: https://epicgames.github.io/lore/how-to/deploy-local-lore-server/
- Lore Storage Protocol: https://epicgames.github.io/lore/explanation/system-design/#18-the-storage-protocol

### Git 工作流

- Git Reference: https://git-scm.com/docs
- Git User Manual: https://git-scm.com/docs/user-manual
- Git Attributes: https://git-scm.com/docs/gitattributes
- Git Hooks: https://git-scm.com/docs/githooks

### iOS / Apple

- Creating a Static Framework: https://developer.apple.com/documentation/xcode/creating-a-static-framework
- Placing Content in a Bundle: https://developer.apple.com/documentation/bundleresources/placing-content-in-a-bundle
- Apple Developer Program License Agreement: https://developer.apple.com/support/terms/apple-developer-program-license-agreement/

### Android

- Android NDK: https://developer.android.com/ndk
- Android Storage Access Framework: https://developer.android.com/guide/topics/providers/document-provider
- WorkManager: https://developer.android.com/topic/libraries/architecture/workmanager

### HarmonyOS / OpenHarmony

- Rust OpenHarmony Platform Support: https://doc.rust-lang.org/stable/rustc/platform-support/openharmony.html
- HarmonyOS NDK Development Overview: https://developer.huawei.com/consumer/cn/doc/HarmonyOS-Guides/ndk-development-overview/
- HarmonyOS Node-API Introduction: https://developer.huawei.com/consumer/cn/doc/HarmonyOS-Guides/napi-introduction/
- HarmonyOS Node-API Process: https://developer.huawei.com/consumer/cn/doc/HarmonyOS-Guides/use-napi-process/

### Browser / WASM

- MDN Origin Private File System: https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system
- MDN FileSystemSyncAccessHandle: https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle
- MDN File System API: https://developer.mozilla.org/en-US/docs/Web/API/File_System_API
- wasm-bindgen: https://rustwasm.github.io/wasm-bindgen/

> 平台支持、API 稳定性和 Lore 上游行为会变化。正式实现前必须以固定 Lore commit、对应 SDK 版本和真实设备测试为准；本规范中的平台交付方式是工程目标，不等于上游已提供现成支持。
