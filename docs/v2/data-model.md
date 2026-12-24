# v2 数据模型

## 原则

- v2 **不兼容 v1 数据库/工程数据**。新库从零创建，旧数据留在 v1。
- SQLite，开启 `foreign_keys=ON`、WAL（文件库）、`synchronous=NORMAL`、5s busy timeout。
- 表使用 `STRICT`；主键统一 `TEXT`（UUIDv7）；时间统一 epoch ms。
- 迁移按 `PRAGMA user_version` 顺序执行，文件在 `crates/sdw-store/migrations/`。
- 关系型字段用外键和约束表达；JSON 只用于文档型字段（作业输入/输出、时间轴文档等）。
- 软删除只用于需要恢复的聚合，不搞全表 `deleted_at`。

## 当前 schema（0001_core … 0024_project_creative）

### `project`

```sql
id, name, status(active|archived), root_path,
creative_json, revision, created_at, updated_at
```

- `creative_json` 存工程创作脚手架（题材、画风、人物、场景、镜头、声音、限制等），
  默认 `{}`；读写在领域层校验并规范化，限制 64KB，旧数据兼容。
- `revision` 每次改名/归档/恢复/更新创作设定递增，后续用于乐观并发。
- 工程名 1–200 字符，不能包含控制字符。
- 删除工程是用户显式操作，级联删除分支/素材/作业。

### `branch`

```sql
id, project_id → project, name, is_current,
parent_branch_id → branch NULL, color,
revision, created_at, updated_at
UNIQUE(project_id, name)
UNIQUE(project_id) WHERE is_current = 1   -- 部分索引 idx_branch_current
```

- 工程创建时自动建 `main`（`is_current=1`）；工程删除级联删除分支。
- `parent_branch_id` 只表达“从哪条分支复制而来”，删除父分支时置 NULL。
- `color` 可选 `#RRGGBB`；`revision` 是分支行版本，时间轴 revision 单独计。
- 同一工程最多一个 current，由部分唯一索引兜底；切换在事务里完成。
- 素材仍是工程级，**不加** `asset.branch_id`。

### `asset`

```sql
id, project_id → project, slot_id,
kind(image|video|audio|text|other),
hash, rel_path, size_bytes,
media_state(ready|missing),
review_state(pending|approved|rejected|rework),
quality(unchecked|pass|warn|fail),
created_at, updated_at
```

素材规则继续沿用 v1 的硬约束：

- 生成/导入即入库，体检不合格也入库，用标签表达状态。
- 重新生成是新增 asset 行 + 同一 `slot_id`，旧行保留并标 `superseded`（后续 migration 加字段/关系）。
- 时间轴通过 `slot_id` 解析当前版本，不原地覆盖。
- 只有用户显式确认才彻底删除素材行和文件。
- 二进制按内容寻址存到 `$SDW_HOME/projects/<project_id>/assets/<sha256>.<ext>`；
  同工程同哈希只保留一条 asset 行。文件名只用于扩展名清洗，真实类型由魔数识别。
- 缩略图按 `(sha256,width)` 缓存到 `$SDW_HOME/thumbs/`，只缩不放，不改变原素材。

### `character_card`（0016，0023 改全局/工程作用域）

```sql
id, scope(global|project), project_id → project NULL,
name, appearance, wardrobe, consistency, negative,
ref_asset_ids(JSON array), created_at, updated_at
CHECK (
  (scope = 'global' AND project_id IS NULL)
  OR (scope = 'project' AND project_id IS NOT NULL)
)
UNIQUE(scope, IFNULL(project_id, ''), name)  -- character_card_project_name
```

- 内置角色卡来自 `config/library/characters.json`，只读，不落库；自定义全局/工程角色卡存本表。
- 全局卡 `project_id IS NULL`，工程卡必须绑定工程；同一作用域内名称唯一。
- 工程角色列表自动合并全局内置 + 全局自定义 + 本工程自定义；全局卡不复制到工程。
  编辑内置/全局卡后另存，会新增一条目标作用域的自定义行。
- 角色卡是「同一个人」描述；参考素材只存 asset id，不复制文件。
- `ref_asset_ids` 必须是同工程图片素材，最多 8 个、不能重复（应用层校验）。
- 删除是用户操作；Agent 不提供删除入口。

### `workflow` / `workflow_run`（0010，0011，0023）

```sql
workflow(
  id, scope(global|project), project_id → project NULL,
  name, doc_json, revision, created_at, updated_at,
  CHECK (
    (scope = 'global' AND project_id IS NULL)
    OR (scope = 'project' AND project_id IS NOT NULL)
  )
)
workflow_run(
  id, workflow_id → workflow, project_id → project,
  state, doc_json, input_json, output_json, error,
  cancel_requested, created_at, started_at, finished_at
)
```

