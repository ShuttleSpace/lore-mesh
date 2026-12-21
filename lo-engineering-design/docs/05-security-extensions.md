# 05 — 身份、安全、审计与扩展系统

## 1. 身份和认证

- IdP 可插拔；优先 OIDC/标准身份提供方与独立管理入口。
- 身份映射键为稳定 `Issuer + Subject`，Email 仅为可变展示属性。
- CLI/Device 使用标准授权流程；Access Token 短期有效；Refresh Token 轮换并检测 Token Family 重放。
- Service Account 与人类身份分离；敏感操作要求在线重新授权/撤销检查。
- Org/Team/User/ServiceAccount/Device/Repo/Branch 资源层级采用服务端权威授权。

## 2. 设备信任

- 设备本地生成密钥对，用户授权 Pairing；组织可配置管理员审批。
- 设备状态有 Active / Pending / Revoked / Compromised 等明确转换与审计。
- 撤销在敏感操作和 Ref CAS 前检查。撤销后不允许继续发布；不可变孤儿 Fragment 保留给 Lore GC 管理。
- BYOD 撤销不承诺远程擦除；企业托管设备可删除本地缓存/数据密钥，但离线设备无法保证立即擦除。

## 3. 密钥域

独立管理以下 Key Domain，不可混用：

- Device Authentication Key
- User Signing Key
- Organization Trust Root
- Repository Data Key
- Bundle Signing Key

密钥轮换区分 Rewrap 与 Re-encrypt；撤销、恢复、管理员门限、个人恢复和操作审计分开设计。V0.1 默认 Server-managed encryption；E2EE 不属于 V0.1，除非之后专门设计客户端恢复、密钥托管和多设备同步方案。

## 4. 分支保护和发布审批

- RBAC + 资源级权限；角色权限可以叠加 Repo/Branch/Operation Scope。
- 分支保护支持禁止直接发布、禁止强制更新、要求验证证明、审批数、审批者角色和受保护操作。
- 策略有版本、变更者、时间、作用范围和生效记录。
- Approval 绑定具体 Revision、目标 Ref、策略版本和有效期；任一关键输入变化必须重新审批。
- 发布必须在服务端重新检查认证、授权、撤销、策略版本、审批和 CAS Token。
- CAS 竞争失败保留已上传内容和操作结果，重新读取 Head 后由用户/策略决定后续动作。

## 5. 审计

- 客户端本地重要事件使用追加式 Hash Chain 与设备签名；服务端独立保存确认后的审计账本。
- 客户端自报事件不能作为服务端权威事实；服务端记录 Actor、Subject、Device、Operation、Resource、Policy Version、Result、Trace ID 和时间。
- 关键事件至少包括管理员角色/ACL/密钥恢复/设备撤销/插件信任变更/受保护分支发布。
- 关键事件审计不可用时必须阻止操作，或使用明确批准的签名本地审计流程；普通诊断/性能事件可 Best Effort。
- 审计不能记录凭据、私钥、文件内容和不必要的个人路径。

## 6. 插件与扩展

### 6.1 ABI 与运行方式

- WIT / Component Model 是规范化扩展 ABI。
- 内置 Rust 扩展可在进程内，但受同一 Core 安全审查。
- 第三方 WASM Component 运行于 Sandbox。
- 第三方 Native Plugin 使用独立外部进程 + OS Sandbox，不允许随意加载第三方动态库进入 Core。
- 平台 Native Adapter 是官方维护的 Host Adapter，不是免权限插件通道。

### 6.2 能力拆分

- `FormatDetector`
- `AssetInspector`
- `DiffProvider`
- `AssetGroupValidator`
- `MergeResolver`
- `WorkspaceAction`

### 6.3 最小权限

默认只读、无网络、无凭据、无其他 Repo 访问、无工作区写入。每项能力单独授权 Repo/Branch/Path/Operation/Host/Resource Budget。Validator 不得因“验证通过”直接发布或接受 Merge；Resolver 只返回候选。

### 6.4 信任和发布

Trust Tier：Built-in、Verified、User-Trusted、Untrusted。Untrusted 必须 Sandbox，不能成为受保护 Branch Merge 的授权来源。Registry 可有 Public/Private/Local，但 V0.1 不自动拉取、安装或执行第三方扩展。Lock 记录精确 Version、Hash、ABI Range、Signer。撤销/漏洞事件使相关 Plugin 标记 REVOKED/COMPROMISED/VULNERABLE，并阻断未来安装和执行；历史操作进入 NEEDS_REVALIDATION，不自动改写 Revision。

## 7. Agent 执行安全

- 优先 OS Native Sandbox；若能力不支持，必须显式降级并限制可执行任务，不可静默放宽。
- 每个 Agent/Task 有 Trust Level、Capability Manifest、Risk Level、Resource Budget、Egress Policy 和 Command Policy。
- 数据与指令分离；仓库文件、网页、日志和插件输出不可作为系统指令。调用工具前验证参数、路径和策略。
- Credential Broker 注入短期凭据；Secret 不进入模型上下文、环境快照或日志。
- 变更隔离在独立 Worktree/分支；自动门禁通过后由独立验证角色审查。
- 统一 Kill Switch 和 Incident State Machine；停止新任务后先确认所有在途副作用状态。
