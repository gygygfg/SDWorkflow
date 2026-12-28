# v2 API 契约

## 基础

- 业务 API 前缀：`/api/v1`
- 探活：`GET /health`、`GET /api/v1/health`（本机/局域网引导期免鉴权；公网入口需 token）
- 设备启动协议：`GET /api/v1/lan/info`、`GET /api/v1/lan/ca.pem` 免鉴权（公网入口需 token）；
  设备管理在 `/api/v1/devices/*`，P2P 状态在 `/api/v1/p2p/status`（见“设备与手机配对”）
- 事件流：`GET /api/v1/events`
- JSON 字段统一 `snake_case`
- 时间：Unix epoch 毫秒；前端展示时再转本地时间
- ID：UUIDv7 字符串

## 成功响应

单资源：

```json
{
  "data": { "id": "...", "name": "..." },
  "meta": { "request_id": "req_..." }
}
```

列表：

```json
{
  "data": [ ... ],
  "meta": {
    "next_cursor": "...",
    "total": 123,
    "request_id": "req_..."
  }
}
```

- `meta` 字段按需出现；`next_cursor` 为空表示最后一页。
- `DELETE` 成功返回 `204 No Content`。
- 创建成功返回 `201 Created`。

## 错误响应

```json
{
  "error": {
    "code": "validation_error",
    "message": "工程名不能为空",
    "details": { "field": "name" },
    "request_id": "req_..."
  }
}
```

错误码：

| code | HTTP | 场景 |
|---|---|---|
| `validation_error` | 422 | 参数/请求体/查询参数不合法 |
| `payload_too_large` | 413 | 请求体超过大小限制 |
| `not_found` | 404 | 资源不存在或路由不存在 |
| `conflict` | 409 | 状态冲突、重复、非法迁移 |
| `revision_conflict` | 409 | 并发写版本冲突（后续时间轴/配置） |
| `unauthorized` | 401 | 缺少/无效 token |
| `forbidden` | 403 | 已认证但无权限 |
| `rate_limited` | 429 | 限流 |
| `upstream_error` | 502 | 上游模型/平台失败 |
| `unavailable` | 503 | 本地运行时不可用 |
| `cancelled` | 499 | 客户端取消/作业取消 |
| `internal` | 500 | 内部错误（不暴露 SQL/路径） |

所有响应带 `X-Request-Id`；错误体里的 `request_id` 与响应头一致。客户端可以自带
`X-Request-Id`，服务端会原样回显并写日志。

## 鉴权

- 未设置 `SDW_TOKEN`：本地默认放行（首次启动方便）。
- 设置后：业务接口需要 `Authorization: Bearer <token>` 或 Cookie `sdw_token=<token>`。
- 除全局 `SDW_TOKEN` 外，还会校验手机配对得到的**设备 token**（`sdwdev_...`）：
  只比对 `device.token_hash`（SHA-256），设备已撤销立即 401，成功时刷新
  `last_seen_at`（最多每 60 秒写一次库）。设备 token 明文只在配对时返回一次。
- **本机回环**（127.0.0.1）打开 `/ui/` 时会自动下发 `sdw_token` Cookie（HttpOnly、
  SameSite=Strict），所以桌面壳和本机浏览器直接可用；远程/LAN 连接不会自动下发，
  手机等设备仍必须自己带 token。
- 探活接口、`/api/v1/lan/*`、`POST /api/v1/devices/pair` 免鉴权；其余设备管理接口
  （生成配对码/列表/撤销）需要鉴权。
- **公网边界**（frp/P2P 共用的 `127.0.0.1:18466` 入口）不按回环来源放行：
  `POST /api/v1/devices/pair` 由配对码校验，`GET /api/v1/relay/echo` 由本机
  request proof 校验；health、OpenAPI、UI 与其余业务接口全部要求有效的管理或
  设备 token。
- 浏览器 SSE 无法设置 Authorization 头，生产应使用 Cookie。

## 分页

- `limit`：默认 50，最大 200。
- `cursor`：上一页返回的 `next_cursor`，不透明字符串。
- 当前实现按有序 ID 升序；时间轴/素材后续可换成 `(updated_at,id)`。

## 当前端点（M1）

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/health` | 进程探针，旧路径 |
| GET | `/api/v1/health` | 契约化探针 |
| GET | `/api/v1/openapi.json` | OpenAPI 文档（本机/局域网免鉴权，公网入口需 token） |
| GET | `/api/v1/projects` | 工程列表（`limit/cursor`） |
| POST | `/api/v1/projects` | 创建工程 `{name, root_path, creative?}` |
| GET | `/api/v1/projects/:id` | 工程详情 |
| PATCH | `/api/v1/projects/:id` | 改名/归档/更新创作设定 `{name?, status?, creative?}` |
| DELETE | `/api/v1/projects/:id` | 删除工程（用户显式操作） |
| GET | `/api/v1/projects/:id/branches` | 分支列表（含 `is_current`） |
| POST | `/api/v1/projects/:id/branches` | 新建分支 `{name, parent_branch_id?, color?, copy_timeline?}` |
| POST | `/api/v1/projects/:id/current-branch` | 切换当前分支 `{branch_id}` |
| GET | `/api/v1/projects/:id/assets` | 工程素材列表 |
| POST | `/api/v1/projects/:id/assets?filename=...` | 上传素材原始字节（`application/octet-stream`，最大 64MB） |
| GET | `/api/v1/assets/:id` | 素材详情 |
| GET | `/api/v1/assets/:id/versions` | 同槽素材版本（按创建时间升序，V1 最早） |
| GET | `/api/v1/assets/:id/file` | 素材原始文件（图片/视频预览） |
| GET | `/api/v1/assets/:id/thumb?w=320` | 缩略图（JPEG，只缩不放，缓存 24h） |
| GET | `/api/v1/assets/:id/labels` | 生效标签列表 |
| POST | `/api/v1/assets/:id/review` | 审阅 `{action: approve|reject|rework, note?}` |
| GET | `/api/v1/assets/:id/reviews` | 审阅记录列表 |
| POST | `/api/v1/assets/:id/shots` | 视频镜头切分与本地运动取证（ffmpeg，无费用） |
| POST | `/api/v1/projects/:id/adobe/open?filename=` | 打开 Adobe 工程（PSD/FLA/PRPROJ，`application/octet-stream`） |
| POST | `/api/v1/projects/:id/adobe/psd` | 图层(JSON+base64 PNG) → 分层 PSD 素材 |
| POST | `/api/v1/projects/:id/adobe/fla` | 当前分支 → Animate `.fla` 素材 |
| POST | `/api/v1/projects/:id/adobe/premiere` | 当前分支 → Premiere 交换包（XML+EDL+媒体 zip） |
| GET | `/api/v1/adobe/assets/:id/document` | 重新解析已入库的 Adobe 工程 |
| GET | `/api/v1/adobe/assets/:id/psd/layer?index=` | PSD 单层 PNG |
| GET | `/api/v1/adobe/assets/:id/psd/preview?w=` | PSD 合成预览 PNG |
| POST | `/api/v1/adobe/assets/:id/import` | PR/FLA → 新分支 `{sequence_index?, branch_name?}` |
| GET | `/api/v1/adobe/assets/:id/download?filename=` | 带原文件名的下载 |
| GET | `/api/v1/models` | 本地模型清单与安装/校验状态（只读，不下载） |
| GET | `/api/v1/sources` | 素材来源目录（未实测/实测排名） |
| GET | `/api/v1/sources/:id` | 单个素材源详情 |
| POST | `/api/v1/sources/search` | 素材源搜索 `{q, kind?, site?, limit?}` |
| POST | `/api/v1/sources/import` | 下载并导入素材 `{project_id, hit}` |
| GET | `/api/v1/platforms` | 平台目录（登录状态 + 未验收标记） |
| GET | `/api/v1/platforms/:id` | 单个平台详情 |
| POST | `/api/v1/platforms/:id/login` | 打开有头浏览器人工登录，返回 `session_id` |
| GET | `/api/v1/platforms/:id/login/:session_id` | 轮询登录状态 |
| DELETE | `/api/v1/platforms/:id/session` | 关闭登录窗口并标记未登录 |
| POST | `/api/v1/platforms/:id/publish` | 发布入队 `{asset_id, title, desc?, tags?, cover_asset_id?}` |
| GET | `/api/v1/platforms/:id/publishes` | 发布记录 |
| POST | `/api/v1/platforms/:id/sync` | 抓取作品列表与指标 |
| GET | `/api/v1/platforms/:id/works` | 作品 + 指标（未同步返回空 + null） |
| GET | `/api/v1/projects/:id/blockout` | 读取白模场景（没有时返回模板） |
| PUT | `/api/v1/projects/:id/blockout` | 保存白模 `{scene, expected_revision}` |
| POST | `/api/v1/projects/:id/blockout/frames` | 上传白模帧，后端按帧参数自动写标签 |
| POST | `/api/v1/projects/:id/blockout/video` | 运镜帧序列 → MP4 素材 |
| GET | `/api/v1/config/:kind` | 配置列表（`scope`/`project_id`） |
| GET | `/api/v1/config/:kind/:name` | 单条配置 |
| PUT | `/api/v1/config/:kind/:name` | 写入/更新 `{value}` |
| DELETE | `/api/v1/config/:kind/:name` | 删除覆盖 |
| GET | `/api/v1/config/:kind/:name/versions` | 版本历史 |
| GET | `/api/v1/config/:kind/:name/resolve` | 按默认→全局→工程解析（对象深合并） |
| GET | `/api/v1/projects/:id/timeline?branch_id=` | 读取时间轴（默认当前分支；未保存返回空文档 revision 0） |
| PUT | `/api/v1/projects/:id/timeline?branch_id=` | 保存 `{doc, expected_revision}`，冲突返回 409 |
| POST | `/api/v1/projects/:id/packs` | 打包工程（manifest + 素材） |
| GET | `/api/v1/projects/:id/packs` | 打包记录 |
| GET | `/api/v1/packs/:id` | 打包记录 |
| GET | `/api/v1/packs/:id/file` | 下载 `.sdwpack` |
| POST | `/api/v1/projects/:id/exports?branch_id=` | 导出时间轴 MP4（默认当前分支） |
| POST | `/api/v1/projects/:id/exports/jianying?branch_id=` | 一键导出剪映草稿包 ZIP（不依赖 ffmpeg） |
| POST | `/api/v1/exports/batch` | 批次导出多个工程（1–20 个） |
| GET | `/api/v1/projects/:id/export-check?branch_id=` | 导出前检查（只读，不给导出记录；默认当前分支） |
| GET | `/api/v1/styles` | 风格卡库（`scope=global\|project&project_id=...`） |
| POST | `/api/v1/styles` | 新建全局/工程风格卡 `{scope, project_id?, card}` |
| GET | `/api/v1/styles/:id` | 单张风格卡 |
| PUT/DELETE | `/api/v1/styles/:id` | 更新/删除自定义风格卡（内置只读） |
| POST | `/api/v1/styles/:id/copy` | 复制全局/内置风格卡到工程 `{project_id, name?}` |
| GET | `/api/v1/effects` | 特效模板库（`scope=global\|project&project_id=...`） |
| POST | `/api/v1/effects` | 新建全局/工程特效模板 |
| PUT/DELETE | `/api/v1/effects/:id` | 更新/删除自定义特效模板（内置只读） |
| POST | `/api/v1/effects/:id/copy` | 复制全局/内置特效模板到工程 |
| GET | `/api/v1/projects/:id/characters` | 角色卡列表 |
| POST | `/api/v1/projects/:id/characters` | 新建角色卡 `{name, appearance?, wardrobe?, consistency?, negative?, ref_asset_ids?}` |
| GET | `/api/v1/characters` | 角色卡库（`scope=global\|project&project_id=...`） |
| POST | `/api/v1/characters` | 新建全局/工程角色卡 `{scope, project_id?, card}` |
| POST | `/api/v1/characters/:id/copy` | 复制全局/内置角色卡到工程 |
| GET | `/api/v1/characters/:id/thumbnail` | 内置角色卡真实缩略图（JPEG/PNG/WebP） |
| PUT | `/api/v1/characters/:id` | 全量更新角色卡 |
| DELETE | `/api/v1/characters/:id` | 删除角色卡（用户操作） |
| GET | `/api/v1/projects/:id/exports` | 导出记录 |
| GET | `/api/v1/exports/:id/file` | 下载 `.mp4` / `.zip`（按记录格式返回 MIME 与文件名） |
| POST | `/api/v1/prompts/compile` | 编译提示词 `{provider, language, subject, ...}` |
| POST | `/api/v1/prompts/refine` | AI 循环细化提示词 `{request, rounds?}`（默认 2 轮，最多 3 轮） |
| GET | `/api/v1/jobs` | 作业列表（`project_id/limit/cursor`） |
| POST | `/api/v1/jobs` | 创建作业 `{project_id, kind, input}` |
| GET | `/api/v1/jobs/:id` | 作业详情 |
| POST | `/api/v1/jobs/:id/claim` | 领取作业 |
| POST | `/api/v1/jobs/:id/complete` | 完成作业 `{output}` |
| POST | `/api/v1/jobs/:id/fail` | 失败 `{error}` |
| POST | `/api/v1/jobs/:id/cancel` | 取消排队中/运行中的作业；终态返回 409 |
| POST | `/api/v1/jobs/batch/cancel` | 批量取消 1–100 个作业，单项失败不中断 |
| GET | `/api/v1/agent/sessions` | 会话列表（`project_id/limit/cursor`） |
| POST | `/api/v1/agent/sessions` | 新建会话 `{project_id?, title?}`（身份固定 `assistant`） |
| GET | `/api/v1/agent/sessions/:id` | 会话 + 最近 200 条消息 |
| PATCH | `/api/v1/agent/sessions/:id` | 修改会话标题 `{title?}` |
| GET | `/api/v1/agent/sessions/:id/messages` | 消息列表（`limit`） |
| POST | `/api/v1/agent/sessions/:id/messages` | 发送消息 `{content}`，执行工具调用 |
| GET | `/api/v1/agent/tools` | Agent 可用工具 schema |
| GET | `/api/v1/agent/tool-approvals/pending` | 当前挂起的工具审批（0 或 1 条） |
| POST | `/api/v1/agent/tool-approvals/:id/decision` | `{decision: approve\|reject}` |
| GET | `/api/v1/cost/pending` | 当前挂起的花费确认（0 或 1 条） |
| GET | `/api/v1/cost/budget` | 本月预算/已用/剩余 |
| GET | `/api/v1/cost/usage` | 用量/对账 `?days=30`（估算 vs 实际 token/秒） |
| GET | `/api/v1/cost/bills` | 导入的供应商账单（cursor 分页） |
| POST | `/api/v1/cost/bills` | 导入一张账单 `{provider, model?, currency, period_start, period_end, total, note?}` |
| GET | `/api/v1/cost/bills/reconcile` | 账单 vs 实际用量 `?days=30&currency=CNY` |
| DELETE | `/api/v1/cost/bills/:id` | 删除账单（只能用户操作） |
| POST | `/api/v1/cost/:id/decision` | 用户决定 `{decision: approve\|use_local\|cancel}` |
| GET | `/api/v1/diagnostics` | 本机诊断快照（计数/路径/检查项） |
| GET | `/api/v1/diagnostics/log-upload` | 日志上传设置（Token 仅返回打码前缀） |
| PUT | `/api/v1/diagnostics/log-upload` | 保存本机日志上传设置 `{url, token?}`（env/安装包只读） |
| DELETE | `/api/v1/diagnostics/log-upload` | 清除本机日志上传设置 |
| POST | `/api/v1/logs/upload` | 上传本机日志尾部 + 诊断快照（请求体 `{note}`） |
| GET | `/api/v1/update/status` | 更新状态（缓存，不联网） |
| POST | `/api/v1/update/check` | 拉更新清单并验签 |
| POST | `/api/v1/update/apply` | 下载、校验并启动安装器（Windows） |
| GET | `/api/v1/events` | SSE 事件流（支持 `since` / `Last-Event-ID` 回放） |
| GET | `/api/v1/sync/snapshot` | 冷启动/重连快照（事件位置 + 计数 + 活动作业） |

## 诊断

```http
GET /api/v1/diagnostics
```

- 只读：版本/schema/运行时长/数据与日志路径/DB 大小/工程素材作业计数/检查项。
- `database`、`data_dir`、`ui`、`log` 是实际检查；`update` 是配置提示。
- 不返回 token、密钥、请求头或日志内容。详见 [diagnostics.md](diagnostics.md)。

## 日志上传

```http
GET    /api/v1/diagnostics/log-upload
PUT    /api/v1/diagnostics/log-upload
DELETE /api/v1/diagnostics/log-upload
POST /api/v1/logs/upload
{ "note": "更新检查失败：…" }
```

- 读取 `$SDW_HOME/logs/sdwd.log` 尾部（含轮转文件，最多约 1.5 MB）+ 诊断快照，
  上传到 `.env` 配置的日志收集服务；响应 `{ok, id, bytes}`。
- 配置优先级：环境变量 / 安装包 `.env`（`SDW_LOG_UPLOAD_URL` / `SDW_LOG_UPLOAD_TOKEN`）
  → 安装包只读 `config/log_upload.json` → `$SDW_HOME/log_upload.json`（「配置 → 诊断」可编辑）。
  只有地址与 Token 同时存在的环境变量/安装包配置才算只读；只给一半时回退到可编辑表单并
  保留已填地址，方便补 Token。环境变量地址为空会显式关闭日志上传；未配置时上传返回 422 并明确提示。
- `GET/PUT/DELETE /api/v1/diagnostics/log-upload` 返回
  `{configured, url, token_set, token_hint, source, editable}`；Token 永不返回明文，
  `source=env|package` 时界面只读，`source=file` 才允许修改/清除。
- `./scripts/build-installers.sh` 会安全解析仓库 `.env`，并由 Windows 打包脚本把
  `SDW_UPDATE_*`、`SDW_P2P_*`、`SDW_LOG_UPLOAD_*` 等运行时配置写入安装包 `.env`；
  `SDW_LOG_UPLOAD_URL` / `SDW_LOG_UPLOAD_TOKEN` 只配一半时会跳过注入并打印警告，避免锁死界面。
- 服务端按次写到本机 `/srv/sdw-logs`；详见 [diagnostics.md](diagnostics.md) 与
  [`scripts/logs/README.md`](../../scripts/logs/README.md)。

## 自动更新

```http
GET  /api/v1/update/status
POST /api/v1/update/check
POST /api/v1/update/apply
```

- 更新源来自 `.env` / 环境变量 `SDW_UPDATE_URL`（未配置则关闭），请求体不接受 URL。
- `check` 拉清单、验 Ed25519 签名（配置 `SDW_UPDATE_PUBKEY` 时）并比较 semver。
- `apply` 重新检查、下载安装包、校验 `size` + `sha256`，Windows 上再跑
  Authenticode（`WinVerifyTrust`）后启动 NSIS `/S`；响应里的 `signature` 为
  `valid` / `unsigned` / `not_checked`。未签名默认拒绝；清单可按签名证书叶子 SHA-256
  （`signer_sha256`）固定指纹，自签证书链不受信任时仍做完整签名、摘要、有效期/EKU 校验。
- 详见 [updates.md](updates.md)。

## 素材上传

```http
POST /api/v1/projects/:id/assets?filename=cat.png
Content-Type: application/octet-stream

