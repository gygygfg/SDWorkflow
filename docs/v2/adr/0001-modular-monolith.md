# ADR-0001：模块化单体

- 状态：接受
- 日期：2026-12-06

## 背景

v1 的 `sdwd` 是单 crate 平铺模块，`server.rs` 超过 1.4 万行，HTTP、DTO、业务、SQL、测试混在一起。单机桌面产品不需要微服务，但需要清晰边界。

## 决策

采用模块化单体：

```text
sdwd → sdw-tools → sdw-app → sdw-domain
sdw-store / sdw-adapters 实现 sdw-app 的端口
sdw-contract 只依赖 serde + domain 类型
```

- 不做微服务、不引入 MQ/ORM/DI 框架。
- 只有 `sdwd` 依赖 axum，只有 `sdw-store` 依赖 rusqlite。
- 用 `scripts/check-arch.sh` 和路由对账测试守住边界。

## 后果

- 多 crate 编译和依赖管理成本可控。
- 领域层可单测、可复用。
- 后续拆出独立二进制/服务时，端口和契约已经就位。
