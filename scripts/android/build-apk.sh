#!/usr/bin/env bash
# 构建 SDWorkflow Android WebView 壳 APK。
#
#   scripts/android/build-apk.sh              # debug APK（Android 默认 debug key）
#   scripts/android/build-apk.sh --release    # release（需要 android/keystore.properties）
#   scripts/android/build-apk.sh --install    # 构建后 adb install -r
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$(pwd)"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2 || echo 2.0.0-alpha.1)"
MODE="debug"
INSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --release) MODE="release"; shift ;;
    --debug) MODE="debug"; shift ;;
    --install) INSTALL=1; shift ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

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
[ -d "$SDK/build-tools/34.0.0" ] || {
  echo "缺少 Build-Tools 34.0.0：sdkmanager \"build-tools;34.0.0\"" >&2
  exit 1
}

printf 'sdk.dir=%s\n' "$SDK" > android/local.properties

cd android
TASK="assembleDebug"
[ "$MODE" = "release" ] && TASK="assembleRelease"
./gradlew --no-daemon "$TASK"

APK="app/build/outputs/apk/$MODE/app-${MODE}.apk"
MODE_SUFFIX="$MODE"
if [ ! -f "$APK" ] && [ "$MODE" = "release" ]; then
  APK="app/build/outputs/apk/release/app-release-unsigned.apk"
  MODE_SUFFIX="release-unsigned"
fi
[ -f "$APK" ] || { echo "构建结束但没找到 APK（$MODE）" >&2; exit 1; }

OUT="$ROOT/dist/android"
mkdir -p "$OUT"
DEST="$OUT/SDWorkflow-${VERSION}-${MODE_SUFFIX}.apk"
cp -f "$APK" "$DEST"
echo
ls -lh "$DEST"
sha256sum "$DEST"

if [ "$INSTALL" = 1 ]; then
  adb install -r "$DEST"
fi
