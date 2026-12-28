# Rune 原生桌面端（`crates/sdw-desktop`）

v2 桌面端使用 Rune 原生 GPU 视图，直接通过 HTTP 连接 `sdwd --service` 的 `/api/v1`，
不经过 WebView。Windows 安装包默认入口是 `SDWorkflow.exe`；原 Windows WebView2 回退壳
已彻底移除，`sdwd.exe` 只承担后台服务 / CLI。Web `/ui/` 继续供浏览器使用；Android
客户端同样运行共享的 Rune 原生界面（`crates/sdw-android`），只连接服务端 `/api/v1`。

## 运行

```bash
# 1. 后台服务（或者由原生端自动拉起同目录的 sdwd --service）
cargo run -p sdwd -- --service

# 2. 原生窗口
cargo run -p sdw-desktop
```

开发、回归和截图钩子使用的默认构建会启用 `rune-inspect`，保留 Rune 的
`--realtime` / `--inspect-socket` headless inspect 能力，并在无窗口 Linux 构建中启用
Rune 内置 CJK/SEA 分词词典，避免系统 ICU 回退日志拖慢首次排版。正式 Windows 安装包由
`scripts/windows/build-windows.sh` 通过 `--no-default-features` 关闭该特性，避免把开发
工具链打进交付二进制。

Windows 安装包里的布局：

```text
SDWorkflow.exe   # Rune 原生桌面端（开始菜单/桌面快捷方式和安装完成页默认启动）
sdwd.exe         # 后台服务 / CLI
```

- 默认启动：`SDWorkflow.exe`（无参数）；连不上服务时自动拉起同目录的
  `sdwd.exe --service`。窗口先显示完整占位骨架，再在后台线程连接 / 拉起服务，避免白屏。
- 后台服务：`sdwd.exe --service`（仅 HTTP / 自动化 / worker）。
- 原生端已支持单实例、系统托盘（图标 + 右键菜单「显示主窗口 / 退出」）、配置页的关闭行为
  （默认收进托盘，可切换为退出进程）以及再次启动恢复窗口；作业完成/失败 Toast 由后台服务
  通过 WinRT 发送。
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
  **必剪风格时间轴**：时间标尺、轨道头、片段缩略图、选中描边/修剪手柄与单行检查条；
  点击片段或标尺/空白轨会把预览切到对应素材/画面，视频定位到片段内对应帧并暂停；
  +视频/音频轨、加入图片/视频/音频素材、+字幕、拖动移动片段、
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
- 审阅：按状态过滤、搜索、批量通过/修改/打回、单素材详情与审阅动作。
- 任务：状态过滤、新建文本/图像/视频/音频/ASR/视觉作业、取消、详情。
- 3D：**原生白模视口**（透视投影 + 方向光着色 + 网格/坐标轴）替代 WebGL；拖动环绕机位
  并写回 `scene.camera`，增删 box/plane/cylinder，调整位置/尺寸/旋转，重置机位，保存
  （`PUT /api/v1/projects/:id/blockout`，带 revision 校验），显示灯光与机位信息。
- 素材源：站点目录、实测/未实测区分、只看已实测、关键词搜索、结果导入工程。
- 平台：平台列表、登录/退出/同步动作、作品缓存与发布记录；**发布表单**（已连接且可发布时
  选择视频/图片素材与封面、标题/描述/标签、提交 `POST /api/v1/platforms/:id/publish`）。
- 导出：当前分支导出检查（列出导出目录占用，超过 5 GB 提醒）、导出 MP4、批量导出所选工程、
  导出记录、工程打包；提供「打开导出目录」，双击导出条目会在系统文件管理器中定位文件；
  **一键导出到剪映**：把当前分支时间轴生成剪映草稿包 ZIP（`draft_content.json`、
  `draft_meta_info.json`、`README.txt`、`media/*`），不依赖 ffmpeg；导出后自动装入剪映
  草稿库、重写媒体路径、补充草稿索引并拉起剪映，同时保留 ZIP 下载；
  **Adobe 工程**：打开对话框（输入路径或拖入 `.psd/.fla/.prproj`、解析展示摘要/警告、
  PSD 进 P 图、FLA/PR 选择序列并导入为新分支、导出 FLA、导出 Premiere 交换包）。
  **手机端下载/详情**：审阅详情在手机端改为占满主区的独立可滚动页面（不再挤压列表），素材
  与原文件可下载到手机 `Download/SDWorkflow`；导出按钮/记录直接下载到手机并隐藏桌面端
  「打开导出目录」，导出 MP4/剪映/Adobe 文件完成后同样自动保存到手机下载目录。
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
  输入框有内容可发送（或运行中可暂停）时发送按钮使用主按钮配色，空输入/禁用时为灰色；
  运行中显示单行实时摘要（准备/思考/当前工具/耗时），点击可展开步骤列表；历史工具调用
  默认折叠成一行，可展开查看；支持从素材库拖动素材到输入框，自动插入
  `[素材: 名称 (id)]` 引用。运行进度来自 `/api/v1/events` 的 `agent_progress` SSE 事件。
  手机端 Agent 是全屏面板：收起按钮直接返回当前工作台，不沿用桌面端窄条收起状态。
- 交互快捷键：`Alt+1…9` 切换工作台、`Esc` 关闭审阅详情/Adobe 对话框/片段选择；
  后台每 8 秒刷新一次。

原生端现已覆盖此前占位的编辑器，并作为 Windows 安装包唯一桌面入口；Android 端复用同一份
Rune 界面与状态代码。Web `/ui/` 只供浏览器访问。原生端已接入单实例、托盘、启动骨架与
关闭行为；后台服务通过 WinRT 发送作业完成/失败通知。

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

`scripts/windows/acceptance.ps1` 现在验收原生默认入口、`sdwd.exe --service` API 链路、
自动更新、签名、自签 CA、运行中覆盖安装与卸载；界面部分调用
`scripts/windows/ux-gui-test.ps1`，通过 Windows UI Automation 操作真实 Rune 窗口。
WebView2 CDP 与 `sdwd.exe --desktop` 路径已从测试和安装包中删除。
