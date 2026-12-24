# v1 → v2 功能对齐

## 对齐口径

- v2 是重写：不复用 v1 的数据库、工程文件、HTTP 路由和前端代码。
- 对齐的是“用户能完成的事”，不是路径/表结构；旧路由不保留别名（见 ADR-0002）。
- 本分支的交付范围是 **M1/M2/M6**：工程、素材、标签、审阅、时间轴最小编辑、
  提示词、作业、模型网关、ComfyUI、花费网关、Agent、打包/导出、桌面壳、Android、
  自动更新、日志/诊断。
- **M3/M4 后段/M5 不在本次对齐范围**，在下面单列，避免“看起来什么都做了”。

v1 参考清单在 `docs/v2/inventory/`（330 条路由、45 个 Agent 工具），
从 `legacy/` 静态提取，不是 v2 契约。v2 的路由事实源是
`crates/sdw-contract/src/routes.rs`（165 条），由集成测试对账。

## 已完成对齐

| 能力 | v1 | v2 | 备注 |
|---|---|---|---|
| 工程创建/列表/详情/改名 | ✓ | ✓ | v2 `project` + revision |
| 工程归档/恢复/彻底删除 | ✓ | ✓ | 只能用户在「配置 → 工程」或「文件」页操作，Agent 无入口 |
| 工程创作脚手架 | — | ✓ | 创建/编辑题材、画风、人物、场景、世界规则、镜头、声音与限制；图片/视频生成自动注入 |
| 素材导入（字节上传、SHA-256 去重、真实格式） | ✓ | ✓ | 65 MB 边界、空文件/重复文件实测；入库自动体检写 quality 标签 |
| 素材列表/详情/原始文件/缩略图 | ✓ | ✓ | 缩略图 JPEG 缓存、只缩不放；搜索/筛选（名称/类型/审阅/体检/缺失） |
| 素材回收站/彻底删除 | ✓ | ✓ | 标签回收站 + 用户二次确认彻底删除；Agent 无入口 |
| 素材标签（追加/移除） | ✓ | ✓ | 只增不改，移除写 `removed_at` |
| 审阅（通过/打回/修改 + 可选备注） | ✓ | ✓ | `review_note` + 前端操作 + 批量审阅/汇总 |
| 时间轴读写 + 乐观并发 | ✓ | ✓ | EDL + 转场/音频/字幕轨道；支持淡入淡出/叠化 |
| 工程分支 + 分支时间轴 | ✓ | ✓ | 每工程默认 `main`；新建/复制/切换；时间轴 revision 按分支独立；素材仍是工程级 |
| 素材落位/当前版本/重画 | ✓ | ✓ | 重新生成是新增版本 + `superseded` |
| 提示词编译 IR | ✓ | ✓ | provider renderer + 前端预览；角色卡按 id 展开；自动注入项目创作设定/角色/风格；AI 1–3 轮循环细化（`/prompts/refine`） |
| 角色卡（全局/工程 + 同名一致性） | ✓ | ✓ | 内置角色卡 + 全局/工程自定义；工程自动继承全局；内置可编辑另存为全局/项目；参考素材校验仍为工程级；提示词编译集成 |
| 风格卡（全局/工程） | ✓ | ✓ | 20 张内置 + 全局/工程自定义（`resource_card`）+ 工程自动继承全局 + 内置编辑另存 + 提示词注入 + 参考帧/样片包下载（SHA-256/安全解压/首帧预览） |
| 特效模板（全局/工程） | — | ✓ | 4 个内置模板（转场/强调/文字）+ 全局/工程自定义 + 工程自动继承全局 + 内置编辑另存 |
| 工作流 DAG / 运行 | ✓ | ✓ | 全局/工程两级 + 3 条内置模板 + 工程自动继承全局 + 内置编辑另存 + 节点全参数明细（label/when/options/matrix/loop/discussion/position）+ 拖拽持久化 + 条件/矩阵/循环/讨论/首帧/运行记录/取消/重试 |
| 作业队列/原子领取/完成/失败/取消 | ✓ | ✓ | worker + 执行器端口；任务页可筛选/自动刷新/取消，终态不可覆盖；跨工程分组 + 批量取消 |
| 本地 OpenAI-compatible 网关 | ✓ | ✓ | text/image/video（同步 generations + 异步 Sora 提交/轮询）/audio TTS |
| 模型路由（项目级配置、回环安全门禁） | ✓ | ✓ | 配置页将「模型」与「供应商」拆成两个页面 |
| 本地模型清单/下载/体检 | ✓ | ✓ | `sdwd models list/status/plan/install/verify`；ModelScope→hf-mirror、`.part` 续传、size+sha256 校验、离线 `--file` 导入；HTTP 只读 `/api/v1/models`，配置页只读面板 |
| ComfyUI 提交/轮询/下载 | ✓ | ✓ | 生产机实测：SD1.5 t2i/i2i/inpaint、SD3.5 Medium 中文；首帧/遮罩先 `/upload/image` 再进 `LoadImage` |
| 云端视频（MiniMax H3） | ✓ | ✓ | `provider: minimax` 原生 v2 协议；生产机真实出片 1344×768/6.58s/带音轨，3 元 |
| 花费确认网关 + 月度预算 | ✓ | ✓ | 价格只来自 `pricing.yaml`；Agent 不能传金额；真实 token/秒回写 + `/cost/usage` 与账单对账 |
| 工程打包 `.sdwpack` | ✓ | ✓ | manifest + 素材 + 下载 + 导入（新工程/素材重建/时间轴重映射）+ 逐项校验 |
| 导出 MP4 | ✓ | ✓ | ffmpeg；图片/视频 clip + 转场 xfade + 音频混音 + 字幕烧录 |
| 一键导出剪映草稿 | — | ✓ | 时间轴 → 剪映草稿包 ZIP（`draft_content.json` / `draft_meta_info.json` / `media/*`），不依赖 ffmpeg；桌面端自动装入剪映草稿库、重写媒体路径并拉起剪映；返回映射 `warnings` |
| Agent 会话/消息/工具循环 | ✓ | ✓ | 固定通用助手身份；注册工具收敛为 `workspace` / `job` / `python_run` / `ui_guide`，服务端另注入 `agent_subtask` 与 `ask_user`；数据库改动先写当前作用域副本再由系统校验合并；Python/Shell 可管理工作区脚本；工具轮数不限；会话按工程隔离；SSE 运行进度与界面引导高亮；可配置工具审批；超预算摘要压缩 |
| 组件自定义与布局 | — | ✓ | 每个主要组件可自定义标题/密度/折叠/强调色并直达对应配置；全局布局可调密度、分栏宽度、组件显隐与组内拖拽排序；分栏拖动按窗口动态计算边界 |
| 统一配置（全局/工程、revision、历史） | ✓ | ✓ | 配置页 + YAML 默认值 |
| 3D 白模（场景 JSON + 预览 + 出图） | ✓ | 部分 | 校验/并发/AI 生成（DeepSeek 实测）+ RGB/深度/法线出图 + 运镜关键帧/序列导出 + 序列合成视频入库 |
| 素材源评分/申请引导 | ✓ | 部分 | 目录 + 搜索 + 下载入库（SSRF/大小/类型校验）+ bench；平台发布未做 |
| 手机配对（设备表 / 一次性配对码 / 二维码 / 设备 token） | ✓ | ✓ | 只有 CA 指纹 + 局域网 HTTPS 才出码；token 只存 SHA-256、列表只回显打码前缀；撤销后立即 401；配置页可生成/撤销 |
| 公网 P2P（iroh 直连 / 自建 relay） | ✓ | ✓ | 自建 `relay.example.com`；手机凭配对码从协调服务换 ticket，直连打洞失败自动走 relay。Win11 生产机实测 45 ms（relay）、Android 模拟器实测配对+出界面 |
| 公网中转（nginx 终止 TLS + frp） | ✓ | ✓ | `<id>.sdw` → 跳板机 nginx 按 Host 转发到 frp 端口；自动申请/守护随包 frpc（构建时 Authenticode 签名）；端到端自检 `/relay/status?probe=1`；P2P 失败自动回退 |
| 素材源评分/申请引导 | ✓ | 部分 | 目录 + 搜索 + 下载入库（SSRF/大小/类型校验）+ bench |
| 平台登录/发布/作品指标 | ✓ | 已实现，未对真实账号验收 | 有头浏览器人工登录 + 本机 profile 复用 + 发布作业 + 作品/指标同步；真实扫码、发布、指标必须用用户账号复核 |
| 手机配对 / P2P | ✓ | ✓ | 设备表/一次性配对码/二维码/token 哈希/撤销 + iroh P2P + 公网中转回退（随包签名 frpc）；Android Rune 客户端走 P2P 时使用 `http://127.0.0.1` 隧道，不需要装本地 CA |
| Windows 桌面端 / NSIS / 托盘 / 单实例 | ✓ | ✓ | Rune 原生 `SDWorkflow.exe`，先渲染启动骨架再后台连接/拉起 `sdwd --service`；无 WebView/wry/tao；UIA 真机验收 |
| Android Rune 客户端 | ✓ | ✓ | 保留扫码/配对/P2P 连接页，连接后进入共享 Rune 原生界面；MediaCodec 视频预览；release 自签 APK + 16 KB 页对齐 + 模拟器验收 |
| 自动更新 | ✓ | ✓ | 清单签名 + SHA-256 + Authenticode |
| 日志/诊断 | ✓ | ✓ | JSONL 轮转、诊断 API/页面；日志上传设置（完整 env/安装包只读、半配置回退可编辑、`SDW_HOME` 可编辑、Token 打码）、打包自动注入 `.env` 配置并跳过半配置 |

