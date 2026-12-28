# 自动更新

- 状态：已实现（客户端 + 清单 + Ed25519 验签 + Windows 静默安装）
- 生产发布仍应使用真实代码签名证书（见 `packaging.md`）、可访问的 HTTPS 更新源；
  安装包 Authenticode 校验已接入（`WinVerifyTrust`）；自签/私有证书分发时必须固定
  发布清单的 `signer_sha256`（发布脚本自动写入）或客户端
  `SDW_UPDATE_SIGNER_SHA256`

## 目标

- 用户点一下就能从旧版本升到新版本，不用手动下载/覆盖安装。
- 更新包在安装前必须完整校验：大小、SHA-256、清单签名。
- 默认安全：只接受 HTTPS；`http://` 必须显式开启（局域网/测试）。
- 更新源地址由 **`.env` / 环境变量** 决定，API 请求体不能指定 URL，避免被当成任意下载器。
- 更新源默认关闭；在 `.env` 设置 `SDW_UPDATE_URL`（及验签公钥 `SDW_UPDATE_PUBKEY`）后启用。
  显式 `SDW_UPDATE_URL=`（空）关闭自动更新。

非目标：增量更新、灰度、多通道、回滚、后台静默强更。第一版只做“检查 → 下载 → 校验 → 启动安装器”。

## 清单格式

```json
{
  "version": "2.0.0-alpha.2+sdworkflow.a1b2c3d4",
  "url": "https://updates.example.com/SDWorkflow-2.0.0-alpha.2-a1b2c3d4-setup.exe",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "size": 3641428,
  "signer_sha256": "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
  "notes": "修复……",
  "published_at": "2026-12-07T00:00:00Z",
  "mobile": {
    "version": "2.0.0-alpha.2+sdworkflow.a1b2c3d4",
    "url": "https://updates.example.com/SDWorkflow-2.0.0-alpha.2-a1b2c3d4.apk",
    "sha256": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
    "size": 43000000
  }
}
```

- `version`：semver，必须严格大于当前版本才会显示“可更新”。
- `url`：`https://`、`file:`、本机绝对路径、UNC（`\\server\share\...`）；`http://`
  需要 `SDW_UPDATE_ALLOW_HTTP=1`。
- `sha256`：64 位十六进制，安装包必须完全匹配。
- `size`：必填，必须 >0 且不超过 512 MB。
- `signer_sha256`：可选，签名证书叶子 SHA-256（64 位十六进制）。发布脚本会自动写入
  当前安装包的签名指纹；用于在系统不信任自签证书链时做固定指纹校验。
- `notes` / `published_at`：可选，只用于展示。
- `mobile`：可选，Android 安装包信息；`version` 必须与顶层桌面端版本一致。
  Android `versionName`、客户端内嵌版本和安装包文件名复用同一个 `SDW_VERSION`，
  不再提供独立的移动端版本号覆盖。

清单本身不受 `size` 限制之外的约束，最大 64 KB。

## 清单签名

配置了 `SDW_UPDATE_PUBKEY`（Ed25519，64 位十六进制）时启用验签：更新器会拉取
`<清单地址>.sig`（base64 或 64 字节裸签名）并验证清单原始字节。
公钥和更新地址都写在 `.env` 中（不要提交）；没有显式公钥时只校验 SHA-256。

发布机生成密钥（私钥不要进仓库、不要放安装包）：

```bash
openssl genpkey -algorithm ed25519 -out update-key.pem
openssl pkey -in update-key.pem -pubout -outform DER \
  | tail -c 32 | xxd -p -c 64        # 这就是 SDW_UPDATE_PUBKEY
```

签名：

```bash
scripts/update/sign-manifest.sh /path/to/manifest.json
# 生成 manifest.json.sig
```

没有公钥时仍然校验 SHA-256，但无法防住“更新源被完全替换”的情况；
生产必须保持 `.env` 中的更新地址与公钥可用。

## 环境变量

| 变量 | 默认 | 说明 |
|---|---|---|
| `SDW_UPDATE_URL` | 空（`.env` 配置） | 清单地址；未配置或**设为空**表示关闭 |
| `SDW_UPDATE_PUBKEY` | 空（`.env` 配置） | 清单 Ed25519 公钥（hex）；设置后强制验签 |
| `SDW_UPDATE_ALLOW_HTTP` | `0` | 允许 `http://` 更新源，仅限内网/测试 |
| `SDW_UPDATE_SIGNER_SHA256` | 空 | 固定签名证书 SHA-256 指纹；设置后只接受该证书签的安装包 |
| `SDW_UPDATE_ALLOW_UNSIGNED` | `0` | 仅测试：放行未签名安装包；不能进打包产物（打包脚本会拦截） |

