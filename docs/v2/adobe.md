# Adobe 工程（PS / PR / AN）

v2 增加了 Adobe 工程文件的打开、编辑与保存：

| 软件 | 扩展名 | 打开 | 在 SDWorkflow 里编辑 | 保存 |
| --- | --- | --- | --- | --- |
| Photoshop | `.psd` | 原生解析图层（名字/可见/不透明度/混合模式） | P 图：图层增删、画笔、调色、文字 | **原生写回 `.psd`**（分层） |
| Premiere Pro | `.prproj` | 原生读取（gzip XML 对象图）序列/轨道/片段/媒体路径 | 导入成新分支，在剪辑里改结构、时长、轨道 | **导出 FCP7 XML + EDL**（Premiere / DaVinci 直接导入） |
| Animate | `.fla` / `.xfl` | 原生读取 XFL（zip）：舞台、图层、位图帧 | 导入成时间轴分支；改完再导出 | **原生写回 `.fla`**（位图逐帧） |

## 入口

- 「文件」页 → **打开 Adobe 工程**；
- 任意位置把 `.psd` / `.fla` / `.xfl` / `.prproj` 拖进窗口；
- 素材栏「导入素材」选到 Adobe 工程时也会转到打开对话框（不会当普通素材吞掉）；
- 「导出」页 → **Adobe 工程**：Premiere 交换包 / Animate `.fla`；
- P 图工具栏 → **保存 PSD**（或菜单「文件 → 保存为 PSD…」）。

打开对话框会先展示解析结果（尺寸、图层数、序列/片段数、警告），再选择：

- PSD →「在 P 图中编辑」；
- PR/FLA →「导入为新分支」。

## 格式细节与限制

### PSD

- 支持 8 位 RGB / 灰度、RLE 或未压缩；16/32 位、CMYK、ZIP 压缩的 PSD 会明确报错。
- 图层组会打平；文字层、调整层、智能对象没有像素，会被跳过并列入警告。
- 剪贴蒙版按普通图层导入（不做蒙版裁剪）。
- 写出的 PSD 为 8 位 RGBA、RLE 压缩、带合并图，Photoshop 可直接打开。
  文字是栅格化图层，回到 PS 里不是可编辑文本。
- 单次最多 120 层、画布 ≤ 8192px；接口请求体上限 64MB，P 图保存时前端会先检查。

### Premiere（`.prproj`）

- `.prproj` 是 gzip 的 `PremiereData` XML 对象图，Adobe 没有公开规范；
  本实现只提取「序列 → 轨道 → 片段 → 媒体路径/入点」。
- 特效、转场、多机位、嵌套序列、调色不解析；会写入 warnings，不假装已支持。
- 导入时按媒体文件名（去扩展名）自动绑定素材库里的同名素材；
  没绑定的片段保留轨道、位置和时长，`asset_id` 为空。
- **保存不写原生 `.prproj`**：原生工程格式没有可靠规范，写出来无法用 Premiere 验证。
  保存路径是 Premiere 官方支持的 **Final Cut Pro 7 XML** + 通用 **CMX3600 EDL**，
  连同媒体文件打成一个 zip。导入时 Premiere 用「文件 → 导入 → premiere.xml」，
  素材离线时右键链接到包里的 `media/`。

### Animate（`.fla`）

- `.fla`（CS6+）是含 `DOMDocument.xml` 与 `LIBRARY/` 的 zip；读写都按 XFL 结构。
- 只支持位图图层与逐帧摆放；矢量图形、元件（symbol）、声音会跳过并列入警告。
- 导入：每个图层按重叠关系拆成视频轨（同一帧里的多个位图会落到并行轨道），
  位图同时作为素材入库。
- 导出：当前分支每个视频轨道一层，每个片段一张位图（视频取首帧），
  字幕/音频不写入（Animate 声音需要单独导入）。

## 素材拖放

- 图片/视频/音频/文本：拖进窗口任意位置即导入当前工程；
- `.psd/.fla/.xfl/.prproj`：拖进窗口打开「Adobe 工程」对话框；
- 时间轴仍支持把素材从左侧拖到轨道。

## 接口

```text
POST /api/v1/projects/:id/adobe/open?filename=…      # 上传并解析
POST /api/v1/projects/:id/adobe/psd                  # 图层(JSON+base64 PNG) → PSD 素材
POST /api/v1/projects/:id/adobe/fla                  # 当前分支 → .fla 素材
POST /api/v1/projects/:id/adobe/premiere             # 当前分支 → XML+EDL+媒体 zip 素材
GET  /api/v1/adobe/assets/:id/document               # 重新解析已入库工程
GET  /api/v1/adobe/assets/:id/psd/layer?index=…      # 单层 PNG
GET  /api/v1/adobe/assets/:id/psd/preview?w=…        # 合成预览 PNG
POST /api/v1/adobe/assets/:id/import                 # PR/FLA → 新分支
GET  /api/v1/adobe/assets/:id/download?filename=…    # 带原文件名的下载
```

解析/编码全部在本地完成（`sdw-adapters::adobe`），不联网、不调用 Adobe 程序。
prproj 解压后上限 256MB、FLA 解包后上限 256MB、导出媒体上限 512MB。

## 验证状态（重要）

- PSD：用独立的 `psd-tools`（Python）打开本工具写出的 PSD，尺寸、图层名、
  不透明度、合成像素均正确；同时用 psd-tools 仓库的真实 PSD 样本验证了解析。
- FLA：zip/XFL 结构可往返；**没有在 Adobe Animate 里实测**（本机/验收机未安装）。
- PR：用真实 `.prproj` 样本 + 合成样本验证了序列/轨道/片段解析；导出的 FCP7 XML
  按公开规范生成，**没有在 Premiere / DaVinci 里实测**。
- 需要在有 Adobe 应用的机器上做一次人工验收：PS 打开 PSD、PR 导入 XML、
  AN 打开 FLA。未验证前不要把这些导出说成「已在 Adobe 中确认可用」。
