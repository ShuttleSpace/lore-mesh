# 02 — 总体架构、Monorepo 与模块边界

## 1. 架构原则

- 单 Monorepo；所有正式 Crate、App、Bindings、Contracts、Platforms、Tools、Tests、Docs 在同一版本化工程中管理。
- Cargo Workspace 严格分层、DAG 无环；不为了小模块过早拆 crate。
- Contract-first；OpenAPI、Protobuf、WIT、JSON Schema、C Header 是各自契约唯一权威源。
- Lore 的所有依赖集中在 `lo-lore-adapter`；固定 commit 并周期性提交明确升级 PR。
- Host 能力以 Trait/Contract 注入；平台层不得将 POSIX 路径、后台常驻任务或某个 Runtime 变成 Core 假设。

## 2. 推荐目录

```text
lo/
├── AGENTS.md
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── rustfmt.toml
├── clippy.toml
├── .cargo/config.toml
├── crates/
│   ├── lo-domain/                 # 纯领域类型、不变量、状态机
│   ├── lo-api/                    # Use Case API / Command-Query
│   ├── lo-config/                 # 分层配置、来源与策略
│   ├── lo-lore-adapter/           # Lore 公共 API/C API 唯一适配边界
│   ├── lo-host/                   # Host Contract 与能力声明
│   ├── lo-host-native/            # Windows/macOS/Linux
│   ├── lo-host-apple/             # iOS Host
│   ├── lo-host-android/           # Android Host
│   ├── lo-host-ohos/              # HarmonyOS Host
│   ├── lo-host-web/               # Browser/OPFS/IndexedDB Host
│   ├── lo-state-store/            # SQLite Schema、Journal、Migrations
│   ├── lo-sync-engine/            # Sync Plan、DAG、Transfer、CAS orchestration
│   ├── lo-bundle/                 # Bundle format、Reader/Writer/Verify
│   ├── lo-diff-core/              # Diff abstraction、Conflict Set
│   ├── lo-merge-core/             # Text/Binary/Asset Group Resolution
│   ├── lo-extension-api/          # WIT contract 与 Capability model
│   ├── lo-extension-runtime/      # WASM/Process isolation adapters
│   ├── lo-ffi/                    # 稳定 C ABI
│   └── lo-testkit/                # Fixtures、fault injection、conformance harness
├── apps/
│   ├── lo-cli/                    # 唯一公开 CLI：lo
│   └── lo-server/                 # 单节点 Lo Server Runtime/manager
├── bindings/
│   ├── c/
│   ├── swift/
│   ├── kotlin/
│   ├── harmony-arkts/
│   └── typescript/
├── contracts/
│   ├── openapi/                  # Control Plane REST/JSON
│   ├── protobuf/                 # Data Plane gRPC messages
│   ├── frames/                   # Transfer Frame schema
│   ├── events/                   # SSE event schemas
│   ├── wit/                      # Extension Component Model
│   ├── json-schema/              # CLI/API/task/result schemas
│   └── c/                        # Public C headers
├── platforms/
│   ├── desktop/
│   ├── ios/
│   ├── android/
│   ├── harmonyos/
│   └── web/
├── tools/
│   ├── lo-dev/
│   ├── contract-gen/
│   ├── architecture-check/
│   └── release/
├── tests/
│   ├── conformance/
│   ├── integration/
│   ├── fault-injection/
│   ├── performance/
│   └── fixtures/
├── docs/
└── work-packages/
```

按实际使用情况允许合并低复杂度 crate，但不允许合并掉 `lo-lore-adapter` 的边界、Domain/API 边界、Host Contract 边界或 Server Control/Data Plane 边界。`lo-testkit` 不可承载产品业务代码。

## 3. 依赖 DAG

```text
lo-domain
   ▲
   ├──────── lo-api ──────────────┐
   │             ▲                │
   │             │                ▼
   │       lo-sync-engine     apps/lo-cli
   │             ▲                │
   │             │                ▼
   ├──── lo-lore-adapter     bindings/*
   │             ▲
   │             │
lo-host ─── lo-host-*      apps/lo-server
   │                            ▲
   └── lo-state-store ──────────┤
                                │
contracts ─ generated DTO/client/base bindings ─┘
```

强制规则：

- `lo-domain` 不依赖 Lore、Tokio、SQLite、OS API 或 UI。
- `lo-api` 不依赖具体 Host；通过 Port/Capability 接口调用。
- `lo-sync-engine` 不直接操作 Lore 内部对象；通过 Lo API 与 Lore Adapter Contract。
- `lo-lore-adapter` 可以依赖固定 Lore crate/API；不向外泄漏 Lore 私有类型。
- Host 实现基础设施能力，不解释 Revision/Branch 合并策略。
- CLI / Server / SDK 是入口与绑定层，不复制业务规则。
- `lo-ffi` 仅暴露稳定 C 类型和 Opaque Handles；禁止 Rust 内存布局泄漏。
- `lo-wasm` 如形成 crate，仅封装 wasm-bindgen/JS Host；不依赖 Native C ABI。
- Server 的 Gateway/Application/Catalog/Transfer/Lore Adapter 分层；Catalog 不成为 VCS 真值数据库。

## 4. Server 内部结构

```text
Control Plane (REST/JSON/OpenAPI)
  Gateway -> Authentication/Authorization -> Application Services -> Lo Catalog
                                                   │
Data Plane (HTTP/2 gRPC; Browser HTTPS Fetch)       │
  Gateway -> Transfer Capability -> Transfer Service -> Lore Adapter -> Lore API
                                                   │
                                           SQLite Control State
```

- Catalog 保存 Org/Team/User/ServiceAccount/Device/Repo 目录和策略引用，不存取代 Lore 的 Revision/Fragment 数据。
- Transfer Service 负责有界流式传输、Credit/Window、Backpressure、校验和 Operation 状态。
- Gateway 负责身份验证、资源级授权、短期 Transfer Capability 和速率/配额控制。
- V0.1 单节点可采用单进程或受监督子进程组合；内部实现不改变客户端协议契约。
- Server HA、跨节点共识、双写和自动故障转移延后。

## 5. 工程治理

- `AGENTS.md` 分层：根级不可变规则，目录级本地约束，Work Package 明确 allowed/forbidden paths。
- 新 Crate 必须满足 Crate Admission Policy：独立领域责任、依赖方向、API 稳定性、测试价值、目标平台和维护成本。
- 架构/公共 Contract/DB Schema/ABI/协议重大变更必须有 ADR；批准后才改。
- Trunk-Based Development；短分支，RC/维护期按需创建 release branch。
- Lore 使用 pin 到 Commit SHA 的依赖；升级由定期显式 PR 触发。
- CI 分 PR / Mainline / Nightly / Release 层级。