<bytes>
```

- 服务端按内容 SHA-256 去重；同工程同哈希返回已有素材。
- 新素材返回 `201 Created`；去重命中返回 `200 OK`；`data` 都是同一条素材。
- 文件名只用于清洗扩展名；真实类型由魔数识别（PNG/JPEG/GIF/WebP/BMP/MP4/WebM/WAV/MP3/OGG/文本）。
- 原文件名写进 `name` 标签（`source=auto`），用于搜索/展示；内容寻址的 `rel_path` 只有哈希。
- 文件落到 `$SDW_HOME/projects/<project_id>/assets/<hash>.<ext>`。
- 请求体上限 64MB；超过返回 `413 payload_too_large`。
- `GET /api/v1/assets/:id/file` 返回原始文件，带 `Content-Type` 和
  `Cache-Control: private, max-age=3600`；路径只在 store 内解析，拒绝 `..`/绝对路径。
- `GET /api/v1/assets/:id/thumb?w=320` 返回 JPEG 缩略图；宽度限制 16–1024，
  只缩不放；缓存键是 `(hash,width)`，写入 `$SDW_HOME/thumbs/`。
- **入库即体检**：不管合格与否都入库，结果写在 `asset.quality` 和标签里：
  - 图片：读头部尺寸；短边 <64 → `fail`（`too_small`）；>1 亿像素 → `warn`（`very_large`）
  - 视频：无视频流/时长为 0/分辨率过小 → `fail`；无音轨 → `warn`（`no_audio`）
  - 音频：无音频流 → `fail`；时长 <100ms → `warn`（`very_short`）
  - 文本/其它：`unchecked`；本机没有 `ffprobe` 也保持 `unchecked`
  - 标签：`quality=pass|warn|fail`（`source=auto`），有原因时再加
    `quality_reason=<code>`；去重命中不会重复打标签

## 模型供应商状态

```http
GET /api/v1/providers/status
```

```json
{
  "providers": [
    {
      "role": "text",
      "enabled": false,
      "provider": "openai_compatible",
      "base_url": "http://127.0.0.1:8080/v1",
      "model": "local-text",
      "local": true,
      "key_env": "SDW_TEXT_KEY",
      "key_present": false,
      "key_hint": null,
      "timeout_secs": 60,
      "workflow_ready": null
    }
  ],
  "local_count": 6,
  "cloud_count": 0
}
```

- 只读；按 `models/<role>` 的全局配置生成（`text/image/video/vision/asr/audio`）
- `key_present` 只看环境变量有没有设置；`key_hint` 永远只给前 4 个字符 + `****`，不返回完整 key
- `local` 由 `base_url` 是否 loopback 判断；`workflow_ready` 只对 ComfyUI 角色有意义

### 云端供应商目录与自动缓存模型列表

```http
GET /api/v1/providers/catalog
POST /api/v1/providers/discover
```

- 目录固定为四家：`bailian`（阿里百炼）、`ark`（火山引擎方舟）、`minimax`、`deepseek`；
  返回官方 `base_url`、对应 key 环境变量、打码状态、已配置角色，以及自动获取并缓存的
  `models`、`models_error`、`models_fetched_at`、`models_from_cache`。
- 打开配置页调用 `GET /api/v1/providers/catalog` 时，服务端自动读取
  `$SDW_HOME/state/provider-models.json`；成功结果缓存 24 小时，失败结果退避 5 分钟。
  缓存缺失或过期且配置了 Key 时，服务端固定使用官方地址并发请求 `/models` 并回写缓存；
  刷新失败时保留旧缓存并返回错误，不伪造在线结果。缓存不保存 Key 或明文 Key 前缀。
- `POST /api/v1/providers/discover` 请求体为 `{"provider":"bailian"}`，用于强制刷新单家供应商，
  服务端只允许四家内置供应商且不接受调用方传 URL。密钥只从环境变量或 `.env` 读取，响应只回显
  `key_present` 与前 4 位打码 `key_hint`。
- 生产调用会持续写入 `$SDW_HOME/state/model-availability.json`：真实调用成功记为可用；遇到明确的
  `ModelNotOpen`、模型不存在或无该模型权限时，短时标记不可用并由路由、Agent 与风格卡选项自动跳过，
  30 分钟后重新尝试。`/models` 成功返回时以在线列表为准，不再混入本地预设冒充账号可用模型。
- 每个模型返回 `model_type`（`text/vision/image/video/asr/audio/embedding/unknown`）、
  `call_method`（如 `chat_completions`、`images_generations`、`images_edits`、
  `ark_video_tasks`、`minimax_video_v2`、`audio_transcriptions`、`audio_speech`）、
  `confidence`、`reason`、`capabilities`、`needs_review`、`source`（`remote`/`preset`），以及
  运行期判活字段 `available`、`availability_checked_at`、`availability_reason`；
  `available=null` 表示尚未真实调用，不代表已开通。
  `embedding` 与 `unknown` 会标 `needs_review`；界面只展示列表，不提供搜索按钮、角色下拉、
  应用按钮或手填服务地址/模型名。
- 未设置 key 或在线拉取失败时如实返回 `error`，并仅列出 `source="preset"` 的内置已知模型，
  不伪造在线结果。

## 本地模型清单

```http
GET /api/v1/models
```

```json
{
  "data": {
    "root": "/home/me/.sdw/models",
    "items": [
      {
        "id": "h3-fl2va-int8",
        "title": "MiniMax H3 FL2VA（pruned INT8）",
        "size_bytes": 20970379616,
        "target": "diffusion_models/minimax_h3_fl2va_pruned_int8_convrot.safetensors",
        "installed": false,
        "verified": false,
        "sha256": ""
      }
    ]
  },
  "meta": { "request_id": "req_..." }
}
```

- 只读：不会触发下载，也不会为了算哈希去读 20GB 文件。
- `installed`：目标文件存在且体积等于清单 `size_bytes`。
- `verified`：已安装且校验通过。清单 `sha256` 为空时只代表体积一致；有 sha256 时，
  只有 `sdwd models install|verify` 记录过一致的实测哈希才为 `true`。
- 下载/安装/完整体检只在 CLI：`sdwd models install|verify|status`（见 README）。
- 模型根目录默认 `$SDW_HOME/models`，可用 `SDW_MODELS_ROOT` 覆盖。

## 素材搜索

```http
GET /api/v1/projects/:id/assets/search?q=cat&kind=image&review_state=approved&quality=fail&media_state=ready&limit=50
```

- 全部参数可选；不带任何条件等价于 `GET /projects/:id/assets`
- `q`：文件名/原文件名子串，大小写不敏感；`%`/`_` 按字面量匹配
- `kind`：`image/video/audio/text/other`
- `review_state`：`pending/approved/rejected/rework`
- `quality`：`pass/warn/fail/unchecked`
- `media_state`：`ready/missing`
- `limit` 1–200（默认 50）、`cursor` 与列表分页一致；未知枚举返回 422
- `trashed=true` 只看回收站；缺省排除回收站里的素材

## 素材回收站

```http
POST /api/v1/assets/:id/trash      # 移入回收站
POST /api/v1/assets/:id/restore    # 恢复
POST /api/v1/assets/:id/purge      # 彻底删除 { "confirm": true }
```

- 删除 = 加 `trash=deleted` 标签（`source=user`），行和文件都保留；列表/搜索/汇总默认排除
- 恢复 = 移除 `trash` 标签；不在回收站恢复返回 409
- 彻底删除必须 `confirm=true`（否则 422），且素材必须在回收站里或审阅已打回（否则 409）；
  删除 asset 行（标签/审阅记录级联）和文件
- 只有用户能触发：Agent 工具里没有删除/恢复/彻底删除入口
- 导出检查会把引用回收站素材的片段标成 `asset_trashed` blocker

## 统一配置

```http
GET /api/v1/config/models?scope=global
PUT /api/v1/config/models/default?scope=project&project_id=<id>
```

```json
{ "value": { "id": "sd3.5-medium" } }
```

- `scope` 默认 `global`；`project` 必须带 `project_id`，且工程必须存在。
- 写入返回完整配置项，`revision` 从 1 开始递增。
- 每次写入都记入 `config_version`，`GET .../versions` 返回历史。
- 删除只删当前覆盖项，历史保留。
- 配置 key 只允许字母、数字、`_`、`-`、`.`；`null` 值拒绝。
- 读取优先级（默认 → 全局 → 工程）由应用层实现，当前先提供存储和 CRUD。

## 工程创作脚手架

工程创建和更新都接受可选的 `creative` 对象，用于在创作前搭好题材、人物、场景、
画风和生成约束：

```json
{
  "creative": {
    "genre": "赛博悬疑",
    "logline": "失忆侦探在雨夜追查自己的过去",
    "premise": "主角失去记忆，只能靠一枚旧怀表寻找线索",
    "theme": "记忆与身份",
    "tone": "冷峻、潮湿、压迫",
    "era": "近未来",
    "world_rules": "城市永远在下雨，霓虹广告会泄露记忆碎片",
    "visual_style_id": "ink-cinema",
    "visual_style": "冷蓝霓虹，湿润反光，电影级浅景深",
    "color_palette": "青蓝、琥珀、暗红",
    "lighting": "侧逆光、霓虹反射、雨雾漫射",
    "camera_language": "低机位跟拍、浅景深",
    "composition": "三分法、框中框",
    "texture": "湿润柏油、金属反光、胶片颗粒",
    "aspect_ratio": "16:9",
    "pacing": "每 6 秒一个钩子",
    "target_duration": "60 秒短剧",
    "language": "中文",
    "structure": "三幕 / 双线",
    "mood_curve": "压抑 → 试探 → 爆发 → 余韵",
    "conflict": "主角与自己的记忆赛跑",
    "character_ids": ["..."],
    "cast": "林昭是失忆侦探；沈雾是唯一相信他的人",
    "scenes": ["雨夜天台｜凌晨｜霓虹积水、警笛", "霓虹地下通道｜夜晚｜旧海报、闪烁灯箱"],
    "props": "旧怀表、破损录音带",
    "costume": "黑色长风衣、银发",
    "sound": "低频 synth、雨声、心跳",
    "dialogue_style": "短句、克制、潜台词多",
    "references": "黑色电影、赛博朋克摄影",
    "constraints": "人物外观全程一致",
    "negative": "卡通化、文字、水印、过曝",
    "notes": "在后续生成中保持雨夜连续性",
    "keywords": ["雨夜", "悬疑", "霓虹", "失忆"]
  }
}
```

- 字段均可省略；服务端会 `trim`、去空、去重，并校验长度、数量、画幅格式和总大小（≤64KB）。
- 工程响应始终带 `creative`，旧数据/旧客户端缺省为 `{}`。
- 图片/视频作业默认引用 `creative`、风格卡和角色卡，可用 `include_project_settings` /
  `include_style_card` / `include_character_cards` 分别传 `false` 关闭；**带 `asset_id` 的图生图/
  图片改写默认不注入工程设定、风格卡和角色卡**（避免工程场景/logline 覆盖用户要改的内容），
  只有显式传 `include_*=true` 才作为补充，并标注“不得覆盖编辑要求”。
- 图片/视频作业（含图生图/图片改写）默认开启豆包式 AI 提示词自动优化（`ai_refine=true`）：
  优化器先根据用户原始要求、会话历史、视觉简报、项目设定与草稿判断**用户意图与侧重点**，
  写入 `intent` / `focus_points`，再按用户最看重的方面把素材描述和最终提示词尽量详细优化成
  自然、具体、可直接生成的高质量描述（在目标模型长度/格式限制内，用户侧重点相关细节优先写足；
  不得编造未见事实或用空泛词凑字数），逐点保留主体/数量/身份/服装/颜色/动作/场景/构图/风格/
  画内文字/限制条件。若缺少会显著改变画面的关键信息且无法从上下文推断，优化器可返回
  `clarification.needed=true` 与 2–5 个可点击选项，通过现有 `ask_user` 挂起队列向用户确认
  （`kind=prompt_refine`，桌面/移动端/Web 共用弹窗），用户选择或取消/超时后按补充后的意图重新
  优化；意图明确时不得多问。并把
  **人物与人脸一致性**作为仅次于用户原始要求的最高优先级：要求优化器直接写出明确的年龄阶段与
  年龄感、脸型、五官/眉眼、肤色、发型/发色、体型、标志性服装与配饰等可见身份锚点（有参考图/
  角色卡/视觉简报时明确图N 负责角色身份或人脸参考），除用户明确要求改变年龄外不得换脸、改变
  人物身份、让人物变老/变年轻或跨年龄阶段漂移；视觉简报/素材描述也要求先判断意图与侧重点，
  再逐人记录年龄阶段、可见依据及与侧重点相关的详细外观（建议约 300–600 字，重点多时约 1200 字）；
  多人/多镜头/组图沿用同一套角色与年龄锚点。
  **带图优化**：作业带底图/参考图（图生图 `asset_id`、`reference_assets`、角色卡参考图、视频首尾帧）
  且配置了 `models/vision` 时（百炼预设默认含 `qwen3-vl-plus` 视觉模型，也可在配置页/供应商发现中指定），
  先调用视觉模型客观描述实际可见内容，生成视觉简报再交给文本模型优化；
  简报只作为可见事实参考，禁止编造简报没有的主体/服装/场景/文字，也不会据此新增用户没要求的元素。
  未配置视觉模型、视觉调用失败/超时/成本确认取消或读图失败时，记录在 `ai_refine.visual_brief`
  （`used=false` + `reason`）并自动降级回纯文本优化；此时文本模型仍看不到底图，禁止猜测或补充
  底图里的具体人物/服装/场景，只把编辑要求改写为可执行指令，未点名的部分保持与底图一致。
  可显式传 `ai_refine=false` 关闭并回到确定性四段拼装，
  `ai_refine_rounds` / `refine_rounds`（1–3）可控制优化轮数（第 1 轮扩写，第 2 轮逐点查漏并润色）。
  没有配置可用的 `models/text` 或调用失败时自动回退到确定性编译结果继续生成。
- 除火山方舟 Seedream 外，默认都关闭供应商的提示词改写（`prompt_extend=false` /
  `disable_prompt_enhanced=true`），避免二次扩写稀释用户要点；只有显式传 `prompt_extend=true`
  才交给供应商改写。火山方舟图片生成/图生图请求显式携带
  `optimize_prompt_options: {"mode":"standard"}`，开启其官方提示词优化。
- 任务执行记录 `execution.prompt.skill.assembly` 区分 `ai_optimized` 与 `four_part`；
  `ai_refine` 记录实际优化模型、轮数、每轮输出和 token 用量，跳过时记录 `skipped=true` 及原因。

## 工程分支

```http
GET  /api/v1/projects/:id/branches
POST /api/v1/projects/:id/branches
POST /api/v1/projects/:id/current-branch
```

```json
[
  {
    "id": "...",
    "project_id": "...",
    "name": "main",
    "is_current": true,
    "parent_branch_id": null,
    "color": null,
    "revision": 1,
    "created_at": 0,
    "updated_at": 0
  }
]
```

- 工程创建时自动建 `main` 分支；旧库升级时为每个工程补一条 `main`。
- 新建分支默认从父分支（不传则当前分支）复制时间轴，但不自动切换 `current`。
- `copy_timeline=false` 时新分支从空时间轴开始（`revision=0`）。
- `color` 可选 `#RRGGBB`；同名分支返回 `409`。
- `current-branch` 在事务里切换，同一工程最多一个 `is_current=1`（数据库部分唯一索引兜底）。
- 分支是工程级：素材仍只属于工程，不按分支复制。
- Agent 通过 `workspace` 的 `action=query` 结构化查询分支与时间轴；没有创建/切换/删除分支的工具。

