#!/usr/bin/env bash
# 构建 SDWorkflow Android WebView 壳 APK。
#
#   scripts/android/build-apk.sh              # release APK（自动生成本地自签发布密钥）
#   scripts/android/build-apk.sh --release    # 同上；已有 android/keystore.properties 时复用它
#   scripts/android/build-apk.sh --debug      # 仅本地调试（debuggable，不用于安装包交付）
#   scripts/android/build-apk.sh --install    # 构建后 adb install -r
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$(pwd)"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2 || echo 2.0.0-alpha.1)"
MODE="release"
INSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --release) MODE="release"; shift ;;
    --debug) MODE="debug"; shift ;;
    --install) INSTALL=1; shift ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

fail() {
  echo "ANDROID BUILD FAIL: $*" >&2
  exit 1
}

prop_value() {
  local file="$1" key="$2"
  sed -n "s/^[[:space:]]*${key}[[:space:]]*=[[:space:]]*//p" "$file" | tail -1 | tr -d '\r'
}

ensure_release_keystore() {
  local props="$ROOT/android/keystore.properties"
  local key_dir="$ROOT/android/keystore"
  local key_file="$key_dir/sdworkflow-release.jks"
  [ -f "$props" ] && return 0

  if [ -f "$key_file" ]; then
    fail "找到 $key_file 但缺少 android/keystore.properties；请恢复密码配置，或先移除旧密钥再重建"
  fi
  command -v keytool >/dev/null 2>&1 || fail "缺少 keytool（需要 JDK 17）"
  mkdir -p "$key_dir"
  chmod 700 "$key_dir"

  local password
  password="$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')"
  [ -n "$password" ] || fail "无法生成发布签名密钥密码"
  keytool -genkeypair -noprompt \
    -keystore "$key_file" \
    -storetype PKCS12 \
    -storepass "$password" \
    -keypass "$password" \
    -alias sdworkflow \
    -keyalg RSA \
    -keysize 4096 \
    -validity 10000 \
    -dname "CN=SDWorkflow Local Release, O=SDWorkflow, C=CN" \
    >/dev/null 2>&1
  chmod 600 "$key_file"
  (
    umask 077
    {
      echo "# 本机自动生成的 Android 发布签名；已 gitignore，不要提交"
      echo "storeFile=../keystore/sdworkflow-release.jks"
      echo "storePassword=$password"
      echo "keyAlias=sdworkflow"
      echo "keyPassword=$password"
    } >"$props"
  )
  chmod 600 "$props"
  echo "已自动生成 Android 本地自签发布密钥：android/keystore/sdworkflow-release.jks"
}

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK" ]; then
  for c in /opt/android-sdk "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
    if [ -d "$c" ]; then SDK="$c"; break; fi
  done
fi
if [ -z "$SDK" ] || [ ! -d "$SDK" ]; then
  echo "没有找到 Android SDK。" >&2
  echo "安装 Android Studio，或设置 ANDROID_HOME=/path/to/android-sdk。" >&2
  exit 1
fi
export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
export PATH="$SDK/platform-tools:$SDK/cmdline-tools/latest/bin:$PATH"

[ -d "$SDK/platforms/android-34" ] || {
  echo "缺少 Android SDK Platform 34：sdkmanager \"platforms;android-34\"" >&2
  exit 1
}
BUILD_TOOLS_VERSION="${SDW_ANDROID_BUILD_TOOLS:-35.0.0}"
BUILD_TOOLS="$SDK/build-tools/$BUILD_TOOLS_VERSION"
[ -d "$BUILD_TOOLS" ] || {
  echo "缺少 Build-Tools $BUILD_TOOLS_VERSION（16 KB 对齐需要 zipalign -P 16）：sdkmanager \"build-tools;$BUILD_TOOLS_VERSION\"" >&2
  exit 1
}
[ -x "$BUILD_TOOLS/zipalign" ] || fail "缺少 $BUILD_TOOLS/zipalign"
[ -x "$BUILD_TOOLS/apksigner" ] || fail "缺少 $BUILD_TOOLS/apksigner"
[ -x "$BUILD_TOOLS/aapt" ] || fail "缺少 $BUILD_TOOLS/aapt"