## 明确延后（不在本次分支）

| 域 | v1 能力 | 计划 |
|---|---|---|
| 编辑链路 | 批次导出、自动质检 | M3（多轨画中画已做） |


| 素材源/平台 | 平台登录、发布、作品/指标、素材抓取 | 平台已实现（未对真实账号验收）；素材抓取仍在 M5 |
| 媒体分析 | Tela/SVG | M5 |

| 签名 | 生产 Code Signing 证书/时间戳 | 等证书 |

## 路由对照（按域）

下表的 v1 数量是静态路由注册数（含测试/静态资源路由），只用于判断“这个域有没有做”，
不代表要逐条复刻。v2 全部挂在 `/api/v1` 下。

| v1 前缀 | v1 数量 | v2 状态 |
|---|---:|---|
| `/projects`、`/assets`、`/jobs`、`/packs`、`/exports`、`/review`、`/timeline` | 47+24+9+5+2+1 | 已对齐（v2 为 `projects/assets/jobs/packs/exports/review/timeline`；导出含 MP4、批量与剪映 ZIP） |
| `/config`、`/providers`、`/models`、`/settings` 类 | 4+3+13 | 已对齐（统一配置 + 模型路由 + 供应商状态面板 + 本地模型清单/下载/体检；HTTP 清单只读） |
| `/agent` | 19 | 部分：固定身份会话/消息/工具/SSE 进度 + `agent_subtask` 已做；旧版 ask/run/subagents 延后 |
| `/cost`、`/events`、`/health`、`/sysinfo` | 6+3+1 | 已对齐（`cost/*`、SSE、`health`、`diagnostics`） |
| `/workflows`、`/workflow-runs` | 10+3 | 已对齐核心：全局/工程 DAG、内置模板、节点 `position`、条件/矩阵/循环/讨论/首帧/运行记录/取消/重试 + 导出/导入 |
| `/platforms`、`/sources`、`/publish`、`/contents` | 36+11+1+6 | 素材源已对齐；平台登录/发布/作品指标已实现（未对真实账号验收）；`/contents` 延后 |
| `/asr`、`/analysis`、`/videos`、`/vlm`、`/tela`、`/svg`、`/photo` | 5+4+5+4+4+3+3 | 延后（M5） |
| `/chat`、`/prompt`、`/characters`、`/styles` | 12+1+3+2 | 提示词编译 + 角色卡/风格卡/特效模板全局/工程资源库已做；多轮 chat UI 延后 |
| `/auth`、`/lan`、`/pair`、`/p2p`、`/sync` | 4+5+3+2+2 | token 鉴权 + 同步快照/事件回放已做；自签 CA + 设备配对/二维码已做；P2P 的 status/info + 协调服务已做 |
| `/ui`、`/file.mp4`、`/x.png` 等静态/测试路由 | — | 不作为 v2 契约 |

