# 日志与诊断

## 结构化日志

- 路径：`$SDW_HOME/logs/sdwd.log`
- 格式：JSON Lines，每行 `{ts, level, event, fields}`
- 轮转：单文件 5 MB，保留 3 个历史文件 `sdwd.log.1..3`
- 默认级别 `info`；`SDW_LOG_LEVEL=off|error|warn|info|debug`
- 默认只记录 5xx 和耗时 >=1s 的请求；`SDW_LOG_REQUESTS=1` 记录全部请求
- 只记录路径，不记录 query 值、请求体、Authorization/Cookie

事件示例：

```json
{"ts":1796621122029,"level":"info","event":"startup","fields":{"version":"2.0.0-alpha.1","os":"windows","arch":"x86_64","home":"C:\\Users\\me\\AppData\\Local\\SDWorkflow"}}
{"ts":1796621122100,"level":"info","event":"http_request","fields":{"method":"GET","path":"/api/v1/projects","query":false,"status":200,"ms":3,"request_id":"req_…"}}
{"ts":1796621123000,"level":"warn","event":"http_request","fields":{"method":"POST","path":"/api/v1/update/apply","query":false,"status":500,"ms":42,"request_id":"req_…"}}
{"ts":1796621124000,"level":"error","event":"panic","fields":{"message":"called `Option::unwrap()` on a `None` value"}}
```

- 启动失败另外写 `logs/desktop.log`（普通文本，含端口/DB 错误），便于用户直接看到。
- 请求 panic 由 `CatchPanicLayer` 转成统一 JSON `500 internal`，不会断开连接。

## 诊断接口

```http
GET /api/v1/diagnostics
```

返回（需要鉴权，与其它业务接口一致）：

```json
{
  "data": {
    "version": "2.0.0-alpha.1",
    "schema_version": 8,
    "uptime_ms": 12345,
    "platform": "windows-x86_64",
    "home": "C:\\Users\\me\\AppData\\Local\\SDWorkflow",
    "db_path": "...\\sdw.db",
    "db_size_bytes": 123456,
    "log_path": "...\\logs\\sdwd.log",
    "log_size_bytes": 2048,
    "token_configured": false,
    "tls_enabled": true,
    "update_configured": true,
    "log_upload_configured": true,
    "counts": {
      "projects": 3, "assets": 120, "jobs_queued": 0, "jobs_running": 0,
      "jobs_succeeded": 42, "jobs_failed": 1, "jobs_cancelled": 0,
      "active_labels": 88, "events": 900
    },
    "checks": [
      { "name": "database", "ok": true, "detail": "schema v8" },
      { "name": "data_dir", "ok": true, "detail": "..." },
      { "name": "ui", "ok": true, "detail": "..." },
      { "name": "log", "ok": true, "detail": "..." },
      { "name": "update", "ok": true, "detail": "已配置更新源" },
      { "name": "log_upload", "ok": true, "detail": "已配置日志上传" }
    ]
  }
}
```

- 计数直接来自 SQLite，DB 大小包含 `-wal`/`-shm`。
- `data_dir` 检查会写一个临时探针文件再删掉；失败说明目录只读/无权限。
- 不返回 token、密钥、请求头或日志内容。

## 诊断页面

“配置”页底部有“诊断”面板：运行时长、数据/日志路径与大小、核心计数、配置开关、
检查项（OK/FAIL），以及“复制诊断信息”按钮（复制完整 JSON，方便贴给支持人员）。
面板底部还有“上传日志”：填一句备注后，把 `sdwd.log` 尾部 + 诊断快照发到
本机日志收集服务（见下节）；更新检查失败时面板里的「上传日志」也会带上错误原文。

## 上传日志

- 客户端入口：配置 → 诊断 → 上传日志；更新失败处的「上传日志」；CLI

  ```bash
  sdwd logs upload --note "更新检查失败"
  ```

- 设置入口：「配置 → 诊断 → 日志上传设置」。环境变量 / 安装包 `.env`
  （`SDW_LOG_UPLOAD_URL` + `SDW_LOG_UPLOAD_TOKEN`）和安装包
  `config/log_upload.json` 为只读来源；未由打包配置时写入 `$SDW_HOME/log_upload.json`，
  可在界面填写地址/Token、清除或填写备注上传。
- 读取优先级：环境变量 / 安装包 `.env` → 安装包只读 `config/log_upload.json`
  → `$SDW_HOME/log_upload.json`；环境变量为空会显式关闭日志上传。
- 只有地址与 Token 同时存在的环境变量配置才是只读；只有地址或只有 Token 时回退为可编辑
  本机设置，并保留已填字段供补全，避免界面被锁死。打包脚本检测到 `.env` 半配置时会跳过注入。
- Token 永不返回明文；诊断接口只返回 `token_set` 与打码后的 `token_hint`。
- `./scripts/build-installers.sh` 会安全解析仓库 `.env`，打包时把
  `SDW_UPDATE_*`、`SDW_P2P_*`、`SDW_LOG_UPLOAD_*` 等运行时配置写入安装包 `.env`
  （`SDW_LOG_UPLOAD_*` 不成对时跳过并警告）；如果 `.env` 只有上传地址、没有 Token，
  打包脚本会尝试从 `SDW_LOG_UPLOAD_TOKEN_FILE`（默认 `/etc/sdw-log/token`）补齐，
  安装后直接可用，不需要在诊断页再填写。
- 内容：本机日志尾部（最多约 1.5 MB）+ 诊断快照 + 备注；只用于排障。
- 本机存储：`/srv/sdw-logs/uploads/<UTC>-<host>-<id>.json`，索引
  `/srv/sdw-logs/uploads.log`，只保留最近 500 份。
- 服务端部署见 [`scripts/logs/README.md`](../../scripts/logs/README.md)。
- 真机验收：Win10/Win11 安装包各上传约 56 KB，落在 `/srv/sdw-logs/uploads/`，
  索引在 `/srv/sdw-logs/uploads.log`。
- 隐私：日志可能含工程路径、主机名、模型/素材状态；不要公开日志目录。

## 稳定性

- 非桌面模式监听 `Ctrl+C` / SIGTERM，收到后停止 HTTP 服务并写 `shutdown` 日志；
  不等待 SSE 等长连接（SQLite WAL 保证恢复）。
- SQLite 仍然 `WAL + synchronous=NORMAL + busy_timeout 5s`；常用查询有索引。
- 请求 id 贯穿响应头、错误体和日志。
- 日志/诊断都不会触发素材删除、归档或花费确认，符合只读边界。

## 排障顺序

1. 先看 `logs/desktop.log`（启动失败）或 `logs/sdwd.log` 最后几条。
2. 打开“配置 → 诊断”，确认 `database` / `data_dir` 是否 OK。
3. 复制诊断 JSON，确认版本、schema、日志路径和计数是否符合预期。
4. 网络/更新/启动类问题点「上传日志」，在本机 `/srv/sdw-logs` 里按主机名查。
5. 需要更多请求细节时临时设置 `SDW_LOG_REQUESTS=1` 重启。
