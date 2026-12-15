//! SDWorkflow Rune 原生桌面壳 M0 验证程序。
//!
//! 只验证 Rune 在 Windows 上的原生窗口、中文渲染、基础交互和 headless 工具链，
//! 尚未接业务 API。完成后由正式工作台视图替换。

#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

use rune::tok::{self, motion, type_};
use rune::{AppSpec, Cx, El, col, el, row, text};

const TABS: [&str; 9] = [
    "文件", "剪辑", "审阅", "任务", "3D", "素材源", "平台", "导出", "配置",
];

struct State {
    tab: usize,
    dark: bool,
    clicks: u32,
}

impl Default for State {
    fn default() -> Self {
        State {
            tab: 1,
            dark: true,
            clicks: 0,
        }
    }
}

fn tab_button(index: usize, s: &State, t: &tok::Theme) -> El {
    let active = s.tab == index;
    el()
        .key(format!("tab-{index}"))
        .role("tab")
        .label(TABS[index])
        .focusable(true)
        .press_on_return()
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(if active { tok::accent(0, s.dark) } else { t.card })
        .hover_fill(t.hover)
        .on_press(move |s: &mut State| s.tab = index)
        .child(
            text(TABS[index])
                .font(type_::LABEL)
                .color(if active { t.bg } else { t.text }),
        )
}

fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let t = tok::theme(s.dark);
    let accent = tok::accent(0, s.dark);
    let sidebar = col()
        .w(220.0)
        .h_full()
        .padding(12.0)
        .gap(8.0)
        .fill(t.card)
        .child(
            text("SDWorkflow")
                .font(type_::TITLE)
                .color(accent),
        )
        .child(
            text("Rune 原生桌面验证")
                .font(type_::BODY)
                .color(t.text_secondary),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    el()
                        .key("toggle-theme")
                        .role("button")
                        .label("切换深色模式")
                        .focusable(true)
                        .press_on_return()
                        .px(12.0)
                        .py(8.0)
                        .radius(8.0)
                        .fill(accent)
                        .hover_fill(t.hover)
                        .on_press(|s: &mut State| s.dark = !s.dark)
                        .child(
                            text(if s.dark { "切到浅色" } else { "切到深色" })
                                .font(type_::LABEL)
                                .color(t.bg),
                        ),
                ),
        )
        .child(
            el()
                .key("click-counter")
                .role("button")
                .label("测试点击")
                .focusable(true)
                .press_on_return()
                .px(12.0)
                .py(8.0)
                .radius(8.0)
                .fill(t.control_track)
                .hover_fill(t.hover)
                .press_fill(t.press)
                .on_press(|s: &mut State| s.clicks += 1)
                .child(
                    text(format!("点击次数：{}", s.clicks))
                        .font(type_::LABEL)
                        .color(t.text),
                ),
        );

    let tabs = row()
        .w_full()
        .gap(6.0)
        .padding(8.0)
        .fill(t.bg)
        .children((0..TABS.len()).map(|i| tab_button(i, s, &t)));

    let main = col()
        .grow(1.0)
        .min_h(0.0)
        .padding(24.0)
        .gap(14.0)
        .fill(t.bg)
        .child(text(format!("当前工作台：{}", TABS[s.tab])).font(type_::TITLE).color(t.text))
        .child(
            text("原生 GPU 渲染 / 中文显示 / 按钮交互 / 深色浅色切换")
                .font(type_::BODY)
                .color(t.text_secondary),
        )
        .child(
            col()
                .w_full()
                .max_w(760.0)
                .padding(18.0)
                .gap(10.0)
                .radius(12.0)
                .fill(t.card)
                .border(1.0, t.card_border)
                .child(text("M0 可行性检查项").font(type_::LABEL).color(t.text))
                .child(text("• Windows 10/11 原生窗口启动与 GPU/CPU 回退").font(type_::BODY).color(t.text_secondary))
                .child(text("• 中文字体与中文输入法").font(type_::BODY).color(t.text_secondary))
                .child(text("• 系统托盘 / 单实例 / 拖放 / 通知").font(type_::BODY).color(t.text_secondary))
                .child(text("• 与 sdwd --service 的 HTTP / SSE 通信").font(type_::BODY).color(t.text_secondary)),
        );

    let body = row().w_full().h_full().min_h(0.0).child(sidebar).child(main);
    col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(tabs)
        .child(el().h(1.0).w_full().fill(t.separator))
        .child(body.grow(1.0))
        .motion(motion::SNAPPY)
}

fn main() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = dotenvy::from_path(dir.join(".env"));
        }
    }
    let _ = dotenvy::dotenv();
    rune::run(AppSpec::<State> {
        min_size: Some((960.0, 640.0)),
        families: ("Microsoft YaHei UI, Segoe UI, Inter", "Consolas"),
        scenes: &[
            ("default", |_| {}),
            ("light", |s| s.dark = false),
            ("config", |s| s.tab = 8),
        ],
        ..AppSpec::new("SDWorkflow — Rune 验证", (1280.0, 820.0), State::default, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn tabs_theme_and_counter_work_headlessly() {
        let mut rt = Runtime::new(State::default(), view, (1280.0, 820.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("tab-0").is_some());
        assert!(rt.find("click-counter").is_some());

        let (x, y) = rt.find("click-counter").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.clicks, 1);

        let (x, y) = rt.find("toggle-theme").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.dark);

        let (x, y) = rt.find("tab-8").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.tab, 8);
    }
}