## 时间轴

```http
GET /api/v1/projects/:id/timeline?branch_id=
PUT /api/v1/projects/:id/timeline?branch_id=
```

```json
{
  "doc": {
    "fps": 30,
    "width": 1920,
    "height": 1080,
    "tracks": [
      {
        "id": "v1",
        "kind": "video",
        "clips": [
          {
            "id": "clip_...",
            "asset_id": "...",
            "start_ms": 0,
            "duration_ms": 3000,
            "label": "shot.png",
            "transition": { "kind": "fade", "duration_ms": 300 }
          }
        ]
      },
      {
        "id": "v2",
        "kind": "video",
        "clips": [
          {
            "id": "clip_pip",
            "asset_id": "...",
            "start_ms": 500,
            "duration_ms": 2000,
            "label": "logo.png",
            "transform": { "x": 0.6, "y": -0.6, "scale": 0.3, "opacity": 0.9 }
          }
        ]
      },
      {
        "id": "a1",
        "kind": "audio",
        "clips": [
          { "id": "clip_a", "asset_id": "...", "start_ms": 0, "duration_ms": 5000 }
        ]
      },
      {
        "id": "t1",
        "kind": "text",
        "clips": [
          { "id": "clip_t", "start_ms": 0, "duration_ms": 2000, "text": "第一行字幕" }
        ]
      }
    ]
  },
  "expected_revision": 0
}
```

- 轨道 `kind`：`video` / `audio` / `text`；文本轨道的 `text` 就是字幕，最长 2000 字。
- 第一条视频轨是主轨，可带 `transition`：`cut` / `fade` / `dissolve`，时长不能超过片段。
- 第二条及以后的视频轨是**叠加轨**（画中画），片段可带 `transform`：
  - `x` / `y`：叠加画面中心相对画布中心的偏移，单位是画布宽/高，-1..=1
  - `scale`：叠加画面宽度占画布宽度的比例，0.05..=1
  - `opacity`：不透明度 0..=1
  - 不填时默认 `x=0, y=0, scale=1, opacity=1`
- 响应带 `branch_id`；不传 `?branch_id=` 时使用当前分支（旧调用方兼容）。
- `revision` 按分支独立；未保存过的分支返回空文档 + `revision: 0`。
- 保存必须带 `expected_revision`；与当前 revision 不一致返回
  `409 revision_conflict`，`details.current_revision` 给出最新值。
- 服务端校验 fps/画布、轨道/片段 ID 唯一、片段不重叠、转场不超过片段时长。
- 时间轴按 `(project_id, branch_id)` 存储；素材仍然工程级共享。

## 任务队列

```http
GET  /api/v1/jobs?limit=100
POST /api/v1/jobs/batch/cancel
```

```json
{
  "job_ids": ["...", "..."],
  "items": [
    { "job_id": "...", "ok": true,  "error": null },
    { "job_id": "...", "ok": false, "error": "作业 ... 已取消" }
  ],
  "ok_count": 1,
  "failed_count": 1
}
```

- `GET /jobs` 不带 `project_id` 时返回跨工程队列（前端「任务」页按工程分组）
- 批量取消 1–100 个不重复作业；空数组/重复/超过 100 → 422
- 单项目失败（不存在、已终态）只记在 `error`，整体返回 200
- 终态作业仍不能覆盖；批量取消和单个取消走同一套状态机

## 风格卡

```http
GET    /api/v1/styles?scope=global|project&project_id=...
POST   /api/v1/styles
GET    /api/v1/styles/:id
PUT    /api/v1/styles/:id
DELETE /api/v1/styles/:id
POST   /api/v1/styles/:id/copy
```

- 风格卡分全局与工程：内置卡来自 `config/styles.yaml`（优先 `SDW_STYLES`，失败回退嵌入版本），
  自带 `builtin=true, readonly=true, scope=global`；自定义全局/工程卡存放在 `resource_card`
- `scope=global` 返回内置 + 自定义全局；`scope=project&project_id=...` 自动返回全局
  （内置 + 自定义）和当前工程自定义卡，工程无需复制即可直接使用全局风格卡
- 内置卡只读；界面编辑内置/跨作用域另存时调用 `POST /styles` 创建自定义全局/工程卡。
  `POST /styles/:id/copy` 仅保留为旧客户端兼容接口，界面不再提供“复制到工程”按钮
- 20 张卡按 9 个视觉家族归类：`film` / `chinese` / `anime` / `sci_fi` / `painting` / `craft_3d` / `retro_print` / `graphic` / `experimental`；旧数据里的 `mg` / `drama` 会兼容映射
- 每张卡有：`name/en/family/tags/summary/use_for/aspect`、`palette`（bg/ink/accent/extra/grade）、
  `texture`、`text_policy`、`image_prompt`/`video_prompt`、`negative`、`checks`、`source`
- 每张卡还保存 `image_model_order` / `video_model_order`（`provider:model` 数组）：
  生图与生视频分别按数组顺序路由，当前模型失败时继续尝试下一项；空值补对应家族默认次序
- 随包带 20 张 Seedream 真实首帧（`config/library/style-frames/`）；更大的参考帧/样片包按需下载
- 不支持的 id 返回 404

## 风格参考包（参考帧/样片）

```http
GET  /api/v1/style-assets
POST /api/v1/style-assets/:id/install
GET  /api/v1/styles/:id/frame
```

- 大体积参考帧/样片包不随安装包分发；`config/styles.yaml` 的 `assets.packs` 只放
  `url/mirror/sha256/bytes/format/install_dir`
- `GET /style-assets`：是否启用、安装根目录、每个包的安装状态和图片数量
- `POST /style-assets/:id/install`：下载 → 校验大小/SHA-256 → 安全解压（拒绝绝对路径/`..`）
  → `$SDW_HOME/style-assets/<install_dir>`；失败不覆盖已有目录
- `sdwd style-assets generate [style-id ...] [--model <id>] [--size WxH] [--force]`：
  经火山方舟 Seedream 真实生图，原子写入
  `$SDW_HOME/style-assets/generated/<style-id>/frame-01.{jpg,png,webp}`；密钥只读
  `ARK_API_KEY` / `DOUBAO_API_KEY`，不回显
- `GET /styles/:id/frame`：优先返回用户生成的 Seedream 图，其次返回已安装参考包里的首帧，
  最后回退随包内置真实首帧；都没有返回 404
- `GET /styles`、`/styles/:id` 的卡片带 `has_frame`
- 下载地址为空明确报错，不假装已安装；上游许可见包内 `note`

## 特效模板

```http
GET    /api/v1/effects?scope=global|project&project_id=...
POST   /api/v1/effects
GET    /api/v1/effects/:id
PUT    /api/v1/effects/:id
DELETE /api/v1/effects/:id
POST   /api/v1/effects/:id/copy
```

- 全局/工程两级：内置模板来自 `config/library/effects.json`，返回
  `builtin=true, readonly=true, scope=global`；自定义全局/工程模板存 `resource_card`（`kind=effect`）。
- `scope=global` 返回内置 + 自定义全局；`scope=project&project_id=...` 自动返回全局
  （内置 + 自定义）和当前工程模板；内置可编辑后另存为全局/工程自定义模板。
- `POST /effects/:id/copy` 仅保留为旧客户端兼容接口，界面不再提供“复制到工程”按钮。
- 字段：`name/category/summary/prompt/negative/tags/params`；`params` 必须是 JSON 对象，
  提示词上限 8000 字、负面词上限 2000 字，名称/id 上限 80 字。

## 内置 ComfyUI 工作流

```http
GET /api/v1/comfy/workflows
GET /api/v1/comfy/workflows/:id
```

- 从重构前的 `config/workflows/*.json` 迁入，安装包/二进制都内置一份；运行时可用
  `SDW_COMFY_WORKFLOWS` 指向覆盖目录
- 列表返回 `id/size_bytes/source`（`file` 或 `embedded`）
- 配置 `models/video|image` 时用 `workflow_ref: "<id>"` 代替内联 `workflow`；
  兼容 v1 的 `{{prompt}}/{{seed}}/{{steps}}` 占位与 `_defaults`

## 角色卡

```http
GET    /api/v1/projects/:id/characters
POST   /api/v1/projects/:id/characters
GET    /api/v1/characters?scope=global|project&project_id=...
POST   /api/v1/characters
POST   /api/v1/characters/:id/copy
GET    /api/v1/characters/:id/thumbnail
PUT    /api/v1/characters/:id
DELETE /api/v1/characters/:id
```

```json
{
  "name": "林昭",
  "appearance": "28 岁女性，黑色风衣",
  "wardrobe": "湿发贴脸",
  "consistency": "左眉有疤",
  "negative": "不要笑",
  "ref_asset_ids": ["..."]
}
```

- 全局/工程两级：内置角色卡来自 `config/library/characters.json`，全局自定义卡不带工程绑定；
  工程卡绑定 `project_id`。同一作用域内 `name` 唯一（重名 409）；名字 1–40 字，外貌/一致性各 ≤2000 字，
  服装/负面各 ≤1000 字
- 工程角色列表自动包含全局内置与自定义角色；内置卡只读，界面编辑后选择保存到全局/项目即创建自定义副本。
  `POST /api/v1/characters/:id/copy` 仅保留为旧客户端兼容接口
