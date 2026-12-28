# SDWorkflow v2

Windows 单机 AI 短剧生产工具的 **v2 全量重写分支**。

- 旧实现只保留在 `master` 分支；本分支的 `legacy/` 已删除（对照完成）。
- v2 不复用旧数据库、旧工程文件和旧 HTTP 路由；前后端通过 `/api/v1` 契约通信。
- 视觉和交互目标保持与 v1 一致，但前端目录、数据层和组件结构全部重写。

## 当前状态（M1 walking skeleton）

已经跑通：

- 新的 Cargo workspace 分层：`sdw-domain` / `sdw-contract` / `sdw-store` / `sdw-app` / `sdw-adapters` / `sdw-tools` / `sdwd`
- `/api/v1/health`、`/health`
- 设备 token 鉴权（`SDW_TOKEN`，Bearer 或 `sdw_token` Cookie）
- 工程 CRUD、素材列表/导入/文件读取（哈希去重、本地存储）、作业创建/领取/完成/失败
- 统一配置：全局/工程作用域、revision、版本历史
- 时间轴（仿 Premiere Pro）：选择/剃刀工具、吸附、跨轨移动、拖曳修剪、分割、复制/粘贴/副本、波纹删除、轨道锁定/静音/显隐、片段启用/停用、倍速/音量/淡入淡出/转场/叠加变换、撤销重做与 PR 快捷键；revision 乐观并发、保存/重载
- 提示词编译：`PromptPlan` IR、provider renderer、确定性输出、前端预览；角色卡/20 张风格卡注入
- 作业 worker：原子领取、执行器端口、成功/失败/取消回写；全局任务队列按工程分组 + 批量取消；默认不启用真实模型
- 模型路由：配置优先级（默认 → 全局 → 工程）+ 供应商状态（key 只回显有无/打码前缀）+ 阿里百炼/火山引擎方舟/MiniMax/DeepSeek 四家供应商目录、自动拉取并缓存模型列表与类型/调用方式识别（供应商页模型列表默认折叠，不展示系统自动配置的文本/图片等角色卡片） + 内置 ComfyUI 工作流目录（v1 迁入）+ 本地 OpenAI-compatible text/image/video（同步 + 异步 Sora）/TTS/ASR 转写/字幕回填、VLM 视觉分析/视频逐镜头描述/图片局部重绘、素材源目录/搜索、3D 白模（含 AI 生成）+ ComfyUI workflow（image/video/audio）；云端作业/Agent 调用统一走花费与预算门禁
- 生产配方库：从 `rea-video` 与 `opentv` 吸收证据优先拉片、11 类制作方式、短剧/漫剧/商业 UGC/反应节奏 SOP、镜头焦段、9:16 安全区、对白语速和时长审计；启动期校验 7 条配方并绑定 5 条内置 DAG 工作流，Agent 可用只读 `workspace action=production_playbook` 查询（见 [production-playbooks.md](docs/v2/production-playbooks.md)）
- 本地模型部署：`config/models.lock.yaml` 清单；`sdwd models list/status/plan/install/verify`；ModelScope 优先 → hf-mirror 回落、`.part` 续传、size+sha256 校验、离线 `--file` 导入；HTTP 只读 `/api/v1/models` + 配置页只读面板；图生图默认 `models/image_edit` 走本地 ComfyUI `sd15_i2i`（`sd15-emaonly`），本地不可用时回退云端
- 素材：上传/入库体检/缩略图、原文件名 `name` 标签、按名称/类型/审阅/体检/缺失搜索筛选、回收站/恢复/彻底删除（用户确认）；标签追加/移除（removed_at）、前端 chips
- 审阅：通过/打回/修改写入 `review=...` 标签 + review_note 记录 + 批量审阅/汇总计数 + 前端操作
- OpenAPI/TS 契约生成：Rust DTO → `/api/v1/openapi.json` → 前端类型别名，生成物 diff 门禁
- 工程分支：每工程默认 `main`、新建/切换/按分支隔离时间轴 revision；前端时间轴分支条；素材仍是工程级共享
- 工程打包：`.sdwpack` v2（manifest + 素材文件 + 每分支时间轴）、兼容 v1 导入、下载、导入（新工程 + 素材重建 + 分支/时间轴重映射）、逐项校验、前端入口
- 导出 MP4：时间轴图片/视频 clip + 转场（xfade）+ 叠加轨画中画 + 音频混音 + 字幕烧录 + 导出前检查 → ffmpeg H.264/AAC、按当前分支导出、导出记录带 `branch_id`、下载、前端入口
- Agent 会话/消息持久化 + OpenAI tool calling + 工具调用循环 + 24k 字符历史裁剪 + 模型摘要压缩；前端 Agent 会话/消息/工具调用/输入；内置 5 个身份（通用助手/编剧/导演/提示词工程师/素材审片）开箱即用、可切换，无需配置
- Agent 工具面：当前工程内的素材/作业/时间轴/配置/提示词（只读查询 + 受控创建/模型配置；工程管理、删除/归档/审阅/花费确认不暴露）+ `agent_subtask` 子 Agent（深度上限 2）+ 可配置工具调用审批（`agent/approval`）
- 花费确认网关：`config/pricing.yaml` 程序估价、阈值/保守价、挂起排队、SSE + 前端弹窗、确认/改用本地/取消；`config/budget.yaml` 月度/单次预算与 `cost_usage` 记账；真实 token/秒/字符回写 + `/cost/usage` 对账面板 + 供应商账单导入/差额对账
- Windows 桌面端：`SDWorkflow.exe`（Rune 原生界面）+ `sdwd --service` 独立后台服务；
  Windows WebView2 桌面壳已移除，`sdwd.exe` 只承担服务/CLI。`--lan`、单实例、系统托盘
  （默认关窗继续后台运行，可在配置切换为退出进程）
