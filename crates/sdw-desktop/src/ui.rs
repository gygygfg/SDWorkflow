//! Rune 原生桌面界面：V1 色板 + 紫色副强调 + 圆角卡片。
//!
//! 所有工作台直接读 `sdwd --service` 的 `/api/v1`，不经过 WebView。
//! 布局复用 V1 的外壳：顶栏（品牌/工程/工作台）→ 左栏 + 主区 + 右侧 Agent → 状态栏。

use rune::{
    Color, Cursor, Cx, El, Family, LineCap, Phase, ScrollSpec, Shape, SurfaceFit, TextEdit, TextStyle,
    canvas_with, col, el, row, text, text_input,
};
use rune_kit_core::{ScrollBar, ScrollBarStyle};
use serde_json::Value;

use crate::api::Action;
use crate::app::{
    ASSET_KINDS, ConfigCat, EditorView, JOB_FILTERS, PHOTO_BRUSHES, PHOTO_COLORS,
    PHOTO_TEXT_SIZES, PHOTO_TOOLS, PROMPT_LANGUAGES, PROMPT_PROVIDERS, PhotoTool, QUALITY_FILTERS,
    REVIEW_FILTERS, SOURCE_KINDS, State, Tab, TimelineDrag, TimelineDragMode, TimelineTool,
};
use crate::model::*;
use crate::photo::Adjust;
use crate::theme::{self, Palette, palette};
use crate::{scene3d, timeline, workflow};

const AGENT_WIDTH: f32 = 312.0;
const SIDEBAR_WIDTH: f32 = 236.0;

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

fn brand_icon_style() -> TextStyle {
    TextStyle::new(11.5, 700.0).family(Family::Named(
        "SimHei, Heiti SC, Microsoft YaHei, Noto Sans CJK SC",
    ))
}

fn brand_word_style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).tracking(0.2)
}

fn scroll_col() -> El {
    col().scroll(ScrollSpec { stick_bottom: false })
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
    let fill = if primary { p.accent.alpha(0.18) } else { p.panel2 };
    let border = if primary { p.accent } else { p.border };
    let ink = if primary { p.text } else { p.text };
    el()
        .key(key)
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
        .hover_fill(if primary { p.accent.alpha(0.28) } else { p.hover })
        .press_fill(p.press)
        .child(text(label).font(theme::LABEL).color(ink))
}

fn purple_button(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    let key = key.into();
    let label = label.into();
    el()
        .key(key)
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
        .child(text(label).font(theme::LABEL).color(c(0xf2, 0xed, 0xff)))
}

