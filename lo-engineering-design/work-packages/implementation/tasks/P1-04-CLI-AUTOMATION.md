# P1-04-CLI-AUTOMATION — CLI 命令、JSON/JSONL 与自动化契约

- Phase：Phase 1  
- 优先级：P1  
- 风险：MEDIUM  
- Owner Role：CLI Lead  
- Depends On：P1-02-LOCAL-VCS, P0-08  
- 初始状态：`NOT_STARTED`

## 目标

实现 `lo` CLI 的稳定命令层和机器自动化接口。

## 工作范围

- 高频顶层命令 + 管理分组命令。
- 统一参数、默认行为、--json/--jsonl、退出码和--non-interactive。
- 危险操作按风险显示 Preview/Dry Run/Confirm。
- Operation ID、进度事件、查询/取消/恢复入口。
- 可选轻量 TUI 只能调用同一 Use Case API。

## 允许修改路径

- `apps/lo-cli/**`
- `contracts/json-schema/cli/**`
- `tests/cli/**`
- `docs/cli/**`

## 禁止事项

- Agent 解析人类终端文本作为协议
- 默认自动确认危险操作
- 强行兼容未确认的 Git 参数/语义

## 验收标准

- [ ] CLI Conformance Suite 全绿。
- [ ] 非 TTY 无阻塞交互。
- [ ] 结构化输出字段和退出码版本化。
- [ ] Force 不绕过安全/权限/数据完整性检查。

## 验证

- CLI snapshot tests
- JSON Schema validation
- non-interactive tests
- exit-code compatibility tests

## 证据

- `cli-command-matrix.md`
- `cli-conformance.log`
- `json-schema-report.json`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
