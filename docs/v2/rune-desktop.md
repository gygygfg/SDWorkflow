# Rune 原生桌面端（`crates/sdw-desktop`）

v2 桌面端新增的 Rune 原生 GPU 视图，直接通过 HTTP 连接 `sdwd --service` 的 `/api/v1`，
不再经过 WebView2/React。Windows 安装包默认入口已切换为它（`SDWorkflow.exe`）；
现有 Web `/ui/`、`/api/v1` 契约和 `sdwd.exe --desktop`（WebView2）继续保留为回退。

## 运行

```bash
# 1. 后台服务（或者由原生端自动拉起同目录的 sdwd --service）
cargo run -p sdwd -- --service

# 2. 原生窗口
cargo run -p sdw-desktop
```

Windows 安装包里的布局：

```text
SDWorkflow.exe   # Rune 原生桌面端（开始菜单/桌面快捷方式和安装完成页默认启动）
sdwd.exe         # 后台服务 / CLI / WebView2 回退
WebView2Loader.dll
```

- 默认启动：`SDWorkflow.exe`（无参数）；连不上服务时自动拉起同目录的
  `sdwd.exe --service`。
- 回退命令：`sdwd.exe --desktop`（WebView2/React 完整壳），或 `sdwd.exe --service`
  仅启动后台服务。
- 原生端已支持单实例、系统托盘（图标 + 右键菜单「显示主窗口 / 退出」）、配置页的关闭行为
  （默认收进托盘，可切换为退出进程）以及再次启动恢复窗口；WinRT 通知/任务栏进度目前仍由
  `sdwd.exe --desktop` 回退路径提供。
- 配置页和各列表/审阅/Agent 滚动区在右侧显示常显滚动条（内容溢出时），支持鼠标滚轮与拖动；
  `ffmpeg` / `ffprobe` 等后台子进程统一使用 `CREATE_NO_WINDOW`，操作界面时不再闪命令行窗口。

环境变量：

| 变量 | 说明 |
| --- | --- |
| `SDW_DESKTOP_API` | 服务地址，覆盖 `SDW_ADDR`；默认 `http://127.0.0.1:18765` |
| `SDW_ADDR` | 沿用 `sdwd` 的监听地址 |
| `SDW_TOKEN` | 需要鉴权时以 `Authorization: Bearer` 发送 |
| `SDW_SERVICE_EXE` | 指定自动拉起的后台服务程序路径 |
| `SDW_DESKTOP_NO_SPAWN=1` | 不自动拉起 `sdwd --service` |
| `SDW_FONT_PATH` | P 图文字图层栅格化使用的字体文件（默认自动找系统中文字体） |

启动时先读取 exe 同目录 `.env` 再读当前目录 `.env`。

## 已迁移到 Rune 原生视图的内容

- 外壳：V1 深色色板 + 紫色副强调（`#9d7cd8` / `#bb9af7`）、圆角卡片/按钮、
  顶栏品牌（图标 S 蓝 / D 紫，字标 S 蓝 / D 紫，标准黑体）、工程切换条、
  九个工作台标签、队列计数、右侧 Agent 栏（可收起）、状态栏（服务/工程/队列/当前工程/
  版本/schema）。
- 文件：工程列表与新建、切换、归档/取消归档、二次确认删除、概览统计、最近素材、
  工程打包、导出面板（含「一键导出到剪映」）。
- 剪辑：素材库搜索/类型/审阅/体检筛选、真实图片预览、分支/revision；
  **时间轴编辑**：+视频/音频轨、加入图片/视频/音频素材、+字幕、拖动移动片段、
  拖两端修剪、剃刀点击切开、吸附、跨轨移动、在播放头分割、复制/粘贴/创建副本、波纹删除、
  轨道锁定/静音/显隐、片段停用/启用、转场切换、倍速/音量/淡入淡出、字幕文本编辑、
  撤销/重做、缩放、保存（`PUT /api/v1/projects/:id/timeline`，保留 `expected_revision`
  冲突提示）；快捷键 `V` 选择、`C` 剃刀、`Ctrl/Cmd+C/V/D/K` 复制/粘贴/副本/分割、
  `Delete` 删除、`←/→` 微调、`Home/End` 播放头、`Ctrl/Cmd+S` 保存、`Ctrl/Cmd+Z` 撤销。
