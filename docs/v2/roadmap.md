# v2 路线图

## 已完成

### M0 立项/基线

- [x] 旧实现移到 `legacy/`，不再参与编译
- [x] 新 workspace 与依赖方向
- [x] v1 基线：698 个 Rust 测试通过；UI 构建通过
- [x] v2 架构/API/数据模型/算法/ADR 文档
- [x] 路由清单与集成测试对账

### M1 Walking skeleton（第一刀）

- [x] `/health` + `/api/v1/health`
- [x] 设备 token 鉴权（Bearer / Cookie）
- [x] 工程 CRUD + revision + cursor 分页
- [x] 素材列表/详情 + 原始字节导入 + SHA-256 去重 + 本地内容寻址存储
- [x] 作业创建/领取/完成/失败
- [x] 统一错误信封 + `X-Request-Id`
- [x] SSE 失效事件 + 前端 Query 失效
- [x] 多设备同步：`GET /sync/snapshot` 冷启动快照 + 事件 `since`/`Last-Event-ID` 回放（工程过滤）
- [x] 监听安全：非回环 HTTP 必须 `SDW_TOKEN` 或显式 `--insecure-lan`（本地测试），否则拒绝启动；`check-tls.sh` 覆盖
- [x] 新前端工程页：列表/创建/归档/删除/素材导入/作业队列
- [x] 集成测试 + 契约路由测试 + Playwright E2E

当前测试：Rust 299 个（领域/契约/仓储/应用/HTTP/适配器），Playwright 12 个。

## 进行中（M2 核心链路）

- [x] 素材导入：字节上传、哈希去重、真实格式探测；`name` 标签保留原文件名
- [x] 素材搜索：文件名/类型/审阅/体检/媒体状态筛选 + 游标分页
- [x] 素材回收站：移入/恢复/彻底删除（用户确认、打回素材可删）；导出检查拦 `asset_trashed`
- [x] 素材文件读取（图片/视频预览）
- [x] 统一配置存储：全局/工程作用域、revision、版本历史、配置页
- [x] 配置读取优先级（默认 → 全局 → 工程）与 YAML 默认值
- [x] 素材标签：追加/移除、前端 chips
- [x] 审阅：通过/打回/修改 + review_note + 前端操作；批量审阅 + 汇总计数
- [x] OpenAPI/TS 契约生成 + 生成物 diff 门禁
- [x] 工程打包 `.sdwpack`（manifest + 素材 + 下载）
- [x] 导出 MP4（时间轴图片/视频 clip → ffmpeg）
- [x] 时间轴最小读写 + revision 乐观并发 + 前端素材落位
- [x] 提示词编译 IR + provider renderer + 前端预览
- [x] 作业 worker：原子领取、执行器端口、成功/失败/取消回写
- [x] 本地 OpenAI-compatible 模型网关（text/image）
- [x] 模型路由：项目级配置、loopback 安全门禁
- [x] 模型供应商状态：`GET /providers/status`（key 只回显有无 + 打码前缀）+ 配置页面板
- [x] ComfyUI 协议适配：workflow 模板占位、提交/轮询/下载
- [x] ComfyUI 真机生成：生产机（RTX 4060 8G + ComfyUI 0.46）跑通 SD1.5 t2i/i2i/inpaint、SD3.5 中文；作业的负面词/步数/种子/首帧上传都验过
- [x] H3 权重真实下载：`h3-fl2va-int8` 20,970,379,616 B、`h3-text-encoder-int8` 27,141,342,152 B，实测 SHA-256 已回填 `models.lock.yaml`
- [ ] H3 本机推理：8G 显存 + 16G 内存跑不动 16–21GB 权重（机器上 w6a8 也只能下载）
- [x] 云端 H3：`provider: minimax` 走官方 v2 协议；生产机真实出片（1280×720/6s，3 元，自带音轨）
- [x] 失败调用不计费：云端 401 等错误会作废预记账（`CostService::release`）
- [x] 花费确认网关：程序估价 + 挂起/排队 + SSE/前端弹窗 + Agent/作业云端调用
- [x] 价格表 `config/pricing.yaml` + 保守默认价（查不到必须确认）
- [x] 云端 text/image/video 作业接入同一花费门禁
- [x] 月度预算 `config/budget.yaml` + `cost_usage` 记账 + `/cost/budget`
- [x] 供应商真实用量回写（token/秒/字符）+ `/cost/usage` 对账视图
- [x] 供应商账单导入/删除 + 按 provider/model/周期对账（`/cost/bills/reconcile`）
- [x] 视频/音频执行器：ComfyUI image/video/audio（workflow 支持尺寸/时长占位）；OpenAI-compatible 同步 `videos/generations` + 异步 Sora 提交/轮询（auto/sync/async）与 TTS `audio/speech`
- [x] 素材缩略图：JPEG 缓存、只缩不放、列表使用缩略图
- [x] Agent 会话/消息持久化 + 工具调用循环 + OpenAI tool calling
- [x] Agent 工具面：工程/素材/作业/时间轴/配置/提示词（只读 + 安全创建）
- [x] Agent 前端：会话列表/消息/工具调用/输入框
- [x] 任务页增强：状态筛选/自动刷新/取消作业（`POST /jobs/:id/cancel`，终态不可覆盖）
- [x] 全局任务队列：跨工程按项目分组 + 多选批量取消（`POST /jobs/batch/cancel`，1–100 个）

