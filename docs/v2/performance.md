# 性能与长稳

## 快速结论

本机（Linux / NVMe / release）在 **2 万素材、8 万有效标签、2 万作业、20 万事件、
1000 段时间轴** 的工程上：

| 场景 | p50 | p95 |
|---|---:|---:|
| 工程列表（50 条） | 0.08 ms | 0.13 ms |
| 素材首页（200 条） | 0.39 ms | 0.43 ms |
| 素材游标翻页（200 条） | 0.45 ms | 0.55 ms |
| 时间轴（1000 段） | 0.85 ms | 1.08 ms |
| 作业列表（200 条） | 0.43 ms | 0.58 ms |
| 诊断计数（全表 COUNT） | 6.5 ms | 7.1 ms |
| 素材标签（6 条） | 0.05 ms | 0.06 ms |
| 加标签（写） | 0.16 ms | 0.20 ms |
| 64 路并发混合读（1280 次） | 6.7 ms | 14.6 ms |

- 64 路并发总耗时约 1.9 s（~670 req/s），无失败请求。
- 15 秒混合写 soak（作业入队/领取/完成 + 标签增删 + 时间轴/诊断读）：
  约 2.9 万请求、**~1940 req/s**、p95 9.6 ms，RSS 16→17 MB，无泄漏迹象。
- 写 soak 后 `sdw.db` + WAL 约 72 MB；WAL 会被截到 16 MB 上限。

这些数字是回归基线，不是跑分；预算在测试里统一放宽（列表/时间轴/作业 80–150 ms，
并发 p95 400 ms，长稳 p95 250 ms），主要抓 N+1、缺索引、全表扫描、写放大。

## 运行

```bash
scripts/perf.sh                    # 默认 15 秒 soak
SDW_PERF_SOAK_SECS=60 scripts/perf.sh
SDW_PERF_SOAK_SECS=0 scripts/perf.sh   # 只跑延迟基准
```

测试是 `#[ignore]` 的，`cargo test --workspace` 不会跑，避免 CI 因 release 构建和
时间波动变红。必须用 `--release`，debug 的数字没有意义。

## 数据集

`crates/sdwd/tests/perf.rs` 用真实文件库（WAL）而不是内存库：

- 1 个大工程 + 49 个小工程；
- 2 万素材，每个 5 个标签（其中 1 个已移除）→ 10 万标签行；
- 2 万作业，覆盖 queued/running/succeeded/failed/cancelled；
- 20 万事件行；
- 1000 段时间轴 JSON。

覆盖的接口：`GET /projects`、`GET /projects/:id/assets`（首页 + 游标）、
`GET /projects/:id/timeline`、`GET /jobs`、`GET /diagnostics`、
`GET /assets/:id/labels`、系统标签写入（回收站/恢复）、`POST /jobs` / `claim` / `complete`。

## 已做的稳定性处理

- SQLite：`WAL + synchronous=NORMAL + busy_timeout 5s`；大表都有
  `(project_id, id)` / `(state, created_at, id)` / `(asset_id, id)` 索引。
- `journal_size_limit = 16MB`：导入大工程或长稳写压后，checkpoint 会截断 WAL，
  避免 WAL 文件长期占盘。
- 分页最大 200 条，游标按 id 前进，不会一次扫全表。
- 事件总线是 `broadcast(1024)`，没有订阅者时不积压。
- 请求 panic 转 JSON 500；日志 5MB×3 轮转；诊断只读。

## 已知边界

- 所有 SQLite 访问共用一个 `Mutex<Connection>`，且当前在 async handler 里同步执行。
  单机单用户足够；64 路并发 p95 仍在 15 ms 内。若以后做多用户/公网并发，需要改成
  连接池 + `spawn_blocking`。
- 诊断的 `COUNT(*)` 是全表扫描（20 万事件约 7 ms），只建议用户手动点开时调用。
- 上传大文件、ComfyUI/模型执行不在这个基准里，它们受外部进程限制。

## 后续

- 真机 Windows 上的大工程验证（VM 里拷一个 100 MB 级库，跑一遍列表/时间轴/诊断）。
- 长时间（小时级）挂机 + SSE 客户端在线时的内存曲线。