- 内置工作流来自 `config/library/workflows.json`，只读，不落库；自定义全局/工程工作流存
  `workflow` 表。0023 重建表以允许 `project_id IS NULL`，历史工程工作流回填为 `scope='project'`。
- 工程工作流列表自动合并全局内置 + 全局自定义 + 本工程自定义；编辑内置/跨作用域另存会
  新增目标作用域的自定义工作流行。
- `doc_json` 保存完整 DAG；节点可带 `label`、`when`、`options`、`matrix`、`loop`、
  `discussion`、`depends_on` 与 `position: {x, y}`（整数画布坐标），用于执行、
  前端/原生端参数明细展示和拖拽布局持久化。
- `workflow_run` 保存提交时的定义快照，后续编辑不影响历史运行；`cancel_requested` 在节点边界
  检查。删除工作流会级联删除其运行记录。

### `resource_card`（0023）

```sql
id, kind(style|effect), scope(global|project), project_id → project NULL,
doc_json, created_at, updated_at,
CHECK (
  (scope = 'global' AND project_id IS NULL)
  OR (scope = 'project' AND project_id IS NOT NULL)
)
```

- 风格卡与特效模板共用此表，以 `kind` 区分；`doc_json` 保存完整卡片文档。
- 内置风格卡来自 `config/styles.yaml`，内置特效模板来自 `config/library/effects.json`，
  均只读、不落库；自定义全局卡 `project_id IS NULL`，工程卡绑定工程，工程删除时级联删除。
- 工程列表自动合并全局内置 + 全局自定义 + 本工程自定义，无需把全局项复制到工程；
  编辑内置项或选择保存到另一作用域时，新增一条该作用域的自定义行。
- 索引 `idx_resource_card_scope` 按 `(kind, scope, IFNULL(project_id,''), created_at, id)` 查询。

### `asset_label`

```sql
id INTEGER PK AUTOINCREMENT,
asset_id → asset,
key, value, source, created_at, removed_at
```

- 标签只增不改；移除写 `removed_at`。
- 部分索引 `idx_asset_label_active` 加速“生效标签”查询。

### `job`

```sql
id, project_id → project,
kind(text|image|video|audio|other),
state(queued|running|succeeded|failed|cancelled),
input_json, output_json, error,
attempt, created_at, updated_at, started_at, finished_at
```

状态机：

```text
queued → running → succeeded
                 → failed
                 → cancelled
queued → cancelled
```

- 终态不可再迁移。
- 失败必须有非空原因。
- 作业事件写入 `event_log` 并通过 SSE 推给前端（当前先走内存总线，DB 事件日志已建表）。

### `event_log`

```sql
seq INTEGER PK AUTOINCREMENT,
topic, project_id, data_json, created_at
```

- 为后续断线重放/outbox 预留；当前 SSE 的 seq 由内存总线分配。

### `config_item` / `config_version`（0002）

```sql
config_item:
  row_id TEXT PK,
  kind, name,
  scope(global|project),
  project_id → project NULL,
  value_json, revision,
  created_at, updated_at
UNIQUE(kind, name, scope, IFNULL(project_id,''))
```

- 全局配置 `project_id IS NULL`，工程配置必须有 `project_id`。
- 每次写入 revision 递增，并在 `config_version` 追加一条历史。
- 删除只删当前覆盖项，历史保留。
- 工程删除会级联删除该工程的配置覆盖。

### `timeline`（0003，0017 改为按分支）

```sql
project_id  → project,
branch_id   → branch,
doc_json    TEXT NOT NULL,
revision    INTEGER NOT NULL,
created_at, updated_at,
PRIMARY KEY (project_id, branch_id)
```

- 一个分支一条时间轴，文档整体存 JSON；`idx_timeline_branch` 支持按分支查。
- `revision` 按分支独立，用于乐观并发；保存时 `expected_revision` 必须匹配该分支当前值。
- 工程删除级联删除时间轴；删除分支级联删除该分支时间轴（当前没有分支删除接口）。
- 迁移 0017 把旧的一工程一条时间轴归到各工程 `main` 分支。

### `review_note`（0004）

```sql
id INTEGER PK AUTOINCREMENT,
asset_id → asset,
action(approve|reject|rework),
note, parameters_json, created_at
```

- 审阅状态事实源仍是 `asset_label(review=...)`；这里只记录动作和原因。
- `parameters_json` 只在修改（`rework`）时保存详细的生成参数对象；旧记录为 NULL。
- 工程/素材删除级联删除审阅记录。

### `project_pack`（0005）

```sql
id TEXT PK,
project_id → project,
rel_path, size_bytes, sha256, created_at
```

- 记录 `.sdwpack` 产物；不改变工程状态。
- 文件落在 `$SDW_HOME/packs/<project_id>/<pack_id>.zip`。
- 工程删除级联删除打包记录（磁盘文件由清理任务处理）。

