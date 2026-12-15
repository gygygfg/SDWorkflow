# UnlimitedSVG（ComfyUI 自定义节点）

来源：https://github.com/jtydhr88/ComfyUI-UnlimitedSVG
上游 commit：`57784b1a1717bb9ed30959dd6fbf716a60faa065`（2026-12-01）
许可：MIT（见同目录 `LICENSE`）

本项目只做两件事：

1. 原样保留节点源码（`__init__.py` / `nodes.py` / `unlimited_svg.py` / `deepencoder.py`）；
2. 在 ComfyUI 启动前把它同步到 `ComfyUI/custom_nodes/sdw_unlimited_svg`。

节点把 Unlimited-SVG 权重当 ComfyUI 的 text encoder 加载，并使用 ComfyUI 0.46 自带的
SVG 类型与 `SaveSVGNode`。模型文件由 `config/models.lock.yaml` 的 `unlimited-svg-comfy`
下载到 `models/text_encoders/unlimited_svg.safetensors`。
