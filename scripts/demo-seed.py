#!/usr/bin/env python3
"""给本机 UI 测试页灌一套演示数据（v2）。

数据全部通过正常 HTTP 接口写入；媒体用 ffmpeg 现场生成占位素材后再「导入」，
不是模型生成、不带演练标记，也不作为验收证据。用于调 UI 和测试逻辑。

  scripts/dev-8801.sh --seed
  # 或手动：
  python3 scripts/demo-seed.py --url http://127.0.0.1:8801 --home /tmp/opencode/sdw-ui-dev

默认会清掉同名工程「UI 测试 · 演示」再重建；--no-purge 时已有同名工程就跳过。
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from urllib.parse import quote

PROJECT_NAME = "UI 测试 · 演示"


class Api:
    def __init__(self, base: str):
        self.base = base.rstrip("/")

    def call(self, method: str, path: str, body=None, raw: bytes | None = None,
             content_type: str = "application/json"):
        data = raw
        headers = {}
        if body is not None:
            data = json.dumps(body, ensure_ascii=False).encode()
            headers["content-type"] = "application/json"
        elif raw is not None:
            headers["content-type"] = content_type
        req = urllib.request.Request(
            self.base + path, data=data, method=method, headers=headers
        )
        try:
            with urllib.request.urlopen(req, timeout=120) as resp:
                text = resp.read().decode()
        except urllib.error.HTTPError as error:
            detail = error.read().decode(errors="replace")
            raise RuntimeError(f"{method} {path} -> HTTP {error.code}: {detail}") from error
        return json.loads(text) if text else {}

    def get(self, path: str):
        return self.call("GET", path)

    def post(self, path: str, body=None):
        return self.call("POST", path, body)

    def put(self, path: str, body=None):
        return self.call("PUT", path, body)

    def delete(self, path: str):
        return self.call("DELETE", path)


def ffmpeg(args: list[str]) -> None:
    subprocess.run(
        ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *args],
        check=True,
    )


def gen_media(work: Path) -> dict[str, list[Path]]:
    images, videos, audios = [], [], []
    for index, hue in enumerate((0, 35, 90, 160)):
        out = work / f"shot-{index + 1}.png"
        ffmpeg([
            "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=1",
            "-frames:v", "1", "-vf", f"hue=h={hue}",
            str(out),
        ])
        images.append(out)
    for index, freq in enumerate((220, 330)):
        out = work / f"clip-{index + 1}.mp4"
        ffmpeg([
            "-f", "lavfi", "-i", "testsrc2=size=960x540:rate=24:duration=4",
            "-f", "lavfi", "-i", f"sine=frequency={freq}:duration=4",
            "-c:v", "libx264", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-shortest", str(out),
        ])
        videos.append(out)
    for index, freq in enumerate((440, 523)):
        out = work / f"amb-{index + 1}.wav"
        ffmpeg([
            "-f", "lavfi", "-i", f"sine=frequency={freq}:duration=3",
            "-c:a", "pcm_s16le", str(out),
        ])
        audios.append(out)
    return {"image": images, "video": videos, "audio": audios}


def upload(api: Api, project_id: str, path: Path) -> dict:
    data = path.read_bytes()
    result = api.call(
        "POST",
        f"/api/v1/projects/{project_id}/assets?filename={quote(path.name)}",
        raw=data,
        content_type="application/octet-stream",
    )
    return result["data"]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--url", default="http://127.0.0.1:8801")
    parser.add_argument("--home", default="/tmp/opencode/sdw-ui-dev")
    parser.add_argument("--no-purge", action="store_true")
    args = parser.parse_args()

    api = Api(args.url)
    projects = api.get("/api/v1/projects")["data"]
    existing = [p for p in projects if p.get("name") == PROJECT_NAME]
    if existing and args.no_purge:
        print(f"已有「{PROJECT_NAME}」，跳过（--seed 可重建）")
        return 0
    for project in existing:
        api.delete(f"/api/v1/projects/{project['id']}")
        print(f"已删除旧演示工程 {project['id']}")

    stamp = int(time.time())
    root = Path(args.home) / "projects" / f"demo-{stamp}"
    root.mkdir(parents=True, exist_ok=True)
    project = api.post(
        "/api/v1/projects",
        {"name": PROJECT_NAME, "root_path": str(root)},
    )["data"]
    pid = project["id"]
    print(f"工程: {pid}  {PROJECT_NAME}")

    work = Path(tempfile.mkdtemp(prefix="sdw-demo-media-"))
    try:
        media = gen_media(work)
        assets: dict[str, list[dict]] = {"image": [], "video": [], "audio": []}
        for kind, paths in media.items():
            for path in paths:
                asset = upload(api, pid, path)
                if asset.get("kind") != kind:
                    print(f"!! {path.name} 被识别成 {asset.get('kind')}（期望 {kind}）")
                assets[kind].append(asset)
        print(
            "素材: "
            f"{len(assets['image'])} 图 / {len(assets['video'])} 视频 / "
            f"{len(assets['audio'])} 音频"
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)

    img = [a["id"] for a in assets["image"]]
    vid = [a["id"] for a in assets["video"]]
    aud = [a["id"] for a in assets["audio"]]

    # 标签 + 审阅状态：素材库/审阅台都能看到真实分布。
    for index, asset_id in enumerate(img):
        api.post(
            f"/api/v1/assets/{asset_id}/labels",
            {"key": "auto", "value": "演示导入", "source": "demo"},
        )
        if index % 2 == 0:
            api.post(
                f"/api/v1/assets/{asset_id}/labels",
                {"key": "style", "value": ["电影感", "雨夜", "霓虹"][index % 3], "source": "demo"},
            )
    # 第一张图保持待审（审阅台能看到图片卡片），其余分布到通过/打回/返工。
    for index, asset_id in enumerate(img):
        action = [None, "approve", "reject", "rework"][index % 4]
        if action is None:
            continue
        try:
            api.post(
                f"/api/v1/assets/{asset_id}/review",
                {"action": action, "note": "演示审阅备注"},
            )
        except RuntimeError as error:
            print(f"!! 审阅 {action} 失败：{error}")
    for asset_id in vid:
        try:
            api.post(f"/api/v1/assets/{asset_id}/review", {"action": "approve"})
        except RuntimeError as error:
            print(f"!! 视频审阅失败：{error}")
    for index, asset_id in enumerate(aud):
        if index != 0:
            continue
        try:
            api.post(f"/api/v1/assets/{asset_id}/review", {"action": "approve"})
        except RuntimeError as error:
            print(f"!! 音频审阅失败：{error}")

    # main 时间轴：视频 + 叠加 + 音频 + 字幕。
    timeline = api.get(f"/api/v1/projects/{pid}/timeline")["data"]
    branch_id = timeline["branch_id"]
    doc = {
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [
            {
                "id": "v1",
                "kind": "video",
                "clips": [
                    {"id": "c1", "asset_id": img[0], "start_ms": 0, "duration_ms": 2500,
                     "label": "开场 · 雨夜"},
                    {"id": "c2", "asset_id": img[1], "start_ms": 2500, "duration_ms": 2500,
                     "label": "追入巷口"},
                    {"id": "c3", "asset_id": img[2], "start_ms": 5000, "duration_ms": 2500,
                     "label": "霓虹反光"},
                    {"id": "c4", "asset_id": img[3], "start_ms": 7500, "duration_ms": 2500,
                     "label": "抬头"},
                ],
            },
            {
                "id": "v2",
                "kind": "video",
                "clips": [
                    {"id": "o1", "asset_id": vid[0], "start_ms": 800, "duration_ms": 3200,
                     "label": "叠加 · 手持",
                     "transform": {"x": 0.34, "y": -0.28, "scale": 0.42, "opacity": 0.88}},
                ],
            },
            {
                "id": "a1",
                "kind": "audio",
                "clips": [
                    {"id": "a1", "asset_id": aud[0], "start_ms": 0, "duration_ms": 3000,
                     "label": "环境声"},
                ],
            },
            {
                "id": "t1",
                "kind": "text",
                "clips": [
                    {"id": "t1", "start_ms": 400, "duration_ms": 2200,
                     "label": "字幕", "text": "雨夜，霓虹在积水里碎成两半。"},
                    {"id": "t2", "start_ms": 3200, "duration_ms": 2400,
                     "label": "字幕", "text": "他听见身后的脚步，却没有回头。"},
                ],
            },
        ],
    }
    api.put(
        f"/api/v1/projects/{pid}/timeline",
        {"doc": doc, "expected_revision": timeline.get("revision", 0)},
    )

    # B 线：复制时间轴后改一个镜头。
    branch = api.post(
        f"/api/v1/projects/{pid}/branches",
        {"name": "B 线 · 换结局", "copy_timeline": True},
    )["data"]
    b_timeline = api.get(
        f"/api/v1/projects/{pid}/timeline?branch_id={branch['id']}"
    )["data"]
    b_doc = json.loads(json.dumps(doc))
    b_doc["tracks"][0]["clips"][-1]["label"] = "抬头 · B 线反打"
    b_doc["tracks"][0]["clips"][-1]["duration_ms"] = 3200
    b_doc["tracks"][3]["clips"][-1]["text"] = "B 线：他回过头，巷口已经空了。"
    api.put(
        f"/api/v1/projects/{pid}/timeline?branch_id={branch['id']}",
        {"doc": b_doc, "expected_revision": b_timeline.get("revision", 0)},
    )

    # C 线：空时间轴，两个快剪镜头。
    branch_c = api.post(
        f"/api/v1/projects/{pid}/branches",
        {"name": "C 线 · 快剪", "copy_timeline": False},
    )["data"]
    c_timeline = api.get(
        f"/api/v1/projects/{pid}/timeline?branch_id={branch_c['id']}"
    )["data"]
    c_doc = {
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [
            {
                "id": "v1",
                "kind": "video",
                "clips": [
                    {"id": "q1", "asset_id": img[2], "start_ms": 0, "duration_ms": 1200,
                     "label": "快剪 A"},
                    {"id": "q2", "asset_id": vid[1], "start_ms": 1200, "duration_ms": 2400,
                     "label": "快剪 B"},
                ],
            }
        ],
    }
    api.put(
        f"/api/v1/projects/{pid}/timeline?branch_id={branch_c['id']}",
        {"doc": c_doc, "expected_revision": c_timeline.get("revision", 0)},
    )

    # 3D 白模：一个门框 + 地面 + 机位关键帧。
    scene = {
        "version": 1,
        "camera": {"position": [4.6, 3.2, 7.5], "target": [0, 1.0, 0], "fov": 42},
        "objects": [
            {"id": "ground", "type": "plane", "size": [12, 1, 12],
             "position": [0, 0, 0], "name": "地面", "color": "#3b4250"},
            {"id": "door", "type": "box", "size": [2.2, 3.2, 0.4],
             "position": [0, 1.6, -2.2], "name": "门框", "color": "#7c9cbf"},
            {"id": "crate", "type": "box", "size": [0.8, 0.8, 0.8],
             "position": [-1.6, 0.4, -0.8], "name": "木箱", "color": "#c98b5c"},
        ],
        "lights": [
            {"position": [3.5, 5.0, 3.0], "intensity": 1.4},
            {"position": [-2.0, 2.5, -1.0], "intensity": 0.8, "color": "#6ea8ff"},
        ],
        "anim": {
            "fps": 24,
            "keys": [
                {"time_s": 0, "position": [4.6, 3.2, 7.5], "target": [0, 1.0, 0]},
                {"time_s": 3, "position": [2.2, 2.0, 3.8], "target": [0, 1.2, -2.0]},
            ],
        },
    }
    api.put(
        f"/api/v1/projects/{pid}/blockout",
        {"scene": scene, "expected_revision": 0},
    )

    # 角色卡 + 工作流。
    try:
        api.post(
            f"/api/v1/projects/{pid}/characters",
            {
                "name": "林夏",
                "appearance": "短发，黑色风衣，雨水顺着下颌线",
                "wardrobe": "深色风衣、旧皮靴",
                "consistency": "发色和脸型不变；左眉有一道浅疤",
                "negative": "换脸、动漫化",
                "ref_asset_ids": img[:1],
            },
        )
    except RuntimeError as error:
        print(f"!! 角色卡失败：{error}")

    try:
        api.post(
            f"/api/v1/projects/{pid}/workflows",
            {
                "name": "演示：一句话出图",
                "doc": {
                    "nodes": [
                        {"id": "n1", "kind": "text",
                         "prompt": "写一个雨夜追杀的开场镜头：{{input.topic}}"},
                        {"id": "n2", "kind": "image", "depends_on": ["n1"],
                         "prompt": "电影感，35mm，雨夜霓虹：{{n1.text}}"},
                    ]
                },
            },
        )
    except RuntimeError as error:
        print(f"!! 工作流失败：{error}")

    # 作业：排队 / 成功 / 失败各一条（不启动 worker）。
    try:
        queued = api.post(
            "/api/v1/jobs",
            {"project_id": pid, "kind": "text", "input": {"prompt": "演示：排队中的文本作业"}},
        )["data"]
        done = api.post(
            "/api/v1/jobs",
            {"project_id": pid, "kind": "image", "input": {"prompt": "演示：已完成的图片作业"}},
        )["data"]
        api.post(f"/api/v1/jobs/{done['id']}/claim")
        api.post(
            f"/api/v1/jobs/{done['id']}/complete",
            {"output": {"asset_id": img[0], "text": "演示完成"}},
        )
        failed = api.post(
            "/api/v1/jobs",
            {"project_id": pid, "kind": "video", "input": {"prompt": "演示：失败的视频作业"}},
        )["data"]
        api.post(f"/api/v1/jobs/{failed['id']}/claim")
        api.post(
            f"/api/v1/jobs/{failed['id']}/fail",
            {"error": "演示失败：模型不可用"},
        )
        print(f"作业: queued={queued['id']} succeeded={done['id']} failed={failed['id']}")
    except RuntimeError as error:
        print(f"!! 作业演示失败：{error}")

    # Agent 会话：让右侧聊天栏有下拉项。
    try:
        api.post(
            "/api/v1/agent/sessions",
            {"project_id": pid, "title": "演示会话 · 雨夜追杀"},
        )
    except RuntimeError as error:
        print(f"!! Agent 会话失败：{error}")

    print(f"完成：分支 {branch['name']} / {branch_c['name']}，时间轴、3D、审阅、工作流已就绪。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
