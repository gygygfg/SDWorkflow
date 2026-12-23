#!/usr/bin/env bash
# HTTPS 冒烟：自签证书起 sdwd，验证 HTTP + HTTPS 都能访问，且证书参数必须成对。
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
BIN="$ROOT/target/debug/sdwd"
[ -x "$BIN" ] || cargo build -p sdwd
TMP_ROOT="${SDW_CHECK_TMPDIR:-$ROOT/target/tmp}"
mkdir -p "$TMP_ROOT"
export TMPDIR="$TMP_ROOT" TEMP="$TMP_ROOT" TMP="$TMP_ROOT"

command -v openssl >/dev/null || { echo "缺少 openssl" >&2; exit 1; }
command -v curl >/dev/null || { echo "缺少 curl" >&2; exit 1; }

TMP="$(mktemp -d "$TMP_ROOT/tls.XXXXXX")"
PID=""
cleanup() {
  if [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null; then kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; fi
  rm -rf "$TMP"
}
trap cleanup EXIT

openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$TMP/key.pem" -out "$TMP/cert.pem" -days 1 \
  -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost" 2>/dev/null

HTTP_PORT=18811
TLS_PORT=18443
mkdir -p "$TMP/home"
SDW_HOME="$TMP/home" SDW_ADDR="127.0.0.1:$HTTP_PORT" \
  SDW_TLS_CERT="$TMP/cert.pem" SDW_TLS_KEY="$TMP/key.pem" \
  SDW_TLS_ADDR="127.0.0.1:$TLS_PORT" \
  "$BIN" >"$TMP/server.log" 2>&1 &
PID=$!

for _ in $(seq 1 100); do
  curl -fsS "http://127.0.0.1:$HTTP_PORT/health" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -fsS "http://127.0.0.1:$HTTP_PORT/health" >/dev/null || {
  echo "HTTP 没起来：" >&2; cat "$TMP/server.log" >&2; exit 1
}
echo "HTTP OK"

curl -fsS --cacert "$TMP/cert.pem" "https://localhost:$TLS_PORT/health" >/dev/null || {
  echo "HTTPS 没起来：" >&2; cat "$TMP/server.log" >&2; exit 1
}
echo "HTTPS OK"

if [ -f ui/dist/index.html ]; then
  curl -fsS --cacert "$TMP/cert.pem" "https://localhost:$TLS_PORT/ui/" | grep -q 'id="root"' \
    || { echo "HTTPS /ui/ 内容不对" >&2; exit 1; }
  echo "HTTPS UI OK"
fi

kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""

# 证书和私钥必须成对出现：只给证书应立即失败。
set +e
SDW_HOME="$TMP/home" SDW_ADDR="127.0.0.1:$HTTP_PORT" SDW_TLS_CERT="$TMP/cert.pem" \
  "$BIN" >"$TMP/partial.log" 2>&1
code=$?
set -e
[ "$code" -ne 0 ] || { echo "只设置 SDW_TLS_CERT 时没有失败" >&2; exit 1; }
grep -q 'SDW_TLS_CERT 和 SDW_TLS_KEY 必须同时设置' "$TMP/partial.log" \
  || { echo "缺私钥时错误信息不对：" >&2; cat "$TMP/partial.log" >&2; exit 1; }
echo "TLS 参数成对校验 OK"

# 非回环监听 + 无 token + 无 --insecure-lan：必须拒绝启动。
set +e
SDW_HOME="$TMP/home" SDW_ADDR="0.0.0.0:$HTTP_PORT" "$BIN" >"$TMP/lan.log" 2>&1
code=$?
set -e
[ "$code" -ne 0 ] || { echo "非回环无鉴权监听没有失败" >&2; exit 1; }
grep -q '拒绝把未鉴权的 HTTP 服务暴露到非回环地址' "$TMP/lan.log"   || { echo "非回环拒绝原因不对：" >&2; cat "$TMP/lan.log" >&2; exit 1; }
echo "非回环无鉴权拒绝 OK"

# 显式 --insecure-lan 才能放行（本地测试开关）。
SDW_HOME="$TMP/home" SDW_ADDR="0.0.0.0:$HTTP_PORT" "$BIN" --lan --insecure-lan >"$TMP/lan-ok.log" 2>&1 &
PID=$!
for _ in $(seq 1 100); do
  curl -fsS "http://127.0.0.1:$HTTP_PORT/health" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -fsS "http://127.0.0.1:$HTTP_PORT/health" >/dev/null || {
  echo "--insecure-lan 没起来：" >&2; cat "$TMP/lan-ok.log" >&2; exit 1
}
kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""
# 自签 CA：默认启动就生成 CA + 叶子，/lan/info 指纹与 CA 文件一致。
SELF_HOME="$TMP/self-home"
mkdir -p "$SELF_HOME"
SELF_HTTP=18812
SELF_TLS=18445
SDW_HOME="$SELF_HOME" SDW_ADDR="127.0.0.1:$SELF_HTTP" \
  SDW_TLS_ADDR="127.0.0.1:$SELF_TLS" \
  "$BIN" >"$TMP/self.log" 2>&1 &
PID=$!
for _ in $(seq 1 100); do
  curl -fsS "http://127.0.0.1:$SELF_HTTP/health" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -fsS "http://127.0.0.1:$SELF_HTTP/health" >/dev/null || {
  echo "自签实例 HTTP 没起来：" >&2; cat "$TMP/self.log" >&2; exit 1
}
INFO="$(curl -fsS "http://127.0.0.1:$SELF_HTTP/lan/info")"
echo "$INFO" | grep -q '"trust":"pin"' || { echo "/lan/info trust 不对：$INFO" >&2; exit 1; }
FP_FILE="$(tr -d '\n' < "$SELF_HOME/tls/fingerprint.txt")"
echo "$INFO" | grep -q "$FP_FILE" || { echo "/lan/info 指纹不一致：$INFO" >&2; exit 1; }
[ "${#FP_FILE}" -eq 64 ] || { echo "指纹不是 64 位：$FP_FILE" >&2; exit 1; }
curl -fsS "https://localhost:$SELF_TLS/health" --cacert "$SELF_HOME/tls/ca.pem" >/dev/null || {
  echo "自签 HTTPS 校验失败：" >&2; cat "$TMP/self.log" >&2; exit 1
}
curl -fsS "http://127.0.0.1:$SELF_HTTP/lan/ca.pem" | grep -q "BEGIN CERTIFICATE" \
  || { echo "/lan/ca.pem 内容不对" >&2; exit 1; }
echo "自签 CA OK"
kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""

# 自动自签可监听局域网；远程业务接口由设备 token 中间件保护，无需额外旗标。
SDW_HOME="$SELF_HOME" SDW_TLS_ADDR="0.0.0.0:$SELF_TLS" \
  SDW_ADDR="127.0.0.1:$SELF_HTTP" "$BIN" >"$TMP/tls-lan-auto.log" 2>&1 &
PID=$!
for _ in $(seq 1 100); do
  curl -fsS "http://127.0.0.1:$SELF_HTTP/lan/info" >/dev/null 2>&1 && break
  sleep 0.1
done
LAN_INFO="$(curl -fsS "http://127.0.0.1:$SELF_HTTP/lan/info")"
echo "$LAN_INFO" | grep -q '"tls":true' \
  || { echo "自动自签没有启用 TLS：$LAN_INFO" >&2; cat "$TMP/tls-lan-auto.log" >&2; exit 1; }
echo "$LAN_INFO" | grep -q '"pairing_supported":true' \
  || { echo "自动自签没有开放配对：$LAN_INFO" >&2; cat "$TMP/tls-lan-auto.log" >&2; exit 1; }
echo "自动自签局域网监听 OK"

kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""
echo "TLS OK"
