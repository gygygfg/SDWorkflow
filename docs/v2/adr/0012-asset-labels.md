# ADR-0012：素材状态统一用标签表达

- 状态：接受
- 日期：2026-12-06

## 背景

v1 的硬约束是“素材只增不改；审核、分类、回收站、缺失、已替代、当前版本、重画状态都用
asset_label 表达”。v2 的 `asset` 表里仍保留了 `review_state/quality/media_state` 列，
如果不明确规则，后续会重新出现“原地改状态”的分叉。

## 决策

- `asset_label` 是素材可变状态的唯一事实源：只增、不物理删，移除写 `removed_at`。
- 新增标签接口；同一素材同一 `key=value` 生效时重复添加返回 `409`。
- `asset.review_state/quality/media_state` 当前只作为列表读取缓存/初始值，不作为新状态的
  写入入口；审阅、返工、缺失、替代等动作后续一律写标签。
- 标签 key 由业务域约定：
  - `review=pending|approved|rejected|rework`
  - `quality=pass|warn|fail`
  - `media=missing`
  - `superseded=true`
  - `category=<分类>`

## 后果

- 状态变更可追溯（谁在什么时候加了/移除了什么标签）。
- 时间轴/素材库可以按标签过滤“当前版本”“未上场”“只在别的分支用过”。
- `asset` 列和标签可能短暂不一致；读路径迁移到标签后，列只作为缓存。