## Agent 工具对照

v2 当前注册 4 个：`workspace`、`job`、`python_run`、`ui_guide`；服务端另注入
`agent_subtask` 子任务工具与 `ask_user` 选项工具。

- `workspace`：统一承接 `list/read/write/shell/query/config_resolve/model_config_set`。
  `query` 只接受白名单表、列和结构化过滤条件，不接受 SQL 文本；文件工具限制在当前
  工作区相对路径内。Shell 与 Python 在各自独立工作区运行，会拿到 `SDW_DATABASE`
  指向的当前作用域数据库副本；命令成功后系统逐表校验并原子合并，DDL、只读表修改和
  非法引用会让整批改动回滚并返回原因。
- `job`：统一承接 `compile/create/update`。`update` 合并原输入、取消运行中的旧执行并
  新建 queued 作业，旧 worker 的结果不会覆盖新版本。
- `python_run`：在工作区执行 Python 3，脚本和产物留在 `scripts/`、`outputs/`；
  可通过 `SDW_DATABASE` 操作本次副本，不继承应用密钥环境变量；默认 8 秒、最大 15 秒，
  stdout/stderr 各 32KB 上限。数据库副本剥离 `project_id`、`scope` 等作用域字段，
  不包含其他作用域的数据。
- `agent_subtask`：把独立子任务交给新子会话执行；子会话共用工程/工具/模型/花费网关，
  最多嵌套 2 层，子层不再获得该工具。
