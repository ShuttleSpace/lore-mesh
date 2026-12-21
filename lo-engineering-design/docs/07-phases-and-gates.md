# 07 — 实施阶段、依赖关系与发布 Gate

## 1. 阶段总览

```text
Phase -1 Lore / Host / Bundle / CAS Feasibility
                 │ Gate -1 PASS
                 ▼
Phase 0 Monorepo / Contracts / Domain / Host / State Foundation
                 │ Gate 0 PASS
                 ▼
Phase 1 Local Core + CLI + Workspace
                 │ Gate 1 PASS
                 ▼
Phase 2 Lo Server + Transfer + Sync + Bundle + Conflict
                 │ Gate 2 PASS
                 ▼
Phase 3 Desktop / Android / iOS + C ABI / TypeScript SDK
                 │ Gate 3 PASS (platform promotion remains independent)
                 ▼
Phase 4 Security / Performance / Backup / RC / E2E Release Gate
```

HarmonyOS 与 Browser/WASM 可在 Phase -1/Phase 0 做 Spike 和能力分析；其 Stable 晋级在 V0.1 之后，不阻断 V0.1。V0.1 不做 Remote-to-Remote Bridge 和 HA。

## 2. Phase -1 — 真实技术可行性验证（最高优先级）

目标：固定 Lore Commit 并用真实 API、真实 Store、真实 Host 和故障注入证明关键边界。此阶段允许 Spike，但不得实现完整产品业务；不通过时输出 BLOCKED/DEFERRED，而不是私有 API 绕行。

8 个 Work Package：

1. `P-1-01` Lore 基线与可复现工具链锁定。
2. `P-1-02` Lore API 能力盘点和 Requirement → API → Evidence 映射。
3. `P-1-03` 真实 Lore Store 生命周期与并发/恢复测试。
4. `P-1-04` Fragment / Link Closure / Verify / CAS 真实闭环。
5. `P-1-05` Desktop、Android、iOS 真实 Host Spike（Android/iOS 必须真机）。
6. `P-1-06` Bundle Export / Inspect / Verify / Import（到已有 Replica）的真实闭环；Clone 能力单独记录。
7. `P-1-07` 进程终止、磁盘不足、网络中断、权限撤销、CAS 失败、重复提交和状态库损坏故障注入。
8. `P-1-08` 综合 Capability Matrix 和 Go/No-Go。

### Gate -1 必须交付

- 固定 Lore Commit SHA 和工具链清单。
- Lore Public API Capability Inventory。
- Requirement/API/Test Evidence 三向映射。
- Desktop/Android/iOS Host Spike 原始输出和设备信息。
- Store/Fragment/CAS/Link/Bundle/Recovery 报告。
- API Gap Register（Public Stable / Public Gap / Experimental / Private / Missing）。
- 风险、阻塞、替代方案和 ADR。
- Go/No-Go 决策。

每项必须为 PASS/BLOCKED/DEFERRED，并记录证据、负责人、替代方案和 ADR。V0.1 必需能力必须 PASS，或经用户批准做不损害核心安全/数据完整性的范围调整。任何 Private Store 写入、CAS 绕过、签名伪造、Host 能力假设或 Mock 替代真实设备测试均为 Gate Fail。

## 3. Phase 0 — 工程基础与契约冻结

最小可编译 Monorepo 骨架，固定工具链、锁文件、Cargo DAG、统一 `lo-dev`、Contract Source、代码生成、架构 lint、Domain Model、ID、状态机、LoContext、Host Capability Contract、SQLite Schema/迁移、Error/Event、Conformance/Testkit、CI 和 Agent Work Package 流程。

Gate 0：最小工程可编译；契约生成无漂移；所有架构检查通过；状态迁移/错误/事件契约测试通过；SQLite Migration/Backup/Recovery 测试通过；CI 可从干净环境执行；Agent 可领取、执行、验证和提交一个端到端 Work Package。

## 4. Phase 1 — Core 与本地 VCS

Lore Adapter API-first、Lo Domain/Use Case、Repository/Instance/Branch/Revision、Stage/Commit/Status/Diff/Log/Show、Branch/Switch/Merge（以 Lore API 能力为准）、Workspace Index、Instance Lock、Local Journal、CLI JSON/JSONL、Operation Journal、Doctor。

Gate 1：Desktop 真 Host 完成本地 VCS 闭环；Android/iOS Host 基础可加载和本地闭环实现按平台任务推进；并发/崩溃恢复/工作区变化检测通过；所有变更有测试证据。

## 5. Phase 2 — Lo Server、Auth、Remote Sync、Bundle 和 Conflict

- Server 单节点：Gateway/Application/Catalog/Transfer/Lore Adapter。
- Control Plane REST/JSON/OpenAPI；Data Plane HTTP/2 gRPC streaming；Browser Fetch/SSE 仅作为独立兼容能力。
- Auth/IdP/ACL/Branch Protection/Policy Version/Approval/Audit。
- Sync Plan、Fragment Transfer、Credit/Backpressure、Link Closure、CAS、Operation Idempotency、Event Cursor、Recovery。
- Bundle V1；导出/Inspect/Verify/Import 到已有 Replica；Bundle Clone 不可用时延后。
- Conflict Resolution Session、Binary full-version choices、Asset Group and Validators。

Gate 2：两端 Lo Server/Client 完成真实同步、分歧保护、Bundle 离线交换、Ref CAS、权限撤销、部分成功和断点恢复；没有任何 Bridge/HA 前置假设。

## 6. Phase 3 — SDK 与平台整合（V0.1 Release Train）

- Desktop CLI + Rust/C SDK。
- iOS XCFramework + Swift SDK 真机/Simulator 验收。
- Android JNI/AAR + Kotlin SDK 真机验收。
- TypeScript 远端 API SDK 是正式交付，运行时支持矩阵分别验收。HarmonyOS / Browser WASM 本地 VCS 仅 Spike/Experimental，除非项目之后单独批准提升。
- Rust/C/Swift/Kotlin/TypeScript SDK Conformance、ArkTS Spike、C ABI lifecycle、callback threading、cancellation、resource ownership。

Gate 3：每个平台独立给出 Stable/Experimental；平台状态不可相互继承。Desktop、iOS、Android 的 V0.1 Release Train 必须共同完成发布范围审查。

## 7. Phase 4 — RC 与 V0.1 Release Gate

- Feature Freeze；RC 阶段只接受严重缺陷、安全/数据完整性问题和发布阻断项。
- E2E：Platform Host、CLI、SDK、Server、Remote、Bundle、Conflict、Recovery、Permissions、Security、Performance、Compatibility。
- 真实备份恢复演练；SBOM、签名、许可证、供应链和发布产物核验。
- 单节点 Lo Server 生产部署手册、Doctor、Diagnostic Bundle、RPO/RTO 验证。
- 发布后安全补丁、兼容和 LTS 策略明确。

Gate 4：所有必需验收项 PASS；任何 NOT_RUN/BLOCKED/FAIL 必须有用户批准的范围调整且不损害安全和数据完整性。不得用“代码已合并”代替 Gate。
