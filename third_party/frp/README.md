# frp 客户端（Windows）

- 版本：frp v0.68.0（下载地址：<https://github.com/fatedier/frp/releases/download/v0.68.0/frp_0.68.0_windows_amd64.zip>）
- 来源：官方发布包中的 `frpc.exe`，随安装包放到 `SDWorkflow.exe` 同目录。

为什么随包走：手机在纯公网访问时，Windows 侧要用 frpc 把公网入口（跳板机上的
`127.0.0.1:556x`）反向隧道到本机 `127.0.0.1:18466`。`sdwd` 会按
`SDW_FRPC` → `$SDW_HOME/bin` → exe 同目录 → `PATH` 的顺序查找 `frpc.exe`，
找到后同步到 `$SDW_HOME/bin` 再托管进程（崩溃自动拉起），避免升级时被运行中的文件锁住。

降低 Windows Defender 误报的做法：

1. 构建脚本在把 `frpc.exe` 装进 NSIS 前，用与 `SDWorkflow.exe`/`sdwd.exe`
   相同的代码签名证书做 Authenticode 签名，并立即用 `osslsigncode verify` 校验证书链和签名。
2. 打包自检要求安装包里存在已签名的 `frpc.exe`；Windows 真机验收还要求安装后的
   `frpc.exe` 是 `Valid` 签名且 `frpc.exe --version` 能正常启动。
3. 面向陌生 Windows 机器发布时必须使用公共 CA 签发的 Code Signing 证书并启用
   RFC3161 时间戳；仓库自签测试证书只能验证流水线，不能替代发布者信誉。
4. 如果公共 CA 签名后的正式版本仍被 Defender 误报，应向 Microsoft 提交样本复核，
   不要通过改名、加壳、混淆或关闭安全软件规避。

升级 frp 时两件事要一起做：
1. 换成同版本的 `frps`（`/usr/local/bin/frps`）；
2. 替换本目录的 `frpc.exe`、更新 `scripts/windows/build-windows.sh` 的 `FRPC_VERSION`，
   并重新打包签名安装包。