- Rune 原生桌面端（`crates/sdw-desktop`）：Windows 安装包默认入口 `SDWorkflow.exe`；
  原生 GPU 渲染九个工作台、V1 色板 + 紫色副强调、品牌徽标/字标 S 蓝 D 紫、右侧 Agent 栏、
  状态栏版本号；直接连接 `sdwd --service` 的 `/api/v1`；原生 P 图画布（画笔/橡皮/直线/矩形/
  椭圆/模糊/填充/吸管/文字/裁剪、调色/翻转/旋转、导出 PNG 与分层 PSD）、时间轴剃刀/吸附/
  波纹删除/轨道锁定静音显隐/复制粘贴/速度音量淡入淡出/转场/保存、原生 3D 白模投影视口、
  工作流 DAG 画布、提示词编译表单、平台发布表单、Adobe 导入/导出对话框；使用 Rune headless
  `Runtime` 与真实服务测试（`cargo test -p sdw-desktop`），见
  [docs/v2/rune-desktop.md](docs/v2/rune-desktop.md)
- Android Rune 原生客户端：保留扫码/配对码/P2P/局域网连接，连接成功后直接进入共享 Rune 界面，
  窄屏按安全区上下堆叠，视频预览走 Android MediaCodec，任务完成/失败/自动检查有系统通知
  （后台用前台服务继续监听，点击通知跳转对应素材/任务），release 自签 APK