### `project_export`（0006，0017 加分支）

```sql
id TEXT PK,
project_id → project,
branch_id → branch NULL,
rel_path, size_bytes, sha256, created_at
```

- 记录时间轴导出产物；`branch_id` 记录导出所用分支，旧记录可空。
- 不改变工程状态。
- MP4 导出的 `rel_path` 为 `exports/<project_id>/<export_id>.mp4`；剪映草稿包为
  `exports/jianying/<project_id>/<export_id>.zip`，对应
  `$SDW_HOME/exports/jianying/<project_id>/<export_id>.zip`。
- 剪映导出的草稿目录同时落在 `$SDW_HOME/exports/jianying/<project_id>/<export_id>/<draft_name>/`
  （`draft_content.json`、`draft_meta_info.json`、`README.txt`、`media/*`）；表本身不存格式列，
  下载接口按 `rel_path` 后缀区分 `.mp4` / `.zip` 和 MIME。
- 桌面端会把这个展开目录复制到本机剪映草稿库，重写媒体绝对路径与 `root_meta_info.json`，
  再拉起剪映；导出接口同时返回 `file_path` / `draft_dir` 供定位。
- 工程删除级联删除导出记录。

### `agent_session` / `agent_message`（0007）

```sql
agent_session(
  id TEXT PK, project_id → project NULL,
  title, identity DEFAULT 'assistant', created_at, updated_at
)
agent_message(
  id TEXT PK, session_id → agent_session,
  role(system|user|assistant|tool), content,
  tool_calls_json, tool_call_id NULL, created_at
)
```

- 会话可以绑定工程；`project_id` 为空表示全局会话。
- `identity` 保留给旧库兼容（0020 迁移）；0022 迁移把旧会话统一重置为 `assistant`，
  当前版本固定只使用通用助手身份。
- 消息只追加；`tool_calls_json` 保存模型的工具请求，`tool_call_id` 关联工具结果。
- 工程删除级联删除其会话和消息。
- 会话标题默认由第一条用户消息生成，之后可由用户重命名。

### 花费确认（进程内，不落库）

- 挂起中的 `CostAsk` 只存在于 `CostHub` 内存队列；重启即失效，重新发起调用即可。
- 金额由 `config/pricing.yaml` + 程序估价产生，不写入 `agent_message`。
- 用户决策通过 `/api/v1/cost/:id/decision` 完成；没有 `confirm` 字段进入 Agent 工具面。
- 后续需要审计时再单独加 `cost_request` / `cost_decision` 表，当前不伪造历史。

### `cost_usage`（0008）

```sql
id TEXT PK,
project_id → project NULL,
subject, kind, provider, model,
total REAL, currency, created_at
```

- 记录已放行的云端调用程序估价，用于月度预算；金额不来自模型。
- `project_id` 在工程删除后置 NULL，历史花费保留。
- `month_total` 按 UTC 自然月和币种汇总；预算上限来自 `config/budget.yaml`。
- 当前记录的是估价（偏保守），不是供应商账单；实际用量对账后续单独做。

## 迁移

- `crates/sdw-store/src/db.rs` 内嵌 migration 列表，按顺序执行。
- 新增表/索引时新建 `000N_*.sql`，不要改已发布的 migration。
- 每个 migration 至少配一个内存库测试。
- 破坏性变更必须同时提供备份/回滚说明。
- 0021 清理旧版遗留的本地占位文本模型覆盖；0022 将旧 Agent 会话身份统一为 `assistant`；
  0023 落地全局/工程资源作用域并新增 `resource_card`。

## 后续表（按里程碑加入）

| 域 | 表 |
|---|---|
| 时间轴 | `branch` 已落地；`track`/`clip`/`transition`/`marker` 按需拆表 |
| 审阅 | `review`, `review_note`, `rework_order` |
| 工作流 | `workflow` / `workflow_run` 已落地（0010/0011/0023）；`workflow_version`/`workflow_step` 按需 |
| 素材源 | `source_site`, `source_query`, `source_result`, `source_import` |
| 平台 | `platform_account`, `publish_record`, `platform_work`, `platform_sync_run`（已落地，0018） |
| Agent | `agent_run`, `agent_tool_call`, `agent_subtask` |
| 配置 | `config_item`, `config_version`, `provider_secret` |
| 设备 | `device`, `pair_invite`, `token` |
| 媒体 | `media_probe`, `thumb_cache`, `asr_run`, `analysis_run` |
| 3D | `blockout_scene`, `blockout_object` |
| 审计 | `audit_log` |

## 数据兼容

- v2 不读取 v1 的 `sdw.db`。
- v1 工程只保留在 `master` 分支/旧安装包里。
- 若未来需要导入旧工程，单独做一次性导入器，不把旧 schema 混进 v2 的主路径。