## 后续

### M3 编辑链路

- [x] 工程分支：默认 `main`、新建/复制/切换、按分支隔离时间轴 revision；前端分支条
- [x] 时间轴基础 EDL + 转场（cut/fade/dissolve）
- [x] 音频轨道混音、文本轨道字幕烧录（`SDW_SUBTITLE_FONT` 可指定字体）
- [x] 导出转场/音频/字幕 MP4；时间戳随转场重叠平移
- [x] 多视频轨合成：叠加轨画中画（位置/缩放/透明度），时间随转场映射
- [x] 导出前检查：ffmpeg/画布/素材文件/类型/字幕字体 blockers + 静帧/未审阅/空隙 warnings
- [x] 批次导出：1–20 个工程按顺序导出，单项失败不中断（`POST /exports/batch`）
- [x] 生成/导入自动质检：图片尺寸、音视频流/时长、坏文件；结果写 `quality` 列 + 标签，不合格也不拒收
- [x] `.sdwpack` v2：manifest 带每分支时间轴，兼容 v1 单 main 导入 → 新工程 + 素材重建 + 分支/时间轴重映射；`GET /packs/:id/verify` 报告 `branch_count` 并逐项对账

### M4 工作流与 Agent

- [x] 工作流 DAG、依赖排序、模板替换、条件跳过、矩阵展开、运行记录/界面运行
- [x] 工作流导出/导入：`.sdwflow.json` 单包 + `items` 批量，同名/非法单项跳过
- [x] 运行取消（排队中立即取消，运行中节点边界停止）与按快照重试
- [x] 循环节点（`loop` 单变量语法糖，等价于 matrix）
- [x] 讨论节点（多角色 × 轮次 + 主持人总结）
- [x] 首帧节点：素材图片 → data URL → `first_frame_image` / ComfyUI `__FIRST_FRAME__`
- [x] Agent 工具面与基线（只读 + 安全创建）
- [x] 花费确认网关（Agent/作业云端调用 + 预算）
- [x] 确定性上下文裁剪（24k 字符预算，按完整用户轮次丢弃）
- [x] 模型摘要压缩：溢出时把旧轮次压成摘要（走花费门禁，失败回退省略提示）
- [x] 子 Agent：`agent_subtask` 建子会话执行，深度上限 2，共用模型/工具/花费网关
- [x] 工具调用审批：配置 `agent/approval`，挂起/允许/拒绝，拒绝结果回灌模型
- [x] 角色卡：项目级 CRUD + 参考素材校验 + 提示词编译按 `character_ids` 展开
- [x] 风格卡目录：20 张 `config/styles.yaml` 只读卡 + 提示词编译按 `style_id` 注入
- [x] 风格参考包：迁入 v1 `assets.packs`，下载/SHA-256/安全解压 + 首帧预览（参考帧按需下载，不进安装包）
- [x] 内置 ComfyUI 工作流：迁入 v1 `config/workflows`，`GET /comfy/workflows` + `workflow_ref`

### M5 平台与媒体

