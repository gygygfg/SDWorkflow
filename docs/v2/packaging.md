# Windows / Android 打包

## Windows

### 产物

```text
dist/windows/SDWorkflow-<version>-setup.exe
```

安装包内容：

```text
SDWorkflow.exe          # Rune 原生桌面端（默认入口），嵌入 app.ico
sdwd.exe                # 后台服务 / CLI，嵌入 app.ico
app.ico                 # 安装包/欢迎页/完成页/托盘/快捷方式图标
install-deps.ps1        # 安装期依赖引导（装完自删）
ui/dist/                # 前端静态文件
config/defaults.yaml
config/pricing.yaml
config/budget.yaml
config/models.yaml          # 能力链/本地模型资源画像
config/models.lock.yaml     # 模型文件清单（下载/校验的事实源）
Uninstall.exe
```

安装到 `%LOCALAPPDATA%\Programs\SDWorkflow`，创建开始菜单和桌面快捷方式，
快捷方式直接启动 `SDWorkflow.exe`（无参数，Rune 原生默认入口）。
安装完成页的「立即启动」同样启动 `SDWorkflow.exe`。

### 启动模式

```text
SDWorkflow.exe                  # Rune 原生桌面端（自动拉起同目录 sdwd.exe --service）
sdwd.exe --service              # 只启动 HTTP 服务（后台服务/控制台）
sdwd.exe --service --lan        # 服务监听 0.0.0.0:18765，手机可访问
sdwd.exe                        # 只启动 HTTP 服务（兼容旧命令）
```

- 默认入口 `SDWorkflow.exe` 是 `crates/sdw-desktop` 的 Rune 原生 GPU 界面，连接
  `/api/v1`；窗口先显示完整占位骨架，再在后台线程连接 / 拉起同目录的
  `sdwd.exe --service`。原 `sdwd.exe --desktop` WebView2 回退已彻底删除，传入该参数会直接报错。
- 启动不弹黑框：两个 exe 的 release 都按 Windows GUI 子系统链接（`windows_subsystem = "windows"`），
  双击/快捷方式不分配控制台；`sdwd.exe models`/`update`/`sources`/`style-assets` 等 CLI
  子命令启动时 `AttachConsole(ATTACH_PARENT_PROCESS)` 挂到调用方终端，输出照常可见。
- 默认端口：`127.0.0.1:18765`（`--lan` 为 `0.0.0.0:18765`），避开常用的
  8801/8080/3000；`SDW_ADDR` 指定时仍以它为准。TLS 默认仍是 `0.0.0.0:8443`。
- 窗口外观：`SDWorkflow.exe` 使用 Rune 原生 GPU 窗口（V1 深色色板 + 紫色副强调），
  通过 `build.rs` 嵌入 `app.ico` 并调用 `rune::set_app_icon_resource(1)` 设置窗口/任务栏图标。
- 工作台：顶栏为「文件 / 剪辑 / 审阅 / 任务 / 3D / 素材源 / 平台 / 导出 / 配置」，
  切换标签会换一整套左侧栏与主区；`Alt+1…9` 快捷切换。
- 剪辑：左栏素材库（导入、搜索、类型/审阅/体检筛选、回收站、分支范围、批量审阅），
  中间上半预览、下半多轨时间轴；时间轴支持拖动、修剪、分割、删除、字幕、叠加轨、
  转场、位置/缩放/不透明度、撤销重做、分支切换与保存。
- P 图：图片双击或点「P 图」进入 v1 的 Photoshop 式工作区，画笔/橡皮/文字/形状/
  选区/裁剪/吸管/图层/调整都真实作用于画布；「导出为新素材」把画布通过 v2 素材接口
  入库，可继续审阅或拖进时间轴。PSD 导出暂不支持。
- 素材库分支范围：`GET /api/v1/projects/:id/branch-assets?branch_id=` 返回
  当前分支 / 其它分支用到的素材 id；界面默认只显示「当前分支用过 + 全工程没用过」的
  素材，只在其它分支用过的折叠展开。
- 文件/审阅/任务/3D/素材源/平台/导出都改为左列表 + 主区；审阅支持待审/修改/打回/通过
  分组与批量操作，任务按工程分组并支持批量取消。
- 配置：左分类导航按「制作 / 模型 / 系统」分开：提示词、工作流、角色卡；
  模型与供应商；用量与账单、设备配对、桌面、Agent 审批、更新、诊断。
  模型与供应商以自动发现并缓存的只读模型列表展示（默认折叠、点击展开，不提供搜索按钮或手动填写，
  不展示系统自动配置的文本/图片等角色卡片）；
  其余常用配置用表单（开关、账单、配对、关窗行为、审批范围），
  不再提供通用 JSON 编辑器；工作流 DAG 和 3D 场景的原始 JSON 收进各自页面的
  「高级」折叠区，ComfyUI 工作流用 `.json` 文件导入。
- 界面右侧常驻 322px Agent 聊天栏（所有工作台）：会话下拉 + 新对话 + 消息滚动 + 输入框，
  可收起成 36px 窄轨；窄屏隐藏。
- 系统集成：后台服务通过 WinRT 发送作业完成/失败 Toast；Rune 原生端提供系统托盘、
  单实例和关闭到托盘/退出进程配置。安装器默认快捷方式直接启动 `SDWorkflow.exe`（无参数）。
- 浏览器 UI 不注入旧桌面桥：`window.sdwNative`、CDP 注入和 WebView2 主题脚本已删除；
  `/ui/` 只作为浏览器页面使用；Android 端直接运行共享的 Rune 原生界面。
- 图标：`sdwd` 与 `sdw-desktop` 的 `build.rs` 都把 `scripts/windows/app.ico` 嵌进 exe；
  NSIS 用 `MUI_ICON`/`MUI_UNICON`，安装包、欢迎页、完成页、卸载器、桌面快捷方式和托盘都用同一张图标。
  原生入口通过 `rune::set_app_icon_resource(1)` 使用 exe 图标资源。
- ffmpeg/ffprobe：安装器下载到 `<安装目录>\bin`（npmmirror `ffmpeg-static b6.0`
  优先，gyan.dev 兜底；已存在则跳过）。`sdwd` 启动时把 `bin/` 和 `SDW_HOME/bin`
  加进 PATH，导出 MP4 / 视频体检不需要用户自己装 ffmpeg。
  视频预览与导出会自动探测硬件编解码能力：优先 NVIDIA CUDA + NVENC/NVDEC，
  其次 QSV / AMF / VideoToolbox；实测不可用或运行失败时自动回退软件解码与 `libx264`。
  首次约 58MB：ffmpeg/ffprobe 并行下载，先写 `*.new.exe`、跑得起来才原子替换；单个
  文件失败不影响另一个。关掉了 PowerShell 进度条渲染（PS 5.1 下会拖慢数倍）。
  ebk Win10 22H2 + Win11 25H2 实测：首次安装 **47–49s**（含下载、校验、解压），
  `install-deps.log` 记录 `ffmpeg/ffprobe 安装成功`；覆盖安装和自动更新会跳过已装依赖。
- 安装包细节：`setup.exe` 写入四段文件版本与产品名（属性页可查）；升级前先删旧
  `ui/`，避免带 hash 的前端资源越装越多；ffmpeg 步骤加 `nsExec` 超时兜底，
  网络卡死不会让安装程序停在进度页；“应用和功能”里的 EstimatedSize 按实际量级写。
- 前后端分离：`sdwd --service` 是独立的后台服务进程；`SDWorkflow.exe` 只负责原生窗口。
  前台启动先探测本地 `/health`；连不上就自动拉起 `--service`，已经有服务就直接复用。
  关进托盘后服务照常跑。
- 单实例（Rune 原生端）：同一用户下第二次启动 `SDWorkflow.exe` 会把已有窗口
  （包括收进托盘的隐藏窗口）拉到前台并立刻退出，不会起第二个窗口，也不会重复起服务。
- 默认入口与安装完成页：安装器创建的快捷方式和完成页「立即启动」都直接运行
  `SDWorkflow.exe`（无参数）。`scripts/check-packaging.sh` 检查 WebView/wry/tao 与
  `WebView2Loader.dll` 已不存在，并检查两个 exe 都不依赖 `WebView2Loader.dll`。
- 系统托盘：右键/左键图标有“显示 SDWorkflow / 退出”。**默认关窗收进托盘继续后台运行**
  （`desktop/default.close_behavior=tray`）；配置 → 桌面可改为“退出进程”，
  此时前台与后台服务一起结束；托盘“退出”始终强制结束两者。
