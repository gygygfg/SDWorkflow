# ADR-0009：作业 worker 用执行器端口，默认不生成占位产物

- 状态：接受
- 日期：2026-12-06

## 背景

v1 的 worker 同时负责队列、ComfyUI、云端、重试、素材落库，和 HTTP/UI 耦合。v2 需要先固定队列和执行边界，同时不能在生产里伪造生成结果。

## 决策

- `JobRepo::claim_next` 原子领取最早 queued 作业，置 running、attempt+1、started_at。
- `JobWorker` 只做三件事：领取、调 `JobExecutor`、回写成功/失败/取消。
- `JobExecutor` 是 `sdw-app` 的端口；ComfyUI/云端适配器在 `sdw-adapters` 实现。
- 默认执行器是 `UnavailableExecutor`：明确失败并提示未配置模型，**不写占位文件**。
- 只有 `SDW_WORKER_AUTO=1` 才启动轮询，避免默认后台跑作业。

## 后果

- 队列语义可单测，不依赖模型。
- 真实模型接入只需替换执行器，不改 HTTP/UI。
- 在模型适配器接入前，开启 worker 会让作业明确失败；这是有意的诚实失败。
