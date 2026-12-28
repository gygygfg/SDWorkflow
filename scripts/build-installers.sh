#!/usr/bin/env bash
# 一键打 Windows 安装包和 Android APK；Windows 包默认自动发布到更新站点。
#
#   scripts/build-installers.sh
#   scripts/build-installers.sh --windows-only
#   scripts/build-installers.sh --android-only
#   scripts/build-installers.sh --android-only --android-debug
#   scripts/build-installers.sh --skip-ui
#   scripts/build-installers.sh --no-publish
#   scripts/build-installers.sh --notes "本次更新内容"
set -euo pipefail

usage() {
  cat <<'EOF'
一键打 Windows 安装包和 Android APK；Windows 包默认自动发布到更新站点。

用法：
  scripts/build-installers.sh [选项]

选项：
  --windows-only      只打 Windows 安装包
  --android-only      只打 Android APK（不发布）
  --skip-ui           复用 ui/dist，不重建前端
  --android-release   构建 Android release APK（默认）
  --android-debug     仅构建 Android debug APK（不用于交付）
  --install           构建后安装 Android APK
  --no-publish        只打包，不自动发布更新
  --notes TEXT        发布说明（默认「自动构建发布 <版本>」，也可用 SDW_UPDATE_NOTES）
  -h, --help          显示帮助

自动发布读取 .env / 环境变量中的 SDW_UPDATE_URL_BASE（或从 SDW_UPDATE_URL 推导）、
SDW_UPDATE_SIGNING_KEY、SDW_UPDATE_PUBKEY_FILE、SDW_UPDATE_SITE（默认 /srv/sdw-update）
以及 SDW_CODESIGN_* 代码签名配置；未配置更新地址时跳过发布并提示。

并发：默认按 CPU 核数多线程编译（CARGO_BUILD_JOBS / make / CMake / Gradle 并行），
可用 SDW_BUILD_JOBS（并发任务数）覆盖；codegen-units 保持 profile 里的 1，不覆写。
EOF
}

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
# 多线程编译：只显式传递并发度（cargo 默认也会按 CPU 核数并行），
# 不覆写 profile 的 codegen-units —— 本项目 lto = "thin"，把 codegen-units
# 从 1 调大会让每个 crate 产出多份 bitcode 并在 ThinLTO 阶段真做跨模块优化，
# 整体反而更慢（还会因为 profile 变更导致全量重编依赖）。
# 需要限制资源时用 SDW_BUILD_JOBS 覆盖。
if [ -z "${SDW_BUILD_JOBS:-}" ]; then
  if command -v nproc >/dev/null 2>&1; then
    SDW_BUILD_JOBS="$(nproc)"
  elif command -v sysctl >/dev/null 2>&1; then
    SDW_BUILD_JOBS="$(sysctl -n hw.ncpu 2>/dev/null || echo 1)"
  else
    SDW_BUILD_JOBS=1
  fi
fi
case "$SDW_BUILD_JOBS" in
  ''|*[!0-9]*|0) echo "拒绝打包：SDW_BUILD_JOBS 必须是正整数，当前为 '$SDW_BUILD_JOBS'" >&2; exit 2 ;;