- **P 图**：原生 CPU 图层（底图 + 标注层）、后台读取 `/api/v1/assets/:id/file` 或
  PSD 预览、画笔/橡皮/直线/矩形/椭圆/模糊/填充/吸管/文字/裁剪、文字图层（系统字体栅格化，
  可用 `SDW_FONT_PATH`）、提亮/压暗/对比度/灰度/反相/翻转/旋转、撤销/重做/恢复、
  导出新素材 PNG（`POST /api/v1/projects/:id/assets`）与分层 PSD
  （`POST /api/v1/projects/:id/adobe/psd`）；工具快捷键 `B/E/L/R/O/U/G/I/T/C`。
- 审阅：按状态过滤、搜索、批量通过/返工/打回、单素材详情与审阅动作。
- 任务：状态过滤、新建文本/图像/视频/音频/ASR/视觉作业、取消、详情。
- 3D：**原生白模视口**（透视投影 + 方向光着色 + 网格/坐标轴）替代 WebGL；拖动环绕机位
  并写回 `scene.camera`，增删 box/plane/cylinder，调整位置/尺寸/旋转，重置机位，保存
  （`PUT /api/v1/projects/:id/blockout`，带 revision 校验），显示灯光与机位信息。
- 素材源：站点目录、实测/未实测区分、只看已实测、关键词搜索、结果导入工程。
- 平台：平台列表、登录/退出/同步动作、作品缓存与发布记录；**发布表单**（已连接且可发布时
  选择视频/图片素材与封面、标题/描述/标签、提交 `POST /api/v1/platforms/:id/publish`）。
- 导出：当前分支导出检查、导出 MP4、批量导出所选工程、导出记录、工程打包；
  **一键导出到剪映**：把当前分支时间轴生成剪映草稿包 ZIP（`draft_content.json`、
  `draft_meta_info.json`、`README.txt`、`media/*`），不依赖 ffmpeg，导出后面板显示
  草稿名、片段数、映射警告和文件名；
  **Adobe 工程**：打开对话框（输入路径或拖入 `.psd/.fla/.prproj`、解析展示摘要/警告、
  PSD 进 P 图、FLA/PR 选择序列并导入为新分支、导出 FLA、导出 Premiere 交换包）。
- 配置：按「制作 / 模型 / 系统」分类，共 13 个页面；**模型**（本地模型清单）与
  **供应商**（状态 + **四家云端供应商目录**：阿里百炼 / 火山引擎方舟 / MiniMax / DeepSeek）
  拆成两个页面；供应商页进入后自动读取并缓存模型列表、自动识别参数类型与调用方式
  （模型列表默认折叠，点击展开；只读，无搜索按钮和手动设置；密钥只读环境变量，
  仅显示有无与打码前缀；不展示系统自动配置的文本/图片等角色卡片）；
  工作流、角色卡、风格卡、特效模板支持「全局 / 当前工程」切换：工程自动继承全局，内置项
  可编辑并选择保存到全局或项目（不再提供“复制到工程”按钮）；
  诊断页包含本机诊断快照、健康检查和**日志上传设置**（完整环境变量/安装包配置只读，
  半配置回退可编辑并保留已填地址，`$SDW_HOME` 配置可编辑；Token 安全输入、只显示打码前缀；
  可填写备注并上传日志）；
  Agent 审批保存、桌面关窗行为保存、用量/预算、设备配对与 P2P（生成一次性配对码并直接绘制
  二维码，展示有效期/配对载荷/外网地址，可撤销已配对设备）、更新检查；
  **提示词编译表单**（Provider/语言/画幅/主体/动作/镜头/光线/风格/负面词/角色卡/风格卡，
  调用 `POST /api/v1/prompts/compile` 展示正向/负面/分段结果）；
  **工作流 DAG 画布**（节点依赖自动分层布局、拖动节点并持久化 `position`、连线箭头、
  节点全部参数明细（label/when/options/matrix/loop/discussion/position）与 prompt/依赖编辑、
  全局/工程列表、内置编辑另存、保存到全局/项目、新建/删除、输入 JSON 运行、
  运行记录取消/重试）。
