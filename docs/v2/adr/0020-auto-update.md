# ADR-0020：自动更新用签名清单 + SHA-256，不做增量/灰度

- 状态：接受
- 日期：2026-12-07

## 背景

Windows 安装包已经可以覆盖安装，但用户仍要手动下载。要做自动更新，必须同时解决：
信任（下载的东西是谁给的）、完整性（有没有被换）、失败可见（网络/验签错误不能静默）。

## 决策

- 更新源是单一 JSON 清单，地址只从 `SDW_UPDATE_URL` 读取；API 请求体不接受 URL。
- 清单字段：`version`（semver）、`url`、`sha256`、`size`、`notes`、`published_at`。
- 协议白名单：`https://`、`file:`、本机绝对路径、UNC；`http://` 需要
  `SDW_UPDATE_ALLOW_HTTP=1`。清单里的下载 URL 同样受限。
- 完整性：清单最大 64 KB，安装包最大 512 MB；安装包大小和 SHA-256 必查。
- 信任：配置 `SDW_UPDATE_PUBKEY` 时，额外拉取 `<manifest>.sig`，用 Ed25519
  验证清单**原始字节**。私钥只存在发布机（`SDW_UPDATE_SIGNING_KEY`），
  安装包里只有公钥。没有公钥时仍校验 SHA-256，但生产必须配置公钥。
- 下载先写 `.part`，校验失败删除；成功后原子改名。
- Windows 上 `update apply` 启动 NSIS `/S`，安装器负责关闭运行中的实例；
  其它平台只支持 `--dry-run`（下载 + 校验）。
- 客户端入口：CLI `sdwd update check|apply`、HTTP
  `/api/v1/update/status|check|apply`、配置页“更新”面板。
- 不暴露给 Agent 工具：更新会执行下载的二进制，只允许用户/UI/CLI 触发。

## 后果

- 没有真实代码签名证书也能先上线更新能力；后续可在启动安装器前补
  `WinVerifyTrust` 强校验，不影响清单格式。
- 不支持增量包、灰度、回滚；发布就是整包替换。
- 清单签名对格式敏感：发布后不能再格式化 JSON，否则签名失效。
- 已有验收：Rust 单测覆盖版本/字段/协议/签名/哈希/`.part`；Windows VM 用 UNC
  清单 + 临时 Ed25519 密钥跑 `check` 与 `apply --dry-run`，并验证缺签名、
  错误 SHA-256、明文 http 被拒。