esac
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$SDW_BUILD_JOBS}"
export MAKEFLAGS="${MAKEFLAGS:--j$CARGO_BUILD_JOBS}"
export CMAKE_BUILD_PARALLEL_LEVEL="${CMAKE_BUILD_PARALLEL_LEVEL:-$SDW_BUILD_JOBS}"
export GRADLE_OPTS="${GRADLE_OPTS:-} -Dorg.gradle.workers.max=$SDW_BUILD_JOBS"
echo "编译并发：jobs=$CARGO_BUILD_JOBS"
# 安装包里的更新源、日志上传、公网中转等运行时配置都来自仓库 .env；
# 这里安全解析并导出，再交给 Windows 构建脚本写进安装包。
# shellcheck source=scripts/lib/load-env.sh
. "$ROOT/scripts/lib/load-env.sh"
sdw_load_env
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
ANDROID_DEBUG=0
INSTALL=0
AUTO_PUBLISH=1
NOTES="${SDW_UPDATE_NOTES:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --windows-only) DO_ANDROID=0; shift ;;
    --android-only) DO_WINDOWS=0; shift ;;
    --skip-ui) SKIP_UI=1; shift ;;
    --android-release) ANDROID_DEBUG=0; shift ;;
    --android-debug) ANDROID_DEBUG=1; shift ;;
    --install) INSTALL=1; shift ;;
    --no-publish) AUTO_PUBLISH=0; shift ;;
    --notes)
      [ $# -ge 2 ] || { echo "--notes 缺少内容" >&2; exit 2; }
      NOTES="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

if [ -n "${SDW_REHEARSAL:-}" ] || [ -n "${SDW_STUB_RENDER:-}" ]; then
  echo "拒绝打包：检测到 SDW_REHEARSAL / SDW_STUB_RENDER。" >&2
  exit 3
fi
if [ -n "${SDW_UPDATE_ALLOW_UNSIGNED:-}" ]; then
  echo "拒绝打包：检测到 SDW_UPDATE_ALLOW_UNSIGNED。" >&2
  exit 3
fi

# 一键安装包默认只交付生产构建，不带 Rune headless inspect 等测试/开发工具。
if [ "$DO_WINDOWS" = 1 ] && ! grep -Fq \
  'cargo build -p sdw-desktop --release --target x86_64-pc-windows-gnu --no-default-features' \
  "$ROOT/scripts/windows/build-windows.sh"; then
  echo "拒绝打包：Windows 构建没有关闭 Rune inspect/测试工具链。" >&2
  exit 3
fi

# 自动发布沿用 .env 的对外地址；只配置了 SDW_UPDATE_URL 时尝试从清单地址推导。
PUBLISH_URL_BASE="${SDW_UPDATE_URL_BASE:-}"
if [ -z "$PUBLISH_URL_BASE" ] && [ -n "${SDW_UPDATE_URL:-}" ]; then
  case "$SDW_UPDATE_URL" in
    http://*/manifest.json|https://*/manifest.json)
      PUBLISH_URL_BASE="${SDW_UPDATE_URL%/manifest.json}"
      ;;
  esac
fi
PUBLISH_ACTIVE=0
if [ "$DO_WINDOWS" = 1 ] && [ "$AUTO_PUBLISH" = 1 ] && [ -n "$PUBLISH_URL_BASE" ]; then
  PUBLISH_ACTIVE=1
fi
if [ "$PUBLISH_ACTIVE" = 1 ]; then
  if [ -n "${SDW_CODESIGN_PFX:-}" ]; then
    [ -f "$SDW_CODESIGN_PFX" ] || { echo "拒绝自动发布：SDW_CODESIGN_PFX 不存在: $SDW_CODESIGN_PFX" >&2; exit 2; }
  elif [ -n "${SDW_CODESIGN_CERT:-}" ] && [ -n "${SDW_CODESIGN_KEY:-}" ]; then
    [ -f "$SDW_CODESIGN_CERT" ] || { echo "拒绝自动发布：SDW_CODESIGN_CERT 不存在: $SDW_CODESIGN_CERT" >&2; exit 2; }
    [ -f "$SDW_CODESIGN_KEY" ] || { echo "拒绝自动发布：SDW_CODESIGN_KEY 不存在: $SDW_CODESIGN_KEY" >&2; exit 2; }
  else
    echo "拒绝自动发布：未配置完整代码签名证书。" >&2
    echo "请在 .env 配置 SDW_CODESIGN_PFX，或同时配置 SDW_CODESIGN_CERT + SDW_CODESIGN_KEY，或加 --no-publish。" >&2
    exit 2
  fi
  SIGNING_KEY="${SDW_UPDATE_SIGNING_KEY:-/etc/sdw-update/update-key.pem}"
  PUBKEY_FILE="${SDW_UPDATE_PUBKEY_FILE:-/etc/sdw-update/update-pubkey.pem}"
  [ -f "$SIGNING_KEY" ] || { echo "拒绝自动发布：找不到更新清单签名私钥: $SIGNING_KEY" >&2; exit 2; }
  [ -f "$PUBKEY_FILE" ] || { echo "拒绝自动发布：找不到更新清单验签公钥: $PUBKEY_FILE" >&2; exit 2; }
fi

OUT="$ROOT/dist/installers"
mkdir -p "$ROOT/dist"

# 串行化一键打包：避免两个打包进程并发时，后启动的一方清理掉前一方仍在使用的
# `.installers-build.*` / `.stage.*` 目录，导致 cp 找不到输出目录。
LOCK_FILE="$ROOT/dist/.build-installers.lock"
LOCK_DIR="$ROOT/dist/.build-installers.lock.d"
acquire_build_lock() {
  if command -v flock >/dev/null 2>&1; then
    exec 9>"$LOCK_FILE"
    flock 9
    return 0
  fi
  local holder=""
  while ! mkdir "$LOCK_DIR" 2>/dev/null; do
    holder=""
    if [ -f "$LOCK_DIR/pid" ]; then
      holder="$(cat "$LOCK_DIR/pid" 2>/dev/null || true)"
    fi
    if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
      echo "等待另一个打包进程（PID $holder）结束..."
      sleep 2
      continue
    fi
    rm -rf -- "$LOCK_DIR"
  done
  echo "$$" > "$LOCK_DIR/pid"
}
release_build_lock() {
  if [ -n "${LOCK_DIR:-}" ] && [ -d "$LOCK_DIR" ] && [ -f "$LOCK_DIR/pid" ]; then
    if [ "$(cat "$LOCK_DIR/pid" 2>/dev/null || true)" = "$$" ]; then
      rm -rf -- "$LOCK_DIR"
    fi
  fi
}
acquire_build_lock

# 清理上轮异常中断/超时留下的临时与半成品目录，避免 dist 越积越多。
# 如果上一轮刚好在执行最终目录替换时被杀掉，dist/installers 可能不存在，
# 这里优先把留下的上一版交付目录恢复出来，再清理其它残留。
cleanup_stale_build_dirs() {
  local restored=""
  local removed=0
  local dir
  for dir in "$ROOT"/dist/.installers-prev.*; do
    [ -d "$dir" ] || continue
    if [ ! -e "$OUT" ] && [ -z "$restored" ]; then
      restored="$dir"
    else
      rm -rf -- "$dir"
      removed=$((removed + 1))
    fi
  done
  if [ -n "$restored" ]; then
    if mv -- "$restored" "$OUT"; then
      echo "已恢复上轮未完成替换的交付目录：$OUT"
    else
      echo "警告：无法恢复上轮交付目录：$restored" >&2
    fi
  fi
  for dir in \
    "$ROOT"/dist/.installers-build.* \
    "$ROOT"/dist/windows/.stage.* \
    "$ROOT"/dist/windows/.setup.*; do
    [ -d "$dir" ] || continue
    rm -rf -- "$dir"
    removed=$((removed + 1))
  done
  if [ "$removed" -gt 0 ]; then
    echo "已清理上轮构建临时产物：${removed} 个目录"
  fi
}
cleanup_stale_build_dirs

# 构建成功后只保留本轮版本化产物，避免 dist/windows、dist/android 里
# 每次构建都多出一份历史安装包。
prune_previous_windows_builds() {
  local keep="$1"
  local path
  local removed=0
  [ -d "$ROOT/dist/windows" ] || return 0
  while IFS= read -r -d '' path; do
    [ "$path" = "$keep" ] && continue
    rm -f -- "$path"
    removed=$((removed + 1))
  done < <(find "$ROOT/dist/windows" -maxdepth 1 -type f -name 'SDWorkflow-*-setup.exe' -print0)
  if [ "$removed" -gt 0 ]; then
    echo "已清理上轮 Windows 安装包：${removed} 个"
  fi
}

prune_previous_android_builds() {
  local keep="$1"
  local path
  local removed=0
  [ -d "$ROOT/dist/android" ] || return 0
  while IFS= read -r -d '' path; do
    [ "$path" = "$keep" ] && continue
    rm -f -- "$path"
    removed=$((removed + 1))
  done < <(find "$ROOT/dist/android" -maxdepth 1 -type f -name '*.apk' -print0)
  if [ "$removed" -gt 0 ]; then
    echo "已清理上轮 Android APK：${removed} 个"
  fi
}

# 先在隐藏临时目录完成全部产物与校验和，成功后再替换正式目录。
# 否则重建期间会暴露空目录/半成品，打包检查或其他任务会误判 SHA256SUMS 丢失。
OUT_STAGE="$(mktemp -d "$ROOT/dist/.installers-build.XXXXXX")"
BACKUP_OUT=""
cleanup() {
  if [ -n "${OUT_STAGE:-}" ] && [ -d "${OUT_STAGE:-}" ]; then
    rm -rf "$OUT_STAGE"
  fi
  if [ -n "${BACKUP_OUT:-}" ] && [ -d "${BACKUP_OUT:-}" ]; then
    if [ ! -e "$OUT" ]; then
      mv "$BACKUP_OUT" "$OUT" || true
    else
      rm -rf "$BACKUP_OUT"
    fi
  fi
  release_build_lock
  return 0
}
trap cleanup EXIT

WINDOWS_SETUP=""
BUILT_SETUP=""
BUILT_APK=""
DELIVERABLES=()
if [ "$DO_WINDOWS" = 1 ]; then
  echo
  echo "== 1/2 Windows 安装包（$VERSION） =="
  ARGS=(--version "$VERSION")
  [ "$SKIP_UI" = 1 ] && ARGS+=(--skip-ui)
  scripts/windows/build-windows.sh "${ARGS[@]}"
  BUILT_SETUP="$ROOT/dist/windows/SDWorkflow-${VERSION}-setup.exe"
  [ -f "$BUILT_SETUP" ] || { echo "没找到 $BUILT_SETUP" >&2; exit 1; }
  # 交付产物固定文件名，版本/哈希写在 BUILD.txt 里。
  WINDOWS_SETUP="$OUT_STAGE/SDWorkflow-setup.exe"
  cp -f "$BUILT_SETUP" "$WINDOWS_SETUP"
  DELIVERABLES+=("SDWorkflow-setup.exe")
fi

ANDROID_APK=""
if [ "$DO_ANDROID" = 1 ]; then
  echo
  echo "== 2/2 Android APK（$VERSION） =="
  ARGS=()
  if [ "$ANDROID_DEBUG" = 1 ]; then
    ARGS+=(--debug)
  else
    ARGS+=(--release)
  fi
  [ "$INSTALL" = 1 ] && ARGS+=(--install)
  scripts/android/build-apk.sh "${ARGS[@]}"
  if [ "$ANDROID_DEBUG" = 1 ]; then
    BUILT_APK="$ROOT/dist/android/SDWorkflow-${VERSION}-debug.apk"
  else
    BUILT_APK="$ROOT/dist/android/SDWorkflow-${VERSION}-release.apk"
  fi
  [ -n "$BUILT_APK" ] && [ -f "$BUILT_APK" ] || { echo "没找到 Android APK" >&2; exit 1; }
  # 交付产物固定文件名，debug/release 由 BUILD.txt 的 android_mode 区分。
  ANDROID_APK="$OUT_STAGE/SDWorkflow.apk"
  cp -f "$BUILT_APK" "$ANDROID_APK"
  DELIVERABLES+=("SDWorkflow.apk")
fi

echo
echo "== 汇总 =="
[ "${#DELIVERABLES[@]}" -gt 0 ] || { echo "没有可汇总的安装包产物" >&2; exit 1; }
( cd "$OUT_STAGE" && sha256sum "${DELIVERABLES[@]}" > SHA256SUMS.txt )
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
  if [ "$DO_WINDOWS" = 1 ]; then
    echo "windows_test_tools: excluded"
  fi
  if [ "$DO_ANDROID" = 1 ]; then
    if [ "$ANDROID_DEBUG" = 1 ]; then echo "android_mode: debug"; else echo "android_mode: release"; fi
  fi
} > "$OUT_STAGE/BUILD.txt"

