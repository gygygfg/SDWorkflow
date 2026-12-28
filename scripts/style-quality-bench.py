#!/usr/bin/env python3
"""实测各风格卡的参考帧生成质量（真实调用 DashScope + 视觉模型评分）。

对齐产品行为：
- 正向提示词复刻 `crates/sdw-app/src/style_assets.rs::frame_positive_prompt`（只描述目标画面）；
- 负向词复刻 `frame_negative_prompt` + `merge_negative_terms`（自动补文字/水印守卫）；
- 尺寸复刻 `frame_size`（竖屏专用卡 1152x2048，其余 2048x1152）；
- 请求体走百炼原生多模态生成协议（与 `BailianGateway::media` 相同），负向词放独立
  `parameters.negative_prompt`（500 字符上限），`prompt_extend=false`，验证提示词本身而不是供应商自动改写。

输出（默认 `$SDW_HOME/style-quality/<model>/`）：
- `<style-id>/frame-01.png|jpg|webp`
- `<style-id>/meta.json`（生成请求、耗时、usage、图片基础统计）
- `<style-id>/judge.json`（VLM 结构化评分）
- `report.json` / `report.md` / `index.html` / `contact-sheet.jpg`

示例：
  python3 scripts/style-quality-bench.py --model qwen-image-2.0 \
      --judge-model qwen3-vl-plus --concurrency 4
"""

from __future__ import annotations

import argparse
import base64
import concurrent.futures
import hashlib
import io
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

try:
    import yaml
except ImportError:
    print("缺少 pyyaml，请先安装：pip install pyyaml pillow", file=sys.stderr)
    raise

try:
    from PIL import Image, ImageDraw, ImageFont, ImageStat
except ImportError:
    print("缺少 pillow，请先安装：pip install pyyaml pillow", file=sys.stderr)
    raise

DEFAULT_BASE_URL = "https://dashscope.aliyuncs.com"
KEY_ENVS = (
    "DASHSCOPE_API_KEY",
    "QWEN_API_KEY",
    "BAILIAN_API_KEY",
    "ALIYUN_API_KEY",
)
JUDGE_PROMPT_VERSION = "style-quality-v1"
GENERATED_NAMES = ("frame-01.jpg", "frame-01.png", "frame-01.webp")


def now_utc() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def resolve_key() -> str:
    for name in KEY_ENVS:
        value = os.environ.get(name, "").strip()
        if value:
            return value
    raise SystemExit(
        "未找到 DashScope/百炼密钥环境变量（按顺序检查："
        + " / ".join(KEY_ENVS)
        + "）"
    )


def dashscope_root(base_url: str) -> str:
    base = (base_url or DEFAULT_BASE_URL).strip().rstrip("/")
    for suffix in ("/compatible-mode/v1", "/api/v1"):
        if base.endswith(suffix):
            base = base[: -len(suffix)]
            break
    return base


def frame_size(style: dict) -> tuple[int, int, str]:
    """与 Rust `style_assets::frame_size` 保持一致。"""
    aspects = style.get("aspect") or []
    has_landscape = any(str(x).strip() == "16:9" for x in aspects)
    has_portrait = any(str(x).strip() == "9:16" for x in aspects)
    if has_portrait and not has_landscape:
        return 1152, 2048, "竖向 9:16"
    return 2048, 1152, "横向 16:9"


TEXT_GUARD_TERMS = (
    "可读文字",
    "伪文字乱码",
    "水印",
    "品牌标志",
    "UI 控件",
    "分镜边框",
    "签名",
)


def merge_negative_terms(existing: str, extra: tuple[str, ...]) -> str:
    terms = [part.strip() for part in existing.replace("\n", "，").replace(",", "，").split("，")]
    terms = [term for term in terms if term]
    lower = existing.lower()
    for term in extra:
        if term.lower() in lower or any(item.lower() == term.lower() for item in terms):
            continue
        terms.append(term)
    return "，".join(terms)


def frame_positive_prompt(style: dict) -> str:
    """与 Rust `style_assets::frame_positive_prompt` 保持一致；正向只写目标画面。"""
    base = str(style.get("image_prompt") or "").strip()
    if not base:
        base = str(style.get("video_prompt") or "").strip()
    _, _, orientation = frame_size(style)
    return (
        f"{base}\n{orientation}完整构图，主体与背景层次清晰，色彩统一，材质明确，"
        "画面干净完整，适合作为风格参考图。"
    )


def frame_negative_prompt(style: dict) -> str:
    """与 Rust `style_assets::frame_negative_prompt` 保持一致。"""
    return merge_negative_terms(
        str(style.get("negative") or "").strip(), TEXT_GUARD_TERMS
    )


def frame_prompt(style: dict) -> str:
    """报告/评审展示用完整提示词（无独立 negative 字段时的内联形式）。"""
    positive = frame_positive_prompt(style)
    negative = frame_negative_prompt(style)
    return f"{positive}\n避免：{negative}" if negative else positive


