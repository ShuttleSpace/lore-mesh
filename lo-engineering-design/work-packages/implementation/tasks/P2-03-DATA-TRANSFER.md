# P2-03-DATA-TRANSFER — Data Plane、Transfer Frame 与流控

- Phase：Phase 2  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Protocol/Transfer Lead  
- Depends On：P2-01-SERVER-CONTROL, P1-01-LORE-ADAPTER, P0-02  
- 初始状态：`NOT_STARTED`

## 目标

实现有界、可恢复、可授权的内容传输通道。

## 工作范围

- HTTP/2 gRPC streaming；Frame schema/protobuf。
- 短期 scoped Transfer Capability。
- Credit/Window、Backpressure、资源限额和公平调度。
- 状态区分 SENT/RECEIVED/HASH_VERIFIED/REGISTERED/REMOTE_CONFIRMED。
- Browser Fetch Streaming 作为独立能力，不强制 V0.1 Stable。

## 允许修改路径

- `crates/lo-sync-engine/**`
- `apps/lo-server/**`
- `contracts/protobuf/**`
- `contracts/frames/**`
- `tests/transfer/**`

## 禁止事项

- 无界内存 Buffer
- 绕过 Gateway 直接连接内部 Lore Endpoint
- 将 Frame 当作 Lore 私有编码

## 验收标准

- [ ] 流量窗口和最大负载强制生效。
- [ ] 断线后按 Frame/对象 ID 去重恢复。
- [ ] Transfer Capability 绑定 Subject/Repo/方向/大小/TTL/Operation。
- [ ] 只有远端确认才标记完成。

## 验证

- stream flow-control tests
- token-scope tests
- interrupted transfer tests
- memory budget tests

## 证据

- `transfer-protocol.md`
- `flow-control-test.log`
- `transfer-resume-report.md`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
