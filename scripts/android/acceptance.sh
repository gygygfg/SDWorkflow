#!/usr/bin/env bash
# Android 真机/模拟器验收：起本地 sdwd --lan --insecure-lan -> 装 APK -> 带 server_url 启动 ->
# 等 Rune 原生界面在 logcat 里的 ui_ready -> 截图 -> 清理。
#
#   scripts/android/acceptance.sh
#   scripts/android/acceptance.sh --url http://192.168.1.10:8801      # 真机连电脑
#   scripts/android/acceptance.sh --no-emulator --serial <serial>     # 用已连接设备
#   scripts/android/acceptance.sh --apk dist/android/xxx.apk --no-server
#
# 依赖：Android SDK（adb + emulator + AVD sdw-test）、本地 sdwd 构建产物、bash。
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$(pwd)"

APK=""
APK_FROM_ARG=0
URL=""
SERIAL=""
AVD="${SDW_AVD:-sdw-test}"
AVD_HOME="${ANDROID_AVD_HOME:-$HOME/.android/avd}"
PORT="${SDW_PORT:-8801}"
TIMEOUT=120
USE_EMULATOR=1
START_SERVER=1
KEEP=0
REINSTALL=1

while [ $# -gt 0 ]; do
  case "$1" in
    --apk) APK="$2"; APK_FROM_ARG=1; shift 2 ;;
    --url) URL="$2"; shift 2 ;;
    --serial) SERIAL="$2"; shift 2 ;;
    --avd) AVD="$2"; shift 2 ;;
    --port) PORT="$2"; shift 2 ;;
    --timeout) TIMEOUT="$2"; shift 2 ;;
    --no-emulator) USE_EMULATOR=0; shift ;;
    --no-server) START_SERVER=0; shift ;;
    --keep) KEEP=1; shift ;;
    -h|--help) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

fail() { echo "ANDROID ACCEPTANCE FAIL: $*" >&2; exit 1; }
step() { echo "[android-acceptance] $*"; }

latest_apk_for_mode() {
  local mode="$1"
  if [ -n "${SDW_VERSION:-}" ] && [ -f "$ROOT/dist/android/SDWorkflow-${SDW_VERSION}-${mode}.apk" ]; then
    printf '%s\n' "$ROOT/dist/android/SDWorkflow-${SDW_VERSION}-${mode}.apk"
    return 0
  fi
  ls -1t "$ROOT/dist/android"/SDWorkflow-*-"${mode}".apk 2>/dev/null | head -1 || true
}

# ---- SDK / adb ----
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK" ]; then
  for c in /opt/android-sdk "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
    [ -d "$c" ] && SDK="$c" && break
  done
fi
[ -n "$SDK" ] && [ -d "$SDK" ] || fail "没有找到 Android SDK（设置 ANDROID_HOME）"
ADB="$SDK/platform-tools/adb"
EMULATOR="$SDK/emulator/emulator"
[ -x "$ADB" ] || fail "缺 adb：$ADB"

ART="$ROOT/dist/acceptance/android"
mkdir -p "$ART"
LOG="$ART/android-acceptance.log"
: > "$LOG"
exec > >(tee -a "$LOG") 2>&1

# ---- APK ----
if [ -z "$APK" ]; then
  for mode in release debug; do
    candidate="$(latest_apk_for_mode "$mode")"
    if [ -n "$candidate" ] && [ -f "$candidate" ]; then
      APK="$candidate"
      break
    fi
  done
fi
[ -n "$APK" ] && [ -f "$APK" ] || fail "没找到 APK，先跑 scripts/android/build-apk.sh"
step "APK: $APK"

