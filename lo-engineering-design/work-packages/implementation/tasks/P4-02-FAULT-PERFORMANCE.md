# P4-02-FAULT-PERFORMANCE — 故障注入、耐久性和性能门槛

- Phase：Phase 4  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Reliability/Performance Lead  
- Depends On：P1-05-LOCAL-RECOVERY, P2-04-SYNC-ENGINE, P2-05-BUNDLE-V1, P3-02-DESKTOP, P3-03-IOS, P3-04-ANDROID  
- 初始状态：`NOT_STARTED`

## 目标

建立并通过 V0.1 真实平台性能/耐久性门禁。

## 工作范围

- 基准仓库与数据集；绝对阈值和历史回归阈值。
- Latency/Throughput/Memory/CPU/Disk/Network/Battery/Recovery。
- 进程中断、网络、磁盘满、授权撤销、CAS 竞争重复运行。
- Eco 默认与资源预算/公平调度测试。

## 允许修改路径

- `tests/performance/**`
- `tests/fault-injection/**`
- `tools/benchmarks/**`
- `docs/quality/**`

## 禁止事项

- 凭空设统一跨平台数值
- 删除失败日志掩盖故障
- 在不兼容设备上宣称 Stable

## 验收标准

- [ ] Desktop/Android/iOS 各自有标准设备和数据集。
- [ ] 每个门槛有历史基线和可测绝对上限。
- [ ] 关键恢复场景重复运行通过。
- [ ] 回归超限会阻止合并/发布。

## 验证

- benchmark suite on declared devices
- fault recovery matrix
- resource budget tests

## 证据

- `performance-baseline.json`
- `fault-injection-summary.csv`
- `recovery-drill.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
