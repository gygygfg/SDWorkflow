#!/usr/bin/env bash
# 统一校验入口。
#   scripts/check.sh            全量：fmt + Rust 测试 + 架构 + 前端构建 + E2E
#   scripts/check.sh --quick    跳过 E2E
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo test --workspace
scripts/check-arch.sh
scripts/check-api.sh
scripts/check-packaging.sh
scripts/check-tls.sh

(
  cd ui
  npm run build
)

if [ "${1:-}" != "--quick" ]; then
  cargo build -p sdwd
  (
    cd ui
    npx playwright test
  )
fi

echo "CHECK OK"
