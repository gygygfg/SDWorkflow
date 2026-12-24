# ADR-0019：Windows 桌面壳与 Android 最小客户端（两侧均已改用 Rune）

- 状态：Windows 部分已废止（2026-12-22 起由 Rune 原生桌面端取代）；Android WebView 部分已废止（2026-12-23 起由共享 Rune 原生客户端取代）
- 日期：2026-12-07

## 背景

v2 的 `sdwd` 是纯 HTTP 服务。要交付给普通用户，Windows 需要一个“双击即用”的窗口，
Android 需要一个能连到桌面端的客户端。v1 的桌面壳、配对、CA、P2P 都还没有迁移。

## 决策

### Windows（历史方案，已废止）

- `sdwd` 增加 `--desktop`：后台线程启动 axum，主线程用 `wry` + `tao` 打开 WebView2，
  地址指向 `http://127.0.0.1:8801/ui/`。
- `--lan` 把监听地址改成 `0.0.0.0:8801`，但 WebView 仍访问 `127.0.0.1`。
- 安装包只带 `SDWorkflow.exe`、`WebView2Loader.dll`、`app.ico`、`ui/dist` 和
  `config/defaults.yaml|pricing.yaml|budget.yaml`，不下载运行时内核。
- 安装器用 NSIS，装到当前用户目录，创建开始菜单/桌面快捷方式，参数 `--desktop`。
- 单实例：`--desktop` 用命名互斥量 `Local\SDWorkflowDesktop`；第二个进程
  `FindWindowW` 找到已有窗口后 `ShowWindow/SetForegroundWindow`，然后退出。
- 系统托盘：Win32 隐藏窗口 + `Shell_NotifyIconW`，菜单“显示 SDWorkflow / 退出”；
  托盘窗口类名 `SDWorkflowTray`，命令 ID 1001/1002 供验收直接 PostMessage。
- `scripts/windows/build-windows.sh` 检测 `SDW_REHEARSAL` / `SDW_STUB_RENDER`，
  命中直接退出 3；安装内容里出现这些字符串也拒绝。

### Android

- v2 暂不迁移 v1 的二维码/CA/TLS/P2P。手机端是一个最小 WebView 壳：
  输入局域网地址、保存、加载 `/ui/`、主框架失败回设置页。
- 移除 v1 的 iroh/zxing/配对源码，避免 APK 依赖 v2 服务端没有的能力。
- debug APK 仅用于本地调试；交付默认 release，脚本自动生成本地自签 key，并复用
  `android/keystore.properties`，构建后执行 16 KB 页对齐和重新签名。

### 验收（Windows 为历史方案，已废止）

- Windows：`SDW_WEBVIEW_DEBUG_PORT` 仅给 WebView2 加 `--remote-debugging-port`，
  `scripts/windows/acceptance.ps1` 用 CDP 确认 `/ui/` 页面目标、React 挂载、
  同源 API 和截图；不设置变量时启动行为不变。
- Android：`MainActivity` 支持 `server_url` intent extra，并输出 `page_loaded` /
  `page_error` / `ui_ready` 日志；`scripts/android/acceptance.sh` 用这些标记判定成功。
- 两条链路都只产出 `dist/acceptance/` 下的验收日志和截图，不写业务数据。

## 后果

- Windows 有可安装、可启动的交付物，UI 通过本地 HTTP 加载，上传/拖放等浏览器能力
  与网页端一致。
- Android 只能作为桌面端的局域网客户端；没有 token 注入，`SDW_TOKEN` 模式下不可用。
- 可选 HTTPS：`SDW_TLS_CERT`/`SDW_TLS_KEY`/`SDW_TLS_ADDR` 额外起一个 TLS 监听
  （默认 `0.0.0.0:8443`）；TLS 打开时 `--lan` 的 HTTP 仍只绑回环给桌面壳。
- 桌面壳没有自动更新；代码签名后续按需补。单实例、系统托盘和可选 HTTPS 已支持。
- Android 截图验收在模拟器上跑通；Windows CDP 验收脚本需在真 Windows 上执行一次，
  上传/拖放的真手势仍要人工点。

## 补充：Windows 桌面端已改为纯 Rune 原生（2026-12-22）

- 安装包只带 `SDWorkflow.exe`（Rune 原生桌面端）与 `sdwd.exe`（后台服务 / CLI）。
  `sdwd --desktop`、`WebView2Loader.dll`、wry/tao 和 CDP 验收路径均已删除。
- `SDWorkflow.exe` 启动后先渲染完整窗口骨架，再由后台线程连接或拉起同目录
  `sdwd.exe --service`；连接失败时在骨架内显示原因和重试入口。
- 单实例、系统托盘、关闭行为、WinRT Toast 与快捷方式均由原生端/后台服务承担；
  Windows 真机界面验收改用 `scripts/windows/ux-gui-test.ps1` 的 UIAutomation 流程。
- 当时 Android 仍使用最小 WebView 客户端访问 `/ui/`，不属于本次 Windows 桌面端清理范围。

## 补充：Android 端也改为 Rune 原生（2026-12-23）

- `MainActivity` 保留扫码配对、设备 token、iroh P2P、局域网/公网中转和自动重新打洞；
  连接验证成功后，把实际 `api_base` 与 token 原子写入应用私有目录的
  `rune-runtime.json`，再切换到 `dev.rune.RuneView`。
- Android 端由 `crates/sdw-android` 生成 `libsdw_android.so`，通过源码复用桌面端同一份
  API 客户端、状态、布局、时间轴、审阅、Agent、相册和窄屏适配；视频预览走 Rune
  MediaCodec 原生表面，不再加载 `/ui/`。
- `scripts/android/build-apk.sh` 交叉编译各 ABI 的 Rune 原生库并校验 `JNI_OnLoad`；
  `scripts/android/acceptance.sh` 检查 APK 内的 `lib/<abi>/libsdw_android.so`、logcat
  `ui_ready text=<n>` 和真实截图。