- 3 张内置角色卡带 Seedream 真实缩略图，响应里 `has_thumbnail=true`，图片由
  `GET /characters/:id/thumbnail` 提供；工程角色继续绑定工程内真实图片素材与正面/侧面/背面三视图
- `ref_asset_ids` 最多 8 个、不能重复，必须是**本工程的图片素材**
- 删除是用户操作，Agent 没有删除入口
- 编译提示词时可传 `project_id` + `character_ids`，服务端把卡片展开成
  `characters`（name/appearance/wardrobe/consistency）；卡不属于该工程返回 422
- 编译提示词时可传 `style_id`：服务端把该卡的 `image_prompt` 追加到 `style`，
  并把卡的 `negative` 合并进负面词；id 不存在返回 422

## 提示词编译

```http
POST /api/v1/prompts/compile
```

```json
{
  "provider": "generic",
  "language": "en",
  "subject": "a cat",
  "action": "sitting",
  "camera": "close-up",
  "characters": [{ "name": "Momo", "appearance": "orange fur" }],
  "dialogue": [{ "speaker": "Momo", "text": "meow", "start_ms": 500 }],
  "negative": ["extra fingers"],
  "aspect_ratio": "16:9"
}
```

返回：

```json
{
  "data": {
    "provider": "generic",
    "positive": "【风格】...；【角色】...；【镜头】...；【参数】...",
    "negative": "low quality, blurry, ...",
    "sections": [{ "key": "subject", "text": "a cat" }],
    "truncated": false
  }
}
```

- 领域层是纯函数编译；`POST /prompts/compile` 带 `project_id` 时会从数据库加载工程视觉设定、角色卡与风格卡后注入，输出确定且可复现。
- 非 `comfy` provider 输出统一按四段拼装：`【风格】`（画风/光线/色彩/材质）、`【角色】`（身份锚点/参考图编号/角色负向词并入 negative）、`【镜头】`（主体/动作/分镜字段/场景/景别/运镜/台词/声音）、`【参数】`（画幅/时长/画质/限制/台词后配音说明）。项目设定只抽取视觉字段，不把受众、叙事结构、人物弧光、参考作品等非画面信息写进提示词。
- 支持分镜字段：`shot_id`、`episode`（兼容 `ep`）、`scene_id`、`shot_size`、`camera_move`、`emotion`、`transition`、`shot_context`；`duration_ms` 与 `aspect_ratio` 会进入 `【参数】`。
- 支持参考图说明：`references: [{label, role, description}]` 会渲染为“参考图分工：图1=角色三视图（…）”；`post_tts=true` 时不渲染对白，并写明只保留环境声/音效、不生成口型。
- provider 支持 `h3_local` / `comfy` / `seedance` / `generic`。
- `subject` 为空时会回退到工程创作设定的 `logline`；两者都为空、时长 0、max_chars 0、比例格式错误返回 422。
- `max_chars` 按字符边界截断，`truncated` 标记。

### AI 循环细化提示词

```http
POST /api/v1/prompts/refine
```

```json
{
  "request": {
    "provider": "generic",
    "language": "zh",
    "subject": "",
    "project_id": "..."
  },
  "rounds": 2
}
```

- 先执行与 `/prompts/compile` 相同的确定性编译（含项目创作设定、角色、风格与负面词），
  再走 `models/text` 路由做 1–3 轮 AI 细化；默认 2 轮，`rounds=0` 只返回确定性编译结果。
- 每轮先判断用户意图与侧重点，忠实保留用户要求并重点补足用户最看重的细节 → 删除冲突/重复/
  擅自扩写 → 最终审校；输出要求按【风格】【角色】【镜头】【参数】四段拼装，不写非画面元信息。
- 图片/视频作业的自动优化走另一条更接近豆包提示词优化的流程：先判断用户意图与侧重点，再以
  用户原始要求为最高优先级，输出自然语言正向提示词（主体与动作前置，按用户侧重点尽量详细
  补足场景/构图/光线/色彩/材质/动作/镜头细节，逐点覆盖用户要点；越详细越好但不编造、不堆空泛词），
  不输出四段标签，也不把“避免：...”写进正向正文；负向词仍由确定性编译与模型 skill 的 negative
  投递规则维护。模型输出为 JSON（`intent` / `focus_points` / `prompt` / `parameters` /
  `clarification`），纯文本输出仍兼容兜底；需要澄清时通过 `ask_user` 弹窗确认后在同一轮重试。
  带底图/参考图时，若 `models/vision` 可用则先由视觉模型按用户意图与侧重点生成尽量详细的可见
  内容简报（素材描述）注入优化上下文，失败自动降级为纯文本优化；`ai_refine.visual_brief`
  记录是否使用、模型、图片清单与用量，`ai_refine.intent` / `ai_refine.clarifications` 记录意图
  判断与用户澄清结果。
- 调用经过 `CostService.authorize_text` 与预算/花费确认网关，返回真实模型名与 token 用量。
- 响应：`{plan, prompt, rounds:[{round, focus, output}], model, prompt_tokens, completion_tokens}`。
- 模型未配置或调用失败返回错误（不伪造细化文本）；图片/视频作业中的优化失败会记录
  `ai_refine.skipped=true` 并使用确定性编译结果继续生成。

- 读取优先级（默认 → 全局 → 工程）由应用层实现；`GET .../resolve` 返回合并后的值和来源。
- 对象做深合并，数组/标量覆盖；`sources` 为 `["default","global","project"]` 的子集。

### 本地模型配置

```json
{
  "enabled": true,
  "provider": "openai_compatible",
  "base_url": "http://127.0.0.1:8080/v1",
  "model": "local-text",
  "api_key_env": "SDW_TEXT_KEY",
  "timeout_secs": 60
}
```

ComfyUI：

```json
{
  "enabled": true,
  "provider": "comfyui",
  "base_url": "http://127.0.0.1:8188",
  "model": "local-comfy",
  "timeout_secs": 600,
  "workflow": {
    "3": { "inputs": { "text": "__PROMPT__" } },
    "4": { "inputs": { "text": "__NEGATIVE__" } }
  }
}
```

- `models/text`、`models/image`、`models/image_edit`、`models/video`、`models/vision`、
  `models/asr`、`models/audio` 是当前支持的路由。
- 图生图/图片编辑作业（`kind=image` 且带 `asset_id`）优先解析 `models/image_edit`，
  未单独配置时兼容回落到 `models/image`。默认 `models/image_edit` 指向本地 ComfyUI：
  `provider=comfyui`、`workflow_ref=sd15_i2i`、`model=sd15-emaonly`（权重用
  `sdwd models install --id sd15-emaonly` 下载）；本地模型/ComfyUI 不可用时按自动候选回退云端。
  可在全局/工程配置覆盖 `models/image_edit`，或设置 `enabled:false` 关闭该路由。
  本地扩散工作流（`sd15_*` / `sd35_*` / `sdxl_*`）走 `diffusion_tags` 提示词方言：
  确定性草稿、AI 自动优化和负向词都按纯英文目标画面提示词处理，不拼接中文“图1是待编辑底图/
  保持与底图一致”等编辑脚手架，确保底图真正作为 `LoadImage → ImageScale → VAEEncode`
  的图生图潜空间参考送进工作流：默认 1024×1024 作业框会按 512 框等比缩放底图（不放大，
  宽高向下取整到 8 的倍数），`sd15_i2i`/`sd35_i2i` 的 `ImageScale` 用 `lanczos` 缩到底图尺寸，
  避免高分辨率 OOD 重绘。未显式传 `denoise` 时，本地图生图统一走保守去噪：只换风格用
  `0.35`，换背景/换装/增删物体用 `0.5`；显式传 `denoise` 或配置里写 `denoise` 时以用户为准。
  带 `mask_asset_id` 的本地编辑会自动从 `sd15_i2i`/`sd35_i2i` 切到对应的
  `sd15_inpaint`/`sd35_inpaint` 工作流，并用 `LoadImageMask` 读取遮罩红通道，只重绘遮罩区域，
  遮罩外保持原图（不再把遮罩上传后又被 i2i 忽略）。
- 本地 SD 改图的人脸一致性：
  - **人脸锁定（默认开启）**：`sd15_i2i`/`sd15_inpaint`/`sd35_i2i`/`sd35_inpaint` 内置
    MediaPipe 检测节点，开启 `preserve_face`（默认 true）时会检测底图人脸并把底图人脸区域
    贴回生成结果，避免换背景/换装/换风格时脸变；作业输入显式传 `preserve_face=false`，或
    用户原始要求明确涉及改脸/五官/表情/年龄/发型/肤色/性别时会自动跳过。需要安装
    `sdwd models install --id face-mediapipe`；未安装时自动退回不带人脸节点的普通工作流，
    不阻断本地改图。
  - **LoRA 微调/挂载**：本地 SD 工作流支持可选 `LoraLoaderModelOnly` 节点，作业输入或
    `models/image_edit` 配置可传 `lora_name`（ComfyUI `models/loras/` 下的文件名，如角色人脸
    LoRA）与 `lora_strength`（默认 0.8）；未指定时自动短路该节点，不要求机器上存在 LoRA 文件。
    工作流里用 `{{lora_name}}`/`{{lora_strength}}` 标记可选 LoRA 节点。
- `provider` 支持 `openai_compatible`、`comfyui`、`minimax`。本地 ComfyUI/H3 路由不要求
  `api_key_env`，旧配置继承的 key 环境变量不会把本地路由丢掉。
- 所有供应商共用统一作业参数：`width` / `height` / `duration_s` / `fps` / `count` /
  `seed` / `negative` / `aspect_ratio` / `first_frame_asset_id` / `last_frame_asset_id` /
  `asset_id` / `mask_asset_id` / `generate_audio` / `watermark` / `prompt_extend` /
  `lora_name` / `lora_strength` / `preserve_face` /
  `post_tts` / `reference_asset_ids` / `reference_assets` / `shot_id` / `episode` /
  `scene_id` / `shot_size` / `camera_move` / `emotion` / `transition` / `shot_context`。
  系统默认自动路由到可用模型，也可在输入里可选指定 `provider` / `model`；由对应网关转换成各家协议参数（尺寸/画幅/分辨率/时长/负向词/水印等），
  不支持的参数由网关忽略或按官方限制收敛。
- 多参考图：`reference_assets: [{asset_id, role, description}]`（role 可为 `base` / `character_turnaround` / `character_reference` / `scene` / `prop` / `style`）或 `reference_asset_ids`；执行器按实际路由能力解析成 data URL 并写入 `options.reference_images`，提示词里的“图N”顺序与发送顺序一致。角色卡的三视图/参考图在未显式给首尾帧时自动加入。
  - 火山方舟 Seedream：图片编辑/生成把参考图写成 `image`（单图字符串、多图数组，按模型上限 10/14 张）；Seedance 2.0 写成 `content[].role=reference_image`（最多 9 张），与首尾帧模式互斥。
  - MiniMax H3：视频写成 `content[].role=reference_image`（与首尾帧互斥）；H3-Image 编辑写成 `images[]`（最多 16 张）；Hailuo v1 不支持多参考图。`input.prompt_extend=false` 时 Hailuo 显式发送 `prompt_optimizer=false`；`post_tts=true` 时自动关闭 `generate_audio` 并在提示词中移除对白/口型。
  - 百炼 qwen-image：编辑/参考生成按顺序写成多个 `input.messages[0].content[].image`（qwen-image-2.1 最多 10 张，其他 3 张）。
  - 视频首尾帧模式与多参考图模式互斥；同时传 `first_frame_asset_id`/`last_frame_asset_id` 和显式参考图会返回明确错误。
- 实时执行记录 `execution.references.reference_images` 只保留编号、角色和说明，不写入 data URL；`execution.prompt.skill.applied_to_prompt` 标明本次是否真的经过文本模型细化（默认确定性四段拼装时为 `false`）。
- 模型自动注入：执行器按实际路由的 `provider` / `model` / `kind` 从 `config/prompt-skills/catalog.yaml`
  选择 skill 的 `injection` 规则并按真实调用方式投递提示词：
  - `negative_mode=separate`（百炼 qwen-image / ComfyUI / H3）：负向词走独立
    `negative` / `negative_prompt` / 工作流占位符，并按 `negative_max_chars` 收敛
    （qwen-image 官方上限 500 字符）；
  - `negative_mode=inline`（方舟 Seedream/Seedance、MiniMax、OpenAI-compatible 等）：
    没有独立负向字段时自动追加到正向正文“避免：...”，并剔除正文里已有的重复词；图生图
    自动附加的抽象防漂移词（改变姿势/构图/背景/主体位置等）不会内联进正向，只保留文字、
    边框、质量等具体视觉负向词，避免提示词过长或冲突导致 Seedream 等模型裁切放大画面；
  - `negative_mode=omit`（FLUX.2）：不发送 negative，改按 skill 的 `positive_guard`
    追加正向可观察的干净画面约束；
  - 用户没有明确要求画内文字/字幕/标题/招牌字/海报字时，系统自动把
    “可读文字、伪文字乱码、水印、品牌标志、UI 控件、分镜边框、签名”并入负向约束；
    明确要求画面文字时不会误加该守卫。
  - 每个模型/工作流还有独立的提示词模板与自动参数 schema（`config/model-prompts.yaml`）：
    `comfyui-sd15-i2i`、`comfyui-sd35-i2i`、`qwen-image-2.0`、`qwen-image-pro`、
    `doubao-seedream-5` 等以及 `generic-image` / `generic-video` 兜底。执行器按
    provider / model / workflow_ref / kind 选择最具体的一条，AI 优化时必须按该 profile
    的 `template` 槽位填充提示词，同时只能为该 profile 列出的 `parameters` 推荐值
    （整数/数字范围、枚举、布尔校验后才生效）；用户作业输入里显式填写的参数优先于 AI
    推荐值，非法/越界/未声明的参数会被丢弃。`execution.prompt.skill.profile_id` /
    `profile_title` / `profile_template` 记录实际使用的模板，`execution.prompt.refine`
    记录 `parameters`（AI 原始推荐）与 `applied_parameters`（校验并实际应用的参数），
    最终生效值同时出现在 `execution.parameters`。
  - 模型 skill 新增 `dialect` / `output_language` / `workflows`：
    `dialect=diffusion_tags`（本地 SD/SDXL/SD3.5 ComfyUI 工作流）时，AI 自动优化强制输出
    英文目标画面提示词（纯英文校验，输出中文会自动纠正重试；不使用中文“必须保留的用户要求”
    兜底），并在清洗阶段丢掉中文、编号/编辑元指令、`same pose/same composition` 保留短语
    与负面词；负向词过滤掉中文只保留英文条目；`workflows` 让自定义权重文件名的
    `sd15_i2i` 等内置工作流也能按工作流选中正确方言。`execution.prompt.skill.dialect`
    与 `execution.prompt.injection.dialect` 记录实际方言。
  - `execution.prompt.injection` 记录 `negative_mode`、`negative_max_chars`、`text_guard`、
    `positive_guard_applied`、`prompt_changed` 等；`execution.prompt.skill.auto_injected`
    标记确定性 skill 注入是否生效。
  - 风格参考帧 `frame_prompt` 同样自动追加主体/背景层次、色彩材质约束与
    可读文字/伪文字/水印/UI 控件/分镜边框的负面守卫。
