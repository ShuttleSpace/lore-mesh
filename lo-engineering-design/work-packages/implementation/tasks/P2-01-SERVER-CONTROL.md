# P2-01-SERVER-CONTROL — Lo Server Gateway 与 Control Plane

- Phase：Phase 2  
- 优先级：P0  
- 风险：CRITICAL  
- Owner Role：Server Architect  
- Depends On：P1-01-LORE-ADAPTER, P0-02  
- 初始状态：`NOT_STARTED`

## 目标

实现单节点 Lo Server 的统一对外入口与 REST/JSON 控制面。

## 工作范围

- Gateway、Application Services、OpenAPI、错误、认证中间件。
- 默认安全监听，显式公网绑定/TLS/反向代理信任配置。
- lo server init/start/stop/status/logs/doctor/run --foreground。
- 不直接向客户端暴露 Lore Server 后端。

## 允许修改路径

- `apps/lo-server/**`
- `crates/lo-server-*/**`
- `contracts/openapi/**`
- `tests/server/control/**`

## 禁止事项

- HA/多节点共识
- 直接暴露私有 Lore 服务端口
- 未经授权的公网监听

## 验收标准

- [ ] 真实 Lo Server 进程可启动并提供已定义 API。
- [ ] OpenAPI 与实现一致。
- [ ] 反向代理/SSE/HTTP2 行为有测试。
- [ ] 服务端无后台 Mesh 复制调度。

## 验证

- OpenAPI validation
- server lifecycle integration tests
- proxy/host header tests
- TLS tests

## 证据

- `server-control-api.yaml`
- `server-lifecycle.log`
- `gateway-security-test.log`

## 阻塞规则

Do all safe independent work. Record exact missing API/credential/device/policy evidence and mark BLOCKED or NEEDS_USER_INPUT. Do not use private Lore APIs or relax security to pass tests.