# ---- 本地服务 ----
SERVER_PID=""
REVERSE=0
cleanup() {
  if [ -n "${SERIAL:-}" ] && [ "$REVERSE" = 1 ]; then
    "$ADB" -s "$SERIAL" reverse --remove "tcp:$PORT" >/dev/null 2>&1 || true
  fi
  if [ -n "$SERVER_PID" ] && kill -0 "$SERVER_PID" 2>/dev/null; then
    step "停止本地 sdwd (PID $SERVER_PID)"
    kill "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  if [ -n "${EMULATOR_PID:-}" ] && [ "$KEEP" = 0 ] && kill -0 "$EMULATOR_PID" 2>/dev/null; then
    step "关闭模拟器"
    "$ADB" -s "$SERIAL" emu kill >/dev/null 2>&1 || kill "$EMULATOR_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

server_up() { curl -fsS --max-time 2 "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; }

if [ "$START_SERVER" = 1 ] && ! server_up; then
  BIN="$ROOT/target/release/sdwd"
  if [ ! -x "$BIN" ]; then
    BIN="$ROOT/target/debug/sdwd"
    [ -x "$BIN" ] || cargo build -p sdwd
    BIN="$ROOT/target/debug/sdwd"
  fi
  SERVER_HOME="$ART/server-home"
  rm -rf "$SERVER_HOME"
  mkdir -p "$SERVER_HOME"
  step "启动 $BIN --lan --insecure-lan（SDW_HOME=$SERVER_HOME）"
  # --insecure-lan 只用于模拟器/adb reverse 的明文测试；生产禁止。
  SDW_HOME="$SERVER_HOME" SDW_ADDR="0.0.0.0:$PORT" "$BIN" --lan --insecure-lan >"$ART/sdwd.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 100); do
    server_up && break
    sleep 0.2
  done
  server_up || fail "本地 sdwd 没在 127.0.0.1:$PORT 起来（看 $ART/sdwd.log）"
fi
if [ "$START_SERVER" = 1 ]; then
  server_up && step "服务就绪: http://127.0.0.1:$PORT/health"
fi

# ---- 设备 ----
list_devices() {
  "$ADB" devices | awk 'NR>1 && $2=="device" {print $1}'
}

if [ -z "$SERIAL" ]; then
  SERIAL="$(list_devices | head -1)"
fi

if [ -z "$SERIAL" ]; then
  if [ "$USE_EMULATOR" = 0 ]; then
    fail "没有已连接的设备（先 adb connect / 打开 USB 调试，或去掉 --no-emulator）"
  fi
  [ -x "$EMULATOR" ] || fail "缺 emulator：$EMULATOR"
  [ -d "$AVD_HOME/$AVD.avd" ] || fail "没有 AVD $AVD（sdkmanager + avdmanager 创建）"
  step "启动模拟器 $AVD（无窗口）"
  "$EMULATOR" -avd "$AVD" -no-window -no-audio -no-boot-anim -no-snapshot -gpu swiftshader_indirect \
    >"$ART/emulator.log" 2>&1 &
  EMULATOR_PID=$!
  for _ in $(seq 1 300); do
    SERIAL="$(list_devices | head -1)"
    [ -n "$SERIAL" ] && break
    if ! kill -0 "$EMULATOR_PID" 2>/dev/null; then
      tail -20 "$ART/emulator.log" >&2 || true
      fail "模拟器进程提前退出（看 $ART/emulator.log）"
    fi
    sleep 1
  done
  [ -n "$SERIAL" ] || fail "模拟器 300 秒内没连上 adb"
fi

step "设备: $SERIAL"
for _ in $(seq 1 240); do
  booted="$("$ADB" -s "$SERIAL" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r\n' || true)"
  [ "$booted" = "1" ] && break
  sleep 1
done
[ "${booted:-}" = "1" ] || fail "设备没完成开机"
# 刚开机时系统还在应用显示/密度配置，会重建 Activity；等几秒再启动，日志才干净。
sleep 3

# ---- ABI 匹配 ----
device_abis="$("$ADB" -s "$SERIAL" shell getprop ro.product.cpu.abilist 2>/dev/null | tr -d '\r\n')"
device_abis="${device_abis//,/ }"
apk_matches_device() {
  local file="$1"
  local abi
  for abi in $device_abis; do
    if unzip -Z1 "$file" 2>/dev/null | grep -qx "lib/$abi/libsdw_android.so"; then
      return 0
    fi
  done
  return 1
}
if [ -n "$device_abis" ] && ! apk_matches_device "$APK"; then
  if [ "$APK_FROM_ARG" = 1 ]; then
    fail "指定 APK 不含设备支持的 ABI（$device_abis）：$APK"
  fi
  selected=""
  for mode in release debug; do
    candidate="$(latest_apk_for_mode "$mode")"
    if [ -n "$candidate" ] && [ -f "$candidate" ] && apk_matches_device "$candidate"; then
      selected="$candidate"
      break
    fi
  done
  [ -n "$selected" ] || fail "没有匹配设备 ABI（$device_abis）的 APK；请运行 scripts/android/build-apk.sh --debug 或指定 SDW_ANDROID_ABIS"
  APK="$selected"
  step "切换匹配 ABI 的 APK: $APK"
fi

# ---- 安装 ----
if [ "$REINSTALL" = 1 ]; then
  step "安装 APK"
  install_out="$("$ADB" -s "$SERIAL" install -r -t "$APK" 2>&1)" || true
  if ! grep -q 'Success' <<<"$install_out" && grep -q 'INSTALL_FAILED_UPDATE_INCOMPATIBLE' <<<"$install_out"; then
    step "检测到旧 debug/不同签名包，卸载验收设备上的旧测试包后重装"
    "$ADB" -s "$SERIAL" uninstall com.sdworkflow.app >/dev/null 2>&1 || true
    install_out="$("$ADB" -s "$SERIAL" install -t "$APK" 2>&1)" || true
  fi
  echo "$install_out"
  case "$install_out" in
    *Success*) ;;
    *) fail "adb install 失败" ;;
  esac
  sleep 2
