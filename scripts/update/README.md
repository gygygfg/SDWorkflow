# 自动更新分发

Windows 客户端的更新源来自仓库/安装包根目录的 `.env`（不进 git）：

```text
SDW_UPDATE_URL=https://updates.example.com/manifest.json
SDW_UPDATE_PUBKEY=<64位hex公钥>
```

清单用 Ed25519 验签；公钥来自 `.env` 的 `SDW_UPDATE_PUBKEY`。
`SDW_UPDATE_URL=`（显式空）或未配置时关闭自动更新。打包脚本会把这两个变量写进安装包 `.env`。

## 链路

```text
Windows 客户端
  └─► https://updates.example.com/manifest.json
        │ TLS（*.example.com，Cloudflare A 记录直连源站）
        ▼
      跳板机 203.0.113.10 :443  sdw-relay（SNI 路由）
        └─► 127.0.0.1:4443 nginx（updates.example.com）
              └─► 127.0.0.1:8110
                    ▲ ssh -R（ssh-tunnel.service 第 7 条转发）
                    │
  本机 sdw-update-dist.service（静态 HTTP，/srv/sdw-update）
```

- 跳板机只反代白名单路径（`/`、`/manifest.json[.sig]`、安装包、`/releases/...`），其它 404。
- 本机只监听 `127.0.0.1:8110`，不直接暴露公网；systemd 以 `DynamicUser` 只读运行。
- 版本目录按 `<version>/` 留档；`manifest.json` 永远指向最新一次发布。

## 首次部署

发布机（本机）需要 root：

```bash
# 1) 版本哈希签名密钥（只落在发布机，不进仓库/安装包）
mkdir -p /etc/sdw-update /srv/sdw-update/releases
openssl genpkey -algorithm ed25519 -out /etc/sdw-update/update-key.pem
chmod 600 /etc/sdw-update/update-key.pem
openssl pkey -in /etc/sdw-update/update-key.pem -pubout -out /etc/sdw-update/update-pubkey.pem
openssl pkey -in /etc/sdw-update/update-key.pem -pubout -outform DER \
  | tail -c 32 | xxd -p -c 64     # 写进 .env 的 SDW_UPDATE_PUBKEY

# 2) 本机静态分发
install -m 644 scripts/update/deploy/sdw-update-dist.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now sdw-update-dist

# 3) ssh -R 反向隧道（跳板机侧只绑 127.0.0.1）
#    在 ssh-tunnel.service 里加：
#    -R 127.0.0.1:8110:127.0.0.1:8110
systemctl daemon-reload && systemctl restart ssh-tunnel

# 4) 跳板机 nginx
#    从 .env 渲染 scripts/update/deploy/nginx-sdworkflow.conf 到 sites-enabled/example，
#    然后 nginx -t && systemctl reload nginx

# 5) DNS：updates.example.com A 203.0.113.10（DNS only，不走 Cloudflare 代理）
```

跳板机上可以用 `curl -fsS http://127.0.0.1:8110/health.txt` 确认隧道通。

## 发布

`scripts/build-installers.sh` 默认在 Windows 安装包完成后自动发布。需要：

- `SDW_UPDATE_URL_BASE`（或含 `/manifest.json` 的 `SDW_UPDATE_URL`）；
- 代码签名证书：`SDW_CODESIGN_PFX`，或 `SDW_CODESIGN_CERT` + `SDW_CODESIGN_KEY`；
- 清单签名密钥：`SDW_UPDATE_SIGNING_KEY`、`SDW_UPDATE_PUBKEY_FILE`；
- 发布站点目录：`SDW_UPDATE_SITE`（默认 `/srv/sdw-update`）。

常用命令：

```bash
scripts/build-installers.sh --notes "本次更新内容"
scripts/build-installers.sh --windows-only --skip-ui --notes "本次更新内容"
scripts/build-installers.sh --windows-only --skip-ui --no-publish   # 只打包不发布
```

也可以用 `SDW_UPDATE_NOTES` 设置默认发布说明。自动发布成功后会往
`dist/installers/BUILD.txt` 追加 `published: true`；发布失败则整个打包脚本以非零退出，
不会留下半发布的清单。

## 手动发布

```bash
scripts/update/publish.sh dist/installers/SDWorkflow-setup.exe \
  --notes "本次更新内容"
```

`publish.sh` 会：

1. 从同目录 `BUILD.txt` 或安装包文件名取版本（含 `+sdworkflow.<打包时间哈希>`）；
2. 强制校验安装包 Authenticode 签名/证书链并提取叶子证书指纹，配置
   `SDW_UPDATE_SIGNER_SHA256` 时要求一致；
3. 计算 `sha256` / `size`、写 `manifest.json`（含 `signer_sha256`）；
4. 传入 `--mobile-apk` 时用 `aapt` 校验 APK `versionName` 与桌面端 `VERSION` 完全一致；
5. 用 `/etc/sdw-update/update-key.pem` 签出 `manifest.json.sig`，并用公钥回验；
6. 全部校验通过后把安装包放进站点根和 `releases/<version>/`，并在替换稳定入口前用
   HTTP HEAD 自检公网清单入口、桌面安装包和移动端 APK；任一链接 404 会直接失败，
   旧清单保持不变。测试环境可用 `SDW_UPDATE_VERIFY_REMOTE=0` 跳过，正式发布不要关闭。
7. 自检通过后再依次替换 `manifest.json.sig` → `manifest.json`，并生成 `index.html`。

发布后自检：

```bash
curl -fsS https://updates.example.com/manifest.json
sdwd update check                 # 使用 .env 里的 SDW_UPDATE_URL
sdwd update apply --dry-run       # 下载 + 校验（不改动安装）
```

## 回滚

把 `releases/<旧版本>/manifest.json` 和 `.sig` 复制回站点根（覆盖同名文件）即可。
安装包不会删除，旧版本始终保留在 `releases/`。

## 安全

- 客户端只接受 `https://`、本地路径/UNC（测试）；`http://` 需显式 `SDW_UPDATE_ALLOW_HTTP=1`。
- 清单最大 64 KB，安装包最大 512 MB；大小和 SHA-256 必查。
- 配置公钥时强制验签：`manifest.json.sig` 必须能由 `SDW_UPDATE_PUBKEY` 验证。
- 私钥只在发布机 `/etc/sdw-update/update-key.pem`；仓库里只有公钥。
- 验签公钥只在显式设置 `SDW_UPDATE_PUBKEY` 时启用；要验签就写进 `.env`
  `SDW_UPDATE_PUBKEY`，测试未签名清单则保持为空。
