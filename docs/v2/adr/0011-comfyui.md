# ADR-0011：ComfyUI 用 workflow 模板 + 标准 HTTP 协议

- 状态：接受
- 日期：2026-12-06

## 背景

本地出图/视频依赖 ComfyUI，但 v1 把 workflow、参数、模型名、轮询逻辑和 worker 耦合在一起。v2 需要协议适配层，同时不把具体工作流硬编码进代码。

## 决策

- `provider=comfyui` 的配置包含 `workflow`（ComfyUI API 格式 JSON）和 `base_url`。
- 网关按标准协议：
  1. `POST /prompt` 提交 workflow；
  2. 轮询 `GET /history/:prompt_id`；
  3. `GET /view` 下载输出。
- workflow 支持占位：`__PROMPT__`、`__NEGATIVE__`、`__SEED__`；递归替换 JSON 字符串。
- 输出 MIME 由文件名扩展名决定（png/jpg/webp/gif/mp4/webm）。
- `ModelGateway` 的 media 统一承载 image/video；provider 分发在 `CompositeGateway`。
- `ModelExecutor` 仍只允许 loopback，云端需要花费确认网关。

## 后果

- 更换 ComfyUI 工作流只改配置，不改 Rust 代码。
- 默认 workflow 为空且 `enabled=false`，不会误触发。
- 具体生产工作流和模型文件由用户/打包侧提供；测试用 mock ComfyUI 验证协议。