fn danger_button(key: impl Into<String>, label: impl Into<String>, p: &Palette) -> El {
    let key = key.into();
    let label = label.into();
    el()
        .key(key)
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
        .child(text(label).font(theme::LABEL).color(p.danger))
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
        | "ready" => p.ok,
        "warn" | "rework" | "pending" | "queued" | "running" | "unchecked" => p.warn,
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

fn sidebar_box(p: &Palette) -> El {
    col()
        .w(SIDEBAR_WIDTH)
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
    if id.len() > 8 { id[..8].to_string() } else { id.to_string() }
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
pub fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let p = palette();
    let top = topbar(s, &p);
    let project_bar = if s.project_menu_open {
        Some(project_menu(s, &p))
    } else {
        None
    };
    let parts = desk(s, &p);
    let sidebar = parts.sidebar.key(format!("desk-sidebar-{}", s.tab.id()));
    let main = parts.main;
    let body = row()
        .key("root-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg)
        .child(sidebar)
        .child(main)
        .child(agent_dock(s, &p));
    let mut root = col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(top);
    if let Some(bar) = project_bar {
        root = root.child(bar);
    }
    let mut root = root
        .child(body)
        .child(statusbar(s, &p))
        .clip_rounded(0.0);
    if s.adobe_dialog_open {
        root = root.child(adobe_dialog(s, &p).key("adobe-dialog"));
    }
    root
}

pub struct DeskParts {
    pub sidebar: El,
    pub main: El,
}

/// 统一给主区挂 key；可滚动主区在 key 之外追加常显滚动条，key 仍留在滚动视口上。
fn desk_parts(
    s: &State,
    p: &Palette,
    sidebar: El,
    main: El,
    scrollable: bool,
) -> DeskParts {
    let main = main.key(format!("desk-main-{}", s.tab.id()));
    let main = if scrollable { with_scroll_bar(main, p) } else { main };
    DeskParts { sidebar, main }
}

// ================================================================
// 顶栏 / 品牌 / 工作台
// ================================================================
fn brand(p: &Palette) -> El {
    let icon_style = brand_icon_style();
    let icon = col()
        .size(30.0, 30.0)
        .center()
        .radius(8.0)
        .fill(c(0x11, 0x14, 0x1c))
        .border(1.0, p.border)
        .shadow(1.0, 3.0, p.shadow)
        .child(
            row()
                .gap(0.0)
                .center_y()
                .child(text("S").font(icon_style).color(p.accent))
                .child(text("D").font(icon_style).color(p.accent_alt_strong)),
        );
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
        .gap(9.0)
        .center_y()
        .child(icon)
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
        .border(1.0, if s.project_menu_open { p.accent } else { p.border })
        .hover_fill(p.hover)
        .on_press(|s: &mut State| s.project_menu_open = !s.project_menu_open)
        .child(
            row()
                .center_y()
                .gap(5.0)
                .child(muted("工程", p))
                .child(text(format!("{project} ▾")).font(theme::LABEL).color(p.text)),
        );
    let manage = button("manage-projects", "管理", p, false)
        .on_press(|s: &mut State| s.set_tab(Tab::Files));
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
    let health_badge = badge(
        health_text,
        if healthy { p.ok } else { p.danger },
        p,
    )
    .key("stage-badge");

    let mut nav = row().gap(3.0).center_y();
    for tab in Tab::ALL {
        let active = s.tab == tab;
        let color = if active { p.text } else { p.muted };
        let fill = if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT };
        let border = if active { p.accent.alpha(0.7) } else { Color::TRANSPARENT };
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

    let agent_label = if s.agent_collapsed { "Agent ›" } else { "Agent ‹" };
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
        .on_press(|s: &mut State| s.agent_collapsed = !s.agent_collapsed)
        .child(text(agent_label).font(theme::LABEL).color(p.accent_alt_strong));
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
        .h(54.0)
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
    let mut list = row()
        .gap(6.0)
        .center_y()
        .scroll_x()
        .grow(1.0)
        .min_w(0.0);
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
            .fill(if active { p.accent.alpha(0.18) } else { p.panel2 })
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
    let mut bar = row()
        .key("statusbar")
        .w_full()
        .h(27.0)
        .px(12.0)
        .gap(14.0)
        .center_y()
        .fill(p.panel)
        .border(1.0, p.border)
        .child(
            row()
                .gap(5.0)
                .center_y()
                .child(dot)
                .child(text(if healthy { "服务在线" } else { "服务离线" }).font(theme::small()).color(if healthy { p.ok } else { p.danger })),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(muted("工程", p))
                .child(text(format!("{}", s.projects.len())).font(theme::small()).color(p.text)),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(muted("等待", p))
                .child(text(format!("{}", s.queued_jobs())).font(theme::small()).color(p.text))
                .child(muted("· 正在工作", p))
                .child(text(format!("{}", s.running_jobs())).font(theme::small()).color(p.text)),
        )
        .child(
            row()
                .gap(4.0)
                .center_y()
                .child(muted("当前", p))
                .child(text(project).font(theme::small()).color(p.text)),
        );
    if let Some(err) = &s.action_error {
        bar = bar.child(text(err.clone()).font(theme::small()).color(p.danger).truncate());
    } else if let Some(toast) = &s.toast {
        bar = bar.child(text(toast.clone()).font(theme::small()).color(p.accent_alt_strong).truncate());
    }
    bar.child(el().grow(1.0))
        .child(
            text(format!("版本 {}", if version.is_empty() { "…".into() } else { format!("v{version}") }))
                .font(theme::small())
                .color(p.muted),
        )
        .child(
            text(format!("schema {}", if schema == 0 { "…".into() } else { schema.to_string() }))
                .font(theme::small())
                .color(p.muted),
        )
        .child(text("UI Rune 原生").font(theme::small()).color(p.accent_alt_strong))
}

// ================================================================
// 右侧 Agent 栏
// ================================================================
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
                el()
                    .key("agent-rail")
                    .role("button")
                    .label("展开 Agent")
                    .focusable(true)
                    .press_on_return()
                    .cursor(Cursor::Pointer)
                    .w(26.0)
                    .py(10.0)
                    .center()
                    .radius(7.0)
                    .fill(p.panel2)
                    .border(1.0, p.accent_alt.alpha(0.45))
                    .hover_fill(c(0x2b, 0x25, 0x48))
                    .on_press(|s: &mut State| s.agent_collapsed = false)
                    .child(text("Agent").font(theme::small()).color(p.accent_alt_strong)),
            );
    }
    let session_title = s
        .agent_session_id
        .as_ref()
        .and_then(|id| s.agent_sessions.iter().find(|x| &x.id == id))
        .map(|x| x.title.clone())
        .unwrap_or_else(|| "选择或新建会话".into());
    let session_count = s.agent_sessions.len();
    let current_identity = s
        .agent_identities
        .iter()
        .find(|item| item.id == s.agent_identity);
    let identity_name = current_identity
        .map(|item| item.name.clone())
        .unwrap_or_else(|| "通用助手".into());
    let identity_help = current_identity
        .map(|item| format!("{}（点击切换）", item.summary))
        .unwrap_or_else(|| "点击切换 Agent 身份".into());
    let identity_button = el()
        .key("agent-identity")
        .role("button")
        .label(format!("切换 Agent 身份：{identity_name}"))
        .help(identity_help)
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .h(26.0)
        .grow(1.0)
        .min_w(0.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .fill(p.input)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .on_press(|s: &mut State| {
            let ids: Vec<String> = s
                .agent_identities
                .iter()
                .map(|item| item.id.clone())
                .collect();
            if ids.is_empty() {
                return;
            }
            let current = s.agent_identity.clone();
            let next = ids
                .iter()
                .position(|id| id == &current)
                .map(|index| (index + 1) % ids.len())
                .unwrap_or(0);
            let next_id = ids[next].clone();
            if let Some(session_id) = s.agent_session_id.clone() {
                s.request_action(Action::UpdateAgentSession {
                    session_id,
                    identity: next_id,
                });
            } else {
                s.agent_identity = next_id;
            }
        })
        .child(
            text(format!("身份 · {identity_name}（点击切换）"))
                .font(theme::small())
                .color(p.accent_alt_strong)
                .truncate(),
        );
    let identity_bar = row()
        .w_full()
        .px(10.0)
        .py(6.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(identity_button);
    let cycle_session = el()
        .key("agent-session-select")
        .role("button")
        .label(format!("切换 Agent 会话：{session_title}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(6.0)
        .fill(p.input)
        .border(1.0, p.border)
        .hover_fill(p.hover)
        .on_press(move |s: &mut State| {
            if s.agent_sessions.is_empty() {
                return;
            }
            let next = match &s.agent_session_id {
                Some(id) => s
                    .agent_sessions
                    .iter()
                    .position(|x| &x.id == id)
                    .map(|i| (i + 1) % s.agent_sessions.len())
                    .unwrap_or(0),
                None => 0,
            };
            s.agent_session_id = Some(s.agent_sessions[next].id.clone());
            s.agent_detail = None;
            s.start_refresh();
        })
        .child(
            text(if session_count > 1 {
                format!("{session_title} · 切换")
            } else {
                session_title.clone()
            })
            .font(theme::LABEL)
            .color(p.accent_alt_strong)
            .truncate(),
        );
    let new_session = button("agent-new-session", "＋", p, false)
        .help("新建 Agent 会话")
        .on_press(|s: &mut State| {
            let project_id = s.project_id.clone();
            let identity = Some(s.agent_identity.clone());
            s.request_action(Action::CreateAgentSession {
                project_id,
                identity,
            });
        });
    let header = row()
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(6.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(text("Agent").font(theme::TITLE).color(p.accent_alt_strong))
        .child(cycle_session)
        .child(new_session)
        .child(
            button("agent-collapse", "‹", p, false)
                .help("收起 Agent 栏")
                .on_press(|s: &mut State| s.agent_collapsed = true),
        );

    let mut messages = scroll_col()
        .key("agent-messages")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0);
    if let Some(detail) = &s.agent_detail {
        if detail.messages.is_empty() {
            let mut card = inset_card(p);
            if let Some(identity) = current_identity {
                if !identity.greeting.is_empty() {
                    card = card.child(label(&identity.greeting, p));
                }
            }
            card = card.child(label("可以直接说：", p));
            let suggestions: Vec<String> = current_identity
                .map(|identity| identity.suggestions.clone())
                .filter(|items| !items.is_empty())
                .unwrap_or_else(|| {
                    vec![
                        "列出当前工程和素材".into(),
                        "帮我为工程建一个图像作业".into(),
                        "读一下时间轴并告诉我还缺什么".into(),
                    ]
                });
            for suggestion in suggestions {
                card = card.child(muted(format!("• {suggestion}"), p));
            }
            messages = messages.child(card);
        }
        for message in &detail.messages {
            let role_label = match message.role.as_str() {
                "system" => "系统",
                "user" => "你",
                "assistant" => "助手",
                "tool" => "工具",
                _ => "消息",
            };
            let is_user = message.role == "user";
            let fill = if is_user { c(0x18, 0x16, 0x26) } else { p.card2 };
            let border = if is_user { p.accent_alt.alpha(0.55) } else { p.border };
            let role_color = if is_user { p.accent_alt_strong } else { p.accent };
            let mut card = col()
                .key(format!("agent-msg-{}", message.id))
                .w_full()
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
                        .child(text(fmt_time(message.created_at)).font(theme::small()).color(p.muted)),
                );
            if !message.content.is_empty() {
                card = card.child(
                    text(message.content.clone())
                        .font(theme::LABEL)
                        .color(p.text)
                        .wrap(),
                );
            }
            if !message.tool_calls.is_empty() {
                card = card.child(
                    muted(format!("工具调用 {}", message.tool_calls.len()), p),
                );
            }
            messages = messages.child(card);
        }
    } else if s.agent_session_id.is_some() {
        messages = messages.child(muted("加载会话…", p));
    } else {
        messages = messages.child(muted("选择或新建一个会话。", p));
    }

    let send_disabled = s.agent_session_id.is_none()
        || s.agent_input.text.trim().is_empty()
        || s.action_pending;
    let composer = col()
        .w_full()
        .padding(10.0)
        .gap(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border)
        .child(
            area_field(
                &s.agent_input,
                "agent-input",
                "输入消息，Enter 发送",
                66.0,
                p,
            )
            .on_edit(|s: &mut State| &mut s.agent_input)
            .on_submit(|s: &mut State, _| send_agent_message(s)),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .child(
                    purple_button(
                        "agent-send",
                        if s.action_pending { "思考中…" } else { "发送" },
                        p,
                    )
                    .disabled(send_disabled)
                    .on_press(|s: &mut State| send_agent_message(s)),
                ),
        );
    col()
        .key("agent-dock")
        .w(AGENT_WIDTH)
        .h_full()
        .min_h(0.0)
        .shrink()
        .fill(p.panel)
        .border(1.0, p.accent_alt.alpha(0.42))
        .shadow(2.0, 10.0, p.shadow_alt)
        .child(header)
        .child(identity_bar)
        .child(with_scroll_bar(messages, p))
        .child(composer)
}

fn send_agent_message(s: &mut State) {
    let content = s.agent_input.text.trim().to_owned();
    let Some(session_id) = s.agent_session_id.clone() else {
        return;
    };
    if content.is_empty() || s.action_pending {
        return;
    }
    s.agent_input.replace_text("");
    s.request_action(Action::SendAgentMessage {
        session_id,
        content,
    });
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
    let mut side = sidebar_box(p);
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
            text_field(&s.create_root, "new-project-root", "/tmp/sdw-projects", p)
                .on_edit(|s: &mut State| &mut s.create_root),
        )
        .child(
            button(
                "create-project",
                if s.action_pending { "创建中…" } else { "创建工程" },
                p,
                true,
            )
            .disabled(s.create_name.text.trim().is_empty() || s.action_pending)
            .on_press(|s: &mut State| {
                let name = s.create_name.text.trim().to_owned();
                let root_path = s.create_root.text.trim().to_owned();
                if name.is_empty() || root_path.is_empty() {
                    return;
                }
                s.create_name.replace_text("");
                s.request_action(Action::CreateProject { name, root_path });
            }),
        );
    side = side.child(form);
    let mut list = scroll_col().key("project-list").w_full().grow(1.0).min_h(0.0).gap(4.0);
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
            .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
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
                text(if project.status == "archived" { "已归档" } else { "进行中" })
                    .font(theme::small())
                    .color(state_color(&project.status, p)),
            );
        list = list.child(row_btn);
    }
    if s.projects.is_empty() {
        list = list.child(muted("还没有工程", p));
    }
    side = side.child(with_scroll_bar(list, p));

    let mut main = scroll_col().w_full().grow(1.0).min_w(0.0).h_full().min_h(0.0).padding(12.0).gap(8.0);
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
                        if project.status == "archived" { "已归档" } else { "进行中" },
                        state_color(&project.status, p),
                        p,
                    ))
                    .child({
                        let id = project_id.clone();
                        let next = if project.status == "archived" { "active" } else { "archived" };
                        let text_label = if project.status == "archived" { "取消归档" } else { "归档" };
                        button("archive-project", text_label, p, false)
                            .disabled(s.action_pending)
                            .on_press(move |s: &mut State| {
                                s.request_action(Action::UpdateProjectStatus {
                                    id: id.clone(),
                                    status: next.into(),
                                });
                            })
                    })
                    .child(if s.delete_confirm.as_deref() == Some(project_id.as_str()) {
                        row()
                            .key("delete-confirm-group")
                            .gap(4.0)
                            .child(
                                danger_button("delete-project-confirm", "确认删除", p).on_press(
                                    move |s: &mut State| {
                                        let id = s.project_id.clone().unwrap_or_default();
                                        s.delete_confirm = None;
                                        if !id.is_empty() {
                                            s.request_action(Action::DeleteProject { id });
                                        }
                                    },
                                ),
                            )
                            .child(
                                button("delete-project-cancel", "取消", p, false).on_press(
                                    |s: &mut State| s.delete_confirm = None,
                                ),
                            )
                    } else {
                        danger_button("delete-project", "删除", p).on_press({
                            let id = project_id.clone();
                            move |s: &mut State| s.delete_confirm = Some(id.clone())
                        })
                    }),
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
            .child(section_title("概览", Some(format!("revision {}", project.revision)), p))
            .child(stats_row),
    );

    let mut recent = panel(p).child(section_title(
        "最近素材",
        Some("点击进剪辑查看".into()),
        p,
    ));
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
                .child(text(asset.kind.clone()).font(theme::small()).color(p.accent))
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
        box_col = box_col.child(muted(format!("文件：{}", s.adobe_filename), p).truncate().key("adobe-filename"));
    }
    if let Some(err) = &s.adobe_error {
        box_col = box_col.child(
            text(err.clone()).font(theme::LABEL).color(p.danger).wrap().key("adobe-error"),
        );
    }
    if let Some(doc) = &s.adobe_document {
        let format_label = match doc.format.as_str() {
            "psd" => "Photoshop (.psd)",
            "fla" => "Animate (.fla)",
            "prproj" => "Premiere (.prproj)",
            other => other,
        };
        let mut summary = row().key("adobe-summary").w_full().gap(6.0).center_y().flex_wrap()
            .child(badge(format_label.to_string(), p.accent_alt, p))
            .child(muted(format!("{} × {}", doc.width, doc.height), p));
        if doc.fps > 0.0 {
            summary = summary.child(muted(format!("{:.2} fps", doc.fps), p));
        }
        if doc.format == "psd" {
            summary = summary.child(muted(format!("{} 个可编辑图层", doc.layer_count), p));
        }
        if doc.format == "fla" {
            summary = summary.child(muted(format!("{} 帧 · {} 库位图", doc.clips.len(), doc.bitmaps.len()), p));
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
            box_col = box_col.child(muted(
                format!(
                    "图层：{}{}；保存时用「保存为 PSD」写回真正分层 PSD。",
                    layers.join(" / "),
                    if doc.layers.len() > 6 { " …" } else { "" }
                ),
                p,
            ).wrap().key("adobe-psd-note"));
        }
        if doc.format == "prproj" && !doc.sequences.is_empty() {
            let current = doc
                .sequences
                .iter()
                .find(|seq| seq.index == s.adobe_sequence)
                .or_else(|| doc.sequences.first());
            let label = current
                .map(|s| format!("序列：{} · {} 片段 · {} 轨", s.name, s.clip_count, s.track_count))
                .unwrap_or_else(|| "选择序列".into());
            box_col = box_col.child(
                button("adobe-cycle-sequence", label, p, false).on_press(|s: &mut State| {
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
                }),
            );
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
                    text(
                        format!(
                            "已导入分支「{}」：{} 轨 / {} 片段",
                            result.branch_name, result.track_count, result.clip_count
                        ),
                    )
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
                    .child(
                        purple_button("adobe-go-editor", "去剪辑查看", p).on_press(|s: &mut State| {
                            s.adobe_dialog_open = false;
                            s.set_tab(Tab::Editor);
                        }),
                    )
                    .child(
                        button("adobe-close-result", "关闭", p, false)
                            .on_press(|s: &mut State| s.adobe_dialog_open = false),
                    ),
            );
        }
    }
    if s.adobe_document.as_ref().is_some_and(|d| d.format == "psd" && d.layer_count > 0) {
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
    el()
        .key("adobe-scrim")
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
fn pack_panel(s: &State, p: &Palette) -> El {
    let Some(project_id) = s.project_id.clone() else {
        return panel(p);
    };
    let mut list = col().w_full().gap(5.0);
    for pack in &s.packs {
        list = list.child(
            row()
                .w_full()
                .h(30.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .radius(6.0)
                .fill(p.panel2)
                .border(1.0, p.border)
                .child(text(format!("{}…", short_id(&pack.id))).font(theme::MONO).color(p.text))
                .child(muted(fmt_bytes(pack.size_bytes), p))
                .child(muted(fmt_time(pack.created_at), p))
                .child(el().grow(1.0))
                .child(muted(format!("/api/v1/packs/{}/file", pack.id), p).truncate()),
        );
    }
    if s.packs.is_empty() {
        list = list.child(muted("还没有打包记录", p));
    }
    panel(p)
        .child(section_title("工程打包", Some(format!("{}", s.packs.len())), p))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    button(
                        "create-pack",
                        if s.action_pending { "打包中…" } else { "打包工程" },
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
    let mut body = panel(p).child(section_title(
        "导出 MP4",
        Some(format!("{} 条记录", s.exports.len())),
        p,
    ));
    let actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            button(
                "create-export",
                if s.action_pending { "导出中…" } else { "导出 MP4" },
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
            button("refresh-export", "重新检查", p, false)
                .on_press(|s: &mut State| s.start_refresh()),
        )
        .child(text(format!("当前分支：{branch_name}")).font(theme::LABEL).color(p.text))
        .child(muted("时间轴图片/视频 clip → H.264 MP4", p));
    body = body.child(actions);
    if let Some(check) = &s.export_check {
        body = body.child(
            text(
                if check.ok {
                    "可以导出".to_string()
                } else {
                    format!("有 {} 个问题会阻止导出", check.blockers.len())
                },
            )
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
        for issue in &check.warnings {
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
        list = list.child(
            row()
                .w_full()
                .h(31.0)
                .px(8.0)
                .gap(8.0)
                .center_y()
                .radius(6.0)
                .fill(p.panel2)
                .border(1.0, p.border)
                .child(text(format!("{}…", short_id(&record.id))).font(theme::MONO).color(p.text))
                .child(muted(fmt_bytes(record.size_bytes), p))
                .child(muted(fmt_time(record.created_at), p))
                .child(el().grow(1.0))
                .child(
                    muted(
                        format!(
                            "分支 {} · /api/v1/exports/{}/file",
                            record
                                .branch_id
                                .as_deref()
                                .map(short_id)
                                .unwrap_or_else(|| "—".into()),
                            record.id
                        ),
                        p,
                    )
                    .truncate(),
                ),
        );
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
    let mut side = sidebar_box(p);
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
                button("asset-review-filter", format!("审阅：{review_label}"), p, false)
                    .w_full()
                    .on_press(|s: &mut State| {
                        s.asset_review = (s.asset_review + 1) % REVIEW_FILTERS.len();
                    }),
            )
            .child(
                button("asset-quality-filter", format!("体检：{quality_label}"), p, false)
                    .w_full()
                    .on_press(|s: &mut State| {
                        s.asset_quality = (s.asset_quality + 1) % QUALITY_FILTERS.len();
                    }),
            ),
    );

    let mut asset_list = scroll_col().key("asset-list").w_full().grow(1.0).min_h(0.0).gap(6.0);
    for asset in &visible {
        let id = asset.id.clone();
        let fname = asset.file_name().to_string();
        let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
        let photo_capable = asset.kind == "image" || is_psd;
        let active = s.selected_asset_id.as_deref() == Some(asset.id.as_str());
        let btn = el()
            .key(format!("asset-{}", asset.id))
            .role("button")
            .label(asset.rel_path.clone())
            .focusable(true)
            .press_on_return()
            .cursor(Cursor::Pointer)
            .w_full()
            .padding(7.0)
            .gap(5.0)
            .radius(8.0)
            .fill(if active { c(0x1b, 0x20, 0x30) } else { p.card2 })
            .border(1.0, if active { p.accent_alt } else { p.border })
            .hover_fill(c(0x1d, 0x22, 0x2d))
            .on_press(move |s: &mut State| {
                s.selected_asset_id = Some(id.clone());
                if s.editor_view == EditorView::Photo && photo_capable {
                    s.start_photo_load(id.clone(), fname.clone(), is_psd);
                }
            })
            .child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(
                        text(asset.file_name().to_string())
                            .font(theme::LABEL)
                            .color(p.text)
                            .truncate(),
                    )
                    .child(
                        muted(
                            format!("{} · {} · {}", asset.kind, asset.review_state, asset.quality),
                            p,
                        )
                        .truncate(),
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
    let project_name = s
        .project()
        .map(|pr| pr.name.clone())
        .unwrap_or_default();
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
    let mode_timeline = button("editor-mode-timeline", "剪辑 / 时间轴", p, timeline_mode)
        .on_press(|s: &mut State| {
            s.editor_view = EditorView::Timeline;
        });
    let mode_photo = button("editor-mode-photo", "P 图", p, photo_mode)
        .on_press(|s: &mut State| {
            s.editor_view = EditorView::Photo;
            let target = s.selected_asset().cloned().filter(|a| {
                a.kind == "image" || a.rel_path.to_lowercase().ends_with(".psd")
            }).or_else(|| {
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
    let mut preview = panel(p).key("editor-preview").h(250.0).shrink();
    let photo_ready = selected.is_some_and(|a| {
        s.photo_doc
            .as_ref()
            .is_some_and(|d| d.asset_id == a.id)
    });
    preview = preview.child(
        row()
            .w_full()
            .justify_between()
            .center_y()
            .gap(8.0)
            .child(
                text(
                    selected
                        .map(|a| a.file_name().to_string())
                        .unwrap_or_else(|| "预览".into()),
                )
                .font(theme::TITLE)
                .color(p.text)
                .truncate(),
            )
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(if let Some(asset) = selected {
                        let id = asset.id.clone();
                        button("editor-to-review", "去审阅", p, false).on_press(move |s: &mut State| {
                            s.review_detail_id = Some(id.clone());
                            s.set_tab(Tab::Review);
                        })
                    } else {
                        el()
                    })
                    .child(if selected.is_some_and(|a| a.kind == "image" || a.rel_path.to_lowercase().ends_with(".psd")) {
                        button("preview-open-photo", "在 P 图中编辑", p, true).on_press(|s: &mut State| {
                            s.editor_view = EditorView::Photo;
                            if let Some(asset) = s.selected_asset().cloned() {
                                let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
                                let title = asset.file_name().to_string();
                                s.open_photo_asset(asset.id, title, is_psd);
                            }
                        })
                    } else {
                        el()
                    })
                    .child(if selected.is_some_and(|a| matches!(a.kind.as_str(), "image" | "video" | "audio")) {
                        button("preview-add-timeline", "＋ 加入时间轴", p, false)
                            .on_press(|s: &mut State| s.add_selected_asset_to_timeline())
                    } else {
                        el()
                    })
                    .child(muted("素材模式", p)),
            ),
    );
    let mut screen = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(6.0)
        .radius(8.0)
        .fill(c(0x0b, 0x0e, 0x12))
        .border(1.0, p.border);
    if photo_ready {
        if let Some(doc) = &s.photo_doc {
            screen = screen
                .padding(6.0)
                .child(
                    el()
                        .w_full()
                        .grow(1.0)
                        .min_h(0.0)
                        .clip_rounded(6.0)
                        .pixels_fit(doc.pixels(), SurfaceFit::Fit),
                );
        }
    } else if let Some(asset) = selected {
        screen = screen
            .child(
                text(match asset.kind.as_str() {
                    "image" => "图片素材",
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
                    .child(badge(asset.review_state.clone(), state_color(&asset.review_state, p), p))
                    .child(badge(asset.quality.clone(), state_color(&asset.quality, p), p))
                    .child(badge(asset.media_state.clone(), state_color(&asset.media_state, p), p)),
            )
            .child(muted(format!("{} · /api/v1/assets/{}/file", fmt_bytes(asset.size_bytes), asset.id), p));
    } else {
        screen = screen
            .child(title("点左边的素材开始编辑", p))
            .child(muted("图片 / 视频 / 音频 / 文本素材都会显示在这里；P 图在右上角切换。", p));
    }
    preview = preview.child(screen);
    main = main.child(preview);
    main = main.child(timeline_panel(s, p));

    desk_parts(s, p, side, main, false)
}

fn photo_view(s: &State, p: &Palette) -> El {
    let mut view = col().key("photo-view").w_full().grow(1.0).min_h(0.0).gap(8.0);
    let doc_info = s
        .photo_doc
        .as_ref()
        .map(|d| format!("{} · {}×{} · 图层：底图 + 标注层", d.title, d.width, d.height))
        .unwrap_or_else(|| {
            if s.photo_loading {
                "正在加载图片…".to_string()
            } else {
                "在左侧素材库选择图片或 PSD 开始编辑".to_string()
            }
        });
    let has_doc = s.photo_doc.is_some();
    view = view.child(
        panel(p)
            .key("photo-header")
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(title("P 图", p))
                    .child(muted(doc_info, p).truncate().grow(1.0).min_w(0.0))
                    .child(
                        button("photo-undo", "撤销", p, false)
                            .disabled(!s.photo_doc.as_ref().is_some_and(|d| d.has_undo()))
                            .on_press(|s: &mut State| s.photo_undo()),
                    )
                    .child(
                        button("photo-redo", "重做", p, false)
                            .disabled(!s.photo_doc.as_ref().is_some_and(|d| d.has_redo()))
                            .on_press(|s: &mut State| s.photo_redo()),
                    )
                    .child(
                        button("photo-reset", "恢复初始", p, false)
                            .disabled(!has_doc)
                            .on_press(|s: &mut State| s.photo_reset()),
                    )
                    .child(
                        button("photo-export-png", "导出新素材 PNG", p, false)
                            .disabled(!has_doc || s.action_pending)
                            .on_press(|s: &mut State| s.photo_export_png()),
                    )
                    .child(
                        purple_button("photo-save-psd", "保存为 PSD", p)
                            .disabled(!has_doc || s.action_pending)
                            .on_press(|s: &mut State| s.photo_save_psd()),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .flex_wrap()
                    .child(
                        text(s.photo_message.clone().unwrap_or_default())
                            .font(theme::small())
                            .color(p.ok),
                    )
                    .child(
                        text(s.photo_error.clone().unwrap_or_default())
                            .font(theme::small())
                            .color(p.danger),
                    ),
            ),
    );

    // 工具、颜色、调色
    let mut tools = row().w_full().center_y().gap(5.0).flex_wrap();
    for (tool, label, shortcut) in PHOTO_TOOLS {
        let active = s.photo_tool == tool;
        tools = tools.child(
            button(
                format!("photo-tool-{tool:?}"),
                label,
                p,
                active,
            )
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
            el()
                .key(format!("photo-color-{idx}"))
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
            el()
                .key("photo-picked-color")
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
                format!("笔刷 {}px", PHOTO_BRUSHES[s.photo_brush.min(PHOTO_BRUSHES.len() - 1)] as i32),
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
                format!("字号 {}px", PHOTO_TEXT_SIZES[s.photo_text_size.min(PHOTO_TEXT_SIZES.len() - 1)] as i32),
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
    view = view.child(panel(p).key("photo-tools").child(tools));

    view = view.child(
        panel(p)
            .key("photo-text-row")
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.0)
                    .child(
                        text_field(
                            &s.photo_text,
                            "photo-text",
                            "文字内容（选择文字工具后点击画布定位，支持中文）",
                            p,
                        )
                        .on_edit(|s: &mut State| &mut s.photo_text)
                        .grow(1.0)
                        .on_submit(|s: &mut State, _| s.photo_add_text()),
                    )
                    .child(
                        button("photo-add-text", "添加文字图层", p, true)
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
        el()
            .key("photo-canvas")
            .role("img")
            .label("P 图画布")
            .w_full()
            .grow(1.0)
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
        panel(p)
            .grow(1.0)
            .min_h(260.0)
            .center()
            .child(title("正在解码图片…", p))
            .child(muted("从 /api/v1/assets/:id/file 读取并在后台线程解码", p))
    } else if let Some(err) = &s.photo_error {
        panel(p)
            .grow(1.0)
            .min_h(260.0)
            .center()
            .child(title("图片没有打开", p))
            .child(text(err.clone()).font(theme::LABEL).color(p.danger).wrap())
            .child(
                button("photo-reload", "重试", p, true)
                    .on_press(|s: &mut State| s.reload_photo()),
            )
    } else {
        panel(p)
            .grow(1.0)
            .min_h(260.0)
            .center()
            .child(title("选择一张图片开始 P 图", p))
            .child(muted(
                "左栏点图片素材或 PSD；画布支持画笔/橡皮/直线/矩形/椭圆/模糊/填充/吸管/文字/裁剪、调色与翻转、撤销重做、导出 PNG 与分层 PSD。",
                p,
            ))
    };
    view.child(canvas_area)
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
    el()
        .key(key)
        .role("button")
        .label(tip)
        .help(format!("{tip}轨道 {track_id}"))
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(20.0, 20.0)
        .center()
        .radius(4.0)
        .fill(if active { p.accent.alpha(0.24) } else { p.panel2 })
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
                .map(|clip| {
                    timeline::clip_start(&clip) + ((d.x / pps) * 1000.0).round() as i64
                });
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
            if s.timeline_drag.as_ref().is_some_and(|d| d.clip_id == clip_id) {
                s.timeline_drag = None;
            }
        }
    }
}

fn timeline_panel(s: &State, p: &Palette) -> El {
    let pal = *p;
    let pps = 56.0 * s.timeline_zoom.clamp(0.5, 3.0);
    let mut panel_box = panel(p).key("timeline-panel").grow(1.0).min_h(0.0);
    let dirty_text = if s.timeline_dirty { "未保存" } else { "已保存" };
    let mut tools = row().w_full().center_y().gap(5.0).flex_wrap();
    tools = tools
        .child(text("时间轴").font(theme::TITLE).color(p.text))
        .child(
            badge(
                format!(
                    "{} · {} 片段",
                    dirty_text,
                    s.timeline_doc.as_ref().map(timeline::clip_count).unwrap_or(0)
                ),
                if s.timeline_dirty { p.warn } else { p.ok },
                p,
            ),
        )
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
        .child(el().grow(1.0))
        .child(
            purple_button("timeline-save", "保存时间轴", p)
                .disabled(s.timeline_doc.is_none() || s.action_pending)
                .on_press(|s: &mut State| s.save_timeline()),
        );
    panel_box = panel_box.child(tools.key("timeline-tools"));
    let mut sub_row = row().key("timeline-sub-row").w_full().center_y().gap(6.0);
    sub_row = sub_row
        .child(
            text_field(&s.subtitle_input, "subtitle-input", "字幕文本（回车或点 + 字幕）", p)
                .on_edit(|s: &mut State| &mut s.subtitle_input)
                .on_submit(|s: &mut State, _| s.add_subtitle())
                .grow(1.0),
        )
        .child(
            button("timeline-add-subtitle", "+ 字幕", p, true)
                .disabled(s.timeline_doc.is_none())
                .on_press(|s: &mut State| s.add_subtitle()),
        )
        .child(muted(
            format!("播放头 {:.1}s", s.playhead_ms as f64 / 1000.0),
            p,
        ))
        .child(
            muted(
                s.timeline_message
                    .clone()
                    .unwrap_or_else(|| {
                        "拖动移动 · 拖两端修剪 · 剃刀点击切开 · 轨道头 M/L/H 静音/锁定/隐藏"
                            .into()
                    }),
                p,
            )
            .truncate(),
        );
    panel_box = panel_box.child(sub_row);

    let Some(doc) = &s.timeline_doc else {
        return panel_box.child(muted("时间轴还没有加载。", p).key("timeline-empty"));
    };
    let duration = timeline::duration_ms(doc).max(6000);
    let width = ((duration as f32 / 1000.0) * pps + 220.0).max(760.0);
    let playhead_ms = s.playhead_ms;
    let playhead_x = (8.0 + (playhead_ms.max(0) as f32 / 1000.0) * pps).clamp(0.0, width - 2.0);
    let ruler = canvas_with(move |size, _| {
        let w = size[0];
        let mut shape = Shape::new();
        let step = if pps >= 44.0 { 1.0_f32 } else { 2.0_f32 };
        let mut t = 0.0_f32;
        let max_secs = duration as f32 / 1000.0 + step;
        while 8.0 + t * pps < w && t <= max_secs {
            let x = 8.0 + t * pps;
            shape = shape.line(
                [x, 11.0],
                [x, 24.0],
                1.0,
                LineCap::Butt,
                if (t as i32) % 5 == 0 { pal.muted } else { pal.border },
            );
            t += step;
        }
        shape = shape.line([0.0, 23.5], [w, 23.5], 1.0, LineCap::Butt, pal.border);
        let px = 8.0 + (playhead_ms.max(0) as f32 / 1000.0) * pps;
        shape = shape
            .line([px, 0.0], [px, 24.0], 2.0, LineCap::Butt, pal.danger)
            .fill(
                [[px - 5.0, 0.0], [px + 5.0, 0.0], [px, 7.0]],
                pal.danger,
            );
        shape
    })
    .key("timeline-ruler")
    .w(width)
    .h(24.0)
    .cursor(Cursor::Pointer)
    .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
        if d.phase == Phase::Down {
            let ms = (((d.x - 8.0).max(0.0) / pps) * 1000.0).round() as i64;
            let max_ms = s
                .timeline_doc
                .as_ref()
                .map(timeline::duration_ms)
                .unwrap_or(6000)
                .max(6000);
            s.playhead_ms = ms.clamp(0, max_ms);
            s.select_clip(None);
        }
    });

    let mut rows = col().w(width).gap(6.0).child(ruler);
    for track in timeline::tracks(doc) {
        let track_id = track.get("id").and_then(|v| v.as_str()).unwrap_or("?").to_string();
        let kind = track.get("kind").and_then(|v| v.as_str()).unwrap_or("video").to_string();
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
            .h(54.0)
            .radius(6.0)
            .fill(if hidden { p.input.alpha(0.55) } else { p.input })
            .border(1.0, if locked { p.warn.alpha(0.55) } else { p.border })
            .cursor(Cursor::Pointer)
            .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                if d.phase == Phase::Down {
                    let ms = (((d.x - 8.0).max(0.0) / pps) * 1000.0).round() as i64;
                    let max_ms = s
                        .timeline_doc
                        .as_ref()
                        .map(timeline::duration_ms)
                        .unwrap_or(6000)
                        .max(6000);
                    s.playhead_ms = ms.clamp(0, max_ms);
                    s.select_clip(None);
                }
            });
        let clips = track.get("clips").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if clips.is_empty() {
            lane = lane.child(
                el()
                    .absolute(10.0, 17.0)
                    .child(muted("空轨道：从上方＋加入素材或字幕", p)),
            );
        }
        for clip in clips {
            let cid = clip.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let start = timeline::clip_start(&clip);
            let dur = timeline::clip_duration(&clip);
            let left = 8.0 + (start as f32 / 1000.0) * pps;
            let cwidth = ((dur as f32 / 1000.0) * pps).max(24.0);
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
            let clip_id = cid.clone();
            let clip_id_move = cid.clone();
            let clip_id_l = cid.clone();
            let clip_id_r = cid.clone();
            let mut clip_el = el()
                .key(format!("clip-{cid}"))
                .role("button")
                .label(label_text.clone())
                .absolute(left, 4.0)
                .w(cwidth)
                .h(46.0)
                .radius(6.0)
                .fill(if selected {
                    c(0x24, 0x26, 0x44)
                } else if hidden || !enabled {
                    p.card2.alpha(0.55)
                } else {
                    p.card2
                })
                .border(
                    1.5,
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
                .cursor(if locked { Cursor::NotAllowed } else { Cursor::Pointer })
                .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                    clip_drag_move(s, d, TimelineDragMode::Move, clip_id_move.clone(), pps);
                })
                .child(
                    col()
                        .w_full()
                        .padding(6.0)
                        .gap(2.0)
                        .child(
                            text(label_text.clone())
                                .font(theme::LABEL)
                                .color(p.text)
                                .truncate(),
                        )
                        .child(
                            muted(
                                time_text,
                                p,
                            )
                            .truncate(),
                        ),
                );
            if s.timeline_tool == TimelineTool::Select && !locked {
                clip_el = clip_el.child(
                    el()
                        .key(format!("clip-left-{clip_id}"))
                        .absolute(0.0, 0.0)
                        .w(7.0)
                        .h(46.0)
                        .fill(kind_color.alpha(0.45))
                        .cursor(Cursor::ResizeEw)
                        .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                            clip_drag_move(s, d, TimelineDragMode::TrimLeft, clip_id_l.clone(), pps);
                        }),
                );
                clip_el = clip_el.child(
                    el()
                        .key(format!("clip-right-{clip_id}"))
                        .absolute((cwidth - 7.0).max(0.0), 0.0)
                        .w(7.0)
                        .h(46.0)
                        .fill(kind_color.alpha(0.45))
                        .cursor(Cursor::ResizeEw)
                        .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                            clip_drag_move(s, d, TimelineDragMode::TrimRight, clip_id_r.clone(), pps);
                        }),
                );
            }
            lane = lane.child(clip_el);
        }
        lane = lane.child(
            el()
                .absolute(playhead_x, 0.0)
                .w(1.5)
                .h(54.0)
                .fill(p.danger),
        );
        let header = row()
            .w(118.0)
            .center_y()
            .gap(3.0)
            .child(
                col()
                    .w(46.0)
                    .h(44.0)
                    .center()
                    .radius(6.0)
                    .fill(p.panel2)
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

    let scroll = row()
        .key("timeline-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_x()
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
            let mut inspector = row().key("timeline-inspector").w_full().center_y().gap(6.0).flex_wrap()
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
                inspector = inspector.child(
                    text_field(&s.clip_text_edit, "clip-text", "字幕文本", p)
                        .on_edit(|s: &mut State| &mut s.clip_text_edit)
                        .on_submit(|s: &mut State, _| s.apply_clip_text())
                        .grow(1.0),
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
    let mut side = sidebar_box(p);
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
            .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.review_filter = idx;
                s.review_picked.clear();
            })
            .child(text(*name).font(theme::LABEL).color(if active { p.text } else { p.muted }))
            .child(text(format!("{}", counts[idx])).font(theme::LABEL).color(p.text));
        filters = filters.child(btn);
    }
    side = side.child(filters);
    side = side.child(
        muted("通过 = 可进剪辑；返工/打回需要填写原因，素材文件不会删除。", p).wrap(),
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
                            text_field(&s.review_note, "review-note", "返工/打回原因", p)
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
                            s.review_picked = s.review_assets().iter().map(|a| a.id.clone()).collect();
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
                        .on_press(|s: &mut State| submit_batch_review(s, "rework")),
                )
                .child(
                    danger_button("review-batch-reject", "批量打回", p)
                        .disabled(s.review_picked.is_empty() || s.action_pending)
                        .on_press(|s: &mut State| submit_batch_review(s, "reject")),
                )
                .child(muted(format!("当前工程：{}", s.project().map(|pr| pr.name.as_str()).unwrap_or("—")), p)),
        );
    main = main.child(header);

    let mut body = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0);
    let mut grid = scroll_col().key("review-grid").grow(1.0).min_w(0.0).min_h(0.0).gap(8.0);
    if rows.is_empty() {
        grid = grid.child(panel(p).key("review-empty").child(title("这里还没有素材", p)).child(muted(
            if s.review_filter == 1 {
                "待审队列是空的，去剪辑页生成或导入素材。"
            } else {
                "换个分组或搜索词试试。"
            },
            p,
        )));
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
        let card = col()
            .key(format!("review-card-{}", asset.id))
            .w_full()
            .padding(10.0)
            .gap(7.0)
            .radius(10.0)
            .fill(if detail_on { p.card2 } else { p.card })
            .border(1.0, if detail_on || picked { p.accent_alt } else { p.border })
            .shadow(1.0, 6.0, if detail_on || picked { p.shadow_alt } else { p.shadow });
        let card = card
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        el()
                            .key(format!("review-pick-{}", asset.id))
                            .role("checkbox")
                            .label(format!("选择素材 {}", asset.id))
                            .focusable(true)
                            .press_on_return()
                            .cursor(Cursor::Pointer)
                            .size(22.0, 22.0)
                            .center()
                            .radius(5.0)
                            .fill(if picked { p.accent_alt.alpha(0.35) } else { p.input })
                            .border(1.0, if picked { p.accent_alt } else { p.border })
                            .hover_fill(p.hover)
                            .on_press(move |s: &mut State| toggle_review_pick(s, &pick_id))
                            .child(
                                text(if picked { "✓" } else { "" })
                                    .font(theme::LABEL)
                                    .color(p.text),
                            ),
                    )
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
                        button(
                            format!("review-detail-{}", asset.id),
                            "详情",
                            p,
                            false,
                        )
                        .on_press(move |s: &mut State| {
                            s.review_detail_id = Some(detail_id.clone());
                        }),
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
                                let note = s.review_note.text.trim().to_owned();
                                if note.is_empty() {
                                    s.toast = Some("返工请先填写原因".into());
                                    return;
                                }
                                s.request_action(Action::ReviewAsset {
                                    asset_id: rework_id.clone(),
                                    action: "rework".into(),
                                    note,
                                });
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
        let mut pane = scroll_col().key("review-detail-pane").w(276.0).shrink().min_h(0.0).padding(12.0).gap(7.0).radius(10.0).fill(p.card2).border(1.0, p.accent_alt).shadow(2.0, 10.0, p.shadow_alt);
        pane = pane
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(text("素材详情").font(theme::TITLE).color(p.text))
                    .child(
                        button("review-detail-close", "关闭", p, false)
                            .on_press(|s: &mut State| s.review_detail_id = None),
                    ),
            )
            .child(text(detail.file_name().to_string()).font(theme::TITLE).color(p.accent).wrap())
            .child(mono(detail.rel_path.clone(), p).wrap())
            .child(
                row()
                    .w_full()
                    .gap(5.0)
                    .flex_wrap()
                    .child(badge(detail.kind.clone(), p.accent, p))
                    .child(badge(detail.review_state.clone(), state_color(&detail.review_state, p), p))
                    .child(badge(detail.quality.clone(), state_color(&detail.quality, p), p))
                    .child(badge(detail.media_state.clone(), state_color(&detail.media_state, p), p)),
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
                                let note = s.review_note.text.trim().to_owned();
                                if note.is_empty() {
                                    s.toast = Some("返工请先填写原因".into());
                                    return;
                                }
                                s.request_action(Action::ReviewAsset {
                                    asset_id: id.clone(),
                                    action: "rework".into(),
                                    note,
                                });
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
            .child(muted("顶部原因栏的内容会作为返工/打回说明提交。", p).wrap());
        body = body.child(with_scroll_bar(pane, p));
    }
    main = main.child(body);
    desk_parts(s, p, side, main, false)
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
const JOB_KINDS: [&str; 6] = ["text", "image", "video", "audio", "asr", "vision"];

fn jobs_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(p);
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
            .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| s.job_filter = idx)
            .child(text(*name).font(theme::LABEL).color(if active { p.text } else { p.muted }))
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
                    .on_press(|s: &mut State| {
                        let Some(project_id) = s.project_id.clone() else {
                            return;
                        };
                        let prompt = s.job_prompt.text.trim().to_owned();
                        if prompt.is_empty() {
                            return;
                        }
                        let kind = JOB_KINDS[s.job_kind.min(JOB_KINDS.len() - 1)].to_string();
                        s.job_prompt.replace_text("");
                        s.request_action(Action::CreateJob {
                            project_id,
                            kind,
                            prompt,
                        });
                    }),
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
                .on_press(move |s: &mut State| s.job_selected = Some(id.clone()))
                .child(badge(job.kind.clone(), p.accent, p))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(format!("{} · {}", short_id(&job.id), project_name(s, &job.project_id)))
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
                list = list.child(text(format!("错误：{error}")).font(theme::LABEL).color(p.danger).wrap());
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
        main = main.child(
            panel(p)
                .key("jobs-detail")
                .child(section_title("作业详情", Some(short_id(&job.id)), p))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .flex_wrap()
                        .child(badge(job.kind.clone(), p.accent, p))
                        .child(badge(job.state.clone(), state_color(&job.state, p), p)),
                )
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
                    Some(err) => text(err.clone()).font(theme::LABEL).color(p.danger).wrap(),
                    None => muted("没有错误记录", p),
                }),
        );
    }
    desk_parts(s, p, side, main, true)
}

