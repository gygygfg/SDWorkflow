# 3D 白模（v2）

白模只做空间模板：体块、站位、机位、灯光，不做美术，不生成最终画面。

## 场景格式

```json
{
  "version": 1,
  "camera": { "position": [5, 4, 8], "target": [0, 1, 0], "fov": 45 },
  "objects": [
    {
      "id": "hero",
      "type": "box",
      "position": [-1.2, 0.9, 0],
      "rotation": [0, 15, 0],
      "size": [0.8, 1.8, 0.6],
      "color": "#d7dde5",
      "name": "主体"
    }
  ],
  "lights": [{ "position": [6, 10, 6], "intensity": 1.4 }],
  "anim": {
    "fps": 24,
    "keys": [
      { "time_s": 0, "position": [5, 4, 8], "target": [0, 1, 0], "fov": 45 },
      { "time_s": 3, "position": [3.2, 2.4, 5.4], "target": [0, 1, 0], "fov": 45 }
    ]
  }
}
```

- `type`：`box` / `plane` / `cylinder`
- `rotation` 单位是角度；`color` 只能是 `#rrggbb`
- `plane` 用 `size[0]` 和 `size[2]` 作为长宽，`size[1]` 仅为占位

## 校验

- `version` 必须为 1
- 对象最多 200，灯光最多 8
- 对象 id 非空且唯一，最长 64
- 坐标/角度有限且 ≤ ±10000；`size` 为正数且 ≤ 1000
- 相机 fov 10–120，位置不能与看向点重合
- `anim`：fps 1–60，关键帧 ≤120，`time_s` 严格递增，每帧 fov 10–120

## 存储与并发

- 每个工程一份场景，存在 `blockout_scene` 表
- `PUT` 带 `expected_revision`：新建传 0，更新必须等于当前 revision，冲突返回 409
- 保存成功 revision +1，并发布 `blockout` 事件

## AI 生成

`POST /api/v1/jobs`：

```json
{
  "project_id": "...",
  "kind": "text",
  "input": {
    "prompt": "两个人隔着长桌对峙，低机位，左侧一扇窗",
    "format": "blockout",
    "max_objects": 20
  }
}
```

- 走 `models/text`（实测用 `deepseek-chat`）
- 输出上限 8192 token；每次调用单独走花费确认/记账
- 解析时去代码块、取 JSON 对象、归一化常见偏差，再跑 domain 严格校验
- 不合法时带错误和上次输出重修一次；两次都失败则作业失败
- 结果 `{scene, attempts, model, usage}`，不会自动保存
- 前端「AI 生成白模」→「应用 AI 场景」→「保存白模」

### 实测记录

- 环境：本地测试工程 + `fixtures/v2/one.png`，模型 `deepseek-chat`
- 结果：`attempts=1`，15 个对象，366 prompt / 1050 completion tokens
- 保存后 revision 1，GET 往返对象数一致
- 未使用演练/占位：场景由真实模型生成并校验

## 出图

- 浏览器端 three.js 渲染，不依赖服务端 GPU
- 分辨率：1280×720 / 1920×1080 / 1024×1024
- 通道：
  - RGB：正常白模视图（含网格/边线）
  - 深度：`MeshDepthMaterial`，黑底
  - 法线：`MeshNormalMaterial`，黑底
- 模式：
  - 当前视角：一张
  - 运镜关键帧：每个 `anim.keys` 一张
  - 运镜序列：按 6/12/24 fps 采样，最多 72 张（超长抽稀）
- 关键帧之间对 position/target/fov 线性插值；时间轴可播放/拖拽预览
- 出图走素材上传接口入库，标签：
  `origin=blockout`、`blockout_channel`、`blockout_anim`、
  `blockout_key_index` / `blockout_frame_index`、`blockout_time_ms`、
  `blockout_revision`
- 出图后自动刷新素材库，可直接作为图像/视频生成的首帧或参考图

## 运镜序列 → 视频

「运镜序列」导出完成后，面板会出现「合成视频（N 帧 / x.xs）」：

1. 前端把已入库的帧按顺序（`blockout_frame_index`）提交给
   `POST /api/v1/projects/:id/blockout/video`
2. 服务端用本地 `ffmpeg` 以 `fps` 合成 H.264 MP4，每帧等长 `1000/fps` 毫秒
3. 合成结果作为普通 `video` 素材入库，并打 `origin=blockout`、
   `blockout_anim=sequence`、`blockout_channel`、`blockout_fps`、
   `blockout_frames`、`blockout_duration_ms`、`blockout_revision` 标签
4. 面板直接内嵌预览；素材库里可以把这段视频拖进时间轴，再走正式导出

限制：2–240 帧、fps 1–60、宽高 64–3840 且为偶数、只能在同一个工程内取帧。
超过 72 帧会被抽稀；合成帧率按实际帧间隔反推（四舍五入到整数），避免视频变速。
相同帧序 + 相同参数会命中 SHA-256 去重，复用已有视频素材。

## 界面

「白模」页：JSON 编辑 + three.js 只读预览，可旋转/缩放；有「载入模板」「清空」「格式化」。

## 还没做

- AI 一句话生成场景（需要接文本模型 + 严格 JSON 修复）
- RGB / Depth / Normal / Canny 渲染通道、运镜序列与首尾帧导出
- 场景编辑器（拖拽/变换 gizmo）
