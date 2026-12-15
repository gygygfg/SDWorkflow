#!/usr/bin/env bash
# 打 Windows 安装包：
#   SDWorkflow.exe = Rune 原生桌面端（默认入口）
#   sdwd.exe       = 后台服务 / CLI / WebView2 回退（--desktop）
#   + ui/dist + config。
#
#   scripts/windows/build-windows.sh
#   scripts/windows/build-windows.sh --skip-ui
#   scripts/windows/build-windows.sh --version 2.0.0-alpha.1
#
# 依赖：rustup target add x86_64-pc-windows-gnu、x86_64-w64-mingw32-gcc、makensis
set -euo pipefail

cd "$(dirname "$0")/../.."
REPO="$(pwd)"
# shellcheck source=../../scripts/lib/load-env.sh
. "$REPO/scripts/lib/load-env.sh"
sdw_load_env
BASE_VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2 || echo 2.0.0-alpha.1)"
VERSION="${SDW_VERSION:-$(scripts/update/version.sh "$BASE_VERSION")}"
SKIP_UI=0
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-ui) SKIP_UI=1; shift ;;
    --version) VERSION="$2"; shift 2 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done
# 同一版本号传给 build.rs（exe 自报）和 NSIS（文件名/资源版本）。
export SDW_VERSION="$VERSION"

# 硬性规则：演练/占位产物只允许测试环境，生产安装包必须使用真实模型。
if [ -n "${SDW_REHEARSAL:-}" ] || [ -n "${SDW_STUB_RENDER:-}" ]; then
  echo "拒绝打包：检测到 SDW_REHEARSAL / SDW_STUB_RENDER。" >&2
  echo "这两个开关只用于测试/流程演练；生产安装包必须使用原模型，请先 unset 再打包。" >&2
  exit 3
fi
if [ -n "${SDW_UPDATE_ALLOW_UNSIGNED:-}" ]; then
  echo "拒绝打包：检测到 SDW_UPDATE_ALLOW_UNSIGNED。" >&2
  echo "放行未签名安装包只用于测试；生产更新必须校验 Authenticode 签名。" >&2
  exit 3
fi

command -v rustup >/dev/null || { echo "缺少 rustup" >&2; exit 1; }
rustup target list --installed | grep -q '^x86_64-pc-windows-gnu$' || {
  echo "缺少 Windows target：rustup target add x86_64-pc-windows-gnu" >&2
  exit 1
}
command -v x86_64-w64-mingw32-gcc >/dev/null || {
  echo "缺少 mingw-w64（x86_64-w64-mingw32-gcc）" >&2
  exit 1
}
command -v makensis >/dev/null || {
  echo "缺少 NSIS（makensis）" >&2
  exit 1
}

OUT="$REPO/dist/windows"
STAGE="$OUT/stage"
SETUP="$OUT/SDWorkflow-${VERSION}-setup.exe"
# NSIS 的 VIProductVersion 只接受四段数字，从 2.0.0-alpha.1 取前三段补 .0。
VERSION_QUAD="$(printf '%s' "$VERSION" | awk -F'[^0-9]+' '{print $1"."$2"."$3".0"}')"
case "$VERSION_QUAD" in
  [0-9]*.[0-9]*.[0-9]*.0) ;;
  *) VERSION_QUAD="2.0.0.0" ;;
esac
rm -rf "$STAGE"
rm -f "$SETUP"
mkdir -p "$STAGE/config"

echo "==> 1/4 前端构建"
if [ "$SKIP_UI" = 0 ]; then
  npm --prefix ui run build
else
  [ -f ui/dist/index.html ] || { echo "ui/dist 不存在，去掉 --skip-ui"; exit 1; }
fi

echo "==> 2/4 交叉编译 sdwd.exe + SDWorkflow.exe（Rune 原生桌面端）"
cargo build -p sdwd --release --target x86_64-pc-windows-gnu
EXE="$REPO/target/x86_64-pc-windows-gnu/release/sdwd.exe"
[ -f "$EXE" ] || { echo "没找到 $EXE"; exit 1; }
cargo build -p sdw-desktop --release --target x86_64-pc-windows-gnu
NATIVE="$REPO/target/x86_64-pc-windows-gnu/release/sdw-desktop.exe"
[ -f "$NATIVE" ] || { echo "没找到 $NATIVE"; exit 1; }
cp -f "$EXE" "$STAGE/sdwd.exe"
cp -f "$NATIVE" "$STAGE/SDWorkflow.exe"

if [ -n "${SDW_CODESIGN_PFX:-}${SDW_CODESIGN_CERT:-}" ]; then
  echo "==> 2.5/4 Authenticode 签名 exe"
  "$REPO/scripts/windows/sign-pe.sh" "$STAGE/SDWorkflow.exe"
  "$REPO/scripts/windows/sign-pe.sh" "$STAGE/sdwd.exe"
