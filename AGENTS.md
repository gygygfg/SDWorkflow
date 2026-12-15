# AGENTS.md

本文件的规则优先于一般性的“先跑通再说”。违反前先问用户。

## 硬性规则：演练 / 占位产物只允许存在于测试环境

- `SDW_REHEARSAL`、`SDW_STUB_RENDER`、`sdwd serve --rehearsal` / `--rehearsal-force`、
  作业输入 `"rehearsal": true`，**只能用于本地或测试环境的流程验证**。
- **生产安装包与默认启动必须保持关闭**，仍使用 `config/models.yaml`、工作流模板里的
  原模型真实生成。打包产物里不能出现占位图/占位视频路径。
- 不允许把上述开关写进 `.env`、`.env.example`、安装脚本、快捷方式、NSIS 参数或默认配置。
  `scripts/windows/build-windows.sh` 检测到开关会以退出码 3 拒绝打包，不要绕过或删除该检查。
- 演练产物必须继续带 `rehearsal=true` 标记（作业结果、素材元数据、任务卡「演练」、
  状态栏「演练」）。禁止去掉标记把它伪装成真实生成。
- 缺权重时的模型降级只允许**同族、同角色**的更轻量化文件（INT4 → INT8/FP8 → FP16）；
  找不到就如实报缺或转演练，不得下载/伪造假权重，也不得改模板冒充原模型。
- 修改或放宽这条规则，必须先得到用户明确同意。

细节见 [docs/rehearsal.md](docs/rehearsal.md) 与 README「硬约束」。

## 工程归档 / 删除只能由用户操作

- Agent 不提供归档工程的工具（`app_create_pack` 已移除）；`app_delete_project` 只返回拒绝，
  不得改成可执行。
- 归档只在「文件」页由用户打包触发；**取消归档**、删除、恢复在「配置 → 工程」由用户点击。
- 以后新增工具时，不要把「把工程状态改成 archived / deleted」暴露给 Agent。

## 花费确认不能交给 Agent

- 花费金额只能由 `config/pricing.yaml` / 程序估价计算，Agent 不能传金额。
- `confirm` 不暴露在 Agent 工具 schema 里；超过阈值时由 `cost.rs` 挂起并弹窗，
  用户选择确认 / 改用本地 / 取消。不要改回“先 ask_user 问价格”。
- 子 Agent 的花费请求同样走这个网关，不能自己确认。

## 素材只增不改：生成即入库，之后都是标签

- 生成/导入结果一律先写 `asset` 行，体检不合格也要入库，用标签标 `quality` / `media`，不能直接丢弃。
- 审核、分类、回收站、缺失/损坏、已替代、当前版本、重画状态都用 `asset_label` 表达；标签可无限叠加，移除只写 `removed_at`。
- 重新生成是**新增版本**（新 asset 行 + 同一 `slot_id`），旧行保留并标 `superseded`；时间轴通过 `slotId` 解析当前版本，不能原地覆盖旧素材。
- 只有用户在回收站/配置里确认的「彻底删除」，或在**审阅页对「已打回」素材二次确认**的
  「彻底删除」，才删素材行和文件；Agent 没有这个入口。
- 缺失素材自动标 `media=missing`；云端重画必须先给程序估价并由用户确认，不能自动扣费。
- 素材是**工程级**的：任何分支都能导入/引用同一条素材。但「通用」= 都能用，**不是都能看见**：
  素材库默认只显示当前分支用过的 + 还没被任何分支用过的，「只在别的分支用过」的要手动展开；
  「未上场」= 当前分支没用过，且全工程都没上过。
- 阶段线（阶段划分画布）规则见 [docs/stage-timeline.md](docs/stage-timeline.md)：
  每条素材一段、长度=素材时长、段间留 6px 缝、点按真实时间比例落位，
  事件只来自生成/重生成/工具节点/审阅，不按标签猜、不把对话节点塞进去。

## 素材源评测与 key 只能「实测」和「用户自己粘贴」

- 素材源评测分数**只能**由 `sdwd sources bench` 产出（写 `SDW_HOME/state/sources-score.json`）。
  禁止手改这个文件，也禁止把估算数字写进文档、注释、界面或测试；手填没有意义，下次 bench 会覆盖。
- 逐站审计（每站一个独立进程 + 一份报告，最后汇总五节表）的入口是 **`sdwd crawl-audit`**
  （`crates/sdwd/src/sources/audit.rs`）；`scripts/crawl-audit.sh` 与 `scripts/_dbg-audit.sh`
  现在只是转发壳，**不要再往 shell 里加审计逻辑**（Windows 跑不了 bash 那套）。
- 未实测的站点必须在 spec 里标 `unverified: true`，评测表里单列「未实测」，
  **不得编造延迟、条数或结果**；这类站不进排名，界面只显示灰色「未实测」标记。
- API key 只能由用户自己粘贴（`sdwd sources keys set <ENV>` 或配置页），
  Agent 工具不得接受 key 参数、不得回显 key 明文（只说「有/没有 + 打码前缀」）。
  申请流程只做「生成文案 + 打开申请页 + 记录状态 + 粘贴后验证」这一步，
  不自动注册、不碰验证码；界面上也不提供粘贴 key 的输入框。

