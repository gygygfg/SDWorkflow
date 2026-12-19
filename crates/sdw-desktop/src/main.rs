//! SDWorkflow Rune 原生桌面端。
//!
//! 连接 `sdwd --service` 的 `/api/v1`，用 Rune 原生 GPU 视图渲染全部九个工作台。
//! 启动前可从同目录 `.env` 读取 `SDW_ADDR` / `SDW_DESKTOP_API` / `SDW_TOKEN`。

#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod app;
mod model;
mod photo;
mod scene3d;
mod theme;
mod timeline;
mod workflow;
mod ui;

const APP_INSTANCE_ID: &str = "com.sdworkflow.desktop";
const APP_ICON_PNG: &[u8] = include_bytes!("../../sdwd/assets/app.png");

/// 托盘图标与菜单：左键/「显示主窗口」恢复窗口，「退出」结束前台进程。
fn install_tray(handle: rune::AppHandle<app::State>) -> Option<rune::Tray> {
    let icon = rune::TrayIcon::from_png_resized(APP_ICON_PNG, 32)
        .ok()?
        .with_representation(rune::TrayIcon::from_png_resized(APP_ICON_PNG, 16).ok()?);
    let spec = rune::TraySpec::new(APP_INSTANCE_ID, "SDWorkflow", icon)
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

/// 原生桌面端只负责前台窗口；连不上服务时尝试拉起同目录的 `sdwd --service`，
/// 与 `sdwd --desktop` 的前后台分离保持一致。`SDW_DESKTOP_NO_SPAWN=1` 可关闭。
fn ensure_service() {
    if std::env::var("SDW_DESKTOP_NO_SPAWN").is_ok_and(|v| v == "1") {
        return;
    }
    let client = api::Client::from_env();
    if client.health().is_ok() {
        return;
    }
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
        .arg("--service")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    if command.spawn().is_err() {
        return;
    }
    for _ in 0..80 {
        if client.health().is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn main() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = dotenvy::from_path(dir.join(".env"));
        }
    }
    let _ = dotenvy::dotenv();
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    #[cfg(not(windows))]
    let _ = rune::set_app_icon(APP_ICON_PNG);
    if !rune::single_instance(APP_INSTANCE_ID) {
        return;
    }
    ensure_service();
    let app = rune::App::new(app::app_spec())
        .keep_running()
        .on_close_request(app::close_request);
    let handle = app.handle();
    let reopen = handle.clone();
    let app = app.on_open_args(move |_, _, _| reopen.open());
    let _tray = install_tray(handle.clone());
    app.on_ready(move |_| {
        handle.update(|state, tx| {
            state.start_refresh();
            tx.instant();
        });
    })
    .run();
    rune::release_instance();
}

#[cfg(test)]
mod tests {
    use super::app::*;
    use crate::app::tests::fixture;
    use rune::{App, Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn tabs_alt_keys_and_filters_work_headlessly() {
        let mut rt = Runtime::new(fixture(), crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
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
        assert!(rt.find("update-apply").is_some(), "有新版本时应显示安装按钮");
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
        assert!(rt.find("update-apply").is_none(), "已是最新时不应显示安装按钮");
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
        assert!(bar.rect[2] >= 6.0 && bar.rect[3] > 50.0, "scrollbar geometry: {:?}", bar.rect);
        assert!(bar.opacity > 0.9, "scrollbar should stay visible: {}", bar.opacity);
        assert!(
            bar.rect[0] >= outer.rect[0] && bar.rect[0] + bar.rect[2] <= outer.rect[0] + outer.rect[2] + 1.0,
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
            .find(|e| e.key.as_deref() == Some(key) || e.path.ends_with(&format!("/{key}")) || e.path == key)
            .unwrap_or_else(|| panic!("missing keyed element {key}"))
            .rect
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
            assert!(top[1] + top[3] <= side[1] + 1.0, "topbar overlaps sidebar on {tab:?}");
            assert!(side[1] + side[3] <= status[1] + 1.0, "sidebar overlaps statusbar on {tab:?}");
            assert!(side[0] + side[2] <= main[0] + 1.0, "sidebar overlaps main on {tab:?}: {side:?} {main:?}");
            assert!(main[0] + main[2] <= agent[0] + 1.0, "main overlaps agent on {tab:?}: {main:?} {agent:?}");
            assert!(agent[0] + agent[2] <= 1441.0, "agent dock overflows window on {tab:?}: {agent:?}");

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
    fn native_editors_drive_photo_timeline_blockout_workflow_prompt_publish_adobe() {
        use crate::app::{EditorView, PhotoTool};
        let mut rt = Runtime::new(fixture(), crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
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
        assert_ne!(cam_before, rt.state.blockout_scene.clone().unwrap()["camera"]["position"]);
        let objs_before = rt.state.blockout_scene.as_ref().unwrap()["objects"].as_array().unwrap().len();
        rt.click("blockout-add-box");
        assert_eq!(rt.state.blockout_scene.as_ref().unwrap()["objects"].as_array().unwrap().len(), objs_before + 1);

        // 配置 → 提示词
        rt.click("tab-config");
        rt.click("config-cat-prompts");
        assert!(rt.find("prompt-compile").is_some());
        rt.state.prompt_subject = rune::TextEdit::new("雨夜剑客");
        rt.click("prompt-provider");
        assert_eq!(rt.state.prompt_provider, 1);
        assert!(rt.find("prompt-char-a1").is_some());
        rt.click("prompt-char-a1");
        assert!(rt.state.prompt_character_ids.contains(&"a1".into()));
        rt.click("prompt-style-style1");
        assert_eq!(rt.state.prompt_style_id.as_deref(), Some("style1"));
        rt.click("prompt-compile");

        // 配置 → 工作流 DAG
        rt.click("config-cat-workflows");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("wf-node-n1").is_some());
        assert!(rt.find("workflow-dag-edges").is_some());
        let nodes_before = crate::workflow::nodes(rt.state.workflow_doc.as_ref().unwrap()).len();
        rt.click("workflow-add-node");
        assert_eq!(crate::workflow::nodes(rt.state.workflow_doc.as_ref().unwrap()).len(), nodes_before + 1);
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
        let primary = Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), ..Mods::default() };
        rt.key(KeyEvent { key: Key::Command('z'), mods: primary });
        rt.frame(1.0 / 60.0);
        assert!(rt.state.photo_doc.as_ref().is_some_and(|d| d.has_redo()));
        rt.key(KeyEvent { key: Key::Command('z'), mods: Mods { shift: true, ..primary } });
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
        assert_eq!(rt.state.selected_clip_id.as_deref(), Some("c1"));
        rt.key(KeyEvent::from(Key::Delete));
        rt.frame(1.0 / 60.0);
        assert!(crate::timeline::clip_value(rt.state.timeline_doc.as_ref().unwrap(), "c1").is_none());
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: primary,
        });
        rt.frame(1.0 / 60.0);
        assert!(crate::timeline::clip_value(rt.state.timeline_doc.as_ref().unwrap(), "c1").is_some());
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

}
