# P3-02-DESKTOP — Desktop CLI / Core / SDK 发布集成

- Phase：Phase 3  
- 优先级：P0  
- 风险：HIGH  
- Owner Role：Desktop Platform Lead  
- Depends On：P3-01-C-ABI, P1-04-CLI-AUTOMATION, P2-04-SYNC-ENGINE  
- 初始状态：`NOT_STARTED`

## 目标

完成 Desktop 目标平台 Release Train 的真实 Host 集成和发行物。

## 工作范围

- Windows x64、macOS ARM64、Linux x64/ARM64 目标。
- 安装、升级、签名/公证、凭据、路径/大小写/文件锁、Doctor。
- 端到端 local VCS + Lo Server sync + Bundle + recovery。

## 允许修改路径

- `platforms/desktop/**`
- `apps/lo-cli/**`
- `bindings/c/**`
- `tools/release/**`
- `tests/platform/desktop/**`

## 禁止事项

- 未验证系统版本列为 Stable
- 破坏性升级数据不备份
- 将 Mock Store 当作真实 Lore Store

## 验收标准

- [ ] 每个标记 Stable 的 OS/Arch 均有真实测试证据。
- [ ] 安装升级和回滚/恢复策略可用。
- [ ] Desktop Release artifact 可追溯 Source/Lore/Toolchain/SBOM。

## 验证

- OS matrix integration tests
- package install/upgrade tests
- full E2E release tests

## 证据

- `desktop-matrix.json`
- `desktop-release-test.log`
- `artifact-provenance.json`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
