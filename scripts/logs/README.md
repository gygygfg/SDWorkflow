# 客户端日志上传（本机收集）

客户端「配置 → 诊断 → 上传日志」、更新失败处的「上传日志」按钮，以及
`sdwd logs upload --note "…"` 会把本机 `logs/sdwd.log` 尾部 + 诊断快照
POST 到本机收集服务。

## 链路

```text
Windows 客户端
  └─► https://updates.example.com/logs/upload
        └─► 跳板机 nginx（client_max_body_size 8m）
              └─► 127.0.0.1:8111
                    ▲ ssh -R（ssh-tunnel.service 第 8 条转发）
                    │
  本机 sdw-log-collector.service
  存储 /srv/sdw-logs/
```

## 客户端配置

本地/安装包根目录 `.env`（打包时由 `SDW_LOG_UPLOAD_URL` / `SDW_LOG_UPLOAD_TOKEN` 写入）：

```text
SDW_LOG_UPLOAD_URL=https://updates.example.com/logs/upload
SDW_LOG_UPLOAD_TOKEN=<shared-token>
```

客户端读取顺序：环境变量 → `.env`（cwd / exe 同目录）→ 兼容旧版 `config/log_upload.json`。

| 变量 | 说明 |
|---|---|
| `SDW_LOG_UPLOAD_URL` | 覆盖上传地址；显式空关闭 |
| `SDW_LOG_UPLOAD_TOKEN` | 覆盖 token；为空则视为未配置 |

## 本机部署

```bash
# 1) token（只在本机与安装包里，不进仓库）
mkdir -p /etc/sdw-log /srv/sdw-logs/uploads
chmod 700 /etc/sdw-log
head -c 32 /dev/urandom | xxd -p -c 64 > /etc/sdw-log/token
chmod 600 /etc/sdw-log/token

# 2) 收集服务
install -m 755 scripts/logs/collector.py /usr/local/sbin/sdw-log-collector
install -m 644 scripts/logs/deploy/sdw-log-collector.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now sdw-log-collector

# 3) ssh -R（跳板机侧只绑 127.0.0.1）
#    ssh-tunnel.service 增加：
#    -R 127.0.0.1:8111:127.0.0.1:8111
systemctl daemon-reload && systemctl restart ssh-tunnel

# 4) 跳板机 nginx
#    在 updates.example.com 的 server 块里加 location = /logs/upload
#    （见 scripts/update/deploy/nginx-sdworkflow.conf）
nginx -t && systemctl reload nginx

# 5) 打包时由 .env 注入安装包（.env 不进仓库）
SDW_LOG_UPLOAD_TOKEN="$(cat /etc/sdw-log/token)" scripts/build-installers.sh
```

## 存储

```text
/srv/sdw-logs/uploads/<UTC>-<host>-<id>.json   每次上传的完整日志 + 诊断
/srv/sdw-logs/uploads.log                      JSONL 索引（时间/主机/版本/备注/字节数）
```

查看最近上传：

```bash
tail -n 20 /srv/sdw-logs/uploads.log
ls -lt /srv/sdw-logs/uploads | head
```

## 安全边界

- 只监听 `127.0.0.1:8111`，由跳板机 nginx 反代；nginx 只放行 `POST /logs/upload`。
- 必须带 `Authorization: Bearer <token>`，token 不存在时服务直接 503。
- 请求体上限 8 MB，日志文本上限 4 MB；文件名中的主机名只保留 `[0-9A-Za-z._-]`。
- token 会随安装包分发，属于内部排障用的共享凭据；泄露后改
  `/etc/sdw-log/token` 并重新打包即可轮换（旧包会 401）。
- 日志可能包含工程路径、主机名、模型/素材状态；不要公开 `/srv/sdw-logs`。
