# `lo` Agent-Executable Engineering Package

**版本：** 1.0  
**日期：** 2026-12-20  
**用途：** 将既有 `LORE_MESH_SPEC_V2.1.md` 与第 1–57 轮已确认决策收敛为可执行工程基线、Phase -1 / Phase 0 工作包和 Agent 执行规则。

> 本包是工程实施包，不是“已完成实现”的声明。Lore API、跨平台 Host、Bundle、CAS 和故障恢复能力必须由 Phase -1 的真实代码与设备证据确认。

## 从哪里开始

1. 先读 [`AGENTS.md`](AGENTS.md)，了解 Agent 的权限、禁区和证据要求。
2. Phase -1 的执行入口是 [`EXECUTE-PHASE-MINUS-1.md`](EXECUTE-PHASE-MINUS-1.md)；不要跳过 Gate。
3. 读 [`docs/00-engineering-charter.md`](docs/00-engineering-charter.md)，确认规范优先级和 V0.1 边界。
4. 读 [`docs/01-decision-register.md`](docs/01-decision-register.md)，这是 57 轮决策的主题化汇总。
5. 读 [`docs/02-architecture.md`](docs/02-architecture.md)、[`docs/03-domain-state.md`](docs/03-domain-state.md)、[`docs/04-protocol-contracts.md`](docs/04-protocol-contracts.md)。
6. 严格按 [`work-packages/phase-minus-1/README.md`](work-packages/phase-minus-1/README.md) 执行 Phase -1。未通过 Phase -1 Go/No-Go，不得开始业务实现阶段。
7. Phase -1 通过后执行 [`EXECUTE-PHASE-0.md`](EXECUTE-PHASE-0.md) 和 [`work-packages/phase-0/README.md`](work-packages/phase-0/README.md)。
8. 后续实施次序见 [`roadmap/implementation-dag.json`](roadmap/implementation-dag.json)。正式 TypeScript 远端 API SDK 有独立 Work Package；Browser/WASM 本地 VCS 仍是独立 Spike。

## 规范文件

| 文件 | 用途 |
|---|---|
| `AGENTS.md` | 根级 Agent 规则和强制执行约束 |
| `docs/00-engineering-charter.md` | 产品范围、规范优先级、发布基线 |
| `docs/01-decision-register.md` | 决策合并登记簿 |
| `docs/02-architecture.md` | Monorepo、架构层、模块边界、依赖 DAG |
| `docs/03-domain-state.md` | Domain Model、强类型 ID、状态机、持久化和幂等 |
| `docs/04-protocol-contracts.md` | REST / gRPC / Frame / SSE、API 和版本兼容 |
| `docs/05-security-extensions.md` | 身份、授权、密钥、审计、插件信任与沙箱 |
| `docs/06-platform-release.md` | Desktop / Android / iOS / HarmonyOS / WASM 平台策略 |
| `docs/07-phases-and-gates.md` | Phase -1 到 V0.1 的阶段和 Gate |
| `docs/08-quality-operations.md` | 测试、性能、可观测性、备份和灾难恢复 |
| `docs/09-agent-execution.md` | Orchestrator / Executor / Work Package / Agent Loop |
| `docs/10-open-verifications.md` | 仍需实测确认的事项与 Go/No-Go 规则 |
| `docs/11-v2.1-reconciliation.md` | 原始 V2.1 与最终决策的差异处理 |
| `docs/12-requirement-traceability.md` | Requirement ID 到 Work Package 的追踪矩阵 |
| `contracts/requirements.json` | 机器可读需求索引 |
| `source/LORE_MESH_SPEC_V2.1.md` | 保留的原始 V2.1 基线，未做静默覆盖 |

## 当前状态

- **设计决策：** 第 1–57 轮均已由用户确认；本包不再开启新的 GrillMe 决策轮次。
- **工程证据：** 尚未执行 Phase -1，不得把任何 Lore API、平台或 Bundle 能力标记为 PASS。
- **下一步：** 将本目录放入 `lo` 仓库根目录或作为 Agent 输入，先执行 `P-1-01` 至 `P-1-08`。

## 规范优先级

见 `docs/00-engineering-charter.md`。简要规则：本包中的已确认决策覆盖 V2.1 中与之冲突的旧范围/计划；V2.1 中未冲突的产品语义继续有效；Lore 源码和实际测试证据决定能力事实，但 Agent 不得自行扩大产品范围或绕过安全约束。
