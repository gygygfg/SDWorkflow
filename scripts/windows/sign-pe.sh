#!/usr/bin/env bash
# 给 Windows PE 做 Authenticode 签名（exe / NSIS 安装包）。
#
#   SDW_CODESIGN_PFX=cert.pfx SDW_CODESIGN_PASSWORD=xxx \
#     scripts/windows/sign-pe.sh dist/windows/SDWorkflow.exe
#
#   SDW_CODESIGN_CERT=cert.pem SDW_CODESIGN_KEY=key.pem \
#     scripts/windows/sign-pe.sh dist/windows/SDWorkflow.exe
#
# 只接受带 Code Signing EKU 的证书；TLS/Web 服务器证书会被拒绝（退出码 4）。
set -euo pipefail

FILE="${1:?用法: sign-pe.sh <file.exe>}"
[ -f "$FILE" ] || { echo "文件不存在: $FILE" >&2; exit 2; }

command -v osslsigncode >/dev/null || {
  echo "缺少 osslsigncode：apt install osslsigncode" >&2
  exit 2
}
command -v openssl >/dev/null || { echo "缺少 openssl" >&2; exit 2; }

PFX="${SDW_CODESIGN_PFX:-}"
PFX_PASS="${SDW_CODESIGN_PASSWORD:-}"
CERT="${SDW_CODESIGN_CERT:-}"
KEY="${SDW_CODESIGN_KEY:-}"

if [ -z "$PFX" ] && { [ -z "$CERT" ] || [ -z "$KEY" ]; }; then
  echo "未设置签名证书：需要 SDW_CODESIGN_PFX 或 SDW_CODESIGN_CERT+SDW_CODESIGN_KEY" >&2
  exit 2
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [ -n "$PFX" ]; then
  [ -f "$PFX" ] || { echo "PFX 不存在: $PFX" >&2; exit 2; }
  openssl pkcs12 -in "$PFX" -clcerts -nokeys -passin "pass:${PFX_PASS}" -out "$TMP/cert.pem" 2>/dev/null || {
    echo "读取 PFX 失败（密码错误？）" >&2
    exit 2
  }
  CERT_FOR_CHECK="$TMP/cert.pem"
else
  [ -f "$CERT" ] || { echo "证书不存在: $CERT" >&2; exit 2; }
  [ -f "$KEY" ] || { echo "私钥不存在: $KEY" >&2; exit 2; }
  CERT_FOR_CHECK="$CERT"
fi

if ! openssl x509 -in "$CERT_FOR_CHECK" -noout -purpose | grep -q '^Code signing : Yes'; then
  echo "拒绝签名：证书没有 Code Signing EKU。" >&2
  echo "TLS/Web 服务器证书不能用于 Windows Authenticode。" >&2
  openssl x509 -in "$CERT_FOR_CHECK" -noout -subject -issuer >&2
  exit 4
fi

SIGNED="$FILE.signed"
ARGS=(sign -h sha256 -n "SDWorkflow" -i "https://github.com/sdworkflow/sdworkflow")
if [ -n "$PFX" ]; then
  ARGS+=(-pkcs12 "$PFX")
  [ -n "$PFX_PASS" ] && ARGS+=(-pass "$PFX_PASS")
else
  ARGS+=(-certs "$CERT" -key "$KEY")
fi
if [ "${SDW_CODESIGN_TIMESTAMP:-0}" = "1" ]; then
  ARGS+=(-ts "http://timestamp.digicert.com")
fi

osslsigncode "${ARGS[@]}" -in "$FILE" -out "$SIGNED" >/dev/null
mv -f "$SIGNED" "$FILE"
VERIFY=(verify -in "$FILE")
if [ -n "${SDW_CODESIGN_VERIFY_CA:-}" ]; then
  VERIFY+=(-CAfile "$SDW_CODESIGN_VERIFY_CA")
fi
if ! osslsigncode "${VERIFY[@]}" >/dev/null; then
  echo "签名已写入，但验证失败（自签名测试证书请设置 SDW_CODESIGN_VERIFY_CA）" >&2
  exit 1
fi
echo "SIGNED: $FILE"