fi

echo "==> 3/4 安装资源"
DLL="$REPO/third_party/webview2/WebView2Loader.dll"
[ -f "$DLL" ] || { echo "缺 third_party/webview2/WebView2Loader.dll"; exit 4; }
cp -f "$DLL" "$STAGE/WebView2Loader.dll"
cp -f "$REPO/scripts/windows/app.ico" "$STAGE/app.ico"
cp -f "$REPO/scripts/windows/install-deps.ps1" "$STAGE/install-deps.ps1"
mkdir -p "$STAGE/ui"
cp -r "$REPO/ui/dist" "$STAGE/ui/dist"
# 公网中转：frpc.exe（出站隧道客户端）。缺了就按固定版本下载。
FRPC="$REPO/third_party/frp/frpc.exe"
if [ ! -f "$FRPC" ]; then
  echo "==> 下载 frpc 0.68.0（Windows amd64）"
  mkdir -p "$(dirname "$FRPC")"
  TMP="$(mktemp -d)"
  curl -fsSL --max-time 300 -o "$TMP/frp.zip" \
    "https://github.com/fatedier/frp/releases/download/v0.68.0/frp_0.68.0_windows_amd64.zip"
  unzip -o -q "$TMP/frp.zip" -d "$TMP"
  cp -f "$TMP/frp_0.68.0_windows_amd64/frpc.exe" "$FRPC"
  rm -rf "$TMP"
fi
cp -f "$FRPC" "$STAGE/frpc.exe"

# 运行时敏感配置（域名/更新源/日志上传/公网中转 token）统一写进安装包 .env，
# 不进仓库/日志；源码和文档只引用变量名。
python3 - "$STAGE/.env" <<'ENVGEN'
import json, os, sys
keys = [
    "SDW_UPDATE_URL", "SDW_UPDATE_PUBKEY", "SDW_P2P_RELAY", "SDW_P2P_COORD",
    "SDW_LOG_UPLOAD_URL", "SDW_LOG_UPLOAD_TOKEN",
    "SDW_RELAY_ENROLL_URL", "SDW_RELAY_ENROLL_TOKEN", "SDW_RELAY_ENROLL_NOTE",
]
if os.environ.get("SDW_RELAY_ENROLL_URL") or os.environ.get("SDW_RELAY_ENROLL_TOKEN"):
    if not (os.environ.get("SDW_RELAY_ENROLL_URL") and os.environ.get("SDW_RELAY_ENROLL_TOKEN")):
        raise SystemExit("拒绝打包：SDW_RELAY_ENROLL_URL 和 SDW_RELAY_ENROLL_TOKEN 必须同时设置")
with open(sys.argv[1], "w", encoding="utf-8") as f:
    f.write("# 安装包运行时配置（由打包环境 .env 注入，禁止提交）\n")
    for key in keys:
        value = os.environ.get(key, "").strip()
        if value:
            f.write(f"{key}={json.dumps(value, ensure_ascii=False)}\n")
ENVGEN
chmod 600 "$STAGE/.env"
echo "已写入安装包运行时 .env"

for file in defaults.yaml pricing.yaml budget.yaml models.yaml models.lock.yaml; do
  [ -f "$REPO/config/$file" ] || { echo "缺 config/$file"; exit 4; }
  cp -f "$REPO/config/$file" "$STAGE/config/$file"
done

# 生产包只带真实配置；演练标记不允许出现在安装内容里。
if grep -R -I -n -E 'SDW_REHEARSAL|SDW_STUB_RENDER' "$STAGE" >/dev/null 2>&1; then
  echo "拒绝打包：安装内容里出现演练/占位开关。" >&2
  exit 3
fi
if grep -R -I -n 'SDW_UPDATE_ALLOW_UNSIGNED' "$STAGE" >/dev/null 2>&1; then
  echo "拒绝打包：安装内容里出现未签名更新放行开关。" >&2
  exit 3
fi

echo "==> 4/4 NSIS 安装包"
makensis -V2 \
  -DAPP_VERSION="$VERSION" \
  -DAPP_VERSION_QUAD="$VERSION_QUAD" \
  -DSRCDIR="$STAGE" \
  -DOUTDIR="$OUT" \
  "$REPO/scripts/windows/installer.nsi"

rm -rf "$STAGE"
[ -f "$SETUP" ] || { echo "没生成 $SETUP"; exit 1; }
if [ -n "${SDW_CODESIGN_PFX:-}${SDW_CODESIGN_CERT:-}" ]; then
  echo "==> 4.5/4 Authenticode 签名安装包"
  "$REPO/scripts/windows/sign-pe.sh" "$SETUP"
fi
echo
ls -lh "$SETUP"
( cd "$OUT" && sha256sum "$(basename "$SETUP")" )
