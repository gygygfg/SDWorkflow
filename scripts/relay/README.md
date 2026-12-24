# 跳板机（example）部署件

这里是从 v1 沿用 + v2 新增的公网基础设施脚本。**不要**把 enrollment token、
Cloudflare token、私钥提交进仓库；域名/IP/TLS 证书路径/CF token 统一写 `.env`（模板见 `.env.example`）。
nginx 模板用 `envsubst` 从 `.env` 渲染，`iroh-relay.toml` 的 `<SDW_...>` 按 `.env` 替换。

## 文件

| 文件 | 作用 |
| --- | --- |
| `sdw-relay.service` | 443 上的 SNI 分流器（v1 静态二进制），只透传 |
| `sdw-frps.service` + `frps.toml.example` | frp 服务端（127.0.0.1:7000，TLS + token） |
| `sdw-link` | 链路池：分配域名/端口、写 registry、生成 nginx map、回收 |
| `sdw-pool.service` + `sdw-pool` | 给已安装的桌面自动发链路（`POST /sdw-link/new`） |
| `sdw-coord` + `sdw-coord.service` | P2P 协调服务：配对码 → iroh ticket（announce/health 校验 enrollment token，lookup 校验配对码；内存 + 短 TTL） |
| `iroh-relay.toml` + `sdw-iroh-relay.service` | 自建 iroh relay（TLS 127.0.0.1:8446） |
| `nginx/sdw-links.site` | 链路 vhost（127.0.0.1:4453，按 Host 选上游） |
| `nginx/sdw-links.conf` | 上游 map（由 `sdw-link` 重写，不要手改） |
| `registry.example.json` | `sdw-relay` 的 SNI → 后端表样例 |

## 链路两种入站方式

- `mode=nginx`（v2）：域名 → nginx 443/4453，nginx 用 `*.example.com`
  证书终止 TLS，再按 Host 转发到 frp 端口。手机只认公开 CA。
- `mode=passthrough`（v1，默认）：域名 → 127.0.0.1:556x，客户端自己终止 TLS。

同一台机器重复申请是幂等的；v1 机器升级到 v2 时会自动切换成 nginx 模式。

## 常用命令

```bash
sdw-link list
sdw-link health
sdw-link add --machine pc-xxxx --mode nginx --note home-pc
sdw-link rm <id>
sdw-link sync                       # 重新生成 nginx map 并 reload
systemctl status sdw-relay sdw-frps sdw-pool sdw-coord sdw-iroh-relay
```

## 端口

```text
443     sdw-relay（SNI 分流）
4453    nginx 链路 vhost（只绑 127.0.0.1）
8446    iroh relay TLS（只绑 127.0.0.1；SNI 由 sdw-relay 转发）
8081    iroh relay HTTP（只绑 127.0.0.1）
8100    sdw-coord（只绑 127.0.0.1；nginx 反代 /sdw-coord/）
8099    sdw-pool（只绑 127.0.0.1；nginx 反代 /sdw-link/）
7000    frps 控制口（只绑 127.0.0.1）
5560-5599  frps 给链路开的远端端口
```

`sdw-coord` 的 `POST /announce` 与 `/health`、`sdw-pool` 的 `/health` 与
`POST /new` 都要求 `Authorization: Bearer <enroll.token>`。协调服务默认读取
`/etc/sdw-relay/enroll.token`，可用 `SDW_COORD_TOKEN_FILE` 指向单独文件；
`sdw-pool` 默认读取同一个文件，也可分别用 `SDW_COORD_TOKEN` /
`SDW_POOL_ENROLL_TOKEN` 或 `SDW_POOL_TOKEN_FILE` 覆盖。桌面端默认复用
`SDW_RELAY_ENROLL_TOKEN`，也可用 `SDW_P2P_ANNOUNCE_TOKEN` 覆盖。
`GET /lookup?code=...` 在持有设备 token 之前调用，只接受格式正确且仍有效的
配对码，并继续按来源 IP 限流。
