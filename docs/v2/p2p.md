# 公网连接（P2P 优先，中转兜底）

手机不在同一个 Wi-Fi 时，按这个顺序连：

```text
① 公网 P2P（iroh QUIC）
     直连打洞成功 → 最快，流量不过服务器
     打洞失败     → 自动走跳板机上的 iroh relay（我们自己的）
② 公网中转（nginx 终止 TLS + frp 隧道）
     https://sdw-<id>.example.com/
③ 局域网地址（同 Wi-Fi / Tailscale，手填）
```

P2P 和中转最终都进同一个**公网边界路由**（`127.0.0.1:18466`，只绑回环），
权限模型完全一样：设备 token 鉴权 + 管理接口硬拒绝。

## 拓扑

### P2P（首选）

```text
手机 ──UDP QUIC（打洞）──────────────► sdwd :<随机端口>
  │  打不通
  └─► relay.example.com:443（iroh-relay，Terminates TLS）
        └─► sdwd（QUIC over relay）──► 127.0.0.1:18466（公网边界路由）
```

- 手机用配对码向协调服务换 ticket：`GET /sdw-coord/lookup?code=...`
- ticket 只含「relay + 主网卡私有地址 + Tailscale」；Docker/VM 网桥、公网 IPv6
  会被过滤（对手机不可达，只会拖慢打洞）。
- iroh 外层 QUIC 已经端到端加密且双方 EndpointId 互相认证，**不再套 TLS**；
  Android Rune 的 API 客户端连本机桥接出的 `http://127.0.0.1:<port>`，不需要装本地 CA。
- 手机每 20 秒做一次健康检查（同时保活 QUIC）；连接被回收时自动用同一张
  ticket 重拨。P2P 连不上（12 秒超时）就回退中转地址。

### 中转（兜底，nginx 做跳板）

```text
Android Rune 客户端 https://sdw-<id>.example.com/
  │ TLS（跳板机 nginx 用 *.example.com 的 Let's Encrypt 证书终止）
  ▼
example :443 sdw-relay（按 SNI 分流）→ 127.0.0.1:4453 nginx
  │ nginx 按 Host 从 $sdw_link_upstream 选上游
  ▼
127.0.0.1:556x（frps 给这条链路开的端口）◀── frp 加密隧道 ── frpc（Windows 随包，构建时 Authenticode 签名）
                                                              └─► 127.0.0.1:18466
```

- Windows 安装包随包分发 `frpc.exe`。构建流水线在进入 NSIS 前用与主程序相同的
  Code Signing 证书给它做 Authenticode 签名，打包自检和 Windows 真机验收都会校验。
  自签测试证书只用于验证流水线；面向陌生机器的生产包必须使用公共 CA 签发的代码签名
  证书并带 RFC3161 时间戳，否则仍可能触发 Defender 的未知发布者拦截。
  运行时会依次在 `SDW_FRPC`、`$SDW_HOME/bin`、exe 同目录、`PATH` 中查找 frpc，
  并将随包版本同步到 `$SDW_HOME/bin` 后托管。
- 链路域名是**一级子域**：`sdw-<10 位 id>.example.com`
  （现成证书是 `*.example.com`，不能覆盖 `*.sdw.example.com`）。
  每新开一条链路，`sdw-link` 会用 Cloudflare API 加一条 A 记录。
- `sdw-link` 生成 `/etc/nginx/conf.d/sdw-links-map.conf` 并平滑 reload；
  删除/回收链路时同步清理。
- 老 v1 链路（`<id>.sdw.example.com` + SNI 透传）保持原样不动，不受影响。

## 安全边界

公网边界路由（P2P 隧道和 frpc 都指向它）与局域网入口的区别：

- 来源一定是 `127.0.0.1`，所以**绝不按来源 IP 当桌面本机**：
  - 不给公网请求下发桌面管理 token 的 Cookie（`/ui/` 也一样）；
  - 设备管理（`/api/v1/devices`）、生成配对码、撤销设备、
    花费确认（`/api/v1/cost/*`）、诊断、中转状态、平台交互式登录，一律 403；
  - 更新入口仅对已认证设备开放，手机可更新自身或桌面端；
  - 配对兑换限流：60 秒内最多 20 次。
- 除配对兑换与中转自检两个 bootstrap 接口外，所有接口都要设备 token；
  撤销设备后 token 立即 401。health、OpenAPI 和静态 UI 在公网入口也要求鉴权。
- P2P 的未配对对端不能读取 health/OpenAPI/UI；`POST /devices/pair` 只接受格式正确、
  一次有效且未过期的配对码，`/relay/echo` 只接受带本机 proof 的请求。
- 协调服务的 `/announce`、`/health` 和链路池的 `/new`、`/health` 都校验
  enrollment Bearer token；手机在配对前调用的 `/lookup` 只接受有效配对码。

中转这条路的 TLS 在跳板机 nginx 终止，所以**跳板机能看到设备 token 级别的明文**
（设备 token，不是桌面管理 token；管理接口已被硬拒绝）。要端到端 TLS 就用 P2P。

