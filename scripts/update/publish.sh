#!/usr/bin/env bash
# 发布一次 Windows 安装包到自动更新站点（本机 systemd 静态分发 + 跳板机 nginx）。
#
#   scripts/update/publish.sh dist/installers/SDWorkflow-2.0.0-alpha.1+...-setup.exe
#   scripts/update/publish.sh setup.exe --notes "修复……"
#   scripts/update/publish.sh setup.exe --mobile-apk dist/android/SDWorkflow-release.apk
#
# 站点目录：SDW_UPDATE_SITE（默认 /srv/sdw-update）
# 签名私钥：SDW_UPDATE_SIGNING_KEY（默认 /etc/sdw-update/update-key.pem）
# 对外地址：SDW_UPDATE_URL_BASE（从 .env / 环境变量读取）
#
# 产物：
#   <site>/manifest.json + manifest.json.sig      客户端内置入口
#   <site>/SDWorkflow-<base>-<hash>-setup.exe
#   <site>/SDWorkflow-<base>-<hash>.apk                 （传 --mobile-apk 时）
#   <site>/releases/<version>/...                 历史版本
#   <site>/index.html                             给人看的版本列表
#
# 发布前强制校验安装包的 Authenticode 签名与证书链：
#   - 生产模式走系统 CA store，并要求 RFC3161 时间戳；
#   - 私有/自签测试证书需显式设置 SDW_CODESIGN_VERIFY_CA；
#   - 配置 SDW_UPDATE_SIGNER_SHA256 时必须与签名叶子证书指纹一致。
set -euo pipefail

cd "$(dirname "$0")/../.."
# shellcheck source=../lib/load-env.sh
. "$(pwd)/scripts/lib/load-env.sh"
sdw_load_env

SITE="${SDW_UPDATE_SITE:-/srv/sdw-update}"
KEY="${SDW_UPDATE_SIGNING_KEY:-/etc/sdw-update/update-key.pem}"
PUBKEY="${SDW_UPDATE_PUBKEY_FILE:-/etc/sdw-update/update-pubkey.pem}"
URL_BASE="${SDW_UPDATE_URL_BASE:-}"
NOTES=""
VERSION=""
PKG=""
MOBILE_APK=""

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      [ $# -ge 2 ] || { echo "--version 缺少内容" >&2; exit 2; }
      VERSION="$2"; shift 2 ;;
    --notes)
      [ $# -ge 2 ] || { echo "--notes 缺少内容" >&2; exit 2; }
      NOTES="$2"; shift 2 ;;
    --url-base)
      [ $# -ge 2 ] || { echo "--url-base 缺少内容" >&2; exit 2; }
      URL_BASE="$2"; shift 2 ;;
    --mobile-apk)
      [ $# -ge 2 ] || { echo "--mobile-apk 缺少文件" >&2; exit 2; }
      MOBILE_APK="$2"; shift 2 ;;
    -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "未知参数: $1" >&2; exit 2 ;;
    *) PKG="$1"; shift ;;
  esac
done

[ -n "$URL_BASE" ] || { echo "缺少 SDW_UPDATE_URL_BASE（在 .env 设置或传 --url-base）" >&2; exit 2; }
[ -n "$PKG" ] && [ -f "$PKG" ] || { echo "用法: $0 <setup.exe> [--notes ...]" >&2; exit 2; }
[ -f "$KEY" ] || { echo "找不到签名私钥: $KEY" >&2; exit 2; }
[ -f "$PUBKEY" ] || { echo "找不到验签公钥: $PUBKEY" >&2; exit 2; }
command -v openssl >/dev/null || { echo "缺少 openssl" >&2; exit 1; }
command -v sha256sum >/dev/null || { echo "缺少 sha256sum" >&2; exit 1; }
command -v osslsigncode >/dev/null || { echo "缺少 osslsigncode：发布前必须校验安装包 Authenticode" >&2; exit 2; }
VERIFY_REMOTE="${SDW_UPDATE_VERIFY_REMOTE:-1}"
if [ "$VERIFY_REMOTE" = 1 ]; then
  command -v curl >/dev/null || { echo "缺少 curl：发布后需要校验公网下载链接" >&2; exit 1; }