## 构建警告门禁：基线是 0，新增就是回归

`scripts/build-installers.sh` / `scripts/windows/build-windows.sh` 的构建输出必须零警告
（rustc 的 dead_code / unused / private_interfaces、vite 体积提示、makensis 都算）。
检查用 `scripts/check-warnings.sh`（`--quick` 跳过 Windows 交叉编译）：

```bash
scripts/check-warnings.sh          # 全查：Linux + Windows 交叉编译 + 前端，退出码 0/1
```

- **不要为了消警告改用 `#[allow(dead_code)]` 收工**：先判断是「真死代码」还是「只在单测里用」。
  - 真死（全仓无引用，含测试）→ 删；能删的全删，别留半截。
  - 只在 `#[cfg(test)]` 里用 → 给条目加 `#[cfg(test)]`（推到底，别删测试覆盖）。
  - serde 配置字段 / 接口请求字段（删了会改变解析或契约）→ 保留 + `#[allow(dead_code)]` + 一行中文理由。
- 平台专属代码用 `#[cfg]` 门控，而不是靠「非 Windows 目标上它是死代码」来提示：
  `winrt.rs` 里的原生能力、`provision_ui.rs` 里的进度窗口、`mirrors::miniconda_*` 都按
  `#[cfg(windows)]` / `#[cfg(any(windows, test))]` 标注。
- 已知保留项（**不要再尝试消掉**）：
  - Android 的 AGP 8.2.2 + Gradle 8.9 弃用汇总（升级 Gradle 9 时才处理，见 docs/android-apk.md）。
  - `vite` 单块体积：阈值已调到 900 kB 并拆出 react/three vendor 块（桌面端本地加载，没有下载成本）。

## 回归测试用复用脚本，不要临时手点

统一入口是 `sdwd selftest <目标>`（Linux/Windows 同一份实现，编排逻辑在
`crates/sdwd/src/selftest.rs`；老入口 `scripts/test-regression.sh` 仍在，但已降为等价转发壳）：

```bash
sdwd selftest timeline   # 时间轴：Agent 保存后界面真的刷新，旧状态不回写
sdwd selftest review     # 审阅台：返工中加载动画 / 未分组作业进任务页 / 新素材的组排最上面
sdwd selftest tags       # 初始标签：规则抽取 + asset_label/tag 两套落库
sdwd selftest sources    # 素材站：中文未映射跳过 + 风险标签/空结果面板
sdwd selftest crawlers   # 素材源：spec 静态校验 + 分数排序/未实测/去申请
sdwd selftest styles     # 风格卡/镜头卡：解析注入 + 工作流串联
sdwd selftest workflow   # 工作流：内置展开/条件/矩阵/首帧/讨论 + Agent 模板 + 界面运行
sdwd selftest upload     # 导入素材：字节上传（去重/真实格式/报错）+ 界面点击/拖放
sdwd selftest config     # 统一配置作用域 + 工作流分组
sdwd selftest pairqr     # 手机配对码：没有 CA 指纹时拒绝出码，有指纹时码里带指纹+https 地址
sdwd selftest p2p        # 公网 P2P：EndpointId / 内层 TLS / HTTP over iroh
sdwd selftest tela       # H3 视频引擎：参数映射 / 缺权重回退 ComfyUI / 内核安装参数
sdwd selftest all        # 全跑（先构建 ui/dist + target/release/sdwd）
```

- **无参数不是全跑**：`sdwd selftest`（无参/`--json`/`env`）是环境自检，输出 13 项 JSON，
  三个 Windows ps1 靠它做接口——别改。要全量回归必须显式写 `sdwd selftest all`。
- `timeline` / `review` / `sources` / `styles` / `config` / `crawlers` 的界面段走 `ui/playwright.config.ts` 的 **8802**
  测试实例，数据在独立 `SDW_HOME`，不会碰 8801 的演示/生产数据；
  用例在 `ui/tests/timeline-refresh.spec.ts`、`ui/tests/review-rework.spec.ts` 等。
- 刚构建过可以 `SKIP_BUILD=1 sdwd selftest all`（或 `sdwd selftest all --skip-build`），避免重复构建。
- `crawlers` 缺 `ui/node_modules` 或 `ui/dist` 时只跑 spec 静态校验、打印原因并返回 0
  （CI 不一定构建前端，不能因此判红）；其它目标缺依赖一律判红。
- **仍然需要 node/npx**：一半目标是 Playwright 浏览器 E2E（`npx playwright test …`），没有 Rust
  等价物。迁到 Rust 去掉的只是 shell 编排 + 跨平台重复，不是 node 依赖本身。
- 新增与这些链路相关的修复时，优先扩展这些目标和对应测试，不要只写一次性命令。
- 失败先看 `ui/test-results/` 和 Playwright 输出；服务端日志在 `config` 对应的 `SDW_HOME/logs`。
- **打包壳（WebView2）里的上传/拖放不在 `selftest upload` 覆盖范围内**：它需要 Windows + 真窗口，
  在 `scripts/windows/ebk-test.ps1` §6b（`webview2-cdp.ps1`：真手势点按钮 + 投放目标探针）里验；
  只跑导入可以用 `scripts/windows/ebk-upload-test.ps1`。改这两条链路时两边都要加断言。
