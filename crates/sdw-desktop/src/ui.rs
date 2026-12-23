//! Rune 原生桌面界面：V1 色板 + 紫色副强调 + 圆角卡片。
//!
//! 所有工作台直接读 `sdwd --service` 的 `/api/v1`，不经过 WebView。
//! 布局复用 V1 的外壳：顶栏（品牌/工程/工作台）→ 左栏 + 主区 + 右侧 Agent → 状态栏。

use rune::{
    Color, Cursor, Cx, DragPayload, El, LineCap, Phase, ScrollSpec, Shape, SurfaceFit, TextEdit,
    TextStyle, Tx, auto_grow, canvas_with, col, el, row, text as rune_text, text_input,
};
use rune_kit_core::{ScrollBar, ScrollBarStyle};
use serde_json::Value;

use crate::api::Action;
use crate::app::{
    AGENT_INPUT_MAX_CHARS, ASSET_KINDS, AgentRunTrace, AssetDragPayload, CREATIVE_FIELDS,
    ConfigCat, EPISODE_STATUSES, EditorView, JOB_FILTERS, JOB_KINDS, PHOTO_BRUSHES, PHOTO_COLORS,
    PHOTO_TEXT_SIZES, PHOTO_TOOLS, PROMPT_LANGUAGES, PROMPT_PROVIDERS, PhotoTool, QUALITY_FILTERS,
    REVIEW_FILTERS, ResourcePickerTarget, SOURCE_KINDS, STYLE_FAMILIES, State, Tab, TimelineDrag,
    TimelineDragMode, TimelineTool, default_style_image_models, default_style_video_models,
    style_family_label,
};
use crate::model::*;
use crate::photo::Adjust;
use crate::theme::{self, Palette, palette};
use crate::video_preview::{VideoPreview, VideoPreviewState};
use crate::{job_fields, scene3d, timeline, workflow};

const SESSION_DRAWER_WIDTH: f32 = 248.0;

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

fn brand_word_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).tracking(0.2)
}

fn scroll_col() -> El {
    col().scroll(ScrollSpec {
        stick_bottom: false,
    })
}

/// 原生滚动条：始终显示（内容溢出时），右侧预留独立槽位，不压在卡片文字上。
fn scroll_bar_style(p: &Palette) -> ScrollBarStyle {
    ScrollBarStyle::neutral(true)
        .inside()
        .always_visible()
        .width(8.0)
        .hover_width(10.0)
        .min_thumb(28.0)
        .thumb(p.muted)
        .thumb_hover(p.text)
        .thumb_press(p.accent)
        .track(p.panel2.alpha(0.75))
        .track_hover(p.hover)
}

fn with_scroll_bar(el: El, p: &Palette) -> El {
    el.scroll_bar_styled(scroll_bar_style(p))
}

/// 界面标签、数字和按钮文字默认不可划选，避免整页都像可编辑文档。
fn text(content: impl rune::IntoTextStr) -> El {
    rune_text(content)
}

/// 仅对 Agent 消息、错误、诊断、日志与工作流参数等值得复制的正文启用划选和右键复制。
fn copy_text(content: impl rune::IntoTextStr) -> El {
    rune_text(content).selectable(true)
}

fn copy_muted(text_value: impl Into<String>, p: &Palette) -> El {
    copy_text(text_value.into())
        .font(theme::LABEL)
        .color(p.muted)
}

enum MarkdownBlock {
    Paragraph(String),
    Heading { level: usize, text: String },
    Quote(String),
    Code(String),
    List { ordered: bool, items: Vec<String> },
    Divider,
}

fn markdown_heading(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    let count = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&count) || !trimmed[count..].starts_with(' ') {
        return None;
    }
    let text = trimmed[count..]
        .trim()
        .trim_end_matches('#')
        .trim_end()
        .to_string();
    Some((count, text))
}

fn markdown_list_item(line: &str) -> Option<(bool, String)> {
    let trimmed = line.trim_start();
    for prefix in ["- ", "* ", "+ "] {
        if let Some(item) = trimmed.strip_prefix(prefix) {
            return Some((false, item.to_string()));
        }
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let rest = &trimmed[digits..];
    if let Some(item) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
        return Some((true, item.to_string()));
    }
    None
}

fn markdown_divider(line: &str) -> bool {
    let mut marker = None;
    let mut count = 0usize;
    for ch in line.chars().filter(|ch| !ch.is_whitespace()) {
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        match marker {
            Some(existing) if existing != ch => return false,
            None => marker = Some(ch),
            _ => {}
        }
        count += 1;
    }
    count >= 3
}

fn markdown_starts_block(line: &str) -> bool {
    let trimmed = line.trim_start();
    markdown_heading(line).is_some()
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || trimmed.starts_with('>')
        || markdown_list_item(line).is_some()
        || markdown_divider(line)
}

fn parse_markdown(source: &str) -> Vec<MarkdownBlock> {
    let lines: Vec<&str> = source.lines().collect();
    let mut blocks = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().next().unwrap_or('`');
            let mut body = Vec::new();
            index += 1;
            while index < lines.len() {
                let next = lines[index].trim_start();
                if next.chars().take_while(|ch| *ch == marker).count() >= 3 {
                    index += 1;
                    break;
                }
                body.push(lines[index]);
                index += 1;
            }
            blocks.push(MarkdownBlock::Code(body.join("\n")));
            continue;
        }
        if let Some((level, text)) = markdown_heading(line) {
            blocks.push(MarkdownBlock::Heading { level, text });
            index += 1;
            continue;
        }
        if markdown_divider(line) {
            blocks.push(MarkdownBlock::Divider);
            index += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            let mut quote = Vec::new();
            while index < lines.len() {
                let next = lines[index].trim_start();
                let Some(text) = next.strip_prefix('>') else {
                    break;
                };
                quote.push(text.trim_start());
                index += 1;
            }
            blocks.push(MarkdownBlock::Quote(quote.join("\n")));
            continue;
        }
        if let Some((ordered, first)) = markdown_list_item(line) {
            let mut items = vec![first];
            index += 1;
            while index < lines.len() {
                let Some((next_ordered, item)) = markdown_list_item(lines[index]) else {
                    break;
                };
                if next_ordered != ordered {
                    break;
                }
                items.push(item);
                index += 1;
            }
            blocks.push(MarkdownBlock::List { ordered, items });
            continue;
        }
        let mut paragraph = vec![line];
        index += 1;
        while index < lines.len()
            && !lines[index].trim().is_empty()
            && !markdown_starts_block(lines[index])
        {
            paragraph.push(lines[index]);
            index += 1;
        }
        blocks.push(MarkdownBlock::Paragraph(paragraph.join("\n")));
    }
    blocks
}

fn markdown_inline(source: &str, p: &Palette) -> El {
    let has_markup = source.contains("**")
        || source.contains("__")
        || source.contains("~~")
        || source.contains('`')
        || source.contains('*')
        || source.contains('_')
        || source.contains('[');
    if !has_markup {
        return copy_text(source.to_string())
            .w_full()
            .font(theme::BODY)
            .color(p.text)
            .wrap();
    }

    let mut line = row().w_full().gap(0.0).flex_wrap();
    let mut plain = String::new();
    let mut index = 0usize;
    let mut segment = 0usize;
    let flush_plain = |line: El, plain: &mut String, segment: &mut usize| -> El {
        if plain.is_empty() {
            return line;
        }
        let value = std::mem::take(plain);
        let child = copy_text(value)
            .key(format!("md-inline-{segment}"))
            .font(theme::BODY)
            .color(p.text)
            .wrap();
        *segment += 1;
        line.child(child)
    };
    while index < source.len() {
        let rest = &source[index..];
        let styled: Option<(usize, El)> = if rest.starts_with("**") {
            rest[2..].find("**").map(|end| {
                let text = rest[2..2 + end].to_string();
                (
                    end + 4,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::LABEL)
                        .color(p.text),
                )
            })
        } else if rest.starts_with("__") {
            rest[2..].find("__").map(|end| {
                let text = rest[2..2 + end].to_string();
                (
                    end + 4,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::LABEL)
                        .color(p.text),
                )
            })
        } else if rest.starts_with("~~") {
            rest[2..].find("~~").map(|end| {
                let text = rest[2..2 + end].to_string();
                (
                    end + 4,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::BODY)
                        .color(p.muted),
                )
            })
        } else if let Some(after) = rest.strip_prefix('`') {
            after.find('`').map(|end| {
                let text = after[..end].to_string();
                (
                    end + 2,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::MONO)
                        .color(p.accent),
                )
            })
        } else if rest.starts_with('*') {
            rest[1..].find('*').map(|end| {
                let text = rest[1..1 + end].to_string();
                (
                    end + 2,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::BODY)
                        .color(p.text),
                )
            })
        } else if rest.starts_with('_') {
            rest[1..].find('_').map(|end| {
                let text = rest[1..1 + end].to_string();
                (
                    end + 2,
                    copy_text(text)
                        .key(format!("md-inline-{segment}"))
                        .font(theme::BODY)
                        .color(p.text),
                )
            })
        } else if let Some(after_open) = rest.strip_prefix('[') {
            after_open.find("](").and_then(|label_end| {
                let label = after_open[..label_end].to_string();
                let url_part = &after_open[label_end + 2..];
                let url_end = url_part.find(')')?;
                let url = &url_part[..url_end];
                Some((
                    label_end + url_end + 4,
                    copy_text(format!("{label} ({url})"))
                        .key(format!("md-inline-{segment}"))
                        .font(theme::BODY)
                        .color(p.accent)
                        .wrap(),
                ))
            })
        } else {
            None
        };
        if let Some((consumed, child)) = styled {
            line = flush_plain(line, &mut plain, &mut segment);
            line = line.child(child);
            segment += 1;
            index += consumed;
            continue;
        }
        let ch = rest.chars().next().unwrap_or(' ');
        plain.push(ch);
        index += ch.len_utf8();
    }
    flush_plain(line, &mut plain, &mut segment)
}

fn agent_markdown_card(source: &str, p: &Palette) -> El {
    let mut card = col().w_full().gap(5.0);
    for (index, block) in parse_markdown(source).into_iter().enumerate() {
        let child = match block {
            MarkdownBlock::Paragraph(text) => markdown_inline(&text, p),
            MarkdownBlock::Heading { level, text } => copy_text(text)
                .w_full()
                .font(if level <= 2 {
                    theme::heading()
                } else {
                    theme::TITLE
                })
                .color(p.text)
                .wrap(),
            MarkdownBlock::Quote(text) => col()
                .w_full()
                .padding(6.0)
                .border_sides([0.0, 0.0, 0.0, 3.0], p.accent)
                .fill(p.accent.alpha(0.06))
                .child(markdown_inline(&text, p)),
            MarkdownBlock::Code(text) => copy_text(text)
                .w_full()
                .font(theme::MONO)
                .color(p.text)
                .wrap()
                .padding(6.0)
                .radius(5.0)
                .fill(p.input),
            MarkdownBlock::List { ordered, items } => {
                let mut list = col().w_full().gap(3.0);
                for (item_index, item) in items.into_iter().enumerate() {
                    let marker = if ordered {
                        format!("{}.", item_index + 1)
                    } else {
                        "•".into()
                    };
                    list = list.child(
                        row()
                            .w_full()
                            .gap(5.0)
                            .child(text(marker).font(theme::BODY).color(p.muted))
                            .child(el().grow(1.0).min_w(0.0).child(markdown_inline(&item, p))),
                    );
                }
                list
            }
            MarkdownBlock::Divider => el().w_full().h(1.0).fill(p.border),
        };
        card = card.child(child.key(format!("md-block-{index}")));
    }
    card
}

fn muted(text_value: impl Into<String>, p: &Palette) -> El {
    text(text_value.into()).font(theme::LABEL).color(p.muted)
}

fn body(text_value: impl Into<String>, p: &Palette) -> El {
    text(text_value.into()).font(theme::BODY).color(p.text)
}

fn title(text_value: impl Into<String>, p: &Palette) -> El {
    text(text_value.into()).font(theme::heading()).color(p.text)
}

fn mono(text_value: impl Into<String>, p: &Palette) -> El {
    text(text_value.into()).font(theme::MONO).color(p.muted)
}

fn button(key: impl Into<String>, label: impl Into<String>, p: &Palette, primary: bool) -> El {
    let key = key.into();
    let label = label.into();
    let fill = if primary {
        p.accent.alpha(0.18)
    } else {
        p.panel2
    };
    let border = if primary { p.accent } else { p.border };
    let ink = if primary { p.text } else { p.text };
    el().key(key)
        .role("button")
        .label(label.clone())
        .help(label.clone())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(29.0)
        .px(10.0)
        .center()
        .radius(7.0)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(if primary {
            p.accent.alpha(0.28)
        } else {
            p.hover
        })
        .press_fill(p.press)
        .child(rune_text(label).font(theme::LABEL).color(ink))
}

fn purple_button(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    let key = key.into();
    let label = label.into();
    el().key(key)
        .role("button")
        .label(label.clone())
        .help(label.clone())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(29.0)
        .px(11.0)
        .center()
        .radius(7.0)
        .fill(c(0x3d, 0x33, 0x68))
        .border(1.0, p.accent_alt)
        .hover_fill(c(0x4d, 0x41, 0x7f))
        .press_fill(c(0x32, 0x2a, 0x56))
        .child(
            rune_text(label)
                .font(theme::LABEL)
                .color(c(0xf2, 0xed, 0xff)),
        )
}

fn danger_button(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    let key = key.into();
    let label = label.into();
    el().key(key)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(29.0)
        .px(10.0)
        .center()
        .radius(7.0)
        .fill(p.danger.alpha(0.12))
        .border(1.0, p.danger.alpha(0.55))
        .hover_fill(p.danger.alpha(0.22))
        .press_fill(p.press)
        .child(rune_text(label).font(theme::LABEL).color(p.danger))
}

fn badge(label: impl Into<String>, color: Color, _p: &Palette) -> El {
    row()
        .px(7.0)
        .py(2.0)
        .radius(10.0)
        .center_y()
        .fill(color.alpha(0.14))
        .border(1.0, color.alpha(0.5))
        .child(text(label.into()).font(theme::small()).color(color))
}

fn state_color(state: &str, p: &Palette) -> Color {
    match state {
        "ok" | "pass" | "approved" | "succeeded" | "logged_in" | "published" | "active"
        | "ready" | "done" => p.ok,
        "warn" | "rework" | "pending" | "planned" | "queued" | "running" | "unchecked" => p.warn,
        "fail" | "rejected" | "failed" | "missing" | "error" | "offline" => p.danger,
        "archived" | "cancelled" => p.muted,
        _ => p.accent,
    }
}

fn label(text_value: &str, p: &Palette) -> El {
    text(text_value).font(theme::SECTION).color(p.muted)
}

fn text_field<'a>(
    edit: &rune::TextEdit,
    key: impl Into<String> + rune::IntoMemoKey,
    placeholder: &'static str,
    p: &Palette,
) -> El {
    text_input(edit, theme::BODY)
        .key(key)
        .label(placeholder)
        .single_line()
        .h(31.0)
        .px(8.0)
        .radius(7.0)
        .fill(p.input)
        .border(1.0, p.border)
        .color(p.text)
        .placeholder(placeholder, p.muted)
}

fn area_field<'a>(
    edit: &rune::TextEdit,
    key: impl Into<String> + rune::IntoMemoKey,
    placeholder: &'static str,
    h: f32,
    p: &Palette,
) -> El {
    text_input(edit, theme::BODY)
        .key(key)
        .label(placeholder)
        .min_h(h)
        .px(8.0)
        .py(7.0)
        .radius(7.0)
        .fill(p.input)
        .border(1.0, p.border)
        .color(p.text)
        .placeholder(placeholder, p.muted)
}

fn readonly_field(
    value: impl Into<String>,
    key: impl Into<String> + rune::IntoMemoKey,
    label_text: impl Into<String>,
    p: &Palette,
) -> El {
    let value = value.into();
    el().key(key)
        .role("textbox")
        .label(label_text.into())
        .w_full()
        .min_h(31.0)
        .px(8.0)
        .py(6.0)
        .radius(7.0)
        .fill(p.input)
        .border(1.0, p.border)
        .child(
            copy_text(value)
                .font(theme::BODY)
                .color(p.text)
                .w_full()
                .wrap(),
        )
}

fn panel(p: &Palette) -> El {
    col()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(10.0)
        .fill(p.card)
        .border(1.0, p.border)
        .shadow(2.0, 8.0, p.shadow_alt)
}

fn inset_card(p: &Palette) -> El {
    col()
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(8.0)
        .fill(p.card2)
        .border(1.0, p.border)
        .shadow(1.0, 4.0, p.shadow_alt)
}

fn section_title(left: impl Into<String>, right: Option<String>, p: &Palette) -> El {
    let mut r = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(8.0)
        .child(text(left.into()).font(theme::SECTION).color(p.text));
    if let Some(right) = right {
        r = r.child(text(right).font(theme::small()).color(p.muted));
    }
    r
}

fn dialog_shell(box_col: El) -> El {
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.64))
        .child(box_col)
}

fn preview_thumb(
    pixels: Option<&rune::Pixels>,
    key: impl Into<String> + rune::IntoMemoKey,
    empty: &str,
    width: f32,
    height: f32,
    p: &Palette,
) -> El {
    let mut frame = el()
        .key(key)
        .w(width)
        .h(height)
        .radius(8.0)
        .fill(c(0x0b, 0x0e, 0x12))
        .border(1.0, p.border)
        .clip_rounded(8.0)
        .center();
    if let Some(pixels) = pixels {
        frame = frame.child(el().w_full().h_full().pixels_fit(pixels, SurfaceFit::Fit));
    } else {
        frame = frame.child(
            muted(empty.to_string(), p)
                .font(theme::small())
                .wrap()
                .padding(8.0),
        );
    }
    frame
}

fn asset_thumbnail(
    s: &State,
    asset: &Asset,
    prefix: &str,
    width: f32,
    height: f32,
    p: &Palette,
) -> El {
    let key = format!("{prefix}-{}", asset.id);
    let empty = if s.thumb_failed.contains(&asset.id) {
        "无缩略图"
    } else {
        "加载中…"
    };
    preview_thumb(s.thumbnail(&asset.id), key, empty, width, height, p).shrink()
}

fn review_thumbnail_button(
    s: &State,
    asset: &Asset,
    prefix: &str,
    width: f32,
    height: f32,
    p: &Palette,
) -> El {
    let asset_id = asset.id.clone();
    let title = asset.file_name().to_string();
    let psd_preview = asset.rel_path.to_lowercase().ends_with(".psd");
    let is_video = asset.kind == "video";
    el().key(format!("{prefix}-{}", asset.id))
        .role("button")
        .label(format!(
            "{} {title}",
            if is_video {
                "播放视频"
            } else {
                "放大查看"
            }
        ))
        .help(if is_video {
            "点击播放视频"
        } else {
            "点击放大查看"
        })
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .shrink()
        .on_press(move |s: &mut State| {
            s.open_review_preview(asset_id.clone(), title.clone(), psd_preview);
        })
        .child(asset_thumbnail(
            s,
            asset,
            &format!("{prefix}-thumb"),
            width,
            height,
            p,
        ))
}

fn asset_label(s: &State, id: &str) -> String {
    s.assets
        .iter()
        .find(|asset| asset.id == id)
        .map(|asset| asset.file_name().to_string())
        .unwrap_or_else(|| short_id(id))
}

fn character_preview_key(card: &CharacterCard) -> Option<String> {
    card.thumbnail_asset_id
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| {
            card.turnaround_asset_ids
                .iter()
                .find(|id| !id.is_empty())
                .cloned()
        })
        .or_else(|| card.ref_asset_ids.first().cloned())
        .or_else(|| {
            card.has_thumbnail
                .then(|| State::character_thumbnail_key(&card.id))
        })
}

fn style_preview_key(style: &Value) -> Option<String> {
    style
        .get("thumbnail_asset_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            let id = style.get("id").and_then(Value::as_str)?;
            style
                .get("has_frame")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                .then(|| State::style_frame_key(id))
        })
}

fn sidebar_box(s: &State, p: &Palette) -> El {
    col()
        .w(s.layout.sidebar_width)
        .h_full()
        .min_h(0.0)
        .shrink()
        .padding(10.0)
        .gap(8.0)
        .fill(p.panel)
        .border(1.0, p.border)
}

fn empty_panel(title_value: &str, desc: &str, p: &Palette) -> El {
    col()
        .w_full()
        .grow(1.0)
        .center()
        .gap(8.0)
        .padding(24.0)
        .child(title(title_value, p))
        .child(text(desc).font(theme::BODY).color(p.muted))
}

fn fmt_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn fmt_clock(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn fmt_time(ms: i64) -> String {
    if ms <= 0 {
        return "—".into();
    }
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

fn short_id(id: &str) -> String {
    if id.len() > 8 {
        id[..8].to_string()
    } else {
        id.to_string()
    }
}

fn project_name<'a>(s: &'a State, project_id: &'a str) -> &'a str {
    s.projects
        .iter()
        .find(|p| p.id == project_id)
        .map(|p| p.name.as_str())
        .unwrap_or(project_id)
}

// ================================================================
// 根视图
// ================================================================
fn skeleton_bar(p: &Palette, width: f32, height: f32) -> El {
    el().w(width)
        .max_w_full()
        .h(height)
        .radius((height * 0.28).min(7.0))
        .fill(p.panel2)
}

fn boot_skeleton(s: &State, p: &Palette) -> El {
    let mut top = row()
        .key("boot-topbar")
        .w_full()
        .h(s.layout.topbar_height.max(42.0))
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(p.panel)
        .border(1.0, p.border)
        .child(skeleton_bar(p, 112.0, 18.0))
        .child(el().w(1.0).h(22.0).fill(p.border))
        .child(skeleton_bar(p, 132.0, 28.0))
        .child(skeleton_bar(p, 54.0, 28.0))
        .child(skeleton_bar(p, 72.0, 28.0))
        .child(skeleton_bar(p, 82.0, 26.0))
        .child(el().w(1.0).h(22.0).fill(p.border));
    for width in [46.0, 46.0, 46.0, 46.0, 44.0, 46.0, 46.0, 46.0, 46.0] {
        top = top.child(skeleton_bar(p, width, 28.0));
    }
    top = top
        .child(el().grow(1.0))
        .child(skeleton_bar(p, 64.0, 28.0))
        .child(skeleton_bar(p, 68.0, 28.0));

    let mut sidebar = col()
        .key("boot-sidebar")
        .w(208.0)
        .h_full()
        .padding(12.0)
        .gap(9.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .child(skeleton_bar(p, 52.0, 12.0))
        .child(skeleton_bar(p, 182.0, 30.0))
        .child(skeleton_bar(p, 182.0, 30.0))
        .child(skeleton_bar(p, 182.0, 30.0))
        .child(skeleton_bar(p, 182.0, 30.0));
    sidebar = sidebar
        .child(el().w_full().h(1.0).fill(p.border))
        .child(skeleton_bar(p, 62.0, 12.0));
    for _ in 0..4 {
        sidebar = sidebar.child(skeleton_bar(p, 182.0, 46.0));
    }

    let mut main = col()
        .key("boot-main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(s.layout.main_padding.max(12.0))
        .gap(s.layout.main_gap.max(9.0))
        .fill(p.bg)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(skeleton_bar(p, 210.0, 20.0))
                .child(el().grow(1.0))
                .child(skeleton_bar(p, 70.0, 24.0))
                .child(skeleton_bar(p, 70.0, 24.0)),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .h(94.0)
                        .padding(12.0)
                        .gap(8.0)
                        .radius(8.0)
                        .fill(p.card)
                        .border(1.0, p.border)
                        .child(skeleton_bar(p, 54.0, 10.0))
                        .child(skeleton_bar(p, 92.0, 22.0))
                        .child(skeleton_bar(p, 120.0, 10.0)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .h(94.0)
                        .padding(12.0)
                        .gap(8.0)
                        .radius(8.0)
                        .fill(p.card)
                        .border(1.0, p.border)
                        .child(skeleton_bar(p, 54.0, 10.0))
                        .child(skeleton_bar(p, 92.0, 22.0))
                        .child(skeleton_bar(p, 120.0, 10.0)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .h(94.0)
                        .padding(12.0)
                        .gap(8.0)
                        .radius(8.0)
                        .fill(p.card)
                        .border(1.0, p.border)
                        .child(skeleton_bar(p, 54.0, 10.0))
                        .child(skeleton_bar(p, 92.0, 22.0))
                        .child(skeleton_bar(p, 120.0, 10.0)),
                ),
        );
    for row_width in [0.94, 0.82, 0.88, 0.72, 0.9, 0.63] {
        main = main.child(
            col()
                .w_full()
                .h(58.0)
                .padding(11.0)
                .gap(7.0)
                .radius(8.0)
                .fill(p.card)
                .border(1.0, p.border)
                .child(skeleton_bar(p, 110.0, 10.0))
                .child(skeleton_bar(p, 600.0 * row_width, 12.0)),
        );
    }

    let mut agent = col()
        .key("boot-agent")
        .w(318.0)
        .h_full()
        .padding(12.0)
        .gap(9.0)
        .fill(p.panel)
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(skeleton_bar(p, 42.0, 14.0))
                .child(skeleton_bar(p, 166.0, 28.0))
                .child(skeleton_bar(p, 28.0, 28.0)),
        );
    for width in [220.0, 188.0, 236.0, 164.0] {
        agent = agent.child(
            col()
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(8.0)
                .fill(p.card2)
                .border(1.0, p.border)
                .child(skeleton_bar(p, width * 0.72, 10.0))
                .child(skeleton_bar(p, width, 10.0))
                .child(skeleton_bar(p, width * 0.55, 10.0)),
        );
    }
    agent = agent.child(el().grow(1.0)).child(
        col()
            .w_full()
            .h(92.0)
            .padding(10.0)
            .gap(8.0)
            .radius(9.0)
            .fill(p.input)
            .border(1.0, p.border)
            .child(skeleton_bar(p, 204.0, 11.0))
            .child(skeleton_bar(p, 150.0, 11.0))
            .child(el().grow(1.0))
            .child(skeleton_bar(p, 54.0, 26.0)),
    );

    let body = row()
        .key("boot-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg)
        .child(sidebar)
        .child(main)
        .child(agent);
    let statusbar = row()
        .key("boot-statusbar")
        .w_full()
        .h(s.layout.statusbar_height.max(26.0))
        .px(12.0)
        .gap(14.0)
        .center_y()
        .fill(p.panel)
        .border(1.0, p.border)
        .child(skeleton_bar(p, 64.0, 8.0))
        .child(skeleton_bar(p, 74.0, 8.0))
        .child(skeleton_bar(p, 120.0, 8.0))
        .child(el().grow(1.0))
        .child(skeleton_bar(p, 90.0, 8.0));

    let (title, detail, tone) = if let Some(error) = &s.service_error {
        ("无法连接本地服务", error.as_str(), p.danger)
    } else if s.service_booting {
        (
            "正在启动 SDWorkflow",
            "正在连接后台服务；未运行时会自动拉起 sdwd --service。",
            p.accent,
        )
    } else {
        (
            "正在加载工作台",
            "后台服务已就绪，正在读取当前工程与工作流。",
            p.accent_alt,
        )
    };
    let mut notice = col()
        .key("boot-notice")
        .w(430.0)
        .max_w_frac(0.82)
        .padding(22.0)
        .gap(10.0)
        .radius(10.0)
        .fill(p.panel)
        .border(1.0, tone.alpha(0.65))
        .shadow(0.8, 18.0, p.shadow)
        .child(text(title).font(theme::heading()).color(p.text))
        .child(
            copy_text(detail.to_string())
                .key("boot-detail")
                .font(theme::BODY)
                .color(if s.service_error.is_some() {
                    p.danger
                } else {
                    p.muted
                })
                .wrap(),
        );
    if s.service_error.is_some() {
        notice = notice.child(
            row().w_full().justify_end().child(
                button("boot-retry", "重试连接", p, false)
                    .on_press(|s: &mut State| s.retry_service_boot()),
            ),
        );
    } else {
        notice = notice.child(
            row()
                .w_full()
                .gap(6.0)
                .child(el().w(76.0).h(5.0).radius(2.5).fill(tone.alpha(0.85)))
                .child(el().grow(1.0).h(5.0).radius(2.5).fill(p.panel2)),
        );
    }
    let scrim = el()
        .key("boot-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.46))
        .child(notice);

    col()
        .key("boot-skeleton")
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(top)
        .child(body)
        .child(statusbar)
        .child(scrim)
        .clip_rounded(0.0)
}

pub fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let p = palette();
    if s.waiting_for_first_snapshot() {
        return boot_skeleton(s, &p);
    }
    let top = topbar(s, &p);
    let project_bar = if s.project_menu_open {
        Some(project_menu(s, &p))
    } else {
        None
    };
    let parts = desk(s, &p);
    let sidebar = parts.sidebar.key(format!("desk-sidebar-{}", s.tab.id()));
    let fraction = (s.layout.main_width_pct as f32 / 100.0).clamp(0.6, 1.0);
    let main = if fraction < 0.9995 {
        parts.main.max_w_frac(fraction)
    } else {
        parts.main
    };
    let main_row = match s.layout.main_align.as_str() {
        "center" => row().justify_center(),
        "end" => row().justify_end(),
        _ => row().justify_start(),
    }
    .key("desk-main-host")
    .grow(1.0)
    .min_w(0.0)
    .h_full()
    .min_h(0.0)
    .child(main);
    let agent = agent_dock(s, &p);
    let session_drawer =
        (s.agent_sessions_open && !s.agent_collapsed).then(|| agent_session_drawer(s, &p));
    let mut body = row()
        .key("root-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg);
    if s.layout.agent_position == "left" {
        body = body.child(agent);
        if let Some(drawer) = session_drawer {
            body = body.child(drawer);
        }
        body = body.child(sidebar).child(main_row);
    } else {
        body = body.child(sidebar).child(main_row);
        if let Some(drawer) = session_drawer {
            body = body.child(drawer);
        }
        body = body.child(agent);
    }
    let mut root = col()
        .selection_group(true)
        .freeze_while_selected(true)
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(top);
    if let Some(bar) = project_bar {
        root = root.child(bar);
    }
    let mut root = root.child(body).child(statusbar(s, &p)).clip_rounded(0.0);
    if s.adobe_dialog_open {
        root = root.child(adobe_dialog(s, &p).key("adobe-dialog"));
    }
    if s.prompt_editor_open {
        root = root.child(prompt_dialog(s, &p).key("prompt-dialog"));
    }
    if s.workflow_editor_open {
        root = root.child(workflow_dialog(s, &p).key("workflow-dialog"));
    }
    if s.character_editor_open {
        root = root.child(character_dialog(s, &p).key("character-dialog"));
    }
    if s.style_editor_open {
        root = root.child(style_dialog(s, &p).key("style-dialog"));
    }
    if s.effect_editor_open {
        root = root.child(effect_dialog(s, &p).key("effect-dialog"));
    }
    if s.creative_editor_open {
        root = root.child(creative_dialog(s, &p).key("creative-dialog"));
    }
    if s.episode_editor_open {
        root = root.child(episode_dialog(s, &p).key("episode-dialog"));
    }
    if s.job_retry_open {
        root = root.child(job_retry_dialog(s, &p).key("job-retry-dialog"));
    }
    if s.resource_picker.is_some() {
        root = root.child(resource_picker_dialog(s, &p).key("resource-picker-dialog"));
    }
    if let Some(ask) = &s.cost_pending {
        root = root.child(cost_dialog(s, ask, &p).key("cost-dialog"));
    }
    if let Some(ask) = &s.agent_user_ask {
        root = root.child(agent_user_ask_dialog(s, ask, &p).key("agent-user-ask-dialog"));
    }
    if s.review_preview_id.is_some() {
        root = root.child(review_preview_dialog(s, &p).key("review-preview-dialog"));
    }
    if !s.review_rework_ids.is_empty() {
        root = root.child(review_rework_dialog(s, &p).key("review-rework-dialog"));
    }
    let live_visual = s.blockout_playing
        || s.timeline_drag.is_some()
        || s.layout_drag_base.is_some()
        || s.photo_shape_start.is_some()
        || s.editor_video
            .as_ref()
            .is_some_and(VideoPreview::is_playing)
        || s.review_video
            .as_ref()
            .is_some_and(VideoPreview::is_playing);
    if live_visual {
        root
    } else {
        // 静态画面复用整页图层，避免录屏或软件 GPU 每帧重绘整棵控件树。
        root.cache()
    }
}

pub struct DeskParts {
    pub sidebar: El,
    pub main: El,
}

/// 统一给主区挂 key；可滚动主区在 key 之外追加常显滚动条，key 仍留在滚动视口上。
fn desk_parts(s: &State, p: &Palette, sidebar: El, main: El, scrollable: bool) -> DeskParts {
    let main = main
        .padding(s.layout.main_padding)
        .gap(s.layout.main_gap)
        .key(format!("desk-main-{}", s.tab.id()));
    let main = if scrollable {
        with_scroll_bar(main, p)
    } else {
        main
    };
    DeskParts { sidebar, main }
}

// ================================================================
// 顶栏 / 品牌 / 工作台
// ================================================================
fn brand(p: &Palette) -> El {
    let word = row()
        .gap(0.0)
        .center_y()
        .child(
            text("S")
                .font(brand_word_style(17.0, 700.0))
                .color(p.accent),
        )
        .child(
            text("D")
                .font(brand_word_style(17.0, 700.0))
                .color(p.accent_alt_strong),
        )
        .child(
            text("Workflow")
                .font(brand_word_style(16.0, 500.0))
                .color(p.text),
        );
    row()
        .key("brand")
        .role("img")
        .label("SDWorkflow")
        .gap(0.0)
        .center_y()
        .child(word)
}

fn topbar(s: &State, p: &Palette) -> El {
    let healthy = s.health_ok();
    let project = s
        .project()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "未打开工程".into());
    let brand = brand(p);
    let proj_btn = el()
        .key("project-select")
        .role("button")
        .label(format!("切换工程：{project}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(30.0)
        .px(9.0)
        .center()
        .radius(7.0)
        .fill(p.panel2)
        .border(
            1.0,
            if s.project_menu_open {
                p.accent
            } else {
                p.border
            },
        )
        .hover_fill(p.hover)
        .on_press(|s: &mut State| s.project_menu_open = !s.project_menu_open)
        .child(
            row().center_y().gap(5.0).child(muted("工程", p)).child(
                text(format!("{project} ▾"))
                    .font(theme::LABEL)
                    .color(p.text),
            ),
        );
    let manage =
        button("manage-projects", "管理", p, false).on_press(|s: &mut State| s.set_tab(Tab::Files));
    let new_project = button("new-project", "＋ 新工程", p, false).on_press(
        |s: &mut State, tx: &mut rune::Tx| {
            s.set_tab(Tab::Files);
            tx.focus("new-project-name", true);
        },
    );
    let health_text = if s.health.is_none() {
        "检查服务…".to_string()
    } else if healthy {
        "服务在线".to_string()
    } else {
        "服务离线".to_string()
    };
    let health_badge =
        badge(health_text, if healthy { p.ok } else { p.danger }, p).key("stage-badge");

    let mut nav = row().gap(3.0).center_y();
    for tab in Tab::ALL {
        let active = s.tab == tab;
        let color = if active { p.text } else { p.muted };
        let fill = if active {
            p.accent.alpha(0.16)
        } else {
            Color::TRANSPARENT
        };
        let border = if active {
            p.accent.alpha(0.7)
        } else {
            Color::TRANSPARENT
        };
        let btn = el()
            .key(format!("tab-{}", tab.id()))
            .role("tab")
            .label(tab.label())
            .help(tab.title())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(30.0)
            .px(9.0)
            .center()
            .radius(7.0)
            .fill(fill)
            .border(1.0, border)
            .hover_fill(p.hover)
            .press_fill(p.press)
            .on_press(move |s: &mut State| s.set_tab(tab))
            .child(text(tab.label()).font(theme::LABEL).color(color));
        nav = nav.child(btn);
    }

    let agent_label = if s.agent_collapsed {
        "Agent ›"
    } else {
        "Agent ‹"
    };
    let agent_toggle = el()
        .key("agent-toggle")
        .role("button")
        .label("切换 Agent 栏")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(30.0)
        .px(9.0)
        .center()
        .radius(7.0)
        .fill(p.panel2)
        .border(1.0, p.accent_alt.alpha(0.55))
        .hover_fill(c(0x2b, 0x25, 0x48))
        .on_press(|s: &mut State| {
            s.agent_collapsed = !s.agent_collapsed;
            if s.agent_collapsed {
                s.agent_sessions_open = false;
            }
        })
        .child(
            text(agent_label)
                .font(theme::LABEL)
                .color(p.accent_alt_strong),
        );
    let queue_btn = el()
        .key("queue-badge")
        .role("button")
        .label("打开任务队列")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(30.0)
        .px(9.0)
        .center()
        .radius(7.0)
        .fill(p.panel2)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .on_press(|s: &mut State| s.set_tab(Tab::Jobs))
        .child(
            text(format!("队列 {} / {}", s.queued_jobs(), s.running_jobs()))
                .font(theme::LABEL)
                .color(p.text),
        );

    row()
        .key("topbar")
        .w_full()
        .h(s.layout.topbar_height)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(p.panel)
        .border(1.0, p.border)
        .child(brand)
        .child(el().w(1.0).h(24.0).fill(p.border))
        .child(proj_btn)
        .child(manage)
        .child(new_project)
        .child(health_badge)
        .child(el().w(1.0).h(22.0).fill(p.border))
        .child(nav)
        .child(el().grow(1.0))
        .child(agent_toggle)
        .child(queue_btn)
}

fn project_menu(s: &State, p: &Palette) -> El {
    let mut list = row().gap(6.0).center_y().scroll_x().grow(1.0).min_w(0.0);
    for project in &s.projects {
        let id = project.id.clone();
        let active = s.project_id.as_deref() == Some(project.id.as_str());
        let btn = el()
            .key(format!("project-option-{}", project.id))
            .role("button")
            .label(project.name.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .h(28.0)
            .px(9.0)
            .center()
            .radius(7.0)
            .fill(if active {
                p.accent.alpha(0.18)
            } else {
                p.panel2
            })
            .border(1.0, if active { p.accent } else { p.border })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.select_project(id.clone());
                s.project_menu_open = false;
            })
            .child(text(project.name.clone()).font(theme::LABEL).color(p.text));
        list = list.child(btn);
    }
    if s.projects.is_empty() {
        list = list.child(muted("还没有工程；在「文件」页新建。", p));
    }
    row()
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(p.panel2)
        .border(1.0, p.border)
        .child(label("切换工程", p))
        .child(list)
        .child(
            button("project-menu-close", "关闭", p, false)
                .on_press(|s: &mut State| s.project_menu_open = false),
        )
}

// ================================================================
// 状态栏
// ================================================================
fn statusbar(s: &State, p: &Palette) -> El {
    let healthy = s.health_ok();
    let version = s
        .health
        .as_ref()
        .map(|h| h.version.clone())
        .unwrap_or_default();
    let schema = s.health.as_ref().map(|h| h.schema_version).unwrap_or(0);
    let project = s
        .project()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "未打开".into());
    let dot = el()
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(if healthy { p.ok } else { p.danger });
    let message = if let Some(err) = &s.action_error {
        copy_text(err.clone())
            .font(theme::small())
            .color(p.danger)
            .truncate()
    } else if let Some(toast) = &s.toast {
        copy_text(toast.clone())
            .font(theme::small())
            .color(p.accent_alt_strong)
            .truncate()
    } else {
        el()
    };
    row()
        .key("statusbar")
        .w_full()
        .h(s.layout.statusbar_height)
        .px(12.0)
        .gap(14.0)
        .center_y()
        .fill(p.panel)
        .border(1.0, p.border)
        .child(
            row().gap(5.0).center_y().child(dot).child(
                text(if healthy {
                    "服务在线"
                } else {
                    "服务离线"
                })
                .font(theme::small())
                .color(if healthy { p.ok } else { p.danger }),
            ),
        )
        .child(
            row().gap(4.0).center_y().child(muted("工程", p)).child(
                text(format!("{}", s.projects.len()))
                    .font(theme::small())
                    .color(p.text),
            ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(muted("等待", p))
                .child(
                    text(format!("{}", s.queued_jobs()))
                        .font(theme::small())
                        .color(p.text),
                )
                .child(muted("· 正在工作", p))
                .child(
                    text(format!("{}", s.running_jobs()))
                        .font(theme::small())
                        .color(p.text),
                ),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(muted("当前", p))
                .child(text(project).font(theme::small()).color(p.text)),
        )
        .child(
            row()
                .key("status-message")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .h(18.0)
                .center_y()
                .instant_changes()
                .child(message),
        )
        .child(
            text(format!(
                "版本 {}",
                if version.is_empty() {
                    "…".into()
                } else {
                    format!("v{version}")
                }
            ))
            .font(theme::small())
            .color(p.muted),
        )
        .child(
            text(format!(
                "schema {}",
                if schema == 0 {
                    "…".into()
                } else {
                    schema.to_string()
                }
            ))
            .font(theme::small())
            .color(p.muted),
        )
        .child(
            text("UI Rune 原生")
                .font(theme::small())
                .color(p.accent_alt_strong),
        )
}

// ================================================================
// 右侧 Agent 栏
// ================================================================
const AGENT_TOOL_LABELS: [(&str, &str); 11] = [
    ("project_list", "读取工程"),
    ("project_create", "创建工程"),
    ("asset_list", "读取素材"),
    ("job_list", "读取作业"),
    ("job_create", "创建作业"),
    ("prompt_compile", "编译提示词"),
    ("timeline_get", "读取时间轴"),
    ("config_resolve", "读取配置"),
    ("model_config_set", "修改模型配置"),
    ("db_query", "查询数据库"),
    ("python_run", "运行 Python"),
];

fn agent_tool_label(name: Option<&str>) -> String {
    let Some(name) = name else {
        return "工具".into();
    };
    AGENT_TOOL_LABELS
        .iter()
        .find(|(id, _)| *id == name)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| name.to_string())
}

fn fmt_elapsed(ms: Option<u64>) -> String {
    let Some(ms) = ms else {
        return String::new();
    };
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

fn agent_run_summary(run: &AgentRunTrace) -> String {
    let active_step = run.steps.iter().rev().find(|item| item.status == "running");
    if !run.active && run.ok == Some(true) {
        let elapsed = fmt_elapsed(run.final_elapsed_ms);
        let failures = agent_run_failures(run);
        format!(
            "已完成 · {} 步{}{}",
            run.steps.len(),
            if failures == 0 {
                String::new()
            } else {
                format!(" · {failures} 个工具失败")
            },
            if elapsed.is_empty() {
                String::new()
            } else {
                format!(" · {elapsed}")
            }
        )
    } else if !run.active && run.cancelled {
        let elapsed = fmt_elapsed(run.final_elapsed_ms);
        format!(
            "已暂停{}",
            if elapsed.is_empty() {
                String::new()
            } else {
                format!(" · {elapsed}")
            }
        )
    } else if !run.active {
        let elapsed = fmt_elapsed(run.final_elapsed_ms);
        format!(
            "运行失败{}",
            if elapsed.is_empty() {
                String::new()
            } else {
                format!(" · {elapsed}")
            }
        )
    } else if let Some(step) = active_step {
        if step.kind == "tool" {
            format!("正在{}…", agent_tool_label(step.tool.as_deref()))
        } else {
            "正在思考…".into()
        }
    } else {
        "正在准备…".into()
    }
}

fn agent_run_failures(run: &AgentRunTrace) -> usize {
    run.steps
        .iter()
        .filter(|step| step.kind == "tool" && !matches!(step.status.as_str(), "done" | "cancelled"))
        .count()
}

fn agent_run_is_persisted(s: &State, run: &AgentRunTrace) -> bool {
    !run.active
        && run.ok == Some(true)
        && s.agent_detail.as_ref().is_some_and(|detail| {
            detail.messages.iter().any(|message| {
                message.role == "assistant"
                    && message.tool_calls.is_empty()
                    && message.created_at >= run.started_at_ms
            })
        })
}

fn agent_run_card(s: &State, p: &Palette) -> Option<El> {
    let run = s.agent_run.as_ref()?;
    if agent_run_is_persisted(s, run) {
        return None;
    }
    let summary = agent_run_summary(run);
    let failures = agent_run_failures(run);
    let tone = if run.active {
        p.accent_alt
    } else if run.cancelled {
        p.warn
    } else if run.ok == Some(true) && failures == 0 {
        p.ok
    } else {
        p.danger
    };
    let state_label = if run.active {
        format!("运行中 · {}", fmt_elapsed(Some(run.elapsed_ms())))
    } else if run.cancelled {
        "已暂停".into()
    } else if run.ok == Some(true) && failures == 0 {
        "完成".into()
    } else if run.ok == Some(true) {
        format!("{failures} 个失败")
    } else {
        "失败".into()
    };
    let mut card = col()
        .key("agent-run-card")
        .w_full()
        .padding(9.0)
        .gap(5.0)
        .radius(8.0)
        .fill(if run.active {
            c(0x17, 0x16, 0x2a)
        } else {
            p.card2
        })
        .border(1.0, tone.alpha(0.55))
        .child(
            el().key("agent-run")
                .role("button")
                .label(format!("Agent 过程：{summary}"))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .radius(5.0)
                .px(4.0)
                .py(2.0)
                .hover_fill(p.hover)
                .on_press(|s: &mut State| s.agent_run_expanded = !s.agent_run_expanded)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            text(if s.agent_run_expanded { "▾" } else { "▸" })
                                .font(theme::small())
                                .color(p.muted),
                        )
                        .child(text("Agent 过程").font(theme::LABEL).color(p.text))
                        .child(
                            text(summary)
                                .font(theme::small())
                                .color(p.muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(text(state_label).font(theme::small()).color(tone)),
                ),
        );
    if s.agent_run_expanded {
        if let Some(error) = &run.error {
            card = card.child(
                copy_text(error.clone())
                    .key("agent-run-error")
                    .font(theme::small())
                    .color(p.danger)
                    .wrap(),
            );
        }
        let mut ordered: Vec<_> = run.steps.iter().collect();
        ordered.sort_by_key(|step| step.step);
        if ordered.is_empty() {
            card = card.child(muted("准备请求…", p));
        }
        for step in ordered {
            let detail_key = format!("run:step:{}", step.step);
            let detail_expanded = s.agent_tool_detail_expanded.contains(&detail_key);
            let mark = match step.status.as_str() {
                "running" => "…",
                "done" => "✓",
                "rejected" => "–",
                "cancelled" => "■",
                _ => "×",
            };
            let detail = match step.status.as_str() {
                "running" => "进行中".to_string(),
                "rejected" => "已拒绝".into(),
                "cancelled" => "已暂停".into(),
                "failed" => "失败".into(),
                _ => {
                    let elapsed = fmt_elapsed(step.elapsed_ms);
                    if elapsed.is_empty() {
                        "完成".into()
                    } else {
                        elapsed
                    }
                }
            };
            let step_tone = match step.status.as_str() {
                "running" => p.accent_alt,
                "done" => p.ok,
                "cancelled" => p.warn,
                _ => p.danger,
            };
            let thinking = step.kind == "thinking";
            let name = if thinking {
                match step.round {
                    Some(round) => format!("思考 · 第 {round} 轮"),
                    None => "思考".into(),
                }
            } else {
                agent_tool_label(step.tool.as_deref())
            };
            let item_key = if thinking {
                format!("agent-run-thinking-{}", step.step)
            } else {
                format!("agent-run-tool-{}", step.step)
            };
            let toggle_key = if thinking {
                format!("agent-run-thinking-toggle-{}", step.step)
            } else {
                format!("agent-run-tool-toggle-{}", step.step)
            };
            let mut item = col()
                .key(item_key)
                .w_full()
                .gap(2.0)
                .radius(5.0)
                .fill(p.card)
                .border(1.0, p.border)
                .child(
                    el().key(toggle_key)
                        .role("button")
                        .label(format!("展开{name}"))
                        .focusable(true)
                        .press_on_return()
                        .cursor(Cursor::Pointer)
                        .w_full()
                        .radius(4.0)
                        .fill(p.card)
                        .hover_fill(p.hover)
                        .on_press(move |s: &mut State| {
                            if !s.agent_tool_detail_expanded.insert(detail_key.clone()) {
                                s.agent_tool_detail_expanded.remove(&detail_key);
                            }
                        })
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(6.0)
                                .px(6.0)
                                .py(4.0)
                                .child(
                                    text(if detail_expanded { "▾" } else { "▸" })
                                        .font(theme::small())
                                        .color(p.muted),
                                )
                                .child(text(mark).font(theme::small()).color(step_tone))
                                .child(
                                    text(name)
                                        .font(theme::LABEL)
                                        .color(p.text)
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .truncate(),
                                )
                                .child(muted(detail, p)),
                        ),
                );
            if detail_expanded {
                if let Some(error) = &step.error {
                    item = item.child(
                        copy_text(error.clone())
                            .key(if thinking {
                                format!("agent-run-thinking-error-{}", step.step)
                            } else {
                                format!("agent-run-tool-error-{}", step.step)
                            })
                            .font(theme::small())
                            .color(p.danger)
                            .wrap()
                            .px(6.0)
                            .pb(5.0),
                    );
                }
                if thinking {
                    item = item.child(
                        muted("本轮思考已完成。", p)
                            .key(format!("agent-run-thinking-body-{}", step.step)),
                    );
                } else {
                    let args = step
                        .arguments
                        .as_ref()
                        .map(pretty_json)
                        .unwrap_or_else(|| "{}".to_string());
                    item = item.child(label("参数", p)).child(
                        copy_text(args)
                            .key(format!("agent-run-tool-args-{}", step.step))
                            .font(theme::MONO)
                            .color(p.text)
                            .wrap()
                            .padding(6.0)
                            .radius(4.0)
                            .fill(p.input),
                    );
                }
            }
            card = card.child(item);
        }
    }
    Some(card)
}

fn tool_call_field(call: &Value, field: &str) -> String {
    call.get(field)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn tool_call_id(call: &Value, index: usize) -> String {
    let id = tool_call_field(call, "id");
    if id.trim().is_empty() {
        format!("call-{index}")
    } else {
        id
    }
}

fn json_error(value: Option<&Value>) -> Option<String> {
    let value = value?;
    if value.is_null() {
        return None;
    }
    let text = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string());
    (!text.trim().is_empty()).then_some(text)
}

fn tool_result_error(content: &str) -> Option<String> {
    serde_json::from_str::<Value>(content)
        .ok()
        .and_then(|value| json_error(value.get("error")))
}

fn tool_call_result_error(messages: &[AgentMessage], call_id: &str) -> Option<String> {
    messages
        .iter()
        .find(|message| message.role == "tool" && message.tool_call_id.as_deref() == Some(call_id))
        .and_then(|message| tool_result_error(&message.content))
}

fn tool_call_result_content(messages: &[AgentMessage], call_id: &str) -> Option<String> {
    let content = messages
        .iter()
        .find(|message| message.role == "tool" && message.tool_call_id.as_deref() == Some(call_id))?
        .content
        .clone();
    Some(
        serde_json::from_str::<Value>(&content)
            .map(|value| pretty_json(&value))
            .unwrap_or(content),
    )
}

fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn tool_call_arguments(call: &Value) -> String {
    call.get("arguments")
        .map(pretty_json)
        .unwrap_or_else(|| "{}".to_string())
}

fn agent_process_group_card(
    s: &State,
    p: &Palette,
    group: &[AgentMessage],
    all_messages: &[AgentMessage],
) -> El {
    enum ProcessItem<'a> {
        Thinking {
            message: &'a AgentMessage,
            round: usize,
        },
        Tool {
            call: &'a Value,
            index: usize,
        },
    }

    let group_id = group
        .first()
        .map(|message| message.id.clone())
        .unwrap_or_else(|| "process".into());
    let primary_key = format!("agent-process-{group_id}");
    let primary_expanded = s.agent_tool_expanded.contains(&primary_key);
    let mut items = Vec::new();
    let mut round = 0usize;
    let mut call_count = 0usize;
    let mut copy_body = String::from("Agent 过程");
    for message in group.iter().filter(|message| message.role == "assistant") {
        round += 1;
        copy_body.push_str(&format!(
            "\n\n思考 · 第 {round} 轮\n{}",
            if message.content.trim().is_empty() {
                "模型本轮直接请求工具。"
            } else {
                message.content.trim()
            }
        ));
        items.push(ProcessItem::Thinking { message, round });
        for call in &message.tool_calls {
            let index = call_count;
            let call_id = tool_call_id(call, index);
            let name = tool_call_field(call, "name");
            let label = if name.trim().is_empty() {
                "工具".to_string()
            } else {
                name
            };
            copy_body.push_str(&format!(
                "\n\n工具 · {label}\n参数：\n{}",
                tool_call_arguments(call)
            ));
            if let Some(error) = tool_call_result_error(all_messages, &call_id) {
                copy_body.push_str(&format!("\n错误：\n{error}"));
            } else if let Some(result) = tool_call_result_content(all_messages, &call_id) {
                copy_body.push_str(&format!("\n结果：\n{result}"));
            } else {
                copy_body.push_str("\n结果：等待结果");
            }
            items.push(ProcessItem::Tool { call, index });
            call_count += 1;
        }
    }
    let failure_count = items
        .iter()
        .filter(|item| match item {
            ProcessItem::Tool { call, index } => {
                tool_call_result_error(all_messages, &tool_call_id(call, *index)).is_some()
            }
            ProcessItem::Thinking { .. } => false,
        })
        .count();
    let summary = format!("{round} 轮思考 · {call_count} 次工具调用");
    let tone = if failure_count == 0 {
        p.border
    } else {
        p.danger
    };
    let state_label = if failure_count == 0 {
        "已结束".to_string()
    } else {
        format!("{failure_count} 个失败")
    };
    let mut card = col()
        .key(format!("agent-process-card-{group_id}"))
        .on_secondary_press(
            move |_s: &mut State, _press: rune::PointerPress, tx: &mut Tx| {
                tx.copy(copy_body.clone());
            },
        )
        .w_full()
        .padding(9.0)
        .gap(5.0)
        .radius(8.0)
        .fill(p.card2)
        .border(1.0, tone.alpha(0.55))
        .child(
            el().key(primary_key.clone())
                .role("button")
                .label(format!("Agent 过程：{summary}"))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .radius(5.0)
                .px(4.0)
                .py(2.0)
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    if !s.agent_tool_expanded.insert(primary_key.clone()) {
                        s.agent_tool_expanded.remove(&primary_key);
                    }
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(
                            text(if primary_expanded { "▾" } else { "▸" })
                                .font(theme::small())
                                .color(p.muted),
                        )
                        .child(text("Agent 过程").font(theme::LABEL).color(p.text))
                        .child(
                            text(summary)
                                .font(theme::small())
                                .color(p.muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(text(state_label).font(theme::small()).color(
                            if failure_count == 0 {
                                p.muted
                            } else {
                                p.danger
                            },
                        )),
                ),
        );

    if !primary_expanded {
        return card;
    }

    for (item_index, item) in items.iter().enumerate() {
        let detail_key = format!("agent-process-detail:{group_id}:{item_index}");
        let detail_expanded = s.agent_tool_detail_expanded.contains(&detail_key);
        let (toggle_key, header, status, tone, mark) = match item {
            ProcessItem::Thinking { message, round } => {
                let content_ready = !message.content.trim().is_empty();
                (
                    format!("agent-process-thinking-toggle-{group_id}-{}", round - 1),
                    format!("思考 · 第 {round} 轮"),
                    if content_ready {
                        "完成"
                    } else {
                        "直接调用工具"
                    }
                    .to_string(),
                    if content_ready { p.ok } else { p.muted },
                    if content_ready { "✓" } else { "→" },
                )
            }
            ProcessItem::Tool { call, index } => {
                let call_id = tool_call_id(call, *index);
                let name = tool_call_field(call, "name");
                let tool_name =
                    agent_tool_label((!name.trim().is_empty()).then_some(name.as_str()));
                let error = tool_call_result_error(all_messages, &call_id);
                let result = tool_call_result_content(all_messages, &call_id);
                (
                    format!("agent-process-tool-toggle-{group_id}-{index}"),
                    tool_name,
                    if error.is_some() {
                        "失败"
                    } else if result.is_some() {
                        "完成"
                    } else {
                        "等待结果"
                    }
                    .to_string(),
                    if error.is_some() {
                        p.danger
                    } else if result.is_some() {
                        p.ok
                    } else {
                        p.muted
                    },
                    if error.is_some() {
                        "×"
                    } else if result.is_some() {
                        "✓"
                    } else {
                        "…"
                    },
                )
            }
        };
        let mut item_card = col()
            .key(format!("agent-process-item-{group_id}-{item_index}"))
            .w_full()
            .gap(2.0)
            .radius(5.0)
            .fill(p.card)
            .border(1.0, p.border)
            .child(
                el().key(toggle_key)
                    .role("button")
                    .label(format!("展开{header}"))
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .radius(4.0)
                    .fill(p.card)
                    .hover_fill(p.hover)
                    .on_press(move |s: &mut State| {
                        if !s.agent_tool_detail_expanded.insert(detail_key.clone()) {
                            s.agent_tool_detail_expanded.remove(&detail_key);
                        }
                    })
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.0)
                            .px(6.0)
                            .py(4.0)
                            .child(
                                text(if detail_expanded { "▾" } else { "▸" })
                                    .font(theme::small())
                                    .color(p.muted),
                            )
                            .child(text(mark).font(theme::small()).color(tone))
                            .child(
                                text(header)
                                    .font(theme::LABEL)
                                    .color(p.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(muted(status, p)),
                    ),
            );
        if detail_expanded {
            match item {
                ProcessItem::Thinking { message, round } => {
                    let content = message.content.trim();
                    item_card = item_card.child(
                        if content.is_empty() {
                            muted("模型本轮直接请求工具。", p)
                        } else {
                            copy_text(content.to_string())
                                .font(theme::LABEL)
                                .color(p.text)
                                .wrap()
                        }
                        .key(format!("agent-process-thinking-{group_id}-{}", round - 1))
                        .padding(6.0)
                        .radius(4.0)
                        .fill(p.input),
                    );
                }
                ProcessItem::Tool { call, index } => {
                    let call_id = tool_call_id(call, *index);
                    let error = tool_call_result_error(all_messages, &call_id);
                    let result = tool_call_result_content(all_messages, &call_id);
                    let has_error = error.is_some();
                    if let Some(error) = error {
                        item_card = item_card.child(
                            copy_text(error)
                                .key(format!("agent-process-tool-error-{group_id}-{index}"))
                                .font(theme::small())
                                .color(p.danger)
                                .wrap(),
                        );
                    }
                    item_card = item_card.child(label("参数", p)).child(
                        copy_text(tool_call_arguments(call))
                            .key(format!("agent-process-tool-args-{group_id}-{index}"))
                            .font(theme::MONO)
                            .color(p.text)
                            .wrap()
                            .padding(6.0)
                            .radius(4.0)
                            .fill(p.input),
                    );
                    if let Some(result) = result {
                        item_card = item_card.child(label("结果", p)).child(
                            copy_text(result)
                                .key(format!("agent-process-tool-result-{group_id}-{index}"))
                                .font(theme::MONO)
                                .color(p.text)
                                .wrap()
                                .padding(6.0)
                                .radius(4.0)
                                .fill(p.input),
                        );
                    } else if !has_error {
                        item_card = item_card.child(muted("工具尚未返回结果", p));
                    }
                }
            }
        }
        card = card.child(item_card);
    }
    card
}

fn agent_message_row(s: &State, p: &Palette, message: &AgentMessage) -> El {
    let card = agent_message_card(s, p, message);
    let wrapper = row().w_full().items_start().child(card);
    if message.role == "user" {
        wrapper.justify_end()
    } else {
        wrapper.justify_start()
    }
}

fn agent_message_card(s: &State, p: &Palette, message: &AgentMessage) -> El {
    let role_label = match message.role.as_str() {
        "system" => "系统",
        "user" => "你",
        "assistant" => "助手",
        "tool" => "工具",
        _ => "消息",
    };
    let is_user = message.role == "user";
    let fill = if is_user {
        c(0x18, 0x16, 0x26)
    } else {
        p.card2
    };
    let border = if is_user {
        p.accent_alt.alpha(0.55)
    } else {
        p.border
    };
    let role_color = if is_user {
        p.accent_alt_strong
    } else {
        p.accent
    };
    let message_key = if message.id == "pending-user" {
        "agent-pending-user".to_string()
    } else {
        format!("agent-msg-{}", message.id)
    };
    let raw_message = message.content.clone();
    let mut card = col()
        .key(message_key)
        .on_secondary_press(
            move |_s: &mut State, _press: rune::PointerPress, tx: &mut Tx| {
                tx.copy(raw_message.clone());
            },
        )
        .max_w(if is_user { 248.0 } else { 282.0 })
        .padding(9.0)
        .gap(4.0)
        .radius(8.0)
        .fill(fill)
        .border(1.0, border)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text(role_label).font(theme::small()).color(role_color))
                .child(
                    text(fmt_time(message.created_at))
                        .font(theme::small())
                        .color(p.muted),
                ),
        );

    if !message.content.is_empty() {
        if message.role == "tool" {
            match serde_json::from_str::<Value>(&message.content) {
                Ok(value) => {
                    let error = json_error(value.get("error"));
                    let has_error = error.is_some();
                    if let Some(error) = error.clone() {
                        card = card.child(
                            col()
                                .key(format!("agent-tool-error-{}", message.id))
                                .w_full()
                                .padding(6.0)
                                .gap(2.0)
                                .radius(5.0)
                                .fill(p.danger.alpha(0.10))
                                .border(1.0, p.danger.alpha(0.42))
                                .child(text("工具执行失败").font(theme::small()).color(p.danger))
                                .child(copy_text(error).font(theme::LABEL).color(p.danger).wrap()),
                        );
                    }
                    let detail_key = format!("result:{}", message.id);
                    let expanded = s.agent_tool_detail_expanded.contains(&detail_key);
                    let label = if has_error {
                        "查看完整结果"
                    } else {
                        "查看工具结果"
                    };
                    card = card.child(
                        el().key(format!("agent-tool-result-toggle-{}", message.id))
                            .role("button")
                            .label(label)
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .radius(5.0)
                            .px(4.0)
                            .py(2.0)
                            .hover_fill(p.hover)
                            .on_press(move |s: &mut State| {
                                if !s.agent_tool_detail_expanded.insert(detail_key.clone()) {
                                    s.agent_tool_detail_expanded.remove(&detail_key);
                                }
                            })
                            .child(muted(
                                format!("{} {label}", if expanded { "▾" } else { "▸" }),
                                p,
                            )),
                    );
                    if expanded {
                        card = card.child(
                            copy_text(pretty_json(&value))
                                .key(format!("agent-tool-result-{}", message.id))
                                .font(theme::MONO)
                                .color(p.text)
                                .wrap()
                                .padding(6.0)
                                .radius(5.0)
                                .fill(p.input),
                        );
                    }
                }
                Err(_) => {
                    card = card.child(
                        copy_text(message.content.clone())
                            .font(theme::LABEL)
                            .color(p.text)
                            .wrap(),
                    );
                }
            }
        } else {
            card = card.child(agent_markdown_card(&message.content, p));
        }
    }

    card
}

fn agent_session_drawer(s: &State, p: &Palette) -> El {
    let mut list = col()
        .key("agent-session-list")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0);
    if s.agent_sessions.is_empty() {
        list = list.child(muted("还没有会话，点「新对话」开始。", p).wrap());
    }
    for session in &s.agent_sessions {
        let active = s.agent_session_id.as_deref() == Some(session.id.as_str());
        let title = if session.title.trim().is_empty() {
            "未命名会话".to_string()
        } else {
            session.title.clone()
        };
        let select_id = session.id.clone();
        let delete_id = session.id.clone();
        let select = el()
            .key(format!("agent-session-item-{}", session.id))
            .role("button")
            .label(format!("切换到会话 {title}"))
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .min_w(0.0)
            .h(34.0)
            .px(8.0)
            .center_y()
            .radius(6.0)
            .fill(if active {
                p.accent_alt.alpha(0.20)
            } else {
                p.card2
            })
            .border(1.0, if active { p.accent_alt } else { p.border })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.select_agent_session(select_id.clone()))
            .child(
                text(format!("{title}  ·  {}", fmt_time(session.updated_at)))
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted })
                    .truncate(),
            );
        let delete = button(
            format!("agent-session-delete-{}", session.id),
            "×",
            p,
            false,
        )
        .help(format!("删除会话 {title}"))
        .disabled(s.action_pending)
        .on_press(move |s: &mut State| {
            s.request_action(Action::DeleteAgentSession {
                id: delete_id.clone(),
            });
        });
        list = list.child(
            row()
                .w_full()
                .gap(5.0)
                .center_y()
                .child(select)
                .child(delete),
        );
    }
    let new_session = button("agent-session-drawer-new", "＋ 新对话", p, false)
        .disabled(s.project_id.is_none() || s.action_pending)
        .on_press(|s: &mut State| {
            s.request_action(Action::CreateAgentSession {
                project_id: s.project_id.clone(),
            });
        });
    let header = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(title("会话", p))
        .child(muted(format!("{} 个", s.agent_sessions.len()), p))
        .child(el().grow(1.0))
        .child(new_session)
        .child(
            button("agent-session-drawer-close", "×", p, false)
                .help("关闭会话侧栏")
                .on_press(|s: &mut State| s.agent_sessions_open = false),
        );
    col()
        .key("agent-session-drawer")
        .w(SESSION_DRAWER_WIDTH)
        .h_full()
        .min_h(0.0)
        .padding(9.0)
        .gap(7.0)
        .fill(p.panel2)
        .border(1.0, p.accent_alt.alpha(0.55))
        .child(header)
        .child(list)
}

fn agent_dock(s: &State, p: &Palette) -> El {
    if s.agent_collapsed {
        return col()
            .key("agent-dock")
            .w(38.0)
            .h_full()
            .shrink()
            .center()
            .fill(p.panel)
            .border(1.0, p.accent_alt.alpha(0.42))
            .child(
                el().key("agent-rail")
                    .role("button")
                    .label("展开 Agent")
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w(28.0)
                    .h_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .center()
                    .radius(7.0)
                    .fill(p.panel2)
                    .border(1.0, p.accent_alt.alpha(0.45))
                    .hover_fill(c(0x2b, 0x25, 0x48))
                    .on_press(|s: &mut State| s.agent_collapsed = false)
                    .child(
                        text("Agent")
                            .font(theme::small())
                            .color(p.accent_alt_strong),
                    ),
            );
    }
    let session_title = s
        .agent_session_id
        .as_ref()
        .and_then(|id| s.agent_sessions.iter().find(|x| &x.id == id))
        .map(|x| x.title.clone())
        .unwrap_or_else(|| "选择或新建会话".into());
    let session_select = el()
        .key("agent-session-select")
        .role("button")
        .label(format!("选择 Agent 会话：{session_title}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .fill(if s.agent_sessions_open {
            p.accent_alt.alpha(0.16)
        } else {
            p.input
        })
        .border(
            1.0,
            if s.agent_sessions_open {
                p.accent_alt
            } else {
                p.border
            },
        )
        .hover_fill(p.hover)
        .on_press(|s: &mut State| s.agent_sessions_open = !s.agent_sessions_open)
        .child(
            text(format!(
                "{session_title}  {}",
                if s.agent_sessions_open { "▴" } else { "▾" }
            ))
            .font(theme::LABEL)
            .color(p.accent_alt_strong)
            .truncate(),
        );
    let new_session = button("agent-new-session", "＋", p, false)
        .help("新建 Agent 会话")
        .disabled(s.project_id.is_none() || s.action_pending)
        .on_press(|s: &mut State| {
            let project_id = s.project_id.clone();
            s.request_action(Action::CreateAgentSession { project_id });
        });
    let header = row()
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(text("Agent").font(theme::TITLE).color(p.accent_alt_strong))
        .child(session_select)
        .child(new_session)
        .child(
            button("agent-collapse", "‹", p, false)
                .help("收起 Agent 栏")
                .on_press(|s: &mut State| {
                    s.agent_collapsed = true;
                    s.agent_sessions_open = false;
                }),
        );

    let mut messages = col()
        .scroll(ScrollSpec::stick_bottom())
        .key("agent-messages")
        .selection_group(true)
        .freeze_while_selected(true)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0);
    let pending_visible = s.agent_pending_user.as_ref().filter(|pending| {
        let same_session = s.agent_session_id.as_deref() == Some(pending.session_id.as_str())
            || (pending.session_id.is_empty() && s.agent_session_id.is_none());
        let persisted = s.agent_detail.as_ref().is_some_and(|detail| {
            detail.messages.iter().any(|message| {
                message.role == "user"
                    && message.content == pending.content
                    && message.created_at >= pending.created_at
            })
        });
        same_session && !persisted
    });
    let live_run_started_at = s
        .agent_run
        .as_ref()
        .filter(|run| !agent_run_is_persisted(s, run))
        .map(|run| run.started_at_ms)
        .filter(|started_at| *started_at > 0);
    if let Some(detail) = &s.agent_detail {
        if detail.messages.is_empty() && pending_visible.is_none() && s.agent_run.is_none() {
            let mut card = inset_card(p);
            card = card.child(label(
                "我是当前工程的助手，可以整理素材、创建作业或检查时间轴。",
                p,
            ));
            card = card.child(label("可以直接说：", p));
            let suggestions = [
                "列出当前工程的素材",
                "帮我创建一个图像作业",
                "读一下时间轴并告诉我还缺什么",
            ];
            for suggestion in suggestions {
                card = card.child(muted(format!("• {suggestion}"), p));
            }
            messages = messages.child(card);
        }
        let mut index = 0;
        while index < detail.messages.len() {
            let message = &detail.messages[index];
            if message.role == "assistant" && !message.tool_calls.is_empty() {
                let start = index;
                index += 1;
                while index < detail.messages.len() {
                    let next = &detail.messages[index];
                    if next.role == "tool"
                        || (next.role == "assistant" && !next.tool_calls.is_empty())
                    {
                        index += 1;
                    } else {
                        break;
                    }
                }
                let represented_by_live_run = live_run_started_at
                    .is_some_and(|started_at| detail.messages[start].created_at >= started_at);
                if !represented_by_live_run {
                    messages = messages.child(agent_process_group_card(
                        s,
                        p,
                        &detail.messages[start..index],
                        &detail.messages,
                    ));
                }
            } else {
                messages = messages.child(agent_message_row(s, p, message));
                index += 1;
            }
        }
        if let Some(pending) = pending_visible {
            let message = AgentMessage {
                id: "pending-user".into(),
                session_id: pending.session_id.clone(),
                role: "user".into(),
                content: pending.content.clone(),
                created_at: pending.created_at,
                tool_calls: Vec::new(),
                tool_call_id: None,
            };
            messages = messages.child(agent_message_row(s, p, &message));
        }
    } else if let Some(pending) = pending_visible {
        let message = AgentMessage {
            id: "pending-user".into(),
            session_id: pending.session_id.clone(),
            role: "user".into(),
            content: pending.content.clone(),
            created_at: pending.created_at,
            tool_calls: Vec::new(),
            tool_call_id: None,
        };
        messages = messages.child(agent_message_row(s, p, &message));
    } else if s.project_id.is_none() {
        messages = messages.child(muted("先从文件页选择或创建一个工程。", p));
    } else if s.agent_session_id.is_some() {
        messages = messages.child(muted("加载会话…", p));
    } else {
        messages = messages.child(muted("选择或新建一个会话。", p));
    }
    if let Some(run_card) = agent_run_card(s, p) {
        messages = messages.child(run_card);
    }

    let agent_running = s.agent_sending
        || s.agent_run.as_ref().is_some_and(|run| run.active)
        || s.agent_user_ask.is_some();
    let send_disabled = if agent_running {
        s.agent_cancelling
    } else {
        s.project_id.is_none() || s.agent_input.text.trim().is_empty() || s.action_pending
    };
    let send_label = if s.agent_cancelling {
        "暂停中…"
    } else if agent_running {
        "暂停"
    } else {
        "发送"
    };
    let mut composer = col()
        .key("agent-composer")
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .fill(if s.agent_drag_over {
            p.accent_alt.alpha(0.10)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if s.agent_drag_over {
                p.accent_alt
            } else {
                Color::TRANSPARENT
            },
        )
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);
    if s.agent_drag_over {
        composer = composer.child(muted("松开以引用素材到输入框", p));
    }
    let composer = composer
        .child(
            el().key("agent-composer-field")
                .w_full()
                .shrink()
                .child(
                    auto_grow(
                        area_field(
                            &s.agent_input,
                            "agent-input",
                            "输入消息，Ctrl+Space 发送，Enter 换行；拖入素材可引用",
                            0.0,
                            p,
                        )
                        .w_full()
                        .min_h(92.0)
                        .max_len(AGENT_INPUT_MAX_CHARS)
                        .pb(38.0)
                        .wrap_anywhere()
                        .return_inserts_newline(true)
                        .on_edit(|s: &mut State| &mut s.agent_input)
                        .on_input_key(|s: &mut State, event, _| {
                            if is_ctrl_space(event) {
                                if !s.agent_sending
                                    && s.agent_user_ask.is_none()
                                    && !s.agent_run.as_ref().is_some_and(|run| run.active)
                                {
                                    send_agent_message(s);
                                }
                                true
                            } else {
                                false
                            }
                        }),
                        4,
                        8,
                    )
                    .key("agent-input-scroll")
                    .w_full()
                    .shrink()
                    .min_h(92.0)
                    .max_h(200.0),
                )
                .child(
                    purple_button("agent-send", send_label, p)
                        .pin(None, None, Some(6.0), Some(6.0))
                        .disabled(send_disabled)
                        .on_press(|s: &mut State| {
                            if s.agent_sending
                                || s.agent_user_ask.is_some()
                                || s.agent_run.as_ref().is_some_and(|run| run.active)
                            {
                                s.cancel_agent_run();
                            } else {
                                send_agent_message(s);
                            }
                        }),
                ),
        )
        .accepts_payload(|_: &State, payload| payload.is::<AssetDragPayload>())
        .on_payload_hover(|s: &mut State, hover, _| {
            s.agent_drag_over = hover.over();
        })
        .on_payload_drop_as(|s: &mut State, payload: &AssetDragPayload, _, _| {
            s.insert_agent_asset_ref(payload);
        });
    col()
        .key("agent-dock")
        .w(s.layout.agent_width)
        .h_full()
        .min_h(0.0)
        .shrink()
        .fill(p.panel)
        .border(1.0, p.accent_alt.alpha(0.42))
        .shadow(2.0, 10.0, p.shadow_alt)
        .child(header)
        .child(with_scroll_bar(messages, p))
        .child(composer)
}

fn send_agent_message(s: &mut State) {
    let content = s.agent_input.text.trim().to_owned();
    let Some(project_id) = s.project_id.clone() else {
        return;
    };
    if content.is_empty()
        || s.action_pending
        || s.agent_sending
        || s.agent_user_ask.is_some()
        || s.agent_run.as_ref().is_some_and(|run| run.active)
    {
        return;
    }
    if content.chars().count() > AGENT_INPUT_MAX_CHARS {
        s.toast = Some(format!("Agent 输入最多 {AGENT_INPUT_MAX_CHARS} 个字符"));
        return;
    }
    s.agent_input.replace_text("");
    if let Some(session_id) = s.agent_session_id.clone() {
        s.queue_agent_user_message(session_id.clone(), content.clone());
        s.request_action(Action::SendAgentMessage {
            session_id,
            content,
        });
    } else {
        s.queue_agent_user_message(String::new(), content);
        s.agent_auto_send = true;
        s.request_action(Action::CreateAgentSession {
            project_id: Some(project_id),
        });
    }
}

fn is_ctrl_space(event: &rune::KeyEvent) -> bool {
    event.mods.ctrl
        && !event.mods.alt
        && !event.mods.shift
        && !event.mods.logo
        && (matches!(&event.key, rune::Key::Text(text) if text == " ")
            || event.key == rune::Key::Command(' '))
}

// ================================================================
// 工作台分发
// ================================================================
fn desk(s: &State, p: &Palette) -> DeskParts {
    match s.tab {
        Tab::Files => files_desk(s, p),
        Tab::Editor => editor_desk(s, p),
        Tab::Review => review_desk(s, p),
        Tab::Jobs => jobs_desk(s, p),
        Tab::Blockout => blockout_desk(s, p),
        Tab::Sources => sources_desk(s, p),
        Tab::Platforms => platforms_desk(s, p),
        Tab::Exports => exports_desk(s, p),
        Tab::Config => config_desk(s, p),
    }
}

// ================================================================
// 文件
// ================================================================
fn files_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    side = side.child(section_title(
        "工程",
        Some(format!("{}", s.projects.len())),
        p,
    ));
    let form = col()
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .radius(8.0)
        .fill(p.card)
        .border(1.0, p.border)
        .child(label("新工程", p))
        .child(
            text_field(&s.create_name, "new-project-name", "工程名", p)
                .on_edit(|s: &mut State| &mut s.create_name),
        )
        .child(label("工程目录", p))
        .child(
            text_field(
                &s.create_root,
                "new-project-root",
                "留空则保存到应用数据目录 projects/",
                p,
            )
            .on_edit(|s: &mut State| &mut s.create_root),
        )
        .child(
            button(
                "create-project",
                if s.action_pending {
                    "创建中…"
                } else {
                    "创建工程"
                },
                p,
                true,
            )
            .disabled(s.create_name.text.trim().is_empty() || s.action_pending)
            .on_press(|s: &mut State| {
                let name = s.create_name.text.trim().to_owned();
                let root_path = s.create_root.text.trim().to_owned();
                if name.is_empty() {
                    return;
                }
                s.create_name.replace_text("");
                s.request_action(Action::CreateProject { name, root_path });
            }),
        );
    side = side.child(form);
    let mut list = scroll_col()
        .key("project-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0);
    for project in &s.projects {
        let id = project.id.clone();
        let active = s.project_id.as_deref() == Some(project.id.as_str());
        let row_btn = el()
            .key(format!("project-{}", project.id))
            .role("button")
            .label(project.name.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(32.0)
            .px(8.0)
            .center_y()
            .gap(6.0)
            .radius(6.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.select_project(id.clone()))
            .child(
                text(project.name.clone())
                    .font(theme::LABEL)
                    .color(p.text)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                text(if project.status == "archived" {
                    "已归档"
                } else {
                    "进行中"
                })
                .font(theme::small())
                .color(state_color(&project.status, p)),
            );
        list = list.child(row_btn);
    }
    if s.projects.is_empty() {
        list = list.child(muted("还没有工程", p));
    }
    side = side.child(with_scroll_bar(list, p));

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    let Some(project) = s.project() else {
        return desk_parts(
            s,
            p,
            side,
            main.child(empty_panel(
                "从一个工程开始",
                "在左侧新建工程，再进入剪辑。",
                p,
            )),
            true,
        );
    };
    let project_id = project.id.clone();
    let header = panel(p).child(
        row()
            .w_full()
            .items_start()
            .justify_between()
            .gap(10.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(title(project.name.clone(), p))
                    .child(
                        muted(
                            format!(
                                "{} · revision {} · {}",
                                project.root_path,
                                project.revision,
                                fmt_time(project.updated_at)
                            ),
                            p,
                        )
                        .truncate(),
                    ),
            )
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(badge(
                        if project.status == "archived" {
                            "已归档"
                        } else {
                            "进行中"
                        },
                        state_color(&project.status, p),
                        p,
                    ))
                    .child({
                        let id = project_id.clone();
                        let next = if project.status == "archived" {
                            "active"
                        } else {
                            "archived"
                        };
                        let text_label = if project.status == "archived" {
                            "取消归档"
                        } else {
                            "归档"
                        };
                        button("archive-project", text_label, p, false)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.request_action(Action::UpdateProjectStatus {
                                    id: id.clone(),
                                    status: next.into(),
                                });
                            })
                    })
                    .child(
                        if s.delete_confirm.as_deref() == Some(project_id.as_str()) {
                            row()
                                .key("delete-confirm-group")
                                .gap(4.0)
                                .child(
                                    danger_button("delete-project-confirm", "确认删除", p)
                                        .on_press(move |s: &mut State| {
                                            let id = s.project_id.clone().unwrap_or_default();
                                            s.delete_confirm = None;
                                            if !id.is_empty() {
                                                s.request_action(Action::DeleteProject { id });
                                            }
                                        }),
                                )
                                .child(
                                    button("delete-project-cancel", "取消", p, false)
                                        .on_press(|s: &mut State| s.delete_confirm = None),
                                )
                        } else {
                            danger_button("delete-project", "删除", p).on_press({
                                let id = project_id.clone();
                                move |s: &mut State| s.delete_confirm = Some(id.clone())
                            })
                        },
                    ),
            ),
    );
    main = main.child(header);

    let mut stats_row = row().w_full().gap(8.0).flex_wrap();
    for (value, text_label) in [
        (format!("{}", s.assets.len()), "最近素材"),
        (format!("{}", s.review_summary.pending), "待审"),
        (format!("{}", s.review_summary.approved), "通过"),
        (format!("{}", s.review_summary.rework), "返工"),
        (format!("{}", s.review_summary.rejected), "打回"),
    ] {
        stats_row = stats_row.child(
            col()
                .grow(1.0)
                .min_w(88.0)
                .padding(10.0)
                .gap(2.0)
                .radius(8.0)
                .fill(p.card2)
                .border(1.0, p.border)
                .shadow(1.0, 4.0, p.shadow_alt)
                .child(text(value).font(theme::heading()).color(p.text))
                .child(muted(text_label, p)),
        );
    }
    main = main.child(
        panel(p)
            .child(section_title(
                "概览",
                Some(format!("revision {}", project.revision)),
                p,
            ))
            .child(stats_row),
    );

    let mut episodes_panel = panel(p)
        .key("project-episodes")
        .child(section_title(
            "集数",
            Some(format!("{} 集", s.episodes.len())),
            p,
        ))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    button("episode-new", "添加集数", p, true)
                        .disabled(s.project_id.is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.new_episode()),
                )
                .child(muted(
                    "集数属于当前工程，可在弹窗中编辑标题、简介和制作状态。",
                    p,
                )),
        );
    if s.episodes.is_empty() {
        episodes_panel = episodes_panel.child(muted("当前工程还没有集数。", p));
    } else {
        let mut episode_list = col().w_full().gap(5.0);
        for episode in &s.episodes {
            let id = episode.id.clone();
            let status_label = EPISODE_STATUSES
                .iter()
                .find(|(value, _)| *value == episode.status)
                .map(|(_, label)| *label)
                .unwrap_or(episode.status.as_str());
            let edit_id = id.clone();
            let delete_id = id.clone();
            let mut item = inset_card(p)
                .key(format!("episode-row-{}", episode.id))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(7.0)
                        .child(badge(format!("第 {} 集", episode.number), p.accent, p))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(
                                    text(episode.title.clone())
                                        .font(theme::TITLE)
                                        .color(p.text)
                                        .truncate(),
                                )
                                .child(
                                    muted(
                                        if episode.summary.trim().is_empty() {
                                            "暂无简介".into()
                                        } else {
                                            episode.summary.clone()
                                        },
                                        p,
                                    )
                                    .truncate(),
                                ),
                        )
                        .child(badge(status_label, state_color(&episode.status, p), p))
                        .child(
                            button(
                                format!("episode-edit-{}", episode.id),
                                "编辑",
                                p,
                                s.episode_selected.as_deref() == Some(episode.id.as_str()),
                            )
                            .on_press(move |s: &mut State| s.edit_episode(&edit_id)),
                        )
                        .child(
                            danger_button(format!("episode-delete-{}", episode.id), "删除", p)
                                .disabled(s.action_pending)
                                .on_press(move |s: &mut State| s.delete_episode(delete_id.clone())),
                        ),
                );
            if let Some(message) = &s.episode_message
                && s.episode_selected.as_deref() == Some(episode.id.as_str())
            {
                item = item.child(
                    copy_text(message.clone())
                        .font(theme::small())
                        .color(p.muted),
                );
            }
            episode_list = episode_list.child(item);
        }
        episodes_panel = episodes_panel.child(episode_list);
    }
    main = main.child(episodes_panel);

    let mut recent = panel(p).child(section_title("最近素材", Some("点击进剪辑查看".into()), p));
    if s.assets.is_empty() {
        recent = recent.child(muted("还没有素材；进剪辑导入或生成。", p));
    } else {
        let mut recent_list = col().w_full().gap(5.0);
        for asset in s.assets.iter().take(12) {
            let id = asset.id.clone();
            let btn = el()
                .key(format!("recent-asset-{}", asset.id))
                .role("button")
                .label(asset.rel_path.clone())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .h(32.0)
                .px(8.0)
                .center_y()
                .gap(8.0)
                .radius(6.0)
                .fill(p.panel2)
                .border(1.0, p.border)
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    s.selected_asset_id = Some(id.clone());
                    s.set_tab(Tab::Editor);
                })
                .child(
                    text(asset.kind.clone())
                        .font(theme::small())
                        .color(p.accent),
                )
                .child(
                    text(asset.file_name().to_string())
                        .font(theme::LABEL)
                        .color(p.text)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(badge(
                    asset.review_state.clone(),
                    state_color(&asset.review_state, p),
                    p,
                ));
            recent_list = recent_list.child(btn);
        }
        recent = recent.child(recent_list);
    }
    main = main.child(recent);

    main = main.child(adobe_panel(s, p));
    main = main.child(pack_panel(s, p));
    main = main.child(export_panel(s, p));

    desk_parts(s, p, side, main, true)
}

fn episode_dialog(s: &State, p: &Palette) -> El {
    let selected = s
        .episode_selected
        .as_deref()
        .and_then(|id| s.episodes.iter().find(|episode| episode.id == id));
    let status = EPISODE_STATUSES[s.episode_status.min(EPISODE_STATUSES.len() - 1)].1;
    let field_box = |label_text: &'static str, field: El| -> El {
        col()
            .w_full()
            .gap(3.0)
            .child(label(label_text, p))
            .child(field)
    };
    let mut body = scroll_col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(muted("集数归属当前工程；留空序号时由服务端按顺序生成。", p))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .items_start()
                .child(
                    field_box(
                        "集数序号",
                        text_field(&s.episode_number, "episode-number", "留空自动编号", p)
                            .on_edit(|s: &mut State| &mut s.episode_number),
                    )
                    .w(180.0),
                )
                .child(
                    field_box(
                        "标题",
                        text_field(&s.episode_title, "episode-title", "集数标题", p)
                            .on_edit(|s: &mut State| &mut s.episode_title),
                    )
                    .grow(1.0),
                )
                .child(col().gap(3.0).child(label("制作状态", p)).child(
                    button("episode-status", status, p, false).on_press(|s: &mut State| {
                        s.episode_status = (s.episode_status + 1) % EPISODE_STATUSES.len();
                    }),
                )),
        )
        .child(field_box(
            "简介",
            area_field(
                &s.episode_summary,
                "episode-summary",
                "本集剧情 / 制作说明",
                110.0,
                p,
            )
            .on_edit(|s: &mut State| &mut s.episode_summary),
        ));
    if let Some(message) = &s.episode_message {
        body = body.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("不能") || message.contains("必须") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    body = body.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                purple_button("episode-save", "保存集数", p)
                    .disabled(s.action_pending || s.episode_title.text.trim().is_empty())
                    .on_press(|s: &mut State| s.save_episode()),
            )
            .child(
                button("episode-cancel", "取消", p, false)
                    .on_press(|s: &mut State| s.episode_editor_open = false),
            ),
    );
    let box_col = col()
        .key("episode-dialog-box")
        .w(640.0)
        .h(540.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(
                    selected
                        .map(|episode| format!("编辑第 {} 集", episode.number))
                        .unwrap_or_else(|| "添加集数".into()),
                    p,
                ))
                .child(muted("悬浮编辑", p))
                .child(el().grow(1.0))
                .child(
                    button("episode-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.episode_editor_open = false),
                ),
        )
        .child(body);
    dialog_shell(box_col)
}

fn adobe_panel(s: &State, p: &Palette) -> El {
    let project_id = s.project_id.clone();
    let branch_id = s.current_branch().map(|b| b.id.clone());
    let mut panel_box = panel(p).key("adobe-panel").child(section_title(
        "Adobe 工程",
        Some("PSD 往返 / FLA / Premiere 交换包".into()),
        p,
    ));
    let row_box = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            button("open-adobe-project", "打开 Adobe 工程…", p, true)
                .disabled(project_id.is_none())
                .on_press(|s: &mut State| s.open_adobe_dialog()),
        )
        .child(
            button("adobe-export-fla", "导出 FLA", p, false)
                .disabled(project_id.is_none() || s.action_pending)
                .on_press({
                    let pid = project_id.clone().unwrap_or_default();
                    let bid = branch_id.clone();
                    move |s: &mut State| {
                        if !pid.is_empty() {
                            s.request_action(Action::AdobeExportFla {
                                project_id: pid.clone(),
                                branch_id: bid.clone(),
                                filename: None,
                            });
                        }
                    }
                }),
        )
        .child(
            button("adobe-export-premiere", "导出 Premiere 交换包", p, false)
                .disabled(project_id.is_none() || s.action_pending)
                .on_press({
                    let pid = project_id.clone().unwrap_or_default();
                    let bid = branch_id.clone();
                    move |s: &mut State| {
                        if !pid.is_empty() {
                            s.request_action(Action::AdobeExportPremiere {
                                project_id: pid.clone(),
                                branch_id: bid.clone(),
                            });
                        }
                    }
                }),
        );
    panel_box = panel_box.child(row_box);
    if s.adobe_dialog_open {
        panel_box = panel_box.child(muted("Adobe 工程对话框已打开（在窗口上方）。", p));
    } else if !s.adobe_filename.is_empty() {
        panel_box = panel_box.child(muted(format!("最近处理：{}", s.adobe_filename), p));
    }
    panel_box
}

fn adobe_dialog(s: &State, p: &Palette) -> El {
    let mut box_col = col()
        .key("adobe-dialog-box")
        .w(700.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .accepts_extensions(&["psd", "fla", "xfl", "prproj"])
        .on_drop_files(|s: &mut State, files: &[std::path::PathBuf], _tx: &mut rune::Tx| {
            if let Some(path) = files.first() {
                s.adobe_path = TextEdit::new(path.display().to_string());
                s.submit_adobe_open();
            }
        })
        .child(
            row()
                .key("adobe-head")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title("打开 Adobe 工程", p))
                .child(el().grow(1.0))
                .child(
                    button("adobe-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.adobe_dialog_open = false),
                ),
        )
        .child(muted(
            "输入或拖入 .psd / .fla / .prproj 文件路径；解析后 PSD 可进 P 图，FLA/PR 可导入为新分支。",
            p,
        ).key("adobe-hint"))
        .child(
            row()
                .key("adobe-path-row")
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    text_field(
                        &s.adobe_path,
                        "adobe-path",
                        "例如 C:\\path\\project.psd / .fla / .prproj",
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.adobe_path)
                    .on_submit(|s: &mut State, _| s.submit_adobe_open())
                    .grow(1.0),
                )
                .child(
                    button("adobe-open-submit", if s.action_pending { "解析中…" } else { "读取并解析" }, p, true)
                        .disabled(s.action_pending || s.adobe_path.text.trim().is_empty())
                        .on_press(|s: &mut State| s.submit_adobe_open()),
                ),
        );
    if !s.adobe_filename.is_empty() {
        box_col = box_col.child(
            muted(format!("文件：{}", s.adobe_filename), p)
                .truncate()
                .key("adobe-filename"),
        );
    }
    if let Some(err) = &s.adobe_error {
        box_col = box_col.child(
            copy_text(err.clone())
                .font(theme::LABEL)
                .color(p.danger)
                .wrap()
                .key("adobe-error"),
        );
    }
    if let Some(doc) = &s.adobe_document {
        let format_label = match doc.format.as_str() {
            "psd" => "Photoshop (.psd)",
            "fla" => "Animate (.fla)",
            "prproj" => "Premiere (.prproj)",
            other => other,
        };
        let mut summary = row()
            .key("adobe-summary")
            .w_full()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(badge(format_label.to_string(), p.accent_alt, p))
            .child(muted(format!("{} × {}", doc.width, doc.height), p));
        if doc.fps > 0.0 {
            summary = summary.child(muted(format!("{:.2} fps", doc.fps), p));
        }
        if doc.format == "psd" {
            summary = summary.child(muted(format!("{} 个可编辑图层", doc.layer_count), p));
        }
        if doc.format == "fla" {
            summary = summary.child(muted(
                format!("{} 帧 · {} 库位图", doc.clips.len(), doc.bitmaps.len()),
                p,
            ));
        }
        if doc.format == "prproj" {
            summary = summary.child(muted(format!("{} 个序列", doc.sequences.len()), p));
        }
        box_col = box_col.child(summary);
        if doc.format == "psd" {
            let layers: Vec<String> = doc
                .layers
                .iter()
                .take(6)
                .map(|l| format!("{}{}", l.name, if l.visible { "" } else { "（隐藏）" }))
                .collect();
            box_col = box_col.child(
                muted(
                    format!(
                        "图层：{}{}；保存时用「保存为 PSD」写回真正分层 PSD。",
                        layers.join(" / "),
                        if doc.layers.len() > 6 { " …" } else { "" }
                    ),
                    p,
                )
                .wrap()
                .key("adobe-psd-note"),
            );
        }
        if doc.format == "prproj" && !doc.sequences.is_empty() {
            let current = doc
                .sequences
                .iter()
                .find(|seq| seq.index == s.adobe_sequence)
                .or_else(|| doc.sequences.first());
            let label = current
                .map(|s| {
                    format!(
                        "序列：{} · {} 片段 · {} 轨",
                        s.name, s.clip_count, s.track_count
                    )
                })
                .unwrap_or_else(|| "选择序列".into());
            box_col = box_col.child(button("adobe-cycle-sequence", label, p, false).on_press(
                |s: &mut State| {
                    if let Some(doc) = &s.adobe_document {
                        if !doc.sequences.is_empty() {
                            let pos = doc
                                .sequences
                                .iter()
                                .position(|x| x.index == s.adobe_sequence)
                                .map(|i| (i + 1) % doc.sequences.len())
                                .unwrap_or(0);
                            s.adobe_sequence = doc.sequences[pos].index;
                        }
                    }
                },
            ));
        }
        for (wi, warning) in doc.warnings.iter().take(4).enumerate() {
            box_col = box_col.child(
                text(warning.clone())
                    .font(theme::small())
                    .color(p.warn)
                    .wrap()
                    .key(format!("adobe-warning-{wi}")),
            );
        }
        if doc.format == "fla" || doc.format == "prproj" {
            box_col = box_col
                .child(
                    text_field(
                        &s.adobe_branch_name,
                        "adobe-branch-name",
                        "导入后的新分支名称",
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.adobe_branch_name)
                    .key("adobe-branch-field"),
                )
                .child(
                    row()
                        .key("adobe-import-row")
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            button("adobe-psd-import", "导入为新分支", p, true)
                                .disabled(s.action_pending)
                                .on_press(|s: &mut State| s.submit_adobe_import()),
                        )
                        .child(muted(
                            "导入后生成新分支；PR 片段按同名素材绑定，未绑定片段仍保留轨道与时长。",
                            p,
                        )),
                );
        }
        if let Some(result) = &s.adobe_import_result {
            box_col = box_col.child(
                inset_card(p).key("adobe-import-result").child(
                    text(format!(
                        "已导入分支「{}」：{} 轨 / {} 片段",
                        result.branch_name, result.track_count, result.clip_count
                    ))
                    .font(theme::LABEL)
                    .color(p.ok),
                ),
            );
            box_col = box_col.child(
                row()
                    .key("adobe-result-row")
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(purple_button("adobe-go-editor", "去剪辑查看", p).on_press(
                        |s: &mut State| {
                            s.adobe_dialog_open = false;
                            s.set_tab(Tab::Editor);
                        },
                    ))
                    .child(
                        button("adobe-close-result", "关闭", p, false)
                            .on_press(|s: &mut State| s.adobe_dialog_open = false),
                    ),
            );
        }
    }
    if s.adobe_document
        .as_ref()
        .is_some_and(|d| d.format == "psd" && d.layer_count > 0)
    {
        box_col = box_col.child(
            row()
                .key("adobe-psd-actions")
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    purple_button("adobe-open-photo-dialog", "在 P 图中编辑", p)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.use_adobe_psd_in_photo()),
                )
                .child(
                    button("adobe-close-psd", "取消", p, false)
                        .on_press(|s: &mut State| s.adobe_dialog_open = false),
                ),
        );
    }
    if s.adobe_document.is_none() {
        box_col = box_col.child(
            row()
                .key("adobe-cancel-row")
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    button("adobe-cancel", "取消", p, false)
                        .on_press(|s: &mut State| s.adobe_dialog_open = false),
                ),
        );
    }
    el().key("adobe-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.6))
        .child(box_col)
}

// ================================================================
// 文件页复用的工程打包 / 导出面板
// ================================================================
const EXPORT_DIR_WARN_BYTES: u64 = 5 * 1024 * 1024 * 1024;

fn pack_panel(s: &State, p: &Palette) -> El {
    let Some(project_id) = s.project_id.clone() else {
        return panel(p);
    };
    let mut list = col().w_full().gap(5.0);
    for pack in &s.packs {
        let reveal_path = pack.file_path.clone().unwrap_or_default();
        let mut pack_row = row()
            .key(format!("pack-record-{}", pack.id))
            .role("button")
            .label(format!("工程包 {}，双击打开所在位置", short_id(&pack.id)))
            .help("双击在文件管理器中打开所在位置")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(6.0)
            .fill(p.panel2)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .child(
                text(format!("{}…", short_id(&pack.id)))
                    .font(theme::MONO)
                    .color(p.text),
            )
            .child(muted(fmt_bytes(pack.size_bytes), p))
            .child(muted(fmt_time(pack.created_at), p))
            .child(el().grow(1.0))
            .child(
                muted(
                    pack.file_path
                        .clone()
                        .unwrap_or_else(|| format!("/api/v1/packs/{}/file", pack.id)),
                    p,
                )
                .truncate(),
            )
            .child(muted("双击定位", p));
        if !reveal_path.is_empty() {
            pack_row = pack_row.on_double_press(move |s: &mut State| {
                s.request_action(Action::RevealExportFile {
                    path: reveal_path.clone(),
                });
            });
        }
        list = list.child(pack_row);
    }
    if s.packs.is_empty() {
        list = list.child(muted("还没有打包记录", p));
    }
    panel(p)
        .child(section_title(
            "工程打包",
            Some(format!("{}", s.packs.len())),
            p,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    button(
                        "create-pack",
                        if s.action_pending {
                            "打包中…"
                        } else {
                            "打包工程"
                        },
                        p,
                        true,
                    )
                    .disabled(s.action_pending)
                    .on_press(move |s: &mut State| {
                        let project_id = s.project_id.clone().unwrap_or_default();
                        if !project_id.is_empty() {
                            s.request_action(Action::CreatePack { project_id });
                        }
                    }),
                )
                .child(muted("生成 .sdwpack（manifest + 素材文件）", p)),
        )
        .child(list)
        .child(muted(format!("工程目录：{}", project_id), p).truncate())
}

fn export_panel(s: &State, p: &Palette) -> El {
    let branch_id = s.current_branch().map(|b| b.id.clone());
    let branch_name = s
        .current_branch()
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "主分支".into());
    let jianying_ready = s
        .export_check
        .as_ref()
        .and_then(|check| check.timeline.as_ref())
        .is_some();
    let export_dir = s
        .export_check
        .as_ref()
        .and_then(|check| check.export_dir.clone());
    let export_total_bytes = s
        .export_check
        .as_ref()
        .map(|check| check.export_total_bytes)
        .unwrap_or(0);
    let export_dir_large = export_total_bytes > EXPORT_DIR_WARN_BYTES;
    let mut body = panel(p).child(section_title(
        "导出",
        Some(format!("{} 条记录", s.exports.len())),
        p,
    ));
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            button(
                "create-export",
                if s.action_pending {
                    "导出中…"
                } else {
                    "导出 MP4"
                },
                p,
                true,
            )
            .disabled(
                branch_id.is_none()
                    || s.action_pending
                    || s.export_check.as_ref().is_some_and(|check| !check.ok),
            )
            .on_press(move |s: &mut State| {
                let Some(project_id) = s.project_id.clone() else {
                    return;
                };
                let branch_id = s.current_branch().map(|b| b.id.clone());
                s.request_action(Action::CreateExport {
                    project_id,
                    branch_id,
                });
            }),
        )
        .child(
            button(
                "create-jianying-export",
                if s.action_pending {
                    "生成剪映草稿中…"
                } else {
                    "一键导出到剪映"
                },
                p,
                false,
            )
            .disabled(branch_id.is_none() || s.action_pending || !jianying_ready)
            .help("生成剪映草稿并自动装入剪映草稿库、启动剪映")
            .on_press(move |s: &mut State| {
                let Some(project_id) = s.project_id.clone() else {
                    return;
                };
                let branch_id = s.current_branch().map(|b| b.id.clone());
                s.request_action(Action::CreateJianYingExport {
                    project_id,
                    branch_id,
                });
            }),
        )
        .child(
            button("refresh-export", "重新检查", p, false)
                .on_press(|s: &mut State| s.start_refresh()),
        )
        .child(
            button("open-export-dir", "打开导出目录", p, false)
                .disabled(export_dir.is_none() || s.action_pending)
                .help("在系统文件管理器中打开导出目录")
                .on_press(|s: &mut State| {
                    let Some(path) = s
                        .export_check
                        .as_ref()
                        .and_then(|check| check.export_dir.clone())
                    else {
                        return;
                    };
                    s.request_action(Action::OpenExportDirectory { path });
                }),
        )
        .child(
            text(format!("当前分支：{branch_name}"))
                .font(theme::LABEL)
                .color(p.text),
        )
        .child(muted(
            "时间轴 → H.264 MP4 或剪映草稿；导出到剪映会自动安装并启动剪映",
            p,
        ));
    body = body.child(actions);
    if let Some(msg) = &s.export_message {
        body = body.child(
            inset_card(p)
                .key("export-message")
                .child(copy_text(msg.clone()).font(theme::LABEL).color(p.ok).wrap()),
        );
    }
    if export_dir_large {
        body = body.child(
            inset_card(p)
                .key("export-dir-warning")
                .border(1.0, p.warn.alpha(0.75))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(badge("空间提醒", p.warn, p))
                        .child(
                            text(format!(
                                "导出目录已占用 {}，超过 5 GB，建议清理旧导出",
                                fmt_bytes(export_total_bytes)
                            ))
                            .font(theme::LABEL)
                            .color(p.warn)
                            .grow(1.0)
                            .wrap(),
                        ),
                )
                .child(if let Some(dir) = &export_dir {
                    copy_text(dir.clone())
                        .font(theme::MONO)
                        .color(p.muted)
                        .w_full()
                        .wrap()
                } else {
                    muted("导出目录不可用", p)
                }),
        );
    }
    if let Some(check) = &s.export_check {
        body = body.child(
            text(if check.ok {
                "可以导出".to_string()
            } else {
                format!("有 {} 个问题会阻止导出", check.blockers.len())
            })
            .font(theme::LABEL)
            .color(if check.ok { p.ok } else { p.danger }),
        );
        if let Some(tl) = &check.timeline {
            body = body.child(muted(
                format!(
                    "主轨 {} 段 · 叠加 {} 段 · 音频 {} 段 · 字幕 {} 条 · {:.1}s · {}×{}",
                    tl.video_clips,
                    tl.overlay_clips,
                    tl.audio_clips,
                    tl.subtitles,
                    tl.duration_ms as f64 / 1000.0,
                    tl.width,
                    tl.height
                ),
                p,
            ));
        }
        for issue in &check.blockers {
            body = body.child(
                text(format!("阻止：{}", issue.message))
                    .font(theme::LABEL)
                    .color(p.danger)
                    .wrap(),
            );
        }
        for issue in check
            .warnings
            .iter()
            .filter(|issue| issue.code != "export_dir_large")
        {
            body = body.child(
                text(format!("提示：{}", issue.message))
                    .font(theme::LABEL)
                    .color(p.warn)
                    .wrap(),
            );
        }
    }
    let mut list = col().w_full().gap(5.0);
    for record in &s.exports {
        let format = if record.format.is_empty() {
            "mp4"
        } else {
            record.format.as_str()
        };
        let filename = if record.filename.is_empty() {
            format!("{}.{format}", short_id(&record.id))
        } else {
            record.filename.clone()
        };
        let reveal_path = record
            .file_path
            .clone()
            .or_else(|| export_dir.clone())
            .unwrap_or_default();
        let mut record_row = row()
            .key(format!("export-record-{}", record.id))
            .role("button")
            .label(format!("{filename}，双击打开所在位置"))
            .help("双击在文件管理器中打开所在位置")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .h(34.0)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(6.0)
            .fill(p.panel2)
            .border(1.0, p.border)
            .hover_fill(p.hover)
            .child(
                text(format!("{}…", short_id(&record.id)))
                    .font(theme::MONO)
                    .color(p.text),
            )
            .child(badge(format!(".{format}"), p.accent, p))
            .child(muted(filename, p).truncate())
            .child(muted(fmt_bytes(record.size_bytes), p))
            .child(muted(fmt_time(record.created_at), p))
            .child(el().grow(1.0))
            .child(
                muted(
                    format!(
                        "分支 {}",
                        record
                            .branch_id
                            .as_deref()
                            .map(short_id)
                            .unwrap_or_else(|| "—".into())
                    ),
                    p,
                )
                .truncate(),
            )
            .child(muted("双击定位", p));
        if !reveal_path.is_empty() {
            record_row = record_row.on_double_press(move |s: &mut State| {
                s.request_action(Action::RevealExportFile {
                    path: reveal_path.clone(),
                });
            });
        }
        list = list.child(record_row);
    }
    if s.exports.is_empty() {
        list = list.child(muted("还没有导出记录", p));
    }
    body.child(list)
}

// ================================================================
// 剪辑
// ================================================================
fn editor_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    let Some(project_id) = s.project_id.clone() else {
        side = side.child(section_title("素材库", Some("0".into()), p));
        side = side.child(muted("先选一个工程。", p));
        let main = col()
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .child(empty_panel(
                "从一个工程开始",
                "在「文件」页新建或选择工程；进入后左栏会变成素材库，中间是预览和时间轴或 P 图。",
                p,
            ));
        return desk_parts(s, p, side, main, false);
    };

    let visible = s.filtered_assets();
    side = side.child(section_title(
        "素材库",
        Some(format!("{}/{}", visible.len(), s.assets.len())),
        p,
    ));
    side = side.child(
        text_field(&s.asset_query, "asset-search", "搜索文件名 / 类型", p)
            .on_edit(|s: &mut State| &mut s.asset_query),
    );
    let kind_label = ASSET_KINDS[s.asset_kind.min(ASSET_KINDS.len() - 1)].1;
    let review_label = REVIEW_FILTERS[s.asset_review.min(REVIEW_FILTERS.len() - 1)].1;
    let quality_label = QUALITY_FILTERS[s.asset_quality.min(QUALITY_FILTERS.len() - 1)].1;
    side = side.child(
        col()
            .w_full()
            .gap(5.0)
            .child(
                button("asset-kind-filter", format!("类型：{kind_label}"), p, false)
                    .w_full()
                    .on_press(|s: &mut State| {
                        s.asset_kind = (s.asset_kind + 1) % ASSET_KINDS.len();
                    }),
            )
            .child(
                button(
                    "asset-review-filter",
                    format!("审阅：{review_label}"),
                    p,
                    false,
                )
                .w_full()
                .on_press(|s: &mut State| {
                    s.asset_review = (s.asset_review + 1) % REVIEW_FILTERS.len();
                }),
            )
            .child(
                button(
                    "asset-quality-filter",
                    format!("体检：{quality_label}"),
                    p,
                    false,
                )
                .w_full()
                .on_press(|s: &mut State| {
                    s.asset_quality = (s.asset_quality + 1) % QUALITY_FILTERS.len();
                }),
            ),
    );

    let mut asset_list = scroll_col()
        .key("asset-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0);
    for asset in &visible {
        let id = asset.id.clone();
        let fname = asset.file_name().to_string();
        let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
        let active = s.selected_asset_id.as_deref() == Some(asset.id.as_str());
        let drag_id = id.clone();
        let drag_name = fname.clone();
        let select_id = id.clone();
        let select_fname = fname.clone();
        let btn = el()
            .key(format!("asset-{}", asset.id))
            .role("button")
            .label(asset.rel_path.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .on_drag_payload(move |_: &State| {
                Some(
                    DragPayload::new(AssetDragPayload {
                        id: drag_id.clone(),
                        name: drag_name.clone(),
                    })
                    .with_tag("text/asset-id"),
                )
            })
            .drag_preview_label(format!("素材：{}", asset.file_name()))
            .w_full()
            .padding(7.0)
            .gap(5.0)
            .radius(8.0)
            .fill(if active { c(0x1b, 0x20, 0x30) } else { p.card2 })
            .border(1.0, if active { p.accent_alt } else { p.border })
            .hover_fill(c(0x1d, 0x22, 0x2d))
            .on_press(move |s: &mut State| {
                s.select_editor_asset(select_id.clone(), select_fname.clone(), is_psd);
            })
            .child(
                row()
                    .w_full()
                    .gap(7.0)
                    .center_y()
                    .child(if matches!(asset.kind.as_str(), "image" | "video") {
                        asset_thumbnail(s, asset, "asset-thumb", 52.0, 42.0, p)
                    } else {
                        el().w(52.0)
                            .h(42.0)
                            .center()
                            .radius(6.0)
                            .fill(p.input)
                            .border(1.0, p.border)
                            .child(text(asset.kind.clone()).font(theme::small()).color(p.muted))
                    })
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(asset.file_name().to_string())
                                    .font(theme::LABEL)
                                    .color(p.text)
                                    .truncate(),
                            )
                            .child(
                                muted(
                                    format!(
                                        "{} · {} · {}",
                                        asset.kind, asset.review_state, asset.quality
                                    ),
                                    p,
                                )
                                .truncate(),
                            ),
                    ),
            );
        asset_list = asset_list.child(btn);
    }
    if visible.is_empty() {
        asset_list = asset_list.child(muted("没有匹配的素材。", p));
    }
    side = side.child(with_scroll_bar(asset_list, p));

    let mut main = col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    let project_name = s.project().map(|pr| pr.name.clone()).unwrap_or_default();
    let branch_name = s
        .current_branch()
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "main".into());
    let revision = s.timeline.as_ref().map(|t| t.revision).unwrap_or(0);
    let clip_count = s
        .timeline_doc
        .as_ref()
        .map(timeline::clip_count)
        .unwrap_or(0);
    let timeline_mode = s.editor_view == EditorView::Timeline;
    let photo_mode = s.editor_view == EditorView::Photo;
    let mode_timeline = button("editor-mode-timeline", "剪辑 / 时间轴", p, timeline_mode).on_press(
        |s: &mut State| {
            s.editor_view = EditorView::Timeline;
        },
    );
    let mode_photo =
        button("editor-mode-photo", "P 图", p, photo_mode).on_press(|s: &mut State| {
            s.pause_timeline_playback();
            s.stop_editor_video();
            s.editor_view = EditorView::Photo;
            let target = s
                .selected_asset()
                .cloned()
                .filter(|a| a.kind == "image" || a.rel_path.to_lowercase().ends_with(".psd"))
                .or_else(|| {
                    s.assets
                        .iter()
                        .find(|a| a.kind == "image" || a.rel_path.to_lowercase().ends_with(".psd"))
                        .cloned()
                });
            if let Some(asset) = target {
                let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
                let title = asset.file_name().to_string();
                s.open_photo_asset(asset.id, title, is_psd);
            }
        });
    main = main.child(
        row()
            .key("editor-head")
            .w_full()
            .center_y()
            .gap(8.0)
            .child(text(project_name).font(theme::TITLE).color(p.text))
            .child(badge(format!("分支 {branch_name}"), p.accent_alt, p))
            .child(muted(format!("revision {revision}"), p))
            .child(muted(format!("{clip_count} 个片段"), p))
            .child(el().grow(1.0))
            .child(mode_timeline)
            .child(mode_photo)
            .child(muted(format!("工程 {project_id}"), p).truncate()),
    );

    if photo_mode {
        main = main.child(photo_view(s, p));
        return desk_parts(s, p, side, main, false);
    }

    let selected = s.selected_asset();
    let mut preview = panel(p).key("editor-preview").grow(1.0).min_h(150.0);
    let photo_ready =
        selected.is_some_and(|a| s.photo_doc.as_ref().is_some_and(|d| d.asset_id == a.id));
    let mut screen = col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .center()
        .gap(6.0)
        .radius(8.0)
        .fill(c(0x0b, 0x0e, 0x12))
        .border(1.0, p.border);
    if s.timeline_preview_gap {
        screen = screen.child(
            el().key("editor-timeline-gap")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .radius(6.0)
                .fill(c(0x05, 0x07, 0x0a)),
        );
    } else if photo_ready {
        if let Some(doc) = &s.photo_doc {
            screen = screen.padding(6.0).child(
                el().key("editor-image-preview")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .clip_rounded(6.0)
                    .pixels_fit(doc.pixels(), SurfaceFit::Fit),
            );
        }
    } else if let Some(asset) = selected {
        if asset.kind == "image" {
            if let Some(pixels) = s.thumbnail(&asset.id) {
                screen = screen.padding(6.0).child(
                    el().key("editor-image-preview")
                        .w_full()
                        .h_full()
                        .clip_rounded(6.0)
                        .pixels_fit(pixels, SurfaceFit::Fit),
                );
            } else {
                screen = screen
                    .child(text("图片素材").font(theme::heading()).color(p.accent))
                    .child(muted("正在加载图片缩略图…", p));
            }
        } else if asset.kind == "video" {
            let video_active = s.editor_video_asset_id.as_deref() == Some(asset.id.as_str());
            let video_loading = video_active && s.editor_video_loading;
            let video_error = video_active.then(|| s.editor_video_error.clone()).flatten();
            let video_ready = video_active && s.editor_video.is_some() && video_error.is_none();
            if video_ready {
                if let Some(video) = s.editor_video.as_ref() {
                    screen = screen.padding(6.0).child(
                        el().key("editor-video-player")
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .clip_rounded(6.0)
                            .pixels_fit(video.pixels(), SurfaceFit::Fit)
                            .on_press(|s: &mut State| s.toggle_timeline_playback()),
                    );
                    screen = screen.child(video_controls("editor", video, p));
                }
            } else {
                if let Some(pixels) = s.thumbnail(&asset.id) {
                    let play_id = asset.id.clone();
                    screen = screen.padding(6.0).child(
                        el().key("editor-video-thumbnail")
                            .role("button")
                            .label(format!("播放视频 {}", asset.file_name()))
                            .help("点击播放视频")
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .w_full()
                            .grow(1.0)
                            .min_h(0.0)
                            .clip_rounded(6.0)
                            .pixels_fit(pixels, SurfaceFit::Fit)
                            .on_press(move |s: &mut State| s.open_editor_video(play_id.clone())),
                    );
                } else if s.thumb_failed.contains(&asset.id) {
                    screen = screen.child(muted("视频缩略图生成失败，仍可直接播放。", p));
                } else {
                    screen = screen.child(muted("正在加载视频缩略图…", p));
                }
                let play_id = asset.id.clone();
                let play_label = if video_loading {
                    "正在加载视频…"
                } else if video_error.is_some() {
                    "重试播放"
                } else {
                    "▶ 播放视频"
                };
                screen = screen.child(
                    button("editor-video-play", play_label, p, true)
                        .disabled(video_loading)
                        .on_press(move |s: &mut State| s.open_editor_video(play_id.clone())),
                );
                if let Some(error) = video_error {
                    screen = screen.child(
                        copy_text(format!("视频播放失败：{error}"))
                            .font(theme::BODY)
                            .color(p.danger)
                            .wrap(),
                    );
                }
            }
        } else {
            screen = screen
                .child(
                    text(match asset.kind.as_str() {
                        "video" => "视频素材",
                        "audio" => "音频素材",
                        "text" => "文本素材",
                        _ => "其它素材",
                    })
                    .font(theme::heading())
                    .color(p.accent),
                )
                .child(
                    text(asset.rel_path.clone())
                        .font(theme::MONO)
                        .color(p.muted)
                        .wrap(),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(badge(asset.kind.clone(), p.accent, p))
                        .child(badge(
                            asset.review_state.clone(),
                            state_color(&asset.review_state, p),
                            p,
                        ))
                        .child(badge(
                            asset.quality.clone(),
                            state_color(&asset.quality, p),
                            p,
                        ))
                        .child(badge(
                            asset.media_state.clone(),
                            state_color(&asset.media_state, p),
                            p,
                        )),
                )
                .child(muted(
                    format!(
                        "{} · /api/v1/assets/{}/file",
                        fmt_bytes(asset.size_bytes),
                        asset.id
                    ),
                    p,
                ));
        }
    } else {
        screen = screen.child(title("点左边的素材开始编辑", p)).child(muted(
            "图片 / 视频 / 音频 / 文本素材都会显示在这里；P 图在右上角切换。",
            p,
        ));
    }
    let mut rail = col()
        .key("editor-asset-rail")
        .w(176.0)
        .max_w_frac(0.32)
        .shrink()
        .min_h(0.0)
        .gap(6.0)
        .child(label("素材操作", p))
        .child(
            copy_text(
                selected
                    .map(|asset| asset.file_name().to_string())
                    .unwrap_or_else(|| "未选择素材".into()),
            )
            .font(theme::LABEL)
            .color(p.text)
            .wrap(),
        )
        .child(
            muted(
                selected
                    .map(|asset| format!("{} · 素材模式", asset.kind))
                    .unwrap_or_else(|| "从左侧素材库选择".into()),
                p,
            )
            .wrap(),
        );
    if let Some(asset) = selected {
        let id = asset.id.clone();
        rail = rail.child(
            button("editor-to-review", "去审阅", p, false)
                .w_full()
                .on_press(move |s: &mut State| {
                    s.review_detail_id = Some(id.clone());
                    s.set_tab(Tab::Review);
                }),
        );
        if asset.kind == "image" || asset.rel_path.to_lowercase().ends_with(".psd") {
            rail = rail.child(
                button("preview-open-photo", "在 P 图中编辑", p, true)
                    .w_full()
                    .on_press(|s: &mut State| {
                        s.editor_view = EditorView::Photo;
                        if let Some(asset) = s.selected_asset().cloned() {
                            let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
                            let title = asset.file_name().to_string();
                            s.open_photo_asset(asset.id, title, is_psd);
                        }
                    }),
            );
        }
        if matches!(asset.kind.as_str(), "image" | "video" | "audio") {
            rail = rail.child(
                button("preview-add-timeline", "＋ 加入时间轴", p, false)
                    .w_full()
                    .on_press(|s: &mut State| s.add_selected_asset_to_timeline()),
            );
        }
    }
    let mut preview_body = row()
        .key("editor-preview-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(screen);
    if selected.is_some() {
        preview_body = preview_body.child(rail);
    }
    preview = preview.child(preview_body);
    main = main.child(preview);
    main = main.child(timeline_panel(s, p));

    desk_parts(s, p, side, main, false)
}

fn photo_view(s: &State, p: &Palette) -> El {
    let mut controls = col().key("photo-controls").w_full().gap(8.0);
    let doc_info = s
        .photo_doc
        .as_ref()
        .map(|d| {
            format!(
                "{} · {}×{} · 图层：底图 + 标注层",
                d.title, d.width, d.height
            )
        })
        .unwrap_or_else(|| {
            if s.photo_loading {
                "正在加载图片…".to_string()
            } else {
                "在左侧素材库选择图片或 PSD 开始编辑".to_string()
            }
        });
    let has_doc = s.photo_doc.is_some();
    let mut header = panel(p)
        .key("photo-header")
        .child(title("P 图", p))
        .child(muted(doc_info, p).wrap())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    button("photo-undo", "撤销", p, false)
                        .grow(1.0)
                        .min_w(0.0)
                        .disabled(!s.photo_doc.as_ref().is_some_and(|d| d.has_undo()))
                        .on_press(|s: &mut State| s.photo_undo()),
                )
                .child(
                    button("photo-redo", "重做", p, false)
                        .grow(1.0)
                        .min_w(0.0)
                        .disabled(!s.photo_doc.as_ref().is_some_and(|d| d.has_redo()))
                        .on_press(|s: &mut State| s.photo_redo()),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(
                    button("photo-reset", "恢复初始", p, false)
                        .grow(1.0)
                        .min_w(0.0)
                        .disabled(!has_doc)
                        .on_press(|s: &mut State| s.photo_reset()),
                )
                .child(
                    button("photo-export-png", "导出 PNG", p, false)
                        .grow(1.0)
                        .min_w(0.0)
                        .disabled(!has_doc || s.action_pending)
                        .on_press(|s: &mut State| s.photo_export_png()),
                ),
        )
        .child(
            purple_button("photo-save-psd", "保存为 PSD", p)
                .w_full()
                .disabled(!has_doc || s.action_pending)
                .on_press(|s: &mut State| s.photo_save_psd()),
        );
    if s.photo_message.is_some() || s.photo_error.is_some() {
        let mut messages = col().w_full().gap(4.0);
        if let Some(message) = &s.photo_message {
            messages = messages.child(
                copy_text(message.clone())
                    .font(theme::small())
                    .color(p.ok)
                    .wrap(),
            );
        }
        if let Some(error) = &s.photo_error {
            messages = messages.child(
                copy_text(error.clone())
                    .font(theme::small())
                    .color(p.danger)
                    .wrap(),
            );
        }
        header = header.child(messages);
    }
    controls = controls.child(header);

    // 工具、颜色、调色
    let mut tools = row().w_full().center_y().gap(5.0).flex_wrap();
    for (tool, label, shortcut) in PHOTO_TOOLS {
        let active = s.photo_tool == tool;
        tools = tools.child(
            button(format!("photo-tool-{tool:?}"), label, p, active)
                .help(format!("{label}（{shortcut}）"))
                .disabled(!has_doc)
                .on_press(move |s: &mut State| s.choose_photo_tool(tool)),
        );
    }
    tools = tools.child(el().w(8.0));
    for (idx, hex) in PHOTO_COLORS.iter().enumerate() {
        let color = crate::photo::parse_hex(hex).unwrap_or([255, 255, 255, 255]);
        let active = s.photo_picked_color.is_none() && s.photo_color % PHOTO_COLORS.len() == idx;
        tools = tools.child(
            el().key(format!("photo-color-{idx}"))
                .role("button")
                .label(format!("颜色 {hex}"))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(Color::srgb_u8(color[0], color[1], color[2]))
                .border(2.0, if active { p.text } else { p.border })
                .on_press(move |s: &mut State| {
                    s.photo_color = idx;
                    s.photo_picked_color = None;
                }),
        );
    }
    if let Some([r, g, b, _]) = s.photo_picked_color {
        tools = tools.child(
            el().key("photo-picked-color")
                .role("button")
                .label(format!("吸管取色 #{r:02x}{g:02x}{b:02x}"))
                .help("当前使用吸管取到的颜色；点色板可切回预设色")
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(Color::srgb_u8(r, g, b))
                .border(2.0, p.ok)
                .on_press(|s: &mut State| s.photo_picked_color = None),
        );
    }
    tools = tools
        .child(el().w(8.0))
        .child(
            button(
                "photo-brush-size",
                format!(
                    "笔刷 {}px",
                    PHOTO_BRUSHES[s.photo_brush.min(PHOTO_BRUSHES.len() - 1)] as i32
                ),
                p,
                false,
            )
            .disabled(!has_doc)
            .on_press(|s: &mut State| {
                s.photo_brush = (s.photo_brush + 1) % PHOTO_BRUSHES.len();
            }),
        )
        .child(
            button(
                "photo-text-size",
                format!(
                    "字号 {}px",
                    PHOTO_TEXT_SIZES[s.photo_text_size.min(PHOTO_TEXT_SIZES.len() - 1)] as i32
                ),
                p,
                false,
            )
            .disabled(!has_doc)
            .on_press(|s: &mut State| {
                s.photo_text_size = (s.photo_text_size + 1) % PHOTO_TEXT_SIZES.len();
            }),
        )
        .child(el().w(8.0))
        .child(
            button("photo-adjust-bright", "提亮", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Brighten(24))),
        )
        .child(
            button("photo-adjust-dark", "压暗", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Brighten(-24))),
        )
        .child(
            button("photo-adjust-contrast", "对比+", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Contrast(24))),
        )
        .child(
            button("photo-adjust-gray", "灰度", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Grayscale)),
        )
        .child(
            button("photo-adjust-invert", "反相", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Invert)),
        )
        .child(
            button("photo-adjust-sat-plus", "饱和+", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Saturate(30))),
        )
        .child(
            button("photo-adjust-sat-minus", "饱和-", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Saturate(-30))),
        )
        .child(
            button("photo-adjust-sharpen", "锐化", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Sharpen)),
        )
        .child(
            button("photo-adjust-blur", "柔化", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_apply_adjust(Adjust::Blur)),
        )
        .child(
            button("photo-rotate-cw", "旋转 90°", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_rotate_cw()),
        )
        .child(
            button("photo-flip-h", "水平翻转", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_flip_horizontal()),
        )
        .child(
            button("photo-flip-v", "垂直翻转", p, false)
                .disabled(!has_doc)
                .on_press(|s: &mut State| s.photo_flip_vertical()),
        );
    controls = controls.child(panel(p).key("photo-tools").child(tools));

    controls = controls.child(
        panel(p).key("photo-text-row").child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text_field(&s.photo_text, "photo-text", "文字内容（支持中文）", p)
                        .on_edit(|s: &mut State| &mut s.photo_text)
                        .w_full()
                        .on_submit(|s: &mut State, _| s.photo_add_text()),
                )
                .child(
                    button("photo-add-text", "添加文字图层", p, true)
                        .w_full()
                        .disabled(!has_doc)
                        .on_press(|s: &mut State| s.photo_add_text()),
                )
                .child(muted(
                    format!(
                        "锚点 {:.0}% / {:.0}%",
                        s.photo_anchor[0] * 100.0,
                        s.photo_anchor[1] * 100.0
                    ),
                    p,
                )),
        ),
    );

    let canvas_area = if let Some(doc) = &s.photo_doc {
        el().key("photo-canvas")
            .role("img")
            .label("P 图画布")
            .grow(1.0)
            .min_w(0.0)
            .min_h(260.0)
            .clip_rounded(8.0)
            .fill(c(0x0b, 0x0e, 0x12))
            .border(1.0, p.border)
            .cursor(Cursor::Pointer)
            .pixels_fit(doc.pixels(), SurfaceFit::Fit)
            .on_drag(|s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                photo_canvas_drag(s, d);
            })
    } else if s.photo_loading {
        el().grow(1.0).min_w(0.0).min_h(260.0).child(
            panel(p)
                .h_full()
                .center()
                .child(title("正在解码图片…", p))
                .child(muted("从 /api/v1/assets/:id/file 读取并在后台线程解码", p)),
        )
    } else if let Some(err) = &s.photo_error {
        el().grow(1.0).min_w(0.0).min_h(260.0).child(
            panel(p)
                .h_full()
                .center()
                .child(title("图片没有打开", p))
                .child(
                    copy_text(err.clone())
                        .font(theme::LABEL)
                        .color(p.danger)
                        .wrap(),
                )
                .child(
                    button("photo-reload", "重试", p, true)
                        .on_press(|s: &mut State| s.reload_photo()),
                ),
        )
    } else {
        el().grow(1.0).min_w(0.0).min_h(260.0).child(
            panel(p)
                .h_full()
                .center()
                .child(title("选择一张图片开始 P 图", p))
                .child(muted("左栏点图片素材或 PSD 开始编辑。", p)),
        )
    };
    let side = with_scroll_bar(
        scroll_col()
            .key("photo-side-rail")
            .w(272.0)
            .max_w_frac(0.42)
            .shrink()
            .h_full()
            .min_h(0.0)
            .gap(8.0)
            .child(controls),
        p,
    );
    col().key("photo-view").w_full().grow(1.0).min_h(0.0).child(
        row()
            .key("photo-body")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(8.0)
            .child(canvas_area)
            .child(side),
    )
}

fn photo_canvas_drag(s: &mut State, d: &mut rune::Drag) {
    let Some(doc) = &s.photo_doc else {
        return;
    };
    let iw = doc.width as f32;
    let ih = doc.height as f32;
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let scale = (d.w / iw).min(d.h / ih).max(0.0001);
    let offx = (d.w - iw * scale) * 0.5;
    let offy = (d.h - ih * scale) * 0.5;
    let px = ((d.x - offx) / scale).clamp(0.0, iw);
    let py = ((d.y - offy) / scale).clamp(0.0, ih);
    let tool = s.photo_tool;
    let radius = PHOTO_BRUSHES[s.photo_brush.min(PHOTO_BRUSHES.len() - 1)];
    let color = s.photo_current_color();
    match tool {
        PhotoTool::Brush | PhotoTool::Eraser => {
            let erase = tool == PhotoTool::Eraser;
            match d.phase {
                Phase::Down => {
                    s.photo_last_point = Some([px, py]);
                    s.photo_error = None;
                    if let Some(doc) = &mut s.photo_doc {
                        doc.stroke_start([px, py], radius, color, erase);
                    }
                    s.photo_message = Some("绘制中…".into());
                }
                Phase::Move => {
                    let from = s.photo_last_point.unwrap_or([px, py]);
                    s.photo_last_point = Some([px, py]);
                    if let Some(doc) = &mut s.photo_doc {
                        doc.stroke_continue(from, [px, py], radius, color, erase);
                    }
                }
                Phase::Up => {
                    s.photo_last_point = None;
                    s.photo_message = Some("已修改（未导出）".into());
                }
            }
        }
        PhotoTool::Line => match d.phase {
            Phase::Down => {
                s.photo_shape_start = Some([px, py]);
            }
            Phase::Up => {
                if let Some(start) = s.photo_shape_start.take() {
                    if let Some(doc) = &mut s.photo_doc {
                        doc.draw_line(start, [px, py], radius, color);
                        s.photo_message = Some("已绘制直线".into());
                        s.photo_error = None;
                    }
                }
            }
            Phase::Move => {}
        },
        PhotoTool::Rect => match d.phase {
            Phase::Down => {
                s.photo_shape_start = Some([px, py]);
            }
            Phase::Up => {
                if let Some(start) = s.photo_shape_start.take() {
                    if let Some(doc) = &mut s.photo_doc {
                        doc.fill_rect(start, [px, py], color);
                        s.photo_message = Some("已绘制矩形".into());
                        s.photo_error = None;
                    }
                }
            }
            Phase::Move => {}
        },
        PhotoTool::Ellipse => match d.phase {
            Phase::Down => {
                s.photo_shape_start = Some([px, py]);
            }
            Phase::Up => {
                if let Some(start) = s.photo_shape_start.take() {
                    if let Some(doc) = &mut s.photo_doc {
                        doc.draw_ellipse(start, [px, py], color);
                        s.photo_message = Some("已绘制椭圆".into());
                        s.photo_error = None;
                    }
                }
            }
            Phase::Move => {}
        },
        PhotoTool::Blur => match d.phase {
            Phase::Down => {
                s.photo_last_point = Some([px, py]);
                s.photo_error = None;
                if let Some(doc) = &mut s.photo_doc {
                    doc.blur_start([px, py], radius);
                }
                s.photo_message = Some("模糊中…".into());
            }
            Phase::Move => {
                let from = s.photo_last_point.unwrap_or([px, py]);
                s.photo_last_point = Some([px, py]);
                if let Some(doc) = &mut s.photo_doc {
                    doc.blur_continue(from, [px, py], radius);
                }
            }
            Phase::Up => {
                s.photo_last_point = None;
                if let Some(doc) = &mut s.photo_doc {
                    doc.blur_finish();
                }
                s.photo_message = Some("已模糊".into());
            }
        },
        PhotoTool::Fill => {
            if d.phase == Phase::Down {
                if let Some(doc) = &mut s.photo_doc {
                    doc.bucket_fill([px, py], color, 40);
                    s.photo_message = Some("已填充".into());
                    s.photo_error = None;
                }
            }
        }
        PhotoTool::Eyedropper => {
            if d.phase == Phase::Down {
                if let Some(rgba) = s
                    .photo_doc
                    .as_ref()
                    .and_then(|doc| doc.pixel_at(px as u32, py as u32))
                {
                    s.photo_picked_color = Some(rgba);
                    s.photo_message = Some(format!(
                        "已取色 #{:02x}{:02x}{:02x}",
                        rgba[0], rgba[1], rgba[2]
                    ));
                    s.photo_error = None;
                }
            }
        }
        PhotoTool::Crop => match d.phase {
            Phase::Down => {
                s.photo_shape_start = Some([px, py]);
            }
            Phase::Up => {
                if let Some(start) = s.photo_shape_start.take() {
                    let result = s
                        .photo_doc
                        .as_mut()
                        .map(|doc| doc.crop(start, [px, py]))
                        .unwrap_or(Err("没有图片".into()));
                    match result {
                        Ok(()) => {
                            s.photo_error = None;
                            s.photo_message = Some("已裁剪".into());
                        }
                        Err(err) => s.photo_error = Some(err),
                    }
                }
            }
            Phase::Move => {}
        },
        PhotoTool::Text => {
            if d.phase == Phase::Down {
                s.photo_anchor = [px / iw, py / ih];
                s.photo_message = Some("文字锚点已定位，输入文字后点「添加文字图层」".into());
            }
        }
    }
}

fn clip_track_color(kind: &str, p: &Palette) -> Color {
    match kind {
        "video" => p.accent,
        "audio" => p.ok,
        "text" => p.accent_alt_strong,
        _ => p.muted,
    }
}

fn track_toggle(
    key: String,
    letter: &'static str,
    tip: &'static str,
    active: bool,
    track_id: &str,
    flag: &'static str,
    p: &Palette,
) -> El {
    let tid = track_id.to_string();
    el().key(key)
        .role("button")
        .label(tip)
        .help(format!("{tip}轨道 {track_id}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(20.0, 20.0)
        .center()
        .radius(4.0)
        .fill(if active {
            p.accent.alpha(0.24)
        } else {
            p.panel2
        })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_fill(p.hover)
        .child(
            text(letter)
                .font(theme::small())
                .color(if active { p.text } else { p.muted }),
        )
        .on_press(move |s: &mut State| s.timeline_toggle_track_flag(&tid, flag))
}

fn clip_drag_begin(s: &mut State, clip_id: String, mode: TimelineDragMode) {
    s.select_clip(Some(clip_id.clone()));
    let info = s.timeline_doc.as_ref().and_then(|doc| {
        if timeline::clip_locked(doc, &clip_id) {
            return None;
        }
        let track = timeline::track_index_of_clip(doc, &clip_id)?;
        let clip = timeline::clip_value(doc, &clip_id)?;
        Some((
            track,
            timeline::clip_start(&clip),
            timeline::clip_duration(&clip),
        ))
    });
    let Some((track, start_ms, duration_ms)) = info else {
        s.timeline_message = Some("轨道已锁定或片段不存在".into());
        return;
    };
    s.timeline_drag = Some(TimelineDrag {
        mode,
        clip_id,
        track,
        start_ms,
        duration_ms,
        recorded: false,
    });
}

fn timeline_playhead_from_x(s: &mut State, x: f32, pps: f32) {
    let ms = (((x - 8.0).max(0.0) / pps) * 1000.0).round() as i64;
    s.set_timeline_playhead(ms);
}

fn timeline_seek_drag(s: &mut State, d: &rune::Drag, origin_x: f32, pps: f32) {
    if matches!(d.phase, Phase::Down | Phase::Move) {
        timeline_playhead_from_x(s, origin_x + d.x, pps);
    }
}

fn clip_drag_move(
    s: &mut State,
    d: &mut rune::Drag,
    mode: TimelineDragMode,
    clip_id: String,
    pps: f32,
) {
    if s.timeline_tool == TimelineTool::Razor && mode == TimelineDragMode::Move {
        if d.phase == Phase::Down {
            let at = s
                .timeline_doc
                .as_ref()
                .and_then(|doc| timeline::clip_value(doc, &clip_id))
                .map(|clip| timeline::clip_start(&clip) + ((d.x / pps) * 1000.0).round() as i64);
            let Some(at) = at else {
                return;
            };
            s.push_timeline_undo();
            let right = s
                .timeline_doc
                .as_mut()
                .and_then(|doc| timeline::split_clip(doc, &clip_id, at));
            if let Some(right_id) = right {
                s.timeline_dirty = true;
                s.timeline_message = Some("剃刀已切开片段（未保存）".into());
                s.select_clip(Some(right_id));
            } else {
                s.timeline_undo.pop();
                s.timeline_message = Some("点击位置离片段两端太近，无法切开".into());
            }
        }
        return;
    }
    match d.phase {
        Phase::Down => clip_drag_begin(s, clip_id, mode),
        Phase::Move => {
            let Some(mut drag) = s.timeline_drag.clone() else {
                return;
            };
            if drag.clip_id != clip_id || drag.mode != mode {
                return;
            }
            if !drag.recorded {
                s.push_timeline_undo();
                drag.recorded = true;
                if let Some(current) = s.timeline_drag.as_mut() {
                    current.recorded = true;
                }
            }
            let delta = ((d.dx / pps) * 1000.0).round() as i64;
            let round100 = |ms: i64| ((ms as f64 / 100.0).round() as i64) * 100;
            let changed = if let Some(doc) = &mut s.timeline_doc {
                let candidates = timeline::snap_candidates(doc, Some(&clip_id), &[s.playhead_ms]);
                match mode {
                    TimelineDragMode::Move => {
                        let target =
                            timeline::snap_time(round100(drag.start_ms + delta), &candidates, 120);
                        let track_delta = (d.dy / 60.0).round() as i32;
                        if track_delta != 0 {
                            let target_track = drag.track as i32 + track_delta;
                            if target_track >= 0 {
                                timeline::move_clip_to_track(
                                    doc,
                                    &clip_id,
                                    target_track as usize,
                                    target,
                                )
                            } else {
                                timeline::move_clip(doc, &clip_id, target)
                            }
                        } else {
                            timeline::move_clip(doc, &clip_id, target)
                        }
                    }
                    TimelineDragMode::TrimLeft => {
                        let target =
                            timeline::snap_time(round100(drag.start_ms + delta), &candidates, 120);
                        timeline::trim_left(doc, &clip_id, target)
                    }
                    TimelineDragMode::TrimRight => {
                        let end_raw = drag.start_ms + drag.duration_ms + delta;
                        let target_end = timeline::snap_time(round100(end_raw), &candidates, 120);
                        timeline::trim_right(doc, &clip_id, target_end - drag.start_ms)
                    }
                }
            } else {
                false
            };
            if changed {
                s.timeline_dirty = true;
                s.timeline_message = Some("未保存".into());
            }
        }
        Phase::Up => {
            if s.timeline_drag
                .as_ref()
                .is_some_and(|d| d.clip_id == clip_id)
            {
                s.timeline_drag = None;
            }
        }
    }
}

fn timeline_panel(s: &State, p: &Palette) -> El {
    let pps = 56.0 * s.timeline_zoom.clamp(0.5, 3.0);
    let mut panel_box = panel(p)
        .key("timeline-panel")
        .padding(10.0)
        .gap(7.0)
        .shrink();
    if s.timeline_drag_over {
        panel_box = panel_box
            .fill(c(0x17, 0x16, 0x2a))
            .border(1.5, p.accent_alt);
    }
    panel_box = panel_box
        .accepts_payload(|s: &State, payload| {
            payload
                .downcast_ref::<AssetDragPayload>()
                .is_some_and(|payload| {
                    s.assets.iter().any(|asset| {
                        asset.id == payload.id
                            && matches!(asset.kind.as_str(), "image" | "video" | "audio")
                    })
                })
        })
        .on_payload_hover(|s: &mut State, hover, _| {
            s.timeline_drag_over = hover.over();
        })
        .on_payload_drop_as(|s: &mut State, payload: &AssetDragPayload, _, _| {
            s.add_asset_to_timeline_by_id(&payload.id, None);
        });
    let dirty_text = if s.timeline_dirty {
        "未保存"
    } else {
        "已保存"
    };
    let timeline_duration = s
        .timeline_doc
        .as_ref()
        .map(timeline::duration_ms)
        .unwrap_or(0);
    let timeline_at_end = s.playhead_ms >= timeline_duration;
    let timeline_play_label = if s.timeline_playing {
        "暂停"
    } else {
        "播放"
    };
    let timeline_status = s.timeline_message.clone().unwrap_or_else(|| {
        if s.timeline_drag_over {
            "松开即可加入时间轴；空时间轴会自动创建，已有片段会自动合并".into()
        } else {
            "把图片/视频拖到这里自动加入 · 双击或长按片段选中 · 单击空白轨道或拖动未选中片段移动播放头 · 拖动已选中片段或两端修剪 · 剃刀切开 · M/L/H"
                .into()
        }
    });
    let mut tools = row().w_full().center_y().gap(5.0).flex_wrap();
    tools = tools
        .child(text("时间轴").font(theme::TITLE).color(p.text))
        .child(badge(
            format!(
                "{} · {} 片段",
                dirty_text,
                s.timeline_doc
                    .as_ref()
                    .map(timeline::clip_count)
                    .unwrap_or(0)
            ),
            if s.timeline_dirty { p.warn } else { p.ok },
            p,
        ))
        .child(
            button("timeline-play", timeline_play_label, p, s.timeline_playing)
                .disabled(timeline_duration <= 0 || (!s.timeline_playing && timeline_at_end))
                .on_press(|s: &mut State| s.toggle_timeline_playback()),
        )
        .child(muted(
            format!(
                "{} / {}",
                fmt_clock(s.playhead_ms),
                fmt_clock(timeline_duration)
            ),
            p,
        ))
        .child(el().w(1.0).h(20.0).radius(1.0).fill(p.border))
        .child(
            button("timeline-undo", "撤销", p, false)
                .disabled(s.timeline_undo.is_empty())
                .on_press(|s: &mut State| s.undo_timeline()),
        )
        .child(
            button("timeline-redo", "重做", p, false)
                .disabled(s.timeline_redo.is_empty())
                .on_press(|s: &mut State| s.redo_timeline()),
        )
        .child(el().w(1.0).h(20.0).radius(1.0).fill(p.border))
        .child(
            button(
                "timeline-tool-select",
                "选择 V",
                p,
                s.timeline_tool == TimelineTool::Select,
            )
            .on_press(|s: &mut State| s.timeline_toggle_tool(TimelineTool::Select)),
        )
        .child(
            button(
                "timeline-tool-razor",
                "剃刀 C",
                p,
                s.timeline_tool == TimelineTool::Razor,
            )
            .on_press(|s: &mut State| s.timeline_toggle_tool(TimelineTool::Razor)),
        )
        .child(el().w(1.0).h(20.0).radius(1.0).fill(p.border))
        .child(
            button("timeline-add-video", "+ 视频轨", p, false)
                .disabled(s.timeline_doc.is_none())
                .on_press(|s: &mut State| s.timeline_add_track("video")),
        )
        .child(
            button("timeline-add-audio", "+ 音频轨", p, false)
                .disabled(s.timeline_doc.is_none())
                .on_press(|s: &mut State| s.timeline_add_track("audio")),
        )
        .child(
            button("timeline-split-all", "分割全部", p, false)
                .disabled(s.timeline_doc.is_none())
                .on_press(|s: &mut State| s.timeline_split_all()),
        )
        .child(el().w(1.0).h(20.0).radius(1.0).fill(p.border))
        .child(
            button("timeline-copy-clip", "复制", p, false)
                .disabled(s.selected_clip_id.is_none())
                .on_press(|s: &mut State| s.timeline_copy_selected()),
        )
        .child(
            button("timeline-paste-clip", "粘贴", p, false)
                .disabled(s.timeline_clipboard.is_none())
                .on_press(|s: &mut State| s.timeline_paste_clip()),
        )
        .child(
            button("timeline-zoom-out", "缩小", p, false)
                .on_press(|s: &mut State| s.timeline_zoom = (s.timeline_zoom - 0.25).max(0.5)),
        )
        .child(muted(format!("{:.0}%", s.timeline_zoom * 100.0), p))
        .child(
            button("timeline-zoom-in", "放大", p, false)
                .on_press(|s: &mut State| s.timeline_zoom = (s.timeline_zoom + 0.25).min(3.0)),
        )
        .child(el().w(1.0).h(20.0).radius(1.0).fill(p.border))
        .child(
            text_field(
                &s.subtitle_input,
                "subtitle-input",
                "字幕文本（回车或点 + 字幕）",
                p,
            )
            .on_edit(|s: &mut State| &mut s.subtitle_input)
            .on_submit(|s: &mut State, _| s.add_subtitle())
            .w(220.0),
        )
        .child(
            button("timeline-add-subtitle", "+ 字幕", p, true)
                .disabled(s.timeline_doc.is_none())
                .on_press(|s: &mut State| s.add_subtitle()),
        )
        .child(el().grow(1.0))
        .child(muted(timeline_status, p).max_w(320.0).truncate());
    panel_box = panel_box.child(tools.key("timeline-tools"));

    let Some(doc) = &s.timeline_doc else {
        return panel_box.child(
            muted(
                "时间轴还没有加载；也可以直接把图片或视频拖到这里自动创建。",
                p,
            )
            .key("timeline-empty"),
        );
    };
    let track_count = timeline::tracks(doc).len();
    let duration = timeline::duration_ms(doc).max(6000);
    let width = ((duration as f32 / 1000.0) * pps + 240.0).max(780.0);
    let header_w = 116.0;
    let row_gap = 5.0;
    let lane_h = 60.0;
    let clip_h = 46.0;
    let playhead_ms = s.playhead_ms;
    let timeline_w = (width - header_w - 6.0).max(1.0);
    let playhead_rel =
        (8.0 + (playhead_ms.max(0) as f32 / 1000.0) * pps).clamp(0.0, timeline_w - 2.0);

    let mut rows = col().w(width).gap(row_gap);
    for (track_index, track) in timeline::tracks(doc).iter().enumerate() {
        let track_id = track
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
        let kind = track
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("video")
            .to_string();
        let kind_color = clip_track_color(&kind, p);
        let letter = match kind.as_str() {
            "video" => "V",
            "audio" => "A",
            "text" => "T",
            _ => "?",
        };
        let is_muted = timeline::track_flag(track, "muted");
        let locked = timeline::track_flag(track, "locked");
        let hidden = timeline::track_flag(track, "hidden");
        let mut lane = el()
            .key(format!("timeline-lane-{track_id}"))
            .grow(1.0)
            .min_w(0.0)
            .h(lane_h)
            .radius(7.0)
            .fill(if hidden {
                p.input.alpha(0.55)
            } else if track_index % 2 == 1 {
                p.panel2.alpha(0.55)
            } else {
                p.input
            })
            .border(1.0, if locked { p.warn.alpha(0.55) } else { p.border })
            .cursor(Cursor::Pointer)
            .on_drag(
                move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                    if d.phase == Phase::Down {
                        s.select_clip(None);
                    }
                    timeline_seek_drag(s, d, 0.0, pps);
                },
            )
            .accepts_payload(|s: &State, payload| {
                payload
                    .downcast_ref::<AssetDragPayload>()
                    .is_some_and(|payload| {
                        s.assets.iter().any(|asset| {
                            asset.id == payload.id
                                && matches!(asset.kind.as_str(), "image" | "video" | "audio")
                        })
                    })
            })
            .on_payload_hover(|s: &mut State, hover, _| {
                s.timeline_drag_over = hover.over();
            })
            .on_payload_drop_as(
                move |s: &mut State, payload: &AssetDragPayload, point: rune::PointerEvent, _| {
                    let at_ms = (((point.x - 8.0).max(0.0) / pps) * 1000.0).round() as i64;
                    s.add_asset_to_timeline_by_id(&payload.id, Some(at_ms));
                },
            );
        let clips = track
            .get("clips")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if clips.is_empty() {
            lane = lane.child(el().absolute(10.0, 20.0).child(muted(
                "空轨道：把图片/视频拖到这里，或从上方加入素材/字幕",
                p,
            )));
        }
        for clip in clips {
            let cid = clip
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let start = timeline::clip_start(&clip);
            let dur = timeline::clip_duration(&clip);
            let left = 8.0 + (start as f32 / 1000.0) * pps;
            let cwidth = ((dur as f32 / 1000.0) * pps).max(28.0);
            let enabled = timeline::clip_enabled(&clip);
            let speed = timeline::clip_number(&clip, "speed", 1.0);
            let label_text = if enabled {
                timeline::clip_label(&clip)
            } else {
                format!("停用 · {}", timeline::clip_label(&clip))
            };
            let time_text = if (speed - 1.0).abs() < 0.01 {
                format!(
                    "{:.1}s–{:.1}s",
                    start as f64 / 1000.0,
                    (start + dur) as f64 / 1000.0
                )
            } else {
                format!(
                    "{:.1}s–{:.1}s · {:.2}x",
                    start as f64 / 1000.0,
                    (start + dur) as f64 / 1000.0,
                    speed
                )
            };
            let selected = s.selected_clip_id.as_deref() == Some(cid.as_str());
            let clip_asset = clip
                .get("asset_id")
                .and_then(Value::as_str)
                .and_then(|id| s.assets.iter().find(|asset| asset.id == id));
            let show_thumb = cwidth >= 94.0
                && clip_asset.is_some_and(|asset| matches!(asset.kind.as_str(), "image" | "video"));
            let clip_id = cid.clone();
            let clip_id_move = cid.clone();
            let clip_id_l = cid.clone();
            let clip_id_r = cid.clone();
            let clip_id_select = cid.clone();
            let clip_id_long = cid.clone();
            let mut clip_el = el()
                .key(format!("clip-{cid}"))
                .role("button")
                .label(label_text.clone())
                .absolute(left, (lane_h - clip_h) / 2.0)
                .w(cwidth)
                .h(clip_h)
                .radius(7.0)
                .fill(if selected {
                    c(0x27, 0x2c, 0x4c)
                } else if hidden || !enabled {
                    p.card2.alpha(0.55)
                } else {
                    p.panel2
                })
                .border(
                    if selected { 2.0 } else { 1.0 },
                    if selected {
                        p.accent_alt
                    } else if locked {
                        p.warn.alpha(0.8)
                    } else if hidden {
                        p.muted.alpha(0.5)
                    } else {
                        kind_color.alpha(0.65)
                    },
                )
                .shadow(1.0, 4.0, p.shadow_alt)
                .cursor(if locked {
                    Cursor::NotAllowed
                } else {
                    Cursor::Pointer
                })
                .clip_rounded(7.0)
                .on_drag(
                    move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                        if s.timeline_tool == TimelineTool::Razor {
                            clip_drag_move(s, d, TimelineDragMode::Move, clip_id_move.clone(), pps);
                        } else if selected {
                            if d.phase == Phase::Down {
                                timeline_playhead_from_x(s, left + d.x, pps);
                            }
                            clip_drag_move(s, d, TimelineDragMode::Move, clip_id_move.clone(), pps);
                        } else {
                            timeline_seek_drag(s, d, left, pps);
                        }
                    },
                )
                .on_double_press(move |s: &mut State| {
                    if s.timeline_tool == TimelineTool::Select {
                        s.select_clip(Some(clip_id_select.clone()));
                    }
                })
                .on_long_press(move |s: &mut State, _, _| {
                    if s.timeline_tool == TimelineTool::Select {
                        s.select_clip(Some(clip_id_long.clone()));
                    }
                });
            let mut clip_body = row()
                .w_full()
                .h_full()
                .gap(6.0)
                .center_y()
                .px(6.0)
                .child(el().absolute(0.0, 0.0).w(3.0).h(clip_h).fill(kind_color));
            if show_thumb && let Some(asset) = clip_asset {
                clip_body = clip_body.child(asset_thumbnail(
                    s,
                    asset,
                    &format!("timeline-clip-{cid}"),
                    40.0,
                    34.0,
                    p,
                ));
            }
            clip_body = clip_body.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(label_text.clone())
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate(),
                    )
                    .child(muted(time_text, p).truncate()),
            );
            clip_el = clip_el.child(clip_body);
            if s.timeline_tool == TimelineTool::Select && selected && !locked {
                clip_el = clip_el.child(
                    el().key(format!("clip-left-{clip_id}"))
                        .absolute(0.0, 0.0)
                        .w(6.0)
                        .h(clip_h)
                        .fill(if selected {
                            p.accent_alt
                        } else {
                            kind_color.alpha(0.35)
                        })
                        .cursor(Cursor::ResizeEw)
                        .on_drag(
                            move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                                clip_drag_move(
                                    s,
                                    d,
                                    TimelineDragMode::TrimLeft,
                                    clip_id_l.clone(),
                                    pps,
                                );
                            },
                        ),
                );
                clip_el = clip_el.child(
                    el().key(format!("clip-right-{clip_id}"))
                        .absolute((cwidth - 6.0).max(0.0), 0.0)
                        .w(6.0)
                        .h(clip_h)
                        .fill(if selected {
                            p.accent_alt
                        } else {
                            kind_color.alpha(0.35)
                        })
                        .cursor(Cursor::ResizeEw)
                        .on_drag(
                            move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                                clip_drag_move(
                                    s,
                                    d,
                                    TimelineDragMode::TrimRight,
                                    clip_id_r.clone(),
                                    pps,
                                );
                            },
                        ),
                );
            }
            lane = lane.child(clip_el);
        }
        lane = lane.child(
            el().absolute(playhead_rel, 0.0)
                .w(1.5)
                .h(lane_h)
                .fill(p.danger),
        );
        let header = row()
            .w(header_w)
            .h(lane_h)
            .center_y()
            .px(4.0)
            .gap(2.0)
            .child(
                col()
                    .w(40.0)
                    .h(42.0)
                    .center()
                    .radius(6.0)
                    .fill(kind_color.alpha(0.12))
                    .border(1.0, kind_color.alpha(0.6))
                    .child(text(letter).font(theme::LABEL).color(kind_color))
                    .child(muted(track_id.clone(), p).truncate()),
            )
            .child(track_toggle(
                format!("track-mute-{track_id}"),
                "M",
                "静音",
                is_muted,
                &track_id,
                "muted",
                p,
            ))
            .child(track_toggle(
                format!("track-lock-{track_id}"),
                "L",
                "锁定",
                locked,
                &track_id,
                "locked",
                p,
            ))
            .child(track_toggle(
                format!("track-hide-{track_id}"),
                "H",
                "隐藏",
                hidden,
                &track_id,
                "hidden",
                p,
            ));
        let row = row()
            .key(format!("timeline-track-{track_id}"))
            .w(width)
            .center_y()
            .gap(6.0)
            .child(header)
            .child(lane);
        rows = rows.child(row);
    }

    let scroll_height = (track_count as f32 * (lane_h + row_gap)).clamp(93.0, 330.0);
    let scroll = row()
        .key("timeline-scroll")
        .w_full()
        .h(scroll_height)
        .shrink()
        .scroll_xy()
        .child(rows);
    panel_box = panel_box.child(scroll);

    if let Some(sel_id) = &s.selected_clip_id {
        if let Some(clip) = timeline::clip_value(doc, sel_id) {
            let track_kind = timeline::track_kind_of_clip(doc, sel_id).unwrap_or_default();
            let start = timeline::clip_start(&clip);
            let dur = timeline::clip_duration(&clip);
            let transition = clip
                .get("transition")
                .and_then(|t| t.get("kind"))
                .and_then(|v| v.as_str())
                .unwrap_or("cut")
                .to_string();
            let enabled = timeline::clip_enabled(&clip);
            let speed = timeline::clip_number(&clip, "speed", 1.0);
            let volume = timeline::clip_number(&clip, "volume", 1.0);
            let fade_in = clip.get("fade_in_ms").and_then(Value::as_i64).unwrap_or(0);
            let fade_out = clip.get("fade_out_ms").and_then(Value::as_i64).unwrap_or(0);
            let locked = timeline::clip_locked(doc, sel_id);
            let mut inspector = row()
                .key("timeline-inspector")
                .w_full()
                .h(34.0)
                .center_y()
                .gap(5.0)
                .scroll_xy()
                .child(mono(short_id(sel_id), p))
                .child(muted(
                    format!(
                        "{} · 起点 {:.1}s · 时长 {:.1}s · 速度 {:.2}x · 音量 {:.2} · 淡入 {:.1}s · 淡出 {:.1}s · 转场 {}{}",
                        track_kind,
                        start as f64 / 1000.0,
                        dur as f64 / 1000.0,
                        speed,
                        volume,
                        fade_in as f64 / 1000.0,
                        fade_out as f64 / 1000.0,
                        transition,
                        if locked { " · 已锁定" } else { "" }
                    ),
                    p,
                ))
                .child(
                    button("clip-start-minus", "起点 -0.1s", p, false)
                        .on_press(|s: &mut State| s.timeline_nudge(-100, 0)),
                )
                .child(
                    button("clip-start-plus", "起点 +0.1s", p, false)
                        .on_press(|s: &mut State| s.timeline_nudge(100, 0)),
                )
                .child(
                    button("clip-dur-minus", "时长 -0.1s", p, false)
                        .on_press(|s: &mut State| s.timeline_nudge(0, -100)),
                )
                .child(
                    button("clip-dur-plus", "时长 +0.1s", p, false)
                        .on_press(|s: &mut State| s.timeline_nudge(0, 100)),
                )
                .child(
                    button("clip-split", "在播放头分割", p, false)
                        .on_press(|s: &mut State| s.timeline_split_selected()),
                )
                .child(
                    button("clip-transition", "切换转场", p, false)
                        .on_press(|s: &mut State| s.timeline_cycle_selected_transition()),
                )
                .child(
                    button(
                        "clip-enabled",
                        if enabled { "停用" } else { "启用" },
                        p,
                        !enabled,
                    )
                    .on_press(|s: &mut State| s.timeline_toggle_selected_enabled()),
                )
                .child(
                    button("clip-speed-minus", "速-", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_speed(-0.25)),
                )
                .child(
                    button("clip-speed-plus", "速+", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_speed(0.25)),
                )
                .child(
                    button("clip-volume-minus", "音-", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_volume(-0.1)),
                )
                .child(
                    button("clip-volume-plus", "音+", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_volume(0.1)),
                )
                .child(
                    button("clip-fade-in-minus", "入-", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_fade(true, -200)),
                )
                .child(
                    button("clip-fade-in-plus", "入+", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_fade(true, 200)),
                )
                .child(
                    button("clip-fade-out-minus", "出-", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_fade(false, -200)),
                )
                .child(
                    button("clip-fade-out-plus", "出+", p, false)
                        .on_press(|s: &mut State| s.timeline_adjust_fade(false, 200)),
                )
                .child(
                    button("clip-track-up", "上移轨", p, false)
                        .on_press(|s: &mut State| s.timeline_move_selected_track(-1)),
                )
                .child(
                    button("clip-track-down", "下移轨", p, false)
                        .on_press(|s: &mut State| s.timeline_move_selected_track(1)),
                )
                .child(
                    button("clip-copy", "复制片段", p, false)
                        .on_press(|s: &mut State| s.timeline_copy_selected()),
                )
                .child(
                    button("clip-duplicate", "创建副本", p, false)
                        .on_press(|s: &mut State| s.timeline_duplicate_selected()),
                )
                .child(
                    button("clip-ripple-delete", "波纹删除", p, false)
                        .on_press(|s: &mut State| s.timeline_ripple_delete_selected()),
                )
                .child(
                    danger_button("clip-delete", "删除片段", p)
                        .on_press(|s: &mut State| s.timeline_delete_selected()),
                );
            if track_kind == "text" {
                inspector = inspector
                    .child(
                        text_field(&s.clip_text_edit, "clip-text", "字幕文本", p)
                            .on_edit(|s: &mut State| &mut s.clip_text_edit)
                            .on_submit(|s: &mut State, _| s.apply_clip_text())
                            .w(190.0),
                    )
                    .child(
                        button("clip-text-apply", "应用字幕", p, true)
                            .on_press(|s: &mut State| s.apply_clip_text()),
                    );
            }
            panel_box = panel_box.child(inspector);
        }
    }
    panel_box
}

// ================================================================
// 审阅
// ================================================================
fn review_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    let counts = [
        s.review_summary.pending
            + s.review_summary.approved
            + s.review_summary.rejected
            + s.review_summary.rework,
        s.review_summary.pending,
        s.review_summary.rework,
        s.review_summary.rejected,
        s.review_summary.approved,
    ];
    side = side.child(section_title("审阅", Some(format!("{}", counts[0])), p));
    let mut filters = col().w_full().gap(4.0);
    for (idx, (_, name)) in REVIEW_FILTERS.iter().enumerate() {
        let active = s.review_filter == idx;
        let btn = el()
            .key(format!("review-filter-{}", REVIEW_FILTERS[idx].0))
            .role("button")
            .label(*name)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(31.0)
            .px(9.0)
            .center_y()
            .justify_between()
            .radius(6.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.review_filter = idx;
                s.review_picked.clear();
            })
            .child(
                text(*name)
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted }),
            )
            .child(
                text(format!("{}", counts[idx]))
                    .font(theme::LABEL)
                    .color(p.text),
            );
        filters = filters.child(btn);
    }
    side = side.child(filters);
    side = side.child(
        muted(
            "通过 = 可进剪辑；返工弹窗填写修改要求；打回需填写原因，素材文件不会删除。",
            p,
        )
        .wrap(),
    );

    let mut main = col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    if s.project_id.is_none() {
        return desk_parts(
            s,
            p,
            side,
            main.child(empty_panel(
                "先选一个工程",
                "审阅按工程隔离；去「文件」新建或打开工程。",
                p,
            )),
            false,
        );
    }

    let rows = s.review_assets();
    let filter_name = REVIEW_FILTERS[s.review_filter.min(REVIEW_FILTERS.len() - 1)].1;
    let header = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(8.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(text(filter_name).font(theme::TITLE).color(p.text))
                        .child(muted(
                            format!("{} 个素材 · 已选 {}", rows.len(), s.review_picked.len()),
                            p,
                        )),
                )
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text_field(&s.review_query, "review-search", "搜索文件名", p)
                                .w(170.0)
                                .on_edit(|s: &mut State| &mut s.review_query),
                        )
                        .child(
                            text_field(&s.review_note, "review-note", "打回原因", p)
                                .w(190.0)
                                .on_edit(|s: &mut State| &mut s.review_note),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .center_y()
                .child(
                    button("review-select-all", "全选", p, false)
                        .disabled(rows.is_empty())
                        .on_press(|s: &mut State| {
                            s.review_picked =
                                s.review_assets().iter().map(|a| a.id.clone()).collect();
                        }),
                )
                .child(
                    button("review-select-none", "清空", p, false)
                        .disabled(s.review_picked.is_empty())
                        .on_press(|s: &mut State| s.review_picked.clear()),
                )
                .child(
                    button("review-batch-approve", "批量通过", p, true)
                        .disabled(s.review_picked.is_empty() || s.action_pending)
                        .on_press(|s: &mut State| submit_batch_review(s, "approve")),
                )
                .child(
                    button("review-batch-rework", "批量返工", p, false)
                        .disabled(s.review_picked.is_empty() || s.action_pending)
                        .on_press(|s: &mut State| s.open_review_batch_rework()),
                )
                .child(
                    danger_button("review-batch-reject", "批量打回", p)
                        .disabled(s.review_picked.is_empty() || s.action_pending)
                        .on_press(|s: &mut State| submit_batch_review(s, "reject")),
                )
                .child(muted(
                    format!(
                        "当前工程：{}",
                        s.project().map(|pr| pr.name.as_str()).unwrap_or("—")
                    ),
                    p,
                )),
        );
    main = main.child(header);

    let mut body = row().w_full().grow(1.0).min_h(0.0).gap(8.0);
    let mut grid = scroll_col()
        .key("review-grid")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(8.0);
    if rows.is_empty() {
        grid = grid.child(
            panel(p)
                .key("review-empty")
                .child(title("这里还没有素材", p))
                .child(muted(
                    if s.review_filter == 1 {
                        "待审队列是空的，去剪辑页生成或导入素材。"
                    } else {
                        "换个分组或搜索词试试。"
                    },
                    p,
                )),
        );
    }
    for asset in &rows {
        let picked = s.review_picked.contains(&asset.id);
        let detail_on = s.review_detail_id.as_deref() == Some(asset.id.as_str());
        let asset_id = asset.id.clone();
        let pick_id = asset.id.clone();
        let detail_id = asset.id.clone();
        let approve_id = asset.id.clone();
        let rework_id = asset.id.clone();
        let reject_id = asset.id.clone();
        let thumb = if matches!(asset.kind.as_str(), "image" | "video") {
            review_thumbnail_button(s, asset, "review-thumb", 92.0, 64.0, p)
        } else {
            el()
        };
        let card = col()
            .key(format!("review-card-{}", asset.id))
            .w_full()
            .padding(10.0)
            .gap(7.0)
            .radius(10.0)
            .fill(if detail_on { p.card2 } else { p.card })
            .border(
                1.0,
                if detail_on || picked {
                    p.accent_alt
                } else {
                    p.border
                },
            )
            .shadow(
                1.0,
                6.0,
                if detail_on || picked {
                    p.shadow_alt
                } else {
                    p.shadow
                },
            );
        let card = card
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        el().key(format!("review-pick-{}", asset.id))
                            .role("checkbox")
                            .label(format!("选择素材 {}", asset.id))
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .size(22.0, 22.0)
                            .center()
                            .radius(5.0)
                            .fill(if picked {
                                p.accent_alt.alpha(0.35)
                            } else {
                                p.input
                            })
                            .border(1.0, if picked { p.accent_alt } else { p.border })
                            .hover_fill(p.hover)
                            .on_press(move |s: &mut State| toggle_review_pick(s, &pick_id))
                            .child(
                                text(if picked { "✓" } else { "" })
                                    .font(theme::LABEL)
                                    .color(p.text),
                            ),
                    )
                    .child(thumb)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(asset.file_name().to_string())
                                    .font(theme::TITLE)
                                    .color(p.text)
                                    .truncate(),
                            )
                            .child(
                                muted(
                                    format!(
                                        "{} · 体检 {} · 媒体 {} · {}",
                                        asset.kind,
                                        asset.quality,
                                        asset.media_state,
                                        fmt_time(asset.created_at)
                                    ),
                                    p,
                                )
                                .truncate(),
                            ),
                    )
                    .child(badge(
                        asset.review_state.clone(),
                        state_color(&asset.review_state, p),
                        p,
                    ))
                    .child(
                        button(format!("review-detail-{}", asset.id), "详情", p, false).on_press(
                            move |s: &mut State| {
                                s.review_detail_id = Some(detail_id.clone());
                            },
                        ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .child(
                        button(format!("review-approve-{}", asset.id), "通过", p, true)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.request_action(Action::ReviewAsset {
                                    asset_id: approve_id.clone(),
                                    action: "approve".into(),
                                    note: String::new(),
                                });
                            }),
                    )
                    .child(
                        button(format!("review-rework-{}", asset.id), "返工", p, false)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.open_review_rework(rework_id.clone());
                            }),
                    )
                    .child(
                        danger_button(format!("review-reject-{}", asset.id), "打回", p)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                let note = s.review_note.text.trim().to_owned();
                                if note.is_empty() {
                                    s.toast = Some("打回请先填写原因".into());
                                    return;
                                }
                                s.request_action(Action::ReviewAsset {
                                    asset_id: reject_id.clone(),
                                    action: "reject".into(),
                                    note,
                                });
                            }),
                    )
                    .child(el().grow(1.0))
                    .child(muted(format!("id {}", short_id(&asset_id)), p)),
            );
        grid = grid.child(card);
    }
    body = body.child(with_scroll_bar(grid, p));

    if let Some(detail) = s.review_detail() {
        let mut pane = scroll_col()
            .key("review-detail-pane")
            .w(276.0)
            .shrink()
            .min_h(0.0)
            .padding(12.0)
            .gap(7.0)
            .radius(10.0)
            .fill(p.card2)
            .border(1.0, p.accent_alt)
            .shadow(2.0, 10.0, p.shadow_alt);
        pane = pane.child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text("素材详情").font(theme::TITLE).color(p.text))
                .child(
                    button("review-detail-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.review_detail_id = None),
                ),
        );
        if matches!(detail.kind.as_str(), "image" | "video") {
            pane = pane.child(review_thumbnail_button(
                s,
                detail,
                "review-detail-thumb",
                244.0,
                152.0,
                p,
            ));
        }
        pane = pane
            .child(
                text(detail.file_name().to_string())
                    .font(theme::TITLE)
                    .color(p.accent)
                    .wrap(),
            )
            .child(mono(detail.rel_path.clone(), p).wrap())
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .flex_wrap()
                    .child(badge(detail.kind.clone(), p.accent, p))
                    .child(badge(
                        detail.review_state.clone(),
                        state_color(&detail.review_state, p),
                        p,
                    ))
                    .child(badge(
                        detail.quality.clone(),
                        state_color(&detail.quality, p),
                        p,
                    ))
                    .child(badge(
                        detail.media_state.clone(),
                        state_color(&detail.media_state, p),
                        p,
                    )),
            )
            .child(muted(format!("大小 {}", fmt_bytes(detail.size_bytes)), p))
            .child(muted(format!("创建 {}", fmt_time(detail.created_at)), p))
            .child(muted(format!("素材 id {}", detail.id), p))
            .child(el().h(1.0).w_full().fill(p.border))
            .child(label("审阅操作", p))
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .flex_wrap()
                    .child({
                        let id = detail.id.clone();
                        button("detail-approve", "通过", p, true)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.request_action(Action::ReviewAsset {
                                    asset_id: id.clone(),
                                    action: "approve".into(),
                                    note: String::new(),
                                });
                            })
                    })
                    .child({
                        let id = detail.id.clone();
                        button("detail-rework", "返工", p, false)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.open_review_rework(id.clone());
                            })
                    })
                    .child({
                        let id = detail.id.clone();
                        danger_button("detail-reject", "打回", p)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                let note = s.review_note.text.trim().to_owned();
                                if note.is_empty() {
                                    s.toast = Some("打回请先填写原因".into());
                                    return;
                                }
                                s.request_action(Action::ReviewAsset {
                                    asset_id: id.clone(),
                                    action: "reject".into(),
                                    note,
                                });
                            })
                    }),
            )
            .child(muted("点击返工会弹出修改窗口；顶部原因栏用于打回说明。", p).wrap());
        body = body.child(with_scroll_bar(pane, p));
    }
    main = main.child(body);
    desk_parts(s, p, side, main, false)
}

fn video_controls(prefix: &str, video: &VideoPreview, p: &Palette) -> El {
    let state = video.state();
    let playing = matches!(state, VideoPreviewState::Playing);
    let ended = matches!(state, VideoPreviewState::Ended);
    let failed = matches!(state, VideoPreviewState::Failed(_));
    let duration = video.duration_secs();
    let time = video.time_secs().clamp(0.0, duration.max(0.0));
    let toggle_label = if failed {
        "重试"
    } else if playing {
        "暂停"
    } else if ended {
        "重播"
    } else {
        "播放"
    };
    let has_audio = video.has_audio();
    let mute_label = if !has_audio {
        "无音频"
    } else if video.muted() {
        "取消静音"
    } else {
        "静音"
    };
    let is_editor = prefix == "editor";
    let status = match &state {
        VideoPreviewState::Failed(error) => format!("播放失败：{error}"),
        _ if duration > 0.0 => format!("{time:.1} / {duration:.1} 秒"),
        _ => String::new(),
    };
    let mut controls = row()
        .key(format!("{prefix}-video-controls"))
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            button(format!("{prefix}-video-toggle"), toggle_label, p, true).on_press(
                move |s: &mut State| {
                    if is_editor {
                        s.toggle_timeline_playback();
                    } else {
                        s.toggle_review_video();
                    }
                },
            ),
        )
        .child(
            button(format!("{prefix}-video-mute"), mute_label, p, false)
                .disabled(!has_audio)
                .on_press(move |s: &mut State| {
                    let video = if is_editor {
                        s.editor_video.as_ref()
                    } else {
                        s.review_video.as_ref()
                    };
                    if let Some(video) = video {
                        video.toggle_muted();
                    }
                }),
        )
        .child(el().grow(1.0));
    if !status.is_empty() {
        controls = controls.child(
            copy_text(status)
                .font(theme::small())
                .color(if failed { p.danger } else { p.muted })
                .truncate(),
        );
    }
    controls
}

fn review_preview_dialog(s: &State, p: &Palette) -> El {
    let preview_id = s.review_preview_id.as_deref();
    let asset = preview_id.and_then(|id| s.assets.iter().find(|asset| asset.id == id));
    let is_video = asset.is_some_and(|asset| asset.kind == "video");
    let title_text = asset
        .map(|asset| asset.file_name().to_string())
        .unwrap_or_else(|| {
            if is_video {
                "视频预览".into()
            } else {
                "图片预览".into()
            }
        });
    let doc = s
        .review_preview_doc
        .as_ref()
        .filter(|doc| preview_id == Some(doc.asset_id.as_str()));
    let dimensions = doc.map(|doc| format!("{} × {}", doc.width, doc.height));
    let review_video = s.review_video.as_ref().filter(|_| is_video);
    let video_duration = review_video.map(|video| format!("{:.1} 秒", video.duration_secs()));

    let mut viewer = col()
        .key("review-preview-content")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(8.0)
        .padding(6.0)
        .radius(8.0)
        .fill(c(0x0b, 0x0e, 0x12))
        .border(1.0, p.border);
    if is_video {
        if let Some(video) = review_video {
            viewer = viewer.child(
                el().key("review-video-player")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .clip_rounded(6.0)
                    .pixels_fit(video.pixels(), SurfaceFit::Fit)
                    .on_press(|s: &mut State| s.toggle_review_video()),
            );
            viewer = viewer.child(video_controls("review", video, p));
        } else {
            if let Some(asset) = asset
                && let Some(pixels) = s.thumbnail(&asset.id)
            {
                viewer = viewer.child(
                    el().key("review-video-thumbnail")
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .clip_rounded(6.0)
                        .pixels_fit(pixels, SurfaceFit::Fit),
                );
            }
            if let Some(error) = &s.review_preview_error {
                viewer = viewer.child(
                    copy_text(format!("视频播放失败：{error}"))
                        .font(theme::BODY)
                        .color(p.danger)
                        .wrap()
                        .padding(8.0),
                );
                viewer = viewer.child(
                    button("review-video-retry", "重试播放", p, true)
                        .on_press(|s: &mut State| s.toggle_review_video()),
                );
            } else if s.review_preview_loading {
                viewer = viewer.child(muted("正在加载视频…", p));
            } else {
                viewer = viewer.child(
                    button("review-video-play", "▶ 播放视频", p, true)
                        .on_press(|s: &mut State| s.toggle_review_video()),
                );
            }
        }
    } else if let Some(doc) = doc {
        viewer = viewer.child(
            el().key("review-preview-image")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .clip_rounded(6.0)
                .pixels_fit(doc.pixels(), SurfaceFit::Fit),
        );
    } else if let Some(error) = &s.review_preview_error {
        viewer = viewer.child(
            copy_text(format!("图片加载失败：{error}"))
                .font(theme::BODY)
                .color(p.danger)
                .wrap()
                .padding(16.0),
        );
    } else if s.review_preview_loading {
        viewer = viewer.child(muted("正在加载大图…", p));
    } else {
        viewer = viewer.child(muted("没有可预览的图片内容。", p));
    }

    let mut header = row().w_full().center_y().gap(8.0).child(
        text(title_text)
            .font(theme::TITLE)
            .color(p.text)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if is_video {
        header = header.child(badge("视频", p.accent, p));
        if let Some(duration) = video_duration {
            header = header.child(badge(duration, p.accent, p));
        }
    } else if let Some(dimensions) = dimensions {
        header = header.child(badge(dimensions, p.accent, p));
    }
    header = header.child(
        button("review-preview-close", "关闭", p, false)
            .on_press(|s: &mut State| s.close_review_preview()),
    );

    let box_col = col()
        .key("review-preview-box")
        .w(1080.0)
        .h(720.0)
        .max_w_frac(0.92)
        .max_h_frac(0.90)
        .padding(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.75))
        .shadow(5.0, 22.0, p.shadow_alt)
        .child(header)
        .child(viewer);
    dialog_shell(box_col)
}

fn review_rework_dialog(s: &State, p: &Palette) -> El {
    let count = s.review_rework_ids.len();
    let names: Vec<String> = s
        .review_rework_ids
        .iter()
        .take(4)
        .map(|id| {
            s.assets
                .iter()
                .find(|asset| asset.id == *id)
                .map(|asset| asset.file_name().to_string())
                .unwrap_or_else(|| short_id(id))
        })
        .collect();
    let mut selection = names.join("、");
    if count > names.len() {
        selection.push_str(&format!(" 等 {} 个素材", count));
    }
    let heading = if count > 1 {
        format!("批量返工 · {count} 个素材")
    } else {
        "修改并返工".into()
    };
    let box_col = col()
        .key("review-rework-box")
        .w(560.0)
        .max_w_frac(0.90)
        .padding(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.75))
        .shadow(5.0, 22.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(title(heading, p))
                .child(
                    button("review-rework-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.close_review_rework()),
                ),
        )
        .child(
            copy_text(selection)
                .font(theme::LABEL)
                .color(p.muted)
                .wrap(),
        )
        .child(label("修改要求", p))
        .child(
            area_field(
                &s.review_rework_note,
                "review-rework-note",
                "说明需要修改的画面、节奏、风格或具体问题",
                104.0,
                p,
            )
            .w_full()
            .on_edit(|s: &mut State| &mut s.review_rework_note),
        )
        .child(
            muted(
                "提交后会把素材标记为返工并记录修改要求；原素材不会被删除。",
                p,
            )
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(
                    button("review-rework-cancel", "取消", p, false)
                        .on_press(|s: &mut State| s.close_review_rework()),
                )
                .child(
                    purple_button("review-rework-submit", "提交返工", p)
                        .disabled(s.action_pending)
                        .on_press(submit_review_rework),
                ),
        );
    dialog_shell(box_col)
}

fn submit_review_rework(s: &mut State) {
    let note = s.review_rework_note.text.trim().to_owned();
    if note.is_empty() {
        s.toast = Some("请填写返工修改要求".into());
        return;
    }
    let ids = std::mem::take(&mut s.review_rework_ids);
    s.review_rework_note = TextEdit::default();
    if ids.len() == 1 {
        s.request_action(Action::ReviewAsset {
            asset_id: ids[0].clone(),
            action: "rework".into(),
            note,
        });
        return;
    }
    let project_id = s.project_id.clone();
    s.review_picked.clear();
    s.request_action(Action::BatchReview {
        asset_ids: ids,
        action: "rework".into(),
        note,
        project_id,
    });
}

fn toggle_review_pick(s: &mut State, id: &str) {
    if let Some(pos) = s.review_picked.iter().position(|x| x == id) {
        s.review_picked.remove(pos);
    } else {
        s.review_picked.push(id.to_string());
    }
}

fn submit_batch_review(s: &mut State, action: &str) {
    if s.review_picked.is_empty() {
        return;
    }
    let note = s.review_note.text.trim().to_owned();
    if action != "approve" && note.is_empty() {
        s.toast = Some(if action == "reject" {
            "批量打回请先填写原因".into()
        } else {
            "批量返工请先填写原因".into()
        });
        return;
    }
    let ids = s.review_picked.clone();
    let project_id = s.project_id.clone();
    s.review_picked.clear();
    s.request_action(Action::BatchReview {
        asset_ids: ids,
        action: action.into(),
        note,
        project_id,
    });
}

// ================================================================
// 任务
// ================================================================
fn jobs_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    side = side.child(section_title("任务", Some(format!("{}", s.jobs.len())), p));
    let filters = JOB_FILTERS;
    let mut list = col().w_full().gap(4.0);
    for (idx, (value, name)) in filters.iter().enumerate() {
        let count = if *value == "all" {
            s.jobs.len()
        } else {
            s.jobs.iter().filter(|j| j.state == *value).count()
        };
        let active = s.job_filter == idx;
        let btn = el()
            .key(format!("job-filter-{value}"))
            .role("button")
            .label(*name)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(9.0)
            .center_y()
            .justify_between()
            .radius(6.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.job_filter = idx)
            .child(
                text(*name)
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted }),
            )
            .child(text(format!("{count}")).font(theme::LABEL).color(p.text));
        list = list.child(btn);
    }
    side = side
        .child(list)
        .child(muted("作业队列作用于全部工程；日志与详情请在右侧查看。", p).wrap());

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);

    let kind_label = JOB_KINDS[s.job_kind.min(JOB_KINDS.len() - 1)];
    let mut create = panel(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .gap(8.0)
            .child(title("任务队列", p))
            .child(muted(
                format!("等待 {} · 运行 {}", s.queued_jobs(), s.running_jobs()),
                p,
            )),
    );
    create = create.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .center_y()
            .child(
                button("job-kind-cycle", format!("类型：{kind_label}"), p, false).on_press(
                    |s: &mut State| {
                        s.job_kind = (s.job_kind + 1) % JOB_KINDS.len();
                        match JOB_KINDS[s.job_kind] {
                            "image" => {
                                s.job_width.replace_text("1024");
                                s.job_height.replace_text("1024");
                            }
                            "video" => {
                                s.job_width.replace_text("1280");
                                s.job_height.replace_text("720");
                            }
                            _ => {}
                        }
                    },
                ),
            )
            .child(
                text_field(&s.job_prompt, "job-prompt", "提示词 / 说明", p)
                    .w(320.0)
                    .on_edit(|s: &mut State| &mut s.job_prompt),
            )
            .child(
                button("job-create", "创建作业", p, true)
                    .disabled(
                        s.project_id.is_none()
                            || s.job_prompt.text.trim().is_empty()
                            || s.action_pending,
                    )
                    .on_press(|s: &mut State| s.submit_new_job()),
            )
            .child(muted(
                if s.project_id.is_some() {
                    "新建作业使用当前工程"
                } else {
                    "先在文件 / 剪辑页选择工程"
                },
                p,
            )),
    );
    if matches!(kind_label, "image" | "video") {
        let mut params = row()
            .w_full()
            .gap(7.0)
            .center_y()
            .flex_wrap()
            .child(
                col().w(88.0).gap(2.0).child(label("宽度", p)).child(
                    text_field(&s.job_width, "job-width", "1024", p)
                        .on_edit(|s: &mut State| &mut s.job_width)
                        .w_full(),
                ),
            )
            .child(
                col().w(88.0).gap(2.0).child(label("高度", p)).child(
                    text_field(&s.job_height, "job-height", "1024", p)
                        .on_edit(|s: &mut State| &mut s.job_height)
                        .w_full(),
                ),
            )
            .child(
                col().w(74.0).gap(2.0).child(label("数量", p)).child(
                    text_field(&s.job_count, "job-count", "1", p)
                        .on_edit(|s: &mut State| &mut s.job_count)
                        .w_full(),
                ),
            );
        if kind_label == "video" {
            params = params
                .child(
                    col().w(86.0).gap(2.0).child(label("时长（秒）", p)).child(
                        text_field(&s.job_duration_s, "job-duration", "6", p)
                            .on_edit(|s: &mut State| &mut s.job_duration_s)
                            .w_full(),
                    ),
                )
                .child(
                    col().w(76.0).gap(2.0).child(label("帧率", p)).child(
                        text_field(&s.job_fps, "job-fps", "24", p)
                            .on_edit(|s: &mut State| &mut s.job_fps)
                            .w_full(),
                    ),
                );
        }
        params = params
            .child(
                col()
                    .w(132.0)
                    .gap(2.0)
                    .child(label("种子（可空）", p))
                    .child(
                        text_field(&s.job_seed, "job-seed", "留空由模型生成", p)
                            .on_edit(|s: &mut State| &mut s.job_seed)
                            .w_full(),
                    ),
            )
            .child(
                col().w(116.0).gap(2.0).child(label("AI 细化", p)).child(
                    button(
                        "job-ai-refine",
                        if s.job_ai_refine { "开启" } else { "关闭" },
                        p,
                        s.job_ai_refine,
                    )
                    .w_full()
                    .on_press(|s: &mut State| s.job_ai_refine = !s.job_ai_refine),
                ),
            )
            .child(
                col().w(88.0).gap(2.0).child(label("细化轮数", p)).child(
                    button(
                        "job-ai-refine-rounds",
                        format!("{} 轮", s.job_ai_refine_rounds),
                        p,
                        false,
                    )
                    .w_full()
                    .disabled(!s.job_ai_refine)
                    .on_press(|s: &mut State| {
                        s.job_ai_refine_rounds = if s.job_ai_refine_rounds >= 3 {
                            1
                        } else {
                            s.job_ai_refine_rounds + 1
                        };
                    }),
                ),
            );
        if kind_label == "video" {
            let image_options: Vec<(String, String)> = s
                .assets
                .iter()
                .filter(|asset| asset.kind == "image")
                .map(|asset| (asset.id.clone(), asset.file_name().to_string()))
                .collect();
            let first_frame_label = s
                .job_first_frame_id
                .as_ref()
                .and_then(|id| {
                    image_options
                        .iter()
                        .find(|(asset_id, _)| asset_id == id)
                        .map(|(_, name)| name.clone())
                })
                .map(|name| format!("首帧：{name}"))
                .unwrap_or_else(|| "首帧：无".into());
            let image_options_for_click = image_options.clone();
            params = params.child(
                col().w(190.0).gap(2.0).child(label("视频首帧", p)).child(
                    button("job-first-frame", first_frame_label, p, false)
                        .w_full()
                        .disabled(image_options.is_empty())
                        .on_press(move |s: &mut State| {
                            let choices = image_options_for_click.len() + 1;
                            let current = s
                                .job_first_frame_id
                                .as_ref()
                                .and_then(|id| {
                                    image_options_for_click
                                        .iter()
                                        .position(|(asset_id, _)| asset_id == id)
                                })
                                .map(|index| index + 1)
                                .unwrap_or(0);
                            let next = (current + 1) % choices;
                            s.job_first_frame_id = if next == 0 {
                                None
                            } else {
                                Some(image_options_for_click[next - 1].0.clone())
                            };
                        }),
                ),
            );
        }
        params = params.child(muted(
            "提示词硬约束：大于 200 字符；AI 细化会给每个任务维护无工具子会话循环补足。",
            p,
        ));
        create = create.child(params);
    }
    main = main.child(create.key("jobs-create"));

    let rows = s.filtered_jobs();
    let mut job_list = panel(p).key("jobs-list").child(section_title(
        "作业",
        Some(format!("{} 条", rows.len())),
        p,
    ));
    if rows.is_empty() {
        job_list = job_list.child(muted("没有匹配的作业。", p));
    } else {
        let mut list = col().w_full().gap(6.0);
        for job in &rows {
            let id = job.id.clone();
            let active = s.job_selected.as_deref() == Some(job.id.as_str());
            let cancel_id = job.id.clone();
            let card = el()
                .key(format!("job-{}", job.id))
                .role("button")
                .label(format!("作业 {}", job.id))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .center_y()
                .radius(8.0)
                .fill(if active { p.card2 } else { p.card2 })
                .border(1.0, if active { p.accent_alt } else { p.border })
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| s.select_job(id.clone()))
                .child(badge(job.kind.clone(), p.accent, p))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(format!(
                                "{} · {}",
                                short_id(&job.id),
                                project_name(s, &job.project_id)
                            ))
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate(),
                        )
                        .child(
                            muted(
                                format!(
                                    "attempt {} · 创建 {} · 更新 {}",
                                    job.attempt,
                                    fmt_time(job.created_at),
                                    fmt_time(job.updated_at)
                                ),
                                p,
                            )
                            .truncate(),
                        ),
                )
                .child(badge(job.state.clone(), state_color(&job.state, p), p))
                .child(if job.state == "queued" || job.state == "running" {
                    danger_button(format!("job-cancel-{}", job.id), "取消", p)
                        .disabled(s.action_pending)
                        .on_press(move |s: &mut State| {
                            s.request_action(Action::CancelJob {
                                id: cancel_id.clone(),
                            });
                        })
                } else {
                    el()
                });
            list = list.child(card);
            if let Some(error) = &job.error {
                list = list.child(
                    copy_text(format!("错误：{error}"))
                        .font(theme::LABEL)
                        .color(p.danger)
                        .wrap(),
                );
            }
        }
        job_list = job_list.child(list);
    }
    main = main.child(job_list);

    if let Some(job) = s
        .job_selected
        .as_ref()
        .and_then(|id| s.jobs.iter().find(|j| &j.id == id))
    {
        let failed = job.state == "failed";
        let retrying = s.retrying_job_id.as_deref() == Some(job.id.as_str());
        let mut actions = row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .center_y()
            .child(badge(job.kind.clone(), p.accent, p))
            .child(badge(job.state.clone(), state_color(&job.state, p), p))
            .child(el().grow(1.0));
        if failed {
            actions = actions
                .child(
                    button("job-retry-edit", "修改", p, false)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.job_retry_open = true),
                )
                .child(
                    purple_button(
                        "job-retry-again",
                        if retrying { "重做中…" } else { "重做" },
                        p,
                    )
                    .disabled(s.action_pending || retrying)
                    .on_press(|s: &mut State| s.submit_job_retry(false)),
                );
        }
        let mut detail = panel(p)
            .key("jobs-detail")
            .child(section_title("作业详情", Some(short_id(&job.id)), p))
            .child(actions)
            .child(muted(format!("id {}", job.id), p).truncate())
            .child(muted(format!("project {}", job.project_id), p).truncate())
            .child(muted(format!("attempt {}", job.attempt), p))
            .child(muted(
                format!(
                    "创建 {} · 更新 {}",
                    fmt_time(job.created_at),
                    fmt_time(job.updated_at)
                ),
                p,
            ))
            .child(match &job.error {
                Some(err) => copy_text(err.clone())
                    .font(theme::LABEL)
                    .color(p.danger)
                    .wrap(),
                None => muted("没有错误记录", p),
            })
            .child(
                inset_card(p)
                    .key("job-input-detail")
                    .child(label("输入参数", p))
                    .child(job_field_grid("job-input-field", &job.input, p)),
            );
        if !job.output.is_null() && job.output != serde_json::json!({}) {
            detail = detail.child(
                inset_card(p)
                    .key("job-output-detail")
                    .child(label("输出结果", p))
                    .child(job_field_grid("job-output-field", &job.output, p)),
            );
        }
        main = main.child(detail);
    }
    desk_parts(s, p, side, main, true)
}

fn job_field_grid(prefix: &str, value: &Value, p: &Palette) -> El {
    let fields = job_fields::display_fields(value);
    if fields.is_empty() {
        return muted("没有可展示的字段", p);
    }
    let mut grid = row().w_full().gap(7.0).items_start().flex_wrap();
    for (index, field) in fields.iter().enumerate() {
        grid = grid.child(col().w(350.0).gap(2.0).child(label(&field.label, p)).child(
            readonly_field(
                field.value.clone(),
                format!("{prefix}-{index}"),
                field.label.clone(),
                p,
            ),
        ));
    }
    grid
}

fn job_retry_dialog(s: &State, p: &Palette) -> El {
    let Some(job) = s
        .job_selected
        .as_deref()
        .and_then(|id| s.jobs.iter().find(|job| job.id == id))
    else {
        return dialog_shell(
            col()
                .key("job-retry-dialog-empty")
                .w(560.0)
                .padding(14.0)
                .gap(8.0)
                .radius(12.0)
                .fill(p.card)
                .border(1.0, p.border)
                .child(title("作业重做", p))
                .child(muted("找不到选中的作业。", p))
                .child(
                    button("job-retry-empty-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.job_retry_open = false),
                ),
        );
    };
    let fields = job_fields::retry_fields(&job.kind, &job.input);
    let empty_field = TextEdit::default();
    let mut retry_grid = row().w_full().gap(7.0).items_start().flex_wrap();
    for field in fields {
        let edit = s.job_retry_fields.get(&field.path).unwrap_or(&empty_field);
        let placeholder = retry_field_placeholder(&field.path);
        let input = if field.multiline {
            area_field(
                edit,
                format!("job-retry-{}", field.path),
                placeholder,
                84.0,
                p,
            )
        } else {
            text_field(edit, format!("job-retry-{}", field.path), placeholder, p)
        };
        let field_path = field.path.clone();
        let input = input.on_edit(move |s: &mut State| {
            s.job_retry_fields.entry(field_path.clone()).or_default()
        });
        retry_grid = retry_grid.child(
            col()
                .w(if field.multiline { 752.0 } else { 350.0 })
                .gap(2.0)
                .child(label(&field.label, p))
                .child(input),
        );
    }
    let body = scroll_col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(muted(
            "修改后的参数会创建一个新的重做作业；原失败记录保留，不覆盖。",
            p,
        ))
        .child(retry_grid);
    let mut box_col = col()
        .key("job-retry-dialog-box")
        .w(760.0)
        .h(520.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.warn.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(format!("修改并重做 · {}", short_id(&job.id)), p))
                .child(badge(job.kind.clone(), p.accent, p))
                .child(el().grow(1.0))
                .child(
                    button("job-retry-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.job_retry_open = false),
                ),
        );
    if let Some(error) = &job.error {
        box_col = box_col.child(
            copy_text(error.clone())
                .font(theme::LABEL)
                .color(p.danger)
                .wrap(),
        );
    }
    box_col = box_col.child(body).child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                purple_button("job-retry-submit", "保存修改并重做", p)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| s.submit_job_retry(true)),
            )
            .child(
                button("job-retry-submit-original", "按原参数重做", p, false)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| s.submit_job_retry(false)),
            )
            .child(el().grow(1.0)),
    );
    dialog_shell(box_col)
}

fn retry_field_placeholder(path: &str) -> &'static str {
    match path {
        "prompt" => "提示词",
        "description" => "说明",
        "negative" => "负面词",
        "first_frame_asset_id" => "首帧素材 id（可空）",
        "asset_id" => "底图素材 id（可空）",
        "mask_asset_id" => "遮罩素材 id（可空）",
        "seed" => "留空由模型生成",
        "width" => "宽度",
        "height" => "高度",
        "n" => "生成数量",
        "duration_s" => "时长（秒）",
        "fps" => "帧率",
        "ai_refine" => "true / false",
        "ai_refine_rounds" => "1–3",
        _ => "参数值",
    }
}

fn cost_dialog(s: &State, ask: &CostAsk, p: &Palette) -> El {
    let confidence = match ask.confidence.as_str() {
        "official" => "价格表精确匹配",
        "estimated" => "按模型名估算",
        "fallback" => "保守默认价（必须确认）",
        "free" => "免费",
        other => other,
    };
    let mut items = col().w_full().gap(4.0);
    for item in &ask.items {
        items = items.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(item.label.clone())
                        .font(theme::LABEL)
                        .color(p.text)
                        .grow(1.0),
                )
                .child(
                    muted(
                        format!("{} {} × {}", item.quantity, item.unit, item.unit_price),
                        p,
                    )
                    .truncate(),
                )
                .child(
                    text(format!("{:.4}", item.subtotal))
                        .font(theme::MONO)
                        .color(p.text),
                ),
        );
    }
    let mut box_col = col()
        .key("cost-dialog-box")
        .w(640.0)
        .padding(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.warn.alpha(0.7))
        .shadow(5.0, 22.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(title("确认云端花费", p))
                .child(el().grow(1.0))
                .child(badge(confidence, p.warn, p)),
        )
        .child(
            copy_text(ask.summary.clone())
                .font(theme::BODY)
                .color(p.text)
                .wrap(),
        )
        .child(
            text(format!("{} {:.4}", ask.currency, ask.total))
                .font(theme::heading())
                .color(p.warn),
        )
        .child(items);
    if let Some(note) = ask.note.as_deref().filter(|note| !note.trim().is_empty()) {
        box_col = box_col.child(copy_muted(note.to_string(), p).wrap());
    }
    box_col = box_col.child(copy_muted(format!("价格来源：{}", ask.source), p).wrap());
    if !ask.local_reason.trim().is_empty() {
        box_col = box_col.child(copy_muted(ask.local_reason.clone(), p).wrap());
    }
    let approve_id = ask.id.clone();
    let mut actions = row().w_full().gap(7.0).center_y().child(
        purple_button("cost-approve", "确认花费", p)
            .disabled(s.action_pending)
            .on_press(move |s: &mut State| {
                s.request_action(Action::DecideCost {
                    id: approve_id.clone(),
                    decision: "approve".into(),
                });
            }),
    );
    if ask.local_available {
        let local_id = ask.id.clone();
        actions = actions.child(
            button("cost-use-local", "改用本地", p, false)
                .disabled(s.action_pending)
                .on_press(move |s: &mut State| {
                    s.request_action(Action::DecideCost {
                        id: local_id.clone(),
                        decision: "use_local".into(),
                    });
                }),
        );
    }
    let cancel_id = ask.id.clone();
    actions = actions.child(el().grow(1.0)).child(
        danger_button("cost-cancel", "取消", p)
            .disabled(s.action_pending)
            .on_press(move |s: &mut State| {
                s.request_action(Action::DecideCost {
                    id: cancel_id.clone(),
                    decision: "cancel".into(),
                });
            }),
    );
    dialog_shell(box_col.child(actions))
}

fn agent_user_ask_dialog(s: &State, ask: &AgentUserAsk, p: &Palette) -> El {
    let is_style = ask.kind == "visual_style";
    let dialog_title = if is_style {
        "选择绘画风格"
    } else {
        "Agent 需要你的选择"
    };
    let selected_count = s.agent_ask_selected.len();
    let mut options = scroll_col()
        .key("agent-user-ask-options")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(7.0);
    for (index, option) in ask.options.iter().enumerate() {
        let active = s.agent_ask_selected.contains(&option.value);
        let value = option.value.clone();
        let mut copy = col().grow(1.0).min_w(0.0).gap(2.0).child(
            text(option.label.clone())
                .font(theme::LABEL)
                .color(p.text)
                .wrap(),
        );
        if !option.description.trim().is_empty() {
            copy = copy.child(
                muted(option.description.clone(), p)
                    .font(theme::small())
                    .wrap(),
            );
        }
        let mut option_row = row().grow(1.0).min_w(0.0).center_y().child(copy);
        if let Some(group) = option
            .group
            .as_deref()
            .filter(|group| !group.trim().is_empty())
        {
            option_row = option_row.child(badge(group, p.accent, p));
        }
        if s.agent_ask_submitting {
            option_row = option_row.child(text("…").font(theme::small()).color(p.muted));
        }
        let card = el()
            .key(format!("agent-user-ask-option-{index}"))
            .role("button")
            .label(option.label.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .padding(10.0)
            .radius(8.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                p.card2
            })
            .border(1.0, if active { p.accent } else { p.border })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.choose_agent_ask_option(value.clone());
            })
            .child(option_row);
        options = options.child(card);
    }
    if ask.options.is_empty() {
        options = options.child(muted("没有可选择的选项。", p));
    }

    let mut box_col = col()
        .key("agent-user-ask-box")
        .w(680.0)
        .h(580.0)
        .padding(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.75))
        .shadow(5.0, 22.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(dialog_title, p))
                .child(el().grow(1.0))
                .child(badge(
                    if ask.multiple {
                        format!("多选 · 已选 {selected_count}")
                    } else {
                        "单选".into()
                    },
                    p.accent_alt,
                    p,
                )),
        )
        .child(
            copy_text(ask.question.clone())
                .key("agent-user-ask-question")
                .font(theme::BODY)
                .color(p.text)
                .wrap(),
        );
    if !ask.detail.trim().is_empty() {
        box_col = box_col.child(
            copy_muted(ask.detail.clone(), p)
                .key("agent-user-ask-detail")
                .wrap(),
        );
    }
    box_col = box_col.child(options);

    let mut actions = row().w_full().gap(7.0).center_y();
    if ask.multiple {
        actions = actions.child(
            purple_button("agent-user-ask-confirm", "确认选择", p)
                .disabled(s.agent_ask_submitting || s.agent_ask_selected.is_empty())
                .on_press(|s: &mut State| s.submit_agent_ask(false)),
        );
    }
    actions = actions.child(el().grow(1.0));
    if ask.allow_cancel {
        actions = actions.child(
            danger_button("agent-user-ask-cancel", "取消提问", p)
                .disabled(s.agent_ask_submitting)
                .on_press(|s: &mut State| s.submit_agent_ask(true)),
        );
    }
    dialog_shell(box_col.child(actions))
}

// ================================================================
// 3D 白模
// ================================================================
fn blockout_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    let objects = s
        .blockout_scene
        .as_ref()
        .and_then(|sc| sc.get("objects"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    side = side.child(section_title(
        "白模",
        Some(format!("{} 个对象", objects.len())),
        p,
    ));
    if s.project_id.is_none() {
        side = side.child(muted("先选一个工程。", p));
    } else {
        side = side.child(label("对象", p));
        let mut list = col().w_full().gap(4.0);
        for object in &objects {
            let id = object
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_string();
            let shape = object
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("box")
                .to_string();
            let name = object
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            let active = s.blockout_selected.as_deref() == Some(id.as_str());
            let pos = object
                .get("position")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_f64())
                        .map(|v| format!("{v:.1}"))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            let click_id = id.clone();
            list = list.child(
                row()
                    .key(format!("blockout-obj-{}", id))
                    .role("button")
                    .label(name.clone())
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .h(30.0)
                    .px(7.0)
                    .gap(6.0)
                    .center_y()
                    .radius(6.0)
                    .fill(if active { c(0x1b, 0x20, 0x30) } else { p.card2 })
                    .border(1.0, if active { p.accent_alt } else { p.border })
                    .hover_fill(p.hover)
                    .on_press(move |s: &mut State| s.blockout_selected = Some(click_id.clone()))
                    .child(badge(shape, p.accent, p))
                    .child(
                        text(name)
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(muted(pos, p)),
            );
        }
        if objects.is_empty() {
            list = list.child(muted("还没有对象，点右侧「＋体块」开始。", p));
        }
        side = side.child(list);
        side = side.child(label("灯光 · 机位", p));
        let display_scene = s.blockout_display_scene();
        let scene_val = display_scene.as_ref();
        let lights = scene_val
            .and_then(|sc| sc.get("lights"))
            .and_then(|v| v.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        let camera = scene_val
            .and_then(|sc| sc.get("camera"))
            .cloned()
            .unwrap_or(Value::Null);
        let fov = camera.get("fov").and_then(Value::as_f64).unwrap_or(45.0);
        let cam_pos = camera
            .get("position")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_f64)
                    .map(|v| format!("{v:.1}"))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_else(|| "—".into());
        side = side.child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    inset_card(p).child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(badge("灯", p.warn, p))
                            .child(body(format!("{lights} 盏"), p)),
                    ),
                )
                .child(
                    inset_card(p).child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .child(badge("机", p.accent_alt, p))
                            .child(
                                text(format!("fov {fov:.0}° · {cam_pos}"))
                                    .font(theme::LABEL)
                                    .color(p.text)
                                    .truncate(),
                            ),
                    ),
                ),
        );
    }

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    if s.project_id.is_none() {
        return desk_parts(
            s,
            p,
            side,
            main.child(empty_panel("先选一个工程", "3D 白模按工程保存。", p)),
            true,
        );
    }
    let blockout = s.blockout.as_ref();
    let revision = blockout.map(|b| b.revision).unwrap_or(0);
    let exists = blockout.map(|b| b.exists).unwrap_or(false);
    let dirty = s.blockout_dirty;
    let mut controls = row().w_full().center_y().gap(6.0).flex_wrap();
    controls = controls
        .child(title("3D 白模", p))
        .child(badge(
            if dirty {
                "未保存"
            } else if exists {
                "已保存场景"
            } else {
                "模板场景"
            },
            if dirty {
                p.warn
            } else if exists {
                p.ok
            } else {
                p.warn
            },
            p,
        ))
        .child(muted(format!("revision {revision}"), p))
        .child(el().w(8.0))
        .child(
            button("blockout-add-box", "＋ 体块", p, true)
                .on_press(|s: &mut State| s.blockout_mutate(|sc| scene3d::add_object(sc, "box"))),
        )
        .child(
            button("blockout-add-cylinder", "＋ 圆柱", p, false).on_press(|s: &mut State| {
                s.blockout_mutate(|sc| scene3d::add_object(sc, "cylinder"))
            }),
        )
        .child(
            button("blockout-add-plane", "＋ 平面", p, false)
                .on_press(|s: &mut State| s.blockout_mutate(|sc| scene3d::add_object(sc, "plane"))),
        )
        .child(
            button("blockout-reset-camera", "重置机位", p, false).on_press(|s: &mut State| {
                s.stop_blockout_playback();
                s.blockout_mutate(scene3d::reset_camera);
            }),
        )
        .child(el().grow(1.0))
        .child(
            purple_button("blockout-save", "保存白模", p)
                .disabled(s.action_pending || s.blockout_scene.is_none())
                .on_press(|s: &mut State| s.save_blockout()),
        );
    let mut viewer_panel = panel(p).key("blockout-viewer").child(controls);
    if let Some(msg) = &s.blockout_message {
        viewer_panel = viewer_panel.child(text(msg.clone()).font(theme::small()).color(if dirty {
            p.warn
        } else {
            p.ok
        }));
    }
    if let Some(scene_val) = &s.blockout_scene {
        let scene_draw = s
            .blockout_display_scene()
            .unwrap_or_else(|| scene_val.clone());
        let canvas = canvas_with(move |size, _| scene3d::draw_scene(&scene_draw, size[0], size[1]))
            .key("blockout-canvas")
            .role("img")
            .label("3D 白模原生视口")
            .w_full()
            .h(330.0)
            .clip_rounded(8.0)
            .fill(c(0x0b, 0x0e, 0x12))
            .border(1.0, p.border)
            .cursor(Cursor::Pointer)
            .on_drag(
                |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| match d.phase {
                    Phase::Down => d.set_data_xy([0.0, 0.0]),
                    Phase::Move => {
                        let prev = d.data_xy();
                        let dx = d.dx - prev[0];
                        let dy = d.dy - prev[1];
                        d.set_data_xy([d.dx, d.dy]);
                        if dx.abs() + dy.abs() > 0.01 {
                            s.stop_blockout_playback();
                            s.blockout_mutate(|sc| scene3d::orbit(sc, dx, dy));
                        }
                    }
                    Phase::Up => {}
                },
            )
            .on_wheel(|s: &mut State, ev, _tx: &mut rune::Tx| {
                let amount = (-f64::from(ev.dy) * 0.02).clamp(-2.5, 2.5);
                if amount.abs() > 0.001 {
                    s.stop_blockout_playback();
                    s.blockout_mutate(|sc| {
                        scene3d::dolly(sc, amount);
                    });
                }
                true
            });
        viewer_panel = viewer_panel
            .child(canvas)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(muted(
                        "拖动视口环绕机位，鼠标滚轮沿视线前进 / 后退；机位写回 scene.camera 并随白模保存。",
                        p,
                    ))
                    .child(el().grow(1.0))
                    .child(muted(
                        format!(
                            "对象 {} · 灯光 {}",
                            objects.len(),
                            scene_val
                                .get("lights")
                                .and_then(Value::as_array)
                                .map(Vec::len)
                                .unwrap_or(0)
                        ),
                        p,
                    )),
            );
    } else {
        viewer_panel = viewer_panel.child(muted("正在读取白模场景…", p));
    }
    main = main.child(viewer_panel);
    if s.blockout_scene.is_some() {
        main = main.child(blockout_animation_panel(s, p));
    }

    if let Some(scene_val) = &s.blockout_scene {
        let objects = scene_val
            .get("objects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut obj_panel = panel(p).key("blockout-objects").child(section_title(
            "对象编辑",
            Some(if s.blockout_selected.is_some() {
                "点击对象或左栏选择".into()
            } else {
                "先选中一个对象".into()
            }),
            p,
        ));
        let mut list = col().w_full().gap(5.0);
        for object in &objects {
            let id = object
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_string();
            let shape = object
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("box")
                .to_string();
            let name = object
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            let active = s.blockout_selected.as_deref() == Some(id.as_str());
            let click_id = id.clone();
            let pos = object.get("position").cloned().unwrap_or(Value::Null);
            let size = object.get("size").cloned().unwrap_or(Value::Null);
            let colr = object
                .get("color")
                .and_then(|v| v.as_str())
                .unwrap_or("默认灰")
                .to_string();
            list = list.child(
                inset_card(p)
                    .key(format!("blockout-card-{}", id))
                    .border(1.0, if active { p.accent_alt } else { p.border })
                    .on_press(move |s: &mut State| s.blockout_selected = Some(click_id.clone()))
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(6.0)
                            .child(badge(shape, p.accent, p))
                            .child(
                                text(name)
                                    .font(theme::LABEL)
                                    .color(p.text)
                                    .grow(1.0)
                                    .min_w(0.0),
                            )
                            .child(
                                muted(format!("位置 {} · 尺寸 {} · {}", pos, size, colr), p)
                                    .truncate(),
                            ),
                    ),
            );
        }
        if objects.is_empty() {
            list = list.child(muted("场景里没有对象。", p));
        }
        obj_panel = obj_panel.child(list);
        if let Some(sel) = s.blockout_selected.clone() {
            let obj = objects
                .iter()
                .find(|o| o.get("id").and_then(Value::as_str) == Some(sel.as_str()))
                .cloned();
            if let Some(obj) = obj {
                let sel_for_del = sel.clone();
                let mut edit_row = row().w_full().gap(5.0).center_y().flex_wrap();
                edit_row = edit_row.child(badge(
                    obj.get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&sel)
                        .to_string(),
                    p.accent_alt_strong,
                    p,
                ));
                for (axis_idx, axis) in ["X", "Y", "Z"].iter().enumerate() {
                    for (field, label) in [("position", "位置"), ("size", "尺寸")] {
                        let id1 = sel.clone();
                        let field1 = field.to_string();
                        edit_row = edit_row.child(
                            button(
                                format!("blockout-{field}-{axis}-minus"),
                                format!("{label}{axis}-"),
                                p,
                                false,
                            )
                            .on_press(move |s: &mut State| {
                                let id = id1.clone();
                                let field = field1.clone();
                                s.blockout_mutate(|sc| {
                                    scene3d::adjust_object(sc, &id, &field, axis_idx, -0.5);
                                });
                            }),
                        );
                        let id2 = sel.clone();
                        let field2 = field.to_string();
                        edit_row = edit_row.child(
                            button(
                                format!("blockout-{field}-{axis}-plus"),
                                format!("{label}{axis}+"),
                                p,
                                false,
                            )
                            .on_press(move |s: &mut State| {
                                let id = id2.clone();
                                let field = field2.clone();
                                s.blockout_mutate(|sc| {
                                    scene3d::adjust_object(sc, &id, &field, axis_idx, 0.5);
                                });
                            }),
                        );
                    }
                }
                let id_rot_l = sel.clone();
                let id_rot_r = sel.clone();
                edit_row = edit_row
                    .child(button("blockout-rot-minus", "绕Y -15°", p, false).on_press(
                        move |s: &mut State| {
                            let id = id_rot_l.clone();
                            s.blockout_mutate(|sc| {
                                scene3d::adjust_object(sc, &id, "rotation", 1, -15.0);
                            });
                        },
                    ))
                    .child(button("blockout-rot-plus", "绕Y +15°", p, false).on_press(
                        move |s: &mut State| {
                            let id = id_rot_r.clone();
                            s.blockout_mutate(|sc| {
                                scene3d::adjust_object(sc, &id, "rotation", 1, 15.0);
                            });
                        },
                    ))
                    .child(
                        danger_button("blockout-remove-object", "删除对象", p).on_press(
                            move |s: &mut State| {
                                let id = sel_for_del.clone();
                                s.blockout_mutate(|sc| {
                                    scene3d::remove_object(sc, &id);
                                });
                                s.blockout_selected = None;
                            },
                        ),
                    );
                obj_panel = obj_panel.child(edit_row);
            }
        }
        main = main.child(obj_panel);
        let mut env = panel(p)
            .key("blockout-env")
            .child(section_title("灯光与机位", None, p));
        env = env.child(
            muted(
                format!(
                    "机位 fov {}° · 位置 {} · 目标 {}",
                    scene_val
                        .pointer("/camera/fov")
                        .and_then(Value::as_f64)
                        .unwrap_or(45.0),
                    scene_val
                        .pointer("/camera/position")
                        .cloned()
                        .unwrap_or(Value::Null),
                    scene_val
                        .pointer("/camera/target")
                        .cloned()
                        .unwrap_or(Value::Null)
                ),
                p,
            )
            .wrap(),
        );
        if let Some(lights) = scene_val.get("lights").and_then(Value::as_array) {
            for light in lights {
                env = env.child(muted(
                    format!(
                        "灯光 位置 {} · 强度 {:.2} · 颜色 {}",
                        light.get("position").cloned().unwrap_or(Value::Null),
                        light
                            .get("intensity")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.2),
                        light.get("color").and_then(Value::as_str).unwrap_or("白")
                    ),
                    p,
                ));
            }
        }
        main = main.child(env);
    }
    desk_parts(s, p, side, main, true)
}

fn blockout_animation_panel(s: &State, p: &Palette) -> El {
    let has_anim = s
        .blockout_scene
        .as_ref()
        .is_some_and(scene3d::has_animation);
    let keys = s
        .blockout_scene
        .as_ref()
        .map(scene3d::animation_keys)
        .unwrap_or_default();
    let duration = s
        .blockout_scene
        .as_ref()
        .map(scene3d::animation_duration_s)
        .unwrap_or(0.0);
    let fps = s
        .blockout_scene
        .as_ref()
        .map(scene3d::animation_fps)
        .unwrap_or(24);
    let preview_time = s.blockout_preview_ms as f64 / 1000.0;
    let mut controls = row().w_full().gap(6.0).center_y().flex_wrap();
    controls = controls
        .child(
            button(
                "blockout-play",
                if s.blockout_playing {
                    "暂停"
                } else {
                    "播放"
                },
                p,
                s.blockout_playing,
            )
            .disabled(!has_anim)
            .on_press(|s: &mut State| s.toggle_blockout_playback()),
        )
        .child(
            button("blockout-preview-minus", "时间 -0.1s", p, false)
                .on_press(|s: &mut State| s.seek_blockout_preview(-100)),
        )
        .child(
            text(format!("{preview_time:.2}s / {duration:.2}s"))
                .font(theme::LABEL)
                .color(p.text)
                .w(112.0),
        )
        .child(
            button("blockout-preview-plus", "时间 +0.1s", p, false)
                .on_press(|s: &mut State| s.seek_blockout_preview(100)),
        )
        .child(
            button(
                "blockout-follow-camera",
                "跟随视角",
                p,
                s.blockout_follow_camera,
            )
            .disabled(!has_anim)
            .on_press(|s: &mut State| s.set_blockout_camera_mode(true)),
        )
        .child(
            button(
                "blockout-fixed-camera",
                "固定视角",
                p,
                !s.blockout_follow_camera,
            )
            .on_press(|s: &mut State| s.set_blockout_camera_mode(false)),
        )
        .child(
            button("blockout-cycle-fps", format!("帧率 {fps} fps"), p, false)
                .on_press(|s: &mut State| s.cycle_blockout_fps()),
        )
        .child(
            purple_button("blockout-capture-key", "捕获当前视角", p)
                .on_press(|s: &mut State| s.capture_blockout_key()),
        );

    let mut panel_box = panel(p)
        .key("blockout-animation")
        .child(section_title(
            "相机动画",
            Some(format!("{} 个关键帧 · {} fps", keys.len(), fps)),
            p,
        ))
        .child(controls);
    if keys.is_empty() {
        return panel_box.child(muted(
            "调整机位后点「捕获当前视角」创建第一个关键帧，再播放跟随 / 固定视角。",
            p,
        ));
    }

    let mut key_list = row().w_full().gap(5.0).flex_wrap();
    for (index, key) in keys.iter().enumerate() {
        let time_s = key.get("time_s").and_then(Value::as_f64).unwrap_or(0.0);
        let fov = key.get("fov").and_then(Value::as_f64).unwrap_or(45.0);
        let active = s.blockout_selected_key == Some(index);
        key_list = key_list.child(
            button(
                format!("blockout-key-{index}"),
                format!("帧 {} · {time_s:.2}s · FOV {fov:.0}°", index + 1),
                p,
                active,
            )
            .on_press(move |s: &mut State| s.select_blockout_key(index)),
        );
    }
    panel_box = panel_box.child(key_list);

    let Some(index) = s.blockout_selected_key.filter(|index| *index < keys.len()) else {
        return panel_box.child(muted("点选一个关键帧后可编辑时间、FOV、机位和看向点。", p));
    };
    let key = &keys[index];
    let time_s = key.get("time_s").and_then(Value::as_f64).unwrap_or(0.0);
    let fov = key.get("fov").and_then(Value::as_f64).unwrap_or(45.0);
    let vector_text = |field: &str| {
        key.get(field)
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|value| format!("{value:.1}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_else(|| "—".into())
    };
    let mut editor = row().w_full().gap(5.0).center_y().flex_wrap();
    editor = editor
        .child(badge(
            format!("编辑帧 {} · {time_s:.2}s · FOV {fov:.0}°", index + 1),
            p.accent_alt_strong,
            p,
        ))
        .child(
            button("blockout-key-time-minus", "时间 -0.1s", p, false)
                .on_press(|s: &mut State| s.adjust_blockout_key_time(-0.1)),
        )
        .child(
            button("blockout-key-time-plus", "时间 +0.1s", p, false)
                .on_press(|s: &mut State| s.adjust_blockout_key_time(0.1)),
        )
        .child(
            button("blockout-key-fov-minus", "FOV -5°", p, false)
                .on_press(|s: &mut State| s.adjust_blockout_key("fov", 0, -5.0)),
        )
        .child(
            button("blockout-key-fov-plus", "FOV +5°", p, false)
                .on_press(|s: &mut State| s.adjust_blockout_key("fov", 0, 5.0)),
        );
    for (field, label_text) in [("position", "机位"), ("target", "看向")] {
        for (axis, axis_name) in ["X", "Y", "Z"].iter().enumerate() {
            editor = editor
                .child(
                    button(
                        format!("blockout-key-{field}-{axis}-minus"),
                        format!("{label_text}{axis_name}-"),
                        p,
                        false,
                    )
                    .on_press(move |s: &mut State| {
                        s.adjust_blockout_key(field, axis, -0.5);
                    }),
                )
                .child(
                    button(
                        format!("blockout-key-{field}-{axis}-plus"),
                        format!("{label_text}{axis_name}+"),
                        p,
                        false,
                    )
                    .on_press(move |s: &mut State| {
                        s.adjust_blockout_key(field, axis, 0.5);
                    }),
                );
        }
    }
    editor = editor.child(
        danger_button("blockout-key-delete", "删除关键帧", p)
            .on_press(|s: &mut State| s.delete_blockout_key()),
    );
    panel_box.child(col().w_full().gap(5.0).child(editor).child(muted(
        format!(
            "机位 {} · 看向 {}",
            vector_text("position"),
            vector_text("target")
        ),
        p,
    )))
}

// ================================================================
// 素材源
// ================================================================
fn sources_desk(s: &State, p: &Palette) -> DeskParts {
    let sites = s.sources.as_ref().map(|d| d.sites.len()).unwrap_or(0);
    let visible = s.filtered_sources();
    let mut side = sidebar_box(s, p);
    side = side.child(section_title(
        "素材源",
        Some(format!("{}/{}", visible.len(), sites)),
        p,
    ));
    side = side.child(
        text_field(&s.sources_query, "sources-filter", "筛选站点 / 类型", p)
            .on_edit(|s: &mut State| &mut s.sources_query),
    );
    side = side.child(
        button(
            "sources-verified-only",
            if s.source_verified_only {
                "只看已实测 ✓"
            } else {
                "只看已实测"
            },
            p,
            s.source_verified_only,
        )
        .w_full()
        .on_press(|s: &mut State| s.source_verified_only = !s.source_verified_only),
    );
    let all_active = s.source_site.is_none();
    side = side.child(
        el().key("source-all")
            .role("button")
            .label("全部站点")
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(8.0)
            .center_y()
            .justify_between()
            .radius(6.0)
            .fill(if all_active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if all_active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(|s: &mut State| s.source_site = None)
            .child(text("全部站点").font(theme::LABEL).color(if all_active {
                p.text
            } else {
                p.muted
            }))
            .child(
                text(format!(
                    "{}",
                    s.sources.as_ref().map(|d| d.ranked_count).unwrap_or(0)
                ))
                .font(theme::LABEL)
                .color(p.text),
            ),
    );
    let mut site_list = scroll_col()
        .key("source-site-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0);
    for site in &visible {
        let id = site.id.clone();
        let active = s.source_site.as_deref() == Some(site.id.as_str());
        let score = if site.unverified {
            "未实测".to_string()
        } else {
            site.score
                .as_ref()
                .map(|sc| format!("{:.1}", sc.total))
                .unwrap_or_else(|| "—".into())
        };
        let btn = el()
            .key(format!("source-site-{}", site.id))
            .role("button")
            .label(site.name.clone())
            .help(site.notes.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(8.0)
            .center_y()
            .justify_between()
            .gap(6.0)
            .radius(6.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.source_site = Some(id.clone()))
            .child(
                text(site.name.clone())
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted })
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(text(score).font(theme::small()).color(if site.unverified {
                p.muted
            } else {
                p.ok
            }));
        site_list = site_list.child(btn);
    }
    if visible.is_empty() {
        site_list = site_list.child(muted("没有匹配的站点。", p));
    }
    side = side.child(with_scroll_bar(site_list, p));
    let counts_text = s
        .sources
        .as_ref()
        .map(|d| format!("已实测 {} · 未实测 {}", d.ranked_count, d.unverified_count))
        .unwrap_or_else(|| "加载站点目录…".into());
    side = side.child(muted(counts_text, p));

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    let kind_label = SOURCE_KINDS[s.source_search_kind.min(SOURCE_KINDS.len() - 1)].1;
    let site_name = s
        .source_site
        .as_ref()
        .and_then(|id| {
            s.sources
                .as_ref()
                .and_then(|d| d.sites.iter().find(|x| &x.id == id))
        })
        .map(|x| x.name.clone())
        .unwrap_or_else(|| "全部站点".into());
    let search_panel = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(8.0)
                .child(title("素材来源", p))
                .child(muted(
                    s.sources
                        .as_ref()
                        .map(|d| {
                            format!(
                                "{} 个站点 · 已实测排名 {} · 未实测 {}",
                                d.sites.len(),
                                d.ranked_count,
                                d.unverified_count
                            )
                        })
                        .unwrap_or_else(|| "加载中…".into()),
                    p,
                )),
        )
        .child(muted(
            "配置驱动的站点目录；搜索已接 Openverse / Wikimedia，Pexels / Pixabay 填 key 后可用。",
            p,
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .center_y()
                .child(
                    text_field(
                        &s.source_search_query,
                        "source-search-input",
                        "英文关键词，例如 sunset beach",
                        p,
                    )
                    .w(300.0)
                    .on_edit(|s: &mut State| &mut s.source_search_query),
                )
                .child(
                    button("source-kind-cycle", format!("类型：{kind_label}"), p, false).on_press(
                        |s: &mut State| {
                            s.source_search_kind = (s.source_search_kind + 1) % SOURCE_KINDS.len();
                        },
                    ),
                )
                .child(badge(format!("站点：{site_name}"), p.accent_alt, p))
                .child(
                    button(
                        "source-search-btn",
                        if s.action_pending {
                            "搜索中…"
                        } else {
                            "搜索"
                        },
                        p,
                        true,
                    )
                    .disabled(s.source_search_query.text.trim().is_empty() || s.action_pending)
                    .on_press(|s: &mut State| {
                        let q = s.source_search_query.text.trim().to_owned();
                        if q.is_empty() {
                            return;
                        }
                        let kind = SOURCE_KINDS[s.source_search_kind.min(SOURCE_KINDS.len() - 1)].0;
                        s.source_message = None;
                        s.request_action(Action::SearchSources {
                            q,
                            kind: (!kind.is_empty()).then(|| kind.to_string()),
                            site: s.source_site.clone(),
                        });
                    }),
                ),
        );
    main = main.child(search_panel.key("sources-search"));

    if let Some(search) = &s.source_search {
        let mut result_panel = panel(p).child(section_title(
            "搜索结果",
            Some(format!("{} 条", search.results.len())),
            p,
        ));
        let mut statuses = row().w_full().gap(6.0).flex_wrap();
        for site in &search.sites {
            let color = match site.status.as_str() {
                "ok" => p.ok,
                "missing_key" | "unmapped" => p.warn,
                "error" => p.danger,
                _ => p.muted,
            };
            statuses = statuses.child(badge(
                format!("{}：{} ({})", site.site, site.status, site.count),
                color,
                p,
            ));
        }
        result_panel = result_panel.child(statuses);
        if search.results.is_empty() {
            result_panel = result_panel.child(muted(
                "没有结果。看看上面的站点状态：缺 key、中文未映射或该站还没接。",
                p,
            ));
        }
        for hit in &search.results {
            let hit_for_import = hit.clone();
            let import_btn = button(
                format!("source-import-{}-{}", hit.site, hit.id),
                "导入工程",
                p,
                true,
            )
            .disabled(s.project_id.is_none() || s.action_pending)
            .on_press(move |s: &mut State| {
                let Some(project_id) = s.project_id.clone() else {
                    return;
                };
                s.request_action(Action::ImportSource {
                    project_id,
                    hit: hit_for_import.clone(),
                });
            });
            let mut card = inset_card(p)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(hit.title.clone())
                                .font(theme::LABEL)
                                .color(p.text)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(badge(hit.kind.clone(), p.accent, p)),
                )
                .child(
                    row()
                        .w_full()
                        .gap(5.0)
                        .flex_wrap()
                        .child(badge(hit.site.clone(), p.accent_alt, p))
                        .child(badge(
                            if hit.commercial_ok {
                                "可商用"
                            } else {
                                "需核对许可"
                            },
                            if hit.commercial_ok { p.ok } else { p.warn },
                            p,
                        ))
                        .child(muted(
                            format!(
                                "{}{}{}",
                                hit.license,
                                hit.author
                                    .as_ref()
                                    .map(|a| format!(" · {a}"))
                                    .unwrap_or_default(),
                                match (hit.width, hit.height) {
                                    (Some(w), Some(h)) => format!(" · {w}×{h}"),
                                    _ => String::new(),
                                }
                            ),
                            p,
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(
                            muted(hit.page_url.clone(), p)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(import_btn),
                );
            if s.project_id.is_none() {
                card = card.child(muted("先在左侧选择一个工程，搜索结果才能导入素材库。", p));
            }
            result_panel =
                result_panel.child(card.key(format!("source-hit-{}-{}", hit.site, hit.id)));
        }
        main = main.child(result_panel.key("sources-results"));
    }
    if let Some(msg) = &s.source_message {
        main = main.child(
            panel(p)
                .key("sources-message")
                .child(text(msg.clone()).font(theme::LABEL).color(p.ok)),
        );
    }

    let mut catalog = panel(p).key("sources-catalog").child(section_title(
        "站点目录",
        Some("已实测排名 / 未实测".into()),
        p,
    ));
    let catalog_sites: Vec<&SourceSite> = s
        .sources
        .as_ref()
        .map(|d| {
            d.sites
                .iter()
                .filter(|site| s.source_site.as_deref().is_none_or(|id| id == site.id))
                .collect()
        })
        .unwrap_or_default();
    if catalog_sites.is_empty() {
        catalog = catalog.child(muted("目录为空：检查 config/sources.yaml。", p));
    }
    for site in catalog_sites {
        let mut card = inset_card(p).key(format!("source-catalog-{}", site.id));
        let mut head = row().w_full().center_y().gap(6.0).child(
            text(site.name.clone())
                .font(theme::TITLE)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0),
        );
        if site.unverified {
            head = head.child(badge("未实测", p.muted, p));
        } else if let Some(score) = &site.score {
            head = head.child(badge(
                format!("{:.1} · {}", score.total, score.grade),
                p.ok,
                p,
            ));
        } else {
            head = head.child(badge("已实测", p.ok, p));
        }
        card = card.child(head);
        let mut tags = row().w_full().gap(5.0).flex_wrap();
        for kind in &site.kinds {
            tags = tags.child(badge(kind.clone(), p.accent, p));
        }
        tags = tags.child(badge(site.access.clone(), p.panel2, p));
        tags = tags.child(badge(
            if site.commercial_ok {
                "可商用"
            } else {
                "需核对许可"
            },
            if site.commercial_ok { p.ok } else { p.warn },
            p,
        ));
        card = card.child(tags);
        if let Some(score) = &site.score
            && !site.unverified
        {
            card = card.child(muted(
                format!(
                    "p95 {}ms · {} 条 · {} 次采样",
                    score.p95_ms, score.items, score.samples
                ),
                p,
            ));
        }
        if let Some(auth_env) = &site.auth_env {
            card = card.child(muted(format!("需要 key：{auth_env}（只能自己粘贴）"), p));
        }
        if !site.notes.is_empty() {
            card = card.child(muted(site.notes.clone(), p).wrap());
        }
        if !site.homepage.is_empty() {
            card = card.child(muted(format!("主页 {}", site.homepage), p).truncate());
        }
        catalog = catalog.child(card);
    }
    main = main.child(catalog);
    main = main.child(muted(
        "评测分数只来自 sdwd sources bench 写出的 state/sources-score.json；界面不编造延迟、条数或结果。",
        p,
    ).wrap());

    desk_parts(s, p, side, main, true)
}

// ================================================================
// 平台
// ================================================================
fn platforms_desk(s: &State, p: &Palette) -> DeskParts {
    let connected = s.platforms.iter().filter(|x| x.connected).count();
    let visible = s.filtered_platforms();
    let mut side = sidebar_box(s, p);
    side = side.child(section_title(
        "平台",
        Some(format!("已连接 {connected}/{}", s.platforms.len())),
        p,
    ));
    side = side.child(
        text_field(&s.platforms_query, "platform-filter", "筛选平台 / 账号", p)
            .on_edit(|s: &mut State| &mut s.platforms_query),
    );
    side = side.child(
        button(
            "platforms-connected-only",
            if s.platforms_connected_only {
                "只看已连接 ✓"
            } else {
                "只看已连接"
            },
            p,
            s.platforms_connected_only,
        )
        .w_full()
        .on_press(|s: &mut State| s.platforms_connected_only = !s.platforms_connected_only),
    );
    let mut list = scroll_col()
        .key("platform-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0);
    for platform in &visible {
        let id = platform.id.clone();
        let active = s.platform_id.as_deref() == Some(platform.id.as_str());
        let account_text = platform
            .account
            .as_ref()
            .map(|a| a.status.clone())
            .unwrap_or_else(|| "未登录".into());
        let btn = el()
            .key(format!("platform-{}", platform.id))
            .role("button")
            .label(platform.label.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(34.0)
            .px(8.0)
            .center_y()
            .gap(6.0)
            .radius(6.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    p.accent.alpha(0.65)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.platform_id = Some(id.clone());
                s.start_refresh();
            })
            .child(el().size(7.0, 7.0).radius(3.5).fill(if platform.connected {
                p.ok
            } else {
                p.muted
            }))
            .child(
                text(platform.label.clone())
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted })
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(if platform.unverified {
                muted("未实测", p)
            } else {
                el()
            })
            .child(text(account_text).font(theme::small()).color(p.muted));
        list = list.child(btn);
    }
    if visible.is_empty() {
        list = list.child(muted("没有匹配的平台。", p));
    }
    if s.platforms.is_empty() {
        list = list.child(muted("还没有平台配置。", p));
    }
    side = side.child(with_scroll_bar(list, p));

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    let summary = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .gap(8.0)
                .child(title("平台", p))
                .child(if s.platform_verified {
                    badge("已对真实账号验收", p.ok, p)
                } else {
                    badge("未对真实账号验收", p.muted, p)
                }),
        )
        .child(muted(
            "登录由你在本机浏览器里扫码/填验证码完成；作品和指标只读取平台自己的接口。没有登录或没同步成功时保持空状态。",
            p,
        ).wrap());
    main = main.child(summary.key("platforms-summary"));

    let mut cards = row().key("platforms-cards").w_full().gap(8.0).flex_wrap();
    for platform in &s.platforms {
        let id = platform.id.clone();
        let active = s.platform_id.as_deref() == Some(platform.id.as_str());
        let account = platform
            .account
            .as_ref()
            .and_then(|a| (!a.display_name.is_empty()).then(|| a.display_name.clone()));
        let card = col()
            .key(format!("platform-card-{}", platform.id))
            .role("button")
            .label(platform.label.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .min_w(180.0)
            .padding(10.0)
            .gap(4.0)
            .radius(9.0)
            .fill(if active { c(0x17, 0x16, 0x2a) } else { p.card2 })
            .border(1.0, if active { p.accent_alt } else { p.border })
            .shadow(1.0, 6.0, if active { p.shadow_alt } else { p.shadow })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.platform_id = Some(id.clone());
                s.start_refresh();
            })
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(
                        text(platform.label.clone())
                            .font(theme::TITLE)
                            .color(p.text),
                    )
                    .child(el().size(8.0, 8.0).radius(4.0).fill(if platform.connected {
                        p.ok
                    } else {
                        p.muted
                    })),
            )
            .child(muted(
                if platform.connected {
                    format!(
                        "已登录{}",
                        account.map(|a| format!(" · {a}")).unwrap_or_default()
                    )
                } else {
                    "未登录".into()
                },
                p,
            ))
            .child(
                row()
                    .gap(4.0)
                    .flex_wrap()
                    .child(badge("未验收", p.muted, p))
                    .child(if platform.publish_enabled {
                        badge("可发布", p.accent, p)
                    } else {
                        badge("无发布入口", p.muted, p)
                    }),
            );
        cards = cards.child(card);
    }
    main = main.child(cards);

    let active = s
        .platform_id
        .as_ref()
        .and_then(|id| s.platforms.iter().find(|x| &x.id == id))
        .or_else(|| s.platforms.first());
    if let Some(active) = active {
        let platform_id = active.id.clone();
        let mut detail = panel(p);

        let login_id = platform_id.clone();
        let logout_id = platform_id.clone();
        let sync_id = platform_id.clone();
        detail = detail
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_start()
                    .gap(10.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(3.0)
                            .child(
                                text(active.label.clone())
                                    .font(theme::heading())
                                    .color(p.text),
                            )
                            .child(muted(format!("登录页 {}", active.login_url), p).truncate()),
                    )
                    .child(
                        row()
                            .gap(6.0)
                            .center_y()
                            .flex_wrap()
                            .child(
                                button(
                                    "platform-login",
                                    if active.connected {
                                        "重新登录"
                                    } else {
                                        "登录"
                                    },
                                    p,
                                    true,
                                )
                                .disabled(s.action_pending)
                                .on_press(move |s: &mut State| {
                                    s.request_action(Action::PlatformLogin {
                                        id: login_id.clone(),
                                    });
                                }),
                            )
                            .child(if active.connected {
                                danger_button("platform-logout", "退出登录", p)
                                    .disabled(s.action_pending)
                                    .on_press(move |s: &mut State| {
                                        s.request_action(Action::PlatformLogout {
                                            id: logout_id.clone(),
                                        });
                                    })
                            } else {
                                el()
                            })
                            .child(
                                button("platform-sync", "同步作品", p, false)
                                    .disabled(!active.connected || s.action_pending)
                                    .on_press(move |s: &mut State| {
                                        s.request_action(Action::PlatformSync {
                                            id: sync_id.clone(),
                                        });
                                    }),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(badge(
                        if active.connected {
                            "已连接（本机 profile）"
                        } else {
                            "未登录 / 未连接"
                        },
                        if active.connected { p.ok } else { p.muted },
                        p,
                    ))
                    .child(muted(
                        active
                            .account
                            .as_ref()
                            .map(|a| {
                                format!(
                                    "登录时间 {} · Cookie {} 条",
                                    fmt_time(a.last_login_at.unwrap_or(0)),
                                    a.cookie_count
                                )
                            })
                            .unwrap_or_else(|| "无账号会话".into()),
                        p,
                    ))
                    .child(muted(
                        format!(
                            "数据源 {}",
                            if active.data_source.is_empty() {
                                "—"
                            } else {
                                &active.data_source
                            }
                        ),
                        p,
                    )),
            );
        if !active.login_methods.is_empty() {
            detail = detail.child(muted(
                format!("登录方式：{}", active.login_methods.join(" / ")),
                p,
            ));
        }
        main = main.child(detail.key("platforms-detail"));

        // 原生发布表单
        let media_ids: Vec<String> = s
            .assets
            .iter()
            .filter(|a| matches!(a.kind.as_str(), "video" | "image"))
            .map(|a| a.id.clone())
            .collect();
        let image_ids: Vec<String> = s
            .assets
            .iter()
            .filter(|a| a.kind == "image")
            .map(|a| a.id.clone())
            .collect();
        let asset_name = s
            .publish_asset_id
            .as_ref()
            .and_then(|id| s.assets.iter().find(|a| &a.id == id))
            .map(|a| a.file_name().to_string())
            .unwrap_or_else(|| "未选择".into());
        let cover_name = s
            .publish_cover_id
            .as_ref()
            .and_then(|id| s.assets.iter().find(|a| &a.id == id))
            .map(|a| a.file_name().to_string())
            .unwrap_or_else(|| "不设置封面".into());
        let tags_preview = s
            .publish_tags
            .text
            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
            .map(|t| t.trim().trim_start_matches('#'))
            .filter(|t| !t.is_empty())
            .map(|t| format!("#{t}"))
            .collect::<Vec<_>>()
            .join(" ");
        let mut publish_panel = panel(p).key("platform-publish").child(section_title(
            "发布",
            Some(if active.publish_enabled {
                "走作业队列".into()
            } else {
                "该平台没有普通发布页".into()
            }),
            p,
        ));
        if s.project_id.is_none() {
            publish_panel = publish_panel.child(muted("先在左侧选择一个工程。", p));
        } else if !active.publish_enabled {
            publish_panel = publish_panel.child(muted(
                "该平台没有普通发布页（v1 也没有），这一轮不提供发布。",
                p,
            ));
        } else if !active.connected {
            publish_panel = publish_panel.child(muted("先登录平台账号，再填写发布表单。", p));
        } else {
            let ids_for_asset = media_ids.clone();
            let ids_for_cover = image_ids.clone();
            publish_panel = publish_panel
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .flex_wrap()
                        .child(
                            button(
                                "publish-asset-cycle",
                                format!("发布素材：{asset_name}"),
                                p,
                                false,
                            )
                            .disabled(media_ids.is_empty())
                            .on_press(move |s: &mut State| {
                                if ids_for_asset.is_empty() {
                                    return;
                                }
                                let next = match &s.publish_asset_id {
                                    Some(id) => ids_for_asset
                                        .iter()
                                        .position(|x| x == id)
                                        .map(|i| (i + 1) % ids_for_asset.len())
                                        .unwrap_or(0),
                                    None => 0,
                                };
                                s.publish_asset_id = Some(ids_for_asset[next].clone());
                            }),
                        )
                        .child(
                            button(
                                "publish-cover-cycle",
                                format!("封面：{cover_name}"),
                                p,
                                false,
                            )
                            .disabled(image_ids.is_empty())
                            .on_press(move |s: &mut State| {
                                if ids_for_cover.is_empty() {
                                    s.publish_cover_id = None;
                                    return;
                                }
                                s.publish_cover_id = match &s.publish_cover_id {
                                    None => Some(ids_for_cover[0].clone()),
                                    Some(id) => {
                                        ids_for_cover.iter().position(|x| x == id).and_then(|i| {
                                            if i + 1 < ids_for_cover.len() {
                                                Some(ids_for_cover[i + 1].clone())
                                            } else {
                                                None
                                            }
                                        })
                                    }
                                };
                            }),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_start()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(160.0)
                                .gap(3.0)
                                .child(label("标题 *", p))
                                .child(
                                    text_field(&s.publish_title, "publish-title", "视频标题", p)
                                        .on_edit(|s: &mut State| &mut s.publish_title),
                                ),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(160.0)
                                .gap(3.0)
                                .child(label("标签（空格/逗号分隔）", p))
                                .child(
                                    text_field(&s.publish_tags, "publish-tags", "雨夜 短片", p)
                                        .on_edit(|s: &mut State| &mut s.publish_tags),
                                ),
                        ),
                )
                .child(
                    area_field(&s.publish_desc, "publish-desc", "描述（可选）", 58.0, p)
                        .on_edit(|s: &mut State| &mut s.publish_desc),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(muted(
                            if tags_preview.is_empty() {
                                "标签预览：—".to_string()
                            } else {
                                format!("标签预览：{tags_preview}")
                            },
                            p,
                        ))
                        .child(el().grow(1.0))
                        .child(
                            purple_button(
                                "publish-submit",
                                if s.action_pending {
                                    "提交中…"
                                } else {
                                    "发布"
                                },
                                p,
                            )
                            .disabled(
                                s.action_pending
                                    || s.publish_asset_id.is_none()
                                    || s.publish_title.text.trim().is_empty(),
                            )
                            .on_press(|s: &mut State| s.submit_publish()),
                        ),
                );
            if let Some(msg) = &s.publish_message {
                publish_panel = publish_panel.child(
                    copy_text(msg.clone())
                        .font(theme::LABEL)
                        .color(p.text)
                        .wrap(),
                );
            }
        }
        main = main.child(publish_panel);

        let mut works_panel = panel(p).key("platforms-works").child(section_title(
            "作品与指标",
            s.platform_works
                .as_ref()
                .and_then(|w| w.last_synced_at)
                .map(|t| format!("上次同步 {}", fmt_time(t))),
            p,
        ));
        let works = s
            .platform_works
            .as_ref()
            .map(|w| w.works.clone())
            .unwrap_or_default();
        if works.is_empty() {
            works_panel =
                works_panel.child(muted("还没有缓存的作品；点「同步作品」从平台接口读取。", p));
        }
        for work in works {
            works_panel = works_panel.child(
                inset_card(p).child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(if work.title.is_empty() {
                                work.id.clone()
                            } else {
                                work.title.clone()
                            })
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                        )
                        .child(mono(short_id(&work.id), p)),
                ),
            );
        }
        main = main.child(works_panel);

        let mut pubs_panel = panel(p).key("platforms-pubs").child(section_title(
            "发布记录",
            Some(format!("{} 条", s.platform_publishes.len())),
            p,
        ));
        if s.platform_publishes.is_empty() {
            pubs_panel = pubs_panel.child(muted("还没有发布记录。", p));
        }
        for record in &s.platform_publishes {
            let mut card = inset_card(p).child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        text(if record.title.is_empty() {
                            format!("素材 {}", short_id(&record.asset_id))
                        } else {
                            record.title.clone()
                        })
                        .font(theme::LABEL)
                        .color(p.text)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(badge(
                        record.state.clone(),
                        state_color(&record.state, p),
                        p,
                    ))
                    .child(muted(fmt_time(record.created_at), p)),
            );
            if let Some(err) = &record.error {
                card = card.child(
                    copy_text(err.clone())
                        .font(theme::LABEL)
                        .color(p.danger)
                        .wrap(),
                );
            }
            pubs_panel = pubs_panel.child(card);
        }
        main = main.child(pubs_panel);
    }

    desk_parts(s, p, side, main, true)
}

// ================================================================
// 导出
// ================================================================
fn exports_desk(s: &State, p: &Palette) -> DeskParts {
    let visible = s.filtered_export_projects();
    let mut side = sidebar_box(s, p);
    side = side.child(section_title(
        "工程",
        Some(format!(
            "{} 已选 / {}",
            s.export_picked.len(),
            s.projects.len()
        )),
        p,
    ));
    side = side.child(
        text_field(&s.exports_query, "exports-filter", "筛选工程", p)
            .on_edit(|s: &mut State| &mut s.exports_query),
    );
    side = side.child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                button("exports-select-all", "全选", p, false)
                    .disabled(visible.is_empty())
                    .on_press(|s: &mut State| {
                        let ids: Vec<String> = s
                            .filtered_export_projects()
                            .iter()
                            .map(|p| p.id.clone())
                            .collect();
                        for id in ids {
                            if !s.export_picked.contains(&id) {
                                s.export_picked.push(id);
                            }
                        }
                    }),
            )
            .child(
                button("exports-clear", "清空", p, false)
                    .disabled(s.export_picked.is_empty())
                    .on_press(|s: &mut State| s.export_picked.clear()),
            ),
    );
    let mut list = scroll_col()
        .key("export-project-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0);
    for project in &visible {
        let id = project.id.clone();
        let picked = s.export_picked.contains(&project.id);
        let btn = el()
            .key(format!("export-project-{}", project.id))
            .role("button")
            .label(project.name.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .h(32.0)
            .px(8.0)
            .center_y()
            .gap(6.0)
            .radius(6.0)
            .fill(if picked {
                p.accent.alpha(0.14)
            } else {
                Color::TRANSPARENT
            })
            .border(
                1.0,
                if picked {
                    p.accent.alpha(0.6)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                if let Some(pos) = s.export_picked.iter().position(|x| x == &id) {
                    s.export_picked.remove(pos);
                } else {
                    s.export_picked.push(id.clone());
                }
            })
            .child(
                text(if picked { "✓" } else { "○" })
                    .font(theme::LABEL)
                    .color(if picked { p.accent } else { p.muted }),
            )
            .child(
                text(project.name.clone())
                    .font(theme::LABEL)
                    .color(p.text)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(muted(project.status.clone(), p));
        list = list.child(btn);
    }
    if visible.is_empty() {
        list = list.child(muted("没有匹配的工程。", p));
    }
    side = side.child(with_scroll_bar(list, p));

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    let project = s.project();
    main = main.child(
        panel(p)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(title("导出", p))
                    .child(muted(
                        project
                            .map(|pr| format!("当前工程：{}", pr.name))
                            .unwrap_or_else(|| "未选择工程".into()),
                        p,
                    )),
            )
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .child(
                        button("batch-export", "批量导出所选", p, false)
                            .disabled(s.export_picked.is_empty() || s.action_pending)
                            .on_press(|s: &mut State| {
                                s.request_action(Action::BatchExport {
                                    project_ids: s.export_picked.clone(),
                                });
                            }),
                    )
                    .child(muted(
                        format!("已选 {} 个工程；当前分支可导出 MP4", s.export_picked.len()),
                        p,
                    )),
            ),
    );
    if s.project_id.is_none() {
        main = main.child(empty_panel(
            "先选一个工程",
            "在左侧选择工程后可以查看导出检查与记录。",
            p,
        ));
    } else {
        main = main.child(export_panel(s, p));
        main = main.child(pack_panel(s, p));
    }
    desk_parts(s, p, side, main, true)
}

// ================================================================
// 配置
// ================================================================
fn library_scope_bar(
    s: &State,
    p: &Palette,
    global_count: usize,
    project_count: usize,
    reset_workflow: bool,
) -> El {
    let mut bar = row().w_full().gap(6.0).center_y().flex_wrap();
    if s.project_id.is_none() {
        return bar
            .child(badge("全局资源", p.accent_alt, p))
            .child(muted("未选择工程，仅显示全局内置与自定义资源。", p));
    }
    let active_global = s.library_global;
    bar = bar
        .child(
            button(
                "library-scope-global",
                format!("全局 {global_count}"),
                p,
                active_global,
            )
            .on_press(move |s: &mut State| {
                if s.library_global {
                    return;
                }
                s.library_global = true;
                if reset_workflow {
                    s.workflow_id = None;
                    s.workflow_loaded_id = None;
                    s.workflow_doc = None;
                }
                s.start_refresh();
            }),
        )
        .child(
            button(
                "library-scope-project",
                format!("当前工程 {project_count}"),
                p,
                !active_global,
            )
            .on_press(move |s: &mut State| {
                if !s.library_global {
                    return;
                }
                s.library_global = false;
                if reset_workflow {
                    s.workflow_id = None;
                    s.workflow_loaded_id = None;
                    s.workflow_doc = None;
                }
                s.start_refresh();
            }),
        )
        .child(muted(
            if active_global {
                "全局资源可被所有工程自动使用；内置项编辑后保存为自定义副本。"
            } else {
                "当前工程列表自动包含全局资源；可直接编辑并保存到全局或项目。"
            },
            p,
        ));
    bar
}

fn config_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(s, p);
    side = side.child(section_title("配置", None, p));
    for group in ["制作", "模型", "系统"] {
        let mut group_box = col().w_full().gap(4.0).child(label(group, p));
        for cat in ConfigCat::ALL {
            if cat.group() != group {
                continue;
            }
            let active = s.config_cat == cat;
            let btn = el()
                .key(format!("config-cat-{}", cat.id()))
                .role("button")
                .label(cat.label())
                .help(cat.hint())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .h(31.0)
                .px(9.0)
                .center_y()
                .radius(6.0)
                .fill(if active {
                    p.accent.alpha(0.16)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if active {
                        p.accent.alpha(0.65)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    if s.config_cat != cat {
                        s.config_cat = cat;
                        s.agent_approval_dirty = false;
                        if cat == ConfigCat::Diagnostics {
                            s.log_upload_loaded = false;
                        }
                        s.start_refresh();
                    }
                })
                .child(text(cat.label()).font(theme::LABEL).color(if active {
                    p.text
                } else {
                    p.muted
                }));
            group_box = group_box.child(btn);
        }
        side = side.child(group_box);
    }
    side = side.child(
        muted(
            "常用配置按「制作 / 模型 / 系统」分开；原生版不再提供通用 JSON 编辑器。",
            p,
        )
        .wrap(),
    );

    let mut main = scroll_col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0);
    if s.config_cat.needs_project() && s.project_id.is_none() {
        return desk_parts(
            s,
            p,
            side,
            main.child(empty_panel(
                "先选一个工程",
                "项目设定和提示词编译需要绑定当前工程；工作流、角色卡、风格卡和特效模板可先浏览全局资源。",
                p,
            )),
            true,
        );
    }
    let content = match s.config_cat {
        ConfigCat::Models => config_models(s, p),
        ConfigCat::Providers => config_providers(s, p),
        ConfigCat::Diagnostics => config_diagnostics(s, p),
        ConfigCat::Agent => config_agent(s, p),
        ConfigCat::Layout => config_layout(s, p),
        ConfigCat::Desktop => config_desktop(s, p),
        ConfigCat::Cost => config_cost(s, p),
        ConfigCat::Devices => config_devices(s, p),
        ConfigCat::Update => config_update(s, p),
        ConfigCat::Creative => config_creative(s, p),
        ConfigCat::Prompts => config_prompts(s, p),
        ConfigCat::Workflows => config_workflows(s, p),
        ConfigCat::Characters => config_characters(s, p),
        ConfigCat::Styles => config_styles(s, p),
        ConfigCat::Effects => config_effects(s, p),
    };
    main = main.child(content);
    desk_parts(s, p, side, main, true)
}

fn config_models(s: &State, p: &Palette) -> El {
    let mut col_box = col().w_full().gap(8.0);
    let mut models_panel = panel(p).child(section_title(
        "本地模型",
        s.models.as_ref().map(|m| m.root.clone()),
        p,
    ));
    let models = s
        .models
        .as_ref()
        .map(|m| m.items.clone())
        .unwrap_or_default();
    if models.is_empty() {
        models_panel = models_panel.child(muted("清单为空或尚未加载。", p));
    }
    models_panel = models_panel.child(muted(
        "按功能分组；点「下载」由本机服务真实下载、续传并校验。",
        p,
    ));
    let group_defs = [
        ("video", "视频生成"),
        ("image", "图像生成"),
        ("repair", "素材修复"),
        ("segment", "抠图与分割"),
        ("asr", "语音识别"),
        ("vlm", "本地视觉理解"),
        ("svg", "位图转矢量"),
        ("other", "其他模型"),
    ];
    for (group_id, group_label) in group_defs {
        let items: Vec<&ModelItem> = models
            .iter()
            .filter(|item| {
                let id = if item.group_id.is_empty() {
                    "other"
                } else {
                    item.group_id.as_str()
                };
                id == group_id
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        let label = items
            .first()
            .map(|item| item.group_label.as_str())
            .filter(|value| !value.is_empty())
            .unwrap_or(group_label);
        let mut group = col()
            .key(format!("model-group-{group_id}"))
            .w_full()
            .gap(6.0)
            .child(section_title(label, Some(format!("{} 项", items.len())), p));
        for item in items {
            let state_label = if item.downloading {
                "下载中"
            } else if item.error.is_some() {
                "下载失败"
            } else if item.installed && item.verified {
                "已安装 · 校验通过"
            } else if item.installed {
                "已安装 · 未校验"
            } else if item.state == "partial" {
                "可续传"
            } else if item.state == "broken" {
                "文件异常"
            } else {
                "未安装"
            };
            let state_color_value = if item.downloading {
                p.accent
            } else if item.error.is_some() || item.state == "broken" {
                p.danger
            } else if item.installed && item.verified {
                p.ok
            } else {
                p.muted
            };
            let button_label = if item.downloading {
                "下载中…"
            } else if item.installed && item.verified {
                "已安装"
            } else if item.installed {
                "校验并完成"
            } else if item.state == "partial" || item.error.is_some() {
                "继续下载"
            } else {
                "下载"
            };
            let install_id = item.id.clone();
            let mut card = inset_card(p)
                .key(format!("model-item-{}", item.id))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(if item.title.is_empty() {
                                item.id.clone()
                            } else {
                                item.title.clone()
                            })
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                        )
                        .child(badge(state_label, state_color_value, p)),
                )
                .child(muted(
                    format!("{} · {}", item.target, fmt_bytes(item.size_bytes)),
                    p,
                ));
            if item.downloading || item.state == "partial" {
                card = card.child(muted(
                    format!(
                        "已写入 {} / {}",
                        fmt_bytes(item.installed_bytes),
                        fmt_bytes(item.size_bytes)
                    ),
                    p,
                ));
            }
            if let Some(error) = &item.error {
                card = card.child(
                    copy_text(error.clone())
                        .font(theme::LABEL)
                        .color(p.danger)
                        .wrap(),
                );
            }
            card = card.child(
                row().w_full().justify_end().center_y().child(
                    button(format!("model-download-{}", item.id), button_label, p, true)
                        .disabled(
                            item.downloading
                                || (item.installed && item.verified)
                                || s.action_pending,
                        )
                        .on_press(move |s: &mut State| {
                            s.request_action(Action::InstallModel {
                                id: install_id.clone(),
                            });
                        }),
                ),
            );
            group = group.child(card);
        }
        models_panel = models_panel.child(group);
    }
    col_box = col_box.child(models_panel);
    col_box
}

fn config_providers(s: &State, p: &Palette) -> El {
    let mut col_box = col().w_full().gap(8.0);
    let providers = s
        .providers
        .as_ref()
        .map(|x| x.providers.clone())
        .unwrap_or_default();
    let enabled = providers.iter().filter(|x| x.enabled).count();
    let mut provider_panel = panel(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .gap(8.0)
            .child(title("供应商", p))
            .child(row().gap(6.0).child(badge(
                format!("{enabled} / {} 已启用", providers.len()),
                p.accent,
                p,
            ))),
    );
    provider_panel = provider_panel.child(muted(
        "模型列表自动读取并缓存，自动识别参数类型与调用方式；密钥只从系统环境变量读取。",
        p,
    ));
    if providers.is_empty() {
        provider_panel = provider_panel.child(muted("还没有供应商状态。", p));
    }
    col_box = col_box.child(provider_panel);
    col_box.child(provider_catalog_panel(s, p))
}

fn provider_catalog_panel(s: &State, p: &Palette) -> El {
    let mut out = panel(p)
        .child(section_title(
            "云端模型供应商",
            Some("阿里百炼 / 火山引擎方舟 / MiniMax / DeepSeek".into()),
            p,
        ))
        .child(muted(
            "进入页面自动读取并缓存模型列表，自动识别参数类型与调用方式；密钥只从系统环境变量读取。",
            p,
        ));
    let providers = s
        .provider_catalog
        .as_ref()
        .map(|catalog| catalog.providers.clone())
        .unwrap_or_default();
    if providers.is_empty() {
        out = out.child(muted("供应商目录尚未加载。", p));
    }
    for provider in providers {
        let mut card = inset_card(p);
        let key_badge = if provider.key_present {
            badge(
                format!(
                    "{} 已设置{}",
                    provider.key_env,
                    provider
                        .key_hint
                        .as_ref()
                        .map(|hint| format!("（{hint}）"))
                        .unwrap_or_default()
                ),
                p.ok,
                p,
            )
        } else {
            badge(format!("{} 未设置", provider.key_env), p.warn, p)
        };
        let mut tags = row()
            .gap(5.0)
            .flex_wrap()
            .center_y()
            .child(key_badge)
            .child(badge(format!("模型 {}", provider.models.len()), p.muted, p));
        if provider.models_from_cache {
            tags = tags.child(badge("本地缓存", p.ok, p));
        }
        if !provider.configured_roles.is_empty() {
            tags = tags.child(badge(
                format!("已用于 {}", provider.configured_roles.join("/")),
                p.accent_alt,
                p,
            ));
        }
        card = card
            .child(
                row().center_y().gap(8.0).child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(text(provider.name.clone()).font(theme::TITLE).color(p.text))
                        .child(muted(provider.id.clone(), p)),
                ),
            )
            .child(body(provider.summary.clone(), p).wrap())
            .child(tags)
            .child(mono(provider.base_url.clone(), p).truncate())
            .child(muted(format!("官方文档 {}", provider.docs_url), p).truncate());

        if let Some(error) = &provider.models_error {
            card = card.child(
                el().w_full()
                    .px(8.0)
                    .py(6.0)
                    .radius(6.0)
                    .fill(p.warn.alpha(0.1))
                    .border(1.0, p.warn.alpha(0.45))
                    .child(
                        copy_text(error.clone())
                            .font(theme::LABEL)
                            .color(p.warn)
                            .wrap(),
                    ),
            );
        }
        let remote = provider
            .models
            .iter()
            .filter(|model| model.source == "remote")
            .count();
        let preset = provider.models.len() - remote;
        let summary = format!(
            "共 {} 个模型 · 在线 {} · 内置 {}{}",
            provider.models.len(),
            remote,
            preset,
            provider
                .models_fetched_at
                .map(|ts| format!(" · 更新于 {}", fmt_time(ts)))
                .unwrap_or_default()
        );
        if provider.models.is_empty() {
            card = card
                .child(muted(summary, p))
                .child(muted("没有可用模型。", p));
        } else {
            let is_open = s.provider_models_open.contains(&provider.id);
            let provider_id = provider.id.clone();
            let toggle_label = format!(
                "{}模型列表：共 {} 个模型",
                if is_open { "收起" } else { "展开" },
                provider.models.len()
            );
            card = card.child(
                el().key(format!("provider-models-toggle-{}", provider.id))
                    .role("button")
                    .label(toggle_label.clone())
                    .help(toggle_label)
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .justify_between()
                    .radius(6.0)
                    .fill(p.panel)
                    .border(1.0, p.border)
                    .hover_fill(p.hover)
                    .press_fill(p.press)
                    .on_press(move |s: &mut State| {
                        if !s.provider_models_open.remove(&provider_id) {
                            s.provider_models_open.insert(provider_id.clone());
                        }
                    })
                    .child(
                        row()
                            .center_y()
                            .gap(5.0)
                            .child(
                                text(if is_open { "▾" } else { "▸" })
                                    .font(theme::LABEL)
                                    .color(p.accent),
                            )
                            .child(text("模型列表").font(theme::LABEL).color(p.text)),
                    )
                    .child(muted(summary, p)),
            );
            if is_open {
                for model in &provider.models {
                    let mut row_el = row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .center_y()
                        .child(
                            text(model.id.clone())
                                .font(theme::MONO)
                                .color(p.text)
                                .grow(1.0)
                                .min_w(120.0),
                        )
                        .child(badge(model.model_type.clone(), p.accent, p))
                        .child(badge(model.call_method.clone(), p.accent_alt, p))
                        .child(if model.source == "remote" {
                            badge("在线", p.ok, p)
                        } else {
                            badge("内置（非在线）", p.warn, p)
                        })
                        .child(muted(format!("{}%", model.confidence), p));
                    if model.needs_review {
                        row_el = row_el.child(badge("需确认", p.warn, p));
                    }
                    if !model.capabilities.is_empty() {
                        row_el = row_el.child(muted(model.capabilities.join("/"), p));
                    }
                    card = card.child(
                        inset_card(p)
                            .child(row_el)
                            .child(muted(model.reason.clone(), p).wrap()),
                    );
                }
            }
        }
        out = out.child(card);
    }
    out
}

fn config_diagnostics(s: &State, p: &Palette) -> El {
    let Some(diag) = &s.diagnostics else {
        return panel(p)
            .key("config-diagnostics")
            .selection_group(true)
            .freeze_while_selected(true)
            .child(title("诊断", p))
            .child(muted("诊断信息尚未加载。", p));
    };
    let mut out = col()
        .key("config-diagnostics")
        .selection_group(true)
        .freeze_while_selected(true)
        .w_full()
        .gap(8.0);
    out = out.child(
        panel(p)
            .child(section_title(
                "诊断",
                Some(format!("version {}", diag.version)),
                p,
            ))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(badge(
                        format!("schema {}", diag.schema_version),
                        p.accent,
                        p,
                    ))
                    .child(badge(format!("platform {}", diag.platform), p.panel2, p))
                    .child(if diag.token_configured {
                        badge("token 已配置", p.ok, p)
                    } else {
                        badge("token 未配置", p.muted, p)
                    })
                    .child(if diag.tls_enabled {
                        badge("HTTPS 已启用", p.ok, p)
                    } else {
                        badge("HTTPS 关闭", p.muted, p)
                    })
                    .child(if diag.update_configured {
                        badge("更新已配置", p.ok, p)
                    } else {
                        badge("更新未配置", p.muted, p)
                    })
                    .child(if diag.log_upload_configured {
                        badge("日志上传已配置", p.ok, p)
                    } else {
                        badge("日志上传未配置", p.muted, p)
                    }),
            )
            .child(inset_card(p).child(copy_muted(format!("home {}", diag.home), p).truncate()))
            .child(inset_card(p).child(copy_muted(format!("db {}", diag.db_path), p).truncate()))
            .child(inset_card(p).child(copy_muted(format!("log {}", diag.log_path), p).truncate())),
    );
    let mut upload = panel(p).key("log-upload-panel").child(section_title(
        "日志上传设置",
        s.log_upload_settings
            .as_ref()
            .map(|settings| log_upload_source_label(&settings.source).to_string()),
        p,
    ));
    if let Some(settings) = &s.log_upload_settings {
        upload = upload
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .child(if settings.configured {
                        badge("已配置", p.ok, p)
                    } else {
                        badge("未配置", p.muted, p)
                    })
                    .child(if settings.token_set {
                        badge(format!("Token {}", settings.token_hint), p.accent_alt, p)
                    } else {
                        badge("Token 未设置", p.muted, p)
                    }),
            )
            .child(muted(
                "日志上传只用于排障：上传本机 sdwd.log 尾部 + 诊断快照；Token 只保存并打码显示。",
                p,
            ));
        if settings.editable {
            upload = upload
                .child(
                    col()
                        .w_full()
                        .gap(3.0)
                        .child(label("上传地址（http/https）", p))
                        .child(
                            text_field(
                                &s.log_upload_url,
                                "log-upload-url",
                                "https://logs.example.com/upload",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.log_upload_url)
                            .w_full(),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .gap(3.0)
                        .child(label("Token（留空保持已保存的 Token）", p))
                        .child(
                            text_field(
                                &s.log_upload_token,
                                "log-upload-token",
                                if settings.token_set {
                                    "已保存 Token；粘贴新 Token 才会替换"
                                } else {
                                    "粘贴日志上传 Token"
                                },
                                p,
                            )
                            .secure()
                            .on_edit(|s: &mut State| &mut s.log_upload_token)
                            .w_full(),
                        ),
                );
            let mut setting_actions = row().w_full().gap(6.0).center_y().flex_wrap().child(
                purple_button("log-upload-save", "保存日志上传设置", p)
                    .disabled(s.action_pending || s.log_upload_url.text.trim().is_empty())
                    .on_press(|s: &mut State| {
                        let url = s.log_upload_url.text.trim().to_owned();
                        let token = s.log_upload_token.text.trim().to_owned();
                        s.request_action(Action::SaveLogUploadSettings { url, token });
                    }),
            );
            if settings.source == "file" {
                setting_actions = setting_actions.child(
                    button("log-upload-clear", "清除本机设置", p, false)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| {
                            s.request_action(Action::ClearLogUploadSettings);
                        }),
                );
            }
            upload = upload.child(setting_actions);
        } else {
            upload = upload.child(muted(
                "当前配置由环境变量或安装包提供，界面只读；修改 .env 后重启服务或重新打包。",
                p,
            ));
        }
        if settings.configured {
            upload = upload.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .flex_wrap()
                    .child(
                        text_field(
                            &s.log_upload_note,
                            "log-upload-note",
                            "备注，例如：更新检查失败 / 时间轴打不开",
                            p,
                        )
                        .on_edit(|s: &mut State| &mut s.log_upload_note)
                        .grow(1.0)
                        .min_w(220.0),
                    )
                    .child(
                        button(
                            "log-upload-submit",
                            if s.action_pending {
                                "上传中…"
                            } else {
                                "上传日志"
                            },
                            p,
                            true,
                        )
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| {
                            let note = s.log_upload_note.text.trim().to_owned();
                            s.request_action(Action::UploadLogs { note });
                        }),
                    ),
            );
        } else {
            upload = upload.child(muted(
                if settings.source == "env" {
                    "环境变量已显式关闭日志上传；移除空值或重新配置后即可上传。"
                } else if !settings.url.is_empty() {
                    "已检测到上传地址（可能来自环境变量），请补充 Token 并保存后即可上传。"
                } else {
                    "填写并保存上传地址与 Token 后即可上传本机日志。"
                },
                p,
            ));
        }
    } else {
        upload = upload.child(muted("日志上传设置尚未加载。", p));
    }
    if let Some(msg) = &s.log_upload_message {
        upload = upload.child(
            inset_card(p)
                .key("log-upload-message")
                .child(copy_text(msg.clone()).font(theme::LABEL).color(p.ok).wrap()),
        );
    }
    out = out.child(upload);
    let mut checks = panel(p).child(section_title(
        "健康检查",
        Some(format!("{} 项", diag.checks.len())),
        p,
    ));
    for check in &diag.checks {
        checks = checks.child(
            row()
                .w_full()
                .px(9.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(p.card2)
                .border(1.0, p.border)
                .child(badge(
                    if check.ok { "OK" } else { "FAIL" },
                    if check.ok { p.ok } else { p.danger },
                    p,
                ))
                .child(
                    copy_text(check.name.clone())
                        .font(theme::LABEL)
                        .color(p.text),
                )
                .child(el().grow(1.0))
                .child(copy_muted(check.detail.clone(), p).truncate()),
        );
    }
    if diag.checks.is_empty() {
        checks = checks.child(muted("没有检查项。", p));
    }
    out = out.child(checks);
    out.child(diagnostics_logs_card(s, p))
}

fn diagnostics_logs_card(s: &State, p: &Palette) -> El {
    const LEVELS: [(&str, &str); 5] = [
        ("all", "全部"),
        ("error", "错误"),
        ("warn", "警告"),
        ("info", "信息"),
        ("debug", "调试"),
    ];
    let counts = s.diagnostics_logs.as_ref().map(|logs| &logs.counts);
    let selected_level = LEVELS[s.diagnostics_log_level.min(LEVELS.len() - 1)].0;
    let count_for = |value: &str| -> usize {
        let Some(counts) = counts else {
            return 0;
        };
        match value {
            "all" => counts.error + counts.warn + counts.info + counts.debug + counts.other,
            "error" => counts.error,
            "warn" => counts.warn,
            "info" => counts.info,
            "debug" => counts.debug,
            _ => 0,
        }
    };

    let mut toolbar = row().w_full().gap(5.0).flex_wrap().center_y();
    for (idx, (value, label)) in LEVELS.iter().enumerate() {
        let active = s.diagnostics_log_level == idx;
        toolbar = toolbar.child(
            button(
                format!("diagnostics-log-level-{value}"),
                format!("{label} {}", count_for(value)),
                p,
                active,
            )
            .on_press(move |s: &mut State| s.diagnostics_log_level = idx),
        );
    }
    toolbar = toolbar.child(
        button("diagnostics-log-refresh", "刷新日志", p, false)
            .disabled(s.loading)
            .on_press(|s: &mut State| s.start_refresh()),
    );

    let mut card = panel(p)
        .key("diagnostics-logs-card")
        .child(section_title(
            "运行日志",
            Some(match &s.diagnostics_logs {
                Some(logs) => format!(
                    "{} / {}{}",
                    logs.returned,
                    logs.total,
                    if logs.truncated {
                        "（已截断）"
                    } else {
                        ""
                    }
                ),
                None => "未加载".into(),
            }),
            p,
        ))
        .child(toolbar);

    let Some(logs) = &s.diagnostics_logs else {
        return card.child(muted("日志尚未加载。", p));
    };
    card = card.child(copy_muted(format!("路径 {}", logs.path), p).truncate());
    let entries: Vec<_> = logs
        .entries
        .iter()
        .filter(|entry| selected_level == "all" || entry.level == selected_level)
        .collect();
    if entries.is_empty() {
        return card.child(muted("当前级别没有日志。", p));
    }
    let mut list = col().w_full().gap(5.0);
    for (idx, entry) in entries.into_iter().enumerate() {
        let color = match entry.level.as_str() {
            "error" => p.danger,
            "warn" => p.warn,
            "info" => p.accent,
            _ => p.muted,
        };
        let ts = entry.ts.map(fmt_time).unwrap_or_else(|| "—".into());
        list = list.child(
            inset_card(p)
                .key(format!("diagnostics-log-{idx}"))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(badge(entry.level.clone(), color, p))
                        .child(
                            copy_text(entry.event.clone())
                                .font(theme::LABEL)
                                .color(p.text)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(muted(ts, p)),
                )
                .child(
                    copy_text(entry.line.clone())
                        .font(theme::MONO)
                        .color(p.muted)
                        .wrap(),
                ),
        );
    }
    card.child(list)
}

fn log_upload_source_label(source: &str) -> &'static str {
    match source {
        "env" => "环境变量 / 安装包 .env（只读）",
        "package" => "安装包 config/log_upload.json（只读）",
        "file" => "本机设置",
        _ => "未配置",
    }
}

fn config_agent(s: &State, p: &Palette) -> El {
    let mut out = col().w_full().gap(8.0);
    let summary = match s.agent_approval_mode.as_str() {
        "all" => "全部工具".to_string(),
        "tools" => format!("{} 个工具", s.agent_approval_picked.len()),
        _ => "不拦截".to_string(),
    };
    let mut header = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(title("Agent 审批", p))
                .child(badge(
                    summary,
                    if s.agent_approval_mode == "none" {
                        p.muted
                    } else {
                        p.accent_alt
                    },
                    p,
                )),
        )
        .child(muted(
            "默认不拦截；开启后 Agent 调用对应工具前会挂起，等你在界面确认。",
            p,
        ));
    let choices = [
        (
            "none",
            "不拦截",
            "Agent 直接执行工具；适合只读、低风险操作。",
        ),
        (
            "all",
            "全部工具",
            "每次工具调用都先确认；最安全，但操作会慢一些。",
        ),
        (
            "tools",
            "指定工具",
            "只拦截下面勾选的工具，其它工具照常执行。",
        ),
    ];
    let mut cards = row().w_full().gap(8.0).flex_wrap();
    for (mode, name, desc) in choices {
        let active = s.agent_approval_mode == mode;
        let card = col()
            .key(format!("agent-approval-{mode}"))
            .role("button")
            .label(name)
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .min_w(180.0)
            .padding(10.0)
            .gap(4.0)
            .radius(9.0)
            .fill(if active { c(0x17, 0x16, 0x2a) } else { p.card2 })
            .border(1.0, if active { p.accent_alt } else { p.border })
            .shadow(1.0, 6.0, if active { p.shadow_alt } else { p.shadow })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.agent_approval_mode = mode.into();
                s.agent_approval_dirty = true;
            })
            .child(text(name).font(theme::TITLE).color(p.text))
            .child(muted(desc, p).wrap());
        cards = cards.child(card);
    }
    header = header.child(cards);
    out = out.child(header);
    if s.agent_approval_mode == "tools" {
        let needle = s.agent_approval_filter.text.trim().to_lowercase();
        let mut tools_panel = panel(p).child(section_title(
            "要审批的工具",
            Some(format!("{} 个", s.agent_approval_picked.len())),
            p,
        ));
        tools_panel = tools_panel.child(
            text_field(
                &s.agent_approval_filter,
                "agent-tool-filter",
                "筛选工具名 / 说明",
                p,
            )
            .on_edit(|s: &mut State| &mut s.agent_approval_filter),
        );
        let tools: Vec<&AgentTool> = s
            .agent_tools
            .iter()
            .filter(|t| {
                needle.is_empty()
                    || t.name.to_lowercase().contains(&needle)
                    || t.description.to_lowercase().contains(&needle)
            })
            .collect();
        if tools.is_empty() {
            tools_panel = tools_panel.child(muted("没有匹配的工具。", p));
        }
        for tool in tools {
            let name = tool.name.clone();
            let picked = s.agent_approval_picked.contains(&name);
            let row_btn = el()
                .key(format!("agent-tool-{}", tool.name))
                .role("checkbox")
                .label(format!("审批工具 {}", tool.name))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w_full()
                .px(9.0)
                .py(7.0)
                .gap(8.0)
                .center_y()
                .radius(7.0)
                .fill(if picked { c(0x17, 0x16, 0x2a) } else { p.card2 })
                .border(1.0, if picked { p.accent_alt } else { p.border })
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    if let Some(pos) = s.agent_approval_picked.iter().position(|x| x == &name) {
                        s.agent_approval_picked.remove(pos);
                    } else {
                        s.agent_approval_picked.push(name.clone());
                    }
                    s.agent_approval_dirty = true;
                })
                .child(
                    text(if picked { "✓" } else { "○" })
                        .font(theme::LABEL)
                        .color(if picked { p.accent_alt_strong } else { p.muted }),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text(tool.name.clone()).font(theme::LABEL).color(p.text))
                        .child(muted(tool.description.clone(), p).truncate()),
                );
            tools_panel = tools_panel.child(row_btn);
        }
        out = out.child(tools_panel);
    }
    out.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                button(
                    "agent-approval-save",
                    if s.action_pending {
                        "保存中…"
                    } else {
                        "保存审批范围"
                    },
                    p,
                    true,
                )
                .disabled(s.action_pending)
                .on_press(|s: &mut State| {
                    s.agent_approval_dirty = false;
                    s.request_action(Action::SaveAgentApproval {
                        mode: s.agent_approval_mode.clone(),
                        picked: s.agent_approval_picked.clone(),
                    });
                }),
            )
            .child(muted(
                if s.agent_approval_dirty {
                    "有未保存的修改"
                } else {
                    "保存后 Agent 工具调用会按此范围挂起确认"
                },
                p,
            )),
    )
}

struct ResourcePickerEntry {
    id: String,
    name: String,
    description: String,
    meta: String,
    preview_key: Option<String>,
}

fn resource_picker_dialog(s: &State, p: &Palette) -> El {
    let Some(target) = s.resource_picker else {
        return el();
    };
    let dialog_title = match target {
        ResourcePickerTarget::CreativeStyle | ResourcePickerTarget::PromptStyle => {
            "选择风格卡".to_string()
        }
        ResourcePickerTarget::CreativeCharacters | ResourcePickerTarget::PromptCharacters => {
            "选择角色卡".to_string()
        }
        ResourcePickerTarget::CharacterThumbnail => "选择角色缩略图".to_string(),
        ResourcePickerTarget::CharacterTurnaround(slot) => format!(
            "选择{}三视图",
            ["正面", "侧面", "背面"]
                .get(slot)
                .copied()
                .unwrap_or("角色")
        ),
        ResourcePickerTarget::StyleThumbnail => "选择风格卡缩略图".to_string(),
    };
    let mut entries = Vec::new();
    match target {
        ResourcePickerTarget::CreativeStyle | ResourcePickerTarget::PromptStyle => {
            for style in &s.styles {
                let Some(id) = style.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let family = style.get("family").and_then(Value::as_str).unwrap_or("");
                let scope = style.get("scope").and_then(Value::as_str).unwrap_or("");
                entries.push(ResourcePickerEntry {
                    id: id.to_string(),
                    name: style
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("风格卡")
                        .to_string(),
                    description: style
                        .get("summary")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    meta: [family, scope]
                        .into_iter()
                        .filter(|value| !value.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    preview_key: style_preview_key(style),
                });
            }
        }
        ResourcePickerTarget::CreativeCharacters | ResourcePickerTarget::PromptCharacters => {
            for card in &s.characters {
                entries.push(ResourcePickerEntry {
                    id: card.id.clone(),
                    name: card.name.clone(),
                    description: card.appearance.clone(),
                    meta: format!(
                        "三视图 {} / 3 · 参考 {} 张",
                        card.turnaround_asset_ids
                            .iter()
                            .filter(|id| !id.is_empty())
                            .count(),
                        card.ref_asset_ids.len()
                    ),
                    preview_key: character_preview_key(card),
                });
            }
        }
        ResourcePickerTarget::CharacterThumbnail
        | ResourcePickerTarget::CharacterTurnaround(_)
        | ResourcePickerTarget::StyleThumbnail => {
            for asset in s.assets.iter().filter(|asset| asset.kind == "image") {
                entries.push(ResourcePickerEntry {
                    id: asset.id.clone(),
                    name: asset.file_name().to_string(),
                    description: asset.rel_path.clone(),
                    meta: fmt_bytes(asset.size_bytes),
                    preview_key: Some(asset.id.clone()),
                });
            }
        }
    }
    let query = s.resource_picker_query.text.trim().to_lowercase();
    if !query.is_empty() {
        entries.retain(|entry| {
            format!("{} {} {}", entry.name, entry.description, entry.meta)
                .to_lowercase()
                .contains(&query)
        });
    }
    let selected_count = s.resource_picker_selected.len();
    let mut grid = row().w_full().gap(8.0).items_start().flex_wrap();
    for entry in &entries {
        let active = s.resource_picker_selected.contains(&entry.id);
        let pixels = entry
            .preview_key
            .as_deref()
            .and_then(|key| s.thumbnail(key));
        let mut copy = col().grow(1.0).min_w(0.0).gap(3.0).child(
            text(entry.name.clone())
                .font(theme::LABEL)
                .color(p.text)
                .truncate(),
        );
        if !entry.description.is_empty() {
            copy = copy.child(
                muted(entry.description.clone(), p)
                    .font(theme::small())
                    .wrap(),
            );
        }
        if !entry.meta.is_empty() {
            copy = copy.child(muted(entry.meta.clone(), p).truncate());
        }
        let pick_id = entry.id.clone();
        let card = row()
            .key(format!("resource-picker-item-{}", entry.id))
            .role("button")
            .label(entry.name.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w(270.0)
            .padding(8.0)
            .gap(8.0)
            .items_start()
            .radius(8.0)
            .fill(if active {
                p.accent.alpha(0.16)
            } else {
                p.card2
            })
            .border(1.0, if active { p.accent } else { p.border })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.toggle_resource_picker_choice(pick_id.clone());
            })
            .child(preview_thumb(
                pixels,
                format!("resource-picker-thumb-{}", entry.id),
                "无缩略图",
                68.0,
                52.0,
                p,
            ))
            .child(copy)
            .child(
                text(if active { "✓" } else { "" })
                    .font(theme::LABEL)
                    .color(p.accent_alt_strong),
            );
        grid = grid.child(card);
    }
    if entries.is_empty() {
        grid = grid.child(muted(
            if query.is_empty() {
                "当前工程没有可选择的条目。"
            } else {
                "没有匹配搜索内容的条目。"
            },
            p,
        ));
    }

    let body = scroll_col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            text_field(
                &s.resource_picker_query,
                "resource-picker-search",
                "搜索名称或说明",
                p,
            )
            .w_full()
            .on_edit(|s: &mut State| &mut s.resource_picker_query),
        )
        .child(grid);
    let box_col = col()
        .key("resource-picker-box")
        .w(900.0)
        .h(620.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.7))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(dialog_title, p))
                .child(muted(
                    if target.is_multiple() {
                        format!("可多选 · 已选 {selected_count}")
                    } else if selected_count > 0 {
                        "已选 1 项".into()
                    } else {
                        "未选择".into()
                    },
                    p,
                ))
                .child(el().grow(1.0))
                .child(
                    button("resource-picker-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.close_resource_picker()),
                ),
        )
        .child(body)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    button("resource-picker-clear", "清空选择", p, false)
                        .on_press(|s: &mut State| s.clear_resource_picker()),
                )
                .child(el().grow(1.0))
                .child(
                    button("resource-picker-cancel", "取消", p, false)
                        .on_press(|s: &mut State| s.close_resource_picker()),
                )
                .child(
                    purple_button("resource-picker-confirm", "确定选择", p)
                        .on_press(|s: &mut State| s.confirm_resource_picker()),
                ),
        );
    dialog_shell(box_col)
}

const LAYOUT_PREVIEW_SCALE: f32 = 0.55;

#[derive(Clone, Copy)]
enum LayoutDragHandle {
    Sidebar,
    Agent,
    Topbar,
    Statusbar,
    MainWidth,
    Padding,
    Gap,
}

fn layout_drag(s: &mut State, d: &mut rune::Drag, handle: LayoutDragHandle) {
    match d.phase {
        Phase::Down => {
            s.layout_drag_base = Some(s.layout.clone());
        }
        Phase::Move => {
            let Some(base) = s.layout_drag_base.clone() else {
                return;
            };
            let mut next = base.clone();
            let dx = d.dx / LAYOUT_PREVIEW_SCALE;
            let dy = d.dy / LAYOUT_PREVIEW_SCALE;
            match handle {
                LayoutDragHandle::Sidebar => next.sidebar_width = base.sidebar_width + dx,
                LayoutDragHandle::Agent => {
                    next.agent_width = base.agent_width
                        + if base.agent_position == "left" {
                            dx
                        } else {
                            -dx
                        };
                }
                LayoutDragHandle::Topbar => next.topbar_height = base.topbar_height + dy,
                LayoutDragHandle::Statusbar => next.statusbar_height = base.statusbar_height - dy,
                LayoutDragHandle::MainWidth => {
                    next.main_width_pct = (base.main_width_pct as i32 + (d.dx / 4.0).round() as i32)
                        .clamp(60, 100) as u32;
                }
                LayoutDragHandle::Padding => {
                    next.main_padding = base.main_padding + (dx + dy) * 0.5;
                }
                LayoutDragHandle::Gap => next.main_gap = base.main_gap + dy,
            }
            next.clamp();
            s.layout = next;
            s.layout_dirty = true;
            s.layout_message = Some("布局已实时更新，保存后写入统一配置".into());
        }
        Phase::Up => {
            s.layout_drag_base = None;
        }
    }
}

fn layout_drag_grip(
    p: &Palette,
    key: &'static str,
    label_text: &'static str,
    handle: LayoutDragHandle,
    width: f32,
    height: f32,
    cursor: Cursor,
) -> El {
    let mut grip = el()
        .key(key)
        .role("button")
        .label(label_text)
        .help(label_text)
        .focusable(true)
        .cursor(cursor)
        .w(width)
        .h(height)
        .radius(4.0)
        .fill(p.accent.alpha(0.32))
        .border(1.0, p.accent.alpha(0.8))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, _| layout_drag(s, d, handle));
    if width >= 40.0 {
        grip = grip
            .center()
            .child(text("⋮⋮").font(theme::small()).color(p.accent_alt_strong));
    }
    grip
}

fn layout_preview(s: &State, p: &Palette) -> El {
    let topbar_height = (s.layout.topbar_height * LAYOUT_PREVIEW_SCALE).clamp(24.0, 40.0);
    let statusbar_height = (s.layout.statusbar_height * LAYOUT_PREVIEW_SCALE).clamp(15.0, 22.0);
    let sidebar_width = (s.layout.sidebar_width * LAYOUT_PREVIEW_SCALE).clamp(100.0, 198.0);
    let agent_width = (s.layout.agent_width * LAYOUT_PREVIEW_SCALE).clamp(143.0, 286.0);
    let main_padding = (s.layout.main_padding * LAYOUT_PREVIEW_SCALE).clamp(3.0, 15.0);
    let main_gap = (s.layout.main_gap * LAYOUT_PREVIEW_SCALE).clamp(4.0, 13.0);

    let topbar = row()
        .key("layout-preview-topbar")
        .w_full()
        .h(topbar_height)
        .px(10.0)
        .center_y()
        .justify_between()
        .fill(c(0x20, 0x25, 0x34))
        .border(1.0, p.border)
        .cursor(Cursor::ResizeNs)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| layout_drag(s, d, LayoutDragHandle::Topbar))
        .child(text("顶栏").font(theme::LABEL).color(p.text))
        .child(muted("上下拖动", p));

    let sidebar = col()
        .key("layout-preview-sidebar")
        .w(sidebar_width)
        .h_full()
        .padding(8.0)
        .gap(4.0)
        .fill(c(0x18, 0x1d, 0x29))
        .border(1.0, p.border)
        .cursor(Cursor::ResizeEw)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| {
            layout_drag(s, d, LayoutDragHandle::Sidebar)
        })
        .child(text("左侧栏").font(theme::LABEL).color(p.text))
        .child(muted("左右拖动", p))
        .child(
            el().w_full()
                .grow(1.0)
                .min_h(20.0)
                .radius(5.0)
                .fill(p.card2),
        );

    let main_content = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(main_padding)
        .gap(main_gap)
        .fill(c(0x14, 0x19, 0x23))
        .border(1.0, p.border)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(layout_drag_grip(
                    p,
                    "layout-drag-padding",
                    "拖动调整主工作区内边距",
                    LayoutDragHandle::Padding,
                    16.0,
                    16.0,
                    Cursor::ResizeNwse,
                ))
                .child(text("主工作区").font(theme::LABEL).color(p.text))
                .child(el().grow(1.0))
                .child(muted("拖动边角调内边距", p)),
        )
        .child(
            el().w_full()
                .grow(1.0)
                .min_h(20.0)
                .radius(6.0)
                .fill(p.card)
                .center()
                .child(text("内容区域 A").font(theme::small()).color(p.muted)),
        )
        .child(
            row()
                .w_full()
                .h(main_gap.max(8.0))
                .center_y()
                .justify_center()
                .cursor(Cursor::ResizeNs)
                .on_drag(|s: &mut State, d: &mut rune::Drag, _| {
                    layout_drag(s, d, LayoutDragHandle::Gap)
                })
                .child(el().w_full().h(4.0).radius(2.0).fill(p.accent.alpha(0.28))),
        )
        .child(
            el().w_full()
                .grow(1.0)
                .min_h(20.0)
                .radius(6.0)
                .fill(p.card)
                .center()
                .child(text("内容区域 B").font(theme::small()).color(p.muted)),
        );

    let main_fraction = (s.layout.main_width_pct as f32 / 100.0).clamp(0.6, 1.0);
    let main_host = match s.layout.main_align.as_str() {
        "center" => row().justify_center(),
        "end" => row().justify_end(),
        _ => row().justify_start(),
    }
    .key("layout-preview-main-host")
    .grow(1.0)
    .min_w(0.0)
    .h_full()
    .min_h(0.0)
    .gap(0.0)
    .child(
        row()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .max_w_frac(main_fraction)
            .child(main_content)
            .child(layout_drag_grip(
                p,
                "layout-drag-main-width",
                "左右拖动调整主工作区宽度",
                LayoutDragHandle::MainWidth,
                9.0,
                170.0,
                Cursor::ResizeEw,
            )),
    );

    let agent = col()
        .key("layout-preview-agent")
        .w(agent_width)
        .h_full()
        .padding(8.0)
        .gap(4.0)
        .fill(c(0x20, 0x1b, 0x2a))
        .border(1.0, p.accent_alt.alpha(0.55))
        .cursor(Cursor::ResizeEw)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| layout_drag(s, d, LayoutDragHandle::Agent))
        .child(text("Agent").font(theme::LABEL).color(p.text))
        .child(muted("左右拖动调宽", p))
        .child(
            el().w_full()
                .grow(1.0)
                .min_h(20.0)
                .radius(5.0)
                .fill(p.card2),
        );

    let mut body = row()
        .key("layout-preview-body")
        .w_full()
        .h(190.0)
        .gap(0.0)
        .min_h(0.0);
    if s.layout.agent_position == "left" {
        body = body.child(agent).child(sidebar).child(main_host);
    } else {
        body = body.child(sidebar).child(main_host).child(agent);
    }
    let statusbar = row()
        .key("layout-preview-statusbar")
        .w_full()
        .h(statusbar_height)
        .px(10.0)
        .center_y()
        .justify_between()
        .fill(c(0x18, 0x1c, 0x24))
        .border(1.0, p.border)
        .cursor(Cursor::ResizeNs)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| {
            layout_drag(s, d, LayoutDragHandle::Statusbar)
        })
        .child(text("状态栏").font(theme::small()).color(p.text))
        .child(muted("上下拖动", p));
    col()
        .key("layout-preview-window")
        .w_full()
        .gap(0.0)
        .radius(10.0)
        .fill(c(0x0b, 0x0e, 0x12))
        .border(1.0, p.border)
        .clip_rounded(10.0)
        .child(topbar)
        .child(body)
        .child(statusbar)
}

fn config_layout(s: &State, p: &Palette) -> El {
    let mut out = col().w_full().gap(8.0);
    let mut header = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(title("布局", p))
                .child(badge(
                    if s.layout_dirty {
                        "有未保存修改"
                    } else {
                        "已保存"
                    },
                    if s.layout_dirty { p.warn } else { p.ok },
                    p,
                )),
        )
        .child(muted(
            "直接拖动下方实时窗口的栏位、边缘和间距；主界面会同步变化，保存后写入统一桌面配置。",
            p,
        ));
    header = header.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                purple_button(
                    "layout-save",
                    if s.action_pending {
                        "保存中…"
                    } else {
                        "保存布局"
                    },
                    p,
                )
                .disabled(s.action_pending || !s.layout_dirty)
                .on_press(|s: &mut State| s.save_layout()),
            )
            .child(
                button("layout-reset", "恢复默认", p, false)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| s.reset_layout()),
            )
            .child(muted(
                s.layout_message
                    .clone()
                    .unwrap_or_else(|| "拖动即预览，不需要输入数值".into()),
                p,
            )),
    );
    out = out.child(header);

    out = out.child(
        panel(p)
            .child(section_title("实时布局窗口", Some("鼠标拖动".into()), p))
            .child(layout_preview(s, p)),
    );

    let positions = panel(p).child(section_title("组件位置", Some("左右 / 对齐".into()), p));
    let mut agent_positions = row().w_full().gap(8.0).center_y();
    agent_positions = agent_positions.child(
        text("Agent 栏位置")
            .font(theme::LABEL)
            .color(p.text)
            .grow(1.0)
            .min_w(120.0),
    );
    for (value, label) in [("left", "左侧"), ("right", "右侧")] {
        let active = s.layout.agent_position == value;
        agent_positions = agent_positions.child(
            button(format!("layout-agent-position-{value}"), label, p, active).on_press(
                move |s: &mut State| {
                    s.adjust_layout(|layout| layout.agent_position = value.into());
                },
            ),
        );
    }
    let mut main_align = row().w_full().gap(8.0).center_y();
    main_align = main_align.child(
        text("主工作区位置")
            .font(theme::LABEL)
            .color(p.text)
            .grow(1.0)
            .min_w(120.0),
    );
    for (value, label) in [("start", "靠左"), ("center", "居中"), ("end", "靠右")] {
        let active = s.layout.main_align == value;
        main_align = main_align.child(
            button(format!("layout-main-align-{value}"), label, p, active).on_press(
                move |s: &mut State| {
                    s.adjust_layout(|layout| layout.main_align = value.into());
                },
            ),
        );
    }
    out.child(positions.child(agent_positions).child(main_align))
}

fn config_desktop(s: &State, p: &Palette) -> El {
    let behavior = s
        .desktop_config
        .as_ref()
        .and_then(|v| v.get("close_behavior"))
        .and_then(|v| v.as_str())
        .unwrap_or("tray");
    let mut out = col().w_full().gap(8.0);
    let mut header = panel(p)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(title("桌面", p))
                .child(badge(
                    if behavior == "tray" {
                        "后台运行"
                    } else {
                        "退出进程"
                    },
                    p.accent_alt,
                    p,
                )),
        )
        .child(muted(
            "控制桌面壳的关闭行为；后台服务与前台界面分开运行。",
            p,
        ));
    let mut cards = row().w_full().gap(8.0).flex_wrap();
    for (mode, name, desc) in [
        (
            "tray",
            "最小化到托盘",
            "窗口收进系统托盘，后台服务、下载和任务继续跑。再点一次桌面图标或托盘「显示」就回到前台。",
        ),
        (
            "exit",
            "退出进程",
            "关闭窗口时同时停止后台服务；下次打开会重新启动服务并连接现有数据。",
        ),
    ] {
        let active = behavior == mode;
        let tray = mode == "tray";
        cards = cards.child(
            col()
                .key(format!("close-behavior-{mode}"))
                .role("button")
                .label(name)
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .grow(1.0)
                .min_w(220.0)
                .padding(10.0)
                .gap(4.0)
                .radius(9.0)
                .fill(if active { c(0x17, 0x16, 0x2a) } else { p.card2 })
                .border(1.0, if active { p.accent_alt } else { p.border })
                .shadow(1.0, 6.0, if active { p.shadow_alt } else { p.shadow })
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    s.save_close_behavior(tray);
                })
                .child(text(name).font(theme::TITLE).color(p.text))
                .child(muted(desc, p).wrap()),
        );
    }
    header = header.child(cards);
    out = out.child(header);
    out = out.child(
        panel(p)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text("后台服务").font(theme::TITLE).color(p.text))
                    .child(if s.health_ok() {
                        badge("在线", p.ok, p)
                    } else {
                        badge("离线", p.danger, p)
                    }),
            )
            .child(muted(
                "前台界面启动时会先探测本地服务；连不上就自动拉起一个 sdwd --service 后台进程。已经有服务时，再次打开应用只会把窗口拉到前台。",
                p,
            ).wrap())
            .child(muted(
                format!(
                    "当前版本 {} · 服务地址 {}",
                    s.health
                        .as_ref()
                        .map(|h| format!("v{}", h.version))
                        .unwrap_or_else(|| "—".into()),
                    s.client.base()
                ),
                p,
            )),
    );
    out
}

fn config_cost(s: &State, p: &Palette) -> El {
    let mut out = col().w_full().gap(8.0);
    let confirmation = s.cost_confirmation_enabled;
    let switch_row = if confirmation {
        row().justify_end()
    } else {
        row().justify_start()
    }
    .w(44.0)
    .h(24.0)
    .px(3.0)
    .center_y()
    .radius(12.0)
    .fill(if confirmation { p.accent_alt } else { p.input })
    .border(1.0, if confirmation { p.accent_alt } else { p.border })
    .child(
        el().w(18.0)
            .h(18.0)
            .radius(9.0)
            .fill(if confirmation { p.text } else { p.muted }),
    );
    out = out.child(
        panel(p)
            .key("cost-confirmation-panel")
            .child(section_title(
                "云端花费确认",
                Some(if confirmation {
                    "已启用".into()
                } else {
                    "已关闭".into()
                }),
                p,
            ))
            .child(
                muted(
                    "开启后，达到阈值的云端调用会先弹出确认；关闭后普通云端调用按预算直接执行。预算上限仍然生效，卡片自动重绘等强制确认操作仍会询问。",
                    p,
                )
                .wrap(),
            )
            .child(
                el()
                    .key("cost-confirmation-toggle")
                    .role("checkbox")
                    .label("启用云端花费确认弹窗")
                    .help("点击切换")
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .disabled(s.action_pending)
                    .w_full()
                    .padding(10.0)
                    .gap(10.0)
                    .center_y()
                    .radius(8.0)
                    .fill(if confirmation {
                        c(0x17, 0x16, 0x2a)
                    } else {
                        p.card2
                    })
                    .border(1.0, if confirmation { p.accent_alt } else { p.border })
                    .hover_fill(p.hover)
                    .on_press(|s: &mut State| {
                        s.save_cost_confirmation(!s.cost_confirmation_enabled);
                    })
                    .child(switch_row)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text("启用确认花费弹窗")
                                    .font(theme::LABEL)
                                    .color(p.text),
                            )
                            .child(
                                muted(
                                    if confirmation {
                                        "当前会在云端调用前要求确认"
                                    } else {
                                        "当前会跳过普通确认，直接按预算执行"
                                    },
                                    p,
                                )
                                .truncate(),
                            ),
                    )
                    .child(badge(
                        if confirmation { "已启用" } else { "已关闭" },
                        if confirmation { p.ok } else { p.muted },
                        p,
                    )),
            ),
    );
    let mut usage_panel = panel(p).child(section_title(
        "用量",
        s.usage.as_ref().map(|_u| format!("近 {} 天", 30)),
        p,
    ));
    if let Some(usage) = &s.usage {
        usage_panel = usage_panel.child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(stat_box("调用", format!("{}", usage.calls), p))
                .child(stat_box(
                    "预估花费",
                    format!("{:.2} {}", usage.estimated_total, usage.currency),
                    p,
                ))
                .child(stat_box(
                    "实际花费",
                    format!("{:.2} {}", usage.actual_total, usage.currency),
                    p,
                ))
                .child(stat_box("未结算", format!("{}", usage.unsettled_calls), p))
                .child(stat_box(
                    "Tokens",
                    format!("{} / {}", usage.prompt_tokens, usage.completion_tokens),
                    p,
                ))
                .child(stat_box("媒体秒", format!("{:.1}", usage.media_seconds), p))
                .child(stat_box("字符", format!("{}", usage.characters), p)),
        );
    } else {
        usage_panel = usage_panel.child(muted("用量数据尚未加载。", p));
    }
    out = out.child(usage_panel);
    if let Some(budget) = &s.budget {
        out = out.child(panel(p).child(section_title("预算", None, p)).child(muted(
            format!(
                    "月度上限 {} · 已花费 {} · 剩余 {} · 币种 {}",
                    budget
                        .get("monthly_cap")
                        .and_then(|v| v.as_f64())
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    budget
                        .get("spent")
                        .and_then(|v| v.as_f64())
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    budget
                        .get("remaining")
                        .and_then(|v| v.as_f64())
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    budget
                        .get("currency")
                        .and_then(|v| v.as_str())
                        .unwrap_or("—"),
                ),
            p,
        )));
    }
    out
}

fn stat_box(label_text: &str, value: String, p: &Palette) -> El {
    col()
        .grow(1.0)
        .min_w(120.0)
        .padding(10.0)
        .gap(2.0)
        .radius(8.0)
        .fill(p.card2)
        .border(1.0, p.border)
        .child(text(value).font(theme::heading()).color(p.text))
        .child(muted(label_text, p))
}

fn config_devices(s: &State, p: &Palette) -> El {
    let mut out = col().w_full().gap(8.0);
    let mut pair_panel = panel(p).child(section_title("手机配对", None, p));
    pair_panel = pair_panel.child(muted(
        "生成一次性配对码，手机扫码或输入配对码即可配对。配对码 10 分钟内有效，使用后立即作废。",
        p,
    ));
    pair_panel = pair_panel.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(
                purple_button("pairing-create", "生成配对码", p)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| {
                        s.pairing_message = Some("生成中…".into());
                        s.request_action(Action::CreatePairingCode);
                    }),
            )
            .child(
                button("pairing-refresh", "刷新设备", p, false)
                    .disabled(s.loading)
                    .on_press(|s: &mut State| s.start_refresh()),
            ),
    );
    if let Some(message) = &s.pairing_message {
        pair_panel = pair_panel.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("失败") || message.contains("错误") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    if let Some(err) = &s.action_error {
        pair_panel = pair_panel.child(
            copy_text(err.clone())
                .font(theme::LABEL)
                .color(p.danger)
                .wrap(),
        );
    }
    if let Some(code) = &s.pairing_code {
        let mut details = col().grow(1.0).min_w(220.0).gap(5.0);
        details = details
            .child(text(code.code.clone()).font(theme::heading()).color(p.text))
            .child(muted(format!("有效期至 {}", fmt_time(code.expires_at)), p))
            .child(muted("配对码 10 分钟内有效，使用后立刻作废。", p));
        if !code.qr_payload.is_empty() {
            details = details.child(
                text(code.qr_payload.clone())
                    .font(theme::MONO)
                    .color(p.muted)
                    .wrap(),
            );
        }
        if let Some(public_url) = &code.public_url {
            details = details.child(muted(format!("外网：{public_url}"), p).wrap());
        }
        pair_panel = pair_panel.child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .flex_wrap()
                .child(details)
                .child(qr_code_el(&code.qr_payload, p)),
        );
    }
    out = out.child(pair_panel);

    let mut dev_panel = panel(p).child(section_title(
        "设备配对",
        Some(format!("{} 台", s.devices.len())),
        p,
    ));
    if s.devices.is_empty() {
        dev_panel = dev_panel.child(muted("还没有配对设备。", p));
    }
    for device in &s.devices {
        let id = device
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let name = device
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("未命名设备");
        let platform = device
            .get("platform")
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let prefix = device
            .get("token_prefix")
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let revoked = device.get("revoked_at").and_then(|v| v.as_i64()).is_some();
        let mut row_device = row()
            .w_full()
            .center_y()
            .justify_between()
            .gap(8.0)
            .child(text(name).font(theme::LABEL).color(p.text))
            .child(muted(format!("{platform} · {prefix}"), p))
            .child(badge(
                if revoked { "已撤销" } else { "有效" },
                if revoked { p.danger } else { p.ok },
                p,
            ));
        if !revoked && !id.is_empty() {
            let id_click = id.clone();
            row_device = row_device.child(
                danger_button(format!("device-revoke-{id}"), "撤销", p)
                    .disabled(s.action_pending)
                    .on_press(move |s: &mut State| {
                        s.pairing_message = Some("撤销中…".into());
                        s.request_action(Action::RevokeDevice {
                            id: id_click.clone(),
                        });
                    }),
            );
        }
        dev_panel = dev_panel.child(inset_card(p).child(row_device));
    }
    out = out.child(dev_panel);
    let mut p2p_panel = panel(p).child(section_title("公网 P2P", None, p));
    p2p_panel = p2p_panel.child(muted(
        s.p2p
            .as_ref()
            .and_then(|v| v.get("enabled").and_then(|x| x.as_bool()))
            .map(|enabled| {
                if enabled {
                    "已启用".to_string()
                } else {
                    "未启用".to_string()
                }
            })
            .unwrap_or_else(|| "状态尚未加载".into()),
        p,
    ));
    out.child(p2p_panel)
}

fn qr_code_el(value: &str, p: &Palette) -> El {
    let side = 220.0_f32;
    let Ok(code) = qrcode::QrCode::new(value.as_bytes()) else {
        return el()
            .w(side)
            .h(side)
            .center()
            .child(muted("二维码生成失败", p));
    };
    let width = code.width();
    let colors = code.to_colors();
    let quiet = 2usize;
    let total = (width + quiet * 2) as f32;
    let module = side / total;
    let canvas = canvas_with(move |_size, _| {
        let mut shape = Shape::new();
        shape = shape.fill_crisp(
            [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]],
            Color::srgb_u8(255, 255, 255),
        );
        for (index, color) in colors.iter().enumerate() {
            if *color != qrcode::Color::Dark {
                continue;
            }
            let x = (index % width) as f32;
            let y = (index / width) as f32;
            let x0 = (x + quiet as f32) * module;
            let y0 = (y + quiet as f32) * module;
            let x1 = x0 + module + 0.15;
            let y1 = y0 + module + 0.15;
            shape = shape.fill_crisp(
                [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
                c(0x0f, 0x11, 0x17),
            );
        }
        shape
    })
    .key("pairing-qr")
    .w(side)
    .h(side);
    el().padding(8.0)
        .radius(8.0)
        .fill(Color::srgb_u8(255, 255, 255))
        .border(1.0, p.border)
        .child(canvas)
}

fn config_update(s: &State, p: &Palette) -> El {
    let available = s
        .update
        .as_ref()
        .and_then(|update| update.get("available"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let latest = s
        .update
        .as_ref()
        .and_then(|update| update.get("latest_version"))
        .and_then(|value| value.as_str())
        .unwrap_or("—")
        .to_string();
    let mut actions = row().gap(6.0).center_y().child(
        button(
            "update-check",
            if s.update_checking {
                "检查中…"
            } else {
                "检查更新"
            },
            p,
            true,
        )
        .disabled(s.action_pending)
        .on_press(|s: &mut State| s.request_action(Action::CheckUpdate)),
    );
    if available {
        actions = actions.child(
            purple_button(
                "update-apply",
                if s.update_applying {
                    "下载中…".to_string()
                } else {
                    format!("下载并安装 v{latest}")
                },
                p,
            )
            .disabled(s.action_pending)
            .on_press(|s: &mut State| s.request_action(Action::ApplyUpdate)),
        );
    }
    let mut panel_box = panel(p).child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .gap(8.0)
            .child(title("自动更新", p))
            .child(actions),
    );
    if let Some(update) = &s.update {
        let current = update
            .get("current_version")
            .and_then(|v| v.as_str())
            .unwrap_or("—");
        let configured = update
            .get("configured")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let error = update.get("error").and_then(|v| v.as_str());
        panel_box = panel_box
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .child(badge(format!("当前 v{current}"), p.accent, p))
                    .child(badge(
                        if configured {
                            "更新源已配置"
                        } else {
                            "未配置更新源"
                        },
                        if configured { p.ok } else { p.warn },
                        p,
                    ))
                    .child(badge(
                        if available {
                            format!("有新版本 v{latest}")
                        } else {
                            "已是最新".into()
                        },
                        if available { p.accent_alt } else { p.ok },
                        p,
                    )),
            )
            .child(muted(format!("最新版本 {latest}"), p));
        if let Some(err) = error {
            panel_box = panel_box.child(
                copy_text(err.to_string())
                    .font(theme::LABEL)
                    .color(p.danger)
                    .wrap(),
            );
        }
    } else {
        panel_box = panel_box.child(muted("更新状态尚未加载。", p));
    }
    col().w_full().gap(8.0).child(panel_box)
}

fn config_creative(s: &State, p: &Palette) -> El {
    let Some(project) = s.project() else {
        return panel(p).child(muted("先选择一个工程。", p));
    };
    let creative = &project.creative;
    let field = |key: &str| {
        creative
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let style_name = creative
        .get("visual_style_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            s.styles
                .iter()
                .find(|style| style.get("id").and_then(Value::as_str) == Some(id))
                .and_then(|style| style.get("name").and_then(Value::as_str))
                .map(str::to_owned)
        });
    let character_names: Vec<String> = creative
        .get("character_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|id| {
                    s.characters
                        .iter()
                        .find(|card| card.id == id)
                        .map(|card| card.name.clone())
                })
                .collect()
        })
        .unwrap_or_default();
    let scene_count = creative
        .get("scenes")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let keyword_count = creative
        .get("keywords")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);

    let mut summary = panel(p)
        .key("project-creative-summary")
        .child(section_title("项目设定", Some(project.name.clone()), p))
        .child(muted(
            "项目设定仅作用于当前工程，用于统一画风、人物、场景、约束和生成上下文。",
            p,
        ));
    let mut facts = row().w_full().gap(6.0).flex_wrap();
    for (name, value) in [
        ("题材", field("genre")),
        ("一句话故事", field("logline")),
        ("画风", field("visual_style")),
        ("画幅", field("aspect_ratio")),
    ] {
        let mut card = col()
            .grow(1.0)
            .min_w(150.0)
            .padding(9.0)
            .gap(2.0)
            .radius(8.0)
            .fill(p.card2)
            .border(1.0, p.border)
            .child(label(name, p));
        card = if let Some(value) = value {
            card.child(body(value, p).wrap())
        } else {
            card.child(muted("未设置", p))
        };
        facts = facts.child(card);
    }
    summary = summary
        .child(facts)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(badge(
                    format!("风格卡：{}", style_name.as_deref().unwrap_or("未选择")),
                    if style_name.is_some() {
                        p.accent_alt
                    } else {
                        p.muted
                    },
                    p,
                ))
                .child(badge(
                    format!("角色卡：{}", character_names.len()),
                    if character_names.is_empty() {
                        p.muted
                    } else {
                        p.accent
                    },
                    p,
                ))
                .child(badge(format!("场景：{scene_count}"), p.warn, p))
                .child(badge(format!("关键词：{keyword_count}"), p.ok, p)),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    purple_button("creative-edit", "编辑项目设定", p)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.open_project_creative_editor()),
                )
                .child(muted("点击后在悬浮窗中统一编辑，不在列表下方插入表单。", p)),
        );
    if let Some(message) = &s.creative_message {
        summary = summary.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("失败") || message.contains("错误") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    col().w_full().gap(8.0).child(summary)
}

fn creative_dialog(s: &State, p: &Palette) -> El {
    let project_name = s
        .project()
        .map(|project| project.name.clone())
        .unwrap_or_else(|| "当前工程".into());
    let empty_field = TextEdit::default();
    let style_name = s
        .creative_style_id
        .as_deref()
        .and_then(|id| {
            s.styles
                .iter()
                .find(|style| style.get("id").and_then(Value::as_str) == Some(id))
                .and_then(|style| style.get("name").and_then(Value::as_str))
        })
        .unwrap_or("不使用风格卡")
        .to_string();
    let mut body = scroll_col()
        .key("creative-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(muted(
            "这些字段会作为当前工程的统一创作上下文；Agent 只能操作当前工程，不能跨工程读取或修改。",
            p,
        ));

    let mut fields = row().w_full().gap(6.0).items_start().flex_wrap();
    for &(key, field_label, multiline) in CREATIVE_FIELDS {
        let edit = s.creative_fields.get(key).unwrap_or(&empty_field);
        let input_key = format!("creative-field-{key}");
        let field = if multiline {
            area_field(edit, input_key, field_label, 64.0, p)
        } else {
            text_field(edit, input_key, field_label, p)
        };
        let field_key = key.to_string();
        let field = field
            .on_edit(move |s: &mut State| s.creative_fields.entry(field_key.clone()).or_default());
        fields = fields.child(
            col()
                .w(446.0)
                .gap(3.0)
                .child(label(field_label, p))
                .child(field),
        );
    }
    body = body.child(fields);

    let mut style_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(label("绑定风格卡", p))
        .child(
            button(
                "creative-style-select",
                style_name,
                p,
                s.creative_style_id.is_some(),
            )
            .disabled(s.styles.is_empty())
            .on_press(|s: &mut State| {
                s.open_resource_picker(ResourcePickerTarget::CreativeStyle);
            }),
        );
    if s.creative_style_id.is_some() {
        style_row = style_row.child(
            button("creative-style-clear", "取消风格卡", p, false)
                .on_press(|s: &mut State| s.creative_style_id = None),
        );
    }
    body = body.child(style_row);

    let mut character_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(label("绑定角色卡", p))
        .child(
            button(
                "creative-characters-select",
                if s.creative_character_ids.is_empty() {
                    "选择角色卡".into()
                } else {
                    format!("选择角色卡（已选 {}）", s.creative_character_ids.len())
                },
                p,
                !s.creative_character_ids.is_empty(),
            )
            .disabled(s.characters.is_empty())
            .on_press(|s: &mut State| {
                s.open_resource_picker(ResourcePickerTarget::CreativeCharacters);
            }),
        );
    for id in &s.creative_character_ids {
        if let Some(card) = s.characters.iter().find(|card| &card.id == id) {
            character_row = character_row.child(badge(card.name.clone(), p.accent_alt, p));
        }
    }
    if !s.creative_character_ids.is_empty() {
        character_row = character_row.child(
            button("creative-characters-clear", "清空角色卡", p, false)
                .on_press(|s: &mut State| s.creative_character_ids.clear()),
        );
    }
    body = body.child(character_row);

    body = body.child(
        row()
            .w_full()
            .gap(6.0)
            .items_start()
            .flex_wrap()
            .child(
                col()
                    .w(446.0)
                    .gap(3.0)
                    .child(label("场景（每行一个）", p))
                    .child(
                        area_field(
                            &s.creative_scenes,
                            "creative-scenes",
                            "雨夜天台\n旧仓库",
                            86.0,
                            p,
                        )
                        .on_edit(|s: &mut State| &mut s.creative_scenes),
                    ),
            )
            .child(
                col()
                    .w(446.0)
                    .gap(3.0)
                    .child(label("关键词（逗号或换行分隔）", p))
                    .child(
                        area_field(
                            &s.creative_keywords,
                            "creative-keywords",
                            "霓虹, 悬疑, 电影感",
                            86.0,
                            p,
                        )
                        .on_edit(|s: &mut State| &mut s.creative_keywords),
                    ),
            ),
    );
    if let Some(message) = &s.creative_message {
        body = body.child(
            copy_text(message.clone())
                .font(theme::LABEL)
                .color(if message.contains("失败") || message.contains("错误") {
                    p.danger
                } else {
                    p.muted
                })
                .wrap(),
        );
    }
    body = body.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                purple_button("creative-save", "保存项目设定", p)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| s.save_project_creative()),
            )
            .child(
                button("creative-cancel", "取消", p, false)
                    .on_press(|s: &mut State| s.creative_editor_open = false),
            )
            .child(el().grow(1.0)),
    );
    let box_col = col()
        .key("creative-dialog-box")
        .w(980.0)
        .h(760.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(format!("项目设定 · {project_name}"), p))
                .child(muted("悬浮编辑", p))
                .child(el().grow(1.0))
                .child(
                    button("creative-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.creative_editor_open = false),
                ),
        )
        .child(body);
    dialog_shell(box_col)
}

fn config_prompts(s: &State, p: &Palette) -> El {
    let provider = PROMPT_PROVIDERS[s.prompt_provider.min(PROMPT_PROVIDERS.len() - 1)];
    let language = PROMPT_LANGUAGES[s.prompt_language.min(PROMPT_LANGUAGES.len() - 1)];
    let style_name = s
        .prompt_style_id
        .as_deref()
        .and_then(|id| {
            s.styles
                .iter()
                .find(|style| style.get("id").and_then(Value::as_str) == Some(id))
                .and_then(|style| style.get("name").and_then(Value::as_str))
        })
        .unwrap_or("未选择");
    let subject = if s.prompt_subject.text.trim().is_empty() {
        "未填写"
    } else {
        s.prompt_subject.text.trim()
    };
    let summary = panel(p)
        .key("prompt-summary")
        .child(section_title(
            "提示词编译",
            Some("POST /api/v1/prompts/compile".into()),
            p,
        ))
        .child(muted(
            "编译参数统一在悬浮窗中编辑；结果保存在当前工程配置中供后续调用。",
            p,
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(badge(format!("Provider：{}", provider.1), p.accent, p))
                .child(badge(format!("语言：{}", language.1), p.accent_alt, p))
                .child(badge(
                    format!("画幅：{}", s.prompt_aspect.text.trim()),
                    p.warn,
                    p,
                ))
                .child(badge(format!("风格卡：{style_name}"), p.ok, p)),
        )
        .child(muted(format!("主体：{subject}"), p).truncate())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    purple_button("prompt-edit", "编辑提示词编译", p)
                        .on_press(|s: &mut State| s.prompt_editor_open = true),
                )
                .child(muted("点击后在窗口上方弹出编辑窗。", p)),
        );
    let mut out = col().w_full().gap(8.0).child(summary);
    if let Some(plan) = &s.prompt_plan {
        out = out.child(prompt_result_panel(plan, p));
    }
    out
}

fn prompt_result_panel(plan: &PromptPlan, p: &Palette) -> El {
    let mut result = panel(p)
        .key("prompt-result")
        .child(section_title(
            "编译结果",
            Some(format!(
                "{} · {} 段{}",
                plan.provider,
                plan.sections.len(),
                if plan.truncated { " · 已截断" } else { "" }
            )),
            p,
        ))
        .child(
            inset_card(p).child(label("正向提示词", p)).child(
                copy_text(plan.positive.clone())
                    .font(theme::BODY)
                    .color(p.text)
                    .wrap(),
            ),
        )
        .child(
            inset_card(p).child(label("负面提示词", p)).child(
                copy_text(plan.negative.clone())
                    .font(theme::BODY)
                    .color(p.muted)
                    .wrap(),
            ),
        );
    for section in &plan.sections {
        result = result.child(
            inset_card(p)
                .key(format!("prompt-section-{}", section.key))
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(badge(section.key.clone(), p.accent_alt, p))
                        .child(
                            copy_text(section.text.clone())
                                .font(theme::LABEL)
                                .color(p.text)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                ),
        );
    }
    result
}

fn prompt_dialog(s: &State, p: &Palette) -> El {
    let provider = PROMPT_PROVIDERS[s.prompt_provider.min(PROMPT_PROVIDERS.len() - 1)];
    let language = PROMPT_LANGUAGES[s.prompt_language.min(PROMPT_LANGUAGES.len() - 1)];
    let field_box = |label_text: &'static str, field: El| -> El {
        col()
            .grow(1.0)
            .min_w(180.0)
            .gap(3.0)
            .child(label(label_text, p))
            .child(field)
    };
    let mut form = scroll_col()
        .key("prompt-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0);
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(
                button(
                    "prompt-provider",
                    format!("Provider：{}", provider.1),
                    p,
                    false,
                )
                .on_press(|s: &mut State| {
                    s.prompt_provider = (s.prompt_provider + 1) % PROMPT_PROVIDERS.len();
                }),
            )
            .child(
                button("prompt-language", format!("语言：{}", language.1), p, false).on_press(
                    |s: &mut State| {
                        s.prompt_language = (s.prompt_language + 1) % PROMPT_LANGUAGES.len();
                    },
                ),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(120.0)
                    .gap(3.0)
                    .child(label("画幅比例", p))
                    .child(
                        text_field(&s.prompt_aspect, "prompt-aspect", "16:9", p)
                            .on_edit(|s: &mut State| &mut s.prompt_aspect),
                    ),
            ),
    );
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(field_box(
                "主体 *",
                text_field(&s.prompt_subject, "prompt-subject", "雨夜里的女剑客", p)
                    .on_edit(|s: &mut State| &mut s.prompt_subject),
            ))
            .child(field_box(
                "动作",
                text_field(&s.prompt_action, "prompt-action", "拔剑回身", p)
                    .on_edit(|s: &mut State| &mut s.prompt_action),
            )),
    );
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(field_box(
                "镜头",
                text_field(&s.prompt_camera, "prompt-camera", "低机位近景", p)
                    .on_edit(|s: &mut State| &mut s.prompt_camera),
            ))
            .child(field_box(
                "光线",
                text_field(&s.prompt_lighting, "prompt-lighting", "霓虹侧逆光", p)
                    .on_edit(|s: &mut State| &mut s.prompt_lighting),
            ))
            .child(field_box(
                "风格",
                text_field(&s.prompt_style, "prompt-style", "电影感", p)
                    .on_edit(|s: &mut State| &mut s.prompt_style),
            )),
    );
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(label("额外负面词（逗号分隔）", p))
            .child(
                text_field(&s.prompt_negative, "prompt-negative", "模糊, 变形", p)
                    .on_edit(|s: &mut State| &mut s.prompt_negative)
                    .grow(1.0),
            ),
    );

    // 角色卡选择
    let mut character_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(label("角色卡", p))
        .child(
            button(
                "prompt-characters-select",
                if s.prompt_character_ids.is_empty() {
                    "选择角色卡".into()
                } else {
                    format!("选择角色卡（已选 {}）", s.prompt_character_ids.len())
                },
                p,
                !s.prompt_character_ids.is_empty(),
            )
            .disabled(s.characters.is_empty())
            .on_press(|s: &mut State| {
                s.open_resource_picker(ResourcePickerTarget::PromptCharacters);
            }),
        );
    for id in &s.prompt_character_ids {
        if let Some(card) = s.characters.iter().find(|card| &card.id == id) {
            character_row = character_row.child(badge(card.name.clone(), p.accent_alt, p));
        }
    }
    if !s.prompt_character_ids.is_empty() {
        character_row = character_row.child(
            button("prompt-characters-clear", "清空角色卡", p, false)
                .on_press(|s: &mut State| s.prompt_character_ids.clear()),
        );
    }
    form = form.child(character_row);

    // 风格卡在独立弹窗中选择；卡片编辑统一放在「配置 → 风格卡」。
    let style_current = s.prompt_style_id.as_deref().and_then(|id| {
        s.styles
            .iter()
            .find(|value| value.get("id").and_then(Value::as_str) == Some(id))
            .map(|value| {
                value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("风格卡")
                    .to_string()
            })
    });
    let mut style_row = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(label("风格卡", p))
        .child(
            button(
                "prompt-style-select",
                format!("{}（选择）", style_current.as_deref().unwrap_or("不使用")),
                p,
                style_current.is_some(),
            )
            .disabled(s.styles.is_empty())
            .on_press(|s: &mut State| {
                s.open_resource_picker(ResourcePickerTarget::PromptStyle);
            }),
        );
    if style_current.is_some() {
        style_row = style_row.child(
            button("prompt-style-clear", "不使用风格卡", p, false)
                .on_press(|s: &mut State| s.prompt_style_id = None),
        );
    }
    if let Some(style) = s.prompt_style_id.as_deref().and_then(|id| {
        s.styles
            .iter()
            .find(|value| value.get("id").and_then(Value::as_str) == Some(id))
    }) {
        let summary = style.get("summary").and_then(Value::as_str).unwrap_or("");
        if !summary.is_empty() {
            style_row = style_row.child(muted(summary.to_string(), p));
        }
    }
    form = form.child(style_row);
    form = form.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                purple_button(
                    "prompt-compile",
                    if s.action_pending {
                        "编译中…"
                    } else {
                        "编译提示词"
                    },
                    p,
                )
                .disabled(s.action_pending || s.prompt_subject.text.trim().is_empty())
                .on_press(|s: &mut State| s.compile_prompt()),
            )
            .child(
                text(s.prompt_message.clone().unwrap_or_default())
                    .font(theme::LABEL)
                    .color(p.text),
            ),
    );
    if let Some(plan) = &s.prompt_plan {
        form = form.child(prompt_result_panel(plan, p));
    }
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                button("prompt-dialog-cancel", "关闭", p, false)
                    .on_press(|s: &mut State| s.prompt_editor_open = false),
            )
            .child(el().grow(1.0)),
    );
    let box_col = col()
        .key("prompt-dialog-box")
        .w(860.0)
        .h(720.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title("提示词编译", p))
                .child(muted("悬浮编辑", p))
                .child(el().grow(1.0))
                .child(
                    button("prompt-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.prompt_editor_open = false),
                ),
        )
        .child(form);
    dialog_shell(box_col)
}

fn config_workflows(s: &State, p: &Palette) -> El {
    let show_global = s.library_global || s.project_id.is_none();
    let rows: &[Workflow] = if show_global {
        &s.global_workflows
    } else {
        &s.workflows
    };
    let mut list_row = row().w_full().gap(6.0).center_y().flex_wrap();
    for wf in rows {
        let id = wf.id.clone();
        let active = s.workflow_id.as_deref() == Some(wf.id.as_str());
        let (scope_label, scope_color) = if wf.builtin {
            ("内置", p.ok)
        } else if wf.scope == "global" {
            ("全局", p.accent_alt)
        } else {
            ("工程", p.accent)
        };
        list_row = list_row.child(
            row()
                .gap(2.0)
                .center_y()
                .child(
                    button(format!("wf-select-{}", wf.id), wf.name.clone(), p, active)
                        .on_press(move |s: &mut State| s.select_workflow(id.clone())),
                )
                .child(badge(scope_label, scope_color, p)),
        );
    }
    if rows.is_empty() {
        list_row = list_row.child(muted(
            if show_global {
                "没有全局工作流。"
            } else {
                "还没有工作流；填写名称后点「新建工作流」。"
            },
            p,
        ));
    }
    let mut top = panel(p)
        .key("workflow-list-panel")
        .child(section_title(
            "工作流",
            Some(format!("{} 个", rows.len())),
            p,
        ))
        .child(library_scope_bar(
            s,
            p,
            s.global_workflows.len(),
            s.workflows.len(),
            true,
        ))
        .child(list_row)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(
                    purple_button("workflow-new", "新建工作流", p)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.open_new_workflow_editor()),
                )
                .child(muted(
                    "点击工作流或「新建工作流」在悬浮窗中编辑画布和参数。",
                    p,
                )),
        );
    if let Some(msg) = &s.workflow_message {
        top = top.child(
            text(msg.clone())
                .font(theme::LABEL)
                .color(if s.workflow_dirty { p.warn } else { p.ok }),
        );
    }
    col().w_full().gap(8.0).child(top)
}

fn workflow_dialog(s: &State, p: &Palette) -> El {
    let pal = *p;
    let selected = if s.workflow_new {
        None
    } else {
        s.current_workflow()
    };
    let can_delete_wf = selected.is_some_and(|wf| !wf.builtin && !wf.readonly);
    let editor_header = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(
            text_field(&s.workflow_name, "workflow-name", "工作流名称", p)
                .on_edit(|s: &mut State| &mut s.workflow_name)
                .grow(1.0)
                .min_w(180.0),
        )
        .child(
            button("workflow-create", "新建工作流", p, s.workflow_new)
                .disabled(s.action_pending)
                .on_press(|s: &mut State| s.create_workflow()),
        )
        .child(
            purple_button("workflow-save-global", "保存到全局", p)
                .disabled(s.workflow_new || !s.can_edit_workflow() || s.action_pending)
                .on_press(|s: &mut State| s.save_workflow_to("global")),
        )
        .child(
            button("workflow-save-project", "保存到项目", p, false)
                .disabled(
                    s.workflow_new
                        || !s.can_edit_workflow()
                        || s.project_id.is_none()
                        || s.action_pending,
                )
                .on_press(|s: &mut State| s.save_workflow_to("project")),
        )
        .child(
            danger_button("workflow-delete", "删除", p)
                .disabled(s.workflow_new || !can_delete_wf || s.action_pending)
                .on_press(|s: &mut State| s.delete_workflow()),
        );
    let mut out = scroll_col()
        .key("workflow-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(editor_header);
    if let Some(message) = &s.workflow_message {
        out = out.child(
            text(message.clone())
                .font(theme::LABEL)
                .color(if s.workflow_dirty { p.warn } else { p.ok }),
        );
    }

    if let Some(doc) = &s.workflow_doc {
        let nodes = workflow::nodes(doc).to_vec();
        let edges = workflow::edges(doc);
        let layout = workflow::layout(doc, &s.workflow_layout);
        let max_y = layout
            .values()
            .map(|(_, y)| y + 96.0)
            .fold(360.0_f32, f32::max);
        let canvas_w = 1040.0_f32;
        let canvas_h = max_y.max(360.0);
        let mut dag = el()
            .key("workflow-canvas")
            .w(canvas_w)
            .h(canvas_h)
            .fill(c(0x0b, 0x0e, 0x12))
            .border(1.0, p.border)
            .clip_rounded(8.0);
        let edge_nodes = nodes.clone();
        let edge_layout = layout.clone();
        let edge_edges = edges.clone();
        dag = dag.child(
            canvas_with(move |_size, _| {
                draw_dag_shape(
                    canvas_w,
                    canvas_h,
                    &edge_nodes,
                    &edge_edges,
                    &edge_layout,
                    &pal,
                )
            })
            .key("workflow-dag-edges")
            .absolute(0.0, 0.0)
            .w(canvas_w)
            .h(canvas_h),
        );
        for node in &nodes {
            let id = workflow::node_id(node);
            let (x, y) = layout.get(&id).copied().unwrap_or((24.0, 26.0));
            let kind = workflow::node_kind(node);
            let label = workflow::node_label(node);
            let prompt = workflow::node_prompt(node);
            let selected = s.workflow_selected_node.as_deref() == Some(id.as_str());
            let id_click = id.clone();
            let id_down = id.clone();
            let node_el = el()
                .key(format!("wf-node-{}", id))
                .role("button")
                .label(format!("{id} {kind} {label}"))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .absolute(x, y)
                .w(176.0)
                .h(70.0)
                .padding(7.0)
                .gap(3.0)
                .radius(8.0)
                .fill(if selected {
                    c(0x1c, 0x1a, 0x30)
                } else {
                    p.card
                })
                .border(
                    1.5,
                    if selected {
                        p.accent_alt
                    } else {
                        p.accent.alpha(0.55)
                    },
                )
                .shadow(1.0, 5.0, p.shadow_alt)
                .on_press(move |s: &mut State| s.select_workflow_node(id_click.clone()))
                .on_drag(
                    move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| match d.phase {
                        Phase::Down => {
                            s.select_workflow_node(id_down.clone());
                            if !s.can_edit_workflow() {
                                s.workflow_drag = None;
                                return;
                            }
                            let pos = s.workflow_node_pos(&id_down);
                            s.workflow_drag = Some((id_down.clone(), pos));
                        }
                        Phase::Move => {
                            if let Some((id, start)) = s.workflow_drag.clone() {
                                let (nx, ny) = workflow::drag_position(
                                    start, d.dx, d.dy, canvas_w, canvas_h, false,
                                );
                                s.workflow_layout.insert(id, (nx, ny));
                            }
                        }
                        Phase::Up => {
                            if let Some((id, start)) = s.workflow_drag.clone() {
                                let (nx, ny) = workflow::drag_position(
                                    start,
                                    d.dx,
                                    d.dy,
                                    canvas_w,
                                    canvas_h,
                                    d.cancelled(),
                                );
                                s.workflow_layout.insert(id.clone(), (nx, ny));
                                if !d.cancelled()
                                    && ((nx - start.0).abs() > 0.5 || (ny - start.1).abs() > 0.5)
                                {
                                    if let Some(doc) = &mut s.workflow_doc {
                                        if workflow::set_position(doc, &id, nx, ny) {
                                            s.workflow_dirty = true;
                                            s.workflow_message =
                                                Some("节点位置已更新（记得保存）".into());
                                        }
                                    }
                                }
                            }
                            s.workflow_drag = None;
                        }
                    },
                )
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(5.0)
                        .child(
                            text(id.clone())
                                .font(theme::MONO)
                                .color(p.accent_alt_strong),
                        )
                        .child(badge(kind, p.accent, p))
                        .child(el().grow(1.0)),
                )
                .child(
                    text(if prompt.trim().is_empty() {
                        label
                    } else {
                        prompt
                    })
                    .font(theme::small())
                    .color(p.text)
                    .truncate(),
                );
            dag = dag.child(node_el);
        }
        if nodes.is_empty() {
            dag = dag.child(
                el().absolute(20.0, 20.0)
                    .child(muted("还没有节点；点下方「＋ 节点」。", p)),
            );
        }
        let dag_scroll = row().w_full().gap(0.0).scroll_x().child(dag);
        out = out.child(
            panel(p)
                .key("workflow-dag-panel")
                .child(section_title(
                    "DAG 画布",
                    Some(format!(
                        "{} 个节点 · {} 条依赖 · 拖动节点布局",
                        nodes.len(),
                        edges.len()
                    )),
                    p,
                ))
                .child(dag_scroll),
        );

        // 节点编辑
        let mut node_panel = panel(p).key("workflow-node-editor").child(
            row()
                .key("workflow-node-head")
                .w_full()
                .center_y()
                .gap(6.0)
                .child(text("节点").font(theme::TITLE).color(p.text))
                .child(el().grow(1.0))
                .child(
                    button("workflow-add-node", "＋ 节点", p, true)
                        .disabled(!s.can_edit_workflow() || s.action_pending)
                        .on_press(|s: &mut State| {
                            if !s.can_edit_workflow() {
                                s.workflow_message = Some("先选择或新建工作流".into());
                                return;
                            }
                            s.ensure_workflow_doc();
                            let id = if let Some(doc) = &mut s.workflow_doc {
                                let id = workflow::add_node(doc);
                                s.workflow_dirty = true;
                                s.workflow_message = Some("已添加节点（未保存）".into());
                                id
                            } else {
                                return;
                            };
                            s.select_workflow_node(id);
                        }),
                ),
        );
        if let Some(sel) = s.workflow_selected_node.clone() {
            if let Some(node) = workflow::find_node(doc, &sel) {
                let kind = workflow::node_kind(node);
                let deps: Vec<String> = workflow::depends_on(node);
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-info")
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .flex_wrap()
                        .child(text(format!("编辑 {sel}")).font(theme::LABEL).color(p.text))
                        .child(
                            button("workflow-node-kind", format!("类型：{kind}"), p, false)
                                .disabled(!s.can_edit_workflow() || s.action_pending)
                                .on_press(|s: &mut State| {
                                    if let Some(id) = s.workflow_selected_node.clone() {
                                        s.workflow_mutate(|doc| {
                                            workflow::cycle_kind(doc, &id);
                                        });
                                    }
                                }),
                        )
                        .child(
                            danger_button("workflow-node-delete", "删除节点", p)
                                .disabled(!s.can_edit_workflow() || s.action_pending)
                                .on_press(|s: &mut State| {
                                    if let Some(id) = s.workflow_selected_node.clone() {
                                        s.workflow_mutate(|doc| {
                                            workflow::remove_node(doc, &id);
                                        });
                                        s.workflow_selected_node = None;
                                    }
                                }),
                        )
                        .child(
                            purple_button("workflow-node-apply", "应用全部参数", p)
                                .disabled(!s.can_edit_workflow() || s.action_pending)
                                .on_press(|s: &mut State| s.apply_workflow_node_params()),
                        ),
                );

                let mut details = inset_card(p)
                    .key("workflow-node-details")
                    .selection_group(true)
                    .freeze_while_selected(true);
                let mut detail_grid = col().w_full().gap(3.0);
                for (key, value) in std::iter::once(("id".to_string(), sel.clone()))
                    .chain(std::iter::once(("kind".to_string(), kind.clone())))
                    .chain(workflow::param_details(node))
                {
                    detail_grid = detail_grid.child(
                        row()
                            .w_full()
                            .gap(6.0)
                            .items_start()
                            .child(text(key).font(theme::MONO).color(p.accent_alt).w(140.0))
                            .child(
                                copy_text(value)
                                    .font(theme::small())
                                    .color(p.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap(),
                            ),
                    );
                }
                details = details
                    .child(label("参数明细（全部参数）", p))
                    .child(detail_grid);
                node_panel = node_panel.child(details);

                let field_box = |label_text: &'static str, field: El| -> El {
                    col()
                        .grow(1.0)
                        .min_w(150.0)
                        .gap(3.0)
                        .child(label(label_text, p))
                        .child(field)
                };
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-prompt-row")
                        .w_full()
                        .gap(6.0)
                        .items_start()
                        .child(
                            area_field(
                                &s.workflow_node_prompt,
                                "workflow-node-prompt",
                                "节点提示词，可用 {{input.key}} / {{节点id.text}}",
                                66.0,
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_prompt)
                            .grow(1.0),
                        )
                        .child(field_box(
                            "标签 / 别名",
                            text_field(
                                &s.workflow_node_label,
                                "workflow-node-label",
                                "例如：关键帧",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_label),
                        )),
                );
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-params-row")
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .items_start()
                        .child(field_box(
                            "执行条件 when",
                            text_field(
                                &s.workflow_node_when,
                                "workflow-node-when",
                                "{{n1.text}} contains 猫",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_when),
                        ))
                        .child(field_box(
                            "循环变量 loop.var",
                            text_field(
                                &s.workflow_node_loop_var,
                                "workflow-node-loop-var",
                                "如 style",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_loop_var),
                        ))
                        .child(field_box(
                            "循环取值 loop.items（逗号分隔）",
                            text_field(
                                &s.workflow_node_loop_items,
                                "workflow-node-loop-items",
                                "水彩, 油画",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_loop_items),
                        )),
                );
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-json-row")
                        .w_full()
                        .gap(6.0)
                        .items_start()
                        .flex_wrap()
                        .child(
                            field_box(
                                "选项 options（JSON，如 width / height / seconds / voice / first_frame_asset_id）",
                                area_field(
                                    &s.workflow_node_options,
                                    "workflow-node-options",
                                    "{\"width\":1024,\"height\":1024,\"seconds\":5}",
                                    72.0,
                                    p,
                                )
                                .on_edit(|s: &mut State| &mut s.workflow_node_options),
                            ),
                        )
                        .child(
                            field_box(
                                "矩阵 matrix（JSON，变量 → 字符串数组；与 loop 二选一）",
                                area_field(
                                    &s.workflow_node_matrix,
                                    "workflow-node-matrix",
                                    "{\"style\":[\"水彩\",\"油画\"]}",
                                    72.0,
                                    p,
                                )
                                .on_edit(|s: &mut State| &mut s.workflow_node_matrix),
                            ),
                        ),
                );
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-discussion-row")
                        .w_full()
                        .gap(6.0)
                        .items_start()
                        .flex_wrap()
                        .child(field_box(
                            "讨论参与者（逗号分隔，仅 text，2-6 人）",
                            text_field(
                                &s.workflow_node_discuss_participants,
                                "workflow-node-discuss-participants",
                                "编剧, 导演, 摄影",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_discuss_participants),
                        ))
                        .child(field_box(
                            "讨论轮数（1-5）",
                            text_field(
                                &s.workflow_node_discuss_rounds,
                                "workflow-node-discuss-rounds",
                                "2",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.workflow_node_discuss_rounds),
                        ))
                        .child(
                            col().gap(3.0).child(label("主持人总结", p)).child(
                                button(
                                    "workflow-node-discuss-synthesis",
                                    if s.workflow_node_discuss_synthesis {
                                        "总结：开"
                                    } else {
                                        "总结：关"
                                    },
                                    p,
                                    s.workflow_node_discuss_synthesis,
                                )
                                .on_press(|s: &mut State| {
                                    s.workflow_node_discuss_synthesis =
                                        !s.workflow_node_discuss_synthesis;
                                }),
                            ),
                        ),
                );
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-position-row")
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .flex_wrap()
                        .child(label("画布位置", p))
                        .child(
                            text_field(&s.workflow_node_pos_x, "workflow-node-pos-x", "x", p)
                                .on_edit(|s: &mut State| &mut s.workflow_node_pos_x)
                                .w(80.0),
                        )
                        .child(
                            text_field(&s.workflow_node_pos_y, "workflow-node-pos-y", "y", p)
                                .on_edit(|s: &mut State| &mut s.workflow_node_pos_y)
                                .w(80.0),
                        )
                        .child(muted("留空 = 自动布局；拖动节点也会写回坐标。", p)),
                );
                let mut dep_row = row()
                    .key("workflow-node-deps")
                    .w_full()
                    .gap(5.0)
                    .center_y()
                    .flex_wrap()
                    .child(label("依赖：", p));
                for other in &nodes {
                    let oid = workflow::node_id(other);
                    if oid == sel {
                        continue;
                    }
                    let active = deps.iter().any(|d| d == &oid);
                    let oid_click = oid.clone();
                    let sel_id = sel.clone();
                    dep_row = dep_row.child(
                        button(
                            format!("workflow-dep-{}-{}", sel, oid),
                            format!("⟵ {oid}"),
                            p,
                            active,
                        )
                        .disabled(!s.can_edit_workflow() || s.action_pending)
                        .on_press(move |s: &mut State| {
                            let id = sel_id.clone();
                            let dep = oid_click.clone();
                            s.workflow_mutate(|doc| {
                                workflow::toggle_depends(doc, &id, &dep);
                            });
                        }),
                    );
                }
                node_panel = node_panel.child(dep_row);
            } else {
                node_panel =
                    node_panel.child(muted("选中的节点已不存在。", p).key("workflow-node-gone"));
            }
        } else {
            node_panel = node_panel.child(
                muted(
                    "点击画布上的节点编辑类型、提示词和依赖；拖动可移动节点。",
                    p,
                )
                .key("workflow-node-empty"),
            );
        }
        out = out.child(node_panel);

        // 运行与记录
        let mut run_panel = panel(p).key("workflow-run-panel").child(section_title(
            "运行",
            Some(format!("{} 条运行记录", s.workflow_runs.len())),
            p,
        ));
        run_panel = run_panel.child(
            row()
                .w_full()
                .gap(6.0)
                .items_start()
                .child(
                    area_field(
                        &s.workflow_input,
                        "workflow-input",
                        "输入 JSON，例如 {\"topic\":\"雨夜\"}",
                        58.0,
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.workflow_input)
                    .grow(1.0),
                )
                .child(
                    purple_button("workflow-run", "运行工作流", p)
                        .disabled(s.current_workflow().is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.run_workflow()),
                ),
        );
        for run in &s.workflow_runs {
            let id = run.id.clone();
            let active = matches!(run.state.as_str(), "queued" | "running");
            let failed = matches!(run.state.as_str(), "failed" | "cancelled");
            let mut row_run = row()
                .key(format!("workflow-run-{}", run.id))
                .w_full()
                .center_y()
                .gap(6.0)
                .child(mono(short_id(&run.id), p))
                .child(badge(run.state.clone(), state_color(&run.state, p), p))
                .child(muted(fmt_time(run.created_at), p))
                .child(el().grow(1.0))
                .child(if active {
                    let cancel_id = id.clone();
                    danger_button("workflow-run-cancel", "取消", p).on_press(
                        move |s: &mut State| {
                            s.request_action(Action::CancelWorkflowRun {
                                id: cancel_id.clone(),
                            });
                        },
                    )
                } else {
                    el()
                })
                .child(
                    button("workflow-run-retry", "重试", p, false)
                        .disabled(!failed && !matches!(run.state.as_str(), "succeeded"))
                        .on_press(move |s: &mut State| {
                            s.request_action(Action::RetryWorkflowRun { id: id.clone() });
                        }),
                );
            if let Some(er) = &run.error {
                row_run = row_run.child(
                    copy_text(er.clone())
                        .font(theme::small())
                        .color(p.danger)
                        .truncate(),
                );
            }
            let mut run_card = inset_card(p)
                .key(format!("workflow-run-card-{}", run.id))
                .child(row_run);
            if !run.output.is_null() && run.output != serde_json::json!({}) {
                let pretty = serde_json::to_string(&run.output).unwrap_or_default();
                let snippet: String = pretty.chars().take(200).collect();
                run_card = run_card.child(copy_muted(format!("输出：{snippet}"), p).truncate());
            }
            run_panel = run_panel.child(run_card);
        }
        if s.workflow_runs.is_empty() {
            run_panel = run_panel.child(muted("还没有运行记录。", p));
        }
        out = out.child(run_panel);
    } else if s.project_id.is_some() || !s.global_workflows.is_empty() {
        out = out.child(panel(p).child(muted("还没有选中工作流；先新建一个。", p)));
    }
    let title_text = selected
        .map(|wf| format!("工作流 · {}", wf.name))
        .unwrap_or_else(|| "工作流 · 新建".into());
    let box_col = col()
        .key("workflow-dialog-box")
        .w(1180.0)
        .h(780.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(title_text, p))
                .child(muted("悬浮编辑 · DAG / 节点参数 / 运行", p))
                .child(el().grow(1.0))
                .child(
                    button("workflow-close", "关闭", p, false).on_press(|s: &mut State| {
                        s.workflow_editor_open = false;
                        s.workflow_new = false;
                        s.workflow_drag = None;
                        s.start_refresh();
                    }),
                ),
        )
        .child(out);
    dialog_shell(box_col)
}

fn draw_dag_shape(
    width: f32,
    height: f32,
    nodes: &[serde_json::Value],
    edges: &[(String, String)],
    layout: &std::collections::HashMap<String, (f32, f32)>,
    p: &Palette,
) -> Shape {
    let mut shape = Shape::new();
    // 点阵背景
    let mut x = 24.0_f32;
    while x < width {
        let mut y = 20.0_f32;
        while y < height {
            shape = shape.fill(
                [[x - 1.0, y], [x, y - 1.0], [x + 1.0, y], [x, y + 1.0]],
                p.border,
            );
            y += 48.0;
        }
        x += 48.0;
    }
    for (from, to) in edges {
        let (Some(a), Some(b)) = (layout.get(from), layout.get(to)) else {
            continue;
        };
        let start = [a.0 + 176.0, a.1 + 35.0];
        let end = [b.0, b.1 + 35.0];
        shape = shape.line(start, end, 1.6, LineCap::Round, p.accent.alpha(0.75));
        // 箭头
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let ux = dx / len;
        let uy = dy / len;
        let back = [end[0] - ux * 9.0, end[1] - uy * 9.0];
        let left = [back[0] - uy * 4.0, back[1] + ux * 4.0];
        let right = [back[0] + uy * 4.0, back[1] - ux * 4.0];
        shape = shape.line(end, left, 1.6, LineCap::Round, p.accent).line(
            end,
            right,
            1.6,
            LineCap::Round,
            p.accent,
        );
    }
    let _ = nodes;
    shape
}

fn config_characters(s: &State, p: &Palette) -> El {
    let show_global = s.library_global || s.project_id.is_none();
    let rows: &[CharacterCard] = if show_global {
        &s.global_characters
    } else {
        &s.characters
    };
    let mut characters_panel = panel(p).child(section_title(
        "角色卡",
        Some(format!("{} 张", rows.len())),
        p,
    ));
    characters_panel = characters_panel.child(library_scope_bar(
        s,
        p,
        s.global_characters.len(),
        s.characters.len(),
        false,
    ));
    characters_panel = characters_panel.child(muted(
        "角色卡分全局与工程；项目自动继承全局角色。内置项编辑后保存为自定义副本。",
        p,
    ));
    characters_panel = characters_panel.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                button("character-new", "新建角色卡", p, false)
                    .on_press(|s: &mut State| s.new_character()),
            )
            .child(muted("保存时可选择全局或当前工程。", p)),
    );
    if rows.is_empty() {
        characters_panel = characters_panel.child(muted(
            if show_global {
                "还没有全局角色卡。"
            } else {
                "当前工程还没有角色卡。"
            },
            p,
        ));
    }
    let mut card_grid = row().w_full().gap(8.0).items_start().flex_wrap();
    for character in rows {
        let desc = if character.appearance.trim().is_empty() {
            "—".to_string()
        } else {
            character.appearance.clone()
        };
        let global_card = character.builtin || character.readonly || character.scope == "global";
        let preview_key = character_preview_key(character);
        let pixels = preview_key.as_deref().and_then(|key| s.thumbnail(key));
        let mut head_info = col().grow(1.0).min_w(0.0).gap(4.0).child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    text(character.name.clone())
                        .font(theme::TITLE)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(badge(
                    if global_card { "全局" } else { "工程" },
                    if global_card { p.accent_alt } else { p.accent },
                    p,
                ))
                .child(
                    character
                        .builtin
                        .then(|| badge("内置", p.ok, p))
                        .unwrap_or(el()),
                ),
        );
        head_info = head_info.child(muted(desc, p).wrap());
        let mut card = inset_card(p)
            .key(format!("character-card-{}", character.id))
            .w(350.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_start()
                    .child(preview_thumb(
                        pixels,
                        format!("character-card-thumb-{}", character.id),
                        "暂无真实缩略图",
                        96.0,
                        120.0,
                        p,
                    ))
                    .child(head_info),
            );
        let mut actions = row().w_full().gap(5.0).center_y();
        let edit_id = character.id.clone();
        actions = actions.child(
            button(
                format!("character-edit-{}", character.id),
                "编辑",
                p,
                s.character_selected.as_deref() == Some(character.id.as_str()),
            )
            .on_press(move |s: &mut State| s.edit_character(&edit_id)),
        );
        if !character.builtin && !character.readonly {
            let delete_id = character.id.clone();
            actions = actions.child(
                danger_button(format!("character-delete-{}", character.id), "删除", p)
                    .disabled(s.action_pending)
                    .on_press(move |s: &mut State| {
                        s.character_selected = Some(delete_id.clone());
                        s.delete_character();
                    }),
            );
        }
        actions = actions.child(el().grow(1.0)).child(muted(
            format!(
                "三视图 {} · 参考 {}",
                character
                    .turnaround_asset_ids
                    .iter()
                    .filter(|id| !id.is_empty())
                    .count(),
                character.ref_asset_ids.len()
            ),
            p,
        ));
        card = card.child(actions);
        card_grid = card_grid.child(card);
    }
    if !rows.is_empty() {
        characters_panel = characters_panel.child(card_grid);
    }
    col().w_full().gap(8.0).child(characters_panel)
}

fn character_dialog(s: &State, p: &Palette) -> El {
    let selected_character = s
        .character_selected
        .as_deref()
        .and_then(|id| s.find_character(id));
    let builtin_selected = selected_character
        .as_ref()
        .is_some_and(|card| card.builtin || card.readonly);
    let preview_key = s
        .character_thumbnail
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| {
            s.character_turnaround
                .iter()
                .find(|id| !id.is_empty())
                .cloned()
        })
        .or_else(|| selected_character.as_ref().and_then(character_preview_key));
    let pixels = preview_key.as_deref().and_then(|key| s.thumbnail(key));
    let mut editor = scroll_col()
        .key("character-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(muted(
            if builtin_selected {
                "内置角色卡不可原地修改；填写后点保存会创建自定义全局/工程角色卡。"
            } else {
                "工程角色可绑定正面、侧面、背面三视图，并指定卡片缩略图。"
            },
            p,
        ))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .flex_wrap()
                .child(preview_thumb(
                    pixels,
                    "character-dialog-thumb",
                    "选择三视图或缩略图后预览",
                    220.0,
                    140.0,
                    p,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(260.0)
                        .gap(5.0)
                        .child(
                            text(
                                selected_character
                                    .as_ref()
                                    .map(|card| card.name.clone())
                                    .unwrap_or_else(|| "新建角色卡".into()),
                            )
                            .font(theme::heading())
                            .color(p.text),
                        )
                        .child(muted(
                            format!(
                                "三视图 {} / 3 · 参考图 {} 张",
                                s.character_turnaround
                                    .iter()
                                    .filter(|id| !id.is_empty())
                                    .count(),
                                s.character_refs.len()
                            ),
                            p,
                        ))
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .center_y()
                                .flex_wrap()
                                .child(
                                    button(
                                        "character-thumbnail-select",
                                        s.character_thumbnail
                                            .as_deref()
                                            .map(|id| format!("缩略图：{}", asset_label(s, id)))
                                            .unwrap_or_else(|| "缩略图：跟随三视图".into()),
                                        p,
                                        s.character_thumbnail.is_some(),
                                    )
                                    .disabled(s.assets.iter().all(|asset| asset.kind != "image"))
                                    .on_press(
                                        |s: &mut State| {
                                            s.open_resource_picker(
                                                ResourcePickerTarget::CharacterThumbnail,
                                            );
                                        },
                                    ),
                                )
                                .child(if s.character_thumbnail.is_some() {
                                    button("character-thumbnail-clear", "清除缩略图", p, false)
                                        .on_press(|s: &mut State| s.character_thumbnail = None)
                                } else {
                                    el()
                                }),
                        ),
                ),
        );
    let field_box = |label_text: &'static str, field: El| -> El {
        col()
            .grow(1.0)
            .min_w(180.0)
            .gap(3.0)
            .child(label(label_text, p))
            .child(field)
    };
    editor = editor
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(field_box(
                    "角色名",
                    text_field(&s.character_name, "character-name", "角色名", p)
                        .on_edit(|s: &mut State| &mut s.character_name),
                ))
                .child(field_box(
                    "服装",
                    text_field(&s.character_wardrobe, "character-wardrobe", "服装", p)
                        .on_edit(|s: &mut State| &mut s.character_wardrobe),
                )),
        )
        .child(field_box(
            "外貌",
            text_field(&s.character_appearance, "character-appearance", "外貌", p)
                .on_edit(|s: &mut State| &mut s.character_appearance),
        ))
        .child(field_box(
            "一致性约束",
            text_field(
                &s.character_consistency,
                "character-consistency",
                "一致性约束",
                p,
            )
            .on_edit(|s: &mut State| &mut s.character_consistency),
        ))
        .child(field_box(
            "负面提示",
            text_field(&s.character_negative, "character-negative", "负面提示", p)
                .on_edit(|s: &mut State| &mut s.character_negative),
        ))
        .child(
            inset_card(p)
                .key("character-turnaround-editor")
                .child(label("三视图绑定（正面 / 侧面 / 背面）", p))
                .child(muted(
                    "打开素材选择弹窗绑定当前工程的图片；三个槽位不会重复。",
                    p,
                ))
                .child({
                    let mut views = row().w_full().gap(6.0).items_start().flex_wrap();
                    for (slot, name) in ["正面", "侧面", "背面"].into_iter().enumerate() {
                        let current = s
                            .character_turnaround
                            .get(slot)
                            .cloned()
                            .unwrap_or_default();
                        let mut slot_box = col().w(250.0).gap(4.0).child(label(name, p));
                        slot_box = slot_box.child(
                            button(
                                format!("character-turnaround-{slot}"),
                                if current.is_empty() {
                                    format!("{name}：未选择")
                                } else {
                                    format!("{name}：{}", asset_label(s, &current))
                                },
                                p,
                                !current.is_empty(),
                            )
                            .disabled(s.assets.iter().all(|asset| asset.kind != "image"))
                            .on_press(move |s: &mut State| {
                                s.open_resource_picker(ResourcePickerTarget::CharacterTurnaround(
                                    slot,
                                ));
                            }),
                        );
                        if !current.is_empty() {
                            slot_box = slot_box.child(
                                button(
                                    format!("character-turnaround-clear-{slot}"),
                                    "清除该视图",
                                    p,
                                    false,
                                )
                                .on_press(move |s: &mut State| {
                                    if let Some(value) = s.character_turnaround.get_mut(slot) {
                                        value.clear();
                                    }
                                }),
                            );
                        }
                        views = views.child(slot_box);
                    }
                    views
                }),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .child(
                    purple_button("character-save-global", "保存到全局", p)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.save_character("global")),
                )
                .child(
                    button("character-save-project", "保存到项目", p, false)
                        .disabled(s.project_id.is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.save_character("project")),
                )
                .child(
                    button("character-cancel", "取消", p, false)
                        .on_press(|s: &mut State| s.character_editor_open = false),
                ),
        );
    if let Some(message) = &s.character_message {
        editor = editor.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("不能") || message.contains("只读") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    let box_col = col()
        .key("character-dialog-box")
        .w(920.0)
        .h(760.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(
                    selected_character
                        .as_ref()
                        .map(|card| format!("角色卡 · {}", card.name))
                        .unwrap_or_else(|| "角色卡 · 新建".into()),
                    p,
                ))
                .child(muted(
                    if builtin_selected {
                        "内置只读 · 保存为自定义副本"
                    } else {
                        "悬浮编辑"
                    },
                    p,
                ))
                .child(el().grow(1.0))
                .child(
                    button("character-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.character_editor_open = false),
                ),
        )
        .child(editor);
    dialog_shell(box_col)
}

fn config_styles(s: &State, p: &Palette) -> El {
    let show_global = s.library_global || s.project_id.is_none();
    let rows: &[serde_json::Value] = if show_global {
        &s.global_styles
    } else {
        &s.styles
    };
    let mut styles_panel = panel(p).child(section_title(
        "风格卡",
        Some(format!("{} 张", rows.len())),
        p,
    ));
    styles_panel = styles_panel.child(library_scope_bar(
        s,
        p,
        s.global_styles.len(),
        s.styles.len(),
        false,
    ));
    styles_panel = styles_panel.child(muted(
        "风格卡分全局与工程；项目自动继承全局风格。内置项编辑后保存为自定义副本。",
        p,
    ));
    styles_panel = styles_panel.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                button("style-new", "新建风格卡", p, false).on_press(|s: &mut State| s.new_style()),
            )
            .child(muted("保存时可选择全局或当前工程。", p)),
    );
    if rows.is_empty() {
        styles_panel = styles_panel.child(muted(
            if show_global {
                "没有全局风格卡。"
            } else {
                "当前工程还没有自定义风格卡。"
            },
            p,
        ));
    }
    let mut style_grid = row().w_full().gap(8.0).items_start().flex_wrap();
    for style in rows {
        let id = style
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let name = style
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("风格卡")
            .to_string();
        let family = style
            .get("family")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let summary = style
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let builtin = style
            .get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readonly = style
            .get("readonly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scope = style
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or(if show_global { "global" } else { "project" });
        let global_card = builtin || readonly || scope == "global";
        let preview_key = style_preview_key(style);
        let pixels = preview_key.as_deref().and_then(|key| s.thumbnail(key));
        let mut head_info = col().grow(1.0).min_w(0.0).gap(4.0).child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(
                    text(name)
                        .font(theme::TITLE)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(builtin.then(|| badge("内置", p.ok, p)).unwrap_or(el())),
        );
        let mut tag_line = row().w_full().gap(4.0).flex_wrap();
        if !family.is_empty() {
            tag_line = tag_line.child(badge(style_family_label(&family), p.accent_alt, p));
        }
        tag_line = tag_line.child(badge(
            if global_card { "全局" } else { "工程" },
            if global_card { p.accent_alt } else { p.accent },
            p,
        ));
        head_info = head_info.child(tag_line);
        if !summary.is_empty() {
            head_info = head_info.child(muted(summary, p).wrap());
        }
        let mut card = inset_card(p)
            .key(format!("style-card-{}", id))
            .w(350.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_start()
                    .child(preview_thumb(
                        pixels,
                        format!("style-card-thumb-{id}"),
                        "暂无真实缩略图",
                        96.0,
                        120.0,
                        p,
                    ))
                    .child(head_info),
            );
        let mut actions = row().w_full().gap(5.0).center_y();
        let edit_id = id.clone();
        actions = actions.child(
            button(
                format!("style-edit-{}", id),
                "编辑",
                p,
                s.style_selected.as_deref() == Some(id.as_str()),
            )
            .on_press(move |s: &mut State| s.edit_style(&edit_id)),
        );
        if !builtin && !readonly {
            let delete_id = id.clone();
            actions = actions.child(
                danger_button(format!("style-delete-{}", id), "删除", p)
                    .disabled(s.action_pending)
                    .on_press(move |s: &mut State| {
                        s.style_selected = Some(delete_id.clone());
                        s.delete_style();
                    }),
            );
        }
        actions = actions.child(el().grow(1.0));
        card = card.child(actions);
        style_grid = style_grid.child(card);
    }
    if !rows.is_empty() {
        styles_panel = styles_panel.child(style_grid);
    }
    if let Some(message) = &s.style_message {
        styles_panel = styles_panel.child(text(message.clone()).font(theme::LABEL).color(p.muted));
    }
    col().w_full().gap(8.0).child(styles_panel)
}

fn style_model_options(s: &State, kind: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(catalog) = &s.provider_catalog {
        for provider in &catalog.providers {
            for model in &provider.models {
                if model.model_type != kind || model.needs_review {
                    continue;
                }
                let value = format!("{}:{}", provider.id, model.id);
                if out.iter().any(|(item, _)| item == &value) {
                    continue;
                }
                out.push((value, format!("{} · {}", provider.name, model.id)));
            }
        }
    }
    out
}

fn style_model_order_editor(
    p: &Palette,
    prefix: &str,
    title: &str,
    is_image: bool,
    values: &[String],
    options: &[(String, String)],
    defaults: Vec<String>,
) -> El {
    let defaults_for_button = defaults.clone();
    let mut editor = col().w_full().gap(5.0).child(
        row()
            .w_full()
            .center_y()
            .gap(6.0)
            .child(text(title).font(theme::TITLE).color(p.text).grow(1.0))
            .child(
                button(format!("{prefix}-default"), "家族默认", p, false).on_press(
                    move |s: &mut State| {
                        if is_image {
                            s.style_image_models = defaults_for_button.clone();
                        } else {
                            s.style_video_models = defaults_for_button.clone();
                        }
                    },
                ),
            ),
    );
    let mut add_row = row().w_full().gap(5.0).flex_wrap();
    let mut has_add = false;
    for (option_index, (value, label)) in options.iter().enumerate() {
        if values.iter().any(|selected| selected == value) {
            continue;
        }
        has_add = true;
        let add_value = value.clone();
        add_row = add_row.child(
            button(
                format!("{prefix}-add-{option_index}"),
                label.clone(),
                p,
                false,
            )
            .on_press(move |s: &mut State| {
                let target = if is_image {
                    &mut s.style_image_models
                } else {
                    &mut s.style_video_models
                };
                if !target.iter().any(|item| item == &add_value) {
                    target.push(add_value.clone());
                }
            }),
        );
    }
    if has_add {
        editor = editor.child(add_row);
    }

    let mut order = col().w_full().gap(4.0);
    for (index, value) in values.iter().enumerate() {
        let label = options
            .iter()
            .find(|(item, _)| item == value)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| value.clone());
        let up_index = index;
        let down_index = index;
        let remove_index = index;
        order = order.child(
            row()
                .w_full()
                .center_y()
                .gap(4.0)
                .child(
                    text(format!("{}", index + 1))
                        .font(theme::LABEL)
                        .color(p.muted),
                )
                .child(
                    text(label)
                        .font(theme::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    button(format!("{prefix}-up-{index}"), "↑", p, false)
                        .disabled(index == 0)
                        .on_press(move |s: &mut State| {
                            let target = if is_image {
                                &mut s.style_image_models
                            } else {
                                &mut s.style_video_models
                            };
                            if up_index > 0 && up_index < target.len() {
                                target.swap(up_index, up_index - 1);
                            }
                        }),
                )
                .child(
                    button(format!("{prefix}-down-{index}"), "↓", p, false)
                        .disabled(index + 1 >= values.len())
                        .on_press(move |s: &mut State| {
                            let target = if is_image {
                                &mut s.style_image_models
                            } else {
                                &mut s.style_video_models
                            };
                            if down_index + 1 < target.len() {
                                target.swap(down_index, down_index + 1);
                            }
                        }),
                )
                .child(
                    danger_button(format!("{prefix}-remove-{index}"), "×", p).on_press(
                        move |s: &mut State| {
                            let target = if is_image {
                                &mut s.style_image_models
                            } else {
                                &mut s.style_video_models
                            };
                            if remove_index < target.len() {
                                target.remove(remove_index);
                            }
                        },
                    ),
                ),
        );
    }
    editor.child(order)
}

fn style_dialog(s: &State, p: &Palette) -> El {
    let selected_style = s.style_selected.as_deref().and_then(|id| s.find_style(id));
    let builtin_selected = selected_style.as_ref().is_some_and(|card| {
        card.get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || card
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false)
    });
    let editable = selected_style.is_some() && !builtin_selected;
    let preview_key = s
        .style_thumbnail
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| selected_style.as_ref().and_then(style_preview_key));
    let pixels = preview_key.as_deref().and_then(|key| s.thumbnail(key));
    let field_box = |label_text: &'static str, field: El| -> El {
        col()
            .grow(1.0)
            .min_w(180.0)
            .gap(3.0)
            .child(label(label_text, p))
            .child(field)
    };
    let image_model_options = style_model_options(s, "image");
    let video_model_options = style_model_options(s, "video");
    let image_defaults = default_style_image_models(&s.style_family);
    let video_defaults = default_style_video_models(&s.style_family);
    let mut body = scroll_col()
        .key("style-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(muted(
            if builtin_selected {
                "内置风格卡不可原地修改；填写后点保存会创建自定义全局/工程风格卡。"
            } else {
                "画风、画幅、材质、文字策略、色板、字体、运动参数统一在这里编辑。"
            },
            p,
        ))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .flex_wrap()
                .child(preview_thumb(
                    pixels,
                    "style-dialog-thumb",
                    "暂无真实缩略图",
                    220.0,
                    140.0,
                    p,
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(260.0)
                        .gap(6.0)
                        .child(muted(
                            "卡片缩略图优先使用工程内真实图片；未指定时使用后端生成过的风格帧。",
                            p,
                        ))
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .center_y()
                                .flex_wrap()
                                .child(
                                    button(
                                        "style-thumbnail-select",
                                        s.style_thumbnail
                                            .as_deref()
                                            .map(|id| format!("缩略图：{}", asset_label(s, id)))
                                            .unwrap_or_else(|| "缩略图：使用真实风格帧".into()),
                                        p,
                                        s.style_thumbnail.is_some(),
                                    )
                                    .disabled(s.assets.iter().all(|asset| asset.kind != "image"))
                                    .on_press(
                                        |s: &mut State| {
                                            s.open_resource_picker(
                                                ResourcePickerTarget::StyleThumbnail,
                                            );
                                        },
                                    ),
                                )
                                .child(if s.style_thumbnail.is_some() {
                                    button("style-thumbnail-clear", "清除缩略图", p, false)
                                        .on_press(|s: &mut State| s.style_thumbnail = None)
                                } else {
                                    el()
                                }),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(field_box(
                    "名称",
                    text_field(&s.style_name, "style-name", "风格卡名称", p)
                        .on_edit(|s: &mut State| &mut s.style_name),
                ))
                .child(field_box(
                    "英文名",
                    text_field(&s.style_en, "style-en", "英文名", p)
                        .on_edit(|s: &mut State| &mut s.style_en),
                ))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(260.0)
                        .gap(3.0)
                        .child(label("风格家族", p))
                        .child({
                            let mut picker = row().w_full().gap(4.0).flex_wrap();
                            for (code, family_label) in STYLE_FAMILIES {
                                let selected = s.style_family == code;
                                picker = picker.child(
                                    button(
                                        format!("style-family-{code}"),
                                        family_label,
                                        p,
                                        selected,
                                    )
                                    .on_press(
                                        move |s: &mut State| {
                                            let old_family = s.style_family.clone();
                                            let image_was_default = s.style_image_models
                                                == default_style_image_models(&old_family);
                                            let video_was_default = s.style_video_models
                                                == default_style_video_models(&old_family);
                                            s.style_family = code.to_string();
                                            if image_was_default {
                                                s.style_image_models =
                                                    default_style_image_models(code);
                                            }
                                            if video_was_default {
                                                s.style_video_models =
                                                    default_style_video_models(code);
                                            }
                                        },
                                    ),
                                );
                            }
                            picker
                        }),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .flex_wrap()
                .child(col().grow(1.0).min_w(300.0).child(style_model_order_editor(
                    p,
                    "style-image-model",
                    "生图模型次序",
                    true,
                    &s.style_image_models,
                    &image_model_options,
                    image_defaults,
                )))
                .child(col().grow(1.0).min_w(300.0).child(style_model_order_editor(
                    p,
                    "style-video-model",
                    "生视频模型次序",
                    false,
                    &s.style_video_models,
                    &video_model_options,
                    video_defaults,
                ))),
        )
        .child(field_box(
            "摘要",
            text_field(&s.style_summary, "style-summary", "一句话摘要", p)
                .on_edit(|s: &mut State| &mut s.style_summary),
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_start()
                .flex_wrap()
                .child(field_box(
                    "图片提示词",
                    area_field(
                        &s.style_image_prompt,
                        "style-image-prompt",
                        "图片提示词",
                        62.0,
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.style_image_prompt),
                ))
                .child(field_box(
                    "视频提示词",
                    area_field(
                        &s.style_video_prompt,
                        "style-video-prompt",
                        "视频提示词",
                        62.0,
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.style_video_prompt),
                )),
        )
        .child(field_box(
            "负面提示",
            text_field(&s.style_negative, "style-negative", "负面提示", p)
                .on_edit(|s: &mut State| &mut s.style_negative),
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .items_start()
                .child(field_box(
                    "适用场景（逗号分隔）",
                    text_field(&s.style_use_for, "style-use-for", "短剧, 广告", p)
                        .on_edit(|s: &mut State| &mut s.style_use_for),
                ))
                .child(field_box(
                    "画幅（逗号分隔）",
                    text_field(&s.style_aspect, "style-aspect", "16:9, 9:16", p)
                        .on_edit(|s: &mut State| &mut s.style_aspect),
                )),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .items_start()
                .child(field_box(
                    "材质质感",
                    text_field(&s.style_texture, "style-texture", "胶片颗粒", p)
                        .on_edit(|s: &mut State| &mut s.style_texture),
                ))
                .child(field_box(
                    "文字策略",
                    text_field(&s.style_text_policy, "style-text-policy", "大字幕", p)
                        .on_edit(|s: &mut State| &mut s.style_text_policy),
                ))
                .child(field_box(
                    "检查项（逗号分隔）",
                    text_field(&s.style_checks, "style-checks", "人物一致, 安全区", p)
                        .on_edit(|s: &mut State| &mut s.style_checks),
                )),
        )
        .child(
            inset_card(p)
                .key("style-palette-fields")
                .child(label("色板", p))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .items_start()
                        .child(field_box(
                            "背景色",
                            text_field(&s.style_palette_bg, "style-palette-bg", "#0B1320", p)
                                .on_edit(|s: &mut State| &mut s.style_palette_bg),
                        ))
                        .child(field_box(
                            "文字色",
                            text_field(&s.style_palette_ink, "style-palette-ink", "#F5F5F5", p)
                                .on_edit(|s: &mut State| &mut s.style_palette_ink),
                        ))
                        .child(field_box(
                            "强调色",
                            text_field(
                                &s.style_palette_accent,
                                "style-palette-accent",
                                "#6EA8FE",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_palette_accent),
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .items_start()
                        .child(field_box(
                            "补充色板（逗号分隔）",
                            text_field(
                                &s.style_palette_extra,
                                "style-palette-extra",
                                "#FF7A59, #111827",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_palette_extra),
                        ))
                        .child(field_box(
                            "调色说明（逗号分隔）",
                            text_field(
                                &s.style_palette_grade,
                                "style-palette-grade",
                                "高对比, 青橙",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_palette_grade),
                        )),
                ),
        )
        .child(
            inset_card(p)
                .key("style-font-fields")
                .child(label("字体", p))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .child(field_box(
                            "标题字体",
                            text_field(&s.style_font_title, "style-font-title", "标题字体", p)
                                .on_edit(|s: &mut State| &mut s.style_font_title),
                        ))
                        .child(field_box(
                            "正文字体",
                            text_field(&s.style_font_body, "style-font-body", "正文字体", p)
                                .on_edit(|s: &mut State| &mut s.style_font_body),
                        ))
                        .child(field_box(
                            "等宽字体",
                            text_field(&s.style_font_mono, "style-font-mono", "等宽字体", p)
                                .on_edit(|s: &mut State| &mut s.style_font_mono),
                        )),
                ),
        )
        .child(
            inset_card(p)
                .key("style-motion-fields")
                .child(label("运动参数", p))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .items_start()
                        .child(field_box(
                            "BPM",
                            text_field(&s.style_motion_bpm, "style-motion-bpm", "120", p)
                                .on_edit(|s: &mut State| &mut s.style_motion_bpm),
                        ))
                        .child(field_box(
                            "切镜帧数",
                            text_field(
                                &s.style_motion_cut_frames,
                                "style-motion-cut-frames",
                                "24",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_motion_cut_frames),
                        ))
                        .child(field_box(
                            "缓动",
                            text_field(
                                &s.style_motion_easing,
                                "style-motion-easing",
                                "ease-in-out",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_motion_easing),
                        )),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .items_start()
                        .child(field_box(
                            "运镜",
                            text_field(
                                &s.style_motion_camera,
                                "style-motion-camera",
                                "推拉摇移",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_motion_camera),
                        ))
                        .child(field_box(
                            "转场",
                            text_field(
                                &s.style_motion_transition,
                                "style-motion-transition",
                                "硬切 / 叠化",
                                p,
                            )
                            .on_edit(|s: &mut State| &mut s.style_motion_transition),
                        )),
                ),
        );
    if let Some(message) = &s.style_message {
        body = body.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("不能") || message.contains("只读") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    body = body.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .flex_wrap()
            .child(
                purple_button("style-save-global", "保存到全局", p)
                    .disabled(s.action_pending)
                    .on_press(|s: &mut State| s.save_style("global")),
            )
            .child(
                button("style-save-project", "保存到项目", p, false)
                    .disabled(s.project_id.is_none() || s.action_pending)
                    .on_press(|s: &mut State| s.save_style("project")),
            )
            .child(
                button("style-cancel", "取消", p, false)
                    .on_press(|s: &mut State| s.style_editor_open = false),
            )
            .child(el().grow(1.0)),
    );
    if editable {
        body = body.child(
            danger_button("style-delete-dialog", "删除这张风格卡", p)
                .disabled(s.action_pending)
                .on_press(|s: &mut State| s.delete_style()),
        );
    }
    let box_col = col()
        .key("style-dialog-box")
        .w(940.0)
        .h(780.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(
                    selected_style
                        .as_ref()
                        .and_then(|card| card.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("新建风格卡"),
                    p,
                ))
                .child(muted(
                    if builtin_selected {
                        "内置只读 · 保存为自定义"
                    } else {
                        "悬浮编辑"
                    },
                    p,
                ))
                .child(el().grow(1.0))
                .child(
                    button("style-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.style_editor_open = false),
                ),
        )
        .child(body);
    dialog_shell(box_col)
}

fn config_effects(s: &State, p: &Palette) -> El {
    let show_global = s.library_global || s.project_id.is_none();
    let rows: &[serde_json::Value] = if show_global {
        &s.global_effects
    } else {
        &s.effects
    };
    let mut effects_panel = panel(p).child(section_title(
        "特效模板",
        Some(format!("{} 个", rows.len())),
        p,
    ));
    effects_panel = effects_panel.child(library_scope_bar(
        s,
        p,
        s.global_effects.len(),
        s.effects.len(),
        false,
    ));
    effects_panel = effects_panel.child(muted(
        "特效模板分全局与工程；项目自动继承全局模板。内置项编辑后保存为自定义副本。",
        p,
    ));
    effects_panel = effects_panel.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                button("effect-new", "新建特效模板", p, false)
                    .on_press(|s: &mut State| s.new_effect()),
            )
            .child(muted("保存时可选择全局或当前工程。", p)),
    );
    if rows.is_empty() {
        effects_panel = effects_panel.child(muted(
            if show_global {
                "没有全局特效模板。"
            } else {
                "当前工程还没有自定义特效模板。"
            },
            p,
        ));
    }
    for effect in rows {
        let id = effect
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let name = effect
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("特效模板")
            .to_string();
        let category = effect
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let summary = effect
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let prompt = effect
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let builtin = effect
            .get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readonly = effect
            .get("readonly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scope = effect
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or(if show_global { "global" } else { "project" });
        let global_card = builtin || readonly || scope == "global";
        let mut head = row().w_full().center_y().gap(6.0).child(
            text(name)
                .font(theme::TITLE)
                .color(p.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
        if !category.is_empty() {
            head = head.child(badge(category, p.accent_alt, p));
        }
        head = head.child(badge(
            if global_card { "全局" } else { "工程" },
            if global_card { p.accent_alt } else { p.accent },
            p,
        ));
        if builtin {
            head = head.child(badge("内置", p.ok, p));
        }
        let edit_id = id.clone();
        head = head.child(
            button(
                format!("effect-edit-{}", id),
                "编辑",
                p,
                s.effect_selected.as_deref() == Some(id.as_str()),
            )
            .on_press(move |s: &mut State| s.edit_effect(&edit_id)),
        );
        if !builtin && !readonly {
            let delete_id = id.clone();
            head = head.child(
                danger_button(format!("effect-delete-{}", id), "删除", p)
                    .disabled(s.action_pending)
                    .on_press(move |s: &mut State| {
                        s.effect_selected = Some(delete_id.clone());
                        s.delete_effect();
                    }),
            );
        }
        let mut card = inset_card(p).key(format!("effect-card-{}", id)).child(head);
        if !summary.is_empty() {
            card = card.child(muted(summary, p).wrap());
        }
        if !prompt.is_empty() {
            card = card.child(text(prompt).font(theme::small()).color(p.muted).wrap());
        }
        let tags: Vec<String> = effect
            .get("tags")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if !tags.is_empty() {
            let mut tag_row = row().w_full().gap(4.0).flex_wrap();
            for tag in tags {
                tag_row = tag_row.child(badge(tag, p.muted, p));
            }
            card = card.child(tag_row);
        }
        effects_panel = effects_panel.child(card);
    }
    if let Some(message) = &s.effect_message {
        effects_panel = effects_panel.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("不能") || message.contains("只读") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    return col().w_full().gap(8.0).child(effects_panel);
}

fn effect_dialog(s: &State, p: &Palette) -> El {
    let selected_effect = s
        .effect_selected
        .as_deref()
        .and_then(|id| s.find_effect(id));
    let builtin_selected = selected_effect.as_ref().is_some_and(|effect| {
        effect
            .get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || effect
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false)
    });
    let field_box = |label_text: &'static str, field: El| -> El {
        col()
            .grow(1.0)
            .min_w(180.0)
            .gap(3.0)
            .child(label(label_text, p))
            .child(field)
    };
    let mut editor = scroll_col()
        .key("effect-dialog-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(section_title(
            "特效模板编辑",
            selected_effect.as_ref().map(|effect| {
                format!(
                    "{}{}",
                    effect
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("特效模板"),
                    if builtin_selected {
                        " · 内置只读，保存为自定义"
                    } else {
                        ""
                    }
                )
            }),
            p,
        ));
    editor = editor.child(muted(
        if builtin_selected {
            "内置特效模板不可原地修改；填写后点保存会创建自定义全局/工程模板。"
        } else {
            "可编辑字段并选择保存到全局或当前工程。"
        },
        p,
    ));
    editor = editor
        .child(
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .child(field_box(
                    "名称",
                    text_field(&s.effect_name, "effect-name", "模板名称", p)
                        .on_edit(|s: &mut State| &mut s.effect_name),
                ))
                .child(field_box(
                    "分类",
                    text_field(&s.effect_category, "effect-category", "transition", p)
                        .on_edit(|s: &mut State| &mut s.effect_category),
                ))
                .child(field_box(
                    "标签（逗号分隔）",
                    text_field(&s.effect_tags, "effect-tags", "转场, 强调", p)
                        .on_edit(|s: &mut State| &mut s.effect_tags),
                )),
        )
        .child(field_box(
            "摘要",
            text_field(&s.effect_summary, "effect-summary", "一句话摘要", p)
                .on_edit(|s: &mut State| &mut s.effect_summary),
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_start()
                .flex_wrap()
                .child(field_box(
                    "提示词",
                    area_field(&s.effect_prompt, "effect-prompt", "特效提示词", 62.0, p)
                        .on_edit(|s: &mut State| &mut s.effect_prompt),
                ))
                .child(field_box(
                    "参数 JSON",
                    area_field(
                        &s.effect_params,
                        "effect-params",
                        "{\"duration_ms\":400}",
                        62.0,
                        p,
                    )
                    .on_edit(|s: &mut State| &mut s.effect_params),
                )),
        )
        .child(field_box(
            "负面提示",
            text_field(&s.effect_negative, "effect-negative", "负面提示", p)
                .on_edit(|s: &mut State| &mut s.effect_negative),
        ))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .flex_wrap()
                .child(
                    purple_button("effect-save-global", "保存到全局", p)
                        .disabled(s.action_pending)
                        .on_press(|s: &mut State| s.save_effect("global")),
                )
                .child(
                    button("effect-save-project", "保存到项目", p, false)
                        .disabled(s.project_id.is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.save_effect("project")),
                )
                .child(
                    button("effect-cancel", "取消", p, false)
                        .on_press(|s: &mut State| s.effect_editor_open = false),
                ),
        );
    if let Some(message) = &s.effect_message {
        editor = editor.child(copy_text(message.clone()).font(theme::LABEL).color(
            if message.contains("不能") || message.contains("非法") {
                p.danger
            } else {
                p.muted
            },
        ));
    }
    let box_col = col()
        .key("effect-dialog-box")
        .w(860.0)
        .h(680.0)
        .padding(14.0)
        .gap(9.0)
        .radius(12.0)
        .fill(p.card)
        .border(1.0, p.accent_alt.alpha(0.65))
        .shadow(4.0, 18.0, p.shadow_alt)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(title(
                    selected_effect
                        .as_ref()
                        .and_then(|effect| effect.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("新建特效模板"),
                    p,
                ))
                .child(muted(
                    if builtin_selected {
                        "内置只读 · 保存为自定义副本"
                    } else {
                        "悬浮编辑"
                    },
                    p,
                ))
                .child(el().grow(1.0))
                .child(
                    button("effect-close", "关闭", p, false)
                        .on_press(|s: &mut State| s.effect_editor_open = false),
                ),
        )
        .child(editor);
    dialog_shell(box_col)
}