fi

verify_public_url() {
  local url="$1"
  local label="$2"
  [ "$VERIFY_REMOTE" = 1 ] || return 0
  if ! curl -fsSI --max-time 20 "$url" >/dev/null; then
    echo "发布后自检失败：$label 未对外放行（HTTP 404/不可达）：$url" >&2
    echo "请先部署 scripts/update/deploy/nginx-sdworkflow.conf 并重载跳板机 nginx。" >&2
    exit 1
  fi
}

verify_mobile_apk_version() {
  local apk="$1"
  local expected="$2"
  local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  local aapt=""
  local badging=""
  local actual=""
  if [ -z "$sdk" ]; then
    for candidate in /opt/android-sdk "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
      if [ -d "$candidate" ]; then
        sdk="$candidate"
        break
      fi
    done
  fi
  if [ -n "$sdk" ] && [ -d "$sdk/build-tools" ]; then
    local latest_tools
    latest_tools="$(ls -1d "$sdk"/build-tools/* 2>/dev/null | sort -V | tail -1 || true)"
    [ -n "$latest_tools" ] && [ -x "$latest_tools/aapt" ] && aapt="$latest_tools/aapt"
  fi
  if [ -z "$aapt" ] && command -v aapt >/dev/null 2>&1; then
    aapt="$(command -v aapt)"
  fi
  [ -n "$aapt" ] || {
    echo "拒绝发布：缺少 aapt，无法校验移动端 APK 版本是否与桌面端一致" >&2
    exit 2
  }
  if ! badging="$("$aapt" dump badging "$apk" 2>/dev/null)"; then
    echo "拒绝发布：aapt 无法读取移动端 APK 版本" >&2
    exit 2
  fi
  actual="$(
    printf '%s\n' "$badging" \
      | sed -n "s/^package:.* versionName='\([^']*\)'.*/\1/p" \
      | head -1
  )"
  if [ "$actual" != "$expected" ]; then
    echo "拒绝发布：移动端 APK 版本 $actual 与桌面端版本 $expected 不一致" >&2
    exit 1
  fi
  echo "APK 版本校验通过：$actual"
}

if [ -z "$VERSION" ]; then
  BUILD_FILE="$(dirname "$PKG")/BUILD.txt"
  if [ -f "$BUILD_FILE" ]; then
    VERSION="$(sed -n 's/^[[:space:]]*version:[[:space:]]*//p' "$BUILD_FILE" | head -1 | tr -d '\r' | sed 's/[[:space:]]*$//')"
  fi
  if [ -z "$VERSION" ]; then
    name="$(basename "$PKG")"
    case "$name" in
      SDWorkflow-*-setup.exe) VERSION="${name#SDWorkflow-}"; VERSION="${VERSION%-setup.exe}" ;;
    esac
  fi
fi
[ -n "$VERSION" ] || {
  echo "无法从 BUILD.txt 或文件名推断版本：用 --version 指定（应包含 +sdworkflow.<哈希>）" >&2
  exit 2
}

# 从 build metadata 里取打包哈希；没有 metadata 就无法和 exe 自报版本对齐。
case "$VERSION" in
  *+sdworkflow.*)
    HASH="${VERSION#*+sdworkflow.}"
    HASH="${HASH%%.*}"
    ;;
  *)
    echo "警告：版本 $VERSION 没有 +sdworkflow.<哈希>，exe 自报版本可能与清单不一致。" >&2
    STAMP="$(date -u +%Y%m%d%H%M%S)"
    HASH="$(printf 'SDWorkflow %s' "$STAMP" | sha256sum | cut -c1-8)"
    VERSION="${VERSION}+sdworkflow.${HASH}"
    ;;
