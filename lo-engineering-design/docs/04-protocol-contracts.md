# 04 — 公共 API、Server 协议与 Contract 治理

## 1. Contract Source of Truth

Contract 源文件集中管理，按用途选用：

| 契约 | 权威格式 | 主要消费者 |
|---|---|---|
| Control Plane | OpenAPI 3.x / JSON Schema | Server、CLI、SDK、Admin automation |
| Data Plane | Protobuf | Rust Server/Client、gRPC binding |
| Transfer Frame | 版本化 Frame Schema（Protobuf 定义结构） | Data Plane 与 Browser Fetch Streaming |
| Events | JSON Schema / Protobuf Event Envelope | SSE、JSONL、SDK Flow |
| Extension ABI | WIT / Component Model | WASM Component、Native Adapter Mapping |
| C ABI | C Header + ABI manifest | Swift/Kotlin/ArkTS bridges、C callers |
| Work Package / Result | JSON Schema | Orchestrator、Agent、CI |

生成 DTO、Client、枚举常量、基础绑定和契约校验器；语言友好型包装可手写。生成物不得手改；CI 必须从干净环境重新生成并验证 diff 为空。

## 2. Control Plane

- 协议：REST/JSON over HTTPS。
- 契约：OpenAPI；API 资源、请求、响应、错误和权限范围显式版本化。
- 资源 API 使用稳定 Resource ID、cursor pagination、稳定排序/快照语义。
- 写请求使用 `OperationId` + `RequestHash` 幂等；支持 ETag/If-Match 或等价版本前置条件。
- 长任务返回 Operation/Task Resource，可查询状态、事件游标、取消请求和结果。
- 认证和授权在 Gateway 执行；客户端预检不能替代服务端授权。

建议资源分组：`/v1/orgs`、`/v1/teams`、`/v1/users`、`/v1/devices`、`/v1/repos`、`/v1/replicas`、`/v1/branches`、`/v1/sessions`、`/v1/operations`、`/v1/capabilities`。具体路由在 Phase 0 Contract Task 中生成，不得只靠本文示意直接发版。

## 3. Data Plane

- 默认：HTTP/2 + gRPC streaming。
- Browser：HTTPS Fetch Streaming（可分块上传/下载）；SSE 用于事件通知。WebSocket/其他传输仅在明确契约和实测通过后添加。
- QUIC 是可选增强，不进入 V0.1 必须路径。
- 所有流有最大并发、窗口/信用额度、缓冲上限、超时、取消和公平性策略。
- Gateway 颁发短期 Transfer Capability，至少绑定：Subject、Repo/Replica、对象范围、方向、最大字节、TTL、OperationId；能力不能跨 Subject/Repo 重放。
- Data Frame 不等于 Lore Fragment 编码。Frame 负责外层传输语义，Payload 经 Lore 正式 API 读写。

## 4. Data Frame 字段

每个 Frame 至少含：

- `protocol_version`
- `operation_id`, `session_id`, `frame_id`
- `sequence_no`, `frame_type`
- `payload_length`, `content_hash`
- `compression` / `compression_dictionary_id`（如有）
- `payload`（二进制）
- `ack_state` / `ack_cursor`（外层传输确认）

Frame 需要严格长度上限、未知必需 Frame 拒绝、未知可选 Frame 可跳过的兼容规则。必须限制解压后大小、压缩比和 CPU 时间，以防压缩炸弹。Hash 校验基于规范定义的内容字节，不得混用压缩前后 Hash。

## 5. Flow Control / Backpressure

- 通过 Credit/Window 控制发送端；接收端可降低窗口。
- 传输状态至少区分 `QUEUED`、`SENT`、`RECEIVED`、`HASH_VERIFIED`、`REGISTERED`、`REMOTE_CONFIRMED`。
- 客户端只有在目标端确认并可查询时，才能把对象计为已远端确认。
- 重连后使用游标、Frame ID 和对象 Hash 去重；不能只靠内存进度。
- 取消为合作式；停止新 Frame，处理在途确认，再记录最终状态。

## 6. Events

- SSE 事件带单调 `sequence`、稳定 `event_id`、`operation_id`、`session_id`、`event_type`、时间和结构化 payload。
- 服务端保存持久游标；客户端使用 `Last-Event-ID` 恢复，必要时提供 Polling fallback。
- 进度事件可 coalesce，关键状态、权限变化、发布结果、失败和审计事件不得丢失。
- Replay 只重放事件，不重放副作用。

## 7. 错误模型

公共错误包含：`code`、`category`、`message_key`、`retryability`、`retry_after`、`recovery_action`、`operation_id`、`correlation_id`、`details`。不得将底层路径、Token、密钥或不可信插件原始输出直接放入用户可见错误。

错误类别建议：参数/配置、未认证、未授权、能力缺失、资源忙、网络临时、协议不兼容、数据完整性、CAS 竞争、冲突待处理、部分成功、结果未知、宿主生命周期终止、配额耗尽、永久错误。

## 8. 版本兼容

- Protocol stable base + capability negotiation；不得通过安全降级满足兼容。
- 未知 optional capability 可忽略；未知 required capability 必须拒绝相关操作。
- Read 可以按安全规则降级；Write 必须满足完整语义契约。
- API、Protobuf、Frame、SSE Schema、Bundle Container/Schema/Feature、C ABI、Plugin ABI、SQLite Schema 分别版本化。
- Stable API/ABI 破坏性变更必须 major；Stable API deprecation 至少两个 Stable Train 通知窗口；协议至少有明确兼容读取窗口；Bundle 读兼容要求更长且不得轻易破坏。
- 旧客户端不得写入新 Schema；数据库迁移只向前，并先备份。