// ================================================================
// 3D 白模
// ================================================================
fn blockout_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(p);
    let objects = s
        .blockout_scene
        .as_ref()
        .and_then(|sc| sc.get("objects"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    side = side.child(section_title("白模", Some(format!("{} 个对象", objects.len())), p));
    if s.project_id.is_none() {
        side = side.child(muted("先选一个工程。", p));
    } else {
        side = side.child(label("对象", p));
        let mut list = col().w_full().gap(4.0);
        for object in &objects {
            let id = object.get("id").and_then(|v| v.as_str()).unwrap_or("?").to_string();
            let shape = object.get("type").and_then(|v| v.as_str()).unwrap_or("box").to_string();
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
        let scene_val = s.blockout_scene.as_ref();
        let lights = scene_val
            .and_then(|sc| sc.get("lights"))
            .and_then(|v| v.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        let camera = scene_val.and_then(|sc| sc.get("camera")).cloned().unwrap_or(Value::Null);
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
            if dirty { p.warn } else if exists { p.ok } else { p.warn },
            p,
        ))
        .child(muted(format!("revision {revision}"), p))
        .child(el().w(8.0))
        .child(
            button("blockout-add-box", "＋ 体块", p, true)
                .on_press(|s: &mut State| s.blockout_mutate(|sc| scene3d::add_object(sc, "box"))),
        )
        .child(
            button("blockout-add-cylinder", "＋ 圆柱", p, false)
                .on_press(|s: &mut State| s.blockout_mutate(|sc| scene3d::add_object(sc, "cylinder"))),
        )
        .child(
            button("blockout-add-plane", "＋ 平面", p, false)
                .on_press(|s: &mut State| s.blockout_mutate(|sc| scene3d::add_object(sc, "plane"))),
        )
        .child(
            button("blockout-reset-camera", "重置机位", p, false)
                .on_press(|s: &mut State| s.blockout_mutate(scene3d::reset_camera)),
        )
        .child(el().grow(1.0))
        .child(
            purple_button("blockout-save", "保存白模", p)
                .disabled(s.action_pending || s.blockout_scene.is_none())
                .on_press(|s: &mut State| s.save_blockout()),
        );
    let mut viewer_panel = panel(p).key("blockout-viewer").child(controls);
    if let Some(msg) = &s.blockout_message {
        viewer_panel = viewer_panel.child(
            text(msg.clone()).font(theme::small()).color(if dirty { p.warn } else { p.ok }),
        );
    }
    if let Some(scene_val) = &s.blockout_scene {
        let scene_draw = scene_val.clone();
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
            .on_drag(|s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| {
                match d.phase {
                    Phase::Down => d.set_data_xy([0.0, 0.0]),
                    Phase::Move => {
                        let prev = d.data_xy();
                        let dx = d.dx - prev[0];
                        let dy = d.dy - prev[1];
                        d.set_data_xy([d.dx, d.dy]);
                        if dx.abs() + dy.abs() > 0.01 {
                            s.blockout_mutate(|sc| scene3d::orbit(sc, dx, dy));
                        }
                    }
                    Phase::Up => {}
                }
            });
        viewer_panel = viewer_panel
            .child(canvas)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(muted("拖动视口环绕机位；机位写回 scene.camera 并随白模保存。", p))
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

    if let Some(scene_val) = &s.blockout_scene {
        let objects = scene_val
            .get("objects")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut obj_panel = panel(p).key("blockout-objects").child(section_title(
            "对象编辑",
            Some(if s.blockout_selected.is_some() { "点击对象或左栏选择".into() } else { "先选中一个对象".into() }),
            p,
        ));
        let mut list = col().w_full().gap(5.0);
        for object in &objects {
            let id = object.get("id").and_then(|v| v.as_str()).unwrap_or("?").to_string();
            let shape = object.get("type").and_then(|v| v.as_str()).unwrap_or("box").to_string();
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
                                text(name).font(theme::LABEL).color(p.text).grow(1.0).min_w(0.0),
                            )
                            .child(muted(format!("位置 {} · 尺寸 {} · {}", pos, size, colr), p).truncate()),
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
                    obj.get("name").and_then(|v| v.as_str()).unwrap_or(&sel).to_string(),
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
                    .child(
                        button("blockout-rot-minus", "绕Y -15°", p, false).on_press(move |s: &mut State| {
                            let id = id_rot_l.clone();
                            s.blockout_mutate(|sc| {
                                scene3d::adjust_object(sc, &id, "rotation", 1, -15.0);
                            });
                        }),
                    )
                    .child(
                        button("blockout-rot-plus", "绕Y +15°", p, false).on_press(move |s: &mut State| {
                            let id = id_rot_r.clone();
                            s.blockout_mutate(|sc| {
                                scene3d::adjust_object(sc, &id, "rotation", 1, 15.0);
                            });
                        }),
                    )
                    .child(
                        danger_button("blockout-remove-object", "删除对象", p).on_press(move |s: &mut State| {
                            let id = sel_for_del.clone();
                            s.blockout_mutate(|sc| {
                                scene3d::remove_object(sc, &id);
                            });
                            s.blockout_selected = None;
                        }),
                    );
                obj_panel = obj_panel.child(edit_row);
            }
        }
        main = main.child(obj_panel);
        let mut env = panel(p).key("blockout-env").child(section_title("灯光与机位", None, p));
        env = env.child(
            muted(
                format!(
                    "机位 fov {}° · 位置 {} · 目标 {}",
                    scene_val
                        .pointer("/camera/fov")
                        .and_then(Value::as_f64)
                        .unwrap_or(45.0),
                    scene_val.pointer("/camera/position").cloned().unwrap_or(Value::Null),
                    scene_val.pointer("/camera/target").cloned().unwrap_or(Value::Null)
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
                        light.get("intensity").and_then(Value::as_f64).unwrap_or(1.2),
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

// ================================================================
// 素材源
// ================================================================
fn sources_desk(s: &State, p: &Palette) -> DeskParts {
    let sites = s.sources.as_ref().map(|d| d.sites.len()).unwrap_or(0);
    let visible = s.filtered_sources();
    let mut side = sidebar_box(p);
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
            if s.source_verified_only { "只看已实测 ✓" } else { "只看已实测" },
            p,
            s.source_verified_only,
        )
        .w_full()
        .on_press(|s: &mut State| s.source_verified_only = !s.source_verified_only),
    );
    let all_active = s.source_site.is_none();
    side = side.child(
        el()
            .key("source-all")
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
            .fill(if all_active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if all_active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
            .hover_fill(p.hover)
            .on_press(|s: &mut State| s.source_site = None)
            .child(text("全部站点").font(theme::LABEL).color(if all_active { p.text } else { p.muted }))
            .child(
                text(format!("{}", s.sources.as_ref().map(|d| d.ranked_count).unwrap_or(0)))
                    .font(theme::LABEL)
                    .color(p.text),
            ),
    );
    let mut site_list = scroll_col().key("source-site-list").w_full().grow(1.0).min_h(0.0).gap(4.0);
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
            .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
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
            .child(
                text(score)
                    .font(theme::small())
                    .color(if site.unverified { p.muted } else { p.ok }),
            );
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
                        .map(|d| format!("{} 个站点 · 已实测排名 {} · 未实测 {}", d.sites.len(), d.ranked_count, d.unverified_count))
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
                    text_field(&s.source_search_query, "source-search-input", "英文关键词，例如 sunset beach", p)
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
                        if s.action_pending { "搜索中…" } else { "搜索" },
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
                            if hit.commercial_ok { "可商用" } else { "需核对许可" },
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
                        .child(muted(hit.page_url.clone(), p).truncate().grow(1.0).min_w(0.0))
                        .child(import_btn),
                );
            if s.project_id.is_none() {
                card = card.child(muted("先在左侧选择一个工程，搜索结果才能导入素材库。", p));
            }
            result_panel = result_panel.child(card.key(format!("source-hit-{}-{}", hit.site, hit.id)));
        }
        main = main.child(result_panel.key("sources-results"));
    }
    if let Some(msg) = &s.source_message {
        main = main.child(panel(p).key("sources-message").child(text(msg.clone()).font(theme::LABEL).color(p.ok)));
    }

    let mut catalog = panel(p).key("sources-catalog").child(section_title("站点目录", Some("已实测排名 / 未实测".into()), p));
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
        let mut head = row()
            .w_full()
            .center_y()
            .gap(6.0)
            .child(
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
            if site.commercial_ok { "可商用" } else { "需核对许可" },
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
            card = card.child(muted(
                format!("需要 key：{auth_env}（只能自己粘贴）"),
                p,
            ));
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
    let mut side = sidebar_box(p);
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
            if s.platforms_connected_only { "只看已连接 ✓" } else { "只看已连接" },
            p,
            s.platforms_connected_only,
        )
        .w_full()
        .on_press(|s: &mut State| s.platforms_connected_only = !s.platforms_connected_only),
    );
    let mut list = scroll_col().key("platform-list").w_full().grow(1.0).min_h(0.0).gap(4.0);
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
            .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
            .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                s.platform_id = Some(id.clone());
                s.start_refresh();
            })
            .child(
                el()
                    .size(7.0, 7.0)
                    .radius(3.5)
                    .fill(if platform.connected { p.ok } else { p.muted }),
            )
            .child(
                text(platform.label.clone())
                    .font(theme::LABEL)
                    .color(if active { p.text } else { p.muted })
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(if platform.unverified { muted("未实测", p) } else { el() })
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
                    .child(text(platform.label.clone()).font(theme::TITLE).color(p.text))
                    .child(
                        el()
                            .size(8.0, 8.0)
                            .radius(4.0)
                            .fill(if platform.connected { p.ok } else { p.muted }),
                    ),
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
                            .child(text(active.label.clone()).font(theme::heading()).color(p.text))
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
                                    if active.connected { "重新登录" } else { "登录" },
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
                        if active.connected { "已连接（本机 profile）" } else { "未登录 / 未连接" },
                        if active.connected { p.ok } else { p.muted },
                        p,
                    ))
                    .child(muted(
                        active
                            .account
                            .as_ref()
                            .map(|a| format!(
                                "登录时间 {} · Cookie {} 条",
                                fmt_time(a.last_login_at.unwrap_or(0)),
                                a.cookie_count
                            ))
                            .unwrap_or_else(|| "无账号会话".into()),
                        p,
                    ))
                    .child(muted(format!("数据源 {}", if active.data_source.is_empty() { "—" } else { &active.data_source }), p)),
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
            publish_panel = publish_panel.child(muted("该平台没有普通发布页（v1 也没有），这一轮不提供发布。", p));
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
                                    Some(id) => ids_for_cover
                                        .iter()
                                        .position(|x| x == id)
                                        .and_then(|i| {
                                            if i + 1 < ids_for_cover.len() {
                                                Some(ids_for_cover[i + 1].clone())
                                            } else {
                                                None
                                            }
                                        }),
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
                            purple_button("publish-submit", if s.action_pending { "提交中…" } else { "发布" }, p)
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
                    text(msg.clone()).font(theme::LABEL).color(p.text).wrap(),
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
            works_panel = works_panel.child(muted("还没有缓存的作品；点「同步作品」从平台接口读取。", p));
        }
        for work in works {
            works_panel = works_panel.child(
                inset_card(p).child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(if work.title.is_empty() { work.id.clone() } else { work.title.clone() })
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
                    .child(badge(record.state.clone(), state_color(&record.state, p), p))
                    .child(muted(fmt_time(record.created_at), p)),
            );
            if let Some(err) = &record.error {
                card = card.child(text(err.clone()).font(theme::LABEL).color(p.danger).wrap());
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
    let mut side = sidebar_box(p);
    side = side.child(section_title(
        "工程",
        Some(format!("{} 已选 / {}", s.export_picked.len(), s.projects.len())),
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
                        let ids: Vec<String> = s.filtered_export_projects().iter().map(|p| p.id.clone()).collect();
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
    let mut list = scroll_col().key("export-project-list").w_full().grow(1.0).min_h(0.0).gap(4.0);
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
            .fill(if picked { p.accent.alpha(0.14) } else { Color::TRANSPARENT })
            .border(1.0, if picked { p.accent.alpha(0.6) } else { Color::TRANSPARENT })
            .hover_fill(p.hover)
            .on_press(move |s: &mut State| {
                if let Some(pos) = s.export_picked.iter().position(|x| x == &id) {
                    s.export_picked.remove(pos);
                } else {
                    s.export_picked.push(id.clone());
                }
            })
            .child(text(if picked { "✓" } else { "○" }).font(theme::LABEL).color(if picked { p.accent } else { p.muted }))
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
        main = main.child(empty_panel("先选一个工程", "在左侧选择工程后可以查看导出检查与记录。", p));
    } else {
        main = main.child(export_panel(s, p));
        main = main.child(pack_panel(s, p));
    }
    desk_parts(s, p, side, main, true)
}

// ================================================================
// 配置
// ================================================================
fn config_desk(s: &State, p: &Palette) -> DeskParts {
    let mut side = sidebar_box(p);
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
                .fill(if active { p.accent.alpha(0.16) } else { Color::TRANSPARENT })
                .border(1.0, if active { p.accent.alpha(0.65) } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    if s.config_cat != cat {
                        s.config_cat = cat;
                        s.agent_approval_dirty = false;
                        s.start_refresh();
                    }
                })
                .child(text(cat.label()).font(theme::LABEL).color(if active { p.text } else { p.muted }));
            group_box = group_box.child(btn);
        }
        side = side.child(group_box);
    }
    side = side.child(muted("常用配置按「制作 / 模型 / 系统」分开；原生版不再提供通用 JSON 编辑器。", p).wrap());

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
                "提示词、工作流和角色卡都按工程保存。",
                p,
            )),
            true,
        );
    }
    let content = match s.config_cat {
        ConfigCat::Models => config_models(s, p),
        ConfigCat::Diagnostics => config_diagnostics(s, p),
        ConfigCat::Agent => config_agent(s, p),
        ConfigCat::Desktop => config_desktop(s, p),
        ConfigCat::Cost => config_cost(s, p),
        ConfigCat::Devices => config_devices(s, p),
        ConfigCat::Update => config_update(s, p),
        ConfigCat::Prompts => config_prompts(s, p),
        ConfigCat::Workflows => config_workflows(s, p),
        ConfigCat::Characters => config_characters(s, p),
    };
    main = main.child(content);
    desk_parts(s, p, side, main, true)
}

