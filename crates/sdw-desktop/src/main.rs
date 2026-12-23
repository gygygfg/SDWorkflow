//! SDWorkflow Rune 原生桌面端。
//!
//! 连接 `sdwd --service` 的 `/api/v1`，用 Rune 原生 GPU 视图渲染全部九个工作台。
//! 启动前可从同目录 `.env` 读取 `SDW_ADDR` / `SDW_DESKTOP_API` / `SDW_TOKEN`。

#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod app;
mod jianying_launcher;
mod job_fields;
mod model;
mod photo;
mod scene3d;
mod system_files;
mod theme;
mod timeline;
mod ui;
mod video_preview;
mod workflow;

const APP_ICON_PNG: &[u8] = include_bytes!("../../sdwd/assets/app.png");

/// 托盘图标与菜单：左键/「显示主窗口」恢复窗口，「退出」结束前台进程。
fn install_tray(handle: rune::AppHandle<app::State>) -> Option<rune::Tray> {
    let icon = rune::TrayIcon::from_png_resized(APP_ICON_PNG, 32)
        .ok()?
        .with_representation(rune::TrayIcon::from_png_resized(APP_ICON_PNG, 16).ok()?);
    let spec = rune::TraySpec::new(app::APP_INSTANCE_ID, "SDWorkflow", icon)
        .tooltip("SDWorkflow")
        .menu(vec![
            rune::TrayItem::Action {
                id: "show".into(),
                label: "显示主窗口".into(),
                enabled: true,
            },
            rune::TrayItem::Separator,
            rune::TrayItem::Action {
                id: "quit".into(),
                label: "退出".into(),
                enabled: true,
            },
        ]);
    match rune::Tray::new(spec, move |event| match event {
        rune::TrayEvent::Activate { .. } => handle.open(),
        rune::TrayEvent::Menu(id) if id == "show" => handle.open(),
        rune::TrayEvent::Menu(id) if id == "quit" => handle.quit(),
        _ => {}
    }) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("tray: {error}");
            None
        }
    }
}

/// 真正退出原生桌面端时，顺手结束同目录 `sdwd.exe --service` 后台服务；
/// 默认托盘关窗不触发退出，服务继续跑。
fn stop_service() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = current.parent() else {
        return;
    };
    let candidates: Vec<std::path::PathBuf> = match std::env::var("SDW_SERVICE_EXE") {
        Ok(path) if !path.trim().is_empty() => vec![std::path::PathBuf::from(path)],
        _ => {
            let mut names = vec!["sdwd"];
            if cfg!(windows) {
                names = vec!["sdwd.exe", "SDWorkflow.exe"];
            }
            names
                .into_iter()
                .map(|name| dir.join(name))
                .filter(|path| path != &current && path.is_file())
                .collect()
        }
    };
    let Some(service_exe) = candidates.into_iter().next() else {
        return;
    };
    let mut command = std::process::Command::new(service_exe);
    command
        .arg("--stop-service")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let _ = command.status();
}

fn on_quit(state: &mut app::State, _: &mut rune::Tx) {
    app::flush_window_placement(state);
    stop_service();
}

fn chinese_label(label: rune::Label<'_>) -> Option<String> {
    Some(
        match label {
            rune::Label::Cut => "剪切",
            rune::Label::Copy => "复制",
            rune::Label::Paste => "粘贴",
            rune::Label::SelectAll => "全选",
            rune::Label::Undo => "撤销",
            rune::Label::Redo => "重做",
            rune::Label::LearnSpelling => "添加到词典",
            rune::Label::NoGuesses => "没有拼写建议",
            rune::Label::Spellcheck => "拼写检查",
            rune::Label::SpellcheckLanguages => "拼写检查语言",
            rune::Label::Menu("Edit") => "编辑",
            rune::Label::Menu("Window") => "窗口",
            rune::Label::Minimize => "最小化",
            rune::Label::Maximize => "最大化",
            rune::Label::Restore => "还原",
            rune::Label::Zoom => "缩放",
            rune::Label::Close => "关闭",
            rune::Label::BringAllToFront => "前置全部窗口",
            rune::Label::StartDictation => "开始听写",
            rune::Label::EmojiAndSymbols => "表情符号",
            rune::Label::SpellingAndGrammar => "拼写和语法",
            rune::Label::CheckSpellingWhileTyping => "键入时检查拼写",
            rune::Label::Substitutions => "文本替换建议",
            rune::Label::SmartQuotes => "智能引号",
            rune::Label::SmartDashes => "智能破折号",
            rune::Label::TextReplacement => "文本替换",
            rune::Label::About(name) => return Some(format!("关于 {name}")),
            rune::Label::Services => "服务",
            rune::Label::Hide(name) => return Some(format!("隐藏 {name}")),
            rune::Label::HideOthers => "隐藏其他",
            rune::Label::ShowAll => "全部显示",
            rune::Label::Quit(name) => return Some(format!("退出 {name}")),
            rune::Label::MoreNestedLines(lines) => {
                return Some(format!("另有 {lines} 行嵌套内容"));
            }
            rune::Label::OpenLink => "打开链接",
            rune::Label::CopyLink => "复制链接",
            rune::Label::SaveImageAs => "图片另存为…",
            rune::Label::CopyImage => "复制图片",
            rune::Label::CopyImageAddress => "复制图片地址",
            rune::Label::Clear => "清除",
            rune::Label::CloseTab => "关闭标签页",
            rune::Label::Working => "工作中",
            rune::Label::NeedsAttention => "需要处理",
            rune::Label::Unread => "未读",
            rune::Label::Failed => "失败",
            rune::Label::Saved => "已保存",
            rune::Label::Loading => "加载中",
            rune::Label::Search(None) => "搜索",
            rune::Label::Search(Some(name)) => return Some(format!("搜索 {name}")),
            rune::Label::ZoomIn => "放大",
            rune::Label::ZoomOut => "缩小",
            rune::Label::ZoomToFit => "适应窗口",
            rune::Label::ContextMenu => "上下文菜单",
            rune::Label::MoveUp => "上移",
            rune::Label::MoveDown => "下移",
            rune::Label::PreviousMatch => "上一个匹配",
            rune::Label::NextMatch => "下一个匹配",
            rune::Label::NoMatches => "没有匹配项",
            rune::Label::MatchCount(current, total) => {
                return Some(format!("第 {current} 个，共 {total} 个"));
            }
            rune::Label::ExpandFold(line) => return Some(format!("展开第 {line} 行折叠")),
            rune::Label::CollapseFold(line) => return Some(format!("折叠第 {line} 行")),
            rune::Label::Language(_) | rune::Label::Key(_) | rune::Label::Menu(_) => {
                return None;
            }
            _ => return None,
        }
        .to_owned(),
    )
}

fn configure_rune_labels() {
    rune::labels::set_locale("zh-CN");
    rune::set_labels(chinese_label);
}

fn configure_headless_temp_dir() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let tmp = dir.join("rune-headless-tmp");
    if std::env::temp_dir() == tmp {
        return;
    }
    if std::fs::create_dir_all(&tmp).is_err() {
        return;
    }
    let mut command = std::process::Command::new(&exe);
    command.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.env("TMPDIR", &tmp);
        let error = command.exec();
        eprintln!("切换 headless 临时目录失败，继续使用系统临时目录: {error}");
    }
    #[cfg(windows)]
    {
        command.env("TEMP", &tmp).env("TMP", &tmp);
        match command.status() {
            Ok(status) => std::process::exit(status.code().unwrap_or(1)),
            Err(error) => {
                eprintln!("切换 headless 临时目录失败，继续使用系统临时目录: {error}");
            }
        }
    }
}

fn main() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = dotenvy::from_path(dir.join(".env"));
        }
    }
    let _ = dotenvy::dotenv();
    let headless = rune::is_headless();
    if headless {
        configure_headless_temp_dir();
    }
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    #[cfg(not(windows))]
    let _ = rune::set_app_icon(APP_ICON_PNG);
    configure_rune_labels();
    if !headless && !rune::single_instance(app::APP_INSTANCE_ID) {
        return;
    }
    let mut app = rune::App::new(app::app_spec())
        .keep_running()
        .on_close_request(app::close_request);
    if !headless {
        app = app.on_placement(app::on_window_placement);
        if let Some(placement) = app::load_window_placement() {
            app = app.window_placement(placement);
        }
    }
    // 后台线程必须经 AppHandle 唤醒：headless inspect 下裸 Waker 只解除等待，
    // 不会把窗口标记为待重绘，启动骨架会停住。
    let wake_handle = app.handle();
    let state =
        app::State::new().with_service_waker(std::sync::Arc::new(move || wake_handle.wake()));
    let app = app.with_state(state);
    if headless {
        app.run();
        return;
    }
    let app = app.on_quit(on_quit);
    let handle = app.handle();
    let reopen = handle.clone();
    let app = app.on_open_args(move |_, _, _| reopen.open());
    let _tray = install_tray(handle);
    app.run();
    rune::release_instance();
}

#[cfg(test)]
mod tests {
    use super::app::*;
    use super::configure_rune_labels;
    use crate::app::tests::fixture;
    use crate::video_preview::VideoPreview;
    use rune::{App, Env, Key, KeyEvent, Mods, Runtime};

    #[cfg(feature = "rune-inspect")]
    #[test]
    fn default_build_keeps_rune_inspect_cli_available() {
        let flags = rune::tooling::flags();
        assert!(flags.iter().any(|flag| flag.name == "--realtime"));
        assert!(flags.iter().any(|flag| flag.name == "--inspect-socket"));
    }