def qwen_size(width: int, height: int) -> str:
    """复刻百炼 qwen-image 尺寸收敛（总像素 512²..2048²，16 的倍数）。"""
    w = max(1, int(width))
    h = max(1, int(height))
    min_pixels = 512.0 * 512.0
    max_pixels = 2048.0 * 2048.0
    pixels = float(w * h)
    if pixels < min_pixels:
        scale = (min_pixels / pixels) ** 0.5
    elif pixels > max_pixels:
        scale = (max_pixels / pixels) ** 0.5
    else:
        scale = 1.0

    def round16(value: float) -> int:
        return int((max(16.0, value) + 8.0) // 16.0 * 16.0)

    out_w = round16(w * scale)
    out_h = round16(h * scale)
    area = float(out_w * out_h)
    if area < min_pixels:
        factor = (min_pixels / area) ** 0.5
        out_w = round16(out_w * factor)
        out_h = round16(out_h * factor)
    elif area > max_pixels:
        factor = (max_pixels / area) ** 0.5
        out_w = round16(out_w * factor)
        out_h = round16(out_h * factor)
    return f"{out_w}*{out_h}"


def read_json(path: Path) -> dict | None:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None


def write_json(path: Path, data: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def http_json(
    url: str,
    payload: dict,
    key: str,
    *,
    timeout: int = 240,
    attempts: int = 4,
    label: str = "请求",
) -> tuple[dict, int]:
    data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    last_error: Exception | None = None
    for attempt in range(1, attempts + 1):
        req = urllib.request.Request(
            url,
            data=data,
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {key}",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                raw = resp.read().decode("utf-8")
                return json.loads(raw), attempt
        except urllib.error.HTTPError as error:
            body = error.read().decode("utf-8", errors="replace")[:800]
            last_error = RuntimeError(f"{label} HTTP {error.code}: {body}")
            if error.code not in (408, 429, 500, 502, 503, 504) or attempt == attempts:
                raise last_error from error
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            last_error = RuntimeError(f"{label} 网络错误: {error}")
            if attempt == attempts:
                raise last_error from error
        time.sleep(min(20, 2 ** attempt))
    raise last_error or RuntimeError(f"{label} 失败")


def http_bytes(url: str, *, timeout: int = 120, attempts: int = 3) -> tuple[bytes, str]:
    last_error: Exception | None = None
    for attempt in range(1, attempts + 1):
        try:
            with urllib.request.urlopen(url, timeout=timeout) as resp:
                mime = (
                    (resp.headers.get("Content-Type") or "")
                    .split(";")[0]
                    .strip()
                    .lower()
                )
                return resp.read(), mime
        except Exception as error:  # noqa: BLE001 - 统一重试后向上抛
            last_error = error
            if attempt == attempts:
                break
            time.sleep(min(10, 2 ** attempt))
    raise RuntimeError(f"下载生成图片失败: {last_error}")


def sniff_mime(data: bytes, fallback: str = "image/png") -> str:
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if data.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if data.startswith(b"RIFF") and data[8:12] == b"WEBP":
        return "image/webp"
    return fallback if fallback.startswith("image/") else "image/png"


def ext_for_mime(mime: str) -> str:
    if mime == "image/jpeg":
        return "jpg"
    if mime == "image/webp":
        return "webp"
    return "png"


def image_metrics(data: bytes) -> dict:
    with Image.open(io.BytesIO(data)) as img:
        obj = {
            "width": img.width,
            "height": img.height,
            "format": img.format,
            "mode": img.mode,
        }
        try:
            rgb = img.convert("RGB")
            stat = ImageStat.Stat(rgb)
            obj["mean_rgb"] = [round(v, 1) for v in stat.mean]
            hsv = rgb.convert("HSV")
            obj["mean_saturation"] = round(ImageStat.Stat(hsv).mean[1], 1)
        except Exception:  # noqa: BLE001 - 统计失败不影响主流程
            pass
        return obj


def extract_image_url(obj: dict) -> str:
    output = obj.get("output") or {}
    choices = output.get("choices") or []
    for choice in choices:
        message = choice.get("message") or {}
        content = message.get("content") or []
        if isinstance(content, list):
            for item in content:
                if isinstance(item, dict):
                    image = item.get("image")
                    if isinstance(image, str) and image.strip():
                        return image.strip()
    raise RuntimeError(f"响应中没有图片 URL: {json.dumps(obj, ensure_ascii=False)[:400]}")


def existing_frame(style_dir: Path) -> Path | None:
    for name in GENERATED_NAMES:
        path = style_dir / name
        if path.is_file() and path.stat().st_size > 0:
            return path
    return None


def generate_one(
    style: dict,
    *,
    model: str,
    key: str,
    root: str,
    out_dir: Path,
    force: bool,
) -> dict:
    style_dir = out_dir / style["id"]
    meta_path = style_dir / "meta.json"
    prompt = frame_positive_prompt(style)
    negative = frame_negative_prompt(style)
    width, height, orientation = frame_size(style)
    existing = existing_frame(style_dir)
    if existing and meta_path.is_file() and not force:
        old = read_json(meta_path)
        if old and old.get("status") == "ok":
            return old

    style_dir.mkdir(parents=True, exist_ok=True)
    started = time.time()
    size = qwen_size(width, height)
    payload = {
        "model": model,
        "input": {
            "messages": [
                {"role": "user", "content": [{"text": prompt}]}
            ]
        },
        "parameters": {
            "n": 1,
            "watermark": False,
            "prompt_extend": False,
            "size": size,
            **({"negative_prompt": negative[:500]} if negative else {}),
        },
    }
    meta: dict = {
        "id": style["id"],
        "name": style.get("name", ""),
        "en": style.get("en", ""),
        "family": style.get("family", ""),
        "hot": bool(style.get("hot", False)),
        "aspect": style.get("aspect") or [],
        "orientation": orientation,
        "prompt": prompt,
        "negative": negative,
        "checks": style.get("checks") or [],
        "model": model,
        "requested_width": width,
        "requested_height": height,
        "requested_size": size,
        "prompt_extend": False,
        "generated_at": now_utc(),
    }
    try:
        obj, attempts = http_json(
            f"{root}/api/v1/services/aigc/multimodal-generation/generation",
            payload,
            key,
            label=f"{style['id']} 生图",
        )
        url = extract_image_url(obj)
        data, header_mime = http_bytes(url)
        if not data:
            raise RuntimeError("返回图片为空")
        mime = sniff_mime(data, header_mime)
        ext = ext_for_mime(mime)
        target = style_dir / f"frame-01.{ext}"
        tmp = style_dir / f".frame-01.{ext}.{os.getpid()}.tmp"
        tmp.write_bytes(data)
        os.replace(tmp, target)
        # 清理旧扩展名文件，避免目录里出现多张 frame-01
        for other in GENERATED_NAMES:
            other_path = style_dir / other
            if other_path != target and other_path.exists():
                other_path.unlink()
        usage = obj.get("usage") or {}
        meta.update(
            {
                "status": "ok",
                "image_file": target.name,
                "mime": mime,
                "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
                "image_metrics": image_metrics(data),
                "request_id": obj.get("request_id"),
                "usage": usage,
                "actual_width": usage.get("width"),
                "actual_height": usage.get("height"),
                "http_attempts": attempts,
                "elapsed_ms": int((time.time() - started) * 1000),
            }
        )
    except Exception as error:  # noqa: BLE001 - 单卡失败写入报告
        meta.update(
            {
                "status": "error",
                "error": str(error),
                "elapsed_ms": int((time.time() - started) * 1000),
            }
        )
    write_json(meta_path, meta)
    return meta


def parse_judge_json(text: str) -> dict:
    text = text.strip()
    fence = re.search(r"```(?:json)?\s*(.*?)```", text, re.S | re.I)
    if fence:
        text = fence.group(1).strip()
    start = text.find("{")
    end = text.rfind("}")
    if start >= 0 and end > start:
        text = text[start : end + 1]
    obj = json.loads(text)
    if not isinstance(obj, dict):
        raise ValueError("不是 JSON 对象")
    return obj


def normalize_scores(obj: dict) -> dict:
    fields = (
        "style_match",
        "prompt_fidelity",
        "visual_quality",
        "text_watermark_clean",
        "reference_usability",
        "overall",
    )
    out = {}
    for field in fields:
        value = obj.get(field)
        score = int(round(float(value)))
        out[field] = max(1, min(5, score))
    issues = obj.get("issues") or []
    strengths = obj.get("strengths") or []
    out["issues"] = [str(x) for x in issues if str(x).strip()][:6]
    out["strengths"] = [str(x) for x in strengths if str(x).strip()][:5]
    out["suggested_prompt_fix"] = str(obj.get("suggested_prompt_fix") or "").strip()
    return out


def judge_one(
    style: dict,
    *,
    judge_model: str,
    key: str,
    root: str,
    out_dir: Path,
    force: bool,
) -> dict:
    style_dir = out_dir / style["id"]
    judge_path = style_dir / "judge.json"
    meta = read_json(style_dir / "meta.json") or {}
    if not force and judge_path.is_file():
        old = read_json(judge_path)
        if (
            old
            and old.get("status") == "ok"
            and old.get("judge_model") == judge_model
            and old.get("prompt_version") == JUDGE_PROMPT_VERSION
        ):
            return old
    if meta.get("status") != "ok":
        result = {
            "status": "skipped",
            "reason": "生成失败，无法评分",
            "style_id": style["id"],
        }
        write_json(judge_path, result)
        return result
    image_path = style_dir / str(meta.get("image_file") or "")
    if not image_path.is_file():
        result = {
            "status": "error",
            "style_id": style["id"],
            "error": f"图片文件不存在: {image_path}",
        }
        write_json(judge_path, result)
        return result
    data = image_path.read_bytes()
    mime = meta.get("mime") or sniff_mime(data)
    data_url = f"data:{mime};base64,{base64.b64encode(data).decode('ascii')}"
    checks = style.get("checks") or []
    checks_text = "；".join(str(x) for x in checks) if checks else "（无单独自检项）"
    user_text = f"""评估这张“风格参考帧”是否忠实体现目标风格，并给出 1-5 分（5 最好）。
目标风格：{style.get('name', '')}（{style['id']} / {style.get('en', '')}）
风格家族：{style.get('family', '')}
风格摘要：{style.get('summary', '')}
目标提示词：{frame_prompt(style)}
负面要求：{style.get('negative', '') or '（无）'}
风格自检项：{checks_text}

评分字段（全部 1-5 整数）：
- style_match：一眼看是否就是该画风，5=特征鲜明纯正，3=大体符合但混杂，1=完全不像。
- prompt_fidelity：提示词里的主体、场景、色彩、材质、构图是否落实。
- visual_quality：构图、细节、结构/解剖、光影与完成度。
- text_watermark_clean：5=没有可读文字/水印/UI 控件/分镜边框；出现明显文字或水印应按严重程度扣分。
- reference_usability：作为该风格参考帧是否好用，主体完整、风格纯正、无干扰元素。
- overall：综合质量，不要简单平均。

只输出一个 JSON 对象，不要 Markdown 或额外解释，格式：
{{"style_match":5,"prompt_fidelity":5,"visual_quality":5,"text_watermark_clean":5,"reference_usability":5,"overall":5,"issues":["..."],"strengths":["..."],"suggested_prompt_fix":""}}"""
    payload = {
        "model": judge_model,
        "messages": [
            {
                "role": "system",
                "content": "你是严格的视觉质检员。只输出一个合法 JSON 对象，不要 Markdown，不要解释。",
            },
            {
                "role": "user",
                "content": [
                    {"type": "image_url", "image_url": {"url": data_url}},
                    {"type": "text", "text": user_text},
                ],
            },
        ],
        "temperature": 0.1,
        "max_tokens": 900,
    }
    started = time.time()
    result: dict = {
        "status": "ok",
        "style_id": style["id"],
        "judge_model": judge_model,
        "prompt_version": JUDGE_PROMPT_VERSION,
        "judged_at": now_utc(),
    }
    try:
        obj, usage = None, None
        attempts = 0
        last_error: Exception | None = None
        for attempt in range(1, 3):
            attempts = attempt
            response, http_attempts = http_json(
                f"{root}/compatible-mode/v1/chat/completions",
                payload,
                key,
                timeout=180,
                attempts=3,
                label=f"{style['id']} 评分",
            )
            content = (
                response.get("choices", [{}])[0]
                .get("message", {})
                .get("content", "")
            )
            try:
                parsed = parse_judge_json(content)
                scores = normalize_scores(parsed)
                obj = scores
                usage = response.get("usage") or {}
                result["http_attempts"] = http_attempts
                break
            except Exception as error:  # noqa: BLE001
                last_error = error
                result["raw_response"] = str(content)[:1200]
        if obj is None:
            raise RuntimeError(f"评分响应无法解析为 JSON: {last_error}")
        result.update(obj)
        result["usage"] = usage
        result["parse_attempts"] = attempts
        result["elapsed_ms"] = int((time.time() - started) * 1000)
    except Exception as error:  # noqa: BLE001
        result = {
            "status": "error",
            "style_id": style["id"],
            "judge_model": judge_model,
            "error": str(error),
            "elapsed_ms": int((time.time() - started) * 1000),
        }
    write_json(judge_path, result)
    return result


def mean(values: list[float]) -> float | None:
    if not values:
        return None
    return round(sum(values) / len(values), 2)


SCORE_FIELDS = (
    "style_match",
    "prompt_fidelity",
    "visual_quality",
    "text_watermark_clean",
    "reference_usability",
    "overall",
)


def render_contact_sheet(styles: list[dict], out_dir: Path) -> str | None:
    cards = []
    for style in styles:
        style_dir = out_dir / style["id"]
        meta = read_json(style_dir / "meta.json") or {}
        judge = read_json(style_dir / "judge.json") or {}
        image_path = style_dir / str(meta.get("image_file") or "")
        if meta.get("status") != "ok" or not image_path.is_file():
            continue
        cards.append((style, image_path, judge))
    if not cards:
        return None
    cols = 6
    cell_w, cell_h = 330, 250
    margin = 12
    rows = (len(cards) + cols - 1) // cols
    width = cols * cell_w + (cols + 1) * margin
    height = rows * cell_h + (rows + 1) * margin
    sheet = Image.new("RGB", (width, height), (18, 18, 22))
    draw = ImageDraw.Draw(sheet)
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 15)
        small = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 12)
    except OSError:
        font = ImageFont.load_default()
        small = font
    for index, (style, image_path, judge) in enumerate(cards):
        row, col = divmod(index, cols)
        x = margin + col * (cell_w + margin)
        y = margin + row * (cell_h + margin)
        draw.rectangle([x, y, x + cell_w, y + cell_h], fill=(28, 28, 34))
        with Image.open(image_path) as img:
            thumb = img.convert("RGB")
            thumb.thumbnail((cell_w - 16, cell_h - 58))
            tx = x + (cell_w - thumb.width) // 2
            ty = y + 8 + (cell_h - 58 - thumb.height) // 2
            sheet.paste(thumb, (tx, ty))
        label = f"{style['id']}"
        score = judge.get("overall") if judge.get("status") == "ok" else None
        line1 = label if len(label) <= 28 else label[:27] + "…"
        draw.text((x + 8, y + cell_h - 44), line1, fill=(235, 235, 240), font=small)
        score_text = (
            f"overall {score}/5  style {judge.get('style_match')}/5"
            if score is not None
            else "no score"
        )
        color = (120, 230, 160) if score is not None and score >= 4 else (
            (255, 205, 100) if score is not None and score == 3 else (255, 120, 120)
        )
        draw.text((x + 8, y + cell_h - 26), score_text, fill=color, font=font)
    path = out_dir / "contact-sheet.jpg"
    sheet.save(path, quality=86, optimize=True)
    return path.name


def render_html(report: dict) -> str:
    styles_json = json.dumps(report["styles"], ensure_ascii=False)
    families = sorted({s["family"] for s in report["styles"] if s.get("family")})
    family_options = "".join(
        f'<option value="{fam}">{fam}</option>' for fam in families
    )
    summary = report["summary"]
    return f"""<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>风格卡生成质量实测 · {report['image_model']}</title>
<style>
  body {{ margin:0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Noto Sans SC", sans-serif; background:#101116; color:#eceef5; }}
  header {{ padding:20px 24px; border-bottom:1px solid #282b36; position:sticky; top:0; background:#101116ee; backdrop-filter:blur(8px); z-index:2; }}
  h1 {{ margin:0 0 8px; font-size:20px; }}
  .meta {{ color:#9aa0b4; font-size:13px; line-height:1.6; }}
  .controls {{ display:flex; gap:10px; flex-wrap:wrap; margin-top:12px; align-items:center; }}
  select, input, button {{ background:#1b1e27; color:#eceef5; border:1px solid #333848; border-radius:8px; padding:8px 10px; font-size:13px; }}
  main {{ padding:20px 24px 60px; }}
  .cards {{ display:grid; grid-template-columns:repeat(auto-fill,minmax(300px,1fr)); gap:16px; }}
  .card {{ background:#181a22; border:1px solid #292d3a; border-radius:12px; overflow:hidden; display:flex; flex-direction:column; }}
  .thumb {{ background:#0c0d11; display:flex; align-items:center; justify-content:center; height:210px; }}
  .thumb img {{ max-width:100%; max-height:210px; object-fit:contain; }}
  .body {{ padding:12px 14px 14px; display:flex; flex-direction:column; gap:8px; }}
  .title {{ font-weight:600; font-size:14px; line-height:1.35; }}
  .sub {{ color:#8f95aa; font-size:12px; }}
  .scores {{ display:flex; gap:6px; flex-wrap:wrap; }}
  .badge {{ font-size:11px; padding:3px 7px; border-radius:999px; background:#232735; color:#cfd4e3; }}
  .badge.good {{ background:#173d2a; color:#8ff0b8; }}
  .badge.warn {{ background:#423519; color:#ffd27a; }}
  .badge.bad {{ background:#452024; color:#ff9ca4; }}
  .issues {{ margin:0; padding-left:16px; font-size:12px; color:#ffc8cc; }}
  .strengths {{ margin:0; padding-left:16px; font-size:12px; color:#a8e9c0; }}
  details {{ font-size:12px; color:#b8bed3; }}
  pre {{ white-space:pre-wrap; word-break:break-word; font-size:11px; background:#11131a; padding:8px; border-radius:8px; }}
  .error {{ color:#ff9ca4; font-size:12px; }}
</style>
</head>
<body>
<header>
  <h1>风格卡生成质量实测</h1>
  <div class="meta">生图模型 {report['image_model']} · 视觉评审 {report['judge_model']} · 共 {summary['total']} 张，成功 {summary['generated_ok']}，已评 {summary['judged_ok']}，失败 {summary['generation_failed']}<br>
  平均 overall {summary['averages'].get('overall')} / 5 · style {summary['averages'].get('style_match')} / 5 · fidelity {summary['averages'].get('prompt_fidelity')} / 5</div>
  <div class="controls">
    <select id="family"><option value="">全部家族</option>{family_options}</select>
    <select id="sort">
      <option value="overall-asc">总分从低到高</option>
      <option value="overall-desc">总分从高到低</option>
      <option value="style-asc">风格还原从低到高</option>
      <option value="id">按 ID</option>
    </select>
    <label><input type="checkbox" id="onlyIssues"> 只看有问题的</label>
    <span id="count" class="sub"></span>
  </div>
</header>
<main>
  <div id="cards" class="cards"></div>
</main>
<script>
const STYLES = {styles_json};
const el = (id) => document.getElementById(id);
function badge(label, value) {{
  const cls = value === null || value === undefined ? 'badge' : value >= 4 ? 'badge good' : value === 3 ? 'badge warn' : 'badge bad';
  return `<span class="${{cls}}">${{label}} ${{value ?? '-'}}</span>`;
}}
function render() {{
  const family = el('family').value;
  const sort = el('sort').value;
  const onlyIssues = el('onlyIssues').checked;
  let list = STYLES.filter(s => (!family || s.family === family));
  if (onlyIssues) list = list.filter(s => s.status !== 'ok' || s.judge_status !== 'ok' || (s.overall ?? 5) < 4 || (s.style_match ?? 5) < 4 || (s.text_watermark_clean ?? 5) < 4);
  const key = sort.split('-')[0];
  const dir = sort.endsWith('desc') ? -1 : 1;
  list.sort((a,b) => {{
    if (sort === 'id') return a.id.localeCompare(b.id);
    const av = key === 'style' ? a.style_match : a.overall;
    const bv = key === 'style' ? b.style_match : b.overall;
    return ((av ?? -1) - (bv ?? -1)) * dir || a.id.localeCompare(b.id);
  }});
  el('count').textContent = `显示 ${{list.length}} / ${{STYLES.length}}`;
  el('cards').innerHTML = list.map(s => {{
    const judged = s.judge_status === 'ok';
    const issues = (s.issues || []).map(x => `<li>${{escapeHtml(x)}}</li>`).join('');
    const strengths = (s.strengths || []).map(x => `<li>${{escapeHtml(x)}}</li>`).join('');
    return `<article class="card">
      <div class="thumb">${{s.image ? `<img src="${{encodeURI(s.image)}}" loading="lazy" alt="${{escapeHtml(s.id)}}">` : ''}}</div>
      <div class="body">
        <div class="title">${{escapeHtml(s.name || s.id)}} <span class="sub">${{escapeHtml(s.id)}}</span></div>
        <div class="sub">${{escapeHtml(s.family || '')}} · ${{s.width}}x${{s.height}} · ${{s.elapsed_ms ?? '-'}}ms</div>
        <div class="scores">
          ${{badge('overall', s.overall)}}${{badge('style', s.style_match)}}${{badge('fidelity', s.prompt_fidelity)}}${{badge('quality', s.visual_quality)}}${{badge('clean', s.text_watermark_clean)}}${{badge('ref', s.reference_usability)}}
        </div>
        ${{issues ? `<ul class="issues">${{issues}}</ul>` : ''}}
        ${{strengths ? `<ul class="strengths">${{strengths}}</ul>` : ''}}
        ${{s.suggested_prompt_fix ? `<div class="sub">建议：${{escapeHtml(s.suggested_prompt_fix)}}</div>` : ''}}
        ${{s.error ? `<div class="error">${{escapeHtml(s.error)}}</div>` : ''}}
        <details><summary>提示词</summary><pre>${{escapeHtml(s.prompt || '')}}</pre></details>
      </div>
    </article>`;
  }}).join('');
}}
function escapeHtml(v) {{
  return String(v ?? '').replace(/[&<>"']/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}}[c]));
}}
el('family').addEventListener('change', render);
el('sort').addEventListener('change', render);
el('onlyIssues').addEventListener('change', render);
render();
</script>
</body>
</html>
"""


def write_reports(
    selected: list[dict],
    out_dir: Path,
    *,
    image_model: str,
    judge_model: str,
    elapsed_s: float,
) -> dict:
    rows = []
    for style in selected:
        style_dir = out_dir / style["id"]
        meta = read_json(style_dir / "meta.json") or {}
        judge = read_json(style_dir / "judge.json") or {}
        image_rel = None
        if meta.get("status") == "ok" and meta.get("image_file"):
            image_rel = f"{style['id']}/{meta['image_file']}"
        row = {
            "id": style["id"],
            "name": style.get("name", ""),
            "en": style.get("en", ""),
            "family": style.get("family", ""),
            "hot": bool(style.get("hot", False)),
            "status": meta.get("status", "missing"),
            "error": meta.get("error") or judge.get("error"),
            "image": image_rel,
            "prompt": meta.get("prompt") or frame_prompt(style),
            "model": meta.get("model") or image_model,
            "requested_size": meta.get("requested_size"),
            "width": (meta.get("image_metrics") or {}).get("width")
            or meta.get("actual_width"),
            "height": (meta.get("image_metrics") or {}).get("height")
            or meta.get("actual_height"),
            "bytes": meta.get("bytes"),
            "sha256": meta.get("sha256"),
            "image_metrics": meta.get("image_metrics"),
            "elapsed_ms": meta.get("elapsed_ms"),
            "request_id": meta.get("request_id"),
            "usage": meta.get("usage"),
            "judge_status": judge.get("status", "missing"),
            "judge_model": judge.get("judge_model") or judge_model,
            "judge_elapsed_ms": judge.get("elapsed_ms"),
            "judge_error": judge.get("error"),
        }
        for field in SCORE_FIELDS:
            row[field] = judge.get(field) if judge.get("status") == "ok" else None
        if judge.get("status") == "ok":
            row["issues"] = judge.get("issues") or []
            row["strengths"] = judge.get("strengths") or []
            row["suggested_prompt_fix"] = judge.get("suggested_prompt_fix") or ""
        else:
            row["issues"] = []
            row["strengths"] = []
            row["suggested_prompt_fix"] = ""
        rows.append(row)

    judged = [r for r in rows if r["judge_status"] == "ok"]
    families: dict[str, dict] = {}
    for row in rows:
        entry = families.setdefault(
            row["family"] or "unknown",
            {"count": 0, "judged": 0, "scores": {field: [] for field in SCORE_FIELDS}},
        )
        entry["count"] += 1
        if row["judge_status"] == "ok":
            entry["judged"] += 1
            for field in SCORE_FIELDS:
                if row[field] is not None:
                    entry["scores"][field].append(row[field])
    family_summary = {}
    for family, entry in sorted(families.items()):
        family_summary[family] = {
            "count": entry["count"],
            "judged": entry["judged"],
            **{
                f"avg_{field}": mean(entry["scores"][field])
                for field in SCORE_FIELDS
            },
        }
    summary = {
        "total": len(rows),
        "generated_ok": sum(1 for r in rows if r["status"] == "ok"),
        "generation_failed": sum(1 for r in rows if r["status"] != "ok"),
        "judged_ok": len(judged),
        "judge_failed": sum(1 for r in rows if r["judge_status"] == "error"),
        "avg_generation_ms": round(
            sum(r["elapsed_ms"] for r in rows if r["elapsed_ms"]) /
            max(1, sum(1 for r in rows if r["elapsed_ms"])),
        ),
        "averages": {
            field: mean([r[field] for r in judged if r[field] is not None])
            for field in SCORE_FIELDS
        },
        "low_score_count": sum(
            1
            for r in judged
            if (r["overall"] or 5) < 4
            or (r["style_match"] or 5) < 4
            or (r["text_watermark_clean"] or 5) < 4
        ),
    }
    report = {
        "generated_at": now_utc(),
        "image_model": image_model,
        "judge_model": judge_model,
        "elapsed_s": round(elapsed_s, 1),
        "summary": summary,
        "families": family_summary,
        "styles": rows,
    }
    write_json(out_dir / "report.json", report)

    lines = [
        f"# 风格卡生成质量实测报告",
        "",
        f"- 生图模型：`{image_model}`；视觉评审：`{judge_model}`",
        f"- 总计：{summary['total']} 张；生成成功 {summary['generated_ok']}，"
        f"失败 {summary['generation_failed']}；已评分 {summary['judged_ok']}，"
        f"评分失败 {summary['judge_failed']}",
        f"- 平均耗时：{summary['avg_generation_ms']} ms/张；低分/可疑 {summary['low_score_count']} 张",
        "- 各维度均分（1-5）："
        + "，".join(
            f"{field}={summary['averages'].get(field)}" for field in SCORE_FIELDS
        ),
        "",
        "## 家族汇总",
        "",
        "| 家族 | 数量 | 已评 | overall | style | fidelity | quality | clean | ref |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for family, entry in family_summary.items():
        lines.append(
            f"| {family} | {entry['count']} | {entry['judged']} | "
            f"{entry['avg_overall']} | {entry['avg_style_match']} | "
            f"{entry['avg_prompt_fidelity']} | {entry['avg_visual_quality']} | "
            f"{entry['avg_text_watermark_clean']} | {entry['avg_reference_usability']} |"
        )
    problem_rows = [
        r
        for r in sorted(rows, key=lambda x: ((x["overall"] or 0), x["id"]))
        if r["status"] != "ok"
        or r["judge_status"] != "ok"
        or (r["overall"] or 5) < 4
        or (r["style_match"] or 5) < 4
        or (r["text_watermark_clean"] or 5) < 4
    ]
    lines += ["", "## 低分与问题项", ""]
    if not problem_rows:
        lines.append("没有低于 4 分或生成/评分失败的风格。")
    else:
        for row in problem_rows:
            scores = "，".join(
                f"{f}={row[f]}" for f in SCORE_FIELDS if row.get(f) is not None
            )
            lines.append(
                f"- **{row['id']}**（{row['name']} / {row['family']}）"
                f"：{scores or '无评分'}"
            )
            if row.get("error") or row.get("judge_error"):
                lines.append(
                    f"  - 错误：{row.get('error') or row.get('judge_error')}"
                )
            for issue in row.get("issues") or []:
                lines.append(f"  - 问题：{issue}")
            if row.get("suggested_prompt_fix"):
                lines.append(f"  - 建议：{row['suggested_prompt_fix']}")
    lines += [
        "",
        "## 全部风格",
        "",
        "| 家族 | ID | 名称 | overall | style | fidelity | quality | clean | ref | 主要问题 |",
        "|---|---|---|---:|---:|---:|---:|---:|---:|---|",
    ]
    for row in sorted(rows, key=lambda x: (x["family"], x["id"])):
        issues = "；".join(row.get("issues") or [])[:140]
        if row["status"] != "ok":
            issues = f"生成失败：{row.get('error')}"
        elif row["judge_status"] != "ok":
            issues = f"评分失败：{row.get('judge_error')}"
        lines.append(
            f"| {row['family']} | {row['id']} | {row['name']} | "
            f"{row['overall'] if row['overall'] is not None else '-'} | "
            f"{row['style_match'] if row['style_match'] is not None else '-'} | "
            f"{row['prompt_fidelity'] if row['prompt_fidelity'] is not None else '-'} | "
            f"{row['visual_quality'] if row['visual_quality'] is not None else '-'} | "
            f"{row['text_watermark_clean'] if row['text_watermark_clean'] is not None else '-'} | "
            f"{row['reference_usability'] if row['reference_usability'] is not None else '-'} | "
            f"{issues.replace('|', '/')} |"
        )
    (out_dir / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    (out_dir / "index.html").write_text(render_html(report), encoding="utf-8")
    sheet = render_contact_sheet(selected, out_dir)
    if sheet:
        report["contact_sheet"] = sheet
        write_json(out_dir / "report.json", report)
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description="实测风格卡参考帧生成质量")
    parser.add_argument("--styles", default="config/styles.yaml", help="风格卡配置路径")
    parser.add_argument(
        "--model",
        default=os.environ.get("SDW_STYLE_IMAGE_MODEL", "qwen-image-2.0"),
        help="生图模型（默认 qwen-image-2.0）",
    )
    parser.add_argument(
        "--judge-model",
        default=os.environ.get("SDW_STYLE_JUDGE_MODEL", "qwen3-vl-plus"),
        help="视觉评审模型（默认 qwen3-vl-plus）",
    )
    parser.add_argument("--base-url", default=os.environ.get("DASHSCOPE_BASE_URL", DEFAULT_BASE_URL))
    parser.add_argument("--ids", nargs="*", help="只测指定风格 id")
    parser.add_argument("--family", action="append", help="只测指定家族（可多次传）")
    parser.add_argument("--hot", action="store_true", help="只测 hot=true 的风格")
    parser.add_argument("--limit", type=int, help="最多测多少张")
    parser.add_argument("--out", help="输出目录（默认 $SDW_HOME/style-quality/<model>）")
    parser.add_argument("--concurrency", type=int, default=4)
    parser.add_argument("--judge-concurrency", type=int, default=4)
    parser.add_argument("--force", action="store_true", help="强制重新生成并评分")
    parser.add_argument("--force-judge", action="store_true", help="只强制重新评分")
    parser.add_argument("--skip-generate", action="store_true")
    parser.add_argument("--skip-judge", action="store_true")
    parser.add_argument("--no-judge", action="store_true", help="只生成不评分")
    parser.add_argument("--dry-run", action="store_true", help="只打印将测试的风格和提示词")
    args = parser.parse_args()

    styles_path = Path(args.styles)
    data = yaml.safe_load(styles_path.read_text(encoding="utf-8")) or {}
    all_styles = data.get("styles") or []
    if not isinstance(all_styles, list) or not all_styles:
        print(f"没有从 {styles_path} 读到 styles", file=sys.stderr)
        return 2
    selected = [s for s in all_styles if isinstance(s, dict) and s.get("id")]
    if args.ids:
        wanted = set(args.ids)
        selected = [s for s in selected if s["id"] in wanted]
        missing = wanted - {s["id"] for s in selected}
        if missing:
            print(f"未知风格 id: {sorted(missing)}", file=sys.stderr)
            return 2
    if args.family:
        wanted_families = {f.strip() for f in args.family if f.strip()}
        selected = [s for s in selected if s.get("family") in wanted_families]
    if args.hot:
        selected = [s for s in selected if s.get("hot")]
    if args.limit:
        selected = selected[: args.limit]
    if not selected:
        print("筛选后没有可测试的风格", file=sys.stderr)
        return 2

    safe_model = re.sub(r"[^A-Za-z0-9._-]+", "_", args.model)
    default_out = Path(os.environ.get("SDW_HOME", ".sdw")) / "style-quality" / safe_model
    out_dir = Path(args.out) if args.out else default_out
    if args.dry_run:
        print(f"将测试 {len(selected)} 张风格卡，输出到 {out_dir}")
        for style in selected:
            w, h, _ = frame_size(style)
            print(f"\n[{style['id']}] {w}x{h} ({style.get('family')})")
            print(frame_prompt(style))
        return 0

    key = resolve_key()
    root = dashscope_root(args.base_url)
    out_dir.mkdir(parents=True, exist_ok=True)
    started = time.time()
    print(
        f"开始实测：{len(selected)} 张风格卡；生图模型 {args.model}；"
        f"评分模型 {args.judge_model if not (args.no_judge or args.skip_judge) else '跳过'}；"
        f"输出 {out_dir}",
        flush=True,
    )

    if not args.skip_generate:
        done = 0
        failed = 0
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.concurrency) as pool:
            futures = {
                pool.submit(
                    generate_one,
                    style,
                    model=args.model,
                    key=key,
                    root=root,
                    out_dir=out_dir,
                    force=args.force,
                ): style
                for style in selected
            }
            for future in concurrent.futures.as_completed(futures):
                style = futures[future]
                done += 1
                try:
                    meta = future.result()
                    if meta.get("status") == "ok":
                        print(
                            f"  [{done}/{len(selected)}] 生图 {style['id']} "
                            f"{meta.get('image_metrics', {}).get('width')}x"
                            f"{meta.get('image_metrics', {}).get('height')} "
                            f"{meta.get('elapsed_ms')}ms",
                            flush=True,
                        )
                    else:
                        failed += 1
                        print(
                            f"  [{done}/{len(selected)}] 生图失败 {style['id']}: "
                            f"{meta.get('error')}",
                            flush=True,
                        )
                except Exception as error:  # noqa: BLE001
                    failed += 1
                    print(
                        f"  [{done}/{len(selected)}] 生图异常 {style['id']}: {error}",
                        flush=True,
                    )
        print(f"生图完成：成功 {done - failed}/{done}，失败 {failed}", flush=True)

    if not (args.no_judge or args.skip_judge):
        judged = 0
        judge_failed = 0
        with concurrent.futures.ThreadPoolExecutor(
            max_workers=args.judge_concurrency
        ) as pool:
            futures = {
                pool.submit(
                    judge_one,
                    style,
                    judge_model=args.judge_model,
                    key=key,
                    root=root,
                    out_dir=out_dir,
                    force=args.force or args.force_judge,
                ): style
                for style in selected
            }
            for future in concurrent.futures.as_completed(futures):
                style = futures[future]
                judged += 1
                try:
                    result = future.result()
                    if result.get("status") == "ok":
                        print(
                            f"  [{judged}/{len(selected)}] 评分 {style['id']} "
                            f"overall={result.get('overall')} "
                            f"style={result.get('style_match')} "
                            f"{result.get('elapsed_ms')}ms",
                            flush=True,
                        )
                    elif result.get("status") == "error":
                        judge_failed += 1
                        print(
                            f"  [{judged}/{len(selected)}] 评分失败 {style['id']}: "
                            f"{result.get('error')}",
                            flush=True,
                        )
                except Exception as error:  # noqa: BLE001
                    judge_failed += 1
                    print(
                        f"  [{judged}/{len(selected)}] 评分异常 {style['id']}: {error}",
                        flush=True,
                    )
        print(f"评分完成：失败 {judge_failed}", flush=True)

    elapsed = time.time() - started
    report = write_reports(
        selected,
        out_dir,
        image_model=args.model,
        judge_model=args.judge_model,
        elapsed_s=elapsed,
    )
    summary = report["summary"]
    print(
        f"\n报告已生成：{out_dir}/report.md / report.json / index.html"
        + (f" / {report['contact_sheet']}" if report.get("contact_sheet") else "")
    )
    print(
        f"汇总：总 {summary['total']}，生成成功 {summary['generated_ok']}，"
        f"评分成功 {summary['judged_ok']}，低分/可疑 {summary['low_score_count']}，"
        f"均分 {summary['averages']}",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