源码不内置任何域名或更新地址；`sdwd` 启动时加载 cwd 或 exe 同目录的 `.env`，
打包脚本会把 `SDW_UPDATE_URL` / `SDW_UPDATE_PUBKEY` 等运行时变量写进安装包 `.env`；
配置了代码签名证书且未显式提供 `SDW_UPDATE_SIGNER_SHA256` 时，会从证书自动提取叶子
SHA-256 写入安装包，保证自签安装包能校验后续更新。

## 版本号

打包脚本给版本追加 semver build metadata：

```text
2.0.0-alpha.1+sdworkflow.a1b2c3d4
                └ 项目名   └ 打包时间哈希
```

- 时间哈希 = `sha256("SDWorkflow <UTC 打包时间>")` 前 8 位；版本号里不再重复写时间，
  打包时间记录在 `dist/installers/BUILD.txt` 的 `build_stamp`；
- `SDW_BUILD_STAMP` 可固定打包时间（可复现构建）；
- 打包脚本只算一次，导出 `SDW_VERSION` 给 build.rs（exe 自报版本）、NSIS
  （文件名/资源版本/DisplayVersion）和更新清单，三者必须一致；
- 更新判定：基础版本更高，或基础版本相同但 build metadata 不同，都算可更新，
  因此下一次打包（哈希变化）能被旧客户端识别；哈希本身不参与大小比较；
- 同一基础版本下，客户端还会忽略 `published_at` 早于当前二进制构建时间的旧清单，
  避免更新站点未发布新包时把历史构建误报成「新版本」。

## 客户端

### CLI

```bash
# 检查（输出 JSON；网络/验签失败退出码 1）
sdwd update check

# 下载 + 校验，但不启动安装器（跨平台，可用于预检/镜像）
sdwd update apply --dry-run

# 下载 + 校验 + 启动安装器（Windows）
sdwd update apply
```

`update check` 输出：

```json
{
  "current_version": "2.0.0-alpha.1",
  "configured": true,
  "available": true,
  "latest_version": "2.0.0-alpha.2",
  "notes": "…",
  "checked_at_ms": 1796621122029
}
```