- 运行数据默认在 `%LOCALAPPDATA%\SDWorkflow`（`SDW_HOME` 可覆盖）。
- 覆盖安装/升级：安装器会先关闭正在运行的旧实例（托盘窗口“退出”命令、原生窗口
  `WM_CLOSE`，失败时对 `SDWorkflow.exe` / `sdwd.exe` `taskkill` 兜底），再强制覆盖文件
  （`SetOverwrite on`）。否则 NSIS 在 `/S` 下会静默跳过被占用的 exe，退出码仍是 0，
  装完还是旧版本。验收脚本会给两个 exe 末尾各写 1 字节做探针，升级后必须都被替换。
- 旧实例杀不掉时（例如进程在别的登录会话）：安装器先重试 5 秒，仍被占用就把旧 exe
  改名成 `SDWorkflow.exe.old` / `sdwd.exe.old` 让位（Windows 允许重命名运行中的 exe），
  再写新文件；只有改名也失败才在静默模式以退出码 **2** 失败。
- `--lan` 会把 HTTP 服务暴露到局域网；非回环监听默认**拒绝启动**，除非设置了
  `SDW_TOKEN` 或显式加 `--insecure-lan`。`--insecure-lan` 是明文且无鉴权的本地测试开关，
  禁止用于生产；没有 TLS 时还会打印明文警告。
  需要 token 时设置 `SDW_TOKEN`：**本机回环打开 `/ui/` 会自动下发 Cookie**，
  桌面壳/本机浏览器直接可用；Android Rune 客户端通过设备 token 发送 Bearer。
- 启动失败（端口被占用、数据库损坏、配置缺失）：后台服务非零退出并输出错误；原生端在
  启动骨架的错误面板显示原因、提供重试，不会停在空白窗口。

### 构建

