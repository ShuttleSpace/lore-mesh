# 08 — 测试、性能、可观测性、运维与恢复

## 1. 测试分层

- Unit：纯 Domain/State/Policy/Parser。
- Contract：OpenAPI、Protobuf、WIT、C ABI、JSON Schema、Error/Event。
- Adapter Integration：真实 Lore public API / C API + 临时真实 Store。
- Host Conformance：平台文件、凭据、网络、执行器、线程、取消、任务生命周期。
- End-to-End：真实 Client + Lo Server + Lore backend + Bundle + Conflict。
- Fault Injection：进程终止、网络切断、磁盘满、权限撤销、CAS 竞争、DB 损坏、重复提交、代理超时。
- Security：Fuzz、Parser Hardening、Sandbox、权限绕过、Token/Device revoke、供应链和依赖审查。
- Performance：基准、资源预算、历史对照和回归门槛。

## 2. 证据要求

每条测试结果记录：Test ID、代码 Commit、Lore SHA、Toolchain Manifest、Platform/Device/OS、命令、开始/结束、退出码、日志/附件、预期/实际、状态。原始输出不能由模型总结替代。截图仅为辅助，不能替代可执行测试日志。

## 3. 性能基线

基于真实标准仓库和数据集建立历史基准与绝对上限，至少测：

- 命令延迟：启动、status no-op、status --scan、add、commit、diff、log、fetch、push、sync。
- Throughput：小文件数量、大文件/Fragment 数、并发 Session、传输速率、Bundle 速度。
- 资源：Peak/RSS Memory、CPU、磁盘 I/O、临时磁盘空间、网络字节数、移动端电量/温升。
- 可靠性：恢复耗时、重试次数、错误率、资源耗尽行为。

每个平台/数据规模定义独立门槛；不凭空统一一个适用于桌面/手机/WASM 的数值。Eco 默认，Balanced/Performance 可配置；限制全局资源池、任务优先级和按用户/Repo 配额。历史回归和绝对上限双门禁。

## 4. 可观测性

统一 Observability Layer：结构化日志、Metrics、Tracing、Event/Audit Records 与 Project/Task/Agent/WorkPackage/Operation/Commit 关联。日志分级留存；默认脱敏。Diagnostic Bundle 可导出平台/工具链/能力/状态/错误摘要，不含密钥、Token、文件内容或不必要个人路径。

Replay 只重放事件和状态观测，不自动重做副作用。Self-healing 只允许低风险、可确定、可回滚动作；高风险需要 Approval Gate。定期执行 Doctor/健康基线和维护任务。

## 5. Server 部署

- V0.1 原生二进制与 OCI 镜像；不强制 Kubernetes。
- 单节点运行，数据目录、配置、监听地址和证书显式管理。
- 默认 loopback；公网监听必须显式配置 TLS、认证、ACL、防火墙/反向代理安全。
- Control Plane 与 Data Plane 在逻辑上分离；反向代理需禁用流缓冲、配置合适的超时并保留 HTTP/2/SSE。
- 服务端 Doctor 检查版本、配置、存储、Lore backend、证书、Catalog、权限和恢复点。

## 6. Backup / DR

- 通过 Lore 正式 Snapshot/Backup API 获取 Lore 数据一致点；Lo SQLite/ Catalog/配置/审计状态独立快照。
- 由 Backup Manifest 将 Lore Snapshot、SQLite Snapshot、Schema/Server/Lore Version、Repo/Branch/Revision Identity、配置与校验 Hash 关联。
- 不能保证一致性时标记 Inconsistent，不得声称完整备份。
- 保留策略可配置；加密、校验、异地副本；删除旧备份前检查保留策略和最近成功恢复点。
- 恢复到隔离目录，验证内容、Ref、Identity、权限/策略映射和客户端读取，再受控切换。
- 分别定义 RPO/RTO 并真实演练；V0.1 不承诺零数据丢失。
- Upgrade 前检查兼容性、备份和迁移条件；Upgrade 后健康检查和数据验证。回退限制必须在执行前说明；迁移后已有新写入时不能简单回滚旧 Store。

## 7. 发布和供应链

依赖白名单、例外审批、SBOM、许可证/NOTICE、静态和动态依赖审查、WASM/容器依赖审查、锁文件、可复现构建或差异理由、构建证明、签名、漏洞扫描和发布审批。Release Artifact 必须可以追溯到 Source Commit、Lore SHA 和 Toolchain Manifest。
