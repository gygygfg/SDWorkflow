#!/usr/bin/env bash
# 打包 + 真机验收脚手架自检：不依赖 Windows/Android 真机。
#
#   scripts/check-packaging.sh
#
# 分三层：
#   1. 源文件/脚本存在、关键接线正确（Rune 原生桌面端、server_url、ui_ready 标记）；
#   2. 演练/占位开关门禁（build-windows.sh 退出码 3）；
#   3. 已有产物冒烟：NSIS 安装包内容/依赖/无演练字符串，APK 包名/版本/签名/DEX。
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
TMP_ROOT="${SDW_CHECK_TMPDIR:-$ROOT/target/tmp}"
mkdir -p "$TMP_ROOT"
export TMPDIR="$TMP_ROOT" TEMP="$TMP_ROOT" TMP="$TMP_ROOT"
# shellcheck source=scripts/lib/load-env.sh
. "$ROOT/scripts/lib/load-env.sh"
sdw_load_env
WORKSPACE_VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2 || echo 2.0.0-alpha.1)"

fail() {
  echo "PACKAGING FAIL: $*" >&2
  exit 1
}
note() { echo "  - $*"; }

# ---- 1. 源文件与接线 ----
[ -f scripts/windows/build-windows.sh ] || fail "缺 Windows 构建脚本"
[ -f scripts/windows/installer.nsi ] || fail "缺 NSIS 安装脚本"
[ -f scripts/windows/acceptance.ps1 ] || fail "缺 Windows 真机验收脚本"
[ -f scripts/android/build-apk.sh ] || fail "缺 Android 构建脚本"
[ -f scripts/android/acceptance.sh ] || fail "缺 Android 真机验收脚本"
[ -f scripts/build-installers.sh ] || fail "缺一键打包脚本"
[ -f scripts/update/publish.sh ] || fail "缺自动更新发布脚本"
grep -q 'AUTO_PUBLISH=1' scripts/build-installers.sh \
  || fail "一键打包脚本默认没有开启自动发布"
grep -q 'scripts/update/publish.sh' scripts/build-installers.sh \
  || fail "一键打包脚本没有调用自动更新发布"
grep -q -- '--no-publish' scripts/build-installers.sh \
  || fail "一键打包脚本缺少 --no-publish 开关"
grep -q -- '--notes' scripts/build-installers.sh \
  || fail "一键打包脚本缺少 --notes 发布说明"
grep -Fq 'OUT_STAGE="$(mktemp -d' scripts/build-installers.sh \
  || fail "一键打包脚本没有先在隐藏临时目录构建产物"
grep -Fq 'sha256sum "${DELIVERABLES[@]}" > SHA256SUMS.txt' scripts/build-installers.sh \
  || fail "一键打包脚本没有按实际交付产物生成 SHA256SUMS.txt"
grep -Fq 'Windows 构建没有关闭 Rune inspect/测试工具链' scripts/build-installers.sh \
  || fail "一键打包脚本没有禁止默认产物携带 Rune inspect/测试工具链"
if grep -Eq '^[[:space:]]*rm -rf "\$OUT"[[:space:]]*$' scripts/build-installers.sh; then
  fail "一键打包脚本会在构建前清空正式产物目录，导致并发检查看到空目录"
fi
grep -Fq 'BUILD_OUT="$(mktemp -d' scripts/windows/build-windows.sh \
  || fail "Windows 打包脚本没有在隐藏临时目录生成安装包"
[ -f android/app/src/main/AndroidManifest.xml ] || fail "缺 Android Manifest"
[ -f android/app/src/main/java/com/sdworkflow/app/MainActivity.kt ] || fail "缺 MainActivity.kt"
[ ! -d third_party/webview2 ] || fail "third_party/webview2 已移除（桌面端不再使用 WebView）"
if grep -Eq '^\s*(tao|wry)\s*=' crates/sdwd/Cargo.toml; then
  fail "sdwd 仍依赖 tao/wry（Windows WebView 桌面壳应已删除）"
fi
[ ! -f crates/sdwd/src/desktop.rs ] || fail "crates/sdwd/src/desktop.rs 已移除（桌面窗口走 Rune 原生端）"
[ -f crates/sdwd/src/platform.rs ] || fail "缺少 sdwd Windows 平台集成 platform.rs"

grep -q 'File "${SRCDIR}\\SDWorkflow.exe"' scripts/windows/installer.nsi \
  || fail "NSIS 没安装原生默认入口 SDWorkflow.exe"