## 配置

桌面端（`.env` / 环境变量；打包脚本会把变量写入安装包 `.env`）：

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `SDW_P2P` | `1` | `0` 关闭 P2P |
| `SDW_P2P_RELAY` | 空（`.env` 配置） | 自建 relay；逗号分隔可多个；`off` 只打洞；未配置不走 relay |
| `SDW_P2P_COORD` | 空（`.env` 配置） | 协调服务地址 |
| `SDW_P2P_KEY` | `~/.config/SDWorkflow/machine.p2p.key` | 显式指定身份文件（测试） |
| `SDW_RELAY_ENROLL` | `1` | `0` 不自动申请中转链路 |
| `SDW_FRPC` | 自动查找 | 显式指定 frpc 路径；默认依次查 `$SDW_HOME/bin`、exe 同目录、`PATH` |

Android 端：设置页填**配对码**（首选）或地址。配对成功后的 ticket/token 存在
App 私有 SharedPreferences。

## 跳板机部署（example）

文件都在 `scripts/relay/`：

```text
sdw-link / sdw-pool        # 链路池（Cloudflare DNS + registry + nginx map）
sdw-coord                  # 协调服务：配对码 → ticket（内存，短 TTL）
iroh-relay.toml            # iroh relay（TLS 8446，HTTP 8081）
nginx/sdw-links.site       # 链路 vhost（127.0.0.1:4453，按 Host 转发）
nginx/sdw-links.conf       # 生成的 map（由 sdw-link 覆盖）
*.service                  # systemd 单元
```

安装步骤：

1. iroh relay：`install -m755 iroh-relay /usr/local/bin/`，
   `iroh-relay.toml`（证书路径从 `.env` 的 `SDW_DEPLOY_TLS_CERT` / `SDW_DEPLOY_TLS_KEY` 渲染）→ `/etc/sdw-relay/`；
   `systemctl enable --now sdw-iroh-relay`。
2. DNS 加 `relay.example.com A 203.0.113.10`（DNS only）。
3. `/etc/sdw-relay/registry.json` 的 `backends` 加
   `"relay.example.com": "127.0.0.1:8446"`（sdw-relay 3 秒内热加载）。
4. 协调服务：`sdw-coord → /usr/local/bin/`，确保 `/etc/sdw-relay/enroll.token` 存在
   （或配置 `SDW_COORD_TOKEN_FILE` / `SDW_COORD_TOKEN`），再
   `systemctl enable --now sdw-coord`；nginx 加
   `location /sdw-coord/ { proxy_pass http://127.0.0.1:8100/; }`。
5. 链路 nginx：`nginx/sdw-links.site → /etc/nginx/sites-enabled/`，
   `nginx/sdw-links.conf → /etc/nginx/conf.d/sdw-links-map.conf`，
   `nginx -t && nginx -s reload`。
6. `sdw-link sync` 一次性迁移已有链路。

`sdw-relay`（443 上的 SNI 分流器）沿用 v1 部署的静态二进制，
它只做 TCP 透传，不解密。

## 实测记录

- 2026-12-11 生产机（Win11，家宽 NAT）→ Linux 桌面：
  `p2p_probe` 连接 **45 ms**，路径 `relay:https://relay.example.com/`（去掉
  Tailscale/网桥地址后），HTTP 200；同一张 ticket 走 Tailscale 直连 58 ms。
- 2026-12-11 Android 模拟器（移动网络）：配对码 → 协调服务 → P2P（relay）
  12 秒内连上，配对成功，UI 打开，SSE 显示「实时」。
- 2026-12-11 同一模拟器，桌面 `SDW_P2P=0`：P2P 12 秒超时 → 自动回退
  `https://sdw-x8ay9jutk7.example.com/`，UI 正常打开（nginx 终止 TLS）。
- 中转端到端自检：`probe_ok=true`，45–113 ms（nginx → frps → frpc → 本机）。
- Windows 桌面端（Win11 生产机，中文主机名「初霁」）自检 `probe_ok=true` 553 ms；
  P2P 端点拿到 relay + 局域网地址（`ip:192.168.110.38`）。
- Win10 22H2 安装包全量验收 PASS（`10b12e40…`，commit `af706a6`）：安装/启动/托盘/更新/
  覆盖安装/卸载/自签 CA/HTTPS 全绿。

## 已知限制

- 打洞成功率取决于两端 NAT（对称 NAT/运营商级 NAT 大多会落到 relay）。
- iroh relay 没有开 QUIC address discovery（UDP 7842 未放行），不影响中继，
  只影响一部分打洞成功率。
- 中转链路域名是 `sdw-<id>.example.com`；要换成 `*.sdw.example.com`
  需要额外签发该通配证书（DNS-01）。
- 同一台机器不要同时跑两个开中转/P2P 的实例：它们共用 machine.id 和 P2P 私钥，
  会抢同一条链路/同一个 EndpointId。