### HTTP API

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/update/status` | 最近一次缓存状态；不联网 |
| POST | `/api/v1/update/check` | 拉清单并更新缓存 |
| POST | `/api/v1/update/apply?target=desktop` | 重新检查、下载、校验并启动桌面安装器（默认） |
| POST | `/api/v1/update/apply?target=mobile` | 校验移动端 APK 信息；由手机端自行下载安装 |

全部需要鉴权（与其它业务接口一致）。请求体为空，不接受 URL/版本参数。
已配对移动端可以触发桌面端更新，也可以拉取自身 APK 信息；桌面端只提供桌面端更新入口。

### UI

“配置 → 更新”面板：桌面端只显示桌面端更新；Android 端显示“更新桌面端”和
“更新移动端”，可分别更新电脑和手机自身，两个目标各自维护下载/安装状态：一个在
“下载中…”或“安装中…”时不会禁用另一个，两个更新请求可以同时进行，也可以先后更新；
两项目标都有更新时 Android 端额外显示「一键更新所有」，同时触发两个独立更新请求，全部忙时
按钮禁用并显示“更新中…”/“安装中…”。
只有显式 `SDW_UPDATE_URL=` 关闭时才显示提示，不报错。点击更新后按钮先显示“下载中…”，
安装器启动后保持“安装中…”并禁用该目标按钮，直到应用被新版本替换或重启；请求结束不会
退回“更新桌面端/更新移动端”的下载按钮。

Android 端安装已校验 APK 时使用系统的 `PackageInstaller` Session（不再用隐式
`ACTION_VIEW`/FileProvider，避免 OEM 把安装意图转交给没有安装权限的文件管理器/应用商店）。
启动安装前会检查 Android 8+ 的“安装未知应用”特殊权限：未授权时直接打开本应用的授权页并
记住待安装包，用户授权返回后自动继续安装；已授权时直接提交安装会话并拉起系统确认界面。

## 安全边界

- URL 协议白名单，防止把更新器变成任意协议下载器。
- 清单最大 64 KB，安装包最大 512 MB，边读边限制。
- 大小 + SHA-256 必查；配置公钥时清单必验签。
- 安装包先写 `.part`，校验失败删除，不会留下半截文件。
- Windows 安装前必须通过 Authenticode（`WinVerifyTrust`）：
  - 未签名/签名损坏/证书链不受信任且没有可信指纹 → 默认拒绝，不会启动安装器；
  - 配置 `SDW_UPDATE_SIGNER_SHA256`，或清单提供 `signer_sha256` 时证书指纹必须完全匹配；
  - 撤销检查用 `WTD_REVOKE_NONE`（离线机器访问不到 CRL 不能让更新失败），
    证书链和摘要仍由系统校验；
  - 自签证书链报「证书链不受信任」（`0x800B0109` / `0x800B010A`）且已固定指纹时，
    走不依赖系统根证书的完整校验：验证 PKCS#7 签名、PE 摘要、证书有效期与 Code Signing
    EKU，再比对叶子证书 SHA-256；未签名、摘要被改或指纹不符仍然拒绝。旧版客户端如果
    还没有这段固定指纹离线校验逻辑，首次需要手动安装一次新版安装包，之后才能自动更新；
  - 只有测试环境显式 `SDW_UPDATE_ALLOW_UNSIGNED=1` 才放行未签名包，并写
    `update_unsigned_allowed` 日志；打包脚本检测到该开关会拒绝打包。
- `apply --dry-run` 会报告 `signature`（valid/unsigned），配置指纹时同样校验。
- 安装器 `/S` 启动前由安装器自己关闭运行中的实例（见 `packaging.md`）。

## 发布步骤

默认由一键打包脚本自动发布：

1. 在仓库 `.env` 配置更新地址与公钥（`SDW_UPDATE_URL_BASE`，或含 `/manifest.json`
   的 `SDW_UPDATE_URL`；以及 `SDW_UPDATE_PUBKEY`）、代码签名证书
   （`SDW_CODESIGN_PFX` 或 `SDW_CODESIGN_CERT` + `SDW_CODESIGN_KEY`）、清单签名密钥
   （`SDW_UPDATE_SIGNING_KEY` / `SDW_UPDATE_PUBKEY_FILE`）。发布站点目录可用
   `SDW_UPDATE_SITE` 指定，默认 `/srv/sdw-update`。
2. 执行 `scripts/build-installers.sh --notes "…"`。脚本构建并签名 Windows 安装包与
   Android APK（版本已带打包时间哈希），把版本/哈希/校验和写入
   `dist/installers/BUILD.txt` 与 `SHA256SUMS.txt`，随后自动调用
   `scripts/update/publish.sh` 并把 APK 写入清单的 `mobile` 字段。
3. `publish.sh` 先强制校验安装包 Authenticode 证书链与叶子证书指纹，再计算
   `sha256`/`size`、写入 `signer_sha256`，用 Ed25519 私钥签清单并用公钥回验；
   校验通过后才写入站点的 `releases/<version>/` 和稳定入口，成功后
   `BUILD.txt` 追加 `published: true`。
4. 只打包不发布加 `--no-publish`；需要手动补发时执行
   `scripts/update/publish.sh dist/installers/SDWorkflow-setup.exe --notes "…"`。
5. 打包环境从 `.env` 读取 `SDW_UPDATE_URL` / `SDW_UPDATE_PUBKEY` 写入安装包 `.env`；
   自建镜像改这两个变量即可。

分发服务（systemd + 跳板机 nginx + ssh -R + DNS）的部署与回滚见
[`scripts/update/README.md`](../../scripts/update/README.md)。

## 验收

- 单元测试：版本比较（含 build metadata 先后）、清单字段、协议白名单、缺签名/坏签名、
  大小/哈希不符、路径穿越、`.part` 清理、`.env`/环境变量配置。
- 分发链路：`curl <SDW_UPDATE_URL>`、本机 `sdwd update check` 与 `update apply --dry-run`
  通过；Win10/Win11 安装包从同目录 `.env` 读取更新源与公钥，
  `current_version` 与安装包版本一致（验收对公网 DNS/TLS 抖动重试 3 次）。
- Windows 真机（ebk）：UNC 清单 + Ed25519 签名 → `update check` 发现 9.9.9 →
  `update apply --dry-run` 下载并校验 → 缺签名/错误 SHA-256/明文 http 全部被拒；
  未签名安装包默认被拒且不启动安装器；测试证书签名的安装包指纹匹配、
  `signature=valid` 并静默安装成功；错误指纹被拒。
- 本地 Linux：同样的清单/签名/下载流程已在 `cargo test` 与 CLI 手测覆盖。

## 限制

- 只有 Windows 支持自动启动安装器；其它平台可用 `--dry-run` 校验。
- 没有增量包、没有回滚、没有灰度发布。
- 更新源不可用时不影响主功能，只在面板/CLI 报错。
