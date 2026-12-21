# P2-06-CONFLICT-SESSION — Conflict Session、Asset Group 与 Resolver 边界

- Phase：Phase 2  
- 优先级：P1  
- 风险：HIGH  
- Owner Role：Conflict/Extension Lead  
- Depends On：P1-02-LOCAL-VCS, P2-04-SYNC-ENGINE  
- 初始状态：`NOT_STARTED`

## 目标

实现可持久恢复的冲突会话与二进制/资产组安全决策。

## 工作范围

- 分类内容/删除修改/路径碰撞/Link/Asset Group 冲突。
- Base/Ours/Theirs 候选隔离、来源与 Revision 记录。
- Resolver 产候选，Validator 校验，授权主体接受，Host 执行 Stage/Merge/CAS。
- 保存 Policy Hash、Validator Version/Config 和审批。
- V0.1 只内置 Provider/Validator，不自动安装第三方插件。

## 允许修改路径

- `crates/lo-diff-core/**`
- `crates/lo-merge-core/**`
- `crates/lo-extension-api/**`
- `crates/lo-extension-runtime/**`
- `tests/conflict/**`

## 禁止事项

- 插件直接写 Lore Store
- 未通过 Validator 的 Mixed Merge
- 无法识别时自动猜测语义

## 验收标准

- [ ] 冲突 Session 可恢复且并发决策版本化。
- [ ] 验证/接受/授权/发布独立。
- [ ] 二进制默认完整版本选择。
- [ ] Asset Group 混合选择仅经可信 Validator 和显式审批。

## 验证

- conflict session tests
- binary asset group tests
- validator failure tests
- CAS revalidation tests

## 证据

- `conflict-session-schema.md`
- `conflict-conformance.log`
- `asset-group-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
