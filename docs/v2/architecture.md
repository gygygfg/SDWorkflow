# v2 架构

## 目标

- 严格前后端分离：前端只通过 `/api/v1` 通信，不引用后端源码；后端不写 UI 逻辑。
- 严格模块分离：领域、契约、存储、应用、适配器、传输各自独立。
- 契约单一事实源：DTO、错误码、事件、路由清单在 `sdw-contract`。
- OpenAPI 由 `utoipa` 生成，前端 TS 类型由 `openapi-typescript` 生成，生成物 diff 进 CI。
- 为后续模块化扩展留出固定位置：新增域、新增工具、新增适配器、新增事件都有模板。

## 分层

```text
┌──────────────────────────── UI (React/Vite) ────────────────────────────┐
│ app shell │ features/<domain> │ shared/api (client/generated) │ styles   │
└──────────────────────────────▲──────────────────────────────────────────┘
                               │ /api/v1 JSON + SSE
┌──────────────────────────────┴──────────────────────────────────────────┐
│ sdwd：唯一 transport + composition                                      │
│   http/{middleware,extractors,v1/<domain>}  main  bootstrap             │
├─────────────────────────────────────────────────────────────────────────┤
│ sdw-app：用例/服务层                                                     │
│   ProjectService / AssetService / JobService + ports                    │
├──────────────────────────────┬──────────────────────────────────────────┤
│ sdw-store：SQLite 仓储        │ sdw-adapters：事件总线/外部服务           │
├──────────────────────────────┴──────────────────────────────────────────┤
│ sdw-contract：DTO / 错误 / 分页 / 事件 / 路由清单                        │
│ sdw-domain：实体 + 纯规则，零 IO                                         │
└─────────────────────────────────────────────────────────────────────────┘
```

## 硬性依赖规则

| 规则 | 检查 |
|---|---|
| `sdw-domain` 不依赖 axum/reqwest/rusqlite | `scripts/check-arch.sh` |
| `sdw-app` 不依赖 axum/rusqlite | 同上 |
| 只有 `sdwd` 依赖 axum | 同上 |
| 只有 `sdw-store` 依赖 rusqlite | 同上 |
| `crates/sdwd/src/http` 不出现 SQL | 同上 |
| `ui/src` 只有 `shared/api/client.ts` 允许 `fetch(` | 同上 |
| 路由清单与实际 router 对账 | `crates/sdwd/tests/api.rs::every_contract_route_is_registered` |

## 请求流

```text
HTTP request
  → middleware::request_id        生成/回显 X-Request-Id
  → middleware::auth              Bearer / Cookie 校验
  → extractors (ApiJson/ApiQuery/IdPath)
  → http/v1/<domain>              DTO → app command
  → sdw-app Service               用例编排、发事件
  → sdw-store Repo                SQL
  → 返回 DTO → Data<T> / List<T> 统一信封
```

错误：

```text
DomainError / AppError
  → http::error::from_app
  → ApiError { code, message, details, request_id }
  → { "error": { ... } }
```

## 模块职责

| crate | 放什么 | 不放什么 |
|---|---|---|
| `sdw-domain` | 实体、ID、状态机、资源准入、纯规则 | HTTP、SQL、IO、序列化协议细节 |
| `sdw-contract` | 对外 DTO、错误码、分页、事件、路由清单 | 业务实现、axum、rusqlite |
| `sdw-app` | 用例、端口 trait、应用错误 | HTTP 类型、SQL、具体外部服务 |
| `sdw-store` | schema、迁移、仓储实现 | 业务规则、HTTP |
| `sdw-adapters` | 事件总线、ComfyUI/云模型/ASR/浏览器等适配器 | 领域规则、HTTP 路由 |
| `sdw-tools` | Agent 工具 schema、注册表、执行 | 直接写 SQL / 直接改 UI 状态 |
| `sdwd` | 组合根、HTTP、CLI、静态托管 | 业务规则、SQL |

## 作业 worker

- `JobRepo::claim_next` 原子领取最早 queued 作业并置 running。
- `JobWorker` 调 `JobExecutor` 端口，成功/失败/取消回写并推 `jobs` 事件。
- `ModelExecutor` 读 `models/text` / `models/image` / `models/video` 配置，只允许 loopback base_url；
  云端地址返回 Unavailable，避免绕过花费确认。
- 网关按 provider 分发：`openai_compatible`（chat/images）与 `comfyui`（workflow 提交/轮询/下载）。
- 生产执行器接 ComfyUI/云端后替换；默认自动启动 3 个并行 worker 消费队列，
  `SDW_WORKER_AUTO=0` 可关闭，`SDW_WORKER_CONCURRENCY` 可调整并发数。
- 批量媒体、矩阵节点与逐镜头分析拆成单次调用；远程路由直接并发，loopback 本地路由在
  `ScheduledModelGateway` 上共用单槽信号量依次执行。
- 批量媒体的花费按整单估价/确认、按调用记账；部分失败时只作废失败调用，已生成结果仍入库。

## 新增一个业务域

固定 6 步：

1. `sdw-domain`：实体/值对象/状态机 + 单测。
2. `sdw-contract`：DTO、错误码（如需）、路由清单。
3. `sdw-app`：Service + 端口 trait + 用例测试。
4. `sdw-store`：Repo 实现 + SQL 测试。
5. `sdwd/src/http/v1/<domain>.rs`：薄 handler + 集成测试。
6. `ui/src/features/<domain>/`：api/model/hooks/components + E2E。

## 新增一个外部适配器

1. 在 `sdw-app` 定义端口 trait（如 `ModelGateway`）。
2. 在 `sdw-adapters` 实现具体协议。
3. 在 `sdwd/src/bootstrap.rs` 注入。
4. 用 mock/fixture 测适配器，不在单测里打真实网络。

## 新增一个 Agent 工具

1. 在 `sdw-tools` 按工具族拆模块。
2. 工具 schema 与 handler 同文件，注册到 registry。
3. 成本、提问、子 Agent 通过端口走门禁，不自己确认金额。
4. 基线快照随工具面更新。

## 新增一个事件 topic

1. `sdw-domain/src/events.rs` 加 topic。
2. `sdw-app` 在用例成功后 `EventSink::publish`。
3. 前端 `shared/api/realtime.ts` 按 topic 失效对应 Query。
4. 契约测试/集成测试断言事件。

## 测试策略

- 领域：纯函数/状态机单测，边界值优先。
- 契约：序列化形状、错误码、路由清单唯一性。
- 仓储：内存 SQLite，CRUD、约束、级联、分页。
- 应用：fake repo/event sink，不碰网络和真实 DB。
- HTTP：`tower::ServiceExt::oneshot`，断言状态码、信封、错误形状、鉴权、SSE。
- 前端：TypeScript strict + Playwright E2E；后续加视觉基线。
- 架构：`scripts/check-arch.sh` + 路由对账。

## 旧代码策略

`legacy/`（已删除；以下描述的是历史用途，v1 代码只在 `master`）只用于：

- 查 v1 行为、接口、数据结构和算法输出；
- 对照迁移，不复制文件；
- 不在 workspace 中编译。

v2 的算法和结构必须重新实现，旧实现只作参考。