依赖：

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install mingw-w64 nsis
```

命令：

```bash
scripts/windows/build-windows.sh            # 全量
scripts/windows/build-windows.sh --skip-ui  # 复用 ui/dist
scripts/build-installers.sh --windows-only --skip-ui
```

Windows 打包对 `sdw-desktop` 使用 `--no-default-features`，关闭仅供本地开发、回归测试和
截图钩子使用的 `rune-inspect`（Rune headless inspect）工具链，保持交付二进制精简。
`scripts/build-installers.sh` 默认执行同样检查并拒绝缺少该开关的 Windows 构建，
`BUILD.txt` 会记录 `windows_test_tools: excluded`。
NSIS 安装器使用 solid LZMA 和 64 MB 字典压缩完整安装载荷，`scripts/check-packaging.sh`
会检查该配置，避免交付包退回默认压缩率。

`scripts/build-installers.sh` 每次启动会先获取打包锁串行执行，避免并发打包互相清理仍在使用的
临时目录；随后清理上轮异常中断留下的 `dist/.installers-build.*` /
`dist/.installers-prev.*` / `dist/windows/.stage.*` / `dist/windows/.setup.*` 临时目录。
构建成功后 `dist/windows` 和 `dist/android` 只保留本轮版本化产物，`dist/installers` 仍通过
隐藏临时目录整目录原子替换，不会在构建期间暴露空目录。

`scripts/build-installers.sh` 在 Windows 安装包构建完成后默认调用
`scripts/update/publish.sh` 自动发布。需要 `.env` 配置更新地址
（`SDW_UPDATE_URL_BASE`，或可推导出站点根地址的 `SDW_UPDATE_URL`）、代码签名证书
（`SDW_CODESIGN_PFX` 或 `SDW_CODESIGN_CERT` + `SDW_CODESIGN_KEY`）、清单签名密钥
（`SDW_UPDATE_SIGNING_KEY` / `SDW_UPDATE_PUBKEY_FILE`）；发布目录由
`SDW_UPDATE_SITE` 指定，默认 `/srv/sdw-update`。`--no-publish` 只打包不发布，
`--notes "…"` 或 `SDW_UPDATE_NOTES` 指定更新说明；`--android-only` 不触发发布。

### 内置资源与按需下载

安装包带文本、内置工作流和已由火山方舟 Seedream 真实生成的小尺寸卡片缩略图；
不携带大模型权重或可选的整包参考帧：

| 资源 | 位置 | 说明 |
|---|---|---|
| ComfyUI 工作流 | `config/comfy-workflows/*.json` + 二进制内置一份 | 从重构前 `config/workflows` 迁入；配置 `workflow_ref` 使用 |
| ComfyUI 自定义节点 | `config/comfy_nodes/` | UnlimitedSVG 等节点源码，供用户装到 ComfyUI |
| 模型清单 | `config/models.yaml` / `models.lock.yaml` | 下载目标 `$SDW_HOME/models`，见 `sdwd models`；ModelScope 优先 → hf-mirror 回落，支持 `.part` 续传/离线 `--file` |
| 内置风格首帧 | `config/library/style-frames/` | 96 张火山方舟 Seedream 真实生成图，每张风格卡独立文件，随安装包提供；用户在 `$SDW_HOME/style-assets/generated` 的覆盖图优先 |
| 内置角色缩略图 | `config/library/character-thumbnails/` | 3 张火山方舟 Seedream 真实生成肖像，通过 `/api/v1/characters/:id/thumbnail` 提供；工程角色仍绑定工程内真实图片 |
| 风格参考图生成 | 用户目录 | `sdwd style-assets generate` 调火山方舟 Seedream 真实生图，落地 `$SDW_HOME/style-assets/generated`，优先于随包首帧 |
| 风格参考包 | 不随包分发 | `sdwd style-assets install <id>` 或提示词页「下载参考包」，落地 `$SDW_HOME/style-assets` |

实测（Linux，2026-12-09）：`drawai-style-frames` 下载 41,540,880 字节、SHA-256 匹配，
解出 130 张参考帧（15 个风格目录，1920×1080 JPEG），`GET /styles/flat-vector/frame` 返回 JPEG。
GitHub release 资产在 IPv6 不通时会卡住，下载器先固定 IPv4 源地址（Windows 上绑定可能直接失败，
会退回默认地址重试）。Windows 实测：`style-assets install drawai-style-frames` 成功，16 个目录 / 126 张 JPG。

模型实测（Linux，2026-12-09）：`sdwd models plan --preset h3` 可读，10 项约 132 GB；
`sdwd models install --id clipseg-config` 从 ModelScope 下载 4,732 字节并写入
`$SDW_HOME/models/segment/clipseg/config.json`，实测 SHA-256
`c0233759…`（清单 sha 为空，只校验体积并记录实测值）。Windows 上同一命令也通过（同样的 SHA-256）。
20GB 级权重已在生产机真实下载并回填 sha256：

| 条目 | 字节 | 实测 SHA-256 |
|---|---|---|
| `h3-fl2va-int8` | 20,970,379,616 | `e889202c…c47a` |
| `h3-text-encoder-int8` | 27,141,342,152 | `bc2ced0f…3923` |

两次都走 ModelScope（约 15 MB/s，21GB 用 18 分钟、27GB 用 22 分钟），`.part` 续传可用；
hf-mirror 在这台机器上多次 `error sending request`，重试后才成功。清单里其余条目
（fp8 / w6a8 / ref2va / vae）仍未下载，`sha256` 保持为空。

### 真机生成实测（生产机，2026-12-10）

环境：Windows 11 + RTX 4060 Laptop（8GB 显存，CUDA 13.3）+ ComfyUI 0.46（torch 2.14.1+cu126）。
机器上原本跑着 v1（8801）和它的 ComfyUI，测试账号用安装包静默装到独立目录
（`setup.exe /S /D=C:\sdw-prod\app3`），再用同一个 exe 以 headless 模式
（`SDW_ADDR=127.0.0.1:18804 SDW_WORKER_AUTO=1`）连本机 ComfyUI：

| 作业 | 工作流 | 结果 |
|---|---|---|
| 图片（英文提示词） | `sd15_t2i`（SD1.5 EMA-only） | 512×512 PNG，4s |
| 图片（中文提示词） | `sd35_t2i`（SD3.5 Medium） | 1024×1024 PNG，30s |
| 图生图（底图） | `sd15_i2i` | 512×512，8s；`LoadImage` 拿到上传后的 `sdw-<uuid>.png` |
| 局部重绘（底图+遮罩） | `sd15_inpaint` | 底图和遮罩分别上传，`{{mask}}` 生效 |
| 视频（H3） | `h3_t2v/h3_i2v/h3_flf2v` | 未跑：ComfyUI 缺 `text_encoders`（Qwen3-VL 32B），机器只有 16GB 内存 |

这轮真机暴露并修掉的问题（都有单测）：

- 作业里的 `negative`/`seed` 原本只从模型配置读，界面填的负面词被丢掉；
- v1 工作流的 `_defaults` 抢在作业参数前，改宽高/步数不生效；
- `{{job_id}}` 没替换，输出文件名带字面量大括号；
- 单图输入（首帧/底图/遮罩）传的是 data URL，ComfyUI `LoadImage` 不认，必须先上传；
- 组合网关漏转发 `edit_image`，ComfyUI 图生图/局部重绘直接报「网关不支持」（默认实现）。

实测断言：`sd15_t2i` 作业里 `negative`/`steps=12`/`seed=4242` 原样进到 ComfyUI，
输出文件名带作业 id；生成结果自动入库并打 `quality=pass` 标签。
上面的 t2i/i2i 结果用最终包 `bebf1cfa` 复跑过（同参数同图，字节一致，说明 seed 生效）。

H3 需要的权重（`Comfy-Org/MiniMax-H3`）：`minimax_h3_fl2va_pruned_w6a8`（16GB）已在机器上，
还缺 `qwen3vl_32b_minimax_h3_*` 文本编码器（15.7–27GB），且 8GB 显存 + 16GB 内存跑不动。

### 图生图本地模型实测（Linux CPU，2026-12-25）

- 下载：`SDW_HOME=<临时目录> sdwd models install --id sd15-emaonly` 从 ModelScope 下载
  `checkpoints/v1-5-pruned-emaonly.safetensors`，4,265,146,304 字节，耗时 3 分 08 秒；
  `models verify` 通过，实测 SHA-256 `6ce0161689b3853acaa03779ec93eafe75a02f4ced659bee03f50797806fa2fa`。
- 调用：ComfyUI 0.46 用 `--cpu --models-directory <下载目录>` 启动，`sdwd` 加载默认
  `models/image_edit`（`comfyui` + `sd15_i2i`）；作业输入只给 `asset_id` 底图，自动走
  `edit_image` → `/upload/image` → `/prompt` → `/history` → `/view`。512×512、4 步在
  16 核 CPU 上约 38–44 秒，结果为真实 PNG 并入库；作业 `provider=comfyui`、
  `model=sd15-emaonly`、`execution.parameters.workflow_ref=sd15_i2i`，未回退云端。
- 结论：本地模型下载与调用链路通路正常；SD1.5 的复杂语义编辑能力弱于云端编辑模型，
  默认路由在本地不可用时仍会回退云端候选。ComfyUI 加载权重失败/未启动时不会伪造结果。
- 人脸锁定：`sdwd models install --id face-mediapipe` 下载 5,423,900 字节的
  `detection/mediapipe_face_fp32.safetensors`（SHA-256
  `a98c4806081d40eba35102a0f6dc0000c2e1388b72cf24e691703d0605bd888a`）；本地
  SD 改图默认用 ComfyUI 内置 MediaPipe 检测并把底图人脸贴回生成结果，缺模型或 ComfyUI
  不支持时自动退回普通工作流。LoRA 通过 `lora_name`/`lora_strength` 传入，未指定时可选
  `LoraLoaderModelOnly` 节点会被短路。
- 模型独立提示词模板/参数实测：同一次真实链路中，AI 返回结构化 JSON
  `{"prompt": "...", "parameters": {...}}`；本地 `sd15_i2i` 命中
  `profile_id=comfyui-sd15-i2i`，`execution.prompt.skill.profile_template` 记录
  SD1.5 图生图模板；`execution.prompt.refine.applied_parameters` 记录 AI 推荐并通过校验的
  `steps/cfg/sampler/scheduler/denoise`，实际值写入 `execution.parameters`；用户显式传入的
  `cfg` 等键保持用户值不被 AI 覆盖，越界或未声明的参数会被丢弃。
- 提示词方言实测（同机 CPU，8 步）：文本模型设为百炼 `qwen-flash`，作业给中文
  “把整张图改成油画风格，保留人物姿势和构图”，`ai_refine=true`、2 轮。AI 实际输出
  纯英文目标风格提示词 `oil painting, thick impasto brushstrokes, visible canvas texture,
  rich color layering, dynamic brushwork, textured surface, natural pigment depth`，
  `skill_id=comfyui-sdxl`、`dialect=diffusion_tags`，未混入中文编辑指令；负向词为英文
  `low quality, ...`。作业未显式传 `denoise`，执行器自动用保守去噪保住底图人物姿势、
  猫和天台构图，64 秒完成且未回退云端。
- 原图参考实测（2026-12-25，1664×928 底图，桌面默认提交 1024×1024）：
  1. 风格编辑“把整张图改成油画风格，保留人物姿势和构图”：执行器把底图按 512 框等比
     缩到 512×280、`denoise=0.35`；35.1 秒生成，人物/猫/天台构图保留，画面呈油画笔触。
  2. 内容编辑“把背景换成雪山日落”：输出 512×280、`denoise=0.5`；33.1 秒生成，
     人物姿势与猫仍在原位置，背景整体换成雪山日落；未回退云端。
  对比图与结果保存在 `/tmp/opencode/sdw-local-preserve/`。
- 局部重绘：带 `mask_asset_id` 时自动从 `sd15_i2i` 切换到 `sd15_inpaint`，遮罩由
  `LoadImageMask(channel=red)` 读取，`seed/steps/cfg/denoise` 走作业参数，遮罩外沿用底图。

硬规则：设置 `SDW_REHEARSAL` / `SDW_STUB_RENDER` 时脚本以退出码 3 拒绝打包；
安装内容里出现演练开关也会拒绝。生产包必须使用 `config/models.yaml` 的真实模型。

### 本地模型：下载目录 / 离线导入 / 许可

安装包带 `config/models.lock.yaml`（清单）和 `config/models.yaml`（能力链/资源画像），
但**不打包模型权重**。默认模型根目录是 `%LOCALAPPDATA%\SDWorkflow\models`，
可用 `SDW_MODELS_ROOT` 覆盖（例如指向 ComfyUI 的 `models/`）。清单里的 `target`
都是相对该根目录的路径。

```powershell
sdwd.exe models list --preset h3
sdwd.exe models plan --preset h3      # 只算还缺多少，不写盘
sdwd.exe models install --preset h3   # ModelScope 优先，hf-mirror 回落
sdwd.exe models verify                # 校验已安装文件（大小 + sha256）
sdwd.exe models status                # JSON：每项安装/校验状态 + 根目录
```

- 默认按 `https://modelscope.cn/models/<repo>/resolve/<revision>/<path>` 下载；
  失败回落 `https://hf-mirror.com/<repo>/resolve/<revision>/<path>`。
  `SDW_MODEL_MIRROR=hf` 可让 hf-mirror 优先。
- 下载先写 `<target>.part`，校验体积 + sha256（清单 `sha256` 为空时至少校验体积并打印实测
  sha256）后才改名到目标；失败保留 `.part` 以便续传，**不会覆盖已有文件**。
- 内网/离线部署：在别的机器上下好同名文件，用
  `sdwd.exe models install --id <id> --file D:\weights\xxx.safetensors` 导入。
  文件大小/哈希必须和清单一致，否则不落盘。
- 清单只记录官方公布的 sha256；为空时 `verify`/`install` 会打印实测值，
  建议第一次下载后人工回填到 `config/models.lock.yaml`。
- 许可以清单里的 `license` 字段为准（如 MiniMax H3 Community License、MIT 等）。
  分发或商用前请自行阅读对应模型仓库的许可条款；本项目不代替用户做授权判断。

### HTTPS（自签 CA 或外部证书）

`--lan` 且没有外部证书时，`sdwd` 会自动在 `$SDW_HOME/tls/` 生成一套本地 CA + 叶子证书：

```text
tls/ca.pem            本地 CA（手机只需信任这一张）
tls/ca.key            0600
tls/server.pem        叶子证书（localhost/主机名/私有 IPv4/::1）
tls/server.key        0600
tls/fingerprint.txt   CA DER 的 SHA-256（64 位小写 hex）
```

- 默认 HTTPS 监听 `0.0.0.0:8443`；HTTP 固定回环 `127.0.0.1:18765` 给桌面壳
- `GET /lan/info`（公开）返回 `trust=pin`、指纹、HTTPS 端口和地址候选
- `GET /lan/ca.pem`（公开）下载 CA；手机首次连接信任它即可
- 非回环 HTTPS 启动时必须有 `SDW_TOKEN`（设备配对还没做），否则拒绝启动；
  `--insecure-lan` 仍只用于本地测试的明文模式
- 外部证书优先：同时设置 `SDW_TLS_CERT` + `SDW_TLS_KEY` 时不生成自签
- `SDW_TLS_SELF_SIGNED=1` 可以在不加 `--lan` 时单独启用自签
- `SDW_TLS_SANS` 可追加额外 SAN（逗号分隔）

外部证书写法：

```powershell
$env:SDW_TLS_CERT = "C:\path\fullchain.pem"
$env:SDW_TLS_KEY  = "C:\path\privkey.pem"
$env:SDW_TLS_ADDR = "0.0.0.0:8443"
sdwd.exe --lan --insecure-lan   # 仅本地测试：明文、无鉴权
```

Linux/源码运行同理：

```bash
SDW_TLS_CERT=/etc/caddy/certs/fullchain.pem \
SDW_TLS_KEY=/etc/caddy/certs/privkey.pem \
SDW_TLS_ADDR=0.0.0.0:8443 \
  sdwd --lan
```

- HTTPS 监听默认 `0.0.0.0:8443`（`SDW_TLS_ADDR` 可改）。
- 开了 TLS 后，`--lan` 不会再把 HTTP 暴露到 `0.0.0.0`，HTTP 固定回环
  `127.0.0.1:18765` 给桌面壳；显式 `SDW_ADDR` 仍然优先。
- 手机用 `https://<证书域名>:8443`；Android 客户端直接支持 https。
  证书必须匹配访问域名（例如 `sdw.example.com`，通配符 `*.example.com` 可用）。
- `SDW_TOKEN` 同时作用于 HTTP 和 HTTPS。
- 也可以让 Caddy 终止 TLS，`sdwd` 只留 HTTP 回环：
  ```caddyfile
  sdw.example.com {
      reverse_proxy 127.0.0.1:18765
  }
  ```

冒烟：`scripts/check-tls.sh` 用自签证书起服务，验证 HTTP/HTTPS、`/ui/` 和
证书参数必须成对。

### 代码签名（Authenticode）

安装包和 exe 都能签；证书必须有 **Code Signing EKU**：

```bash
# PFX（推荐，生产）
SDW_CODESIGN_PFX=/path/to/codesign.pfx SDW_CODESIGN_PASSWORD=secret \
SDW_CODESIGN_TIMESTAMP=1 \
  scripts/windows/build-windows.sh --skip-ui

# PEM 证书 + 私钥
SDW_CODESIGN_CERT=/path/to/codesign.crt SDW_CODESIGN_KEY=/path/to/codesign.key \
  scripts/windows/build-windows.sh --skip-ui
```

- `scripts/windows/sign-pe.sh` 先签 `SDWorkflow.exe`、`sdwd.exe` 和随包 `frpc.exe`
  再打 NSIS，最后签安装包；每个文件都用 `osslsigncode verify` 校验。
- 配置了签名证书但 `.env` 未显式设置 `SDW_UPDATE_SIGNER_SHA256` 时，打包脚本会自动
  把叶子证书 SHA-256 写入安装包 `.env`，供自动更新做固定指纹校验。
- 打包脚本会把仓库 `.env` 里的运行时配置直接写进安装包：模型供应商 key/base URL、
  自动更新源与公钥、日志上传地址/Token、P2P/中转 enrollment 配置。安装后由 exe
  同目录 `.env` 自动加载，不需要用户再次配置；安装包因此包含敏感凭据，只应分发给
  可信用户。
- 日志上传只配置了 `SDW_LOG_UPLOAD_URL` 时，打包脚本会读取
  `SDW_LOG_UPLOAD_TOKEN_FILE`（默认 `/etc/sdw-log/token`）补齐 Token；不会把 Token
  打印到构建日志。
- 只接受带 Code Signing EKU 的证书。**TLS/Web 服务器证书（例如 Let's Encrypt
  的 `*.example.com`）会被拒绝，退出码 4**，因为 Windows Authenticode 不认这种用途。
- 私有/自签名测试证书验证时加 `SDW_CODESIGN_VERIFY_CA=<root.crt>`。
- 测试自签名包只用于验证流水线，不能当生产包；生产必须用受信任的代码签名证书，
  建议加 `SDW_CODESIGN_TIMESTAMP=1` 做时间戳。

验收脚本会在 `C:\OEM` 或共享目录发现 `test-codesign.cer` 时把它导入当前用户
Root/TrustedPublisher，并用 `Get-AuthenticodeSignature` 要求安装包和安装后的
`SDWorkflow.exe`、`sdwd.exe`、`frpc.exe` 都是 `Valid`；同时实际执行
`frpc.exe --version` 验证它没有被安全软件隔离或阻止启动。没有测试证书时跳过签名校验。

### 测试代码签名（自签 CA）

没有购买代码签名证书时，可以用自签链验证整条流水线：

```bash
scripts/windows/make-test-codesign.sh /tmp/sdw-codesign
SDW_CODESIGN_PFX=/tmp/sdw-codesign/codesign.pfx SDW_CODESIGN_PASSWORD=sdw-test \
SDW_CODESIGN_VERIFY_CA=/tmp/sdw-codesign/root.crt \
  scripts/windows/build-windows.sh --skip-ui
```

- 脚本生成根 CA + 叶子证书（`extendedKeyUsage=codeSigning`），并把 `notBefore` 回拨
  3/2 天：验收 VM 的时区可能比宿主机偏几个小时，证书落在"未来"会让 Windows 直接判
  `UnknownError`。
- 验收脚本把 `test-codesign.cer` 导入 Root/TrustedPublisher 后要求
  `Get-AuthenticodeSignature` 为 `Valid`；真机实测 installer 与安装后三个 exe（含
  `frpc.exe`）都 `Valid`，未签名包仍被拒（Authenticode），错误签名指纹被拒
  （`signer_mismatch`），签名包更新成功。
- **生产**仍必须用 CA 签发的代码签名证书（PFX + `SDW_CODESIGN_TIMESTAMP=1`）；
  自签证书只在装入了根证书的机器上有效，陌生机器会提示未知发布者。

### 云端 H3（MiniMax 原生协议）

本地 8G 显存跑不动 H3 的 16–21GB 权重时，`models/video` 可以切到云端 H3
（`provider: minimax`）。配置示例（配置页 → 模型 → `models/video`，或 `PUT /api/v1/config/models/video`）：

```json
{
  "enabled": true,
  "provider": "minimax",
  "base_url": "https://api.example.com",
  "model": "MiniMax-H3",
  "api_key_env": "MINIMAX_API_KEY",
  "timeout_secs": 900,
  "resolution": "768P"
}
```

- **域名要和 key 的区域一致**：国内 key 用 `https://api.example.com`，国际 key 用
  `https://api.example.com`。用错域名会返回 `401 invalid api key (2049)`。
- key 由用户自己放进环境变量（或系统环境），配置里只写**变量名**；
  接口、日志、供应商面板只显示「已设置/未设置 + 打码前缀」。
- 单次估价超过 `config/pricing.yaml` 的 `confirmation.threshold_cny`（默认 1 元）会挂起，
  必须在界面确认「确认 / 改用本地 / 取消」，Agent 不能替你确认。
- H3 按秒计价（`pricing.yaml` 的 `minimax.video.MiniMax-H3`，768P 0.50 元/秒、2K 0.80 元/秒），
  6 秒 768P ≈ 3 元；真实用量用 `usage.output_seconds` 回写账本。
- 结果视频自动入库（`video` 素材）并跑自动质检。

真机实测（2026-12-11，生产机 + 安装包 `5722ddc`）：

- 作业：1280×720 / 6s / 24fps / 要声音 → 估价 3.0 元 → 确认 → 3.0 元结算
- 产出 `video/mp4` 1,160,222 字节（SHA-256 `548c2b7b…5b18`），h264 1344×768、24fps、6.58s，
  带 aac 32kHz 双声道（环境声/配乐）
- 证据：`dist/acceptance/cloud-h3/`（成片 + 抽帧 + 说明）
- 这次真实调用暴露了一个账务 bug：失败调用（先前的 401）也被记成花费；已改为
  调用失败即作废预记账（`CostService::release`，只删未 settle 的行）

### 校验

```bash
7z l dist/windows/SDWorkflow-*-setup.exe
sha256sum dist/windows/SDWorkflow-*-setup.exe
scripts/check-packaging.sh     # 安装内容/依赖/演练字符串的自动冒烟
```

### 真机验收

```powershell
powershell -ExecutionPolicy Bypass -File scripts\windows\acceptance.ps1
```

脚本流程：

1. 静默安装 `dist\windows\*-setup.exe`（`/S`），检查两个 exe 都存在（有测试证书时逐个验签）；
2. 检查桌面/开始菜单快捷方式指向 `SDWorkflow.exe` 且不带参数；
   用临时 `SDW_HOME` 启动原生 `SDWorkflow.exe`，确认窗口标题 `SDWorkflow`、
   `/api/v1/health` 正常、自动拉起 1 个 `sdwd.exe --service`，截图后清理；
3. 启动 `sdwd.exe --service`，检查 `/health`、`/api/v1/health`、诊断、同步快照、供应商、
   结构化日志和本机 Cookie；
4. 验证工程/分支/素材 API 数据链、`.sdwpack` 打包导入、审阅、回收站、工作流导出导入、
   中文文件名上传、65MB 413、自动更新、签名、自签 CA、运行中覆盖安装；
5. 调用 `scripts\windows\ux-gui-test.ps1`：用 Windows UI Automation 操作真实 Rune 窗口，
   覆盖九个工作台、启动骨架、P 图、时间轴、3D、Agent、托盘、单实例、关窗后台和退出行为；
6. 删除临时数据、静默卸载。

参数：`-SkipInstall`（复用已安装版本）、`-SkipUninstall`、`-SkipUiTest`、`-KeepHome`、
`-Setup <path>`、`-DataHome <dir>`、`-Artifacts <dir>`、`-ResultPath <file>`、`-Port 8801`、
`-TimeoutSec 120`。

### 自动化 VM 验收（ebk）

Linux 主机没有 Windows 时，可以用 ephemeral-build-kit 起一次性 Windows VM：
把安装包和脚本放进 OEM 目录，开机后 `install.bat` 自动跑 acceptance，结果写回共享目录。

1. OEM 目录（映射到容器 `/oem`，进 Windows 后是 `C:\OEM`）：

```text
install.bat                          # 仓库模板 scripts/windows/ebk-oem/install.bat
sdw-acceptance.ps1                   # 本仓库 scripts/windows/acceptance.ps1
SDWorkflow-setup.exe                 # dist/installers/*-setup.exe
```

2. `install.bat` 会等共享目录、延迟 45 秒（让 noVNC 录制先连上），
   然后运行 acceptance，把 `RESULT_winaccept.json` / 日志 / 截图写回 `\\host.lan\Data`。
   `RESULT` 的 `status=pass` 就是 ebk 的成功标记。

3. 用 ebk-run 跑（`<skill>` 指 ebk 技能目录；`--keep` 保留现场）：

```bash
node <ebk>/scripts/ebk-run.mjs --os-id win10 --run-id winaccept \
  --iso /path/to/Win10.iso --ram 6G --cpu 4 --disk 64G \
  --package-dir /srv/ebk/verify-win/oem \
  --test-dir /srv/ebk/verify-win/tests \
  --workdir /srv/ebk/verify-win/run \
  --boot-settle-sec 60 --test-timeout-min 20 --keep
```

4. 产物：

```text
<test-dir>/RESULT_winaccept.json        # {"status":"pass",...}
<test-dir>/RESULT_uxgui.json            # Rune 原生窗口 UIA 验收结果
<test-dir>/windows-acceptance.log       # UTF-8 步骤日志
<test-dir>/windows-native-default.png   # 原生默认入口窗口截图
<test-dir>/ux-gui.log                   # Rune 原生窗口操作日志
<test-dir>/ux-detail.json               # UIA 检查项与指标
<test-dir>/ux-*.png                     # 工作台、托盘与失败现场截图
<test-dir>/install-deps.log             # 安装期 ffmpeg/ffprobe 下载与校验记录
artifacts/.../page@*.webm               # noVNC 录制
```

### 真实图片 / 视频生成 EBK 剧本

`scripts/windows/ebk-generation.sh` 用同一个 EBK 容器跑真实的 Rune 桌面端图片 → 视频链路：

1. 静默安装当前 Windows 安装包，启动 `SDWorkflow.exe` 与后台服务；
2. 通过本地配置接口把 `models/text`、`models/image`、`models/video` 指向真实火山方舟
   模型（默认 `doubao-seed-2-0-lite-260428` /
   `doubao-seedream-5-0-pro-260628` /
   `doubao-seedance-2-0-fast-260128`）；
3. **通过 Windows UI Automation 真实点击 Rune 界面**：新建工程、在任务页选择
   `image`、填写尺寸/数量/种子/提示词并提交；如果出现云端花费弹窗，脚本只点击界面的
   `cost-approve`，不调用决策接口绕过用户确认；
4. 等待真实作业成功，下载生成的图片并解码检查非空、尺寸合理且不是纯色占位；
5. 切到 `video`，用刚生成的图片作为首帧，再次通过任务页提交并确认花费；
6. 下载视频，用安装包自带的 `ffprobe.exe` / `ffmpeg.exe` 校验视频流、尺寸、时长和
   完整解码；
7. 核对任务输出里的真实 `provider`、`model`、`seed`、尺寸、时长、最终提示词、
   提示词 skill 与任务专属子会话 id，并确认图片/视频使用不同会话；
8. 在 Rune 任务详情中确认参数被拆成多个字段输入框展示，而不是直接渲染 JSON 原文。

运行前需要：可用的 Windows golden、`dist/installers/` 中最新安装包、Docker、
`/dev/kvm`、`/dev/net/tun`，以及用户自己提供的真实 `ARK_API_KEY`（或
`DOUBAO_API_KEY`）。缺少任意一项都会在启动 VM 前以退出码 2 失败；不会降级到演练、
占位图或占位视频。

```bash
# 环境变量直接提供密钥（推荐 .env / secret manager，不要写进仓库）
ARK_API_KEY=... scripts/windows/ebk-generation.sh

# 或从用户自己的 env 文件读取；脚本只在临时 OEM 文件里传递，退出即删除
scripts/windows/ebk-generation.sh \
  --env-file ~/.config/sdw/ark.env \
  --run-id generation-real-1 \
  --keep
```

可选环境变量：`ARK_BASE_URL`、`SDW_GEN_IMAGE_MODEL`、`SDW_GEN_VIDEO_MODEL`、
`SDW_GEN_TEXT_MODEL`、`SDW_GEN_SEED`。主机侧脚本不会打印密钥内容；
临时 OEM 目录权限为 `700`，其中 `generation.env` 权限为 `600`，脚本退出即删除。

默认产物在 `dist/ebk-generation/<run-id>/tests/`：

```text
RESULT_<run-id>.json         # {"status":"pass", ...} 或失败（error_hex，不泄明文）
generation-detail.json       # 同轮结构化指标
generated-image.png|jpg|webp # 真实 API 生成并下载的图片
generated-video.mp4          # 真实 API 生成并下载的视频
generation-*.png             # Rune 窗口截图（含花费确认、图片/视频详情）
generation-gui.log           # UI 操作步骤日志
generation-sdwd.log          # 后台结构化日志
```

EBK 的 `artifacts/.../` 还会收集 `*.json` / `*.log` 和 noVNC 录制；图片与视频原始文件
保留在 `tests/` 目录中。

以下为历史 WebView2 构建的实测记录，保留用于追溯；当前 Windows 桌面端已不包含
WebView2，验收以 Rune 原生窗口的 UIA 用例为准。

| 系统 | 结果 |
|---|---|
| 安装包默认入口切换为 Rune 原生 `SDWorkflow.exe`（`4ec0192f…`） | Win11 golden VM 全量 PASS：静默安装两个 exe；快捷方式指向 `SDWorkflow.exe`（无 `--desktop`）；原生入口窗口/自动拉起 `sdwd.exe --service`/`/api/v1/health`/截图；`sdwd.exe --desktop` 回退单实例/托盘/关窗恢复/CDP `ui_ready text=286`/同源 fetch/真实点击上传/CDP 拖放/Explorer 真拖拽/重复与 0 字节边界/P 图/审阅/桌面设置/`.sdwpack`/搜索/审阅/回收站/工作流导出导入/托盘退出/`SDW_TOKEN` 回环 Cookie/65MB 413/自签 CA/覆盖安装两个 exe 探针替换/卸载全绿 |
| Windows 10 22H2 中文版 + WebView2 158.0.4370.61（6G/4CPU/64G） | PASS：安装 → 单实例（第二次启动退出）→ 托盘显示/退出 → `--desktop` → CDP `ui_ready text=142` → 同源 `fetch` 200 → 真实点击系统文件框上传 1 条 → CDP 文件拖放 1 条 → Explorer 真拖拽 1 条 → 重复/0 字节边界 → 接口确认 3 条 → `.sdwpack` 打包/下载/校验/导入（新工程 3 素材）→ 素材搜索/筛选 → 批量审阅 + 汇总 → 回收站删除/恢复/彻底删除 → 工作流导出/导入 → 分支（main/alt/切换）→ 同步快照 → 供应商状态 → 参考包状态 → 本地模型清单 → 自动化自签 CA HTTPS → 卸载 |
| Windows 10 + 真实 Let's Encrypt 证书（`*.example.com`） | 测试签名包：安装包/exe `Get-AuthenticodeSignature = Valid`；TLS 实例 HTTPS `/health` 200、`/ui/` 200 |
| Windows 10 22H2 日志/诊断（同一镜像） | `SDW_LOG_REQUESTS=1`：`logs/sdwd.log` 有 `startup`/`http_request`；`/api/v1/diagnostics` 计数与 checks 正常；配置页诊断面板（E2E） |
| Windows 10 22H2 更新包 Authenticode（同一镜像） | 未签名安装包默认被拒且不启动安装器；测试证书签名包指纹匹配、`signature=valid` 并静默安装；错误指纹（`signer_mismatch`）被拒；最终未签名发布包走 `SDW_UPDATE_ALLOW_UNSIGNED=1` 测试开关静默安装 PASS |
| Windows 10 22H2 发布包（`9e799b00…`/`b4afe886…`，commit `518f2cb`/`69fdec6`） | 全量 PASS：安装/单实例/托盘/CDP/上传/拖放/诊断/日志/同步快照（schema 19）/供应商/分支/参考包状态/本地模型清单/ComfyUI 工作流/自签 CA HTTPS/未签名更新被拒/静默更新/覆盖安装/运行中卸载 |
| Windows 11 25H2 Consumer en-US 发布包（`9e799b00…`/`b4afe886…`，commit `518f2cb`/`69fdec6`） | 全量 PASS：同上（含自签 CA 指纹/HTTPS/CA 下载、参考包状态、模型清单、分支、平台/设备页），HTTPS 用真实 Let's Encrypt 证书 |
| 自签代码签名包（`b4afe886…`，commit `69fdec6`） | Win10 + Win11 全量 PASS：installer/exe 均 `Valid`、未签名包拒绝、指纹不符拒绝、签名包静默更新、运行中覆盖安装（改名前让位）、运行中卸载。证书是自签 CA（`make-test-codesign.sh`），只在导入根证书的机器上显示受信任 |
| 安装图标 + 依赖自动安装（`b4afe886…`，commit `69fdec6`） | Win10 22H2 + Win11 25H2 全量 PASS：setup/exe 图标与 `app.ico` 的 7 个尺寸逐字节一致；静默安装自动装 ffmpeg b6.0（`install-deps.log` 成功）；覆盖/更新安装跳过已装依赖；WebView2 缺失自动补装 |
| 不弹控制台 + 默认端口 18765（`b4afe886…`，commit `69fdec6`） | Win10 22H2 + Win11 25H2 全量 PASS：release PE 子系统=GUI(2)、`--desktop` 不建控制台；`models`/`update` 等 CLI 输出正常；默认端口 18765 启动与健康检查通过（同源代码 Linux 实测）；安装/更新/覆盖安装/卸载全绿 |
| Win11 标题栏 + 常驻 Agent（`b4afe886…`，commit `69fdec6`） | Win10 22H2 + Win11 25H2 全量 PASS：DWM 深色标题栏（Win11 Mica/圆角，Win10 退化）；右侧 322px Agent 常驻栏（会话下拉/新对话/输入/消息滚动）；「Agent」整页与移动端布局不受影响 |
| WinRT 系统集成（`b4afe886…`，commit `69fdec6`） | Win10 22H2 + Win11 25H2 全量 PASS：安装/启动/更新/覆盖安装不变；AUMID + Toast + 任务栏进度接入桌面壳。自动化验收不创建作业，Toast 视觉与任务栏进度需真实作业触发 |
| 安装包/依赖安装优化 + 强调色跟随（`b4afe886…`，commit `69fdec6`） | Win10 22H2 + Win11 25H2 全量 PASS：首次安装 47–49s、并行下载 ffmpeg/ffprobe、原子替换、覆盖安装跳过；CDP 断言 `window.sdwNative` 存在且 `--accent=#0078d7`；setup 版本信息、旧 `ui/` 清理、nsExec 超时生效 |
| 依赖下载兜底（同一 Win10 镜像） | 故意把 `SDW_FFMPEG_STATIC_VERSION` 指到不存在的版本：npmmirror 两个文件 404 → 自动切 gyan.dev（113.9MB）→ ffmpeg/ffprobe 校验通过；`install-deps.log` 全链路留痕 |
| Adobe 工程支持（`7e7fce99…`，commit `38f3341`） | Win10 22H2 + Win11 25H2 全量 PASS：版本 `2.0.0-alpha.1+sdworkflow.354226e9`；安装包 .env 更新源命中自身、日志上传约 57 KB；PSD 分层打开/编辑/保存（P 图）、prproj 只读导入成分支、FCP7 XML+EDL 交换包、FLA 位图帧读写；PSD 产物用独立 `psd-tools` 校验，真实 PSD 样本解析通过；素材与工程文件全窗口拖放；Playwright 52 passed（新增 adobe.spec），`scripts/check.sh` CHECK OK。Win11 首次运行 HTTPS 握手偶发失败，重跑 PASS（同一安装包） |
| 安装包 .env 更新源 + 打包时间哈希（`10b12e40…`，commit `af706a6`） | Win10 22H2 + Win11 25H2 全量 PASS：安装后从安装包 `.env` 读取更新源检查更新（Ed25519 公钥，显式空关闭）；版本号统一为 `2.0.0-alpha.1+sdworkflow.66245135`，exe 自报版本、安装包文件名、更新清单三者一致；Win10/Win11 真机**不设置任何更新环境变量**直接 `update check` 命中安装包 `.env` 更新源，current_version 与包版本一致（公网抖动时重试 3 次）；签名/未签名/明文 http/指纹拒绝全部通过；Win10/Win11 真机「上传日志」各上传约 56 KB 到本机 `/srv/sdw-logs`；恢复 100.* Tailscale 可达的 UI 测试页（`scripts/dev-8801.sh` + 演示库），视频/音频素材改占位缩略图（不再 422）；安装/启动/托盘/覆盖安装/卸载全绿；Playwright 49 passed，`scripts/check.sh` CHECK OK |
| 配置表单化 + 安装启动修复（`3acf806c…`，commit `ba2bc2e`） | Win10 22H2 + Win11 25H2 全量 PASS：安装完成页改用 `--desktop` 启动（已有后台进程时不再只起服务、不弹窗口）；配置按制作/模型/系统拆分，模型卡片、Agent 审批、ComfyUI 工作流文件导入、工作流节点/输入、桌面/账单/配对/更新/诊断全部表单化；移除通用 JSON 编辑器，DAG/3D 场景 JSON 只保留在折叠高级区；安装/更新/覆盖安装/卸载全绿；Playwright 49 passed，`scripts/check.sh` CHECK OK |
| 工作台打磨 + 前后端分离（`20d08316…`，commit `80166f3`） | Win10 22H2 + Win11 25H2 全量 PASS：可拖拽左栏/Agent 分栏、窄屏抽屉、审阅详情抽屉（含已打回二次确认删除）、任务页工作流运行列表、文件页最近素材、素材源/平台/导出筛选；界面/后台服务各 1 个进程，第二次 `--desktop` 只恢复窗口；默认关窗收进托盘，再次打开恢复；配置 → 桌面可在「最小化托盘 / 退出进程」切换；窗口标题栏图标 `WM_GETICON` 非空；托盘退出前后台都结束；端口占用/数据库损坏仍快速失败；上传/拖放/P 图/更新/覆盖安装/卸载全绿 |
| P 图工作区（第二批，`03c0f0ea…`，commit `17f19cb`） | Win10 22H2 + Win11 25H2 全量 PASS：真实 WebView2 打开 P 图、画布/工具栏渲染、返回剪辑；Playwright 覆盖画笔落笔、导出新素材入库；安装/更新/覆盖安装/卸载全绿 |
| v1 式工作台 + 剪辑区（第一批，`ca79292b…`，commit `8958c12`） | Win10 22H2 + Win11 25H2 全量 PASS：9 个标签切换左栏、素材库/回收站/筛选/批量审阅、预览+多轨时间轴（拖动/修剪/分割/字幕/叠加轨/转场/保存/分支）、配置收纳提示词与工作流、Agent 右侧常驻；真实点击上传、CDP 拖放、资源管理器 OLE 拖放、重复去重、0 字节拒绝全部通过 |
| UI 外壳 / 安装界面还原 v1（`5635caec…`，commit `e64ce53`） | Win10 22H2 + Win11 25H2 全量 PASS：中文欢迎页/完成页（GUI）、`/S` 静默安装、WebView2 CDP、真实点击系统文件框上传、拖拽导入、覆盖安装、运行中卸载 |
| Windows 10 22H2 自动更新（同一镜像） | UNC 清单 + 临时 Ed25519 密钥：`update check` 发现 9.9.9、`apply --dry-run` 下载校验、缺签名/错误 SHA-256/明文 http 被拒、`apply` 静默安装（探针哈希回到原值） |
| Windows 10 22H2 深水区（同一镜像） | `SDW_TOKEN` 桌面壳（回环 Cookie，页面 API/缩略图 200；不带 Cookie 401）、中文文件名上传、65 MB → 413 `payload_too_large`、端口占用/数据库损坏启动诊断（日志 + 非零退出）、运行中覆盖安装（探针哈希回到原值、重启正常）、运行中卸载（关闭实例、exe 删除干净）全部 PASS |
| Windows 11 25H2 Consumer en-US + 自带 WebView2 | 安装/启动/CDP/同源 API 通过；首次登录 “Preparing Windows” OOBE 挡住真实点击，脚本加 `FirstLogonAnim` 等待后，同一镜像复跑单实例/托盘/真实点击/CDP 拖放/Explorer 真拖拽/重复与空文件边界，接口 3 条 PASS |

Windows 11 用官方 en-US Consumer ISO + `--version-url` 安装（本地 zh-CN 零售 25H2 ISO
的 unattend 会被 Setup 忽略，停在产品密钥页）。VM 验收优先用 Win10 22H2、
官方 en-US Consumer 25H2 或 dockur 支持的版本。

实现细节：现代码路径由 `acceptance.ps1` 启动独立 `sdwd.exe --service` 验证 HTTP/API，
再调用 `ux-gui-test.ps1` 用 UIAutomation + Win32 鼠标事件操作真实 Rune 原生窗口；
不再启动 WebView、CDP 或远程调试端口。

注意：noVNC 录制可能漏掉硬件合成的窗口（画面里只有桌面），窗口是否真的出现要看
`windows-desktop.png`（guest 内 GDI 截图）。

## Android

### 产物

```text
dist/android/SDWorkflow-<SDW_VERSION>-release.apk
dist/android/SDWorkflow-<SDW_VERSION>-debug.apk      (仅本地调试，不用于交付)
```

`SDW_VERSION` 与桌面端完全一致，例如
`2.0.0-alpha.1+sdworkflow.94558fed`。APK 的 `versionName`、Rune Android 客户端内嵌版本、
更新清单顶层 `version` 和 `mobile.version` 全部复用这一值，不再保留独立的
`SDW_ANDROID_VERSION_NAME`。

v2 手机端是原生 Rune 客户端，连接阶段保留独立的配对/地址设置页，连接成功后切到
`dev.rune.RuneView`，与桌面端共用同一份 Rust 界面代码：

- 输入电脑的局域网地址（例如 `http://192.168.1.10:18765`），或扫码/输入配对码；
- 桌面端需要用 `--lan` 监听局域网；
- 连接成功后把实际 `api_base` 与设备 token 写入应用私有目录的 `rune-runtime.json`，
  Rune 的 API 客户端只读取该文件，不在安装包或日志里保存 token；
- 窄屏按安全区和键盘高度留白，侧栏与主区上下堆叠；媒体预览走 Android MediaCodec
  `RuneMediaPlayer`，不再依赖 `ffmpeg` 命令；剪映草稿与文件管理器操作明确提示到电脑端完成；
- 不加载 WebView，也不需要 `/ui/` 静态资源；
- 支持验收/调试用 intent extra：`adb shell am start -n com.sdworkflow.app/.MainActivity -e server_url http://10.0.2.2:18765`；
- 任务通知：Android 13+ 首次进入任务界面时请求通知权限；前台轮询与后台 `TaskWatchService`
  （前台服务 + 低优先级常驻通知）共用同一套作业状态判定，任务创建/完成/失败/自动检查通过
  rune-notify 发系统通知，点击通知会打开对应工程、审阅素材或任务详情并清理 Intent extras；
  后台服务在应用回到前台时停止；通知通道（`rune.notifications.default` / `.silent` /
  `.urgent` / `.urgent.silent` 与后台监听通道）均注册为中文名称（任务通知、任务通知（静默）、
  紧急任务通知、紧急任务通知（静默）、后台任务提醒）；
- 日志标记：`connect <url>` / `connect_error invalid_url` / `rune_ready base=<url>` /
  `Rune: ui_ready text=<n>`；通知相关有 `notification_permission_request` /
  `notification_permission granted=<bool>` / `notification_intent handled=<bool>` /
  `task_watch_start` / `task_watch_foreground` / `task_watch_stop`；
- 支持配对码换 iroh P2P ticket，失败回落中转地址；连接健康检查失败会自动用设备 token
  请求新 ticket 并重新打洞；设备 token 保存在本机；
- 设置页提供「扫码配对」入口，扫描桌面端二维码后提取一次性配对码并走 P2P 优先连接；
- 当前没有平台扫码登录、CA 指纹或客户端证书；
- 只允许 http/https：显式写 `ftp://` 等其它 scheme 直接拒绝，缺 scheme 时补 `http://`；
- 桌面端配好 `SDW_TLS_*` 后可直接填 `https://<证书域名>:8443`；Let's Encrypt 证书无需额外信任；
  地址非法会停在设置页提示；
- 原生库初始化或连接失败会回到设置页并显示错误。

### 构建

依赖：Android SDK Platform 34 + Build-Tools 35.0.0 + JDK 17、Android NDK，以及：

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
```

```bash
scripts/android/build-apk.sh              # release（默认）
scripts/android/build-apk.sh --release    # 同上
scripts/android/build-apk.sh --debug      # 仅本地调试
scripts/android/build-apk.sh --install    # 构建并 adb install -r
scripts/build-installers.sh --android-only # 默认交付 release
```

`scripts/android/build-apk.sh` 会先按 `SDW_ANDROID_ABIS` / 模式映射 ABI，用 NDK clang
交叉编译 `crates/sdw-android` 生成 `libsdw_android.so`，裁掉调试符号并校验 `JNI_OnLoad`，
输出到 `target/android/jniLibs/<abi>/` 供 Gradle 打包。release 会优先复用
`android/keystore.properties`；没有时自动生成
`android/keystore/sdworkflow-release.jks` 和随机密码配置（均已被 gitignore）。
release 原生库使用独立的 `android-release` profile（Fat LTO、`panic=abort`、单代码生成单元），
并关闭移动端不用的 Rune 无障碍桥接/CPU 首帧渲染与 HTTP multipart/stream 特性；
`libiroh_ffi.so` 来自上游 AAR，脚本保持其完整符号与 P2P 能力，不做有损裁剪。
APK 内的 `.so` 以 Deflate 压缩，安装时由系统解压；ELF 段仍由 NDK 按 16 KB 页对齐。
构建后用 `zipalign -P 16` 对齐 APK，再用 `apksigner` 重新签名，并校验
`zipalign -c -P 16 4`、APK 签名、release 不包含 `application-debuggable` 以及所有
原生库都不是 `Stored`。
release 默认只交付 `arm64-v8a`，避免把模拟器 `x86_64` 和旧机 `armeabi-v7a` 的
iroh / Rune 原生库一起塞进安装包；`--debug` 仍包含三套 ABI 供模拟器验收。需要覆盖旧机时
可用 `SDW_ANDROID_ABIS=arm64-v8a,armeabi-v7a` 显式指定。同时排除 `computer.iroh`
通用 JAR 里携带的 macOS/Linux/Windows 宿主库，避免把约 11 MB 无关桌面包塞进 APK。

### 云端 H3（MiniMax 原生协议）

本地 8G 显存跑不动 H3 的 16–21GB 权重时，`models/video` 可以切到云端 H3
（`provider: minimax`）。配置示例（配置页 → 模型 → `models/video`，或 `PUT /api/v1/config/models/video`）：

```json
{
  "enabled": true,
  "provider": "minimax",
  "base_url": "https://api.example.com",
  "model": "MiniMax-H3",
  "api_key_env": "MINIMAX_API_KEY",
  "timeout_secs": 900,
  "resolution": "768P"
}
```

- **域名要和 key 的区域一致**：国内 key 用 `https://api.example.com`，国际 key 用
  `https://api.example.com`。用错域名会返回 `401 invalid api key (2049)`。
- key 由用户自己放进环境变量（或系统环境），配置里只写**变量名**；
  接口、日志、供应商面板只显示「已设置/未设置 + 打码前缀」。
- 单次估价超过 `config/pricing.yaml` 的 `confirmation.threshold_cny`（默认 1 元）会挂起，
  必须在界面确认「确认 / 改用本地 / 取消」，Agent 不能替你确认。
- H3 按秒计价（`pricing.yaml` 的 `minimax.video.MiniMax-H3`，768P 0.50 元/秒、2K 0.80 元/秒），
  6 秒 768P ≈ 3 元；真实用量用 `usage.output_seconds` 回写账本。
- 结果视频自动入库（`video` 素材）并跑自动质检。

真机实测（2026-12-11，生产机 + 安装包 `5722ddc`）：

- 作业：1280×720 / 6s / 24fps / 要声音 → 估价 3.0 元 → 确认 → 3.0 元结算
- 产出 `video/mp4` 1,160,222 字节（SHA-256 `548c2b7b…5b18`），h264 1344×768、24fps、6.58s，
  带 aac 32kHz 双声道（环境声/配乐）
- 证据：`dist/acceptance/cloud-h3/`（成片 + 抽帧 + 说明）
- 这次真实调用暴露了一个账务 bug：失败调用（先前的 401）也被记成花费；已改为
  调用失败即作废预记账（`CostService::release`，只删未 settle 的行）

### 校验

```bash
/opt/android-sdk/build-tools/35.0.0/aapt dump badging dist/android/*-release.apk
/opt/android-sdk/build-tools/35.0.0/zipalign -c -P 16 4 dist/android/*-release.apk
/opt/android-sdk/build-tools/35.0.0/apksigner verify --verbose dist/android/*-release.apk
unzip -l dist/android/*.apk
scripts/check-packaging.sh     # 包名/版本/启动 Activity/16 KB 对齐/签名/DEX
```

### 真机/模拟器验收

```bash
scripts/android/acceptance.sh                                   # 自动起 emulator + 本地 sdwd
scripts/android/acceptance.sh --url http://192.168.1.10:18765    # 真机连电脑的局域网地址
scripts/android/acceptance.sh --no-emulator --serial <serial>   # 用已连接设备
scripts/android/acceptance.sh --apk dist/android/xxx.apk --no-server
```

流程：

1. 需要时用 `target/release/sdwd`（或 debug）起 `--lan`，`SDW_HOME` 放
   `dist/acceptance/android/server-home`；
2. 需要时无窗口启动 AVD（默认 `sdw-test`），等 `sys.boot_completed=1`；
3. `adb install -r -t`；
4. 边界：先用 `server_url=ftp://bad` 启动，必须出现 `connect_error invalid_url`
   且不能切到 Rune；
5. 优先 `adb reverse tcp:<port> tcp:<port>`，默认连接 `http://127.0.0.1:<port>`
   （支持 reverse 的真机也能直接用）；不支持 reverse 的模拟器退回 `10.0.2.2`；
6. `am start -e server_url <url>`；
7. 等 logcat `ui_ready text=<n>`（Rune 已连接服务并渲染出内容），
   遇到 `rune_init_failed` / `p2p_recovery_failed` / `connect_error` 直接失败；
8. `screencap` 多抓几次取最大，存 `dist/acceptance/android/android-rune.png`；
9. 停本地服务、移除 reverse、关掉自己启动的模拟器。

`--url` 可覆盖地址（例如真机走局域网 `http://192.168.1.10:18765`）；
`--keep` 保留模拟器；`--no-server` 复用已在 18765 上的服务。

## 公网连接（P2P + 中转，2026-12-11）

安装包包含 `frpc.exe` 和 `.env`（enrollment token/日志上传/更新源只随包分发，
不进仓库）；桌面启动后自动向 `SDW_RELAY_ENROLL_URL` 申请链路，并起
`127.0.0.1:18466` 的公网边界监听。手机优先 P2P，失败回退中转。

为降低 Windows Defender 对隧道客户端的误报，Windows 构建在进入 NSIS 前用同一
Code Signing 证书给 `frpc.exe` 做 Authenticode 签名（含 PE checksum），安装包冒烟
会验证 `frpc.exe` 的签名链，真机验收会验证安装后的 `frpc.exe` 签名有效且能启动。
自签测试证书只用于验证流水线；生产必须使用公共 CA 签发的代码签名证书与 RFC3161
时间戳。若正式发布版本仍被 Defender 误报，应向 Microsoft 提交样本复核。

跳板机（example，Ubuntu 24.04）新增：

| 组件 | 位置 | 说明 |
| --- | --- | --- |
| `sdw-iroh-relay` | `/usr/local/bin/iroh-relay`，`/etc/sdw-relay/iroh-relay.toml` | iroh-relay 1.5.0；TLS 127.0.0.1:8446（证书复用 `*.example.com`），由 443 的 SNI 分流器转入 |
| `sdw-coord` | `/usr/local/bin/sdw-coord`，:8100 | 配对码 → ticket；只存 sha256，TTL ≤ 15 分钟，announce 30/分、lookup 60/分 |
| nginx 链路 vhost | `/etc/nginx/sites-enabled/sdw-links`，127.0.0.1:4453 | 按 Host 从 `sdw-links-map.conf` 选 frp 上游，终止 TLS |
| `sdw-link`（改造） | `/usr/local/bin/sdw-link` | 新链路 `mode=nginx`：单级域名 `sdw-<id>.example.com` + Cloudflare A 记录 + nginx map reload；老链路保持 SNI 透传 |
| DNS | `relay.example.com` A 203.0.113.10 | 证书覆盖（`*.example.com`） |

验收证据：

- Win11 生产机（家宽 NAT）→ 桌面：`p2p_probe` 45 ms，路径 `relay:https://relay.example.com/`；
  `dist/acceptance/p2p/windows-relay-probe.txt`
- Android 模拟器：配对码 → 协调服务 → P2P（relay）→ 配对 → UI + SSE「实时」；
  `dist/acceptance/p2p/android-p2p.log` / `android-p2p-live.png`
- 同一模拟器、桌面 `SDW_P2P=0`：P2P 12 秒超时 → 自动回退
  `https://sdw-x8ay9jutk7.example.com/`，UI 正常
- 中转端到端自检：`probe_ok=true`（45–114 ms）；`dist/acceptance/p2p/relay-status.json`
- Win11 生产机（中文计算机名「初霁」）实测：自签 CA 生成 + `--lan` 启动正常
  （修复前 `rcgen: Invalid IA5String` 直接退出）；中转自检 `probe_ok=true`（553 ms）

安全边界：公网入口（P2P 隧道和 frpc 共用的 18466）不下发管理 token Cookie；
设备管理/生成配对码/撤销/花费确认/诊断/中转状态一律 403；更新入口仅对已认证设备开放，
手机可更新自身或桌面端；除配对兑换和中转自检外，health/OpenAPI/UI 与业务接口都要 token，
配对兑换限流。协调服务发布配对码和链路池探活也校验 enrollment token。
中转的 TLS 在跳板机 nginx 终止（跳板机可见设备 token 级明文），要端到端加密走 P2P。


## 已知限制

- Windows 安装包支持自动更新：更新源/公钥来自打包环境 `.env` 并写入安装包 `.env`（清单 + Ed25519 + SHA-256，见 `updates.md`），显式空关闭；代码签名、单实例、托盘、覆盖安装已支持。
- Windows VM 验收覆盖安装/启动/Rune 原生窗口与 UIA/同源 API；上传、拖放的极端手势仍需真机复核。
- Windows 11 25H2 ISO 的 unattend 会被 Setup 忽略（停产品密钥页），VM 验收先用 Win10 22H2 或 dockur 支持的 Win11 ISO。
- noVNC 录制可能漏掉硬件合成窗口，窗口证据以 guest 内 `windows-desktop.png` 为准。
- Android Rune 端的手势交互仍需人工在真机点一次；自动化只覆盖
  安装、连接、原生界面挂载和截图。
- Android 端是 v2 的远程客户端，不运行 `sdwd`，也不支持离线。
- 打包脚本不下载 ComfyUI / Python / ffmpeg / Whisper 本体，也不下载模型权重；
  权重由 `sdwd models install` 在目标机器上下载或离线导入。
