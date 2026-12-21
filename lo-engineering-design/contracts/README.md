# Contract Source Layout

此目录只保存权威契约源，不保存手工复制的语言 DTO。

```text
contracts/
├── openapi/v1/                 # Lo Server Control Plane REST/JSON
├── protobuf/v1/                # Data Plane service/message definitions
├── frames/v1/                  # Transfer Frame semantic rules/schema
├── events/v1/                  # SSE/Event Envelope schemas
├── wit/v1/                     # Extension Component Model
├── json-schema/v1/             # Error/CLI/Task/Operation/Result schemas
├── bundle/v1/                  # Bundle Manifest/Index/Container descriptors
├── c/v1/                       # Stable Lo public C ABI headers
└── lore-capability-map/        # Mapping to pinned Lore public API
```

## 生成规约

- 每个 Contract 有 owner、version、compatibility class、breaking-change policy 和 generated targets。
- 生成目录在 `bindings/generated/` 或各语言生成子目录；不得手工修改。
- `lo-dev codegen --check` 从 clean checkout 重新生成并检查无 diff。
- Contract 变更先更新源文件、兼容测试、生成产物和迁移说明，再修改消费者。
- OpenAPI、Protobuf、Frame、SSE、Bundle、C ABI、WIT 独立版本化，不能用一个 `version` 字段覆盖全部。

## V0.1 必需契约

1. Error Envelope 与 Operation/Task Resource。
2. Control Plane Authentication、Capabilities、Repo/Replica/Branch、Sync Plan/Operation、Bundle、Conflict Session、Policy/Approval、Audit。
3. Data Plane Transfer Stream、Frame Envelope、Ack/Resume Cursor、Credit/Window。
4. Event Envelope + SSE Cursor。
5. Lo C ABI Handles/Buffer/Error/Callback/Task。
6. WIT Extension Capability Manifest；V0.1 仅加载内置插件。
7. Work Package、Evidence Record、Phase Result。

本文定义目录与治理；具体 API 字段必须在 Phase 0 以契约文件实现，并通过 API Review 与 Conformance，不得把这份 README 当作可直接部署的 OpenAPI 文档。
