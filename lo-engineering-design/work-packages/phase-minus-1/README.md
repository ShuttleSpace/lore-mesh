# Phase -1 — Lore / Host / Bundle / CAS 技术可行性

## 执行顺序

```text
P-1-01 Lore Commit + Toolchain
        │
        ▼
P-1-02 Public API Inventory
   ┌────┼────────┐
   ▼    ▼        ▼
P-1-03 Store  P-1-05 Host
   │
   ▼
P-1-04 Fragment/CAS
   │
   ▼
P-1-06 Bundle
   └──────┬──────────────┐
          ▼              ▼
       P-1-07 Fault Injection
          │
          ▼
       P-1-08 Go / No-Go
```

实际 DAG 以每个 JSON 的 `depends_on` 为准。P-1-03 和 P-1-05 在 P-1-02 完成后可并行；P-1-04 依赖真实 Store；Bundle 依赖 Fragment/CAS 相关结果。

## 不可跳过的规则

- 固定 Lore SHA 之前，不做能力结论。
- 测试必须连接真实 Lore Store / 正式 API。
- Android 和 iOS 必须有真机证据；模拟器只作为补充。
- Bundle Clone 如果没有正式 Lore API，明确 DEFERRED。
- 任何 Private Store 操作、CAS 绕过、Mock 冒充真实设备或模型自报 PASS，直接 Gate Fail。
- P-1-08 必须由独立验证角色检查原始证据。

## 任务列表

| ID | 任务 | 依赖 | 初始状态 |
|---|---|---|---|
| P-1-01 | Lore 基线与工具链 | — | NOT_STARTED |
| P-1-02 | API 能力清单 | P-1-01 | NOT_STARTED |
| P-1-03 | Store 生命周期 | P-1-01/02 | NOT_STARTED |
| P-1-04 | Fragment / Link / CAS | P-1-01/02/03 | NOT_STARTED |
| P-1-05 | Desktop/Android/iOS Host Spike | P-1-01/02 | NOT_STARTED |
| P-1-06 | Bundle 闭环 | P-1-01/02/03/04 | NOT_STARTED |
| P-1-07 | 故障注入 | P-1-03/04/05/06 | NOT_STARTED |
| P-1-08 | Go/No-Go | 全部前置 | NOT_STARTED |

## Gate 产物

`docs/phase-minus-1/final/` 必须包含 `capability-matrix.json`、`go-no-go.md`、`adr-index.md`、`independent-review.md`、`phase-result.json` 和所有证据引用。未通过时只能进入 NEEDS_USER_INPUT/BLOCKED 状态，不得进入 Phase 0。
