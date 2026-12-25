#!/usr/bin/env bash
# 架构门禁：依赖方向、HTTP 层 SQL、前端直接 fetch、legacy 隔离。
set -euo pipefail
cd "$(dirname "$0")/.."

fail=0
fail_msg() {
  echo "ARCH FAIL: $*" >&2
  fail=1
}

# 1) 领域/应用/契约不能依赖传输或数据库实现
for crate in sdw-domain sdw-app sdw-contract; do
  if grep -Eq '^\s*(axum|rusqlite|reqwest)\s*=' "crates/$crate/Cargo.toml"; then
    fail_msg "$crate 不能依赖 axum/rusqlite/reqwest"
  fi
done

# 2) 只有 sdwd 可以有 axum；只有 sdw-store 可以有 rusqlite
for manifest in crates/*/Cargo.toml; do
  crate=$(basename "$(dirname "$manifest")")
  if grep -Eq '^\s*axum\s*=' "$manifest" && [ "$crate" != "sdwd" ]; then
    fail_msg "$crate 不应依赖 axum（只有 sdwd 可以）"
  fi
  if grep -Eq '^\s*rusqlite\s*=' "$manifest" && [ "$crate" != "sdw-store" ]; then
    fail_msg "$crate 不应依赖 rusqlite（只有 sdw-store 可以）"
  fi
done

# 3) HTTP transport 层不允许直接写 SQL
if grep -RInE '\b(SELECT|INSERT[[:space:]]+INTO|UPDATE[[:space:]]+|DELETE[[:space:]]+FROM)\b' \
  crates/sdwd/src/http >/tmp/sdw-arch-sql.txt 2>/dev/null; then
  cat /tmp/sdw-arch-sql.txt >&2
  fail_msg "crates/sdwd/src/http 里出现 SQL；请下沉到 sdw-store"
fi

# 4) 前端只有 shared/api/client.ts 允许 fetch
while IFS= read -r line; do
  case "$line" in
    ui/src/shared/api/client.ts:*) ;;
    *) fail_msg "前端只有 shared/api/client.ts 允许 fetch：$line" ;;
  esac
done < <(grep -RInE --include='*.ts' --include='*.tsx' '(^|[^[:alnum:]_])fetch[[:space:]]*\(' ui/src || true)

# 5) 旧实现目录已删除（对照完成），不能再被引用
if [ -d legacy ] || grep -Eq 'legacy/' Cargo.toml; then
  fail_msg "legacy/ 已删除：不要再把旧实现放回来或加进 workspace"
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi

echo "ARCH OK"
