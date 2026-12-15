# ADR-0014：OpenAPI + openapi-typescript 作为契约生成链路

- 状态：接受
- 日期：2026-12-07

## 背景

v2 的 Rust DTO 和前端 `types.ts` 之前是两套手写字段，容易出现漂移。需要一条可验证的生成链路。

## 决策

- 领域类型通过 optional feature `openapi` 派生 `utoipa::ToSchema`；ID 新类型手动实现
  `PartialSchema`，输出 `type: string`。
- `sdw-contract::openapi::document()`：
  - components 来自 utoipa；
  - paths 来自 `routes::inventory()`，`:id` 转成 `{id}`；
  - 运行时通过 `GET /api/v1/openapi.json` 返回。
- 前端：
  - `npm run gen:api` 导出 JSON，再跑 `openapi-typescript`；
  - `ui/src/shared/api/types.ts` 只做 `components['schemas'][...]` 别名；
  - `Job/Config` 里是动态 `Value`，用 `Omit + unknown` 放宽，避免生成出 `Record<string, never>`。
- `scripts/check-api.sh` 重新生成并检查 diff，接入 `scripts/check.sh`。

## 后果

- 前后端字段以 Rust DTO 为唯一事实源。
- 加字段/改类型后，生成物 diff 会失败，必须显式提交。
- 路径级 request/response schema 目前只到 components/path 级别，后续可逐步给操作补 schema；
  这不影响 TS 组件类型。