- `provider: minimax` 视频按模型分流：H3 系列走原生 v2 协议，Hailuo 2.3/02 走原生 v1 协议；
  `MiniMax-H3-Image` 走 `/v1/images/generations` 与 `/v1/images/edits`：
  `POST /v2/video_generation` 提交，`GET /v2/query/video_generation/{task_id}` 轮询，
  成功后立刻下载 `task.content.url`（有时效）。字段映射：
  - `resolution`：作业高度 ≥1080 → `2K`，≥720 → `768P`，否则 `480P`（可用 `options.resolution` 覆盖）
  - `duration`：作业秒数取整并夹到 4–15
  - `ratio`：有首帧时固定 `adaptive`，否则按宽高比就近取 `16:9/9:16/4:3/3:4/1:1/21:9`
  - `generate_audio`：默认 true；`input.generate_audio=false` 出无声视频
  - 首帧/末帧：`first_frame_asset_id` / `last_frame_asset_id` 接受图片 ID 或视频 ID（视频自动取尾帧/首帧），
  转成 data URL 放进 `content[].image_url`（`role=first_frame` / `role=last_frame`）
  - key：`api_key_env` 指向环境变量（例如 `MINIMAX_API_KEY`），接口/日志都不回显
  - 用量：`usage.output_seconds` 回写花费账本
- ComfyUI 调用 `/prompt` → 轮询 `/history/:id` → 下载 `/view`；
  workflow 里的 `__PROMPT__` / `__NEGATIVE__` / `__SEED__` 会被替换。
- 本地图生图 `sd15_i2i` / `sd35_i2i` 先 `LoadImage` 上传底图，再用 `ImageScale`
  （lanczos、保持比例）缩到目标尺寸后 `VAEEncode`；默认只换风格 `denoise=0.35`、
  内容修改 `denoise=0.5`。带 `mask_asset_id` 时 gateway 自动切 `sd15_inpaint` /
  `sd35_inpaint`，遮罩用 `LoadImageMask(channel=red)` 读取，未遮罩区域保持底图。
- 作业输入优先于模型配置：`negative`/`seed`/`steps`/`cfg`/`sampler`/`scheduler`/`shift`/`denoise`
  从作业 `input` 读（没给才用模型配置或 v1 工作流的 `_defaults`），宽高/时长始终以作业为准。
  没显式给 `seed` 时每单随机，给了才可复现。
- v1 工作流用 `{{...}}` 占位，额外支持：`{{job_id}}`（追作业，按作业 id 命名输出）、
  `{{mask}}`（局部重绘遮罩）、`{{first_frame}}`（首帧）。
- 首帧/遮罩/底图是 AI 素材时，先 `POST /upload/image` 传到 ComfyUI 的 `input` 目录再写进
  `LoadImage`（`LoadImage` 只认文件名，不认 data URL）。
- `base_url` 为 loopback 时按本地模型直接执行。
- 作业与 Agent 都允许云端地址，但必须先经过 `/api/v1/cost/*` 的预算/花费确认（见下节）。
- `api_key_env` 只读环境变量，不在接口/日志里回显。
- 作业 worker 默认自动启动（`SDW_WORKER_AUTO=1`，3 个并行 worker）；`SDW_WORKER_AUTO=0` 可关闭，
  `SDW_WORKER_CONCURRENCY=1..8` 可调整并发数。
- 任务按单次模型调用执行：图片/视频/音频的 `n`/`count` 会拆成 N 次 `count=1` 调用，
  远程路由直接并发；loopback 本地路由通过统一调度网关依次执行。
- 批量媒体花费仍按整单估价并只确认一次，再按调用分别记账/结算和失败作废；输出保留首个
  `asset_id`，并附 `asset_ids`、`assets`、`count`、`invocations`。

## 素材标签

```http
GET  /api/v1/assets/:id/labels
```

- 标签由系统自动管理，不提供手工增删接口：导入写文件名/体检，模型生成写实际参数，
  审阅写 `review`，白模写帧参数，来源导入写来源字段，回收站写 `trash`。
- 标签只增不改：新增写一行，移除只写 `removed_at`，不物理删。
- 系统写入同一素材同一 `key=value` 时幂等跳过。
- 列表只返回生效标签；历史保留在 `asset_label`。
- 审阅/返工/缺失/替代等状态统一用标签表达；`asset.review_state` 仅作为当前列表缓存，
  后续读路径会以标签为准。

## 审阅

```http
POST /api/v1/assets/:id/review
{ "action": "approve" }
{ "action": "reject", "note": "构图不对" }
{ "action": "rework", "note": "重画手部", "parameters": {
  "prompt": "fix hands", "width": 1280, "height": 720,
  "duration_s": 6, "fps": 24, "seed": 7
} }

POST /api/v1/assets/review
{ "asset_ids": ["..."], "action": "approve", "project_id": "..." }
{ "asset_ids": ["..."], "action": "reject" }

GET  /api/v1/projects/:id/review-summary
```

- 通过、打回不要求填写原因；修改默认沿用原素材的生成提示词，图片/视频修改若原素材没有提示词且未填写
  修改要求/提示词，服务端返回 422，不会创建必败的修改作业。
- 审阅状态写入 `asset_label(review=approved|rejected|rework)`；旧的 review 标签写 `removed_at`。
- 同时更新 `asset.review_state` 作为列表缓存，并写一条 `review_note`。
- 修改（API 动作仍为 `rework`）可在 `parameters` 提交详细生成参数 JSON 对象（最大 64 KB）；只随修改记录保存，
  不会覆盖原素材。图片宽高、数量、帧率、时长等已知数值字段会在服务端校验。
- `parameters.provider` / `parameters.model` 可从模型目录下拉选择覆盖首次生成模型；未填时沿用原模型。
  用户显式选择的新渠道/模型不会被 AI 参数重设改回旧值，新修改作业会优先路由到所选渠道/模型。
- 图片修改作业自动以**被修改的当前素材**作为底图（`revision_asset_id`，同时写入 `asset_id` 防止退化成文生图），
  走图生图/图片编辑路由，因此不会因为首版是文生图或首版底图不同就换掉人物身份；AI 参数重设返回空
  `prompt` 时也不会覆盖已有提示词。
- 同一状态重复审阅返回 `409 conflict`。
- `GET /api/v1/assets/:id/reviews` 返回动作、原因、详细参数、时间。
- 批量审阅 1–100 个不重复素材：逐项返回 `ok/error`，单项失败（不存在、已终态、
  不属于 `project_id`）不中断；修改的详细参数非法时整个请求 422。
- `review-summary` 返回 `pending/approved/rejected/rework/total`，审阅页顶部展示。
- 配置 `review/manual_import` 的 `auto_approve` 控制手动导入：开启时上传接口直接写
  `review=approved`（来源 `auto`）；关闭时保持 `pending`，前端跳到审阅页并选中新条目。

## OpenAPI / TS 生成

```bash
cd ui
npm run gen:api
```

链路：

```text
Rust DTO（utoipa ToSchema）
  → cargo run -p sdw-contract --example export-openapi
  → ui/src/shared/api/generated/openapi.json
  → openapi-typescript
  → ui/src/shared/api/generated/openapi.d.ts
  → ui/src/shared/api/types.ts 只做类型别名
```

- `/api/v1/openapi.json` 直接在运行时返回同一份文档。
- `scripts/check-api.sh` 会重新生成并检查 diff；生成物有变化必须提交。
- 前端不再手写响应字段；`types.ts` 只保留 `Job/Config` 等需要把 `Value` 放宽为 `unknown` 的适配。

## 工程打包

```http
POST /api/v1/projects/:id/packs
GET  /api/v1/projects/:id/packs
GET  /api/v1/packs/:id/file
GET  /api/v1/packs/:id/verify
POST /api/v1/packs/import?name=新工程名
```

- 生成 zip：`manifest.json` + `assets/<asset_id>.<ext>`。
- manifest `schema_version=2`：`branches[]` 每项包含分支名、`is_current`、颜色、父分支名
  和该分支的时间轴；不改变工程状态。
- 返回 `sha256` 和大小；文件下载为 `application/zip`。
- `verify` 逐项对账：包文件与记录 `sha256`/大小、`schema_version`、每条素材是否存在、
  内容 SHA-256 与大小；`unlisted` 是包里有但清单没登记的素材文件。
  `branch_count` 报告包里的时间轴分支数（v1 包有 timeline 记 1）。
  `ok=false` 时 `issues`/`missing`/`hash_mismatch`/`size_mismatch`/`unlisted` 给明细。
- `import` 请求体是 `.sdwpack` 原始字节（`application/octet-stream`，上限 64 MB）：
  - `name` 可选，留空用清单里的工程名；`root_path` 可选，默认 `SDW_HOME/projects`
  - 先整包校验（缺文件/哈希不符/版本不支持 → 422），再新建工程、重建素材、重建分支，
    按新 id 重映射每个分支的时间轴；素材 id 全部重新生成，同一个包可重复导入
  - 兼容旧 `schema_version=1`：导入为单 `main` 分支；v2 包的父分支按名字重新连到新 id
  - 审阅状态随素材带过来（写 `asset.review_state` + `review` 标签，`source=pack`）
  - 源包字节原样保存成新工程的一条打包记录，导入后仍可下载/校验
  - 返回新 `project`、`pack`、`assets_imported`/`assets_deduplicated`、`timeline_imported`

## 批次导出

```http
POST /api/v1/exports/batch
```

```json
{
  "project_ids": ["...", "..."],
  "items": [
    {
      "project_id": "...",
      "ok": true,
      "export": { "id": "...", "project_id": "...", "size_bytes": 12345, "sha256": "...", "created_at": 0 },
      "error": null
    }
  ],
  "ok_count": 1,
  "failed_count": 0
}
```

- 请求：1–20 个不重复工程，按数组顺序逐个导出
- 单项失败（没有时间轴、没有视频片段、素材丢失…）只写在该项的 `error`，
  不中断其它工程；整体仍返回 `200`
- 参数问题（空数组、重复工程、超过 20 个）返回 `422`
- 每个成功项都有独立的导出记录，可用 `/exports/:id/file` 下载

## 导出前检查

```http
GET /api/v1/projects/:id/export-check?branch_id=
```

```json
{
  "ok": false,
  "blockers": [
    { "code": "no_video_clips", "message": "主轨没有视频片段", "asset_id": null }
  ],
  "warnings": [
    { "code": "unreviewed_assets", "message": "2 个时间轴素材还未审阅通过", "asset_id": null }
  ],
  "unreviewed": [{ "asset_id": "...", "review_state": "pending" }],
  "timeline": {
    "fps": 30, "width": 1920, "height": 1080, "duration_ms": 9000,
    "video_clips": 3, "overlay_clips": 1, "audio_clips": 1, "subtitles": 2
  },
  "ffmpeg": true,
  "subtitle_font": true,
  "export_dir": "/home/me/.sdw/exports",
  "export_total_bytes": 5368709121
}
```

- 只读：不创建导出记录、不动文件；前端进入导出面板时自动跑一次，也可手动重新检查
- `export_dir` / `export_total_bytes` 给出导出目录绝对路径与当前占用；超过 5 GB 时额外返回
  `export_dir_large` warning
- 不传 `branch_id` 时检查当前分支；显式分支必须属于该工程
- **blockers**（会阻止导出，前端禁用按钮）：
  - `no_timeline` / `no_video_clips`：没有时间轴或主轨空
  - `ffmpeg_missing`：`ffmpeg` 不在 PATH
  - `canvas_not_even`：画布宽高不是偶数
  - `subtitle_font_missing`：有字幕但找不到字体
  - `clip_without_asset` / `asset_not_found` / `asset_other_project` /
    `asset_kind_unsupported` / `asset_missing` / `asset_file_missing` / `asset_trashed`
- **warnings**（不阻止）：
  - `export_dir_large`：导出目录占用超过 5 GB
  - `stills_on_video_track`：主轨静帧总时长
  - `unreviewed_assets`：时间轴素材还没审阅通过（`unreviewed` 给明细）
  - `main_track_gaps`：主轨片段间有空隙，导出会顺序拼接不保留空隙
- `timeline.duration_ms` 是主轨拼接后的时长；叠加/音频/字幕超出部分会被截断

## 导出 MP4

```http
POST /api/v1/projects/:id/exports?branch_id=
GET  /api/v1/projects/:id/exports
GET  /api/v1/exports/:id/file
```

- 导出默认使用当前分支；`branch_id` 可选，导出记录带 `branch_id`（旧记录可空）。
- 主轨（第一条视频轨道）的 clip 按顺序合成 H.264 MP4；图片按 `duration_ms` 定格，
  视频截取 `duration_ms`；统一 scale/pad 到时间轴画布尺寸。
- 叠加轨（第二条及以后的视频轨道）按 `start_ms` / `duration_ms` 叠在主轨上：
  等比缩放到画布宽度的 `scale`，按 `x` / `y` 定位，`opacity` 控制透明度；
  轨道顺序就是层级（后面的盖在前面的上面）。
- 转场：同一段连续转场用 `xfade`（fade/dissolve），硬切处用 `concat`；
  转场重叠会让输出总时长缩短，叠加/音频/字幕时间戳按同一张映射表平移，保持对齐。
- 叠加轨只合成画面；声音仍只来自 `audio` 轨道（叠加视频自带音轨不混入）。
- 叠加片段超出主轨时长会被截断，不会延长输出。
- 音频：`audio` 轨道的片段按 `start_ms` 延迟后 `amix` 混音，输出 AAC 192k。
- 字幕：`text` 轨道的非空文本用 `drawtext` 烧录；需要字体，可用
  `SDW_SUBTITLE_FONT` 指定 `.ttf/.ttc`，否则按 Noto CJK → DejaVu → 微软雅黑候选。
- ffmpeg 缺失或失败会明确报错；返回 `sha256` 和大小；下载为 `video/mp4`。

## 一键导出剪映

```http
POST /api/v1/projects/:id/exports/jianying?branch_id=
GET  /api/v1/exports/:id/file
```

- 把当前分支时间轴映射为剪映草稿包 ZIP：`draft_content.json`、`draft_meta_info.json`、
  `README.txt` 与 `media/*`；不依赖 ffmpeg，所以 ffmpeg/字幕字体缺失不会阻止剪映导出。
