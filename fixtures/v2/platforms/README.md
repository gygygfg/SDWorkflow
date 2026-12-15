# 平台解析器 fixture

这些 JSON **不是**真实账号抓包数据，也不能被界面当成真实作品展示。

- 来源：`legacy/crates/sdwd/src/platforms/works.rs`（v1）里各平台适配器读取的字段名，
  按同样结构手工构造。
- 用途：`sdw-app` / `sdw-domain` 的解析器单测，以及 `config/platforms.yaml`
  字段别名是否还对得上。
- 真实账号验收后，应换成脱敏过的真实响应样本，并保留来源与抓取时间。
- 文件里的 `_note` 字段解析器会忽略。
