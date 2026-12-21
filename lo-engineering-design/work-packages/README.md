# Work Package Index

每个工作包由同 ID 的 `.json` Manifest 和 `.md` 执行说明组成。JSON 是调度与门禁读取的机器权威；Markdown 用于 Agent 阅读。修改任务边界必须提交 ADR/任务变更，不得只改 Markdown。

| 目录 | 范围 | 任务数 |
|---|---|---:|
| `phase-minus-1/tasks/` | Lore/Host/Bundle/CAS 可行性 | 8 |
| `phase-0/tasks/` | 工程脚手架、Contracts、Domain、Host、SQLite、CI | 10 |
| `implementation/tasks/` | Phase 1–4 V0.1 实施 | 20 |

所有任务初始 `NOT_STARTED`。不存在任何已执行或已通过的测试结果。每次执行应复制/更新 Manifest 的运行状态或写入独立结果文件，保留原任务定义版本。

JSON 必须符合 `schemas/work-package.schema.json`；阶段结果符合 `schemas/phase-result.schema.json`；Evidence 符合 `schemas/evidence-record.schema.json`。