- `db_query`、`config_resolve`、`model_config_set`、`workspace_list/read/write`、
  `job_create`、`prompt_compile` 等旧工具名均已收敛，不再注册；历史会话消息仍可显示。

v1 的 45 个工具（`docs/v2/inventory/old-tools.txt`）里，下面这些**故意不暴露给 Agent**：

- `project_archive`、`project_delete_guard`：归档/删除只能用户操作。
- 任何花费确认工具：金额由 `config/pricing.yaml`/程序估价，超阈值由 `cost.rs` 弹窗，
  Agent 不能确认。
- 素材源 key 申请/写入：key 只能用户自己粘贴。
- 图像/视频重度编辑（`image_edit`、`inpaint`、`matte`、`controlnet`、`t2i` 等）：
  等 M5 执行器落地后再按“安全创建”原则逐个加，不在 Agent 里直接操作文件。

## 验收方式

```bash
cargo test --workspace        # 含路由清单对账
(cd ui && npm run test:e2e)   # 35 个用户路径
scripts/perf.sh               # 大工程/长稳（手动 release）
scripts/windows/acceptance.ps1 # Win10/Win11 真机全量
```

- 路由清单：`crates/sdw-contract/src/routes.rs` ↔ `crates/sdwd/src/http`（测试对账）。
- 未实现域以本文“明确延后”为准，不以 v1 路由清单为准。
- 新增 v1 能力时，先更新本表再写代码。

## 关于 `legacy/`

`legacy/` 已删除（2026-12-10，对照完成）；v1 旧实现只在 `master` 分支保留。
`docs/v2/inventory/` 的清单是删除前的静态提取记录，仍可查。
ADR-0005 要求合并回 `master` 前删除或明确保留。本次**暂不删除**：

1. M3/M5 还有大量行为要对齐，删掉会失去唯一可运行的 v1 参考；
2. 构建/打包/测试都不依赖它，保留没有运行时成本；
3. 等 M3/M5 完成后，再单独提交删除，并把 `docs/v2/inventory/` 的重新生成脚本改成
   从 `master` 读取。

（已删除。）如果需要再看 v1 行为对照，请切到 `master` 分支。同步更新
ADR-0005、README 和本文。
