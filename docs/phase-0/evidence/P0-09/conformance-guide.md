# Unified Conformance Kit Guide (P0-09)

Phase 0 的统一测试基座位于 `crates/lo-testkit/`、`tests/conformance/` 与 `tests/fixtures/`。
它把 Domain、Host、SDK、Storage 的契约用例放进同一套 Evidence Record 输出，并明确区分
**MOCK**（可重复的本地契约验证）与 **REAL**（真实 Lore/设备环境，Phase 0 仅占位 `NOT_RUN`）。

## 运行

```bash
./tools/lo-dev test-conformance
# 等价于：
python3 tests/conformance/run.py
python3 tests/conformance/test_evidence_schema.py
```

`run.py` 会构建 `lo-conformance`，设置 `LO_GIT_COMMIT`、`LO_TOOLCHAIN`、`LO_LORE_SHA`
（来源于 `docs/phase-minus-1/lore-baseline/lore-commit.txt`），运行契约用例并校验：

- 四个 MOCK 契约用例均为 `PASS`：`domain-task-contract`、`host-capability-contract`、
  `sdk-task-handle-contract`、`storage-idempotency-contract`；
- REAL 环境记录只能为 `NOT_RUN`，禁止把 Mock 标成真实 Lore/设备 PASS；
- 每条记录包含 commit、toolchain、Lore SHA、runner 版本、时间、结果和 artifacts；
- 故障注入（网络/文件系统/进程）两次运行输出一致、可清理，且不残留临时目录。

## 目录

| 路径 | 用途 |
|------|------|
| `schemas/evidence-record.schema.json` | Evidence Record JSON Schema（draft-07） |
| `tests/fixtures/*.json` | repo/revision/fragment/link/bundle 固定夹具 |
| `crates/lo-testkit/src/lib.rs` | Evidence 类型、契约用例、故障注入 harness、RAII 清理 |
| `crates/lo-testkit/src/main.rs` | `lo-conformance` runner CLI（`--suite`、`--kind`、`--fault-demo`） |
| `tests/conformance/run.py` | 统一 runner 与追溯字段检查 |
| `tests/conformance/test_evidence_schema.py` | Schema 正向/反向校验测试 |
| `tests/conformance/results/latest.jsonl` | 最近一次运行的 Evidence Records |
| `tools/lo-dev` | 稳定入口 `test-conformance` |

## 故障注入

`lo-testkit` 定义了 `Clock`、`NetworkFault`、`FilesystemFault`、`ProcessFault` 接口与
`FaultHarness` 确定性实现。默认场景在第一次网络请求后失败、第一次文件写入后磁盘满、
第二次进程操作时被杀死，随后执行清理。`--fault-demo` 输出固定 JSON，用于验证**可重复**
和**可清理**。临时目录由 `CleanupDir` RAII guard 删除。

## 可追溯性

每条 Evidence Record 含 `commit`、`toolchain`、`lore_sha`、`runner_version`、`started_at`、
`duration_ms` 与 `artifacts`（path + sha256）。Phase 0 的 REAL 记录只是 `NOT_RUN` 占位，
真实设备/Lore 验证必须等获得对应授权与真实环境后单独运行并归档，不得覆盖或伪造 Mock 结果。

## Fixtures

`tests/fixtures/{repo,revisions,fragments,links,bundle}.json` 是确定性测试数据；
`docs/phase-0/evidence/P0-09/fixture-catalog.json` 记录每个夹具的相对路径、SHA-256 和字节数，
`run.py` 会在目录存在时校验哈希。夹具不包含真实用户资料或生产凭据。
