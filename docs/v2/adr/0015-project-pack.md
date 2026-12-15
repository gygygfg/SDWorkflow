# ADR-0015：工程打包为 `.sdwpack` zip

- 状态：接受
- 日期：2026-12-07

## 背景

用户需要把工程带走/备份。v1 的 pack 逻辑和归档、恢复、平台耦合。v2 先把“生成一个自包含 zip”做清楚。

## 决策

- `POST /projects/:id/packs` 生成 zip：
  - `manifest.json`：工程、素材元数据、当前时间轴；
  - `assets/<asset_id>.<ext>`：素材原始字节。
- 产物落在 `$SDW_HOME/packs/<project_id>/<pack_id>.zip`，记录 `project_pack`。
- 记录 `sha256` 和大小；下载走 `/packs/:id/file`。
- 打包是用户显式操作；不改变工程状态，不自动归档。
- 旧 `.sdwpack` 导入/恢复暂不做，后续单独实现。

## 后果

- 打包输出可校验、可下载、可备份。
- 素材文件缺失时打包失败并报具体素材，不生成半成品记录。
- 大工程目前一次性读入内存，后续需要改成流式写入。
