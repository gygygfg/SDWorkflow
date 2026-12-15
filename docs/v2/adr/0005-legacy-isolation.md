# ADR-0005：旧实现只读隔离

- 状态：接受
- 日期：2026-12-06

## 背景

全量重写需要参考 v1 的行为、接口、算法输出和测试，但旧代码不能继续参与编译，否则新架构会被旧依赖拖住。

## 决策

- 把 v1 的 `crates/`、`ui/`、`config/`、`docs/`、`scripts/`、`baselines/` 等移动到 `legacy/`。
- `legacy/` 不在 workspace members 中，不参与构建。
- 旧实现的可运行主线保留在 `master` 分支。
- v2 不允许把 `legacy/` 文件直接复制进新 crate；算法必须重写，旧测试只作行为参考。

## 后果

- 新仓库结构干净，`cargo test --workspace` 只跑 v2。
- 需要对照旧行为时，直接读 `legacy/` 或在 `master` 上运行 v1。
- 合并回 `master` 前需要删除 `legacy/` 或明确保留为只读目录。
- **2026-12-10**：对照完成，`legacy/` 已删除；`scripts/check-arch.sh` 会拒绝把
  `legacy/` 再放回仓库。