- **Agent**：固定通用助手身份，不提供身份切换按钮。发送消息后消息区自动滚动到底部；
  运行中显示单行实时摘要（准备/思考/当前工具/耗时），点击可展开步骤列表；历史工具调用
  默认折叠成一行，可展开查看；支持从素材库拖动素材到输入框，自动插入
  `[素材: 名称 (id)]` 引用。运行进度来自 `/api/v1/events` 的 `agent_progress` SSE 事件。
- 交互快捷键：`Alt+1…9` 切换工作台、`Esc` 关闭审阅详情/Adobe 对话框/片段选择；
  后台每 8 秒刷新一次。

原生端现已覆盖此前占位的编辑器，并作为 Windows 安装包默认入口；Web `/ui/` 与
`sdwd --desktop`（WebView2）仍保留为完整功能回退。原生端已接入单实例、托盘与关闭行为；
WinRT 系统通知/任务栏进度仍只在回退路径提供。

## 测试（Rune headless 测试框架）

```bash
cargo test -p sdw-desktop
```

覆盖：Rune `Runtime` headless 渲染、标签切换、筛选/选择交互、Agent 审批 UI、
九个工作台外壳布局无重叠检查、API JSON 信封解析；以及原生 P 图像素操作/时间轴编辑/
3D 投影/工作流 DAG 逻辑与交互（P 图拖动、时间轴加素材/字幕/拖片段、白模拖动/加对象、
提示词表单、工作流节点编辑/拖动、发布表单、Adobe 对话框开关）；
以及 Agent 运行轨迹折叠、素材拖入输入框、全局/工程资源库编辑另存、工作流参数明细、
设备配对二维码、诊断日志上传视图和剪映导出视图。

连接真实服务的只读/写入联调测试（需要临时空库服务）：

```bash
SDW_TEST_API=http://127.0.0.1:8899 cargo test -p sdw-desktop -- --ignored --nocapture
```

其中 `live_editor_actions_on_fresh_service` 覆盖时间轴保存、白模保存、工作流创建/更新/运行/删除、
提示词编译、P 图 PNG/分层 PSD 落库、Adobe 导出与拒绝路径。

## Windows 11 真机验证（ebk 容器）

已用 `ebk-run` + Win11 golden 镜像跑过原生 Windows 构建：`sdw-desktop.exe` 与
`sdwd.exe --service`（同目录带 `WebView2Loader.dll`）一起启动，服务健康检查、工程/素材创建、
`SDWorkflow` 窗口、九工作台外壳和原生 3D 白模视口均通过截图与进程存活检查。
安装包默认入口切换后，`scripts/windows/acceptance.ps1` 同时验收默认入口快捷方式与
`SDWorkflow.exe` 启动冒烟，以及 `sdwd.exe --desktop` 的 WebView2/托盘/自动更新回退链路。
新安装包（`2.0.0-alpha.1+sdworkflow.4ec0192f`）已在 Win11 golden VM 上跑完完整验收并 PASS：
桌面/开始菜单快捷方式指向 `SDWorkflow.exe` 且无参数；原生入口窗口标题 `SDWorkflow`、自动拉起
`sdwd.exe --service`、`/api/v1/health` 正常并截图确认；回退 `sdwd.exe --desktop` 的单实例/托盘/
关窗恢复、CDP/React、真实上传/拖放/P 图、`SDW_TOKEN` Cookie、65MB 413、自签 CA、运行中覆盖安装
（两个 exe 探针都被替换）和运行中卸载全部通过。
原生入口现在也带系统托盘、单实例与关闭到托盘；WinRT 系统通知/任务栏进度仍由
`sdwd.exe --desktop` 回退路径提供。
