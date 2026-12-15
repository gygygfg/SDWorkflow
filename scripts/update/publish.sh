#!/usr/bin/env bash
# 发布一次 Windows 安装包到自动更新站点（本机 systemd 静态分发 + 跳板机 nginx）。
#
#   scripts/update/publish.sh dist/installers/SDWorkflow-2.0.0-alpha.1+...-setup.exe
#   scripts/update/publish.sh setup.exe --notes "修复……"
#
# 站点目录：SDW_UPDATE_SITE（默认 /srv/sdw-update）
# 签名私钥：SDW_UPDATE_SIGNING_KEY（默认 /etc/sdw-update/update-key.pem）
# 对外地址：SDW_UPDATE_URL_BASE（从 .env / 环境变量读取）
#
# 产物：
#   <site>/manifest.json + manifest.json.sig      客户端内置入口
#   <site>/SDWorkflow-<base>-<hash>-setup.exe
#   <site>/releases/<version>/...                 历史版本
#   <site>/index.html                             给人看的版本列表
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

while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --notes) NOTES="$2"; shift 2 ;;
    --url-base) URL_BASE="$2"; shift 2 ;;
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

if [ -z "$VERSION" ]; then
  name="$(basename "$PKG")"
  case "$name" in
    SDWorkflow-*-setup.exe) VERSION="${name#SDWorkflow-}"; VERSION="${VERSION%-setup.exe}" ;;
  esac
fi
[ -n "$VERSION" ] || {
  echo "无法从文件名推断版本：用 --version 指定（应包含 +sdworkflow.<哈希>）" >&2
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

mkdir -p "$RELEASE_DIR"
install -m 0644 "$PKG" "$SITE/$SITE_NAME"
install -m 0644 "$PKG" "$RELEASE_DIR/$SITE_NAME"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

NOTES="$NOTES" VERSION="$VERSION" URL="$URL" SHA256="$SHA256" SIZE="$SIZE" \
PUBLISHED_AT="$PUBLISHED_AT" python3 - "$TMP/manifest.json" <<'PY'
import json, os, sys
keys = ("VERSION", "URL", "SHA256", "SIZE", "PUBLISHED_AT", "NOTES")
env = {k: os.environ[k] for k in keys}
manifest = {
    "version": env["VERSION"],
    "url": env["URL"],
    "sha256": env["SHA256"],
    "size": int(env["SIZE"]),
    "notes": env["NOTES"],
    "published_at": env["PUBLISHED_AT"],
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
echo "  对外地址  $URL"
echo "  SHA-256   $SHA256"
echo "  大小      $SIZE"
echo
echo "自检：curl -fsS ${URL_BASE%/}/manifest.json"
