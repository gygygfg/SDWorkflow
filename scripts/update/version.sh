#!/usr/bin/env bash
# 生成带项目名 + 打包时间哈希的版本号（semver build metadata）。
#
#   scripts/update/version.sh              # 2.0.0-alpha.1+sdworkflow.a1b2c3d4
#   scripts/update/version.sh --base       # 2.0.0-alpha.1
#   scripts/update/version.sh --build-id   # a1b2c3d4
#   scripts/update/version.sh --stamp      # 20261213053000
#   scripts/update/version.sh 1.2.3        # 用指定基础版本
#
# 环境变量：
#   SDW_BUILD_STAMP  固定打包时间（UTC YYYYMMDDHHMMSS），用于可复现构建
#
# 打包脚本只调用一次，然后把结果导出为 SDW_VERSION，保证 exe 自报版本、
# Android versionName、更新清单和移动端清单条目完全一致。
set -euo pipefail

cd "$(dirname "$0")/../.."

MODE="full"
BASE=""
for arg in "$@"; do
  case "$arg" in
    --base) MODE="base" ;;
    --build-id) MODE="build-id" ;;
    --stamp) MODE="stamp" ;;
    -h|--help) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -* ) echo "未知参数: $arg" >&2; exit 2 ;;
    *) BASE="$arg" ;;
  esac
done

BASE="${BASE:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)}"
STAMP="${SDW_BUILD_STAMP:-$(date -u +%Y%m%d%H%M%S)}"
HASH="$(printf 'SDWorkflow %s' "$STAMP" | sha256sum | cut -c1-8)"

case "$MODE" in
  base) printf '%s\n' "$BASE" ;;
  build-id) printf '%s\n' "$HASH" ;;
  stamp) printf '%s\n' "$STAMP" ;;
  full) printf '%s+sdworkflow.%s\n' "$BASE" "$HASH" ;;
esac