- 手机配对：自签 CA 指纹二维码 + 一次性 6 位配对码（10 分钟、一次性、只留最近 5 个）、设备 token 只存 SHA-256、列表打码前缀、撤销立即 401；没有 CA 指纹时拒绝出码；P2P 仅如实返回未启用
- 真机验收：Windows Rune 原生 UI（UIAutomation：九个工作台/Agent/托盘/单实例/关窗后台+再次打开恢复/缺省骨架/真实上传与拖放/签名校验/`SDW_TOKEN` 回环 Cookie/启动失败诊断/运行中覆盖安装/65MB 413/自动更新真实静默安装）、Android 模拟器/真机脚本（非法地址 + `ui_ready` + 截图）
- Authenticode 签名流水线：`sign-pe.sh` + `SDW_CODESIGN_PFX`/`CERT+KEY`，拒绝 TLS 证书；测试自签名在 VM 里 `Get-AuthenticodeSignature = Valid`
- 自动更新：清单 + Ed25519 验签 + SHA-256 + Windows Authenticode（`WinVerifyTrust`，可固定证书指纹）、`sdwd update check/apply`、`/api/v1/update/*`、配置页更新面板；Windows 静默安装（见 [updates.md](docs/v2/updates.md)）
- 日志/诊断：`logs/sdwd.log` JSONL + 5MB×3 轮转、慢请求/5xx、panic→JSON 500、优雅退出、诊断 API 与配置页诊断面板（见 [diagnostics.md](docs/v2/diagnostics.md)）
- Adobe 工程：PSD 原生分层读写（P 图往返）、Premiere `.prproj` 只读导入 + FCP7 XML/EDL 导出、Animate `.fla` 位图帧读写；素材/工程文件可直接拖进窗口（见 [adobe.md](docs/v2/adobe.md)）
- 本地 UI 测试页：`scripts/dev-8801.sh`（默认 Tailscale 100.*、Vite HMR + `vite build --watch`、ffmpeg 演示库、后端源码变化自动重启；见 [dev-ui.md](docs/v2/dev-ui.md)）
- 素材缩略图：JPEG 缓存、只缩不放、前端列表使用缩略图
- 统一错误形状、请求 ID、cursor 分页、SSE 失效事件
- 新 React 前端骨架：工程列表/详情、素材导入/预览/标签/审阅、时间轴、作业队列、提示词、工作流、平台、配置页、Agent、打包/导出
- 平台：抖音/快手/小红书/红果配置目录；本机 Chrome/Edge 人工扫码登录 + profile 复用；
  发布走作业队列（`JobKind::Other`），遇到验证码/二次确认返回 `needs_user_action`；
  作品/指标优先解析平台接口响应、回退 DOM，缺失指标保持 `null`。
  **所有平台都还没用真实账号验收**，接口/界面按 `unverified` 如实标记。
- 手机配对：一次性配对码 + 二维码（只有 CA 指纹 + 局域网 HTTPS 才出码）、设备 token
  （只存 SHA-256、列表只回显打码前缀、撤销后立即 401）；公网 P2P 未实现，接口如实返回未启用。
- 646 个 Rust 测试、37 个 Playwright E2E

## 目录

```text
crates/
  sdw-domain/       实体、ID、纯规则（阶段、配额、素材、作业）
  sdw-contract/     DTO、错误码、分页、SSE 事件、路由清单
  sdw-store/        SQLite schema、迁移、仓储实现
  sdw-app/          用例/服务层 + 端口 trait
  sdw-adapters/     事件总线等基础设施
  sdw-tools/        Agent 工具面：schema + 注册表 + 执行
  sdwd/             HTTP transport、CLI、组合根
ui/                 新前端（React + Vite + TanStack Query）
docs/v2/            架构、API、数据模型、算法、路线图、ADR
```

依赖方向：

```text
sdwd → sdw-tools → sdw-app → sdw-domain
sdwd → sdw-app
sdw-store / sdw-adapters 实现 sdw-app 的端口
sdw-contract 只依赖 serde + sdw-domain 的 ID/枚举
```

## 开发