fi

# 真机/模拟器都优先用 adb reverse：设备上的 127.0.0.1:PORT 直接转发到电脑。
# 不支持 reverse 时退回模拟器的 10.0.2.2。
if "$ADB" -s "$SERIAL" reverse "tcp:$PORT" "tcp:$PORT" >/dev/null 2>&1; then
  REVERSE=1
  step "adb reverse tcp:$PORT -> 127.0.0.1:$PORT"
fi

[ -n "$URL" ] || {
  if [ "$REVERSE" = 1 ]; then
    URL="http://127.0.0.1:$PORT"
  else
    URL="http://10.0.2.2:$PORT"
  fi
}

# 边界：非法地址必须停在设置页，不能切到 Rune。
step "边界：非法地址应停在设置页"
"$ADB" -s "$SERIAL" logcat -c
"$ADB" -s "$SERIAL" shell am force-stop com.sdworkflow.app
"$ADB" -s "$SERIAL" shell am start -n com.sdworkflow.app/.MainActivity -e server_url "ftp://bad" >/dev/null 2>&1 || true
invalid_ok=0
for _ in $(seq 1 40); do
  "$ADB" -s "$SERIAL" logcat -d -s SDWorkflow:I Rune:I >"$ART/logcat-invalid.txt" 2>/dev/null || true
  if grep -q 'connect_error invalid_url' "$ART/logcat-invalid.txt"; then
    invalid_ok=1
    break
  fi
  sleep 0.5
done
[ "$invalid_ok" = 1 ] || fail "非法地址没有拒绝（缺 connect_error invalid_url 日志）"
if grep -qE 'rune_ready|ui_ready text=' "$ART/logcat-invalid.txt"; then
  fail "非法地址仍然切到了 Rune 界面"
fi
step "非法地址已拒绝"

step "连接并打开 Rune: $URL"

"$ADB" -s "$SERIAL" logcat -c
"$ADB" -s "$SERIAL" shell am force-stop com.sdworkflow.app
"$ADB" -s "$SERIAL" shell am start -W -n com.sdworkflow.app/.MainActivity -e server_url "$URL" \
  >"$ART/am-start.log" 2>&1 || fail "am start 失败（看 $ART/am-start.log）"

# ---- 等 ui_ready ----
LOGDUMP="$ART/logcat.txt"
ready=0
for _ in $(seq 1 "$TIMEOUT"); do
  "$ADB" -s "$SERIAL" logcat -d -s SDWorkflow:I Rune:I >"$LOGDUMP" 2>/dev/null || true
  if grep -qE 'ui_ready text=[1-9][0-9]*' "$LOGDUMP"; then
    ready=1
    break
  fi
  if grep -qE 'rune_init_failed|p2p_recovery_failed|connect_error' "$LOGDUMP"; then
    grep -E 'rune_init_failed|p2p_recovery_failed|connect_error' "$LOGDUMP" | tail -3
    fail "Rune 原生界面启动或连接失败"
  fi
  sleep 1
done
if [ "$ready" != 1 ]; then
  tail -20 "$LOGDUMP" || true
  fail "等不到 ui_ready（$TIMEOUT 秒），Rune 原生界面可能没渲染或地址不通"
fi
grep -E 'connect |rune_ready|ui_ready' "$LOGDUMP" | tail -5
step "ui_ready"

# ---- 截图 ----
# 无窗口模拟器偶尔会抓到 Rune 还没合成的一帧（整屏黑），多抓几次取最大的。
SHOT="$ART/android-rune.png"
size=0
sleep 2
for i in 1 2 3 4 5; do
  "$ADB" -s "$SERIAL" exec-out screencap -p >"$SHOT.tmp" 2>/dev/null || true
  cur=$(wc -c <"$SHOT.tmp" 2>/dev/null | tr -d ' ')
  [ -n "$cur" ] || cur=0
  if [ "$cur" -gt "$size" ]; then
    size="$cur"
    mv -f "$SHOT.tmp" "$SHOT"
  fi
  [ "$size" -ge 40000 ] && break
  sleep 1
done
rm -f "$SHOT.tmp"
if [ "$size" -lt 10000 ]; then
  fail "截图太小（$size 字节），界面可能空白"
fi
step "截图: $SHOT ($((size / 1024)) KB)"

step "ANDROID ACCEPTANCE PASS"
