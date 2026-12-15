#!/usr/bin/env bash
# 给更新清单生成 Ed25519 签名（<manifest>.sig）。
#
# 发布机私钥：SDW_UPDATE_SIGNING_KEY=/path/update-key.pem
# 安装包里的公钥：openssl pkey -in key.pem -pubout -outform DER | tail -c 32 | xxd -p -c 64
#
# 只签清单原始字节；换行/空格变了签名就会失效，上传时不要重新格式化。
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "用法: $0 <manifest.json>" >&2
  exit 2
fi
manifest="$1"
[ -f "$manifest" ] || { echo "找不到清单: $manifest" >&2; exit 2; }

key="${SDW_UPDATE_SIGNING_KEY:-}"
if [ -z "$key" ]; then
  echo "设置 SDW_UPDATE_SIGNING_KEY（Ed25519 PEM 私钥）" >&2
  exit 2
fi
[ -f "$key" ] || { echo "找不到私钥: $key" >&2; exit 2; }

command -v openssl >/dev/null || { echo "缺少 openssl" >&2; exit 1; }

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

openssl pkeyutl -sign -rawin -inkey "$key" -in "$manifest" -out "$tmp"
openssl base64 -A -in "$tmp" -out "${manifest}.sig"
echo "已签名: ${manifest}.sig"
