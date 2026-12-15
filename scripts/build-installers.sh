#!/usr/bin/env bash
# 一键打 Windows 安装包和 Android APK。
#
#   scripts/build-installers.sh
#   scripts/build-installers.sh --windows-only
#   scripts/build-installers.sh --android-only --android-release
#   scripts/build-installers.sh --skip-ui
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
BASE_VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2 || echo 2.0.0-alpha.1)"
# 打包时间只取一次：哈希由它算出来，版本号里只保留哈希。
if [ -z "${SDW_BUILD_STAMP:-}" ]; then
  export SDW_BUILD_STAMP="$(date -u +%Y%m%d%H%M%S)"
fi
# 打包时间哈希只算一次：exe（build.rs）、安装包文件名、更新清单都用它。
export SDW_VERSION="${SDW_VERSION:-$(scripts/update/version.sh "$BASE_VERSION")}"
VERSION="$SDW_VERSION"

DO_WINDOWS=1
DO_ANDROID=1
SKIP_UI=0
ANDROID_RELEASE=0
INSTALL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --windows-only) DO_ANDROID=0; shift ;;
    --android-only) DO_WINDOWS=0; shift ;;
    --skip-ui) SKIP_UI=1; shift ;;
    --android-release) ANDROID_RELEASE=1; shift ;;
    --install) INSTALL=1; shift ;;
    -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

if [ -n "${SDW_REHEARSAL:-}" ] || [ -n "${SDW_STUB_RENDER:-}" ]; then
  echo "拒绝打包：检测到 SDW_REHEARSAL / SDW_STUB_RENDER。" >&2
  exit 3
fi

OUT="$ROOT/dist/installers"
rm -rf "$OUT"
mkdir -p "$OUT"

WINDOWS_SETUP=""
if [ "$DO_WINDOWS" = 1 ]; then
  echo
  echo "== 1/2 Windows 安装包（$VERSION） =="
  ARGS=(--version "$VERSION")
  [ "$SKIP_UI" = 1 ] && ARGS+=(--skip-ui)
  scripts/windows/build-windows.sh "${ARGS[@]}"
  WINDOWS_SETUP="$ROOT/dist/windows/SDWorkflow-${VERSION}-setup.exe"
  [ -f "$WINDOWS_SETUP" ] || { echo "没找到 $WINDOWS_SETUP" >&2; exit 1; }
  cp -f "$WINDOWS_SETUP" "$OUT/"
fi

ANDROID_APK=""
if [ "$DO_ANDROID" = 1 ]; then
  echo
  echo "== 2/2 Android APK（$BASE_VERSION） =="
  ARGS=()
  if [ "$ANDROID_RELEASE" = 1 ]; then
    ARGS+=(--release)
  else
    ARGS+=(--debug)
  fi
  [ "$INSTALL" = 1 ] && ARGS+=(--install)
  scripts/android/build-apk.sh "${ARGS[@]}"
  if [ "$ANDROID_RELEASE" = 1 ]; then
    ANDROID_APK="$(ls -1 "$ROOT"/dist/android/SDWorkflow-"${BASE_VERSION}"-release*.apk 2>/dev/null | head -1 || true)"
  else
    ANDROID_APK="$ROOT/dist/android/SDWorkflow-${BASE_VERSION}-debug.apk"
  fi
  [ -n "$ANDROID_APK" ] && [ -f "$ANDROID_APK" ] || { echo "没找到 Android APK" >&2; exit 1; }
  cp -f "$ANDROID_APK" "$OUT/"
fi

echo
echo "== 汇总 =="
( cd "$OUT" && sha256sum ./*.exe ./*.apk > SHA256SUMS.txt 2>/dev/null || true )
{
  echo "SDWorkflow ${VERSION}"
  echo "version: ${VERSION}"
  echo "base_version: ${BASE_VERSION}"
  echo "build_hash: ${VERSION#*+sdworkflow.}"
  echo "build_stamp: ${SDW_BUILD_STAMP:-unknown}"
  echo "built_at: $(date -Iseconds)"
  echo "commit: $(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
  if [ -n "$(git status --porcelain 2>/dev/null)" ]; then echo "git_dirty: true"; else echo "git_dirty: false"; fi
  echo "windows_setup: $(basename "${WINDOWS_SETUP:--}" 2>/dev/null || echo -)"
  echo "android_apk: $(basename "${ANDROID_APK:--}" 2>/dev/null || echo -)"
} > "$OUT/BUILD.txt"

ls -lh "$OUT"
echo
cat "$OUT/SHA256SUMS.txt"
echo
echo "产物目录：$OUT"
