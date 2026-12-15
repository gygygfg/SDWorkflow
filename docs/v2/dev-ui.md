# 本地 UI 测试页（100.* / Tailscale）

v1 的 `scripts/dev-8801.sh` 已按 v2 恢复：一个测试实例 + Vite 热更新 +
自动灌演示库，用于调 UI 和测试逻辑。**不要用于打包或验收。**

## 启动

```bash
scripts/dev-8801.sh                 # 默认监听 Tailscale 100.*，自动灌演示库
scripts/dev-8801.sh --fresh         # 清空 /tmp/opencode/sdw-ui-dev 再起
scripts/dev-8801.sh --no-seed       # 空库启动
scripts/dev-8801.sh --seed          # 重建同名演示工程
scripts/dev-8801.sh --host 127.0.0.1  # 只给本机浏览器
scripts/dev-8801.sh --stop          # 停止（PID 文件在测试 SDW_HOME 下）
```

启动后打印：

```text
热更新（推荐）：http://100.64.0.10:5173/
成品 8801    ：http://100.64.0.10:8801/ui/
```

- 前端：`http://<host>:5173/`，改 `ui/src/**` 即时 HMR；
- 成品：`http://<host>:8801/ui/`，由 `vite build --watch` 自动重建 `ui/dist`；
- 后端：`target/debug/sdwd`，监听 `SDW_ADDR=<host>:8801`，改 `crates/**/*.rs`
  后自动 `cargo build` 并重启（`--no-watch` 关闭）；
- 演示数据：`scripts/demo-seed.py` 用 ffmpeg 生成 4 图 / 2 视频 / 2 音频，
  通过正常导入接口入库，另建 2 条分支、3 条轨道时间轴、3D 白模、角色卡、
  工作流、审阅状态和 3 条作业（queued / succeeded / failed）。

## 安全边界

- `SDW_HOME` 必须在 `/tmp` 下（`demo-seed` 会清空同名工程；`--fresh` 清整库）；
- 测试实例加 `--insecure-lan`，监听的地址**无鉴权**；默认只绑 Tailscale 的
  `100.*` 地址，不要 `--host 0.0.0.0` 暴露到不可信网络；
- 默认 `--no-worker`：演示作业不会真的调模型/扣费。需要看 worker 行为时加
  `--worker`，并确认模型配置指向本地/测试环境；
- 演示素材是占位内容，不是模型生成，也不带演练标记用于验收。

## 与正式数据隔离

- 默认 `SDW_HOME=/tmp/opencode/sdw-ui-dev`，不碰安装版的
  `%LOCALAPPDATA%\SDWorkflow` 或本机正式数据；
- 正式服务端口 18765 / 安装版 8801 不会被占用（测试页用 8801/5173）。

## Playwright

UI 用例默认在 `ui/playwright.config.ts` 的 8911 测试实例上跑。调页面时可以让
Playwright 直接连测试页：

```bash
cd ui
npx playwright test --config=playwright.config.ts \
  # 或在临时配置里把 use.baseURL 改成 http://100.64.0.10:5173/
```

注意测试页的 `SDW_HOME` 和 Playwright 的独立测试库不是同一个；需要干净数据时
用 `scripts/dev-8801.sh --fresh` 重启。
