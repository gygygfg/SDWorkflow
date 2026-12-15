#!/usr/bin/env bash
# 契约生成门禁：Rust DTO -> OpenAPI -> TS 生成物必须与提交一致。
set -euo pipefail
cd "$(dirname "$0")/.."

(
  cd ui
  npm run gen:api
)

if ! git diff --quiet -- ui/src/shared/api/generated; then
  echo "API CONTRACT CHANGED: 请提交 ui/src/shared/api/generated 下的生成物" >&2
  git diff --stat -- ui/src/shared/api/generated >&2
  exit 1
fi

if [ -n "$(git status --porcelain -- ui/src/shared/api/generated)" ]; then
  echo "API CONTRACT CHANGED: 生成物有未跟踪文件，请提交" >&2
  git status --porcelain -- ui/src/shared/api/generated >&2
  exit 1
fi

echo "API OK"