- 映射视频/图片主轨、叠加轨、音频、文本字幕、倍速、音频淡入淡出、视频 fade 关键帧、
  叠加层 transform；隐藏轨道、禁用片段、转场硬切、主轨变换无法可靠映射时返回 `warnings`。
- 响应：
  ```json
  {
    "export": {
      "id": "…", "project_id": "…", "branch_id": "…",
      "format": "zip", "filename": "<id>.zip",
      "size_bytes": 12345, "sha256": "…", "created_at": 0,
      "file_path": "/home/me/.sdw/exports/jianying/<project>/<id>.zip"
    },
    "draft_name": "工程名_<short_id>",
    "draft_dir": "/home/me/.sdw/exports/jianying/<project>/<id>/工程名_<short_id>",
    "duration_ms": 3000,
    "clip_count": 2,
    "warnings": []
  }
  ```
- 导出记录落 `project_export`，`GET /exports/:id/file` 按 `.zip` 返回 `application/zip`；
  `draft_dir` 是服务端已展开的草稿目录。桌面端会安全复制到剪映草稿库、重写媒体绝对路径并
  拉起剪映；ZIP 仍保留供下载。剪映版本差异仍需按对应版本核对。

## 工作流导出 / 导入

```http
GET  /api/v1/workflows/:id/export
POST /api/v1/projects/:id/workflows/import
```

导出包（`.sdwflow.json`，`Content-Disposition: attachment`）：

```json
{
  "schema_version": 1,
  "name": "雨夜分镜",
  "doc": { "nodes": [ ... ] },
  "source": {
    "workflow_id": "...", "project_id": "...", "revision": 3, "exported_at": 1730000000000
  }
}
```

导入请求支持两种形状，都走同一个端点：

- 直接发导出包：`{ "schema_version": 1, "name": "...", "doc": {...} }`
- 批量：`{ "items": [{ "name": "...", "doc": {...} }], "source_ref": "..." }`

规则：

- 1–50 个；空批次 / 超过 50 / `schema_version` 不是 1 → 422；工程不存在 → 404
- 逐项处理：定义不合法、同名工作流只记入 `skipped`，其它项照常导入
  （返回 `201` 有导入；全部跳过返回 `200`）
- `items` 里 `name` 留空自动编号「导入工作流 N」

## 工作流

```http
GET    /api/v1/projects/:id/workflows
POST   /api/v1/projects/:id/workflows
GET    /api/v1/workflows?scope=global|project&project_id=...
POST   /api/v1/workflows
POST   /api/v1/workflows/:id/copy
GET    /api/v1/workflows/:id
PUT    /api/v1/workflows/:id
DELETE /api/v1/workflows/:id
POST   /api/v1/workflows/:id/runs
GET    /api/v1/workflows/:id/runs
GET    /api/v1/workflow-runs/:id
POST   /api/v1/workflow-runs/:id/cancel
POST   /api/v1/workflow-runs/:id/retry
```

```json
{
  "name": "每日分镜",
  "doc": {
    "nodes": [
      { "id": "n1", "kind": "text", "prompt": "角色：{{input.topic}}" },
      {
        "id": "n2",
        "kind": "image",
        "prompt": "画面：{{n1.text}}",
        "depends_on": ["n1"],
        "when": "{{n1.text}} contains 猫",
        "matrix": { "style": ["水彩", "油画"] },
        "options": { "width": 1024, "height": 1024 }
      }
    ]
  }
}
```

- `GET/POST`：工程级列表（cursor 分页）/创建；`revision` 从 1 开始。
- `PUT`：`{expected_revision, name?, doc?}`，版本不一致返回 `409`。
- 节点 `kind` 与作业一致：`text / image / video / audio / vision`（`asr` 请直接用作业队列）；节点执行统一走
  `JobExecutor`，因此同样经过模型路由、花费确认和素材入库。
- 模板：`{{input.key}}`、`{{节点id}}`、`{{节点id.text}}`、`{{id.asset_id}}`、
  `{{id.outputs}}`、矩阵变量；未知变量直接报错，不把占位符发给模型。
- 条件：`{{ref}}`（非空）、`{{ref}} contains / not_contains / equals / not_equals 文本`。
  条件不满足的节点跳过，依赖它的节点也标记为跳过。
- 矩阵：`matrix: {变量: [值...]}` 按笛卡尔积拆成独立调用并发提交；远程直接执行，loopback
  本地模型由网关串行。结果按组合顺序放在 `nodes.<id>.outputs`，`text` 为各次结果换行拼接，
  `count` 为次数。
- 循环：`loop: {var: "shot", items: ["近景", "远景"]}` 是单变量矩阵的语法糖，
  模板里可用 `{{shot}}` 或 `{{item}}`；同一节点不能同时用 matrix/loop 定义同一变量。
- 首帧/末帧：视频节点可写 `options.first_frame_asset_id` / `options.last_frame_asset_id`，
  支持图片素材 ID 和视频素材 ID。引用图片时直接编码成 data URL；引用视频时系统自动转换：
  首帧字段取该视频**尾帧**（继续生成下一个视频），末帧字段取该视频**首帧**（向前补生成上一个视频）。
  直接 `POST /api/v1/jobs` 创建 `kind=video` 作业时同样支持这两个字段，无需新建工作流。
  OpenAI-compatible 默认字段 `first_frame_image` / `last_frame_image`，可用
  `models/video.options.video_first_frame_field` / `video_last_frame_field` 改名；
  ComfyUI workflow 可用 `__FIRST_FRAME__` / `__LAST_FRAME__` 或 `{{first_frame}}` /
  `{{last_frame}}` 占位，`workflow_ref: h3_i2v` 收到末帧时自动切到 `h3_flf2v`。
- 图生图：直接 `POST /api/v1/jobs` 创建 `kind=image` 作业，`input.asset_id` 可传任意版本素材 ID
  作为底图，生成结果写入该素材槽的新版本，无需配置工作流。编辑要求会放在提示词最前面，默认不注入
  工程设定/风格卡/角色卡（可显式 `include_*=true` 开启）；`ai_refine` 默认开启，配置了
  `models/vision` 时会先看底图/参考图生成可见内容简报再优化，视觉不可用时退回纯文本优化且
  不猜测底图内容；未点名的部分保持与底图一致，换背景/换装/去掉物体等点名修改不会被
  “只准改画风”之类的保留约束拦掉。
- 讨论：`discussion: {participants: ["导演","摄影"], rounds: 2, synthesis: true}`，
  只用于 `text` 节点，且不能叠加 matrix/loop。按轮次让参与者依次发言，最后可让主持人总结；
  结果里 `outputs` 是每条发言，`transcript` 是全文，`text` 优先取总结。
- 运行：`POST /workflows/:id/runs` 返回 `202` + queued 运行；服务端后台执行。
  状态 `queued → running → succeeded|failed`，失败时 `error` 给出节点 id 与原因。
- 取消：排队中立即变成 `cancelled`；运行中只置标记，在当前节点结束后停止，
  `output` 保留已完成节点并带 `cancelled: true`。终态再取消返回 `409`。
- 重试：`POST /workflow-runs/:id/retry` 用原运行的定义快照和输入新建一次 queued
  运行（返回 `202`）；只允许终态运行。
- 服务重启时遗留的 queued/running 会被标记为 failed（“服务重启，运行已中断”）。
- 删除工作流会级联删除其运行记录。
- 工作流分全局（内置 + 自定义）与工程两级；内置来自 `config/library/workflows.json`，只读，
  工程列表自动包含全局项；编辑内置或跨作用域另存时通过 `POST /api/v1/workflows`
  创建自定义全局/工程工作流。`/workflows/:id/copy` 仅保留旧客户端兼容。
- 节点支持 `label`、`when`、`options`、`matrix`、`loop`、`discussion`、`depends_on` 与
  `position: {x, y}`，界面会展示并允许编辑每个参数的明细；保存后原样返回。

## Agent 对话

- Agent 固定为通用助手身份 `assistant`，不提供身份列表或切换接口；旧客户端传入的
  `identity` 会被忽略，会话响应中的 `identity` 始终为 `assistant`。
- 每次调用模型前，会按实际路由的 `provider`/`model` 从 `config/prompt-skills/catalog.yaml`
  选择 `kinds` 含 `text` 的 skill 注入 system prompt（未匹配时回退 `generic-agent`）；
  本轮某个模型调用失败并降级到下一候选时，system prompt 会同步切换到对应模型的 skill。
- 媒体 generation 的模型 skill 与模型专属提示词模板由执行器自动注入，不需要 Agent 把
  元信息重复写进 `job.prompt`：系统按目标模型选择独立模板（`config/model-prompts.yaml`），
  AI 自动填充模板槽位并推荐该模型允许的细节参数（steps/cfg/sampler/scheduler/denoise/
  shift/watermark 等），通过范围与枚举校验后仅补充用户未显式设置的参数；同时统一带入
  项目视觉设定、风格卡、角色卡、参考图分工、模型负向词投递方式和文字/水印守卫；
  Agent 只填业务字段即可。本地 ComfyUI SD/SDXL/SD3.5 走 `diffusion_tags`
  英文提示词方言，AI 优化会输出英文目标画面描述而不是中文编辑指令；本地图生图统一保守
  `denoise`（风格转换 0.35 / 内容修改 0.5）并用 `ImageScale` 缩放底图，带遮罩自动切 inpaint。
- 历史超过 24k 字符预算时，按完整用户轮次裁剪；被裁掉的旧轮次先让模型压成
  400 字摘要（同样走 `authorize_text` 花费门禁），摘要失败则退化为“已省略”提示。
- `agent_subtask`：模型可把独立子任务交给新子会话执行。子会话出现在会话列表，
  共用工程/工具/模型/花费网关；最多嵌套 2 层，子层不再获得 `agent_subtask`。
- 工具审批：默认不拦截。配置 `agent/approval` 为 `{"tools": ["workspace"]}`
  或 `{"all": true}` 后，Agent 调用对应工具前挂起，前端弹窗允许/拒绝；
  拒绝会作为 tool 结果回灌（`rejected: true`），不会执行工具。
- 工具面收敛为：`workspace`（`list/read/write/shell/query/config_resolve/model_config_set`）、
  `job`（`compile/create/update`）、`python_run`（工作区 Python）、`ui_guide`
  （界面高亮/操作引导脚本），以及服务端注入的 `agent_subtask` 和 `ask_user`。
- `job` 的 `create/update` 接受与界面/API 一致的统一生成参数（`width`/`height`/`count`/
  `duration_s`/`fps`/`seed`/`negative`/`aspect_ratio`/首尾帧/`asset_id`/`watermark` 等）；
  新增结构化分镜字段 `shot_id`/`episode`/`scene_id`/`shot_size`/`camera_move`/`emotion`/
  `transition`/`shot_context`、多参考图 `reference_asset_ids`/`reference_assets`、
  台词后配音 `post_tts`，以及 `action`/`camera`/`lighting`/`mood`/`location`/`style`。
  可选的 `provider`/`model` 用于指定模型，未指定时系统统一自动路由并映射到各供应商参数。
- Agent system prompt 内置短剧制作规范：立项/角色圣经→分镜 CSV→资产图→单镜提示词四段拼装→审查定点返修，并明确要求不得写“如前/仍然”、相邻镜头避免同机位同景别硬切。
- `workspace action=query` 只接受白名单表、列、标量过滤、排序和行数，不接受 SQL 文本；
  `config_resolve` 读取生效配置，`model_config_set` 修改当前作用域的模型路由覆盖。
- Python、Shell 和配置修改都先操作当前作用域数据库副本。副本剥离 `project_id`、`scope`
  等作用域字段，不包含其他作用域数据；系统对比基线并校验白名单表、结构和跨作用域引用，
  通过后原子合并，否则整批回滚并返回明确原因。`job action=update` 会取消旧的非终态执行，
  合并输入后新建 queued 作业自动重新请求。
- 镜像不导出 `config_item.kind='models'`，模型配置中的密钥不会进入 Agent 工作区；
  `agent/approval`、`cost/confirmation`、`review/manual_import` 也由系统拒绝 Agent 修改。
- 工作区文件工具只接受相对路径并拒绝 `..`、盘符和绝对路径；Python 与 Shell 的当前目录、
  `HOME`、临时目录都指向当前会话独立工作区，不继承应用密钥，`SDW_DATABASE` 指向本次副本。
- `model_config_set`、`config_resolve`、`workspace_list/read/write`、`job_create`、
  `prompt_compile`、`db_query` 等旧工具名已合并，不再出现在 `/api/v1/agent/tools`。
- 工程只能由用户创建、改名、归档和删除；Agent 工具不暴露工程表或工程管理动作，也不能
  传 `project_id` 读取或操作其他工程。
- Agent 运行进度通过 `/api/v1/events` 的 SSE 推送：`invalidate` + `topic=agent`，
  `data` 为 `{kind: "agent_progress", session_id, phase, step?, round?, tool?, ok?, rejected?, elapsed_ms?}`。
  事件只含安全运行元数据，不包含模型原文、工具参数/结果、SQL/Python 源码或密钥。
- `ui_guide` 工具执行后额外推送 `{kind: "ui_guide", session_id, guide}`；前端高亮
  `selector`（支持 `data-guide-id` / `data-testid` 的值或 CSS 选择器），在旁边显示
  `instruction`，等待 `click/input/change/dblclick/hover/manual`，用户可随时退出。
  Agent 只发引导脚本，不代替用户点击或修改界面状态。

```http
POST /api/v1/agent/sessions
{"project_id": "01900000-0000-7000-8000-000000000001", "title": "新对话"}

POST /api/v1/agent/sessions/:id/messages
{"content": "列出当前工程的素材"}
```

- 工具调用轮数不设固定上限；工具结果以 `tool` 消息回灌模型，每轮仍经过费用网关与
  上下文预算裁剪。会话必须绑定工程，列表和工具执行都只作用于该工程。
- 历史最多回灌 200 条消息；超过 24k 字符时从最早的完整用户轮次开始丢弃，
  并在 prompt 里说明省略了多少条，避免拆散 tool_calls/tool 结果。
- 模型请求带 `max_tokens=1000`，与花费估价的输出上限一致。
- 工具调用参数和结果都持久化到 `agent_message`，刷新后可以继续追问。
- 消息角色：`user` / `assistant` / `tool`；`assistant.tool_calls` 记录模型请求，
  `tool.tool_call_id` 对应回灌结果。
- 本地 loopback 模型直接调用；未配置 `models/text` 返回 `503 unavailable`。
- 云端模型先由程序按 `config/pricing.yaml` 估价：
  - 超过阈值（默认 1 元）→ 挂起并出现在 `/api/v1/cost/pending`，等用户确认；
  - 低于阈值 → 直接调用；
  - 价格表查不到 → 按保守默认价，且**一律确认**，不静默放行。
