# ADR-0013：审阅状态用标签 + review_note 记录

- 状态：接受
- 日期：2026-12-06

## 背景

审阅需要“通过/打回/修改”和可选备注记录。v1 的硬约束要求状态用标签表达，不能原地覆盖素材。

## 决策

- 审阅动作写 `asset_label(review=approved|rejected|rework)`；旧 review 标签写 `removed_at`。
- `review_note` 表记录 action、原因、时间，保留完整历史。
- 修改（API 动作仍为 `rework`）可附带详细生成参数（JSON 对象），随同一条 `review_note` 保存并返回；
  参数只做白名单数值范围/大小校验，不覆盖原素材或原生成作业。
- `asset.review_state` 同步更新，但只作为列表缓存；状态事实源是标签。
- 通过、打回和修改都不要求填写原因。
- 同一状态重复审阅返回 409。
- 前端提供通过/打回/修改按钮；打回直接生效，修改弹窗可填写修改要求和详细参数。
- 配置 `review/auto_check.enabled` 默认关闭，属于用户策略，Agent 镜像不能修改。
  启用后，新进入待审的图片交给视觉模型检查一次，视频按 0.2 秒间隔抽帧检查；
  每个素材使用隐藏的 `review_checker` 会话，检查状态写入系统标签
  `ai_review=checking|passed|needs_attention|failed|cancelled`，并附带
  `ai_review_note` 摘要。检查只给建议，不自动改变人工审阅状态。

## 后果

- 审阅历史可追溯，素材行不被覆盖。
- 后续“已打回素材二次确认彻底删除”可以基于 review 标签和 note 实现。
- 列表查询可以先用缓存列，后续切到标签过滤。
