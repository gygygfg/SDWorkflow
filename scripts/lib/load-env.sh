#!/usr/bin/env bash
# 从仓库根目录 .env 加载本地密钥/域名/证书路径（不进 git）。
# 用法：. "$(dirname "$0")/lib/load-env.sh"; sdw_load_env
sdw_load_env() {
  local root
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  if [ -f "$root/.env" ]; then
    set -a
    # shellcheck disable=SC1090
    . "$root/.env"
    set +a
  fi
}