- 工具面不包含删除、归档、审阅、花费确认或密钥写入；这些只能由用户在界面操作。
- 工具执行失败不会中断整轮对话，错误以 `{"error": "..."}` 回灌给模型。

## 视频镜头分析

```http
POST /api/v1/assets/:id/shots
```

```json
{
  "asset_id": "...",
  "duration_s": 12.5,
  "shots": [
    {
      "start_s": 0.0,
      "end_s": 4.2,
      "evidence": {
        "sampled_frames": 17,
        "sample_interval_s": 0.25,
        "mean_luma": 84.0,
        "mean_frame_diff": 0.0,
        "changed_pixel_ratio": 0.0,
        "freeze_ratio": 1.0,
        "global_shift_x_pct_per_s": 0.0,
        "global_shift_y_pct_per_s": 0.0,
        "motion_hint": "frozen"
      }
    },
    {
      "start_s": 4.2,
      "end_s": 12.5,
      "evidence": null
    }
  ],
  "evidence_error": null
}
```

- 只接受 `video` 素材；`ffprobe/ffmpeg` 必须可用
- 用 `select='gt(scene,0.3)'` 检测场景切换，返回连续镜头区间
- 纯本地计算，不调用模型、不产生费用；最多 300 个镜头
- 同一份临时输入再解码为 64×36 灰度帧，默认按 4fps 抽样，长视频降到最低约 0.25fps 且最多约 6000 帧
- 每镜返回平均亮度、相邻帧平均绝对差、变化像素比例、冻结帧对比例，以及按画面宽/高百分比每秒计的全局平移速率；`motion_hint` 为 `insufficient_samples` / `frozen` / `global_shift` / `moving`
- 帧差、冻结比例和全局平移只描述画面变化，不直接证明实拍、AI 生成、数字人或静图来源
- 运动取证失败时仍返回已切好的镜头，`shots[].evidence` 为空，具体原因写入 `evidence_error`
- 前端选中视频素材后显示「场景分析」，结果列出镜头区间、运动提示和取证失败状态

## 语音转写（ASR）

```http
POST /api/v1/jobs
```

```json
{
  "project_id": "...",
  "kind": "asr",
  "input": {
    "asset_id": "...",
    "language": "zh",
    "prompt": "短剧台词（可选提示）",
    "seconds": 120
  }
}
```

- 只接受 `audio/*` 素材，最大 200MB；未传 `seconds` 时按 60 秒估价
- provider 走 OpenAI-compatible `POST /audio/transcriptions`（multipart：model/file/language/prompt）
- 成功结果在 `job.output`：`{text, segments:[{start,end,text}], model, usage:{media_seconds}}`
  - 默认请求 `response_format=verbose_json` 取分段；`segments: false` 时只取全文
- 回填时间轴：

```http
POST /api/v1/jobs/:id/asr/apply
```

```json
{ "expected_revision": 3, "mode": "replace" }
```

  - 只接受成功的 `asr` 作业；把 `segments` 写成文本轨道字幕
  - `mode=replace` 覆盖已有文本轨；`append` 接在最后一段之后
  - 与普通时间轴保存一样校验 `expected_revision`，冲突返回 409
  - 没有分段时间戳时明确报错，不会猜时间
- 估价按分钟（价格表 `audio.<model>.per_minute`）；查不到按 0.10 元/分钟保守价，
  `fallback` 必须经过花费确认
- 作业页选择 `asr` 后可挑音频素材；`prompt` 作为转写提示词，不是必填

## 视觉分析（VLM）

```http
POST /api/v1/jobs
```

```json
{
  "project_id": "...",
  "kind": "vision",
  "input": {
    "asset_id": "...",
    "prompt": "描述画面、识别角色和镜头信息"
  }
}
```

- 普通模式只接受 `image/*` 素材，最大 20MB
- provider 走 OpenAI-compatible `chat/completions` 多模态消息：
  `[{type:text}, {type:image_url, image_url:{url: data URL}}]`
- 结果：`{text, model, usage:{prompt_tokens, completion_tokens, ...}}`
- 估价按图片（`image` 价格表）；查不到按保守图片价并需要确认
- 作业页选择 `vision` 后可挑图片素材；prompt 必填
- 工作流节点也可用 `kind: "vision"` + `options.asset_id`（options 支持模板引用）

### 视频逐镜头分析

```json
{
  "project_id": "...",
  "kind": "vision",
  "input": {
    "asset_id": "...",
    "prompt": "描述这个镜头的画面、人物和动作",
    "shots": true,
    "max_shots": 12
  }
}
```

- `shots: true` 时接受 `video/*` 素材（最大 1GB），`ffprobe/ffmpeg` 必须可用
- 先本地切镜头并计算运动证据（与 `/assets/:id/shots` 同一套检测），镜头过多时等距抽样到
  `max_shots`（默认 12，最多 60）
- 每个镜头取中点帧，缩到最长边 1280 的 JPEG，再逐帧调用 VLM；调用前把该镜的本地帧差、冻结比例和全局平移写入提示词，并约束模型不要违背冻结/运动证据或把运动提示当成制作来源
- 结果：`{shots:[{index, start_s, end_s, evidence, text}], shot_count, duration_s, model, motion_evidence_error, usage}`
- 运动取证失败时仍继续逐镜视觉分析，但 `evidence` 为空、`motion_evidence_error` 给出原因，模型提示词明确要求不能声称已测量冻结比例或平移数值
- **每一帧单独走花费网关并记账**；中途失败时已完成镜头的费用记录保留
- 作业页勾选「逐镜头分析（视频）」；剪辑页选中视频素材后也提供「逐镜头描述」快捷入口

## 图片局部重绘

```json
{
  "project_id": "...",
  "kind": "image",
  "input": {
    "prompt": "把背景换成夜空",
    "asset_id": "...",
    "mask_asset_id": "...",
    "width": 1024,
    "height": 1024
  }
}
```

- `asset_id` 是底图（`image/*`，最大 20MB）；`asset_id` 决定走图片编辑/图生图
- `mask_asset_id` 可选（同尺寸 PNG，透明区域为可编辑区），最大 20MB；有遮罩时提示词追加
  “只重绘遮罩选中的区域，遮罩外保持底图不变”
- 图片编辑默认走各供应商的编辑协议：本地 ComfyUI 默认 `models/image_edit` 用 `sd15_i2i`
  工作流（底图先 `/upload/image` 再填 `{{first_frame}}`）、百炼 qwen-image 原生多模态接口
  （底图/参考图以 data URL 传入 content，负向词走独立 `negative_prompt`）、方舟 Seedream
  `images/generations` 的 `image` 字段、MiniMax-H3-Image `/v1/images/edits`、
  OpenAI-compatible `/images/edits` multipart、ComfyUI `{{image}}` / `{{mask}}` 工作流占位
- 编辑提示词以“图1是待编辑底图。编辑要求：...”开头，用户点名的对象/区域/属性优先修改，
  未点名部分保持与底图一致；不再套用“只准改画风、禁止改背景服装”的固定模板。多处修改会保持
  短提示逐项列清并锁定人物/景别/裁切不放大；换背景时整体替换旧环境（用户点名保留前景除外）；
  换装时明确新服装结构与旧服装腰带/纽扣/翻领等版型细节不保留，避免只改颜色不改款式
- `qwen-image-2.0`（非 pro）对长编辑提示词敏感，会自动把 AI 优化结果收短到约 100 字内，
  避免换装/风格转换时改变姿势、重排构图或丢掉原有元素；`2.0-pro` / `2.1-pro` / `3.0-pro`
  仍可输出完整编辑说明。编辑负向词会按用户请求动态排除已点名的修改对象，并抑制白边/画框漂移
- 没传 `asset_id` 时退回普通 `images/generations`
- 估价/记账与普通图片生成相同（图片价格表，查不到需要确认）
- 结果：`{asset_id, hash, mime, model, edited:true, usage}`
- 作业页 `image` 勾选「局部重绘」，选底图和可选遮罩

## 素材来源目录

```http
GET /api/v1/sources
```

```json
{
  "sites": [
    {
      "id": "pexels",
      "name": "Pexels",
      "kinds": ["image", "video"],
      "access": "api",
      "homepage": "https://www.pexels.com",
      "api_docs": "https://www.pexels.com/api/documentation/",
      "apply_url": "https://www.pexels.com/api/new/",
      "auth_env": "PEXELS_API_KEY",
      "license": "Pexels License",
      "license_url": "https://www.pexels.com/license/",
      "commercial_ok": true,
      "license_risk": "low",
      "notes": "免费商用；官方 API 需要 key，按官网要求署名。",
      "unverified": true,
      "rank": null,
      "score": null
    }
  ],
  "ranked_count": 0,
  "unverified_count": 13
}
```

- 目录来自 `config/sources.yaml`（`SDW_SOURCES` 可覆盖）；启动时校验，
  配置坏了回退到编译时嵌入的同一份目录
- **分数只读** `$SDW_HOME/state/sources-score.json`（`sdwd sources bench` 产出）；
  程序不计算、不手填分数
- `unverified: true` 的站点不进排名（`rank` 为 `null`），也不会返回编造的
  `p95_ms`/`items`；界面只显示灰色「未实测」
- 目录标了未核实、或分数条目自己标了未实测，都保持未实测
- `auth_env` 只是环境变量名，接口不回显 key；key 只能用户自己粘贴
- 发布/作品指标尚未接入；目录负责「有哪些站、怎么接、许可风险」

### 搜索

```http
POST /api/v1/sources/search
```

```json
{
  "q": "sunset beach",
  "kind": "image",
  "site": "openverse",
  "limit": 24
}
```

- 已接搜索：Openverse / Wikimedia（免 key）、Pexels / Pixabay（配 key 后启用）
- 每站并发请求，单站超时 14 秒；每站配额 `max(1, limit / 站点数)`
- 中文查询没有翻译链路时，每站返回 `status: "unmapped"`，不拿中文去请求英文站
- 结果只返回候选（原页/直链/预览/许可/作者/尺寸），**不下载、不入库**
- 每站状态：`ok / empty / missing_key / unmapped / unsupported / error`
- key 只从环境变量读（`PEXELS_API_KEY` / `PIXABAY_API_KEY`），接口不回显
- `sdwd sources bench [--query 词] [--samples N]` 用真实搜索探测并写
  `$SDW_HOME/state/sources-score.json`；缺 key/连不上/空结果保持未实测

### 下载入库

```http
POST /api/v1/sources/import
```

```json
{
  "project_id": "...",
  "hit": {
    "site": "openverse",
    "id": "abc",
    "kind": "image",
    "page_url": "https://openverse.org/i/abc",
    "download_url": "https://cdn.example/abc.jpg",
    "license": "cc0 1.0",
    "commercial_ok": true,
    "title": "Sunset",
    "preview_url": "https://cdn.example/abc-thumb.jpg",
    "author": "Jane",
    "width": 1200,
    "height": 800
  }
}
```

- `hit` 直接用搜索返回的条目；`site` 必须在目录里，`kind` 必须是该站支持的图片/视频/音频
- 下载安全：
  - 只允许公网 `http/https`、80/443，禁止 userinfo
  - 每个 IP 校验公网（拒绝回环/私网/链路本地/云元数据），重定向逐跳复验
  - 最多 3 次重定向；流式读取，超过 512MB 立即中止
- 下载内容按魔数识别，必须与 `hit.kind` 一致；拿到错误页 HTML 会明确报错
- 入库走 SHA-256 去重；标签：`origin=source`、`source_site`、`source_id`、
  `license`、`source_url`、`commercial=yes|no`、`author`
- 导入后仍是 `pending`，不会自动通过审阅；失败不会产生素材行
- 返回 `{asset, labels}`；`asset` 与普通素材接口同结构

## 3D 白模

```http
GET /api/v1/projects/:id/blockout
PUT /api/v1/projects/:id/blockout
```

```json
{
  "scene": {
    "version": 1,
    "camera": { "position": [5, 4, 8], "target": [0, 1, 0], "fov": 45 },
    "objects": [
      {
        "id": "hero",
        "type": "box",
        "position": [-1.2, 0.9, 0],
        "rotation": [0, 15, 0],
        "size": [0.8, 1.8, 0.6],
        "color": "#d7dde5",
        "name": "主体"
      }
    ],
    "lights": [
      { "position": [6, 10, 6], "intensity": 1.4, "color": "#ffffff" }
    ],
    "anim": {
      "fps": 24,
      "keys": [
        { "time_s": 0, "position": [5, 4, 8], "target": [0, 1, 0], "fov": 45 },
        { "time_s": 3, "position": [3.2, 2.4, 5.4], "target": [0, 1, 0], "fov": 45 }
      ]
    }
  },
  "expected_revision": 0
}
```

- 只表达体块/机位/灯光：`box`、`plane`、`cylinder`；没有材质/贴图
- 校验：
  - `version` 只能是 1；对象最多 200，灯光最多 8
  - 对象 id 非空且唯一；`size` 全为正数 ≤1000
  - 坐标/角度有限且 ≤±10000；颜色只能是 `#rrggbb`
  - 相机 fov 10–120，位置不能和看向点重合
- `anim` 可选：运镜关键帧，`fps` 1–60，关键帧 ≤120，`time_s` 严格递增，
  每帧 fov 10–120
- 乐观并发：新建 `expected_revision: 0`；已有场景必须等于当前 revision，
  否则 409；保存成功 revision +1
- `GET` 没有保存过时返回 `revision: 0`、`scene: null`，并始终带 `template`
- 前端「白模」页：JSON 编辑 + three.js 只读预览（可旋转/缩放）；不发事件以外的副作用
- 保存本身不调用模型、不产生费用；出图走浏览器，合成视频走本地 ffmpeg

### AI 生成白模

```json
{
  "project_id": "...",
  "kind": "text",
  "input": {
    "prompt": "两个人隔着长桌对峙，低机位，左侧一扇窗",
    "format": "blockout",
    "max_objects": 20
  }
}
```

- 走 `models/text` 配置；输出上限 8192 token（对象多时不截断）
- 模型只输出 JSON；执行器会：
  - 去掉 markdown 代码块，取第一个 `{` 到最后一个 `}`
  - 归一化常见偏差：2 元/标量坐标、`cube/ground` 别名、多余材质字段、
    3 位颜色、越界 fov/intensity
  - 严格校验 domain 规则；失败时把错误和上次输出回灌，**只修复一次**
- 结果：`{scene, attempts, model, usage}`；`attempts=1|2`
- 每一次模型调用都单独走花费确认/记账，两次就是两笔
- 不会自动保存：前端「AI 生成白模」→「应用 AI 场景」→ 再点「保存白模」
- 实测：`deepseek-chat` + 本地测试工程，1 次成功生成 15 个对象（366 prompt /
  1050 completion tokens），保存后 revision 1 往返一致

### 白模出图

前端用 three.js 视口直接渲染：