grep -q 'File "${SRCDIR}\\sdwd.exe"' scripts/windows/installer.nsi \
  || fail "NSIS 没安装后台服务 sdwd.exe"
grep -q 'File /nonfatal "${SRCDIR}\\frpc.exe"' scripts/windows/installer.nsi \
  || fail "NSIS 没安装随包 frpc.exe"
grep -q 'File /r "${SRCDIR}\\ui"' scripts/windows/installer.nsi || fail "NSIS 没带 ui/dist"
grep -q 'File /r "${SRCDIR}\\config"' scripts/windows/installer.nsi || fail "NSIS 没带 config"
[ -f config/library/style-frames/flat-vector.jpg ] \
  || fail "缺少随包真实风格首帧 config/library/style-frames/flat-vector.jpg"
[ -f config/library/character-thumbnails/01900000-0000-7000-8000-000000000201.jpg ] \
  || fail "缺少随包真实角色缩略图"
grep -q 'File /nonfatal "${SRCDIR}\\.env"' scripts/windows/installer.nsi \
  || fail "NSIS 没带安装包运行时 .env（安装后免配置）"
grep -q 'DASHSCOPE_API_KEY' scripts/windows/build-windows.sh \
  || fail "打包脚本没把模型供应商配置写入安装包 .env"
grep -q 'SDW_LOG_UPLOAD_TOKEN_FILE' scripts/windows/build-windows.sh \
  || fail "打包脚本没有从本机 token 文件补齐日志上传配置"
grep -q 'usesCleartextTraffic="true"' android/app/src/main/AndroidManifest.xml \
  || fail "Android 没允许局域网 HTTP"
grep -q 'MainActivity' android/app/src/main/AndroidManifest.xml \
  || fail "Android Manifest 没注册 MainActivity"
grep -q 'buildToolsVersion = "35.0.0"' android/app/build.gradle.kts \
  || fail "Android 没有使用提供 16 KB 对齐能力的 Build-Tools 35"
grep -Fq 'System.getenv("SDW_VERSION")' android/app/build.gradle.kts \
  || fail "Android versionName 没有复用桌面端的 SDW_VERSION"
if grep -q 'SDW_ANDROID_VERSION_NAME' android/app/build.gradle.kts scripts/android/build-apk.sh; then
  fail "Android 仍保留独立版本号覆盖入口"
fi
grep -Fq 'VERSION="$SDW_VERSION"' scripts/android/build-apk.sh \
  || fail "Android 构建没有保留完整共享版本号"
grep -Fq 'MOBILE_VERSION="$VERSION"' scripts/update/publish.sh \
  || fail "更新清单的移动端版本没有复用桌面端版本"
grep -Fq 'env!("SDW_APP_VERSION")' crates/sdw-desktop/src/app.rs \
  || fail "Android 客户端没有嵌入共享版本号"
[ -f crates/sdw-android/build.rs ] || fail "缺少 Android 共享版本 build.rs"
grep -Fq 'SDW_APP_VERSION' crates/sdw-android/build.rs \
  || fail "Android build.rs 没有注入共享版本号"
grep -q 'useLegacyPackaging = true' android/app/build.gradle.kts \
  || fail "Android 没有启用 APK 内原生库压缩"
grep -q 'isDebuggable = false' android/app/build.gradle.kts \
  || fail "Android release 没有明确关闭 debuggable"
grep -q 'SetCompressorDictSize 64' scripts/windows/installer.nsi \
  || fail "Windows 安装器没有启用 64 MB LZMA 压缩字典"
grep -q 'zipalign" -P 16 -f 4' scripts/android/build-apk.sh \
  || fail "Android 构建脚本没有按 16 KB 页对齐 APK"
grep -q 'zipalign" -c -P 16 4' scripts/android/build-apk.sh \
  || fail "Android 构建脚本没有校验 16 KB 页对齐"
grep -q 'apksigner" sign' scripts/android/build-apk.sh \
  || fail "Android 构建脚本没有在对齐后重新签名"
grep -q 'ANDROID_DEBUG=0' scripts/build-installers.sh \
  || fail "一键打包默认没有构建 Android release APK"
grep -Fq '"darwin-aarch64/**"' android/app/build.gradle.kts \
  || fail "Android 打包没有排除 iroh 的桌面宿主库"