esac
BASE="${VERSION%%+*}"

SITE_NAME="SDWorkflow-${BASE}-${HASH}-setup.exe"
URL="${URL_BASE%/}/${SITE_NAME}"
SHA256="$(sha256sum "$PKG" | cut -d' ' -f1)"
SIZE="$(stat -c%s "$PKG")"
PUBLISHED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
RELEASE_DIR="$SITE/releases/$VERSION"
MOBILE_SITE_NAME=""
MOBILE_URL=""
MOBILE_SHA256=""
MOBILE_SIZE=""
if [ -n "$MOBILE_APK" ]; then
  [ -f "$MOBILE_APK" ] || { echo "找不到移动端 APK: $MOBILE_APK" >&2; exit 2; }
  verify_mobile_apk_version "$MOBILE_APK" "$VERSION"
  MOBILE_SITE_NAME="SDWorkflow-${BASE}-${HASH}.apk"
  MOBILE_URL="${URL_BASE%/}/${MOBILE_SITE_NAME}"
  MOBILE_SHA256="$(sha256sum "$MOBILE_APK" | cut -d' ' -f1)"
  MOBILE_SIZE="$(stat -c%s "$MOBILE_APK")"
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# ---- Authenticode：先验签/证书链，再提取叶子证书指纹并回验 ----
VERIFY_CA="${SDW_CODESIGN_VERIFY_CA:-}"
if [ -n "$VERIFY_CA" ]; then
  [ -f "$VERIFY_CA" ] || { echo "SDW_CODESIGN_VERIFY_CA 不存在: $VERIFY_CA" >&2; exit 2; }
  echo "警告：使用 SDW_CODESIGN_VERIFY_CA 私有测试 CA 校验安装包签名。" >&2
else
  VERIFY_CA=""
fi

VERIFY_BASE=(verify -in "$PKG")
if [ -n "$VERIFY_CA" ]; then
  VERIFY_BASE+=(-CAfile "$VERIFY_CA")
fi
if ! VERIFY_OUT="$(osslsigncode "${VERIFY_BASE[@]}" 2>&1)"; then
  echo "拒绝发布：安装包未通过 Authenticode 签名/证书链校验。" >&2
  printf '%s\n' "$VERIFY_OUT" | tail -25 >&2
  exit 1
fi
if [ -z "$VERIFY_CA" ] && ! printf '%s\n' "$VERIFY_OUT" | grep -q 'Timestamp Server Signature verification: ok'; then
  echo "拒绝发布：生产安装包缺少可验证的 RFC3161 时间戳。" >&2
  exit 1
fi

if ! osslsigncode extract-signature -in "$PKG" -out "$TMP/signature.der" >/dev/null 2>&1; then
  echo "拒绝发布：无法提取安装包 Authenticode 签名。" >&2
  exit 1
fi
if ! openssl pkcs7 -inform DER -in "$TMP/signature.der" -print_certs -out "$TMP/certs.pem" >/dev/null 2>&1; then
  echo "拒绝发布：无法解析安装包签名证书。" >&2
  exit 1
fi
mkdir -p "$TMP/certs"
awk -v dir="$TMP/certs" '
  BEGIN { n = 0; file = "" }
  /-----BEGIN CERTIFICATE-----/ { n++; file = sprintf("%s/%02d.pem", dir, n) }
  file != "" { print > file }
  /-----END CERTIFICATE-----/ { close(file); file = "" }
' "$TMP/certs.pem"

