#!/usr/bin/env bash
# 给 Windows PE 做 Authenticode 签名（exe / NSIS 安装包）。
#
#   SDW_CODESIGN_PFX=cert.pfx SDW_CODESIGN_PASSWORD=xxx \
#     scripts/windows/sign-pe.sh dist/windows/stage/sdwd.exe
#
#   SDW_CODESIGN_CERT=cert.pem SDW_CODESIGN_KEY=key.pem \
#     scripts/windows/sign-pe.sh dist/windows/stage/sdwd.exe
#
# 只接受带 Code Signing EKU 的证书；TLS/Web 服务器证书会被拒绝（退出码 4）。
# 生产签名默认强制 RFC3161 时间戳，并校验证书链和叶子证书指纹；私有/自签测试证书
# 需显式设置 SDW_CODESIGN_VERIFY_CA，才允许不依赖公共时间戳服务。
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
SIGNED="$FILE.signed"
cleanup() {
  rm -rf "$TMP"
  rm -f "$SIGNED"
}
trap cleanup EXIT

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

CERT_SHA256="$(openssl x509 -in "$CERT_FOR_CHECK" -noout -fingerprint -sha256 \
  | sed 's/.*=//' | tr -d ':\r\n ' | tr '[:upper:]' '[:lower:]')"
case "$CERT_SHA256" in
  *[!0-9a-f]*|'') echo "无法计算签名证书 SHA-256 指纹" >&2; exit 1 ;;
esac
if [ "${#CERT_SHA256}" -ne 64 ]; then
  echo "签名证书 SHA-256 指纹长度不对：${#CERT_SHA256}" >&2
  exit 1
fi

if [ -n "${SDW_UPDATE_SIGNER_SHA256:-}" ]; then
  EXPECTED_SHA256="$(printf '%s' "$SDW_UPDATE_SIGNER_SHA256" | tr -d ' \t\r\n:-' | tr '[:upper:]' '[:lower:]')"
  if [ "${#EXPECTED_SHA256}" -ne 64 ] || [[ "$EXPECTED_SHA256" == *[!0-9a-f]* ]]; then
    echo "SDW_UPDATE_SIGNER_SHA256 必须是 64 位十六进制" >&2
    exit 2
  fi
  if [ "$CERT_SHA256" != "$EXPECTED_SHA256" ]; then
    echo "拒绝签名：证书指纹与 SDW_UPDATE_SIGNER_SHA256 不一致。" >&2
    echo "  证书指纹: $CERT_SHA256" >&2
    echo "  配置指纹: $EXPECTED_SHA256" >&2
    exit 4
  fi
fi

VERIFY_CA="${SDW_CODESIGN_VERIFY_CA:-}"
SIGN_TIMESTAMP=0
if [ -n "$VERIFY_CA" ]; then
  [ -f "$VERIFY_CA" ] || { echo "SDW_CODESIGN_VERIFY_CA 不存在: $VERIFY_CA" >&2; exit 2; }
  if [ "${SDW_CODESIGN_TIMESTAMP:-0}" = "1" ]; then
    SIGN_TIMESTAMP=1
  fi
else
  # 生产签名必须带 RFC3161 时间戳：证书过期后仍可验证历史版本。
  if [ "${SDW_CODESIGN_TIMESTAMP:-1}" = "0" ]; then
    echo "拒绝签名：生产模式必须使用 RFC3161 时间戳（SDW_CODESIGN_TIMESTAMP 不能为 0）。" >&2
    exit 2
  fi
  SIGN_TIMESTAMP=1
fi
TIMESTAMP_URL="${SDW_CODESIGN_TIMESTAMP_URL:-http://timestamp.digicert.com}"

ARGS=(sign -h sha256 -n "SDWorkflow" -i "https://github.com/sdworkflow/sdworkflow")
if [ -n "$PFX" ]; then
  ARGS+=(-pkcs12 "$PFX")
  [ -n "$PFX_PASS" ] && ARGS+=(-pass "$PFX_PASS")
else
  ARGS+=(-certs "$CERT" -key "$KEY")
fi
if [ "$SIGN_TIMESTAMP" = 1 ]; then
  ARGS+=(-ts "$TIMESTAMP_URL")
fi

osslsigncode "${ARGS[@]}" -in "$FILE" -out "$SIGNED" >/dev/null
VERIFY=(verify -in "$SIGNED" -require-leaf-hash "sha256:${CERT_SHA256}")
if [ -n "$VERIFY_CA" ]; then
  VERIFY+=(-CAfile "$VERIFY_CA")
fi
if ! VERIFY_OUT="$(osslsigncode "${VERIFY[@]}" 2>&1)"; then
  echo "签名校验失败：证书链或签名无效。" >&2
  echo "生产请使用公共 CA 签发的 Code Signing 证书；测试自签证书请设置 SDW_CODESIGN_VERIFY_CA。" >&2
  printf '%s\n' "$VERIFY_OUT" | tail -20 >&2
  exit 1
fi
if [ "$SIGN_TIMESTAMP" = 1 ] && ! printf '%s\n' "$VERIFY_OUT" | grep -q 'Timestamp Server Signature verification: ok'; then
  echo "签名校验失败：未包含可验证的 RFC3161 时间戳。" >&2
  printf '%s\n' "$VERIFY_OUT" | tail -20 >&2
  exit 1
fi
mv -f "$SIGNED" "$FILE"
echo "SIGNED: $FILE"