- 分辨率：1280×720 / 1920×1080 / 1024×1024
- 通道：RGB / 深度（`MeshDepthMaterial`）/ 法线（`MeshNormalMaterial`）
- 模式：
  - 当前视角：按用户当前旋转/缩放后的机位出一张
  - 运镜关键帧：按 `anim.keys` 每个关键帧出一张
  - 运镜序列：按 6/12/24 fps 采样，最多 72 张（超长自动抽稀）
- 关键帧之间对 position/target/fov 线性插值；没有 `anim` 时只能当前视角
- 出图后走专用帧上传接口入库，标签由后端按帧参数自动生成：
  `origin=blockout`、`blockout_channel`、`blockout_anim=key|sequence`、
  `blockout_key_index` / `blockout_frame_index`、`blockout_time_ms`、
  `blockout_revision`
- 不使用服务端 GPU/headless 渲染；需要浏览器 WebGL
- 出图是普通 `image` 素材，可直接拖进时间轴或作为图生视频首帧

### 运镜序列 → 视频

```http
POST /api/v1/projects/:id/blockout/video
```

```json
{
  "frame_asset_ids": ["...", "..."],
  "fps": 12,
  "width": 1280,
  "height": 720,
  "channel": "rgb",
  "revision": 4
}
```

- 输入必须是**按播放顺序**排好的、本工程内的 `image` 素材
- 校验：至少 2 帧、最多 240 帧；fps 1–60；宽高 64–3840 且为偶数；
  `channel` 只能是 `rgb` / `depth` / `normal`；帧不能重复、不能跨工程
- 服务端用本地 `ffmpeg` 合成 H.264 MP4（每帧 1000/fps 毫秒），
  等比缩放 + 居中补边；结果作为普通 `video` 素材入库（SHA-256 去重）
- 标签：`origin=blockout`、`blockout_anim=sequence`、`blockout_channel`、
  `blockout_fps`、`blockout_frames`、`blockout_duration_ms`、`blockout_revision`
- 返回 `{asset, fps, frames, duration_ms, deduplicated}`
- 前端只在「运镜序列」导出后显示「合成视频」按钮；合成成功后可直接预览，
  随后拖进时间轴或继续走导出链路
- 需要本机 `ffmpeg` 在 PATH（与时间轴导出同一依赖）；失败会返回明确错误，不会产生素材行

## 花费确认

```http
GET  /api/v1/cost/pending
GET  /api/v1/cost/budget
POST /api/v1/cost/:id/decision
{"decision": "approve"}   # 或 "use_local" / "cancel"
```

- 金额只来自 `config/pricing.yaml` 与程序估价；Agent 工具 schema 里没有金额或
  `confirm` 字段，模型无法传价或自行确认。
- 文本按 token 估；图片按张；视频支持固定档位/每秒/video token 公式；
  价格表查不到的媒体按保守价（图片 0.20/张、视频 3.00/条），且一律确认。
- 预算来自 `config/budget.yaml`：`monthly_cap_cny`、`per_job_max_cny`（<=0 不限制）。
  调用前检查，超过直接拒绝；已放行的调用按程序估价写入 `cost_usage`。
- 多个付费调用同时发生时排队，一次只展示一个；没有超时，等用户明确选择。
- `approve` 继续云端调用；`use_local` 提示切换到本地 loopback 模型；`cancel` 不扣费。
- 请求方（Agent 对话/作业 worker）在挂起期间保持连接，确认后继续；
  客户端断开时自动取消挂起项。
- 估价可信度：`official` / `estimated` / `fallback` / `free`；`fallback` 始终需要确认。
- `/cost/budget` 返回本月已用和剩余；`remaining` 在不限额时为 `null`。
- 真实用量：文本取 `usage.prompt_tokens/completion_tokens`，视频取 provider 回报的
  秒数，TTS 取输入字符数；调用结束后写到同一条 `cost_usage` 行，
  `/cost/usage` 按 provider/model/kind 聚合「估价 → 实际」。预算仍按估价累计，
  实际金额只用于对账，不会事后放宽已用额度。
- 账单对账：账单金额只来自用户导入，不参与花费确认/预算；按 provider（可选 model）
  和时间窗匹配 `cost_usage` 的 `actual_total`，返回 `diff = 账单 - 实际`。
- 异步视频：`models/video.options.video_protocol = auto|sync|async`（默认 `auto`）。
  `auto` 先调同步 `videos/generations`，404/405 时回退 Sora 风格
  `POST /videos` + 轮询 `GET /videos/:id` + 下载 `url` 或 `/videos/:id/content`；
  `video_poll_interval_ms` 控制轮询间隔（默认 2000）。

## 设备与手机配对

手机必须先信任本机自签 CA，再兑换一次性设备 token。桌面端“配置 → 手机配对”生成二维码。

```http
POST /api/v1/devices/pairing-codes        # 需要鉴权
GET  /api/v1/devices                      # 需要鉴权
POST /api/v1/devices/:id/revoke           # 需要鉴权
POST /api/v1/devices/pair                 # 公开：手机兑换
GET  /api/v1/p2p/status                   # 需要鉴权
GET  /api/v1/p2p/info                     # 需要鉴权：ticket（手机拨号用）
GET  /api/v1/relay/status[?probe=1]       # 需要鉴权：公网中转状态/自检
GET  /api/v1/relay/echo?nonce=...         # 公开：自检 proof 应答
```

配对码现在还会带 `public_url`（公网中转就绪时是 `https://<link>.example.com/`），
桌面在生成码的同时把 iroh ticket 发布到协调服务（`POST /sdw-coord/announce`），
手机凭码换取 ticket：

```http
GET https://example.com/sdw-coord/lookup?code=123456
→ {"ticket": {"id":"<EndpointId>","addrs":[...]},
   "public_url": "https://sdw-xxxx.example.com/", "expires_at": 0}
```

生成配对码：

```json
{
  "code": "123456",
  "expires_at": 1760000000000,
  "qr_payload": "https://192.168.1.8:8443/pair?code=123456&fp=<CA 指纹>",
  "qr_svg": "<svg ...>"
}
```

- **没有 CA 指纹时拒绝出码**（409），提示先启用 HTTPS/自签 CA；外部证书模式没有
  可 pin 的 CA，同样不出码。
- 6 位数字，10 分钟过期；一次性使用；同一时间只保留最近 5 个未使用码。
- 二维码内容是 `https://<局域网IP>:<端口>/pair?code=...&fp=<CA 指纹>`；`qr_svg`
  由后端渲染（只启用 SVG，不引入前端二维码库）。

手机兑换：

```json
{"code": "123456", "name": "小米 14", "platform": "android"}
```

```json
{
  "device_id": "...",
  "token": "sdwdev_...",
  "https_url": "https://192.168.1.8:8443",
  "ca_fingerprint": "<64 位 hex>"
}
```

- 码无效/过期/已使用 → 409；设备名为空/超长 → 422。
- 明文 `token` **只在这里返回一次**；服务端只存 SHA-256。

设备列表只回显打码前缀：

```json
{"id": "...", "name": "小米 14", "platform": "android",
 "created_at": 0, "last_seen_at": 0, "revoked_at": null,
 "token_prefix": "sdwdev_a…"}
```

撤销写 `revoked_at`，不物理删除设备记录；撤销后该 token 立即 401。

P2P 状态（iroh；`enabled=false` 时 `reason` 如实给出原因）：

```json
{
  "enabled": true,
  "reason": "",
  "endpoint_id": "<64 位 hex>",
  "relay": "https://relay.example.com/",
  "addrs": ["relay:https://relay.example.com/", "ip:192.168.1.8:50000"]
}
```

`GET /api/v1/p2p/info` 返回完整 ticket（`id` + `addrs`）和 `uptime_secs`；
手机把它存下来，之后没网也能直接用（打洞失败自动走 relay）。

公网中转状态（只给桌面本机；公网入口一律 403）：

```json
{
  "enabled": true, "host": "sdw-xxxx.example.com",
  "public_url": "https://sdw-xxxx.example.com/",
  "listening": true, "frpc_running": true,
  "probe_ok": true, "probe_latency_ms": 45, "probe_error": "",
  "machine_id": "pc-...", "enroll_configured": true,
  "frp_server": "example.com", "frp_port": 443, "remote_port": 5566
}
```

## 局域网引导（公开）

```http
GET /api/v1/lan/info
GET /api/v1/lan/ca.pem
GET /lan/info          # 兼容旧路径
GET /lan/ca.pem
```

- 不需要 token（只暴露公开证书信息与配对能力）
- `/lan/info` 返回 `name/version/http_port/https_port/tls/trust/fingerprint/ca_url/urls/pair_required/pairing_supported`
  - 自签模式 `trust=pin`，`fingerprint` 是 CA DER 的 SHA-256（64 位小写 hex）
  - 外部证书模式 `trust=system`，没有本地 CA
  - `pairing_supported` 只有在同时具备 CA 指纹与 HTTPS 地址时才为 true；
    `pair_required` 在具备配对能力或配置了 `SDW_TOKEN` 时为 true
- `/lan/ca.pem` 只在自签模式返回 CA；外部证书/未生成时 404
- 非回环 HTTPS 启动仍要求 `SDW_TOKEN`（未削弱现有门禁）

## 同步快照

```http
GET /api/v1/sync/snapshot
```

```json
{
  "epoch": "...",
  "seq": 12,
  "server": { "version": "2.0.0-alpha.1", "schema_version": 19, "uptime_ms": 1234, "started_at_ms": 0 },
  "counts": {
    "projects": 3,
    "assets": 10,
    "jobs": { "queued": 1, "running": 2, "succeeded": 3, "failed": 0, "cancelled": 0, "total": 6 },
    "pending_costs": 1,
    "pending_tool_approvals": 0
  },
  "active_jobs": [
    { "id": "...", "project_id": "...", "kind": "image", "state": "running", "attempt": 1, "created_at": 0 }
  ],
  "updated_at_ms": 0
}
```

- 客户端冷启动一次拿到事件位置（`epoch`/`seq`）和当前计数，再连 `/events`
- `assets` 不含回收站；`active_jobs` 最多 50 条，按创建顺序
- 拿到快照后如果 SSE 返回 `resync`，重新拉这个快照

## 事件流

```text
GET /api/v1/events?since=<seq>&project_id=<可选>
Accept: text/event-stream
Last-Event-ID: <seq>
```

首帧：

```json
{ "type": "hello", "epoch": "...", "seq": 12 }
```

失效通知：

```json
{
  "seq": 13,
  "epoch": "...",
  "type": "invalidate",
  "topic": "projects",
  "project_id": "..."
}
```

- 服务端只推失效通知，不推全量数据。
- 客户端按 topic 失效对应查询；`resync` 表示需要全量重拉。
- SSE `id:` 为 `seq`；断线重连带 `?since=` 或 `Last-Event-ID` 从窗口内补事件
- 事件窗口默认保留最近 512 条；超出窗口/服务重开发 `resync`，客户端重拉快照
- `project_id` 过滤只推送该工程的事件；不带则推全量
- 前端统一在 `ui/src/shared/api/realtime.ts` 处理，各 feature 不自己开 EventSource。

## 平台（登录 / 发布 / 作品指标）

> 当前所有平台都标 `verified: false` / `unverified: true`：**接口和前端已实现，但还没有用真实
> 平台账号验收**。真实登录（扫码/验证码）、真实发布、真实指标都必须由用户账号复核。

### 配置

- 目录来自 `config/platforms.yaml`（`SDW_PLATFORMS` 可覆盖），从 v1
  `legacy/config/platforms.yaml` 迁移，保留了登录/数据/发布地址、页面标记、
  网络响应 URL 片段、title/id/cover/metric 字段别名。
- `cookie_names` 故意留空：v1 没有记录各站 cookie 名，不猜；登录态先只按
  URL/文案标记判定。真人验收后可填真实 cookie 名。
- 未知平台返回 `404`。

### 登录

- 只做“打开本机浏览器 + 复用 `$SDW_HOME/platforms/<id>/profile` + 检测登录态”；
  不保存账号密码、不碰验证码、不自动注册。
- 没有 Chrome/Edge 或没有图形界面（Linux `DISPLAY`/`WAYLAND_DISPLAY` 为空）时返回
  `503 unavailable` 和明确原因，不会返回假的 `logged_in`。
- 会话状态：`waiting_user` → `logged_in` / `failed` / `expired`（10 分钟）。
- 登录成功写 `platform_account`（只存 cookie 数量，不存明文 token）。

```json
POST /api/v1/platforms/douyin/login
202 { "data": { "session_id": "...", "status": "waiting_user", "headed": true } }
```

### 发布

- `POST .../publish` 创建 `publish_record` + `JobKind::Other`
  （`input.subtype = "platform_publish"`），HTTP 返回 `201`，浏览器操作在后台作业里做。
- 流程：打开发布页 → `DOM.setFileInputFiles` 上传素材 → 填标题/简介/话题 → 点发布 →
  按页面提示回写 `published` / `failed` / `needs_user_action`。
- 遇到验证码、滑块、二次确认弹窗时**不硬点**，记录状态为 `needs_user_action`，
  `error` 字段写清楚要人工做什么。
- 平台没有普通发布页（当前 `shortdramas`）返回 `409` 并说明原因。

### 作品与指标

- 同步优先解析页面自己请求的 JSON（`data_url_patterns`），退化为 DOM 节点解析。
- 字段缺失保持 `null`，**不用 0 顶替**；抓不到接口响应且页面没有作品节点时同步失败，
  不会把旧作品清空或写入占位作品。
- 未同步：`works: []` + `last_synced_at: null`；同步成功但账号确实没作品：
  空数组 + 有值的时间戳。
- 同步按 `(platform, platform_work_id)` upsert：本次没返回的旧作品保留，避免平台只返回第一页时误删。

## 旧→新映射（M1 范围）

| v1 | v2 |
|---|---|
| `GET /health` | `GET /health` + `GET /api/v1/health` |
| `GET /projects` | `GET /api/v1/projects` |
| `POST /projects` | `POST /api/v1/projects` |
| `GET /projects/:id` | `GET /api/v1/projects/:id` |
| `GET /sync/events` | `GET /api/v1/events` |
| `GET /jobs` | `GET /api/v1/jobs` |
| `POST /jobs` | `POST /api/v1/jobs` |

v2 不保留旧业务路由别名；旧 UI、旧测试、旧文档只保留在 `master`（`legacy/` 已于 2026-12-10 删除）。

## 后续约定

- 关键写接口支持 `If-Match` / `revision`，冲突返回 `409 revision_conflict`。
- 长任务返回 `202 + operation_id`，状态通过事件流/操作查询获取。
- 创建/上传类接口支持 `Idempotency-Key`。
- 文件接口返回二进制；视频支持 Range；错误才返回 JSON。
- OpenAPI 生成接入后，前端类型由契约生成，禁止手写漂移。
