#!/usr/bin/env bash
# 大工程性能 / 长稳压测（release，手动运行，不进入默认 cargo test）。
#
#   scripts/perf.sh                 # 默认 15 秒混合写 soak
#   SDW_PERF_SOAK_SECS=60 scripts/perf.sh
#   SDW_PERF_SOAK_SECS=0 scripts/perf.sh   # 只跑延迟基准
#
# 数据：2 万素材 / 10 万标签 / 2 万作业 / 20 万事件 / 1000 段时间轴。
# 预算见 crates/sdwd/tests/perf.rs 与 docs/v2/performance.md。
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"

echo "==> 构建 release 并运行大工程压测（soak=${SDW_PERF_SOAK_SECS:-15}s）"
exec cargo test --release -p sdwd --test perf -- --ignored --nocapture --test-threads=1 "$@"
