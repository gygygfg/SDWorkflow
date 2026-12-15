# ADR-0010：本地模型网关与执行器，云端走花费门禁

- 状态：接受
- 日期：2026-12-06

## 背景

v1 的模型调用散在 worker/api/handlers 里，provider 差异和业务逻辑混在一起。v2 需要可替换的模型网关，同时必须遵守“花费确认不能交给 Agent”的硬约束。

## 决策

- `ModelRouteResolver` 从配置解析 `models/text`、`models/image`，支持项目级覆盖。
- `ModelGateway` 端口实现 OpenAI-compatible `chat/completions` 与 `images/generations`（b64）。
- `ModelExecutor` 把配置路由 + 网关 + 素材入库串起来：
  - `text` 作业输出文本；
  - `image` 作业把生成字节导入 AssetService，输出 `asset_id/hash/mime`。
- **只允许 loopback base_url**（`127.0.0.1` / `localhost` / `::1`）。云端地址返回
  `Unavailable`，直到花费确认网关接入，避免自动扣费。
- 密钥只从 `api_key_env` 指定的环境变量读取，不落库、不回显、不进错误信息。
- 不生成占位图/视频；未配置或未启用时作业明确失败。

## 后果

- 本地 llama.cpp / 本地 OpenAI-compatible 服务可以直接接。
- 图像生成结果复用素材导入的哈希去重和内容寻址。
- 云端/视频/音频执行器后续通过新增网关/执行器实现，不需要改 HTTP/UI。
- 在花费确认网关完成前，云端模型不会被执行。
