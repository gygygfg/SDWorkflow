# v1 迁移清单

这些文件是从旧实现（`legacy/`，已于 2026-12-10 删除）静态提取的参考清单，不是 v2 契约：

- `old-routes.txt`：v1 的 330 条路由路径（只提取路径，不含方法）。
- `old-tools.txt`：v1 的 45 个 Agent 工具名与描述。

重新生成：

```bash
python3 - <<'PY'
import re, pathlib
root = pathlib.Path('legacy/crates/sdwd/src')
rows = set()
for f in root.rglob('*.rs'):
    text = f.read_text(errors='ignore')
    for m in re.finditer(r'\.route\(\s*"([^"]+)"', text):
        rows.add((m.group(1), str(f)))
for path, f in sorted(rows):
    print(path, f, sep='\t')
PY
```

v2 的路由单一事实源是 `crates/sdw-contract/src/routes.rs`，由
`crates/sdwd/tests/api.rs` 对账，不要从这份清单直接复制。