if [ "$DO_WINDOWS" = 1 ]; then
  if [ "$PUBLISH_ACTIVE" = 1 ]; then
    echo
    echo "== 自动发布更新 =="
    [ -n "$NOTES" ] || NOTES="自动构建发布 ${VERSION}"
    PUBLISH_ARGS=(
      --version "$VERSION"
      --url-base "$PUBLISH_URL_BASE"
      --notes "$NOTES"
    )
    if [ -n "$ANDROID_APK" ] && [ -f "$ANDROID_APK" ]; then
      PUBLISH_ARGS+=(--mobile-apk "$ANDROID_APK")
    fi
    scripts/update/publish.sh "$WINDOWS_SETUP" "${PUBLISH_ARGS[@]}"
    echo "published: true" >> "$OUT_STAGE/BUILD.txt"
  elif [ "$AUTO_PUBLISH" = 1 ]; then
    echo
    echo "未配置 SDW_UPDATE_URL_BASE / SDW_UPDATE_URL，跳过自动发布（--no-publish 可显式关闭）。"
  else
    echo
    echo "已按 --no-publish 跳过自动发布。"
  fi
fi

if [ -e "$OUT" ]; then
  BACKUP_OUT="$ROOT/dist/.installers-prev.$$"
  rm -rf "$BACKUP_OUT"
  mv "$OUT" "$BACKUP_OUT"
fi
if ! mv "$OUT_STAGE" "$OUT"; then
  if [ -n "$BACKUP_OUT" ] && [ -d "$BACKUP_OUT" ]; then
    mv "$BACKUP_OUT" "$OUT"
    BACKUP_OUT=""
  fi
  echo "替换正式产物目录失败" >&2
  exit 1
fi
OUT_STAGE=""
if [ -n "$BACKUP_OUT" ]; then
  rm -rf "$BACKUP_OUT"
  BACKUP_OUT=""
fi

if [ -n "$BUILT_SETUP" ]; then
  prune_previous_windows_builds "$BUILT_SETUP"
fi
if [ -n "$BUILT_APK" ]; then
  prune_previous_android_builds "$BUILT_APK"
fi

ls -lh "$OUT"
echo
cat "$OUT/SHA256SUMS.txt"
echo
echo "产物目录：$OUT"
