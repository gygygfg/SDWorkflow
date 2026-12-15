# ADR-0016：时间轴导出走 ffmpeg 适配器

- 状态：接受
- 日期：2026-12-07

## 背景

导出是编辑闭环的最后一段。v1 把 ffmpeg 命令、转场、预览、导出记录混在一起。v2 先做最小可验证合成。

## 决策

- `VideoComposer` 端口：输入 `ComposeSpec`（画布/fps/clips），输出 `(rel_path,size,sha256)`。
- `FfmpegComposer` 实现：
  - 图片：`-loop 1 -t duration`
  - 视频：`-t duration`
  - 统一 scale + pad 到画布尺寸
  - concat 后编码 H.264 / yuv420p / faststart
- 只取第一条视频轨道，按 clip 顺序拼接；当前不含音频、字幕、转场。
- 记录写入 `project_export`，下载为 `video/mp4`。
- ffmpeg 缺失/失败返回明确错误，不生成假文件。

## 后果

- 编辑闭环可以跑通“素材 → 时间轴 → MP4”。
- 后续音频/字幕/转场只需扩展 `ComposeSpec` 和 filter graph，不改 HTTP/UI 契约。
- 大工程目前同步合成；后续需要任务化/进度事件。
