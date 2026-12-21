# 03 — 领域模型、状态机、持久化与幂等

## 1. 核心实体

所有跨模块公共身份使用强类型 ID，不用裸字符串或数据库自增 ID 做跨系统身份。至少定义：

- `OrgId`, `TeamId`, `UserId`, `ServiceAccountId`, `DeviceId`
- `RepoId`, `ReplicaId`, `InstanceId`, `BranchId`, `RevisionId`, `LinkId`
- `RemoteId`, `PeerId`, `SessionId`, `OperationId`, `BundleId`
- `PluginId`, `TaskId`, `WorkPackageId`, `EventId`, `ApprovalId`

ID 要求：可离线生成、固定编码、校验、版本化；公开接口不得因内部数据库迁移而改变 ID 语义。实体名称/路径只是可变属性，不是身份。

## 2. 实体边界

- **Repository**：Lore 的逻辑仓库身份和内容/历史边界。
- **Replica**：同一 Lore Repository Identity 的一个副本；不同 Repo ID 不得伪装成同一 Replica。
- **Instance**：某个 Replica 的工作目录/打开实例，具有自己的 Stage、工作区状态、锁和局部缓存。
- **Device**：宿主设备身份、密钥和信任状态；一个 Device 可持有多个 Instance。
- **Remote**：某个 Repo 的远端连接/同步映射；不等同 Peer Endpoint。
- **Branch**：Lore Branch ID 对应的稳定身份，Branch Name 是显示名。
- **Revision**：Lore 的不可变内容历史节点。
- **Session**：跨多步、可暂停/恢复的冲突解决、同步、导入或其他长操作。
- **Operation**：一次用户/Agent 发起的命令调用，具稳定幂等 ID 和请求 Hash。

## 3. Branch 生命周期

推荐状态：`ACTIVE -> ARCHIVED -> TOMBSTONED -> PURGED`。实际转换必须与 Lore 可用 API 匹配；如果 Lore 不支持 Archive/Delete 等价状态，Lo 仅维护外层 Tombstone/Policy 元数据，不篡改 Lore 的 Branch 身份。Rename 保留 ID；Copy 新建 ID；删除后同名重建不能复用旧 ID。所有发布最终通过 CAS。

## 4. Task / Session 状态机原则

状态机由统一领域契约定义，不允许业务模块自行增删状态。长任务通用生命周期：

```text
CREATED -> VALIDATING -> PLANNED -> RUNNING
    │          │            │         │
    │          └-> REJECTED  │         ├-> PAUSE_REQUESTED -> PAUSED
    │                       │         ├-> CANCEL_REQUESTED -> CANCELLED
    │                       │         ├-> FAILED_RETRYABLE
    │                       │         ├-> FAILED_PERMANENT
    │                       │         ├-> PARTIAL_SUCCESS
    │                       │         ├-> OUTCOME_UNKNOWN
    │                       │         └-> COMPLETED
    └-> EXPIRED
```

- 用户主动取消不自动恢复。
- 发布阶段取消请求不能证明远端没有发布；结果不明确时进入 `OUTCOME_UNKNOWN` 并重新 Query。
- 分组任务可部分成功；独立 Release Unit 可分别完成，依赖闭包必须完整验证后才发布主 Ref。
- Session 持久化输入快照、候选、决策、策略 Hash、Validator 版本、执行单元状态、事件游标和最终结果。

## 5. Command / Query 与事务

- Query 只读，不得暗含副作用。
- Command 有明确前置条件、权限、资源预算、幂等键和结果。
- 跨 Lore/SQLite/网络不做虚假分布式事务。流程：持久化 Intent（OperationId + RequestHash）→ 调用 Lore 正式 API → 记录结果 → 若崩溃则按 ID 和目标状态 Reconcile。
- 同一个 OperationId + 相同 RequestHash 返回既有结果或继续恢复；同 ID 不同 Hash 必须拒绝。
- 写操作发布前重新校验权限、策略、Ref Head、依赖闭包和预期 CAS Token。
- 所有不支持原子回滚的操作必须显式报告部分完成单元，不清理可能已成功发布的数据。

## 6. 锁与并发

- OS 层 Instance Lock：保护单工作区 Stage/Checkout/Restore 等局部修改。
- SQLite Transaction：保护 Lo 控制状态写入。
- Sync/Conflict Session Lock：以 Repo/Remote/Branch/Session 为边界，阻止同一 Session 重入。
- Lore Branch Ref CAS：保护跨 Instance / 跨客户端的共享 Branch 元数据。
- 不使用 Repository 全局长锁阻塞无关 Instance/Branch。
- `lo lock` 仅作为协作提示，不构成互斥保证；没有经证明的 Lore Lease API 时禁止宣称远端强制锁。

## 7. SQLite 状态库

SQLite 是 Lo 本地控制面权威状态。默认 WAL；关键写入事务和 fsync 策略必须基于宿主能力定义。核心逻辑表至少包括：

- `schema_migrations`, `instances`, `devices`, `repo_bindings`, `peers`, `remotes`
- `remote_refs`, `branch_policies`, `tombstones`, `ref_change_journal`
- `operations`, `operation_units`, `sync_sessions`, `transfer_items`, `sync_events`
- `conflict_sessions`, `conflict_participants`, `conflict_candidates`, `conflict_decisions`, `validator_runs`
- `approvals`, `audit_outbox`, `event_cursors`, `cache_index`

注意：表字段是逻辑规范，最终 DDL 必须在 Phase 0 Contract/Schema 任务中通过迁移、约束和测试固化。不要把 Lore Store 内容复制到 SQLite。

## 8. 状态库恢复

- SQLite 迁移先备份、单写者执行、事务迁移、数据验证、写入 Schema Version；失败时恢复备份或按明确的向前恢复流程处理。
- Lore 内容快照与 SQLite Snapshot 通过一致性 Manifest 关联；无法形成一致点时备份必须标记不一致，不得假称完整恢复点。
- 工作区索引可重建；Remote Tracking Refs 可重新查询；Operation/Conflict/Audit 关键状态不可无提示丢弃。
- 设备路径、凭据、缓存和临时目录不进入共享 Repo 配置。