LEAF_SHA256=""
for cert in "$TMP/certs"/*.pem; do
  [ -f "$cert" ] || continue
  purpose="$(openssl x509 -in "$cert" -noout -purpose 2>/dev/null || true)"
  if grep -q '^Code signing : Yes' <<<"$purpose"; then
    LEAF_SHA256="$(openssl x509 -in "$cert" -noout -fingerprint -sha256 \
      | sed 's/.*=//' | tr -d ':\r\n ' | tr '[:upper:]' '[:lower:]')"
    break
  fi
done
if [ -z "$LEAF_SHA256" ] || [ "${#LEAF_SHA256}" -ne 64 ] || [[ "$LEAF_SHA256" == *[!0-9a-f]* ]]; then
  echo "拒绝发布：无法从安装包签名中提取 Code Signing 叶子证书指纹。" >&2
  exit 1
fi

if [ -n "${SDW_UPDATE_SIGNER_SHA256:-}" ]; then
  EXPECTED_SHA256="$(printf '%s' "$SDW_UPDATE_SIGNER_SHA256" | tr -d ' \t\r\n:-' | tr '[:upper:]' '[:lower:]')"
  if [ "${#EXPECTED_SHA256}" -ne 64 ] || [[ "$EXPECTED_SHA256" != *[0-9a-f]* ]] || [[ "$EXPECTED_SHA256" == *[!0-9a-f]* ]]; then
    echo "SDW_UPDATE_SIGNER_SHA256 必须是 64 位十六进制" >&2
    exit 2
  fi
  if [ "$LEAF_SHA256" != "$EXPECTED_SHA256" ]; then
    echo "拒绝发布：安装包签名证书指纹与 SDW_UPDATE_SIGNER_SHA256 不一致。" >&2
    echo "  实际指纹: $LEAF_SHA256" >&2
    echo "  配置指纹: $EXPECTED_SHA256" >&2
    exit 1
  fi
fi

VERIFY_PINNED=("${VERIFY_BASE[@]}" -require-leaf-hash "sha256:${LEAF_SHA256}")
if ! VERIFY_OUT="$(osslsigncode "${VERIFY_PINNED[@]}" 2>&1)"; then
  echo "拒绝发布：安装包叶子证书指纹回验失败。" >&2
  printf '%s\n' "$VERIFY_OUT" | tail -25 >&2
  exit 1
fi
echo "Authenticode 校验通过：leaf sha256=$LEAF_SHA256"

NOTES="$NOTES" VERSION="$VERSION" URL="$URL" SHA256="$SHA256" SIZE="$SIZE" \
PUBLISHED_AT="$PUBLISHED_AT" SIGNER_SHA256="$LEAF_SHA256" \
MOBILE_URL="$MOBILE_URL" MOBILE_SHA256="$MOBILE_SHA256" MOBILE_SIZE="$MOBILE_SIZE" \
MOBILE_VERSION="$VERSION" python3 - "$TMP/manifest.json" <<'PY'
import json, os, sys
keys = ("VERSION", "URL", "SHA256", "SIZE", "PUBLISHED_AT", "NOTES", "SIGNER_SHA256")
env = {k: os.environ[k] for k in keys}
manifest = {
    "version": env["VERSION"],
    "url": env["URL"],
    "sha256": env["SHA256"],
    "size": int(env["SIZE"]),
    "notes": env["NOTES"],
    "published_at": env["PUBLISHED_AT"],
    "signer_sha256": env["SIGNER_SHA256"],
}
if os.environ.get("MOBILE_URL"):
    manifest["mobile"] = {
        "version": os.environ["MOBILE_VERSION"],
        "url": os.environ["MOBILE_URL"],
        "sha256": os.environ["MOBILE_SHA256"],
        "size": int(os.environ["MOBILE_SIZE"]),
    }
with open(sys.argv[1], "w", encoding="utf-8") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY

# 只签清单原始字节；客户端拉取 <清单地址>.sig。
openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$TMP/manifest.json" -out "$TMP/manifest.sig"
openssl base64 -A -in "$TMP/manifest.sig" -out "$TMP/manifest.json.sig"
openssl pkeyutl -verify -rawin -pubin -inkey "$PUBKEY" \
  -in "$TMP/manifest.json" -sigfile "$TMP/manifest.sig" >/dev/null

mkdir -p "$RELEASE_DIR"
install -m 0644 "$PKG" "$RELEASE_DIR/$SITE_NAME"
install -m 0644 "$PKG" "$SITE/$SITE_NAME"
if [ -n "$MOBILE_APK" ]; then
  install -m 0644 "$MOBILE_APK" "$RELEASE_DIR/$MOBILE_SITE_NAME"
  install -m 0644 "$MOBILE_APK" "$SITE/$MOBILE_SITE_NAME"
fi
# 先确认新安装包路径已经对外可达，再替换稳定清单，避免把客户端指向 404。
verify_public_url "$URL" "桌面端安装包"
if [ -n "$MOBILE_URL" ]; then
  verify_public_url "$MOBILE_URL" "移动端安装包"
fi
if [ -f "$SITE/manifest.json" ]; then
  verify_public_url "${URL_BASE%/}/manifest.json" "更新清单入口"
fi

install -m 0644 "$TMP/manifest.json.sig" "$RELEASE_DIR/manifest.json.sig"
install -m 0644 "$TMP/manifest.json" "$RELEASE_DIR/manifest.json"
# 稳定入口：先换签名再换清单，最多几毫秒窗口。
install -m 0644 "$TMP/manifest.json.sig" "$SITE/manifest.json.sig"
install -m 0644 "$TMP/manifest.json" "$SITE/manifest.json"

URL_BASE="$URL_BASE" python3 - "$SITE" "$VERSION" <<'PY'
import html, os, re, sys
site, current = sys.argv[1], sys.argv[2]
rows = []
rel = os.path.join(site, "releases")
if os.path.isdir(rel):
    for name in sorted(os.listdir(rel), reverse=True):
        exe = os.path.join(rel, name, "SDWorkflow-%s-setup.exe" % name)
        if not os.path.isfile(exe):
            matches = [f for f in os.listdir(os.path.join(rel, name)) if f.endswith("-setup.exe")]
            if not matches:
                continue
            exe = os.path.join(rel, name, matches[0])
        size = os.path.getsize(exe)
        rows.append(
            '<li><code>%s</code> · %.1f MB · <a href="releases/%s/%s">下载</a>%s</li>'
            % (html.escape(name), size / 1048576, html.escape(name),
               html.escape(os.path.basename(exe)),
               ' · <b>当前</b>' if name == current else '')
        )
page = """<!doctype html>
<meta charset="utf-8">
<title>SDWorkflow 更新源</title>
<style>body{font-family:system-ui,sans-serif;max-width:860px;margin:40px auto;padding:0 16px;line-height:1.6}code{background:#f2f4f7;padding:2px 5px;border-radius:4px}</style>
<h1>SDWorkflow 更新源</h1>
<p>客户端清单：<code>%s/manifest.json</code>（Ed25519 签名，<code>manifest.json.sig</code>）。</p>
<p>当前版本：<code>%s</code></p>
<ul>%s</ul>
""" % (html.escape(os.environ.get("URL_BASE", "")), html.escape(current), "\n".join(rows))
with open(os.path.join(site, "index.html"), "w", encoding="utf-8") as f:
    f.write(page)
PY

chmod -R a+rX "$SITE"

echo
echo "已发布："
echo "  版本      $VERSION"
echo "  清单      $SITE/manifest.json"
echo "  签名      $SITE/manifest.json.sig"
echo "  安装包    $SITE/$SITE_NAME"
if [ -n "$MOBILE_APK" ]; then
  echo "  移动端    $SITE/$MOBILE_SITE_NAME"
fi
echo "  对外地址  $URL"
echo "  SHA-256   $SHA256"
echo "  大小      $SIZE"
if [ "$VERIFY_REMOTE" = 1 ]; then
  echo "  自检      公网清单、桌面端安装包与移动端安装包均可下载"
fi
echo
echo "自检：curl -fsS ${URL_BASE%/}/manifest.json"