```bash
# 后端测试
cargo test --workspace

# 启动后端（默认 127.0.0.1:18765，数据库在 $SDW_HOME/sdw.db）
cargo run -p sdwd

# 前端依赖与构建
cd ui
npm install
npm run gen:api   # Rust DTO → OpenAPI → TS 类型
npm run build
npm run dev      # 开发页，/api 代理到 18765

# 本地模型：清单 / 下载安装 / 体检（不会自动触发，生产仍用真实权重）
target/debug/sdwd models list --preset h3
target/debug/sdwd models plan --preset h3
target/debug/sdwd models install --preset h3
target/debug/sdwd models install --id sd15-emaonly   # 图生图默认本地模型（sd15_i2i）
target/debug/sdwd models install --id face-mediapipe # 本地改图人脸锁定检测（未装时自动退回普通改图）
target/debug/sdwd models install --id h3-fl2va-int8 --file /data/weights/h3.safetensors
target/debug/sdwd models verify
target/debug/sdwd models status

# Windows 安装包（需要 mingw-w64 + NSIS + Windows target）
scripts/windows/build-windows.sh --skip-ui

# Android release APK（需要 Android SDK 34 + Build-Tools 35 + NDK + Rust Android target + JDK 17）
scripts/android/build-apk.sh

# 一键打 Windows + Android；Windows 包默认自动发布到更新站点
scripts/build-installers.sh --skip-ui
scripts/build-installers.sh --windows-only --skip-ui --notes "本次更新内容"
scripts/build-installers.sh --windows-only --skip-ui --no-publish   # 只打包不发布
```

自动发布需要仓库 `.env` 配置 `SDW_UPDATE_URL_BASE`（或 `SDW_UPDATE_URL`）、
`SDW_CODESIGN_PFX` / `SDW_CODESIGN_CERT` + `SDW_CODESIGN_KEY`、
`SDW_UPDATE_SIGNING_KEY`、`SDW_UPDATE_PUBKEY_FILE`；发布站点目录由
`SDW_UPDATE_SITE` 指定（默认 `/srv/sdw-update`）。缺少更新地址时会跳过发布并提示。


> **敏感配置统一放在仓库根目录 `.env`**（已被 `.gitignore` 排除，模板见 `.env.example`）：
> 模型供应商 key/base URL、自动更新与日志上传地址、公网域名/IP、中转 enrollment token、
> TLS 证书路径、桌面签名等都不要写进代码、脚本、文档或配置模板。`sdwd` 启动时会自动加载
> 当前工作目录/exe 同目录的 `.env`；打包脚本会把运行时需要的变量写入安装包的 `.env`。

环境变量：