- [x] ASR 语音转写：OpenAI-compatible `/audio/transcriptions`、按分钟估价、作业页选音频
- [x] 剧本对齐：ASR 分段（verbose_json）→ 文本轨道字幕，replace/append + revision 校验
- [x] VLM 视觉分析：图片 + 提示词 → 文本（`vision` 作业，多模态 chat）
- [x] 视频镜头切分：ffmpeg 场景检测 → 镜头区间（本地、无费用）
- [x] 视频逐镜头 VLM 描述：切镜头 + 中点抽帧 + 逐帧 vision
- [x] 图片局部重绘：底图 + 可选遮罩 → images/edits
- [x] 素材源目录：配置驱动 + 未实测标记，分数只读 bench 落盘文件
- [x] 素材源搜索：Openverse/Wikimedia 免 key，Pexels/Pixabay 配 key；`sdwd sources bench`
- [x] 素材源下载入库：SSRF/大小/类型校验 + 来源标签；SHA-256 去重
- [x] 3D 白模：场景 JSON 校验 + 乐观并发 + three.js 只读预览
- [x] 3D 白模 AI 生成：文本模型 → 严格 JSON + 归一化 + 一次修复（DeepSeek 实测）
- [x] 白模出图：three.js 视口渲染 RGB/深度/法线 → 素材库
- [x] 白模运镜导出：关键帧/序列（6/12/24 fps，最多 72 帧）+ 相机插值
- [x] 白模运镜序列合成视频：本地 ffmpeg → 视频素材入库（2–240 帧）
- 平台登录/发布/作品/指标
- Tela/SVG

### M6 收口切换

- [x] Windows Rune 原生桌面端 + NSIS 安装包（无 WebView/wry/tao 依赖）
- [x] `SDWorkflow.exe` 先渲染完整启动骨架，再由后台线程连接/拉起 `sdwd.exe --service`
- [x] 彻底移除 Windows WebView2 桌面壳、`sdwd --desktop`、`WebView2Loader.dll` 与 CDP 验收
- [x] Android Rune 原生客户端（扫码/配对/P2P/中转 + 共享窄屏界面）+ release 自签 APK + 16 KB 页对齐
- [x] Android 模拟器自动验收（APK/原生库/连接/`ui_ready`/截图，已跑通）
- [x] Windows Rune 原生 UI 验收（UIA：安装/启动/骨架/窗口/同源 API/功能与截图）
- [x] 原生窗口上传、拖放与队列/时间轴/审阅/工作流全链路验收
- [x] 单实例（第二次启动聚焦已有 Rune 窗口并退出）
- [x] 系统托盘（显示 / 退出）、最小化后从托盘恢复
- [x] Authenticode 签名流水线（测试自签名验证通过；生产待真实代码签名证书）
- [x] 可选 HTTPS（独立 TLS 监听，HTTP 回环给桌面壳）
- [x] 桌面可用性修复：`SDW_TOKEN` 时回环 UI 自动 Cookie；启动失败写日志 + 弹窗/退出码 1；覆盖安装先关旧实例再强制覆盖；超限上传稳定 413
- [x] 自动更新：清单 + Ed25519 验签 + SHA-256 + `update check/apply` CLI/API/UI + Windows 静默安装
- [x] 更新包 Authenticode 强校验（`WinVerifyTrust` + 可选证书指纹；测试证书实测通过）
- [x] 手机配对 / 设备 token：一次性配对码 + 二维码（无 CA 指纹拒绝出码）、token 只存 SHA-256、撤销立即 401
- [x] 公网 P2P（iroh）：自建 relay + 协调服务；直连打洞失败自动走 relay
- [x] 公网中转：跳板机 nginx 终止 TLS + frp 隧道 + 自动申请/自检 + P2P 失败回退
- [x] 代码签名流水线：自签 CA + 叶子（Code Signing EKU）+ `osslsigncode` + Win10/Win11 验收（installer/exe 均 `Valid`，未签名拒绝，指纹固定）
- [x] 自签代码签名包在 Win10/Win11 验收（installer/exe `Valid`）
- [ ] 受信任发布者：Let's Encrypt 的 `*.example.com` 证书只有 TLS EKU，不能做 Authenticode；需要 CA 签发的代码签名证书（`/etc/ssl/private` 与 `/etc/caddy/certs` 里两份都试过，签名脚本按设计拒绝）
- [x] 日志/诊断/稳定性：JSONL 日志轮转、慢请求/5xx、panic→JSON 500、优雅退出、诊断 API/页面
- [x] 性能压测与大工程长稳：2 万素材/10 万标签/20 万事件基准、64 路并发、15s 混合写 soak（`scripts/perf.sh`）
- [x] 功能对齐验收/文档：`docs/v2/parity.md`（M1/M2/M6 已对齐，M3/M4 后段/M5 明确延后）
- [x] 删除 `legacy/`（对照完成；旧实现只在 `master` 分支保留）

## 当前明确不做

- 不兼容 v1 数据库/工程文件
- 不保留 v1 业务路由别名
- 不重做视觉风格（保留布局和交互）
- 不把单机拆成微服务
- 不让 Agent 直接确认花费/删除工程/粘贴 key
