# ADR-0018：花费确认由程序估价 + 挂起网关

- 状态：接受
- 日期：2026-12-07

## 背景

Agent 现在可以调用云端模型。云端调用会产生真实费用，而 AGENTS 规则要求：

- 金额只能由 `config/pricing.yaml` / 程序估价计算；
- Agent 不能传金额，也不能自己确认；
- 超过阈值时由 `cost.rs` 挂起并弹窗，用户选择确认 / 改用本地 / 取消；
- 子 Agent 的花费请求同样走这个网关。

## 决策

- `sdw-domain::cost` 定义 `CostEstimate`、`CostItem`、`CostConfidence`、`CostDecision`。
  `needs_confirmation` 规则：
  - `free` 直接放行；
  - `fallback`（价格表查不到）一律确认；
  - `official` / `estimated` 超过阈值才确认。
- `CostService`（app）统一处理预算和挂起：`AgentService` 和 `ModelExecutor` 在每次云端
  调用前调用它，loopback 地址直接放行。
- 预算来自 `config/budget.yaml`（月度上限、单次上限）；已放行调用按程序估价写入
  `cost_usage`，按 UTC 自然月汇总；超过上限在调用前直接拒绝。
- `PricingEstimator`（adapters）读取 `config/pricing.yaml`：
  - 文本按 token；图片按张；视频支持固定档位/每秒/video token 公式；
  - 配置里的 provider 常常是 `openai_compatible`，所以先按 provider+model 精确匹配，
    再按 model 名跨供应商匹配并标记 `estimated`；
  - 都查不到用保守默认价（文本 0.02/次、图片 0.20/张、视频 3.00/条）。
- `CostHub`（adapters）是进程内队列：
  - `ask` 挂起当前任务，`pending` 给 UI 查询，`answer` 记录用户决策；
  - 多个付费调用排队，一次只弹一个；
  - 等待方断开（浏览器关闭/请求取消）时自动取消挂起项；
  - 通过 SSE `agent` topic 通知 UI 刷新。
- HTTP：`GET /api/v1/cost/pending`、`POST /api/v1/cost/:id/decision`。
  Agent 工具 schema 里没有金额、`confirm` 或花费决策工具。
- 前端 Agent 在对话请求挂起时轮询 pending，显示花费弹窗；确认后对话继续，
  取消/改用本地则请求以 `503 unavailable` 结束。

## 后果

- 云端 Agent/作业调用不再被一刀切拒绝；便宜调用直接执行，贵调用和未知价格必须用户确认。
- 预算在调用前拦截，已放行调用按估价记账；真实供应商账单对账后续再补。
- 挂起项不落库，daemon 重启即失效；重启后重新发起调用即可。
- 价格表和预算文件是唯一事实源，Agent/前端都不能写金额；更新价格/预算只需改 YAML。
