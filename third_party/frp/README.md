# frp 客户端（Windows）

- 版本：frp v0.72.0（与跳板机 frps 同版本，协议/配置格式必须一致）
- 来源：<https://github.com/fatedier/frp/releases/download/v0.72.0/frp_0.72.0_windows_amd64.zip>
- 只取 `frpc.exe`，随安装包放到 `SDWorkflow.exe` 同目录。

为什么随包走：手机在纯公网访问时，Windows 侧要用 frpc 把公网入口（bxsr 上的
`127.0.0.1:556x`）反向隧道到本机 `127.0.0.1:8444`。`sdwd` 启动/保存「公网中转」
链路包时会在 `SDWorkflow.exe` 同目录、`SDW_HOME/bin`、`PATH` 里找 `frpc.exe`，
找到就按链路包生成 `frpc.toml` 并托管进程（崩溃自动拉起）。

升级 frp 时两件事要一起做：
1. 换成同版本的 frps（`/usr/local/bin/frps`，见 `docs/relay.md`）；
2. 替换本目录的 `frpc.exe` 并重新打包安装包。