if [ "$MODE" = "release" ]; then
  ensure_release_keystore
  PROPS="$ROOT/android/keystore.properties"
  STORE_FILE="$(prop_value "$PROPS" storeFile)"
  STORE_PASSWORD="$(prop_value "$PROPS" storePassword)"
  KEY_ALIAS="$(prop_value "$PROPS" keyAlias)"
  KEY_PASSWORD="$(prop_value "$PROPS" keyPassword)"
  [ -n "$STORE_FILE" ] && [ -n "$STORE_PASSWORD" ] && [ -n "$KEY_ALIAS" ] && [ -n "$KEY_PASSWORD" ] \
    || fail "android/keystore.properties 字段不完整（需要 storeFile/storePassword/keyAlias/keyPassword）"
  case "$STORE_FILE" in
    /*) STORE_PATH="$STORE_FILE" ;;
    *) STORE_PATH="$ROOT/android/app/$STORE_FILE" ;;
  esac
  [ -f "$STORE_PATH" ] || fail "找不到发布签名文件：$STORE_PATH"
else
  STORE_PATH="$HOME/.android/debug.keystore"
  STORE_PASSWORD="android"
  KEY_ALIAS="androiddebugkey"
  KEY_PASSWORD="android"
fi

printf 'sdk.dir=%s\n' "$SDK" > android/local.properties

cd android
TASK="assembleRelease"
GRADLE_ARGS=(--no-daemon)
if [ "$MODE" = "debug" ]; then
  TASK="assembleDebug"
  GRADLE_ARGS+=("-PsdwAndroidDebug=1")
fi
./gradlew "${GRADLE_ARGS[@]}" "$TASK"

APK="app/build/outputs/apk/$MODE/app-${MODE}.apk"
if [ ! -f "$APK" ] && [ "$MODE" = "release" ]; then
  APK="app/build/outputs/apk/release/app-release-unsigned.apk"
fi
[ -f "$APK" ] || fail "构建结束但没找到 APK（$MODE）"
if [ "$MODE" = "debug" ] && [ ! -f "$STORE_PATH" ]; then
  fail "找不到 Android debug keystore：$STORE_PATH"
fi

OUT="$ROOT/dist/android"
mkdir -p "$OUT"
DEST="$OUT/SDWorkflow-${VERSION}-${MODE}.apk"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sdw-android-apk.XXXXXX")"
cleanup() {
  rm -f "$TMP_DIR/aligned.apk" "$TMP_DIR/signed.apk" "$TMP_DIR/badging.txt"
  rmdir "$TMP_DIR" 2>/dev/null || true
}
trap cleanup EXIT

ALIGNED="$TMP_DIR/aligned.apk"
SIGNED="$TMP_DIR/signed.apk"
"$BUILD_TOOLS/zipalign" -P 16 -f 4 "$APK" "$ALIGNED"
export SDW_APK_STORE_PASS="$STORE_PASSWORD"
export SDW_APK_KEY_PASS="$KEY_PASSWORD"
"$BUILD_TOOLS/apksigner" sign \
  --ks "$STORE_PATH" \
  --ks-key-alias "$KEY_ALIAS" \
  --ks-pass env:SDW_APK_STORE_PASS \
  --key-pass env:SDW_APK_KEY_PASS \
  --out "$SIGNED" \
  "$ALIGNED"
unset SDW_APK_STORE_PASS SDW_APK_KEY_PASS

"$BUILD_TOOLS/zipalign" -c -P 16 4 "$SIGNED" >/dev/null || fail "APK 16 KB 页对齐校验失败"
"$BUILD_TOOLS/apksigner" verify "$SIGNED" >/dev/null || fail "APK 签名校验失败"
if [ "$MODE" = "release" ]; then
  BADGING="$TMP_DIR/badging.txt"
  "$BUILD_TOOLS/aapt" dump badging "$SIGNED" >"$BADGING"
  if grep -q '^application-debuggable' "$BADGING"; then
    fail "release APK 仍带 android:debuggable"
  fi
fi
install -m 0644 "$SIGNED" "$DEST"

echo
echo "模式: $MODE"
echo "签名: $KEY_ALIAS ($([ "$MODE" = release ] && echo '自动自签发布密钥' || echo 'Android debug key'))"
echo "16 KB 页对齐: OK"
ls -lh "$DEST"
sha256sum "$DEST"

if [ "$INSTALL" = 1 ]; then
  if ! adb install -r "$DEST"; then
    echo "提示：若设备仍安装旧 debug 包，签名不同需要先执行 adb uninstall com.sdworkflow.app" >&2
    exit 1
  fi
fi