fn config_models(s: &State, p: &Palette) -> El {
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
            .child(title("模型与供应商", p))
            .child(row().gap(6.0).child(
                badge(format!("{enabled} / {} 已启用", providers.len()), p.accent, p),
            )),
    );
    provider_panel = provider_panel.child(muted(
        "模型列表自动读取并缓存，自动识别参数类型与调用方式；密钥只从系统环境变量读取。",
        p,
    ));
    if providers.is_empty() {
        provider_panel = provider_panel.child(muted("还没有供应商状态。", p));
    }
    col_box = col_box.child(provider_panel);
    col_box = col_box.child(provider_catalog_panel(s, p));

    let mut models_panel = panel(p).child(section_title(
        "本地模型清单",
        s.models.as_ref().map(|m| m.root.clone()),
        p,
    ));
    let models = s.models.as_ref().map(|m| m.items.clone()).unwrap_or_default();
    if models.is_empty() {
        models_panel = models_panel.child(muted("清单为空或尚未加载。", p));
    }
    for item in models {
        models_panel = models_panel.child(
            inset_card(p)
                .key(format!("model-item-{}", item.id))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text(if item.title.is_empty() { item.id.clone() } else { item.title.clone() })
                                .font(theme::LABEL)
                                .color(p.text)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(if item.verified {
                            badge("已安装 · 校验通过", p.ok, p)
                        } else if item.installed {
                            badge("已安装 · 未校验", p.warn, p)
                        } else {
                            badge("未安装", p.muted, p)
                        }),
                )
                .child(muted(format!("{} · {}", item.target, fmt_bytes(item.size_bytes)), p)),
        );
    }
    col_box.child(models_panel)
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
            .child(badge(
                format!("模型 {}", provider.models.len()),
                p.muted,
                p,
            ));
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
                row()
                    .center_y()
                    .gap(8.0)
                    .child(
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
                el()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .radius(6.0)
                    .fill(p.warn.alpha(0.1))
                    .border(1.0, p.warn.alpha(0.45))
                    .child(text(error.clone()).font(theme::LABEL).color(p.warn).wrap()),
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
                el()
                    .key(format!("provider-models-toggle-{}", provider.id))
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
        return panel(p).child(title("诊断", p)).child(muted("诊断信息尚未加载。", p));
    };
    let mut out = col().w_full().gap(8.0);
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
                    .child(badge(format!("schema {}", diag.schema_version), p.accent, p))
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
            .child(inset_card(p).child(muted(format!("home {}", diag.home), p).truncate()))
            .child(inset_card(p).child(muted(format!("db {}", diag.db_path), p).truncate()))
            .child(inset_card(p).child(muted(format!("log {}", diag.log_path), p).truncate())),
    );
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
                .child(text(check.name.clone()).font(theme::LABEL).color(p.text))
                .child(el().grow(1.0))
                .child(muted(check.detail.clone(), p).truncate()),
        );
    }
    if diag.checks.is_empty() {
        checks = checks.child(muted("没有检查项。", p));
    }
    out.child(checks)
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
                .child(badge(summary, if s.agent_approval_mode == "none" { p.muted } else { p.accent_alt }, p)),
        )
        .child(muted(
            "默认不拦截；开启后 Agent 调用对应工具前会挂起，等你在界面确认。",
            p,
        ));
    let choices = [
        ("none", "不拦截", "Agent 直接执行工具；适合只读、低风险操作。"),
        ("all", "全部工具", "每次工具调用都先确认；最安全，但操作会慢一些。"),
        ("tools", "指定工具", "只拦截下面勾选的工具，其它工具照常执行。"),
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
            text_field(&s.agent_approval_filter, "agent-tool-filter", "筛选工具名 / 说明", p)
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
                    if s.action_pending { "保存中…" } else { "保存审批范围" },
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
                    if behavior == "tray" { "后台运行" } else { "退出进程" },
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
                    s.request_action(Action::SaveCloseBehavior { tray });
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
        out = out.child(
            panel(p)
                .child(section_title("预算", None, p))
                .child(muted(
                    format!(
                        "月度上限 {} · 已花费 {} · 剩余 {} · 币种 {}",
                        budget.get("monthly_cap").and_then(|v| v.as_f64()).map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                        budget.get("spent").and_then(|v| v.as_f64()).map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                        budget.get("remaining").and_then(|v| v.as_f64()).map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                        budget.get("currency").and_then(|v| v.as_str()).unwrap_or("—"),
                    ),
                    p,
                )),
        );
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
    let mut dev_panel = panel(p).child(section_title(
        "设备配对",
        Some(format!("{} 台", s.devices.len())),
        p,
    ));
    if s.devices.is_empty() {
        dev_panel = dev_panel.child(muted("还没有配对设备。", p));
    }
    for device in &s.devices {
        let name = device.get("name").and_then(|v| v.as_str()).unwrap_or("未命名设备");
        let platform = device.get("platform").and_then(|v| v.as_str()).unwrap_or("—");
        let prefix = device.get("token_prefix").and_then(|v| v.as_str()).unwrap_or("—");
        let revoked = device.get("revoked_at").and_then(|v| v.as_i64()).is_some();
        dev_panel = dev_panel.child(
            inset_card(p).child(
                row()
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
                    )),
            ),
        );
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
    let mut actions = row()
        .gap(6.0)
        .center_y()
        .child(
            button("update-check", "检查更新", p, true)
                .disabled(s.action_pending)
                .on_press(|s: &mut State| s.request_action(Action::CheckUpdate)),
        );
    if available {
        actions = actions.child(
            purple_button(
                "update-apply",
                if s.action_pending {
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
        let current = update.get("current_version").and_then(|v| v.as_str()).unwrap_or("—");
        let configured = update.get("configured").and_then(|v| v.as_bool()).unwrap_or(false);
        let error = update.get("error").and_then(|v| v.as_str());
        panel_box = panel_box
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .flex_wrap()
                    .child(badge(format!("当前 v{current}"), p.accent, p))
                    .child(badge(
                        if configured { "更新源已配置" } else { "未配置更新源" },
                        if configured { p.ok } else { p.warn },
                        p,
                    ))
                    .child(badge(
                        if available { format!("有新版本 v{latest}") } else { "已是最新".into() },
                        if available { p.accent_alt } else { p.ok },
                        p,
                    )),
            )
            .child(muted(format!("最新版本 {latest}"), p));
        if let Some(err) = error {
            panel_box = panel_box.child(text(err.to_string()).font(theme::LABEL).color(p.danger).wrap());
        }
    } else {
        panel_box = panel_box.child(muted("更新状态尚未加载。", p));
    }
    col().w_full().gap(8.0).child(panel_box)
}

fn config_prompts(s: &State, p: &Palette) -> El {
    let provider = PROMPT_PROVIDERS[s.prompt_provider.min(PROMPT_PROVIDERS.len() - 1)];
    let language = PROMPT_LANGUAGES[s.prompt_language.min(PROMPT_LANGUAGES.len() - 1)];
    let mut form = panel(p).key("prompt-form").child(section_title(
        "提示词编译",
        Some("POST /api/v1/prompts/compile".into()),
        p,
    ));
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
                button(
                    "prompt-language",
                    format!("语言：{}", language.1),
                    p,
                    false,
                )
                .on_press(|s: &mut State| {
                    s.prompt_language = (s.prompt_language + 1) % PROMPT_LANGUAGES.len();
                }),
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
    let field_box = |key: &'static str, label_text: &'static str, placeholder: &'static str, edit: &rune::TextEdit| -> El {
        col()
            .grow(1.0)
            .min_w(170.0)
            .gap(3.0)
            .child(label(label_text, p))
            .child(text_field(edit, key, placeholder, p))
    };
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(field_box("prompt-subject", "主体 *", "雨夜里的女剑客", &s.prompt_subject).on_edit(|s: &mut State| &mut s.prompt_subject))
            .child(field_box("prompt-action", "动作", "拔剑回身", &s.prompt_action).on_edit(|s: &mut State| &mut s.prompt_action)),
    );
    form = form.child(
        row()
            .w_full()
            .gap(6.0)
            .flex_wrap()
            .child(field_box("prompt-camera", "镜头", "低机位近景", &s.prompt_camera).on_edit(|s: &mut State| &mut s.prompt_camera))
            .child(field_box("prompt-lighting", "光线", "霓虹侧逆光", &s.prompt_lighting).on_edit(|s: &mut State| &mut s.prompt_lighting))
            .child(field_box("prompt-style", "风格", "电影感", &s.prompt_style).on_edit(|s: &mut State| &mut s.prompt_style)),
    );
    form = form.child(
        row().w_full().gap(6.0).center_y().child(label("额外负面词（逗号分隔）", p)).child(
            text_field(&s.prompt_negative, "prompt-negative", "模糊, 变形", p)
                .on_edit(|s: &mut State| &mut s.prompt_negative)
                .grow(1.0),
        ),
    );

    // 角色卡选择
    let mut character_row = row().w_full().gap(6.0).center_y().flex_wrap()
        .child(label("角色卡", p));
    if s.characters.is_empty() {
        character_row = character_row.child(muted("工程里还没有角色卡", p));
    }
    for card in &s.characters {
        let id = card.id.clone();
        let active = s.prompt_character_ids.iter().any(|x| x == &card.id);
        character_row = character_row.child(
            button(format!("prompt-char-{}", card.id), card.name.clone(), p, active).on_press(move |s: &mut State| {
                if let Some(pos) = s.prompt_character_ids.iter().position(|x| x == &id) {
                    s.prompt_character_ids.remove(pos);
                } else {
                    s.prompt_character_ids.push(id.clone());
                }
            }),
        );
    }
    form = form.child(character_row);
    form = form.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                purple_button("prompt-compile", if s.action_pending { "编译中…" } else { "编译提示词" }, p)
                    .disabled(s.action_pending || s.prompt_subject.text.trim().is_empty())
                    .on_press(|s: &mut State| s.compile_prompt()),
            )
            .child(text(s.prompt_message.clone().unwrap_or_default()).font(theme::LABEL).color(p.text)),
    );

    let mut out = col().w_full().gap(8.0).child(form);

    if let Some(plan) = &s.prompt_plan {
        let mut result = panel(p).key("prompt-result")
            .child(section_title(
                "编译结果",
                Some(format!("{} · {} 段{}", plan.provider, plan.sections.len(), if plan.truncated { " · 已截断" } else { "" })),
                p,
            ))
            .child(
                inset_card(p)
                    .child(label("正向提示词", p))
                    .child(text(plan.positive.clone()).font(theme::BODY).color(p.text).wrap()),
            )
            .child(
                inset_card(p)
                    .child(label("负面提示词", p))
                    .child(text(plan.negative.clone()).font(theme::BODY).color(p.muted).wrap()),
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
                                text(section.text.clone())
                                    .font(theme::LABEL)
                                    .color(p.text)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap(),
                            ),
                    ),
            );
        }
        out = out.child(result);
    }

    // 风格卡
    let mut styles_panel = panel(p).key("prompt-styles").child(section_title(
        "风格卡",
        Some(format!("{} 张", s.styles.len())),
        p,
    ));
    styles_panel = styles_panel.child(muted("点风格卡选择注入到 style / negative；再点一次取消。", p));
    let mut style_cards = row().w_full().gap(6.0).flex_wrap();
    for style in &s.styles {
        let sid = style.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let name = style.get("name").and_then(|v| v.as_str()).unwrap_or("风格卡").to_string();
        let summary = style.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let family = style.get("family").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let active = s.prompt_style_id.as_deref() == Some(sid.as_str());
        let sid_click = sid.clone();
        style_cards = style_cards.child(
            inset_card(p)
                .key(format!("prompt-style-{}", sid))
                .role("button")
                .label(name.clone())
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .w(210.0)
                .border(1.0, if active { p.accent_alt } else { p.border })
                .fill(if active { c(0x17, 0x16, 0x2a) } else { p.card2 })
                .hover_fill(p.hover)
                .on_press(move |s: &mut State| {
                    if s.prompt_style_id.as_deref() == Some(sid_click.as_str()) {
                        s.prompt_style_id = None;
                    } else {
                        s.prompt_style_id = Some(sid_click.clone());
                    }
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(6.0)
                        .child(text(name).font(theme::TITLE).color(p.text).grow(1.0).min_w(0.0))
                        .child(badge(family, p.accent_alt, p)),
                )
                .child(muted(summary, p).wrap()),
        );
    }
    if s.styles.is_empty() {
        style_cards = style_cards.child(muted("还没有风格卡。", p));
    }
    styles_panel = styles_panel.child(style_cards);
    out.child(styles_panel)
}