# Windows 桌面端只保留 Rune 原生入口；WebView 回退与调试端口已彻底删除。
if grep -Eq '(^|[^A-Za-z])(wry|tao|WebView2Loader)([^A-Za-z]|$)' \
  crates/sdwd/Cargo.toml crates/sdwd/src/*.rs \
  scripts/windows/build-windows.sh scripts/windows/installer.nsi; then
  fail "Windows 桌面端仍残留 WebView/wry/tao/WebView2Loader"
fi
if grep -q -- '--desktop' scripts/windows/acceptance.ps1 scripts/windows/ux-gui-test.ps1 \
  scripts/windows/build-windows.sh scripts/windows/installer.nsi scripts/windows/ebk-oem/install.bat; then
  fail "Windows 验收/安装脚本仍调用已删除的 --desktop"
fi
grep -q 'ux-gui-test.ps1' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收脚本没有调用 Rune 原生 UI 验收"
grep -q 'startup_shows_skeleton_before_backend_is_ready' crates/sdw-desktop/src/main.rs \
  || fail "桌面端没有启动占位骨架测试"
grep -q 'ensure_service_connection' crates/sdw-desktop/src/app.rs \
  || fail "桌面端没有异步连接/拉起后台服务"
grep -q 'boot-skeleton' crates/sdw-desktop/src/ui.rs \
  || fail "桌面端没有窗口启动骨架视图"
grep -q 'rune::Tray::new' crates/sdw-desktop/src/main.rs \
  || fail "Rune 原生桌面端没有托盘"
grep -q 'rune::single_instance' crates/sdw-desktop/src/main.rs \
  || fail "Rune 原生桌面端没有单实例"

# ebk OEM hook：Windows VM 自动验收的入口。
[ -f scripts/windows/ebk-oem/install.bat ] || fail "缺 scripts/windows/ebk-oem/install.bat"
grep -q 'sdw-acceptance.ps1' scripts/windows/ebk-oem/install.bat \
  || fail "OEM install.bat 没跑 acceptance.ps1"
grep -q 'RESULT_winaccept.json' scripts/windows/ebk-oem/install.bat \
  || fail "OEM install.bat 没写 RESULT_winaccept.json"
if grep -qi 'WebView2' scripts/windows/ebk-oem/install.bat; then
  fail "OEM install.bat 仍安装 WebView2 运行时"
fi
grep -q 'UIAutomationClient' scripts/windows/ux-gui-test.ps1 \
  || fail "Rune 原生 UI 验收没有使用 UIAutomation"
grep -q 'Start-Process -FilePath $script:DefaultExe' scripts/windows/ux-gui-test.ps1 \
  || fail "Rune 原生 UI 验收没有启动 SDWorkflow.exe"
grep -q 'assets-panel' ui/src/features/projects/ProjectView.tsx \
  || fail "前端素材面板没有拖放区域"
[ -f scripts/windows/sign-pe.sh ] || fail "缺 Authenticode 签名脚本"
grep -q 'Code signing : Yes' scripts/windows/sign-pe.sh \
  || fail "签名脚本没有校验 Code Signing EKU"
grep -q 'SDW_CODESIGN_PFX' scripts/windows/build-windows.sh \
  || fail "打包脚本没接签名证书"
grep -q 'Get-AuthenticodeSignature' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没校验签名"

# 设备 token + 本机 UI：回环打开 UI 必须自动下发 Cookie，否则 SDW_TOKEN 模式下浏览器全 401。
grep -q 'loopback_ui_cookie' crates/sdwd/src/http/middleware.rs \
  || fail "没有回环 UI 的 token Cookie 中间件"
grep -q 'into_make_service_with_connect_info' crates/sdwd/src/main.rs \
  || fail "服务没接 ConnectInfo（回环 Cookie 拿不到对端地址）"
grep -q 'SDW_TOKEN 验收' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测 SDW_TOKEN"
grep -q '启动失败诊断验收' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测启动失败诊断"
grep -q 'fn run_service' crates/sdwd/src/main.rs \
  || fail "sdwd 缺后台服务入口"
grep -q 'Start-Process -FilePath $Exe -ArgumentList "--service"' scripts/windows/acceptance.ps1 \
  || fail "Windows 启动失败诊断没有用后台服务入口"
grep -q '覆盖安装验收' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测覆盖安装"
grep -q 'CloseRunningApp' scripts/windows/installer.nsi \
  || fail "安装器升级前没有关闭正在运行的旧实例"
grep -q 'SetOverwrite on' scripts/windows/installer.nsi \
  || fail "安装器没有强制覆盖文件"
grep -q 'Get-FileHash' scripts/windows/acceptance.ps1 \
  || fail "覆盖安装验收没有用哈希探针确认 exe 真被替换"
grep -q 'FailedToBufferBody::LengthLimitError' crates/sdwd/src/http/extractors.rs \
  || fail "超限上传没有结构化映射 413"
grep -q 'ui_no_store' crates/sdwd/src/http/middleware.rs \
  || fail "UI 文档没有禁用缓存（覆盖安装后可能引用旧资源）"
grep -q 'Call CloseRunningApp' scripts/windows/installer.nsi \
  && grep -q 'Call un.CloseRunningApp' scripts/windows/installer.nsi \
  || fail "安装/卸载没有都关闭运行中的实例"
grep -q 'CreateShortcut .*"$INSTDIR\\${APP_EXE}" "" ' scripts/windows/installer.nsi \
  || fail "默认快捷方式没有直接指向 SDWorkflow.exe（应无参数）"
grep -q 'ExecShell "open" '\''"$INSTDIR\\${APP_EXE}"'\'' "" SW_SHOWNORMAL' scripts/windows/installer.nsi \
  || fail "安装完成页没有用默认原生入口 SDWorkflow.exe 启动"
if grep -q '${APP_EXE}" --desktop' scripts/windows/installer.nsi; then
  fail "默认入口仍带 --desktop"
fi
grep -q 'cargo build -p sdw-desktop --release --target x86_64-pc-windows-gnu --no-default-features' scripts/windows/build-windows.sh \
  || fail "打包脚本没有编译不含开发工具链的 Rune 原生桌面端"
grep -q 'cp -f "$NATIVE" "$STAGE/SDWorkflow.exe"' scripts/windows/build-windows.sh \
  || fail "打包脚本没把原生端复制为 SDWorkflow.exe"
grep -q 'cp -f "$EXE" "$STAGE/sdwd.exe"' scripts/windows/build-windows.sh \
  || fail "打包脚本没把 sdwd 复制为 sdwd.exe"
grep -q 'FRPC_VERSION="0.68.0"' scripts/windows/build-windows.sh \
  || fail "Windows 打包脚本没有固定 frpc 版本"
grep -q 'cp -f "$FRPC" "$STAGE/frpc.exe"' scripts/windows/build-windows.sh \
  || fail "Windows 打包脚本没有把 frpc 复制进安装包"
grep -q '"$REPO/scripts/windows/sign-pe.sh" "$STAGE/frpc.exe"' scripts/windows/build-windows.sh \
  || fail "Windows 打包脚本没有给随包 frpc.exe 做 Authenticode 签名"
if grep -q 'Delete "$INSTDIR\\frpc.exe"' scripts/windows/installer.nsi; then
  fail "NSIS 升级安装会删除随包 frpc.exe"
fi
grep -q 'Join-Path $InstallDir "frpc.exe"' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收脚本没检查随包 frpc.exe"
grep -q '& $Frpc --version' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收脚本没验证随包 frpc.exe 可启动"
grep -q 'Join-Path $InstallDir "sdwd.exe"' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收脚本没检查后台服务 sdwd.exe"
grep -q '原生默认入口验收' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测快捷方式/原生默认入口"
grep -q 'windows-native-default.png' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没截原生默认入口窗口"
grep -q '卸载没有关闭运行中的实例' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测运行中卸载"

# 自动更新：签名清单、哈希校验、协议白名单、CLI/API/UI 都要接上。
[ -f crates/sdw-adapters/src/update.rs ] || fail "缺自动更新客户端"
grep -q 'ED25519' crates/sdw-adapters/src/update.rs \
  || fail "更新客户端没有校验清单签名"
grep -q 'HashMismatch' crates/sdw-adapters/src/update.rs \
  || fail "更新客户端没有 SHA-256 校验"
grep -q 'InsecureUrl' crates/sdw-adapters/src/update.rs \
  || fail "更新客户端没有协议白名单"
grep -q 'update/status' crates/sdwd/src/http/v1/mod.rs \
  || fail "没有 update/status 路由"
grep -q 'update/mobile.apk' crates/sdwd/src/http/v1/mod.rs \
  || fail "没有移动端更新包下载路由"
grep -q 'manifest_verified' crates/sdwd/src/update.rs \
  || fail "移动端更新没有要求桌面端先完成清单验签"
grep -q 'REQUEST_INSTALL_PACKAGES' android/app/src/main/AndroidManifest.xml \
  || fail "Android 安装器没有申请安装未知来源权限"
grep -q 'FileProvider' android/app/src/main/AndroidManifest.xml \
  || fail "Android 没有为已校验 APK 注册 FileProvider"
grep -Fq 'view.installPackageHandler = { path -> UpdateInstaller.install(this, path) }' \
  android/app/src/main/java/com/sdworkflow/app/MainActivity.kt \
  || fail "Rune Android 没有接上系统安装器回调"
grep -Fq 'val handler = installPackageHandler ?: return "当前宿主未注册安装器处理器"' \
  third_party/rune/crates/rune/android/src/main/java/dev/rune/RuneView.kt \
  || fail "RuneView.installPackage 不能用 Elvis 把宿主返回 null 当成未注册处理器"
grep -q 'canRequestPackageInstalls' android/app/src/main/java/com/sdworkflow/app/UpdateInstaller.kt \
  || fail "Android 更新安装前没有检查安装未知应用权限"
grep -q 'PackageInstaller.SessionParams' android/app/src/main/java/com/sdworkflow/app/UpdateInstaller.kt \
  || fail "Android 更新没有使用 PackageInstaller Session 安装"
grep -q 'UpdateInstaller.resumePending(this)' android/app/src/main/java/com/sdworkflow/app/MainActivity.kt \
  || fail "Android 授权安装未知应用返回后没有自动继续安装"
grep -q 'rune::android::install_package' crates/sdw-desktop/src/system_files.rs \
  || fail "移动端更新没有调用 Rune Android 安装桥"
grep -q 'update check' crates/sdwd/src/main.rs || fail "没有 update CLI"
grep -q 'UpdateStatusResponse' crates/sdw-contract/src/openapi.rs \
  || fail "更新 DTO 没进 OpenAPI"
[ -f ui/src/features/update/UpdatePanel.tsx ] || fail "配置页没有更新面板"
[ -f scripts/update/sign-manifest.sh ] || fail "缺清单签名脚本"
grep -q '自动更新验收' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测自动更新"

# 日志/诊断/稳定性
[ -f crates/sdwd/src/logging.rs ] || fail "缺结构化日志"
grep -q 'MAX_LOG_FILES' crates/sdwd/src/logging.rs || fail "日志没有轮转"
grep -q 'http_request' crates/sdwd/src/http/middleware.rs \
  || fail "没有请求日志中间件"
grep -q 'CatchPanicLayer' crates/sdwd/src/http/mod.rs \
  || fail "handler panic 没有转 JSON 500"
grep -q 'is_relay_bootstrap' crates/sdwd/src/http/middleware.rs \
  || fail "公网边界没有限制免鉴权 bootstrap 路由"
grep -q 'verify_echo_request' crates/sdwd/src/relay.rs \
  || fail "公网自检接口没有验证请求 proof"
grep -q 'bearer_auth(token)' crates/sdwd/src/p2p.rs \
  || fail "桌面端向公网协调服务发布配对码时没有带认证"
grep -q 'def _auth' scripts/relay/sdw-coord \
  || fail "公网协调服务没有校验认证"
grep -q 'enrollment token 不正确或未配置' scripts/relay/sdw-pool \
  || fail "公网链路池探活/申请没有统一校验 enrollment token"
grep -q 'shutdown_signal' crates/sdwd/src/main.rs \
  || fail "服务没有信号退出"
grep -q 'diagnostics' crates/sdwd/src/http/v1/mod.rs \
  || fail "没有诊断路由"
grep -q 'SDW_LOG_REQUESTS' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没验证结构化日志"
[ -f ui/src/features/diagnostics/DiagnosticsPanel.tsx ] || fail "配置页没有诊断面板"
grep -q '诊断与结构化日志' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测诊断接口"

# 更新包 Authenticode 校验
[ -f crates/sdwd/src/update_verify.rs ] || fail "缺安装包签名校验"
grep -q 'WinVerifyTrust' crates/sdwd/src/update_verify.rs \
  || fail "安装包没有 WinVerifyTrust 校验"
grep -q 'SDW_UPDATE_ALLOW_UNSIGNED' scripts/windows/build-windows.sh \
  || fail "打包脚本没有拦截未签名放行开关"
grep -q 'signer_sha256' scripts/update/publish.sh \
  || fail "发布脚本没有写入安装包签名指纹 signer_sha256"
grep -Fq 'SDWorkflow-[A-Za-z0-9._+-]+\.apk$' \
  scripts/update/deploy/nginx-sdworkflow.conf \
  || fail "更新站 nginx 没有放行 APK 下载"
grep -Fq 'verify_public_url "$MOBILE_URL" "移动端安装包"' scripts/update/publish.sh \
  || fail "发布脚本没有校验移动端安装包公网下载"
grep -q '未签名安装包默认被拒' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测未签名安装包被拒"
grep -q '已签名安装包：Authenticode 有效' scripts/windows/acceptance.ps1 \
  || fail "Windows 验收没测已签名安装包"

# Android：地址可从 intent 传入，原生库与日志标记必须和验收脚本一致。
grep -q 'server_url' android/app/src/main/java/com/sdworkflow/app/MainActivity.kt \
  || fail "MainActivity 不支持 server_url intent extra"
grep -q 'RuneView(this, nativeLibrary)' android/app/src/main/java/com/sdworkflow/app/MainActivity.kt \
  || fail "MainActivity 没使用 RuneView"
grep -Fq 'println!("ui_ready text=' crates/sdw-android/src/lib.rs \
  || fail "Rune Android 入口没输出 ui_ready 标记"
grep -q 'libsdw_android.so' scripts/android/build-apk.sh \
  || fail "Android 打包脚本没构建 libsdw_android.so"
grep -q 'target/sdw-rustup' scripts/android/build-apk.sh \
  || fail "Android 打包脚本没有自动复用仓库内 Rustup 工具链"
grep -q 'android-ndk-\*' scripts/android/build-apk.sh \
  || fail "Android 打包脚本没有自动发现仓库内 NDK"
grep -q 'lib/$abi/libsdw_android.so' scripts/android/acceptance.sh \
  || fail "Android 验收没校验 Rune 原生库"
grep -q 'server_url' scripts/android/acceptance.sh || fail "Android 验收脚本没传 server_url"
grep -q 'ui_ready' scripts/android/acceptance.sh || fail "Android 验收脚本没等 ui_ready"
grep -q 'connect_error invalid_url' android/app/src/main/java/com/sdworkflow/app/MainActivity.kt \
  || fail "Android 没有记录非法地址"
grep -q 'connect_error invalid_url' scripts/android/acceptance.sh \
  || fail "Android 验收没测非法地址"

# ---- 2. 演练/占位开关门禁 ----
set +e
SDW_REHEARSAL=1 scripts/windows/build-windows.sh --skip-ui >/dev/null 2>&1
code=$?
set -e
[ "$code" -eq 3 ] || fail "build-windows.sh 没有以退出码 3 拒绝 SDW_REHEARSAL（实际 $code）"

set +e
SDW_STUB_RENDER=1 scripts/windows/build-windows.sh --skip-ui >/dev/null 2>&1
code=$?
set -e
[ "$code" -eq 3 ] || fail "build-windows.sh 没有以退出码 3 拒绝 SDW_STUB_RENDER（实际 $code）"

# ---- 3. 产物冒烟 ----
TMPDIR_SMOKE="$(mktemp -d "$TMP_ROOT/packaging.XXXXXX")"
trap 'rm -rf "$TMPDIR_SMOKE"' EXIT

SETUP="$(ls -1t dist/windows/*-setup.exe 2>/dev/null | head -1 || true)"
if [ -n "$SETUP" ]; then
  if command -v 7z >/dev/null; then
    listing="$(7z l -ba "$SETUP" | awk '{print $NF}')"
    for member in SDWorkflow.exe sdwd.exe frpc.exe ui/dist/index.html \
      config/defaults.yaml config/pricing.yaml config/budget.yaml config/styles.yaml \
      config/library/style-frames/flat-vector.jpg \
      config/library/character-thumbnails/01900000-0000-7000-8000-000000000201.jpg; do
      grep -qx "$member" <<<"$listing" || fail "安装包缺 $member"
    done
    if grep -qix 'WebView2Loader.dll' <<<"$listing"; then
      fail "安装包仍带 WebView2Loader.dll（桌面端已移除 WebView）"
    fi
    note "安装包内容完整: $(basename "$SETUP")"

    if [ "$(grep -c '^ui/dist/' <<<"$listing")" -lt 2 ]; then
      fail "安装包 ui/dist 文件太少"
    fi

    7z x -y -o"$TMPDIR_SMOKE/win" "$SETUP" >/dev/null || fail "7z 解不开安装包"
    if [ -n "${SDW_CODESIGN_PFX:-}${SDW_CODESIGN_CERT:-}" ]; then
      command -v osslsigncode >/dev/null || fail "配置了签名证书但缺少 osslsigncode"
      verify_args=(verify -in "$TMPDIR_SMOKE/win/frpc.exe")
      if [ -n "${SDW_CODESIGN_VERIFY_CA:-}" ]; then
        [ -f "$SDW_CODESIGN_VERIFY_CA" ] \
          || fail "SDW_CODESIGN_VERIFY_CA 不存在"
        verify_args+=(-CAfile "$SDW_CODESIGN_VERIFY_CA")
      fi
      if ! osslsigncode "${verify_args[@]}" >/dev/null 2>&1; then
        fail "安装包里的 frpc.exe 没有通过 Authenticode 签名验证"
      fi
      note "frpc.exe Authenticode 签名有效"
    else
      note "未配置代码签名证书，跳过 frpc.exe 签名验证"
    fi
    for bin in SDWorkflow.exe sdwd.exe; do
      if grep -a -q -E 'SDW_REHEARSAL|SDW_STUB_RENDER' "$TMPDIR_SMOKE/win/$bin"; then
        fail "安装包里的 $bin 含演练/占位开关字符串"
      fi
    done
    if grep -R -a -l -E 'SDW_REHEARSAL|SDW_STUB_RENDER' \
      "$TMPDIR_SMOKE/win/config" "$TMPDIR_SMOKE/win/ui" >/dev/null 2>&1; then
      fail "安装包里的 config/ui 含演练/占位开关字符串"
    fi

    if command -v objdump >/dev/null; then
      # 先收完整输出再 grep：`objdump | grep -q` 在 pipefail 下会因 SIGPIPE 假失败。
      for bin in SDWorkflow.exe sdwd.exe; do
        imports="$(objdump -p "$TMPDIR_SMOKE/win/$bin" 2>/dev/null || true)"
        if grep -qi 'DLL Name: WebView2Loader.dll' <<<"$imports"; then
          fail "安装包里的 $bin 仍依赖 WebView2Loader.dll"
        fi
      done
      note "SDWorkflow.exe 与 sdwd.exe 均不依赖 WebView2Loader.dll"
    else
      note "跳过 PE 依赖检查（没有 objdump）"
    fi
  else
    note "跳过安装包内容检查（没有 7z）"
  fi
else
  note "没有 dist/windows/*-setup.exe，跳过安装包冒烟"
fi

DELIVERED_APK="dist/installers/SDWorkflow.apk"
if [ -f "$DELIVERED_APK" ]; then
  APK="$DELIVERED_APK"
else
  APK="$(ls -1t dist/android/*.apk 2>/dev/null | head -1 || true)"
fi
if [ -n "$APK" ]; then
  APK_NAME="$(basename "$APK")"
  INSTALLER_VERSION=""
  if [ -f dist/installers/BUILD.txt ]; then
    INSTALLER_VERSION="$(
      sed -n 's/^[[:space:]]*version:[[:space:]]*//p' dist/installers/BUILD.txt \
        | head -1 | tr -d '\r' | sed 's/[[:space:]]*$//'
    )"
  fi
  if [ "$APK" = "$DELIVERED_APK" ]; then
    [ -n "$INSTALLER_VERSION" ] \
      || fail "交付 APK 存在但 BUILD.txt 缺少 version"
    APK_VERSION="$INSTALLER_VERSION"
    grep -q '^android_mode: release$' dist/installers/BUILD.txt \
      || fail "dist/installers 交付的 APK 必须记录为 android_mode: release"
  else
    case "$APK_NAME" in
      SDWorkflow-*-release.apk)
        APK_VERSION="${APK_NAME#SDWorkflow-}"
        APK_VERSION="${APK_VERSION%-release.apk}"
        ;;
      SDWorkflow-*-debug.apk)
        APK_VERSION="${APK_NAME#SDWorkflow-}"
        APK_VERSION="${APK_VERSION%-debug.apk}"
        ;;
      *)
        fail "APK 文件名不符合 SDWorkflow-<version>-<mode>.apk：$APK_NAME"
        ;;
    esac
  fi
  case "$APK_VERSION" in
    "$WORKSPACE_VERSION"|"$WORKSPACE_VERSION"+*) ;;
    *) fail "APK 版本 $APK_VERSION 没有复用工作区版本 $WORKSPACE_VERSION" ;;
  esac
  SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  if [ -z "$SDK" ]; then
    for c in /opt/android-sdk "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
      [ -d "$c" ] && SDK="$c" && break
    done
  fi
  BUILD_TOOLS=""
  if [ -n "$SDK" ] && [ -d "$SDK/build-tools" ]; then
    BUILD_TOOLS="$(ls -d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -1)"
  fi
  apk_files="$TMPDIR_SMOKE/apk-files.txt"
  unzip -Z1 "$APK" >"$apk_files" || fail "unzip 读不了 APK"

  if [ -n "$BUILD_TOOLS" ] && [ -x "$BUILD_TOOLS/aapt" ]; then
    badging="$TMPDIR_SMOKE/badging.txt"
    "$BUILD_TOOLS/aapt" dump badging "$APK" >"$badging" || fail "aapt 读不了 APK"
    grep -q "package: name='com.sdworkflow.app'" "$badging" || fail "APK 包名不对"
    grep -Fq "versionName='$APK_VERSION'" "$badging" \
      || fail "APK versionName 不是共享版本 $APK_VERSION"
    grep -q "launchable-activity: name='com.sdworkflow.app.MainActivity'" "$badging" \
      || fail "APK 启动 Activity 不是 MainActivity"
    note "APK badging 正常: $(grep -m1 '^package:' "$badging" | cut -d' ' -f2-3)"
    if grep -Eq '^(darwin|linux|win32)-' "$apk_files"; then
      fail "APK 仍包含 iroh 桌面宿主库"
    fi
    note "APK 不含桌面宿主库"

    if [ -f dist/installers/BUILD.txt ] && grep -q '^android_mode: debug' dist/installers/BUILD.txt; then
      fail "dist/installers 交付了 debug APK，必须使用 release"
    fi
    if [[ "$(basename "$APK")" == *-release.apk ]] && grep -q '^application-debuggable' "$badging"; then
      fail "release APK 仍带 android:debuggable"
    fi
    if [[ "$(basename "$APK")" == *-release.apk ]]; then
      unzip -lv "$APK" \
        | awk '$2 == "Stored" && $8 ~ /^lib\/.*\.so$/ { bad = 1 } END { exit bad }' \
        || fail "release APK 原生库未压缩"
    fi

    if [ -x "$BUILD_TOOLS/zipalign" ]; then
      "$BUILD_TOOLS/zipalign" -c -P 16 4 "$APK" >/dev/null 2>&1 \
        || fail "APK 未通过 16 KB 页对齐检查"
      note "APK 16 KB 页对齐正常"
    else
      fail "缺 Android zipalign，无法校验 16 KB 页对齐"
    fi

    if [ -x "$BUILD_TOOLS/apksigner" ]; then
      "$BUILD_TOOLS/apksigner" verify "$APK" >/dev/null 2>&1 || fail "APK 签名校验失败"
      note "APK 签名有效"
    else
      fail "缺 Android apksigner，无法校验 APK 签名"
    fi
  else
    note "跳过 APK badging/签名检查（没有 Android build-tools）"
  fi

  dex_hit=0
  for dex in $(grep -E '^classes[0-9]*\.dex$' "$apk_files"); do
    # grep -c 会读完整个流，避免 pipefail 把 unzip 的 SIGPIPE 当成失败。
    if unzip -p "$APK" "$dex" | grep -a -c 'server_url' >/dev/null; then
      dex_hit=1
      break
    fi
  done
  [ "$dex_hit" = 1 ] || fail "APK 的 DEX 里没有 server_url 验收入口"
  note "APK DEX 含 server_url 验收入口"
else
  note "没有 dist/android/*.apk，跳过 APK 冒烟"
fi

if [ -d dist/installers ]; then
  [ -f dist/installers/SHA256SUMS.txt ] || fail "dist/installers 缺 SHA256SUMS.txt"
  ( cd dist/installers && sha256sum -c SHA256SUMS.txt >/dev/null ) || fail "安装包校验失败"
fi

echo "PACKAGING OK"
