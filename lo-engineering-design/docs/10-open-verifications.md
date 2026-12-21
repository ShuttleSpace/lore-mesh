# 10 — 尚待 Phase -1 / Phase 0 验证事项

本文件列出的项目不是尚未决定的产品选择题，而是需要通过真实环境取得事实证据的技术门禁。Agent 不得自行猜测或替用户批准范围变更。

| ID | 验证主题 | 通过证据 | 未通过时处理 |
|---|---|---|---|
| V-01 | Lore Commit 与公开 API | 固定 SHA、导出符号、头文件、源码路径、编译日志 | 建立 API Gap，停止依赖该能力的 WP |
| V-02 | Repository/Instance/Branch 生命周期 | 真实 Store 创建、打开、提交、分支、并发和恢复测试 | 区分 Public Gap/Private/Missing；不写私有 Store |
| V-03 | Fragment API | Query/Get/Put/Copy/Verify、进度、取消、重试和远端确认 | 子能力 BLOCKED；重新评估公开 API 替代路径 |
| V-04 | Link Closure | 多层 Link 枚举、循环检测、依赖顺序、完整校验 | 不发布依赖不完整的 Ref |
| V-05 | Ref CAS | 两客户端竞争、权限检查、CAS 失败和重读结果 | 不实现猜测型覆盖或模拟 CAS |
| V-06 | Desktop/Android/iOS Host | 真实平台存储、文件操作、权限、生命周期、进程杀死恢复 | 平台降级 Experimental/BLOCKED；不得由 Mock 替代 |
| V-07 | Bundle import/export | 冻结快照、Manifest、Frame Hash、验证、已有 Replica 导入和历史读取 | Bundle Clone 保持 DEFERRED；Bundle Import 依赖缺口列入 Gate |
| V-08 | SQLite / Lore 备份一致点 | Snapshot API、Manifest 关联、隔离恢复实测 | 标记不一致备份；不得声称 RPO/RTO 达标 |
| V-09 | Control/Data Plane | REST/OpenAPI、gRPC Streaming、浏览器 Fetch/SSE、Proxy 行为 | 移除未验证传输选项；保留已验证协议路径 |
| V-10 | 关键安全链 | IdP、ACL、Device revoke、Transfer Capability、Branch Protection、Audit | 禁止进入 Release Candidate |
| V-11 | 工具链可复现 | Toolchain Manifest、Clean Build、SBOM、Provenance | 记录差异/阻塞，未过不发正式 Release |
| V-12 | HarmonyOS/WASM | 真机/真实浏览器引擎、持久化、权限与兼容测试 | V0.1 不阻断；保持 Spike/Experimental |

## API Gap 分类

- `PUBLIC_STABLE`：公开、稳定、已被当前固定 Lore Commit 导出并通过测试。
- `PUBLIC_EXPERIMENTAL`：公开但标注实验/不稳定；不得直接作为稳定跨平台契约。
- `PUBLIC_GAP`：Lore 有相关 API 面但缺少所需语义/行为。
- `PRIVATE_ONLY`：源码存在但无公开支持；默认不允许调用。
- `MISSING`：固定版本无实现/导出。
- `HOST_BLOCKED`：Lore 能力可用，但目标平台 Host/工具链不支持。

每个 Gap 必须有 Requirement ID、Lore Symbol/API、源码/头文件定位、最小复现、测试日志、平台矩阵、风险、替代方案、Owner 和 ADR。不得把 PRIVATE_ONLY 重新命名为“可用 API”。