fn config_workflows(s: &State, p: &Palette) -> El {
    let pal = *p;
    let mut out = col().w_full().gap(8.0);
    let mut list_row = row().w_full().gap(6.0).center_y().flex_wrap();
    for wf in &s.workflows {
        let id = wf.id.clone();
        let active = s.workflow_id.as_deref() == Some(wf.id.as_str());
        list_row = list_row.child(
            button(format!("wf-select-{}", wf.id), wf.name.clone(), p, active)
                .on_press(move |s: &mut State| s.select_workflow(id.clone())),
        );
    }
    if s.workflows.is_empty() {
        list_row = list_row.child(muted("当前工程还没有工作流；填写名称后点「新建工作流」。", p));
    }
    let mut top = panel(p).key("workflow-list-panel")
        .child(section_title("工作流", Some(format!("{} 个", s.workflows.len())), p))
        .child(list_row)
        .child(
            row()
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
                    button("workflow-create", "新建工作流", p, false)
                        .disabled(s.project_id.is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.create_workflow()),
                )
                .child(
                    purple_button("workflow-save", "保存", p)
                        .disabled(s.current_workflow().is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.save_workflow()),
                )
                .child(
                    danger_button("workflow-delete", "删除", p)
                        .disabled(s.current_workflow().is_none() || s.action_pending)
                        .on_press(|s: &mut State| s.delete_workflow()),
                ),
        );
    if let Some(msg) = &s.workflow_message {
        top = top.child(
            text(msg.clone()).font(theme::LABEL).color(if s.workflow_dirty { p.warn } else { p.ok }),
        );
    }
    out = out.child(top);

    if let Some(doc) = &s.workflow_doc {
        let nodes = workflow::nodes(doc).to_vec();
        let edges = workflow::edges(doc);
        let layout = workflow::layout(doc, &s.workflow_layout);
        let max_y = layout.values().map(|(_, y)| y + 96.0).fold(360.0_f32, f32::max);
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
                draw_dag_shape(canvas_w, canvas_h, &edge_nodes, &edge_edges, &edge_layout, &pal)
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
            let id_move = id.clone();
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
                .fill(if selected { c(0x1c, 0x1a, 0x30) } else { p.card })
                .border(1.5, if selected { p.accent_alt } else { p.accent.alpha(0.55) })
                .shadow(1.0, 5.0, p.shadow_alt)
                .on_press(move |s: &mut State| s.select_workflow_node(id_click.clone()))
                .on_drag(move |s: &mut State, d: &mut rune::Drag, _tx: &mut rune::Tx| match d.phase {
                    Phase::Down => {
                        s.select_workflow_node(id_down.clone());
                        let pos = s.workflow_node_pos(&id_down);
                        s.workflow_drag = Some((id_down.clone(), pos));
                    }
                    Phase::Move => {
                        if let Some((id, pos)) = s.workflow_drag.clone() {
                            let nx = (pos.0 + d.dx).clamp(4.0, canvas_w - 180.0);
                            let ny = (pos.1 + d.dy).clamp(4.0, canvas_h - 74.0);
                            s.workflow_layout.insert(id, (nx, ny));
                            if let Some(cur) = &mut s.workflow_drag {
                                cur.1 = (nx, ny);
                            }
                        }
                    }
                    Phase::Up => {
                        if let Some((_, pos)) = &s.workflow_drag {
                            let pos = *pos;
                            s.workflow_layout.insert(id_move.clone(), pos);
                        }
                        s.workflow_drag = None;
                    }
                })
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(5.0)
                        .child(text(id.clone()).font(theme::MONO).color(p.accent_alt_strong))
                        .child(badge(kind, p.accent, p))
                        .child(el().grow(1.0)),
                )
                .child(
                    text(if prompt.trim().is_empty() { label } else { prompt })
                        .font(theme::small())
                        .color(p.text)
                        .truncate(),
                );
            dag = dag.child(node_el);
        }
        if nodes.is_empty() {
            dag = dag.child(
                el()
                    .absolute(20.0, 20.0)
                    .child(muted("还没有节点；点下方「＋ 节点」。", p)),
            );
        }
        let dag_scroll = row()
            .w_full()
            .gap(0.0)
            .scroll_x()
            .child(dag);
        out = out.child(
            panel(p)
                .key("workflow-dag-panel")
                .child(section_title(
                    "DAG 画布",
                    Some(format!("{} 个节点 · {} 条依赖 · 拖动节点布局", nodes.len(), edges.len())),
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
                        .on_press(|s: &mut State| {
                            s.ensure_workflow_doc();
                            let id = if let Some(doc) = &mut s.workflow_doc {
                                let id = workflow::add_node(doc);
                                s.workflow_dirty = true;
                                s.workflow_message = Some("已添加节点（未保存）".into());
                                id
                            } else {
                                return;
                            };
                            s.workflow_selected_node = Some(id);
                            s.workflow_node_prompt = TextEdit::default();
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
                                .on_press(|s: &mut State| {
                                    if let Some(id) = s.workflow_selected_node.clone() {
                                        s.workflow_mutate(|doc| {
                                            workflow::cycle_kind(doc, &id);
                                        });
                                    }
                                }),
                        )
                        .child(
                            danger_button("workflow-node-delete", "删除节点", p).on_press(|s: &mut State| {
                                if let Some(id) = s.workflow_selected_node.clone() {
                                    s.workflow_mutate(|doc| {
                                        workflow::remove_node(doc, &id);
                                    });
                                    s.workflow_selected_node = None;
                                }
                            }),
                        ),
                );
                node_panel = node_panel.child(
                    row()
                        .key("workflow-node-prompt-row")
                        .w_full()
                        .gap(6.0)
                        .items_start()
                        .child(
                            area_field(&s.workflow_node_prompt, "workflow-node-prompt", "节点提示词，可用 {{input.key}} / {{节点id.text}}", 66.0, p)
                                .on_edit(|s: &mut State| &mut s.workflow_node_prompt)
                                .grow(1.0),
                        )
                        .child(
                            button("workflow-node-apply", "更新提示词", p, true)
                                .on_press(|s: &mut State| s.apply_workflow_node_prompt()),
                        ),
                );
                let mut dep_row = row().key("workflow-node-deps").w_full().gap(5.0).center_y().flex_wrap()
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
                        button(format!("workflow-dep-{}-{}", sel, oid), format!("⟵ {oid}"), p, active)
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
                node_panel = node_panel.child(muted("选中的节点已不存在。", p).key("workflow-node-gone"));
            }
        } else {
            node_panel = node_panel.child(muted("点击画布上的节点编辑类型、提示词和依赖；拖动可移动节点。", p).key("workflow-node-empty"));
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
                    area_field(&s.workflow_input, "workflow-input", "输入 JSON，例如 {\"topic\":\"雨夜\"}", 58.0, p)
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
                    danger_button("workflow-run-cancel", "取消", p)
                        .on_press(move |s: &mut State| {
                            s.request_action(Action::CancelWorkflowRun {
                                id: cancel_id.clone(),
                            });
                        })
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
                row_run = row_run.child(text(er.clone()).font(theme::small()).color(p.danger).truncate());
            }
            let mut run_card = inset_card(p).key(format!("workflow-run-card-{}", run.id)).child(row_run);
            if !run.output.is_null() && run.output != serde_json::json!({}) {
                let pretty = serde_json::to_string(&run.output).unwrap_or_default();
                let snippet: String = pretty.chars().take(200).collect();
                run_card = run_card.child(muted(format!("输出：{snippet}"), p).truncate());
            }
            run_panel = run_panel.child(run_card);
        }
        if s.workflow_runs.is_empty() {
            run_panel = run_panel.child(muted("还没有运行记录。", p));
        }
        out = out.child(run_panel);
    } else if s.project_id.is_some() {
        out = out.child(panel(p).child(muted("还没有选中工作流；先新建一个。", p)));
    }
    out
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
        shape = shape
            .line(end, left, 1.6, LineCap::Round, p.accent)
            .line(end, right, 1.6, LineCap::Round, p.accent);
    }
    let _ = nodes;
    shape
}

fn config_characters(s: &State, p: &Palette) -> El {
    let mut characters_panel = panel(p).child(section_title(
        "角色卡",
        Some(format!("{} 张", s.characters.len())),
        p,
    ));
    characters_panel = characters_panel.child(muted(
        "角色卡按工程保存，供提示词注入保持人物一致性。",
        p,
    ));
    if s.characters.is_empty() {
        characters_panel = characters_panel.child(muted("当前工程还没有角色卡。", p));
    }
    for character in &s.characters {
        let desc = character
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "—".into());
        characters_panel = characters_panel.child(
            inset_card(p)
                .child(text(character.name.clone()).font(theme::TITLE).color(p.text))
                .child(muted(desc, p).wrap()),
        );
    }
    col().w_full().gap(8.0).child(characters_panel)
}