| 变量 | 默认 | 说明 |
|---|---|---|
| `SDW_HOME` | `.sdw`（Windows 安装版为 `%LOCALAPPDATA%\SDWorkflow`） | 数据库与运行数据目录 |
| `SDW_TLS_SELF_SIGNED` | 未设置 | `1` 时即使不加 `--lan` 也生成/使用本地自签 CA |
| `SDW_TLS_SANS` | 空 | 自签证书追加的 SAN（逗号分隔） |
| `SDW_ADDR` | `127.0.0.1:18765` | HTTP 监听地址；`--lan` 等于是 `0.0.0.0:18765`（开 TLS 时仍回环）。非回环监听必须有 `SDW_TOKEN` 或显式 `--insecure-lan`（仅本地测试） |
| `SDW_TLS_CERT` | 空 | HTTPS 证书（PEM）；与 `SDW_TLS_KEY` 成对设置 |
| `SDW_TLS_KEY` | 空 | HTTPS 私钥（PEM）；与 `SDW_TLS_CERT` 成对设置 |
| `SDW_TLS_ADDR` | `0.0.0.0:8443` | HTTPS 监听地址 |
| `SDW_TOKEN` | 空 | 设置后所有业务接口需要 Bearer/Cookie token；本机回环打开 `/ui/` 自动下发 Cookie，桌面壳直接可用 |
| `SDW_NO_DIALOG` | 空 | 仅自动化：启动失败时不弹错误框（仍写 `logs/desktop.log`、退出码 1） |
| `SDW_LOG_LEVEL` | `info` | 结构化日志级别：off/error/warn/info/debug |
| `SDW_LOG_REQUESTS` | `0` | 设为 `1` 记录所有 HTTP 请求（默认只记 5xx 和 >=1s） |
| `SDW_UPDATE_URL` | 空（从 `.env` 读取） | 自动更新清单地址；未配置/显式空关闭自动更新。支持 https / 本地 / UNC |
| `SDW_UPDATE_PUBKEY` | 空（从 `.env` 读取） | 清单 Ed25519 公钥（64 位 hex）；设置后强制验签 |
| `SDW_UPDATE_ALLOW_HTTP` | `0` | 允许 `http://` 更新源，仅限内网/测试 |
| `SDW_UPDATE_SIGNER_SHA256` | 空 | 固定更新包签名证书 SHA-256 指纹；设置后只认该证书 |
| `SDW_UPDATE_ALLOW_UNSIGNED` | `0` | 仅测试：放行未签名更新包；打包脚本检测到会拒绝 |
| `SDW_UI_DIR` | `ui/dist` | 静态前端目录；存在时 `/ui/` 可访问 |
| `SDW_PRICING` | `config/pricing.yaml` | 价格表路径 |
| `SDW_BUDGET` | `config/budget.yaml` | 预算路径 |
| `SDW_WORKER_AUTO` | `1` | 默认自动执行 queued 作业；设 `0` 可关闭；真实模型未接入时作业会明确失败，不生成占位产物 |
| `SDW_WORKER_CONCURRENCY` | `3` | 并行 worker 数，范围 1-8；每个 worker 独立原子领取一个作业 |
| `SDW_MODELS_ROOT` | `$SDW_HOME/models` | 本地模型根目录；清单 `target` 相对它解析 |
| `SDW_MODELS_LOCK` | `config/models.lock.yaml` | 模型文件清单路径；文件缺失时使用编译进二进制的同一份清单 |
| `SDW_MODEL_MIRROR` | `modelscope` | 下载优先站：`modelscope` 或 `hf`（失败都会回落另一个） |
| `MINIMAX_API_KEY` | 空 | 示例：云端 H3 的 key 环境变量名由 `models/video.api_key_env` 指定；key 只从环境变量读，不进仓库/不回显 |

## 测试

```bash
cargo test --workspace          # 领域/契约/仓储/应用/HTTP 集成
(cd ui && npm run test:e2e)     # 构建前端 + Playwright
scripts/check-arch.sh           # 依赖方向 / 直接 fetch / HTTP 层 SQL
scripts/check-packaging.sh      # 安装脚本 / APK 壳 / 演练开关门禁 / 产物冒烟
scripts/windows/build-windows.sh --skip-ui   # Windows 安装包
scripts/android/build-apk.sh                 # Android Rune release APK（编译 .so + 自动自签 + 16 KB 对齐）
scripts/perf.sh                              # 大工程性能/长稳压测（release，见 docs/v2/performance.md）

# 真机/模拟器验收（需要设备，参数见 docs/v2/packaging.md）
scripts/android/acceptance.sh
powershell -ExecutionPolicy Bypass -File scripts\windows\acceptance.ps1
```

## 文档

- [架构](docs/v2/architecture.md)
- [API 契约](docs/v2/api.md)
- [数据模型](docs/v2/data-model.md)
- [算法重写清单](docs/v2/algorithms.md)
- [生产配方库](docs/v2/production-playbooks.md)
- [Adobe 工程（PS / PR / AN）](docs/v2/adobe.md)
- [Windows/Android 打包](docs/v2/packaging.md)
- [自动更新](docs/v2/updates.md)
- [日志与诊断](docs/v2/diagnostics.md)
- [v1 功能对齐](docs/v2/parity.md)
- [性能与长稳](docs/v2/performance.md)
- [路线图](docs/v2/roadmap.md)
- [ADR](docs/v2/adr/)

## 硬约束

`AGENTS.md` 里的规则继续有效：演练/占位只允许测试环境、素材只增不改、花费确认不能交给 Agent、工程归档/删除只能用户操作、素材源分数只能实测、构建零警告。
