# ADR-0008：提示词编译用 IR + provider renderer

- 状态：接受
- 日期：2026-12-06

## 背景

v1 的提示词编译和 provider 参数、工作流、时间轴耦合，测试只能覆盖到最终字符串，无法复用。v2 要重写算法，先要有稳定的中间表示。

## 决策

- 领域层 `PromptPlan` IR：section 顺序固定，输出 `positive` / `negative` / `sections` / `truncated`。
- provider 只做渲染：`h3_local`、`comfy`、`seedance`、`generic`。
- 编译是纯函数，不读数据库、不调模型、不含时间戳/随机数。
- `max_chars` 按字符边界截断并标记 `truncated`。
- 负面词去重后追加 provider 默认负面。
- HTTP `POST /api/v1/prompts/compile` 只做 DTO 转换。

## 后果

- 提示词输出可做 golden 测试和确定性回归。
- 新增 provider 只加 renderer，不改业务字段。
- 后续 worker 直接复用 `PromptPlan`，不需要把提示词逻辑塞进 HTTP/适配器。
