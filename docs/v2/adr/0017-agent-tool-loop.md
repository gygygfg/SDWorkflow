# ADR-0017：Agent 对话走服务端工具循环

- 状态：接受
- 日期：2026-12-07

## 背景

Agent 是产品的差异点，但它直接接触模型、工具和用户数据，风险最高。v1 把模型调用、
工具执行和界面状态混在一起，难以测试，也不容易保证“删除/花费”这类操作不被模型触发。

## 决策

- `sdw-domain::agent` 只定义会话、消息、`ToolCall` / `ToolSpec` 值对象，零 IO。
- `sdw-app` 定义 `AgentRepo`、`AgentModel`、`AgentRouteResolver`、`ToolExecutor` 端口，
  并实现 `AgentService`：
  1. 落库用户消息；
  2. 组装 system + 历史消息；
  3. 调模型；
  4. 有工具调用就执行并落库 `tool` 消息；
  5. 工具循环不设固定轮数上限；模型不再请求工具时结束，最终回答落库。
- `sdw-tools` 提供工具注册表，只暴露读和安全的创建操作。删除/归档/审阅/花费确认
  不进入工具 schema。
- `sdw-adapters::OpenAiGateway` 实现 OpenAI `tools` / `tool_calls` / `tool` 消息协议；
  `CompositeGateway` 把 ComfyUI 的对话请求明确拒绝。
- 安全边界复用作业执行器的 loopback 检查：云端模型在花费确认网关接入前返回
  `503 unavailable`，不会静默产生费用。
- 工具执行失败以 `{"error": "..."}` 回灌模型，不中断整轮对话；模型调用失败才返回错误。
- 会话/消息持久化到 `agent_session` / `agent_message`，事件 topic 为 `agent`。

## 后果

- 对话链路可以端到端测试：脚本化模型 + fake 工具 + 内存仓储，以及 mock OpenAI HTTP。
- 新增工具只需要改 `sdw-tools`，`sdw-app` 和 HTTP 层不动。
- 子 Agent、上下文压缩、成本门禁、工具审批后续在 `AgentService` 外层扩展。
- 上下文当前按 24k 字符预算做确定性裁剪：只丢弃完整用户轮次，保留 tool_calls/tool
  结果配对；模型摘要压缩和子 Agent 仍未实现。