    #[test]
    fn startup_shows_skeleton_before_backend_is_ready() {
        let mut rt = Runtime::new(
            State::new(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.state.service_booting);
        assert!(rt.find("boot-skeleton").is_some());
        assert!(rt.find("boot-topbar").is_some());
        assert!(rt.find("boot-sidebar").is_some());
        assert!(rt.find("boot-main").is_some());
        assert!(rt.find("boot-agent").is_some());
        assert!(rt.find("boot-statusbar").is_some());
        assert!(rt.find("boot-notice").is_some());
        assert!(rt.find("tab-files").is_none());

        let top = rect_of(&rt, "boot-topbar");
        let side = rect_of(&rt, "boot-sidebar");
        let main = rect_of(&rt, "boot-main");
        let agent = rect_of(&rt, "boot-agent");
        let status = rect_of(&rt, "boot-statusbar");
        assert!(top[3] > 0.0 && side[2] > 0.0 && main[2] > 0.0 && agent[2] > 0.0);
        assert!(side[0] >= top[0] && main[0] >= side[0] + side[2] - 1.0);
        assert!(agent[0] >= main[0] + main[2] - 1.0);
        assert!(status[1] >= side[1] + side[3] - 1.0);

        rt.update(|state, _| {
            state.service_booting = false;
            state.service_error = Some("无法连接本地服务".into());
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("boot-skeleton").is_some());
        assert!(rt.find("boot-retry").is_some());
        assert!(rt.find("boot-detail").is_some());

        rt.update(|state, _| {
            state.service_error = None;
            state.health = fixture().health;
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("boot-skeleton").is_none());
        assert!(rt.find("tab-files").is_some());
    }

    #[test]
    fn tabs_alt_keys_and_filters_work_headlessly() {
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("tab-files").is_some());
        assert!(rt.find("tab-editor").is_some());
        assert!(rt.find("tab-config").is_some());

        rt.click("tab-files");
        assert_eq!(rt.state.tab, Tab::Files);
        assert!(rt.find("create-project").is_some());

        rt.click("tab-review");
        assert_eq!(rt.state.tab, Tab::Review);
        assert!(rt.find("review-filter-pending").is_some());

        rt.click("review-filter-all");
        assert_eq!(rt.state.review_filter, 0);

        rt.click("review-detail-a1");
        assert_eq!(rt.state.review_detail_id.as_deref(), Some("a1"));
        rt.click("review-detail-close");
        assert!(rt.state.review_detail_id.is_none());

        rt.click("tab-editor");
        rt.click("asset-a2");
        assert_eq!(rt.state.selected_asset_id.as_deref(), Some("a2"));

        rt.click("project-select");
        assert!(rt.state.project_menu_open);
        rt.click("project-option-p2");
        assert_eq!(rt.state.project_id.as_deref(), Some("p2"));
        assert!(!rt.state.project_menu_open);

        rt.click("agent-toggle");
        assert!(rt.state.agent_collapsed);
        rt.click("agent-toggle");
        assert!(!rt.state.agent_collapsed);

        rt.click("tab-sources");
        rt.click("sources-verified-only");
        assert!(rt.state.source_verified_only);

        rt.click("tab-config");
        rt.click("config-cat-agent");
        assert_eq!(rt.state.config_cat, ConfigCat::Agent);
        rt.click("agent-approval-all");
        assert_eq!(rt.state.agent_approval_mode, "all");
        assert!(rt.state.agent_approval_dirty);
    }

    #[test]
    fn config_update_shows_install_button_when_available() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = crate::app::ConfigCat::Update;
        s.update = Some(serde_json::json!({
            "current_version": "2.0.0",
            "configured": true,
            "available": true,
            "latest_version": "2.1.0"
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("update-check").is_some());
        assert!(
            rt.find("update-apply").is_some(),
            "有新版本时应显示安装按钮"
        );
        rt.click("update-apply");

        let mut up_to_date = fixture();
        up_to_date.tab = Tab::Config;
        up_to_date.config_cat = crate::app::ConfigCat::Update;
        up_to_date.update = Some(serde_json::json!({
            "current_version": "2.1.0",
            "configured": true,
            "available": false,
            "latest_version": "2.1.0"
        }));
        let mut rt = Runtime::new(
            up_to_date,
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(
            rt.find("update-apply").is_none(),
            "已是最新时不应显示安装按钮"
        );
    }

    #[test]
    fn job_detail_renders_model_parameters_and_seed_as_fields() {
        let mut s = fixture();
        s.tab = Tab::Jobs;
        s.job_selected = Some("j1".into());
        s.jobs[0].state = "succeeded".into();
        s.jobs[0].input = serde_json::json!({
            "prompt": "雨夜天台",
            "width": 1024,
            "height": 1024,
            "ai_refine": true,
            "seed": 42
        });
        s.jobs[0].output = serde_json::json!({
            "asset_id": "a1",
            "provider": "ark",
            "model": "doubao-seedream-5-0-flash-260915",
            "seed": 42,
            "execution": {
                "provider": "ark",
                "model": "doubao-seedream-5-0-flash-260915",
                "width": 1024,
                "height": 1024,
                "seed": 42,
                "seeds": [42],
                "parameters": {"steps": 28, "sampler": "euler"},
                "prompt": {
                    "final_chars": 230,
                    "skill": {
                        "id": "volcengine-seedream",
                        "source_kind": "official"
                    }
                }
            }
        });

        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("job-input-detail").is_some());
        assert!(rt.find("job-output-detail").is_some());
        let elements = rt.elements();
        let input_fields = elements
            .iter()
            .filter(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("job-input-field-"))
            })
            .count();
        let output_fields = elements
            .iter()
            .filter(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("job-output-field-"))
            })
            .count();
        assert!(input_fields >= 4, "input fields: {input_fields}");
        assert!(output_fields >= 8, "output fields: {output_fields}");
    }

    #[test]
    fn config_page_scrolls_with_mouse_wheel() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = crate::app::ConfigCat::Agent;
        s.agent_approval_mode = "tools".into();
        s.agent_tools = (0..40)
            .map(|i| crate::model::AgentTool {
                name: format!("tool_{i:02}"),
                description: "测试工具".into(),
            })
            .collect();
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 700.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let max = rt
            .scroll_max_f64("desk-main-config")
            .expect("config main should be a scroll container");
        assert!(max.1 > 0.0, "config content should overflow: {max:?}");
        let main = rect_of(&rt, "desk-main-config");
        rt.wheel(main[0] + main[2] * 0.5, main[1] + main[3] * 0.5, -200.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let offset = rt
            .scroll_offset_f64("desk-main-config")
            .expect("config main scroll offset");
        assert!(
            offset.1 > 0.0,
            "config page should scroll on mouse wheel: {offset:?}"
        );
    }

    #[test]
    fn config_models_page_scrolls_and_shows_scrollbar() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = crate::app::ConfigCat::Models;
        s.models = Some(crate::model::ModelsResponse {
            root: "C:\\models".into(),
            items: (0..18)
                .map(|i| crate::model::ModelItem {
                    id: format!("model-{i:02}"),
                    title: format!("本地模型 {i:02}"),
                    size_bytes: 5 * 1024 * 1024 * 1024,
                    target: format!("video/model-{i:02}.safetensors"),
                    installed: i % 2 == 0,
                    verified: i % 4 == 0,
                    group_id: if i % 2 == 0 { "video" } else { "image" }.into(),
                    group_label: if i % 2 == 0 {
                        "视频生成"
                    } else {
                        "图像生成"
                    }
                    .into(),
                    state: if i % 2 == 0 { "verified" } else { "missing" }.into(),
                    ..Default::default()
                })
                .collect(),
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 700.0), Env::new(true, 1.0));
        rt.frame(0.0);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let max = rt
            .scroll_max_f64("desk-main-config")
            .expect("models main should be a scroll container");
        assert!(max.1 > 0.0, "models content should overflow: {max:?}");
        assert!(rt.find("model-group-video").is_some());
        assert!(rt.find("model-group-image").is_some());
        assert!(rt.find("model-download-model-01").is_some());
        let outer = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("desk-main-config-scroll-area"))
            .expect("models main scroll area wrapper");
        let bar = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("scroll-bar"))
            .expect("models page should mount a vertical scrollbar");
        assert!(
            bar.rect[2] >= 6.0 && bar.rect[3] > 50.0,
            "scrollbar geometry: {:?}",
            bar.rect
        );
        assert!(
            bar.opacity > 0.9,
            "scrollbar should stay visible: {}",
            bar.opacity
        );
        assert!(
            bar.rect[0] >= outer.rect[0]
                && bar.rect[0] + bar.rect[2] <= outer.rect[0] + outer.rect[2] + 1.0,
            "scrollbar must stay inside its scroll area: bar={:?} outer={:?}",
            bar.rect,
            outer.rect
        );

        let main = rect_of(&rt, "desk-main-config");
        rt.wheel(main[0] + main[2] * 0.45, main[1] + main[3] * 0.5, -200.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let offset = rt
            .scroll_offset_f64("desk-main-config")
            .expect("models main scroll offset");
        assert!(
            offset.1 > 0.0,
            "models page should scroll on mouse wheel: {offset:?}"
        );
    }

    fn rect_of(rt: &Runtime<State>, key: &str) -> [f32; 4] {
        rt.elements()
            .iter()
            .find(|e| {
                e.key.as_deref() == Some(key)
                    || e.path.ends_with(&format!("/{key}"))
                    || e.path == key
            })
            .unwrap_or_else(|| panic!("missing keyed element {key}"))
            .rect
    }

    fn drag_key(rt: &mut Runtime<State>, key: &str, dx: f32, dy: f32) {
        let rect = rect_of(rt, key);
        let x = rect[0] + rect[2] * 0.5;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_move(x + dx, y + dy);
        rt.pointer_up(x + dx, y + dy);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn all_desks_render_without_overlapping_shell_controls() {
        for tab in Tab::ALL {
            let mut state = fixture();
            state.tab = tab;
            let mut rt = Runtime::new(state, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
            rt.frame(0.0);
            assert!(rt.find("brand").is_some(), "{tab:?}");
            assert!(rt.find("queue-badge").is_some(), "{tab:?}");
            assert!(rt.find("agent-toggle").is_some(), "{tab:?}");
            let top = rect_of(&rt, "topbar");
            let status = rect_of(&rt, "statusbar");
            let side = rect_of(&rt, &format!("desk-sidebar-{}", tab.id()));
            let main = rect_of(&rt, &format!("desk-main-{}", tab.id()));
            let agent = rect_of(&rt, "agent-dock");
            assert!(
                top[1] + top[3] <= side[1] + 1.0,
                "topbar overlaps sidebar on {tab:?}"
            );
            assert!(
                side[1] + side[3] <= status[1] + 1.0,
                "sidebar overlaps statusbar on {tab:?}"
            );
            assert!(
                side[0] + side[2] <= main[0] + 1.0,
                "sidebar overlaps main on {tab:?}: {side:?} {main:?}"
            );
            assert!(
                main[0] + main[2] <= agent[0] + 1.0,
                "main overlaps agent on {tab:?}: {main:?} {agent:?}"
            );
            assert!(
                agent[0] + agent[2] <= 1441.0,
                "agent dock overflows window on {tab:?}: {agent:?}"
            );

            let ordered = [
                "brand",
                "project-select",
                "manage-projects",
                "new-project",
                "tab-files",
                "tab-editor",
                "tab-review",
                "tab-jobs",
                "tab-blockout",
                "tab-sources",
                "tab-platforms",
                "tab-exports",
                "tab-config",
                "agent-toggle",
                "queue-badge",
            ];
            let mut prev_right = 0.0_f32;
            for key in ordered {
                let r = rect_of(&rt, key);
                assert!(
                    r[0] + 0.5 >= prev_right,
                    "topbar controls overlap on {tab:?}: before {key} ({r:?}) prev_right={prev_right}"
                );
                prev_right = r[0] + r[2];
            }
        }
    }

    #[test]
    fn status_error_uses_stable_instant_message_slot_when_switching_tabs() {
        let mut state = fixture();
        state.action_error = Some("登录失败：无法连接服务".into());
        let mut rt = Runtime::new(state, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let bar_before = rect_of(&rt, "statusbar");
        let slot_before = rect_of(&rt, "status-message");
        assert!(
            slot_before[2] > 0.0,
            "status message slot should occupy spare width"
        );

        rt.click("tab-files");
        rt.frame(0.0);
        assert!(rt.state.action_error.is_none());
        let bar_after = rect_of(&rt, "statusbar");
        let slot_after = rect_of(&rt, "status-message");
        for (before, after) in bar_before.iter().zip(bar_after.iter()) {
            assert!(
                (before - after).abs() <= 0.5,
                "statusbar moved on tab switch"
            );
        }
        for (before, after) in slot_before.iter().zip(slot_after.iter()) {
            assert!(
                (before - after).abs() <= 0.5,
                "status message slot changed geometry: {slot_before:?} -> {slot_after:?}"
            );
        }
    }

    #[test]
    fn native_editors_drive_photo_timeline_blockout_workflow_prompt_publish_adobe() {
        use crate::app::{EditorView, PhotoTool};
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);

        // 时间轴：加入素材、字幕、拖动片段，保存按钮可点。
        rt.click("tab-editor");
        rt.click("asset-a2");
        assert_eq!(rt.state.selected_asset_id.as_deref(), Some("a2"));
        let before = crate::timeline::clip_count(rt.state.timeline_doc.as_ref().unwrap());
        rt.click("preview-add-timeline");
        assert!(rt.state.timeline_dirty);
        assert_eq!(
            crate::timeline::clip_count(rt.state.timeline_doc.as_ref().unwrap()),
            before + 1
        );
        rt.state.subtitle_input = rune::TextEdit::new("新的字幕");
        rt.click("timeline-add-subtitle");
        assert!(rt.state.selected_clip_id.is_some());
        // 拖动第一个片段
        if let Some((x, y)) = rt.find("clip-c1") {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 60.0, y);
            rt.pointer_up(x + 60.0, y);
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.timeline_doc.is_some());

        // P 图：切到 P 图，画笔拖动产生修改。
        rt.click("editor-mode-photo");
        assert_eq!(rt.state.editor_view, EditorView::Photo);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("photo-canvas").is_some());
        rt.click("photo-tool-Eraser");
        assert_eq!(rt.state.photo_tool, PhotoTool::Eraser);
        rt.click("photo-color-1");
        assert_eq!(rt.state.photo_color, 1);
        rt.click("photo-tool-Brush");
        if let Some((x, y)) = rt.find("photo-canvas") {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 40.0, y + 12.0);
            rt.pointer_up(x + 40.0, y + 12.0);
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.photo_doc.as_ref().is_some_and(|d| d.dirty));

        // 3D 白模：拖动环绕、加对象、选中对象编辑。
        rt.click("tab-blockout");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("blockout-canvas").is_some());
        let cam_before = rt.state.blockout_scene.clone().unwrap()["camera"]["position"].clone();
        if let Some((x, y)) = rt.find("blockout-canvas") {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 30.0, y + 10.0);
            rt.pointer_up(x + 30.0, y + 10.0);
            rt.frame(1.0 / 60.0);
        }
        assert_ne!(
            cam_before,
            rt.state.blockout_scene.clone().unwrap()["camera"]["position"]
        );
        let objs_before = rt.state.blockout_scene.as_ref().unwrap()["objects"]
            .as_array()
            .unwrap()
            .len();
        rt.click("blockout-add-box");
        assert_eq!(
            rt.state.blockout_scene.as_ref().unwrap()["objects"]
                .as_array()
                .unwrap()
                .len(),
            objs_before + 1
        );

        // 配置 → 提示词
        rt.click("tab-config");
        rt.click("config-cat-prompts");
        assert!(rt.find("prompt-edit").is_some());
        assert!(rt.find("prompt-compile").is_none());
        rt.click("prompt-edit");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("prompt-dialog-box").is_some());
        assert!(rt.find("prompt-compile").is_some());
        rt.state.prompt_subject = rune::TextEdit::new("雨夜剑客");
        rt.click("prompt-provider");
        assert_eq!(rt.state.prompt_provider, 1);
        assert!(rt.find("prompt-characters-select").is_some());
        rt.click("prompt-characters-select");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("resource-picker-box").is_some());
        rt.click("resource-picker-item-a1");
        rt.click("resource-picker-confirm");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.prompt_character_ids.contains(&"a1".into()));
        assert!(rt.find("prompt-style-select").is_some());
        rt.click("prompt-style-select");
        rt.frame(1.0 / 60.0);
        rt.click("resource-picker-item-style1");
        rt.click("resource-picker-confirm");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.prompt_style_id.as_deref(), Some("style1"));
        rt.click("prompt-compile");
        rt.click("prompt-close");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("prompt-dialog-box").is_none());

        // 配置 → 工作流 DAG
        rt.click("config-cat-workflows");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("wf-node-n1").is_none());
        assert!(rt.find("wf-select-w1").is_some());
        rt.click("wf-select-w1");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("workflow-dialog-box").is_some());
        assert!(rt.find("wf-node-n1").is_some());
        assert!(rt.find("workflow-dag-edges").is_some());
        let nodes_before = crate::workflow::nodes(rt.state.workflow_doc.as_ref().unwrap()).len();
        rt.click("workflow-add-node");
        assert_eq!(
            crate::workflow::nodes(rt.state.workflow_doc.as_ref().unwrap()).len(),
            nodes_before + 1
        );
        rt.click("wf-node-n2");
        assert_eq!(rt.state.workflow_selected_node.as_deref(), Some("n2"));
        rt.state.workflow_node_prompt = rune::TextEdit::new("新的节点提示词");
        rt.click("workflow-node-apply");
        let n2 = crate::workflow::find_node(rt.state.workflow_doc.as_ref().unwrap(), "n2").unwrap();
        assert_eq!(crate::workflow::node_prompt(n2), "新的节点提示词");
        // 拖动节点
        if let Some((x, y)) = rt.find("wf-node-n1") {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 40.0, y + 15.0);
            rt.pointer_up(x + 40.0, y + 15.0);
            rt.frame(1.0 / 60.0);
        }
        assert!(!rt.state.workflow_layout.is_empty());
        let moved = crate::workflow::find_node(rt.state.workflow_doc.as_ref().unwrap(), "n1")
            .and_then(crate::workflow::node_position);
        assert!(moved.is_some(), "节点位置应写回工作流文档供保存");
        assert!(rt.state.workflow_dirty);
        rt.click("workflow-close");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("workflow-dialog-box").is_none());

        // 平台发布表单
        rt.click("tab-platforms");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("publish-submit").is_some());
        assert!(rt.find("publish-asset-cycle").is_some());
        rt.state.publish_title = rune::TextEdit::new("测试发布");
        rt.click("publish-asset-cycle");
        rt.click("publish-submit");

        // Adobe 对话框
        rt.click("tab-files");
        rt.click("open-adobe-project");
        assert!(rt.state.adobe_dialog_open);
        assert!(rt.find("adobe-dialog-box").is_some());
        rt.click("adobe-close");
        assert!(!rt.state.adobe_dialog_open);
    }

    #[test]
    fn project_creative_config_category_renders_summary_and_popup_editor() {
        let mut s = fixture();
        let mut companion = s.characters[0].clone();
        companion.id = "a3".into();
        companion.name = "配角".into();
        s.characters.push(companion);
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Creative;
        s.projects[0].creative = serde_json::json!({
            "genre": "悬疑",
            "logline": "雨夜的最后一班地铁",
            "visual_style": "霓虹电影感",
            "aspect_ratio": "16:9",
            "visual_style_id": "style1",
            "character_ids": ["a1"],
            "scenes": ["雨夜天台", "旧仓库"],
            "keywords": ["霓虹", "悬疑"]
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("config-cat-creative").is_some());
        assert!(rt.find("project-creative-summary").is_some());
        assert!(rt.find("creative-edit").is_some());
        assert!(rt.find("creative-dialog-box").is_none());
        rt.click("creative-edit");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("creative-dialog-box").is_some());
        assert!(rt.find("creative-field-genre").is_some());
        assert!(rt.find("creative-field-logline").is_some());
        assert!(rt.find("creative-style-select").is_some());
        assert!(rt.find("creative-characters-select").is_some());
        assert!(rt.find("creative-scenes").is_some());
        assert!(rt.find("creative-keywords").is_some());
        assert!(rt.find("creative-save").is_some());
        let dialog = rect_of(&rt, "creative-dialog-box");
        rt.wheel(
            dialog[0] + dialog[2] * 0.5,
            dialog[1] + dialog[3] * 0.5,
            -640.0,
        );
        rt.frame(1.0 / 60.0);
        rt.click("creative-style-select");
        rt.frame(1.0 / 60.0);
        rt.click("resource-picker-item-style1");
        rt.click("resource-picker-confirm");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.creative_style_id.as_deref(), Some("style1"));
        rt.click("creative-characters-select");
        rt.frame(1.0 / 60.0);
        rt.click("resource-picker-item-a3");
        rt.click("resource-picker-confirm");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.creative_character_ids.contains(&"a1".into()));
        assert!(rt.state.creative_character_ids.contains(&"a3".into()));
        rt.click("creative-close");
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.creative_editor_open);
        assert!(rt.find("creative-dialog-box").is_none());
    }

    #[test]
    fn character_config_cards_open_popup_editor_with_three_view_selectors() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Characters;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("character-card-a1").is_some());
        assert!(rt.find("character-turnaround-0").is_none());
        rt.click("character-edit-a1");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("character-dialog-box").is_some());
        assert!(rt.find("character-turnaround-0").is_some());
        assert!(rt.find("character-turnaround-1").is_some());
        assert!(rt.find("character-turnaround-2").is_some());
        rt.click("character-turnaround-0");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("resource-picker-box").is_some());
        rt.click("resource-picker-item-a1");
        rt.click("resource-picker-confirm");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.character_turnaround[0], "a1");
        rt.click("character-close");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("character-dialog-box").is_none());
    }

    #[test]
    fn spec_keyboard_shortcuts_switch_tabs_and_escape_closes_detail() {
        let app = App::new(app_spec()).with_state(fixture());
        let mut rt = app.headless_runtime_with_on_ready((1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Text("6".into()),
            mods: Mods::ALT,
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.tab, Tab::Sources);
        rt.key(KeyEvent {
            key: Key::Text("3".into()),
            mods: Mods::ALT,
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.tab, Tab::Review);
        rt.click("review-detail-a1");
        assert!(rt.state.review_detail_id.is_some());
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.review_detail_id.is_none());
    }

    #[test]
    fn native_editor_shortcuts_and_timeline_tools_work() {
        use crate::app::{EditorView, PhotoTool, TimelineTool};
        let app = App::new(app_spec()).with_state(fixture());
        let mut rt = app.headless_runtime_with_on_ready((1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("tab-editor");
        rt.click("editor-mode-photo");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.editor_view, EditorView::Photo);

        // P 图工具快捷键与撤销/重做。
        rt.key(KeyEvent::from(Key::Text("l".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.photo_tool, PhotoTool::Line);
        rt.key(KeyEvent::from(Key::Text("c".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.photo_tool, PhotoTool::Crop);
        rt.key(KeyEvent::from(Key::Text("b".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.photo_tool, PhotoTool::Brush);
        if let Some((x, y)) = rt.find("photo-canvas") {
            rt.pointer_down(x, y);
            rt.pointer_move(x + 20.0, y + 8.0);
            rt.pointer_up(x + 20.0, y + 8.0);
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.photo_doc.as_ref().is_some_and(|d| d.has_undo()));
        let primary = Mods {
            cmd: true,
            ctrl: !cfg!(target_os = "macos"),
            ..Mods::default()
        };
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: primary,
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.photo_doc.as_ref().is_some_and(|d| d.has_redo()));
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                shift: true,
                ..primary
            },
        });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.photo_doc.as_ref().is_some_and(|d| d.has_undo()));

        // 时间轴：V/C 工具、轨道开关、删除与撤销、播放头快捷键。
        rt.click("editor-mode-timeline");
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.editor_view, EditorView::Timeline);
        assert!(rt.find("track-mute-v1").is_some());
        assert!(rt.find("track-lock-v1").is_some());
        assert!(rt.find("track-hide-v1").is_some());
        rt.click("track-mute-v1");
        assert_eq!(
            rt.state.timeline_doc.as_ref().unwrap()["tracks"][0]["muted"],
            serde_json::json!(true)
        );
        rt.key(KeyEvent::from(Key::Text("c".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.timeline_tool, TimelineTool::Razor);
        rt.key(KeyEvent::from(Key::Text("v".into())));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.timeline_tool, TimelineTool::Select);
        rt.click("clip-c1");
        assert_eq!(rt.state.selected_clip_id, None);
        rt.click("clip-c1");
        assert_eq!(rt.state.selected_clip_id.as_deref(), Some("c1"));
        rt.key(KeyEvent::from(Key::Delete));
        rt.frame(1.0 / 60.0);
        assert!(
            crate::timeline::clip_value(rt.state.timeline_doc.as_ref().unwrap(), "c1").is_none()
        );
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: primary,
        });
        rt.frame(1.0 / 60.0);
        assert!(
            crate::timeline::clip_value(rt.state.timeline_doc.as_ref().unwrap(), "c1").is_some()
        );
        rt.key(KeyEvent::from(Key::Home));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.playhead_ms, 0);
        rt.key(KeyEvent::from(Key::Right));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.playhead_ms, 100);
        rt.key(KeyEvent::from(Key::Home));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.playhead_ms, 0);
        rt.key(KeyEvent::from(Key::End));
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.playhead_ms,
            crate::timeline::duration_ms(rt.state.timeline_doc.as_ref().unwrap())
        );
    }

    #[test]
    fn agent_run_trace_and_tool_calls_are_collapsible() {
        use crate::model::AgentProgressEvent;

        let mut s = fixture();
        s.agent_detail = Some(crate::model::AgentSessionDetail {
            session: s.agent_sessions[0].clone(),
            messages: vec![
                crate::model::AgentMessage {
                    id: "m-call".into(),
                    session_id: "s1".into(),
                    role: "assistant".into(),
                    content: "先查一下数据库。".into(),
                    created_at: 2,
                    tool_calls: vec![serde_json::json!({
                        "id": "call-1",
                        "name": "db_query",
                        "arguments": { "sql": "select 1" }
                    })],
                    tool_call_id: None,
                },
                crate::model::AgentMessage {
                    id: "m-result".into(),
                    session_id: "s1".into(),
                    role: "tool".into(),
                    content: serde_json::json!({
                        "error": "参数不合法: creative 不合法"
                    })
                    .to_string(),
                    created_at: 3,
                    tool_calls: Vec::new(),
                    tool_call_id: Some("call-1".into()),
                },
            ],
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "started".into(),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "thinking".into(),
            step: Some(1),
            round: Some(1),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "tool_started".into(),
            step: Some(2),
            tool: Some("db_query".into()),
            arguments: Some(serde_json::json!({ "sql": "select 1" })),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "tool_finished".into(),
            step: Some(2),
            tool: Some("db_query".into()),
            ok: Some(false),
            elapsed_ms: Some(120),
            error: Some("参数不合法: creative 不合法".into()),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "completed".into(),
            ok: Some(true),
            elapsed_ms: Some(500),
            ..Default::default()
        });
        let run = s.agent_run.as_ref().expect("agent run");
        assert!(!run.active);
        assert_eq!(run.ok, Some(true));
        assert_eq!(run.steps.len(), 2);
        assert_eq!(run.steps[1].tool.as_deref(), Some("db_query"));
        assert_eq!(
            run.steps[1].arguments,
            Some(serde_json::json!({ "sql": "select 1" }))
        );
        assert_eq!(run.steps[1].elapsed_ms, Some(120));
        assert_eq!(
            run.steps[1].error.as_deref(),
            Some("参数不合法: creative 不合法")
        );

        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-process-m-call").is_some());
        assert!(rt.find("agent-process-tool-toggle-m-call-0").is_none());
        assert!(rt.find("agent-process-tool-error-m-call-0").is_none());
        assert!(rt.find("agent-run").is_some());
        assert!(rt.find("agent-run-step-preview-2").is_none());
        assert!(rt.find("agent-run-tool-toggle-2").is_none());
        assert!(!rt.state.agent_run_expanded);

        rt.click("agent-process-m-call");
        assert!(
            rt.state
                .agent_tool_expanded
                .contains("agent-process-m-call")
        );
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-process-thinking-toggle-m-call-0").is_some());
        assert!(rt.find("agent-process-tool-toggle-m-call-0").is_some());
        assert!(rt.find("agent-process-thinking-toggle-m-call").is_none());
        assert!(rt.find("agent-process-tools-toggle-m-call").is_none());
        assert!(rt.find("agent-process-tool-error-m-call-0").is_none());
        assert!(rt.find("agent-process-tool-args-m-call-0").is_none());
        rt.click("agent-process-thinking-toggle-m-call-0");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-process-thinking-m-call-0").is_some());
        rt.click("agent-process-tool-toggle-m-call-0");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-process-tool-error-m-call-0").is_some());
        assert!(rt.find("agent-process-tool-args-m-call-0").is_some());
        assert!(rt.find("agent-process-tool-result-m-call-0").is_some());
        assert!(rt.find("agent-process-tool-toggle-m-call-0").is_some());
        assert!(rt.find("agent-process-error-m-call-0").is_none());
        rt.click("agent-process-m-call");
        rt.frame(1.0 / 60.0);
        assert!(
            !rt.state
                .agent_tool_expanded
                .contains("agent-process-m-call")
        );

        rt.click("agent-run");
        assert!(rt.state.agent_run_expanded);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-run-thinking-toggle-1").is_some());
        assert!(rt.find("agent-run-tool-toggle-2").is_some());
        assert!(rt.find("agent-run-thinking-toggle").is_none());
        assert!(rt.find("agent-run-tools-toggle").is_none());
        assert!(rt.find("agent-run-step-preview-2").is_none());
        assert!(rt.find("agent-run-tool-error-2").is_none());
        assert!(rt.find("agent-run-tool-args-2").is_none());
        rt.click("agent-run-thinking-toggle-1");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-run-thinking-body-1").is_some());
        rt.click("agent-run-tool-toggle-2");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("agent-run-tool-error-2").is_some());
        assert!(rt.find("agent-run-tool-args-2").is_some());
        assert!(rt.find("agent-run-tool-toggle-2").is_some());
        assert!(rt.find("agent-run").is_some());
    }

    #[test]
    fn rune_context_menu_labels_are_chinese() {
        configure_rune_labels();
        assert_eq!(rune::labels::label(rune::Label::Cut), "剪切");
        assert_eq!(rune::labels::label(rune::Label::Copy), "复制");
        assert_eq!(rune::labels::label(rune::Label::Paste), "粘贴");
        assert_eq!(rune::labels::label(rune::Label::SelectAll), "全选");
        assert_eq!(rune::labels::label(rune::Label::ContextMenu), "上下文菜单");
    }

    #[test]
    fn persisted_final_answer_hides_duplicate_live_agent_process() {
        use crate::model::{AgentMessage, AgentProgressEvent, AgentSessionDetail};

        let mut s = fixture();
        s.agent_detail = Some(AgentSessionDetail {
            session: s.agent_sessions[0].clone(),
            messages: vec![
                AgentMessage {
                    id: "m-call".into(),
                    session_id: "s1".into(),
                    role: "assistant".into(),
                    content: "先查数据库。".into(),
                    created_at: 2,
                    tool_calls: vec![serde_json::json!({
                        "id": "call-1",
                        "name": "db_query",
                        "arguments": { "sql": "select 1" }
                    })],
                    tool_call_id: None,
                },
                AgentMessage {
                    id: "m-result".into(),
                    session_id: "s1".into(),
                    role: "tool".into(),
                    content: serde_json::json!({ "error": "查询失败" }).to_string(),
                    created_at: 3,
                    tool_calls: Vec::new(),
                    tool_call_id: Some("call-1".into()),
                },
                AgentMessage {
                    id: "m-final".into(),
                    session_id: "s1".into(),
                    role: "assistant".into(),
                    content: "已处理错误。".into(),
                    created_at: 4,
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                },
            ],
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "started".into(),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "completed".into(),
            ok: Some(true),
            elapsed_ms: Some(400),
            ..Default::default()
        });
        s.agent_run.as_mut().unwrap().started_at_ms = 1;

        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-process-m-call").is_some());
        assert!(rt.find("agent-msg-m-final").is_some());
        assert!(
            rt.find("agent-run").is_none(),
            "完成后的历史过程不应再叠加实时过程"
        );
    }

    #[test]
    fn live_agent_run_replaces_matching_persisted_process_group() {
        use crate::app::AgentRunTrace;
        use crate::model::{AgentMessage, AgentSessionDetail};

        let mut s = fixture();
        s.agent_detail = Some(AgentSessionDetail {
            session: s.agent_sessions[0].clone(),
            messages: vec![
                AgentMessage {
                    id: "m-live-call".into(),
                    session_id: "s1".into(),
                    role: "assistant".into(),
                    content: String::new(),
                    created_at: 101,
                    tool_calls: vec![serde_json::json!({
                        "id": "call-live",
                        "name": "ask_user",
                        "arguments": {"question": "选一个"}
                    })],
                    tool_call_id: None,
                },
                AgentMessage {
                    id: "m-live-tool".into(),
                    session_id: "s1".into(),
                    role: "tool".into(),
                    content: "{}".into(),
                    created_at: 102,
                    tool_calls: Vec::new(),
                    tool_call_id: Some("call-live".into()),
                },
            ],
        });
        s.agent_run = Some(AgentRunTrace {
            active: true,
            started_at_ms: 100,
            ..Default::default()
        });

        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-process-m-live-call").is_none());
        assert!(rt.find("agent-run").is_some());
        assert!(rt.find("agent-run-card").is_some());
    }

    #[test]
    fn agent_user_ask_dialog_renders_options_and_collects_multi_choice() {
        use crate::model::{AgentUserAsk, AgentUserAskOption};

        let mut s = fixture();
        s.agent_sending = true;
        s.action_pending = true;
        s.agent_user_ask = Some(AgentUserAsk {
            id: "ask-1".into(),
            session_id: "s1".into(),
            project_id: Some("p1".into()),
            kind: "visual_style".into(),
            question: "选择画面方向".into(),
            detail: "可多选".into(),
            options: vec![
                AgentUserAskOption {
                    value: "cyber".into(),
                    label: "赛博霓虹".into(),
                    description: "雨夜蓝紫灯光".into(),
                    group: Some("科幻".into()),
                    preview_url: None,
                },
                AgentUserAskOption {
                    value: "film".into(),
                    label: "胶片写实".into(),
                    description: "低饱和暖调".into(),
                    group: Some("写实".into()),
                    preview_url: None,
                },
            ],
            multiple: true,
            allow_cancel: true,
            created_at: 1,
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-user-ask-dialog").is_some());
        assert!(rt.find("agent-user-ask-option-0").is_some());
        assert!(rt.find("agent-user-ask-option-1").is_some());
        assert!(rt.find("agent-user-ask-cancel").is_some());
        rt.click("agent-user-ask-option-0");
        rt.click("agent-user-ask-option-1");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.agent_ask_selected.contains("cyber"));
        assert!(rt.state.agent_ask_selected.contains("film"));
        rt.click("agent-user-ask-confirm");
        assert_eq!(
            rt.state.toast.as_deref(),
            Some("测试状态：动作未发送到服务")
        );
    }

    #[test]
    fn agent_running_button_can_be_clicked_to_request_pause() {
        use crate::app::AgentRunTrace;

        let mut s = fixture();
        s.agent_sending = true;
        s.action_pending = true;
        s.agent_run = Some(AgentRunTrace {
            active: true,
            started_at_ms: 1,
            ..Default::default()
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("agent-send");
        assert_eq!(
            rt.state.toast.as_deref(),
            Some("测试状态：动作未发送到服务")
        );
    }

    #[test]
    fn agent_input_asset_reference_respects_character_limit() {
        use crate::app::{AGENT_INPUT_MAX_CHARS, AssetDragPayload};

        let mut s = fixture();
        s.agent_input = rune::TextEdit::new("x".repeat(AGENT_INPUT_MAX_CHARS - 2));
        let before = s.agent_input.text.clone();
        s.insert_agent_asset_ref(&AssetDragPayload {
            id: "a1".into(),
            name: "素材".into(),
        });
        assert_eq!(s.agent_input.text, before);
        assert!(s.agent_input.text.chars().count() <= AGENT_INPUT_MAX_CHARS);
        assert!(
            s.toast
                .as_deref()
                .is_some_and(|toast| toast.contains("最多"))
        );
    }

    #[test]
    fn agent_session_button_opens_secondary_drawer_and_closes_after_selection() {
        use crate::model::AgentSession;

        let mut s = fixture();
        s.agent_sessions.push(AgentSession {
            id: "s2".into(),
            project_id: Some("p1".into()),
            title: "第二会话".into(),
            created_at: 2,
            updated_at: 2,
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-session-drawer").is_none());
        rt.click("agent-session-select");
        rt.frame(0.0);

        assert_eq!(rt.state.agent_session_id.as_deref(), Some("s1"));
        assert!(rt.find("agent-session-drawer").is_some());
        assert!(rt.find("agent-session-item-s1").is_some());
        assert!(rt.find("agent-session-item-s2").is_some());
        assert!(rt.find("agent-session-delete-s1").is_some());
        assert!(rt.find("agent-session-delete-s2").is_some());
        rt.click("agent-session-item-s2");
        rt.frame(0.0);
        assert_eq!(rt.state.agent_session_id.as_deref(), Some("s2"));
        assert!(rt.state.agent_detail.is_none());
        assert!(rt.find("agent-session-drawer").is_none());
    }

    #[test]
    fn collapsed_agent_rail_fills_height_and_send_overlays_input() {
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let input = rect_of(&rt, "agent-input");
        let send = rect_of(&rt, "agent-send");
        assert!(send[0] >= input[0], "send={send:?} input={input:?}");
        assert!(
            send[0] + send[2] <= input[0] + input[2] + 1.0,
            "send={send:?} input={input:?}"
        );
        assert!(send[1] >= input[1], "send={send:?} input={input:?}");
        assert!(send[1] + send[3] <= input[1] + input[3] + 1.0);
        assert!(send[1] > input[1], "send button should sit inside input");

        rt.click("agent-collapse");
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let dock = rect_of(&rt, "agent-dock");
        let rail = rect_of(&rt, "agent-rail");
        assert!(
            (rail[1] - dock[1]).abs() <= 1.0,
            "dock={dock:?} rail={rail:?}"
        );
        assert!(
            rail[1] + rail[3] >= dock[1] + dock[3] - 1.0,
            "dock={dock:?} rail={rail:?}"
        );
    }

    #[test]
    fn layout_config_updates_component_geometry_and_positions() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Layout;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        assert!(rt.find("layout-save").is_some());
        let sidebar_before = rect_of(&rt, "desk-sidebar-config");
        let topbar_before = rect_of(&rt, "topbar");
        let host_before = rect_of(&rt, "desk-main-host");
        let main_before = rect_of(&rt, "desk-main-config");
        let agent_before = rect_of(&rt, "agent-dock");

        drag_key(&mut rt, "layout-preview-sidebar", 6.6, 0.0);
        drag_key(&mut rt, "layout-preview-agent", -8.8, 0.0);
        drag_key(&mut rt, "layout-preview-topbar", 0.0, 2.2);
        drag_key(&mut rt, "layout-preview-statusbar", 0.0, -1.1);
        drag_key(&mut rt, "layout-drag-main-width", -20.0, 0.0);
        rt.click("layout-main-align-center");
        rt.click("layout-agent-position-left");
        rt.settle_all();
        rt.frame(1.0 / 60.0);

        assert!(rt.state.layout_dirty);
        assert_eq!(rt.state.layout.agent_position, "left");
        assert_eq!(rt.state.layout.sidebar_width, 248.0);
        assert_eq!(rt.state.layout.agent_width, 328.0);
        assert_eq!(rt.state.layout.topbar_height, 58.0);
        assert_eq!(rt.state.layout.statusbar_height, 29.0);
        assert_eq!(rt.state.layout.main_width_pct, 95);
        let sidebar = rect_of(&rt, "desk-sidebar-config");
        let topbar = rect_of(&rt, "topbar");
        let host = rect_of(&rt, "desk-main-host");
        let main = rect_of(&rt, "desk-main-config");
        let agent = rect_of(&rt, "agent-dock");
        assert!(
            host[2] < host_before[2],
            "wider Agent should shrink the main host"
        );
        assert!(sidebar[2] > sidebar_before[2]);
        assert!(topbar[3] > topbar_before[3]);
        assert!(main[2] < host[2] || main[2] < main_before[2]);
        assert!(
            main[0] > host[0],
            "centered main should leave a left gutter"
        );
        assert!(
            agent[0] < sidebar[0],
            "agent dock moved to the left: agent={agent:?} sidebar={sidebar:?} host={host:?} main={main:?}"
        );
        assert!(agent[2] > agent_before[2]);
    }

    #[test]
    fn blockout_wheel_edits_animation_keys_and_supports_camera_playback() {
        let mut s = fixture();
        s.tab = Tab::Blockout;
        s.blockout_scene.as_mut().unwrap()["anim"] = serde_json::json!({
            "fps": 24,
            "keys": [
                { "time_s": 0.0, "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 },
                { "time_s": 1.0, "position": [8.0, 5.0, 10.0], "target": [0.0, 1.0, 0.0], "fov": 55.0 }
            ]
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let canvas = rect_of(&rt, "blockout-canvas");
        let before = rt.state.blockout_scene.as_ref().unwrap()["camera"]["position"].clone();
        rt.wheel_event(
            rune::WheelEvent::new(0.0, -120.0)
                .at(canvas[0] + canvas[2] * 0.5, canvas[1] + canvas[3] * 0.5)
                .precise(true)
                .notch(false),
        );
        rt.frame(1.0 / 60.0);
        let after = rt.state.blockout_scene.as_ref().unwrap()["camera"]["position"].clone();
        assert_ne!(
            before, after,
            "wheel should translate the camera along its view: canvas={canvas:?}"
        );

        rt.click("blockout-preview-plus");
        rt.click("blockout-capture-key");
        rt.frame(0.0);
        assert_eq!(
            crate::scene3d::animation_keys(rt.state.blockout_scene.as_ref().unwrap()).len(),
            3
        );
        rt.click("blockout-key-0");
        rt.click("blockout-key-fov-plus");
        rt.frame(0.0);
        assert_eq!(
            crate::scene3d::animation_keys(rt.state.blockout_scene.as_ref().unwrap())[0]["fov"],
            50.0
        );

        rt.click("blockout-fixed-camera");
        assert!(!rt.state.blockout_follow_camera);
        rt.click("blockout-follow-camera");
        assert!(rt.state.blockout_follow_camera);
        assert!(rt.state.blockout_preview_camera.is_some());

        rt.poll = Some(crate::app::poll);
        rt.click("blockout-play");
        assert!(rt.state.blockout_playing);
        let before_ms = rt.state.blockout_preview_ms;
        rt.frame(0.016);
        rt.frame(0.1);
        assert_ne!(rt.state.blockout_preview_ms, before_ms);
        rt.click("blockout-play");
        assert!(!rt.state.blockout_playing);

        let before_delete =
            crate::scene3d::animation_keys(rt.state.blockout_scene.as_ref().unwrap()).len();
        rt.click("blockout-key-delete");
        rt.frame(0.0);
        assert_eq!(
            crate::scene3d::animation_keys(rt.state.blockout_scene.as_ref().unwrap()).len(),
            before_delete - 1
        );
    }

    #[test]
    fn dirty_timeline_schedules_and_triggers_autosave() {
        let mut s = fixture();
        s.timeline_dirty = true;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);

        rt.frame(0.0);
        assert_eq!(rt.state.timeline_autosave_at, Some(0.8));
        rt.frame(1.0);
        assert!(
            rt.state
                .timeline_message
                .as_deref()
                .is_some_and(|message| message.contains("时间轴保存"))
        );
    }

    #[test]
    fn read_only_agent_diagnostics_and_workflow_text_can_be_selected_and_copied() {
        let clipboard = rune::clipboard::memory();
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.use_clipboard(&clipboard);
        rt.frame(0.0);
        rt.update(|_, tx| tx.select_all_text("agent-messages"));
        rt.frame(0.0);
        let selected = rt.selected_text().expect("agent text selection");
        assert!(
            selected.contains("可以帮你列出现有工程和素材。"),
            "selected={selected:?}"
        );
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find_map(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains("可以帮你列出现有工程和素材。"))
                    .then_some(element.rect)
            })
            .expect("selectable agent message text");
        rt.secondary_down(x + w * 0.5, y + h * 0.5);
        rt.secondary_up(x + w * 0.5, y + h * 0.5);
        rt.frame(0.0);
        assert!(
            rt.popup_menu().is_none(),
            "Agent 消息右键应直接复制，不显示灰色菜单"
        );
        assert!(
            clipboard
                .text()
                .as_deref()
                .is_some_and(|text| text.contains("可以帮你列出现有工程和素材。")),
            "clipboard={:?}",
            clipboard.text()
        );

        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Diagnostics;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|_, tx| tx.select_all_text("config-diagnostics"));
        rt.frame(0.0);
        let selected = rt.selected_text().expect("diagnostics text selection");
        assert!(
            selected.contains("sdwd.log") && selected.contains("database"),
            "selected={selected:?}"
        );

        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Workflows;
        s.workflow_editor_open = true;
        if let Some(doc) = s.workflow_doc.as_mut() {
            doc["nodes"][0]["label"] = serde_json::json!("可复制参数");
            doc["nodes"][0]["options"] = serde_json::json!({"style": "电影感"});
        }
        s.select_workflow_node("n1".into());
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.update(|_, tx| tx.select_all_text("workflow-node-details"));
        rt.frame(0.0);
        let selected = rt
            .selected_text()
            .expect("workflow parameter text selection");
        assert!(
            selected.contains("可复制参数") && selected.contains("电影感"),
            "selected={selected:?}"
        );
    }

    #[test]
    fn sending_agent_message_renders_user_bubble_immediately() {
        let mut s = fixture();
        s.agent_input = rune::TextEdit::new("立即渲染这条用户消息");
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("agent-send");
        rt.frame(1.0 / 60.0);

        assert_eq!(
            rt.state
                .agent_pending_user
                .as_ref()
                .map(|pending| pending.content.as_str()),
            Some("立即渲染这条用户消息")
        );
        let (message_x, _) = rt.find("agent-pending-user").expect("pending user bubble");
        let (messages_x, _) = rt.find("agent-messages").expect("messages container");
        assert!(
            message_x > messages_x,
            "user bubble should be right-aligned in the message area"
        );
    }

    #[test]
    fn agent_input_wraps_spaces_and_grows_within_its_limit() {
        let mut s = fixture();
        s.agent_input = rune::TextEdit::new("短句");
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        let short_scroll = rect_of(&rt, "agent-input-scroll")[3];
        let short_input = rect_of(&rt, "agent-input")[3];

        let long = "111111 ".repeat(120);
        rt.update(|s, _| s.agent_input = rune::TextEdit::new(long));
        for _ in 0..120 {
            rt.frame(1.0 / 60.0);
        }
        let grown_scroll = rect_of(&rt, "agent-input-scroll")[3];
        let grown_input = rect_of(&rt, "agent-input")[3];
        let input = rect_of(&rt, "agent-input");
        let composer = rect_of(&rt, "agent-composer");
        assert!(
            grown_input > short_input + 20.0,
            "空格分隔的长文本应换行并撑高输入框：short={short_input}, grown={grown_input}"
        );
        assert!(
            grown_scroll > short_scroll + 20.0,
            "输入容器应随内容自动扩容：short={short_scroll}, grown={grown_scroll}"
        );
        assert!(
            grown_scroll <= 200.5,
            "自动扩容应遵守最大高度：{grown_scroll}"
        );
        assert!(
            input[0] >= composer[0] - 1.0 && input[0] + input[2] <= composer[0] + composer[2] + 1.0,
            "换行后的输入框不应横向溢出：input={input:?}, composer={composer:?}"
        );
    }

    #[test]
    fn sending_without_session_creates_one_and_keeps_pending_message_visible() {
        let mut s = fixture();
        s.agent_sessions.clear();
        s.agent_session_id = None;
        s.agent_detail = None;
        s.agent_input = rune::TextEdit::new("没有会话时也要自动发送");
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("agent-send");
        rt.frame(1.0 / 60.0);

        assert!(rt.state.agent_auto_send);
        let pending = rt
            .state
            .agent_pending_user
            .as_ref()
            .expect("pending user message");
        assert_eq!(pending.session_id, "");
        assert_eq!(pending.content, "没有会话时也要自动发送");
        assert!(
            rt.find("agent-pending-user").is_some(),
            "空会话发送时也应先渲染用户消息"
        );
        assert!(rt.state.agent_input.text.is_empty());
    }

    #[test]
    fn cost_confirmation_toggle_lives_on_the_cost_config_page() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Cost;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("cost-confirmation-panel").is_some());
        assert!(rt.find("cost-confirmation-toggle").is_some());
        assert!(rt.state.cost_confirmation_enabled);
        rt.click("cost-confirmation-toggle");
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.cost_confirmation_enabled);
        rt.click("cost-confirmation-toggle");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.cost_confirmation_enabled);
    }

    #[test]
    fn review_and_editor_render_image_thumbnails_and_review_opens_large_preview() {
        let pixel = || rune::Pixels::from_rgba(2, 2, [255u8, 90, 40, 255].repeat(4));
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        s.thumbnails.insert("a1".into(), pixel());
        s.thumbnails.insert("a3".into(), pixel());
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("review-thumb-a1").is_some());
        assert!(rt.find("review-thumb-a3").is_some());
        assert!(
            rt.find("review-thumb-a2").is_some(),
            "视频素材应显示缩略图和播放入口"
        );
        assert!(
            rt.find("review-thumb-a4").is_none(),
            "音频素材不应伪装成图片或视频卡片"
        );

        rt.click("review-thumb-a1");
        rt.frame(0.0);
        assert!(rt.find("review-preview-dialog").is_some());
        assert!(rt.find("review-preview-box").is_some());
        rt.update(|s, _| {
            s.review_preview_doc = Some(crate::photo::PhotoDoc::from_rgba(
                "a1".into(),
                "a1.png".into(),
                2,
                2,
                [255u8, 90, 40, 255].repeat(4),
            ));
        });
        rt.frame(0.0);
        assert!(rt.find("review-preview-image").is_some());
        rt.click("review-preview-close");
        rt.frame(0.0);
        assert!(rt.find("review-preview-dialog").is_none());

        rt.click("tab-editor");
        rt.frame(0.0);
        rt.click("asset-a1");
        rt.frame(0.0);
        assert!(rt.find("asset-thumb-a1").is_some());
        assert!(rt.find("editor-image-preview").is_some());
    }

    #[test]
    fn review_rework_opens_edit_dialog_for_single_and_batch_actions() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        rt.click("review-rework-a1");
        rt.frame(0.0);
        assert_eq!(rt.state.review_rework_ids, vec!["a1".to_string()]);
        assert!(rt.find("review-rework-dialog").is_some());
        assert!(rt.find("review-rework-box").is_some());
        assert!(rt.find("review-rework-note").is_some());

        rt.click("review-rework-cancel");
        rt.frame(0.0);
        assert!(rt.state.review_rework_ids.is_empty());
        assert!(rt.find("review-rework-dialog").is_none());

        rt.update(|state, _| {
            state.review_picked = vec!["a1".into(), "a3".into()];
        });
        rt.frame(0.0);
        rt.click("review-batch-rework");
        rt.frame(0.0);
        assert_eq!(rt.state.review_rework_ids.len(), 2);
        assert!(rt.find("review-rework-dialog").is_some());

        rt.update(|state, _| {
            state.review_rework_note = rune::TextEdit::new("调整构图和光线后重做");
        });
        rt.frame(0.0);
        rt.click("review-rework-submit");
        rt.frame(0.0);
        assert!(rt.state.review_rework_ids.is_empty());
        assert!(rt.state.review_picked.is_empty());
        assert!(rt.find("review-rework-dialog").is_none());
    }

    #[test]
    fn editor_and_photo_actions_use_side_rails() {
        let pixel = || rune::Pixels::from_rgba(2, 2, [255u8, 90, 40, 255].repeat(4));
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.selected_asset_id = Some("a1".into());
        s.thumbnails.insert("a1".into(), pixel());
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);

        let preview = rect_of(&rt, "editor-preview");
        let image = rect_of(&rt, "editor-image-preview");
        let rail = rect_of(&rt, "editor-asset-rail");
        assert!(
            rail[0] > image[0],
            "素材操作应位于预览右侧：image={image:?}, rail={rail:?}"
        );
        assert!(
            rail[0] >= preview[0] + preview[2] * 0.6,
            "操作轨应贴近右侧而不是占满顶部：preview={preview:?}, rail={rail:?}"
        );

        rt.click("editor-mode-photo");
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        let canvas = rect_of(&rt, "photo-canvas");
        let side = rect_of(&rt, "photo-side-rail");
        assert!(
            side[0] >= canvas[0] + canvas[2] - 1.0,
            "P 图操作栏应位于画布右侧：canvas={canvas:?}, side={side:?}"
        );
        assert!(
            canvas[3] > 420.0,
            "P 图画布应获得主要高度：canvas={canvas:?}, side={side:?}"
        );
        assert!(rt.find("photo-header").is_some());
    }

    #[test]
    fn review_and_editor_expose_video_thumbnail_and_native_player() {
        let pixel = || rune::Pixels::from_rgba(2, 2, [40u8, 170, 255, 255].repeat(4));
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        s.thumbnails.insert("a2".into(), pixel());
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("review-thumb-a2");
        rt.frame(0.0);
        assert!(rt.find("review-preview-dialog").is_some());
        assert!(rt.find("review-video-thumbnail").is_some());
        assert!(rt.find("review-video-retry").is_some());
        rt.click("review-preview-close");
        rt.frame(0.0);

        rt.click("tab-editor");
        rt.frame(0.0);
        rt.click("asset-a2");
        rt.frame(0.0);
        assert!(rt.find("asset-thumb-a2").is_some());
        assert!(rt.find("editor-video-thumbnail").is_some());
        assert!(rt.find("editor-video-play").is_some());

        let video = VideoPreview::stub(pixel());
        rt.update(|state, _| {
            state.editor_video_asset_id = Some("a2".into());
            state.editor_video = Some(video);
            state.editor_video_loading = false;
            state.editor_video_error = None;
        });
        rt.frame(0.0);
        assert!(
            rt.find("editor-video-player").is_some(),
            "视频加载后应显示可更新的视频帧"
        );
        assert!(
            rt.find("editor-video-controls").is_some(),
            "播放器应显示播放、静音和进度控件"
        );
    }

    #[test]
    fn media_drop_creates_missing_timeline_and_merges_into_existing_track() {
        let mut s = fixture();
        s.timeline_doc = None;
        s.playhead_ms = 0;

        assert!(s.add_asset_to_timeline_by_id("a2", None));
        assert!(s.timeline_dirty);
        assert!(
            s.timeline_message
                .as_deref()
                .is_some_and(|message| message.contains("自动创建时间轴"))
        );
        let doc = s.timeline_doc.as_ref().expect("自动创建的时间轴");
        let tracks = crate::timeline::tracks(doc);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["kind"], "video");
        assert_eq!(tracks[0]["clips"].as_array().unwrap().len(), 1);
        assert_eq!(tracks[0]["clips"][0]["asset_id"], "a2");

        assert!(s.add_asset_to_timeline_by_id("a1", Some(0)));
        let doc = s.timeline_doc.as_ref().unwrap();
        let tracks = crate::timeline::tracks(doc);
        assert_eq!(tracks.len(), 1, "图片和视频应合并到同一条视频轨");
        let clips = tracks[0]["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[1]["asset_id"], "a1");
        let first = &clips[0];
        let second = &clips[1];
        let first_end = crate::timeline::clip_start(first) + crate::timeline::clip_duration(first);
        assert!(
            crate::timeline::clip_start(second) >= first_end,
            "重叠投放应自动避让并顺序合并"
        );
        assert!(s.selected_clip_id.as_deref() == second["id"].as_str());
    }

    #[test]
    fn window_placement_is_queued_for_debounced_save() {
        let mut s = fixture();
        s.window_placement = Some(rune::WindowPlacement {
            position: (120, 80),
            content_position: (128, 112),
            content_size: (1440, 900),
            scale: 1.0,
            maximized: false,
            minimized: false,
            full_screen: false,
            restore: None,
            display: None,
            work_area: None,
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.frame(0.0);
        assert!(
            rt.state
                .window_placement_flush_at
                .is_some_and(|deadline| (deadline - 0.4).abs() < 1e-6)
        );
        assert!(rt.state.window_placement.is_some());
    }

    #[test]
    fn editor_timeline_uses_content_height_and_preview_keeps_remaining_space() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);
        let preview = rect_of(&rt, "editor-preview");
        let timeline = rect_of(&rt, "timeline-panel");
        let scroll = rect_of(&rt, "timeline-scroll");
        assert!(rt.find("timeline-sub-row").is_none());
        assert!(
            preview[3] > 300.0,
            "预览区应吸收剩余高度：preview={preview:?}, timeline={timeline:?}"
        );
        assert!(
            timeline[3] < 340.0,
            "时间轴不应再占满剩余空间：timeline={timeline:?}"
        );
        let tracks = rt
            .state
            .timeline_doc
            .as_ref()
            .and_then(|doc| doc.get("tracks"))
            .and_then(serde_json::Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let expected = (tracks as f32 * (60.0 + 5.0)).clamp(93.0, 330.0);
        assert!(
            (scroll[3] - expected).abs() <= 1.0,
            "时间轴应按轨道内容高度显示：scroll={scroll:?}, expected={expected}, tracks={tracks}"
        );
    }

    #[test]
    fn timeline_clip_and_lane_interactions_switch_editor_preview_asset() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.selected_asset_id = None;
        s.timeline_doc = Some(serde_json::json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [
                    {
                        "id": "c1",
                        "asset_id": "a1",
                        "start_ms": 0,
                        "duration_ms": 1000,
                        "label": "第一镜",
                        "enabled": true
                    },
                    {
                        "id": "c2",
                        "asset_id": "a2",
                        "start_ms": 1000,
                        "duration_ms": 1000,
                        "source_in_ms": 300,
                        "label": "第二镜",
                        "enabled": true
                    }
                ]
            }]
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);

        let first = rect_of(&rt, "clip-c1");
        let first_x = first[0] + first[2] * 0.5;
        let first_y = first[1] + first[3] * 0.5;
        rt.pointer_down(first_x, first_y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_clip_id, None);
        assert_eq!(rt.state.playhead_ms, 500);
        assert_eq!(rt.state.selected_asset_id.as_deref(), Some("a1"));
        rt.pointer_up(first_x, first_y);
        rt.frame(1.0 / 60.0);

        let drag_start = first[0] + first[2] * 0.25;
        let drag_end = first[0] + first[2] * 0.75;
        rt.pointer_down(drag_start, first_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(drag_end, first_y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_clip_id, None);
        assert_eq!(
            rt.state.playhead_ms, 750,
            "未选中片段拖动时应在 Move 阶段连续更新播放头"
        );
        rt.pointer_up(drag_end, first_y);
        rt.frame(1.0 / 60.0);

        rt.click("clip-c1");
        assert_eq!(rt.state.selected_clip_id, None);
        rt.click("clip-c1");
        assert_eq!(rt.state.selected_clip_id.as_deref(), Some("c1"));

        assert!(
            rt.find("timeline-ruler").is_none(),
            "不应再保留单独用于移动播放头的顶部块"
        );
        let lane = rect_of(&rt, "timeline-lane-v1");
        rt.pointer_down(lane[0] + lane[2] - 20.0, lane[1] + lane[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_clip_id, None);
        assert_eq!(
            rt.state.playhead_ms,
            crate::timeline::duration_ms(rt.state.timeline_doc.as_ref().unwrap()),
            "单击空白轨道应移动播放头并清除片段选中"
        );
        rt.pointer_move(lane[0] + 8.0 + 1.75 * 56.0, lane[1] + lane[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.playhead_ms, 1750);
        rt.pointer_up(lane[0] + 8.0 + 1.75 * 56.0, lane[1] + lane[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_clip_id, None);
        assert_eq!(rt.state.playhead_ms, 1750);
        assert_eq!(rt.state.selected_asset_id.as_deref(), Some("a2"));
        assert_eq!(rt.state.editor_video_seek_ms, Some(1050));
    }

    #[test]
    fn timeline_play_button_advances_playhead_and_keeps_gap_blank() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.timeline_doc = Some(serde_json::json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [
                    {
                        "id": "c1",
                        "asset_id": "a1",
                        "start_ms": 0,
                        "duration_ms": 600,
                        "enabled": true
                    },
                    {
                        "id": "c2",
                        "asset_id": "a3",
                        "start_ms": 1000,
                        "duration_ms": 500,
                        "enabled": true
                    }
                ]
            }]
        }));
        s.playhead_ms = 700;
        s.timeline_preview_gap = true;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.poll = Some(crate::app::poll);
        rt.frame(0.0);
        assert!(rt.find("timeline-play").is_some());
        assert!(
            rt.find("editor-timeline-gap").is_some(),
            "时间指针落在片段间空缺时应渲染黑场"
        );

        rt.click("timeline-play");
        rt.frame(0.0);
        assert!(rt.state.timeline_playing);
        rt.frame(0.2);
        assert!(
            rt.state.playhead_ms > 700,
            "播放时时间指针应随播放推进：playhead={}, playing={}, loading={}",
            rt.state.playhead_ms,
            rt.state.timeline_playing,
            rt.state.editor_video_loading
        );
        rt.click("timeline-play");
        rt.frame(0.0);
        assert!(!rt.state.timeline_playing);
    }

    #[test]
    fn timeline_long_press_selects_clip() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.selected_clip_id = None;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);

        let clip = rect_of(&rt, "clip-c1");
        let x = clip[0] + clip[2] * 0.5;
        let y = clip[1] + clip[3] * 0.5;
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_clip_id, None);
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.selected_clip_id.as_deref(), Some("c1"));
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn dragging_asset_into_agent_composer_inserts_reference() {
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (sx, sy) = rt.find("asset-a1").expect("asset item");
        rt.pointer_down(sx, sy);
        rt.pointer_move(sx + 20.0, sy);
        rt.frame(1.0 / 60.0);
        assert!(rt.is_app_dragging(), "拖动素材应进入应用内拖拽");
        let (dx, dy) = rt.find("agent-composer").expect("agent composer");
        rt.pointer_move(dx, dy);
        rt.frame(2.0 / 60.0);
        rt.pointer_up(dx, dy);
        rt.frame(3.0 / 60.0);
        assert!(!rt.is_app_dragging());
        assert!(!rt.state.agent_drag_over);
        assert!(
            rt.state.agent_input.text.contains("[素材: a1.png (a1)]"),
            "input={:?}",
            rt.state.agent_input.text
        );
    }

    #[test]
    fn library_scope_diagnostics_and_jianying_export_views_render() {
        library_scope_styles_render();
        library_scope_effects_render();
        library_scope_pairing_render();
        library_scope_log_upload_editable_render();
        library_scope_log_upload_readonly_render();
        library_scope_exports_render();
        library_scope_packs_render();
    }

    #[inline(never)]
    fn library_scope_styles_render() {
        // 风格卡：全局/工程切换、编辑与保存作用域入口（不再有复制按钮）。
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Styles;
        s.library_global = false;
        s.styles = vec![serde_json::json!({
            "id": "style-project",
            "name": "工程风格",
            "scope": "project",
            "tags": ["工程"]
        })];
        s.global_styles = vec![serde_json::json!({
            "id": "style-global",
            "name": "内置风格",
            "scope": "global",
            "builtin": true,
            "readonly": true,
            "tags": ["电影"]
        })];
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("style-card-style-project").is_some());
        assert!(rt.find("style-card-style-global").is_none());
        rt.click("library-scope-global");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.library_global);
        assert!(rt.find("style-card-style-global").is_some());
        assert!(rt.find("style-edit-style-global").is_some());
        rt.click("style-edit-style-global");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.style_editor_open);
        assert!(rt.find("style-dialog-box").is_some());
        assert!(rt.find("style-save-global").is_some());
        assert!(rt.find("style-save-project").is_some());
        assert!(rt.find("style-image-model-default").is_some());
        assert!(rt.find("style-image-model-up-1").is_some());
        assert_eq!(
            rt.state.style_image_models[0],
            "ark:doubao-seedream-5-0-flash-260915"
        );
        rt.click("style-image-model-up-1");
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.style_image_models[0],
            "ark:doubao-seedream-5-5-261028"
        );
        rt.click("style-close");
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.style_editor_open);
        assert!(rt.find("style-dialog-box").is_none());
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_effects_render() {
        // 特效模板：默认按 scope 展示全局，可切回工程。
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Effects;
        s.library_global = true;
        s.effects = vec![serde_json::json!({
            "id": "effect-project",
            "name": "工程特效",
            "scope": "project"
        })];
        s.global_effects = vec![serde_json::json!({
            "id": "effect-global",
            "name": "内置特效",
            "scope": "global",
            "builtin": true,
            "readonly": true
        })];
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("effect-card-effect-global").is_some());
        assert!(rt.find("effect-edit-effect-global").is_some());
        assert!(rt.find("effect-save-global").is_none());
        rt.click("effect-edit-effect-global");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("effect-dialog-box").is_some());
        assert!(rt.find("effect-save-global").is_some());
        assert!(rt.find("effect-save-project").is_some());
        rt.click("effect-close");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("effect-dialog-box").is_none());
        rt.click("library-scope-project");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("effect-card-effect-project").is_some());
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_pairing_render() {
        // 设备配对：生成配对码后显示二维码与配对信息。
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Devices;
        s.pairing_code = Some(crate::model::PairingCode {
            code: "123456".into(),
            expires_at: 1_800_000_000_000,
            qr_payload: "https://192.168.1.8:8443/pair?code=123456&fp=abc".into(),
            public_url: Some("https://example.test".into()),
            qr_svg: String::new(),
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("pairing-create").is_some());
        assert!(rt.find("pairing-qr").is_some());
        assert!(rt.find("device-revoke-d1").is_none());
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_log_upload_editable_render() {
        use crate::model::LogUploadSettings;

        // 诊断 → 日志上传设置：本机可编辑时提供保存/上传，环境/安装包只读。
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Diagnostics;
        s.log_upload_settings = Some(LogUploadSettings {
            configured: true,
            url: "https://logs.example.com/upload".into(),
            token_set: true,
            token_hint: "abcd…".into(),
            source: "file".into(),
            editable: true,
        });
        s.log_upload_loaded = true;
        s.log_upload_url = rune::TextEdit::new("https://logs.example.com/upload");
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("log-upload-url").is_some());
        assert!(rt.find("log-upload-token").is_some());
        assert!(rt.find("log-upload-save").is_some());
        assert!(rt.find("log-upload-submit").is_some());
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_log_upload_readonly_render() {
        use crate::model::LogUploadSettings;

        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Diagnostics;
        s.log_upload_settings = Some(LogUploadSettings {
            configured: true,
            url: "https://logs.example.com/upload".into(),
            token_set: true,
            token_hint: "abcd…".into(),
            source: "env".into(),
            editable: false,
        });
        s.log_upload_loaded = true;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("log-upload-save").is_none());
        assert!(rt.find("log-upload-submit").is_some());
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_exports_render() {
        let mut s = fixture();
        s.tab = Tab::Exports;
        s.export_message = Some("已生成剪映草稿「演示」\n/tmp/demo.zip".into());
        s.export_check.as_mut().unwrap().export_total_bytes = 6 * 1024 * 1024 * 1024;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("create-jianying-export").is_some());
        assert!(rt.find("export-message").is_some());
        assert!(rt.find("open-export-dir").is_some());
        assert!(rt.find("export-dir-warning").is_some());
        assert!(rt.find("export-record-e1").is_some());
        rt.click("export-record-e1");
        rt.click("export-record-e1");
        assert!(
            rt.state
                .toast
                .as_deref()
                .is_some_and(|toast| toast.contains("测试状态")),
            "双击导出记录应触发定位文件动作"
        );
        drop(rt);
    }

    #[inline(never)]
    fn library_scope_packs_render() {
        let mut s = fixture();
        s.tab = Tab::Files;
        s.packs = vec![crate::model::Pack {
            id: "pack-1".into(),
            project_id: "p1".into(),
            size_bytes: 1024,
            created_at: 1,
            file_path: Some("/tmp/pack-1.sdwpack".into()),
        }];
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("pack-record-pack-1").is_some());
        rt.click("pack-record-pack-1");
        rt.click("pack-record-pack-1");
        assert!(
            rt.state
                .toast
                .as_deref()
                .is_some_and(|toast| toast.contains("测试状态")),
            "双击打包记录应触发定位文件动作"
        );
    }
}
