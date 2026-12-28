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
mod labels;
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
const NOTIFICATION_SCHEME: &str = "sdworkflow";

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

fn configure_rune_labels() {
    labels::configure();
}

fn configure_notifications() {
    if rune::is_headless() {
        return;
    }
    let identity = rune_notify::Identity::new(app::APP_INSTANCE_ID, "SDWorkflow")
        .activation(NOTIFICATION_SCHEME);
    if let Err(error) = rune_notify::register(&identity) {
        eprintln!("notifications: {error}");
    }
    rune_notify::prepare();
}

fn on_open_url(state: &mut app::State, url: &str, _: &mut rune::Tx) {
    if let Some(click) = rune_notify::click_from_url(url) {
        state.open_notification_click(&click);
    } else {
        state.start_refresh();
    }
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
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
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
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let _ = dotenvy::from_path(dir.join(".env"));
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
    configure_notifications();
    if !headless && !rune::single_instance(app::APP_INSTANCE_ID) {
        return;
    }
    let mut app = rune::App::new(app::app_spec())
        .keep_running()
        .on_close_request(app::close_request)
        .on_open_url(on_open_url);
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
    let notification_handle = handle.clone();
    rune_notify::on_click(move |click| {
        notification_handle.update(move |state, _| state.open_notification_click(&click));
    });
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
    use crate::model::{AgentMessage, AgentSession, AgentSessionDetail, CharacterCard, Job};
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
    fn global_job_toast_is_rendered_at_the_top_right() {
        use crate::api::Snapshot;

        let mut s = fixture();
        s.tab = Tab::Jobs;
        let running = Job {
            id: "j-toast".into(),
            project_id: "p1".into(),
            kind: "video".into(),
            state: "running".into(),
            ..Job::default()
        };
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            assets: s.assets.clone(),
            jobs: vec![running.clone()],
            ..Snapshot::default()
        });
        let mut failed = running;
        failed.state = "failed".into();
        failed.error = Some("模型超时".into());
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            assets: s.assets.clone(),
            jobs: vec![failed],
            ..Snapshot::default()
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let overlay = rect_of(&rt, "global-toast-overlay");
        assert!(
            overlay[0] > 1000.0,
            "toast should sit near the right edge: {overlay:?}"
        );
        assert!(
            overlay[1] < 80.0,
            "toast should sit near the top: {overlay:?}"
        );
        assert!(rt.find("global-toast-1").is_some());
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
            "latest_version": "2.1.0",
            "mobile": {
                "version": "2.1.0",
                "url": "https://updates.example/SDWorkflow-mobile.apk",
                "sha256": "a".repeat(64),
                "size": 1024
            }
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("update-check").is_some());
        assert!(
            rt.find("update-apply").is_some(),
            "有新版本时应显示安装按钮"
        );
        assert!(
            rt.find("update-mobile").is_none(),
            "桌面端不应出现移动端自更新入口"
        );
        assert!(
            rt.find("update-mobile-badge").is_none(),
            "桌面端不应展示移动端版本状态"
        );
        rt.click("update-apply");
        rt.update(|state, _| {
            state.update_installing_targets.insert("desktop".into());
        });
        rt.frame(0.0);
        let button_texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        assert!(
            button_texts.iter().any(|text| text.contains("安装中…")),
            "安装器启动后按钮应显示安装中：{button_texts:?}"
        );
        assert!(
            !button_texts
                .iter()
                .any(|text| text.contains("更新桌面端 v2.1.0")),
            "安装中按钮不能退回更新/下载文本：{button_texts:?}"
        );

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
    fn config_update_on_mobile_can_update_desktop_and_itself() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = crate::app::ConfigCat::Update;
        s.mobile_client = true;
        s.update = Some(serde_json::json!({
            "current_version": "2.0.0",
            "configured": true,
            "available": true,
            "latest_version": "2.1.0",
            "mobile": {
                "version": "2.2.0",
                "url": "https://updates.example/SDWorkflow-mobile.apk",
                "sha256": "a".repeat(64),
                "size": 1024
            }
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("update-apply").is_some(), "手机端应能更新桌面端");
        assert!(rt.find("update-mobile").is_some(), "手机端应能更新自己");
        assert!(
            rt.find("update-all").is_some(),
            "两端都有更新时手机端应有一键更新所有"
        );
        assert!(rt.find("update-mobile-badge").is_some());
        let button = |rt: &Runtime<State>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };

        // 一个在下载时另一个仍可点击：桌面端下载中不能锁住移动端更新按钮。
        rt.update(|state, _| {
            state.update_applying_targets.insert("desktop".into());
        });
        rt.frame(0.0);
        assert!(button(&rt, "update-apply").disabled);
        assert!(!button(&rt, "update-mobile").disabled);
        rt.click("update-mobile");
        assert!(
            rt.state
                .toast
                .as_deref()
                .is_some_and(|toast| toast.contains("测试状态")),
            "桌面端下载中点击移动端更新不应被禁用"
        );

        // 桌面端安装器已启动、移动端下载中也同样互不影响。
        rt.update(|state, _| {
            state.update_applying_targets.clear();
            state.update_applying_targets.insert("mobile".into());
            state.update_installing_targets.insert("desktop".into());
        });
        rt.frame(0.0);
        assert!(button(&rt, "update-apply").disabled);
        assert!(button(&rt, "update-mobile").disabled);
        assert!(
            button(&rt, "update-all").disabled,
            "两端都在忙时一键更新全部按钮应禁用"
        );
        rt.update(|state, _| {
            state.update_installing_targets.insert("mobile".into());
            state.update_applying_targets.clear();
        });
        rt.frame(0.0);
        let labels: Vec<String> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
        assert!(
            labels.iter().any(|text| text.contains("安装中…")),
            "移动端安装器启动后按钮应显示安装中：{labels:?}"
        );
        assert!(
            !labels.iter().any(|text| text.contains("更新移动端 v2.2.0")),
            "移动端安装中按钮不能退回更新/下载文本：{labels:?}"
        );
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        for key in [
            "update-check",
            "update-apply",
            "update-mobile",
            "update-all",
        ] {
            let rect = rect_of(&rt, key);
            assert!(
                rect[0] >= 0.0 && rect[0] + rect[2] <= 391.0,
                "{key} 超出手机视口：{rect:?}"
            );
        }
    }

    #[test]
    fn config_update_hides_mobile_update_after_install_version_matches_manifest() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = crate::app::ConfigCat::Update;
        s.mobile_client = true;
        s.mobile_version = "2.0.0-alpha.1".into();
        s.update = Some(serde_json::json!({
            "current_version": "2.0.0-alpha.1",
            "configured": true,
            "available": false,
            "latest_version": "2.0.0-alpha.1",
            "mobile": {
                "version": "2.0.0-alpha.1",
                "url": "https://updates.example/SDWorkflow-mobile.apk",
                "sha256": "a".repeat(64),
                "size": 1024
            }
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("update-check").is_some());
        assert!(
            rt.find("update-mobile").is_none(),
            "安装版本已等于清单版本时不应继续提示更新移动端"
        );
        assert!(rt.find("update-mobile-badge").is_some());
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

    fn click_key(rt: &mut Runtime<State>, key: &str) {
        let rect = rect_of(rt, key);
        let x = rect[0] + rect[2] * 0.5;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn compact_sidebars_open_as_secondary_menus_and_close_after_selection() {
        for tab in Tab::ALL {
            let mut state = fixture();
            state.tab = tab;
            let mut rt = Runtime::new(state, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
            rt.frame(0.0);
            let top = rect_of(&rt, "topbar");
            let toggle = rect_of(&rt, "mobile-sidebar-toggle");
            let status = rect_of(&rt, "statusbar");
            let main = rect_of(&rt, &format!("desk-main-{}", tab.id()));
            assert!(
                rt.find("mobile-sidebar-toggle").is_some(),
                "{tab:?} should expose the secondary menu"
            );
            assert!(
                rt.find(&format!("desk-sidebar-{}", tab.id())).is_none(),
                "{tab:?} should not stack its sidebar above the main content"
            );
            assert!(
                (top[3] - 122.0).abs() <= 0.5,
                "unexpected compact topbar: {top:?}"
            );
            assert!(
                toggle[1] >= top[1] && toggle[1] + toggle[3] <= top[1] + top[3] + 1.0,
                "secondary menu toggle should stay inside the topbar"
            );
            assert!(
                toggle[2] >= 370.0 && toggle[3] >= 30.0,
                "secondary menu toggle should span the compact topbar: {toggle:?}"
            );
            assert!(
                main[1] >= top[1] + top[3] - 1.0,
                "{tab:?} main must stay below the secondary menu: {top:?} {main:?}"
            );

            rt.update(|state, _| state.mobile_sidebar_open = true);
            rt.frame(1.0 / 60.0);
            let overlay = rect_of(&rt, "mobile-sidebar-overlay");
            let drawer = rect_of(&rt, "mobile-sidebar-drawer");
            let sidebar = rect_of(&rt, &format!("desk-sidebar-{}", tab.id()));
            assert!(overlay[2] >= 389.0 && overlay[3] > 500.0);
            assert!(
                overlay[1] >= top[1] + top[3] - 1.0 && overlay[1] + overlay[3] <= status[1] + 1.0,
                "secondary drawer should cover only the desk body: overlay={overlay:?} status={status:?}"
            );
            assert!(drawer[2] <= 336.0 && drawer[2] >= 260.0);
            assert!(sidebar[0] >= drawer[0] && sidebar[2] <= drawer[2] + 1.0);
        }

        let mut state = fixture();
        state.tab = Tab::Config;
        state.config_cat = ConfigCat::Models;
        let mut rt = Runtime::new(state, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        click_key(&mut rt, "mobile-sidebar-toggle");
        assert!(rt.state.mobile_sidebar_open);
        click_key(&mut rt, "config-cat-creative");
        assert!(!rt.state.mobile_sidebar_open);
        assert_eq!(rt.state.config_cat, ConfigCat::Creative);
        assert!(rt.find("mobile-sidebar-overlay").is_none());
    }

    #[test]
    fn asset_drag_preview_is_a_compact_thumbnail_without_label() {
        let mut state = fixture();
        state
            .assets
            .iter_mut()
            .find(|asset| asset.id == "a1")
            .expect("a1 fixture")
            .review_state = "approved".into();
        state.tab = Tab::Editor;
        let mut rt = Runtime::new(state, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        click_key(&mut rt, "mobile-sidebar-toggle");
        rt.settle_all();
        rt.frame(0.0);

        let asset = rect_of(&rt, "asset-a1");
        let x = asset[0] + asset[2] * 0.5;
        let y = asset[1] + asset[3] * 0.5;
        rt.pointer_down(x, y);
        rt.pointer_move(x + 28.0, y);
        rt.frame(1.0 / 60.0);

        let drag = rt.active_app_drag().expect("asset drag should be active");
        assert!(
            drag.preview_label().is_none(),
            "asset drag preview must not fall back to a filename label"
        );
        let preview = rt
            .app_drag_preview_rect()
            .expect("custom asset drag thumbnail should be painted");
        assert!(
            (preview[2] - 84.0).abs() <= 2.0 && (preview[3] - 66.0).abs() <= 2.0,
            "drag preview should be thumb-sized instead of copying the full row: {preview:?}"
        );
        assert!(
            preview[2] < asset[2] * 0.5,
            "drag preview must not include the filename row: preview={preview:?} row={asset:?}"
        );

        rt.pointer_up(x + 28.0, y);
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

        // 配置 → 项目设定；提示词不再作为独立页面。
        rt.click("tab-config");
        assert!(rt.find("config-cat-prompts").is_none());
        rt.click("config-cat-creative");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("project-creative-summary").is_some());
        rt.click("creative-edit");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("creative-dialog-box").is_some());
        rt.click("creative-close");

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
        assert!(rt.find("creative-preset-aspect_ratio-0").is_some());
        assert!(rt.find("creative-preset-aspect_ratio-1").is_some());
        assert_eq!(
            rt.state
                .creative_fields
                .get("aspect_ratio")
                .map(|field| field.text.as_str()),
            Some("16:9")
        );
        rt.click("creative-preset-aspect_ratio-1");
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state
                .creative_fields
                .get("aspect_ratio")
                .map(|field| field.text.as_str()),
            Some("9:16")
        );
        assert!(rt.find("creative-style-select").is_some());
        assert!(rt.find("creative-characters-select").is_some());
        assert!(rt.find("creative-scenes").is_some());
        assert!(rt.find("creative-keywords").is_some());
        assert!(rt.find("creative-save").is_some());
        let dialog = rect_of(&rt, "creative-dialog-box");
        rt.wheel(
            dialog[0] + dialog[2] * 0.5,
            dialog[1] + dialog[3] * 0.5,
            -1600.0,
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
    fn creative_style_picker_merges_visible_cards_and_supports_one_click_use() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Creative;
        s.creative_editor_open = true;
        s.global_styles = vec![serde_json::json!({
            "id": "style-global",
            "name": "全局风格",
            "summary": "全局数据库中的风格卡",
            "family": "graphic",
            "scope": "global",
            "has_frame": true
        })];
        s.open_resource_picker(ResourcePickerTarget::CreativeStyle);
        let pixel = rune::Pixels::from_rgba(2, 2, [90u8, 120, 220, 255].repeat(4));
        s.thumbnails
            .insert(State::style_frame_key("style-global"), pixel);
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("resource-picker-item-style1").is_some());
        assert!(rt.find("resource-picker-item-style-global").is_some());
        assert!(rt.find("resource-picker-use-style-global").is_some());
        assert!(rt.find("resource-picker-thumb-style-global").is_some());

        rt.click("resource-picker-use-style-global");
        rt.frame(1.0 / 60.0);

        assert_eq!(rt.state.creative_style_id.as_deref(), Some("style-global"));
        assert_eq!(rt.state.resource_picker, None);
        assert!(rt.find("resource-picker-box").is_none());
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
    fn resource_cards_fill_each_flex_row_without_leaving_a_half_empty_last_card() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Characters;
        s.characters = (1..=3)
            .map(|index| CharacterCard {
                id: format!("c{index}"),
                project_id: Some("p1".into()),
                scope: "project".into(),
                name: format!("角色 {index}"),
                ..CharacterCard::default()
            })
            .collect();
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let first = rect_of(&rt, "character-card-c1");
        let second = rect_of(&rt, "character-card-c2");
        let third = rect_of(&rt, "character-card-c3");
        assert!(first[2] >= 350.0 && second[2] >= 350.0 && third[2] >= 350.0);
        assert!((first[1] - second[1]).abs() < 1.0, "前两张应在同一行");
        assert!(third[1] > first[1], "第三张应换到下一行");
        let first_right = second[0] + second[2];
        let third_right = third[0] + third[2];
        assert!(
            (first_right - third_right).abs() < 2.0,
            "最后一张应拉伸到整行右边缘：{first:?} {second:?} {third:?}"
        );
        assert!(
            third[2] > 350.0 + 20.0,
            "单独一行的一张卡片应占满剩余宽度：{third:?}"
        );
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
        assert_eq!(rt.state.timeline_tool, TimelineTool::Select);
        assert!(
            crate::timeline::clip_count(rt.state.timeline_doc.as_ref().unwrap()) > 1,
            "播放头处应被切开并自动恢复选择工具"
        );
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
                        "name": "workspace",
                        "arguments": { "action": "query", "table": "branch" }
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
            tool: Some("workspace".into()),
            arguments: Some(serde_json::json!({ "action": "query", "table": "branch" })),
            ..Default::default()
        });
        s.apply_agent_progress(AgentProgressEvent {
            session_id: "s1".into(),
            phase: "tool_finished".into(),
            step: Some(2),
            tool: Some("workspace".into()),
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
        assert_eq!(run.steps[1].tool.as_deref(), Some("workspace"));
        assert_eq!(
            run.steps[1].arguments,
            Some(serde_json::json!({ "action": "query", "table": "branch" }))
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
                        "name": "workspace",
                        "arguments": { "action": "query", "table": "branch" }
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
    fn agent_user_ask_many_options_stay_inside_a_short_viewport_and_scroll() {
        use crate::model::{AgentUserAsk, AgentUserAskOption};

        let mut s = fixture();
        s.agent_user_ask = Some(AgentUserAsk {
            id: "ask-many".into(),
            session_id: "s1".into(),
            project_id: Some("p1".into()),
            kind: "visual_style".into(),
            question: "请选择本轮画面方案".into(),
            detail: "选项较多时应在弹窗内部滚动。".into(),
            options: (0..14)
                .map(|index| AgentUserAskOption {
                    value: format!("option-{index}"),
                    label: format!("方案 {index}"),
                    description: "较长的说明文字，用来验证选项不会被撑出窗口。".into(),
                    group: Some(format!("分组 {}", index % 4)),
                    preview_url: None,
                })
                .collect(),
            multiple: false,
            allow_cancel: true,
            created_at: 1,
        });
        let mut rt = Runtime::new(s, crate::ui::view, (480.0, 640.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let box_rect = rect_of(&rt, "agent-user-ask-box");
        let options_rect = rect_of(&rt, "agent-user-ask-options");
        assert!(box_rect[0] >= -0.5 && box_rect[1] >= -0.5);
        assert!(box_rect[0] + box_rect[2] <= 480.5, "{box_rect:?}");
        assert!(box_rect[1] + box_rect[3] <= 640.5, "{box_rect:?}");
        assert!(
            options_rect[3] > 0.0 && options_rect[3] < box_rect[3] - 80.0,
            "选项区应被限制在弹窗内滚动：box={box_rect:?}, options={options_rect:?}"
        );
        assert!(rt.find("agent-user-ask-option-13").is_some());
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

    const PHONE_VIEWPORT: (f32, f32) = (390.0, 844.0);
    const PHONE_SAFE: [f32; 4] = [32.0, 0.0, 24.0, 0.0];
    const PHONE_KEYBOARD: f32 = 280.0;

    fn check_phone_dialog(
        build: impl FnOnce() -> State,
        box_key: &str,
        keys: &[&str],
        inspect: impl FnOnce(&Runtime<State>, [f32; 4]),
    ) {
        let mut rt = Runtime::new(
            build(),
            crate::ui::view,
            PHONE_VIEWPORT,
            Env::new(true, 1.0),
        );
        rt.set_safe_area(PHONE_SAFE);
        rt.set_keyboard_inset(PHONE_KEYBOARD);
        rt.frame(0.0);
        let box_rect = rect_of(&rt, box_key);
        let left_limit = 7.0;
        let top_limit = PHONE_SAFE[0] + 7.0;
        let right_limit = PHONE_VIEWPORT.0 - 7.0;
        let bottom_limit = PHONE_VIEWPORT.1 - PHONE_KEYBOARD.max(PHONE_SAFE[2]) - 7.0;
        assert!(
            box_rect[0] >= left_limit
                && box_rect[1] >= top_limit
                && box_rect[0] + box_rect[2] <= right_limit
                && box_rect[1] + box_rect[3] <= bottom_limit,
            "{box_key} 应动态限制在安全区与键盘上方: box={box_rect:?}"
        );
        for key in keys {
            let rect = rect_of(&rt, key);
            assert!(
                rect[0] >= box_rect[0] - 0.6
                    && rect[0] + rect[2] <= box_rect[0] + box_rect[2] + 0.6,
                "{box_key}/{key} 横向超出弹窗: item={rect:?}, box={box_rect:?}"
            );
        }
        inspect(&rt, box_rect);
    }

    fn ignore_phone_dialog(_: &Runtime<State>, _: [f32; 4]) {}

    #[test]
    fn mobile_dialogs_fit_viewport_safe_area_and_keyboard_without_horizontal_overflow() {
        use crate::model::{AgentUserAsk, AgentUserAskOption, CostAsk, CostItem};

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.tab = Tab::Config;
                s.config_cat = ConfigCat::Characters;
                s.character_selected = Some("a1".into());
                s.character_editor_open = true;
                s
            },
            "character-dialog-box",
            &[
                "character-name",
                "character-wardrobe",
                "character-appearance",
                "character-consistency",
                "character-negative",
                "character-turnaround-0",
                "character-turnaround-1",
                "character-turnaround-2",
                "character-save-global",
                "character-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.tab = Tab::Config;
                s.config_cat = ConfigCat::Styles;
                s.style_selected = Some("style1".into());
                s.style_editor_open = true;
                s
            },
            "style-dialog-box",
            &[
                "style-name",
                "style-en",
                "style-family-graphic",
                "style-summary",
                "style-image-model-default",
                "style-video-model-default",
                "style-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.effects = vec![serde_json::json!({
                    "id": "eff1",
                    "name": "淡入淡出",
                    "family": "transition",
                    "category": "transition",
                    "renderer": "fade",
                    "summary": "用于转场",
                    "tags": ["转场"]
                })];
                s.effect_selected = Some("eff1".into());
                s.effect_editor_open = true;
                s
            },
            "effect-dialog-box",
            &[
                "effect-name",
                "effect-category",
                "effect-tags",
                "effect-summary",
                "effect-renderer",
                "effect-params",
                "effect-save-global",
                "effect-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.tab = Tab::Config;
                s.config_cat = ConfigCat::Workflows;
                s.workflow_editor_open = true;
                s.workflow_selected_node = Some("n1".into());
                s
            },
            "workflow-dialog-box",
            &[
                "workflow-name",
                "workflow-save-global",
                "workflow-node-prompt",
                "workflow-node-label",
                "workflow-node-when",
                "workflow-run",
                "workflow-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.episode_editor_open = true;
                s
            },
            "episode-dialog-box",
            &[
                "episode-number",
                "episode-title",
                "episode-status",
                "episode-summary",
                "episode-save",
                "episode-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.tab = Tab::Jobs;
                s.job_selected = Some("j1".into());
                s.job_retry_open = true;
                s
            },
            "job-retry-dialog-box",
            &[
                "job-retry-prompt",
                "job-retry-width",
                "job-retry-height",
                "job-retry-provider",
                "job-retry-model",
                "job-retry-submit",
                "job-retry-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.cost_pending = Some(CostAsk {
                    id: "cost1".into(),
                    summary: "生成 20 张分镜图".into(),
                    total: 1.25,
                    currency: "CNY".into(),
                    confidence: "fallback".into(),
                    source: "保守默认价".into(),
                    note: Some("价格说明较长时也应换行".into()),
                    items: (0..20)
                        .map(|index| CostItem {
                            label: format!("分镜图 {index}"),
                            quantity: 1.0,
                            unit: "张".into(),
                            unit_price: 0.0625,
                            subtotal: 0.0625,
                        })
                        .collect(),
                    local_available: true,
                    local_reason: "本地 ComfyUI 可用".into(),
                    created_at: 1,
                });
                s
            },
            "cost-dialog-box",
            &[
                "cost-dialog-body",
                "cost-approve",
                "cost-use-local",
                "cost-cancel",
            ],
            |rt, _| {
                let body = rect_of(rt, "cost-dialog-body");
                let approve = rect_of(rt, "cost-approve");
                assert!(
                    body[3] > 0.0 && body[1] + body[3] <= approve[1] + 0.6,
                    "花费明细应限制在弹窗内滚动: body={body:?}, approve={approve:?}"
                );
            },
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.agent_user_ask = Some(AgentUserAsk {
                    id: "ask1".into(),
                    session_id: "s1".into(),
                    project_id: Some("p1".into()),
                    kind: "choice".into(),
                    question: "请选择画面方案".into(),
                    detail: "选项较多时在弹窗内部滚动".into(),
                    options: (0..10)
                        .map(|index| AgentUserAskOption {
                            value: format!("v{index}"),
                            label: format!("方案 {index}"),
                            description: "较长说明文字".into(),
                            group: Some("分组".into()),
                            preview_url: None,
                        })
                        .collect(),
                    multiple: true,
                    allow_cancel: true,
                    created_at: 1,
                });
                s
            },
            "agent-user-ask-box",
            &[
                "agent-user-ask-question",
                "agent-user-ask-option-0",
                "agent-user-ask-option-9",
                "agent-user-ask-confirm",
                "agent-user-ask-cancel",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.review_preview_id = Some("a1".into());
                s
            },
            "review-preview-box",
            &["review-preview-close"],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.review_rework_ids = vec!["a1".into()];
                s
            },
            "review-rework-box",
            &[
                "review-rework-close",
                "review-rework-note",
                "review-rework-param-prompt",
                "review-rework-param-width",
                "review-rework-param-height",
                "review-rework-extra",
                "review-rework-submit",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.open_resource_picker(ResourcePickerTarget::CharacterThumbnail);
                s
            },
            "resource-picker-box",
            &[
                "resource-picker-search",
                "resource-picker-item-a1",
                "resource-picker-clear",
                "resource-picker-cancel",
                "resource-picker-confirm",
                "resource-picker-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.tab = Tab::Config;
                s.config_cat = ConfigCat::Creative;
                s.creative_editor_open = true;
                s
            },
            "creative-dialog-box",
            &[
                "creative-field-genre",
                "creative-field-logline",
                "creative-scenes",
                "creative-keywords",
                "creative-style-select",
                "creative-save",
                "creative-close",
            ],
            ignore_phone_dialog,
        );

        check_phone_dialog(
            || {
                let mut s = fixture();
                s.adobe_dialog_open = true;
                s
            },
            "adobe-dialog-box",
            &[
                "adobe-head",
                "adobe-path",
                "adobe-open-submit",
                "adobe-cancel",
                "adobe-close",
            ],
            ignore_phone_dialog,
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
    fn assistant_code_blocks_have_controlled_execute_button_and_result() {
        let mut s = fixture();
        s.agent_session_id = Some("s1".into());
        s.agent_detail = Some(AgentSessionDetail {
            session: AgentSession {
                id: "s1".into(),
                project_id: Some("p1".into()),
                title: "代码执行".into(),
                ..AgentSession::default()
            },
            messages: vec![
                AgentMessage {
                    id: "m-assistant".into(),
                    session_id: "s1".into(),
                    role: "assistant".into(),
                    content: "先查一下：\n```sql\nSELECT 1;\n```".into(),
                    ..AgentMessage::default()
                },
                AgentMessage {
                    id: "m-user".into(),
                    session_id: "s1".into(),
                    role: "user".into(),
                    content: "```python\nprint(1)\n```".into(),
                    ..AgentMessage::default()
                },
            ],
        });
        s.agent_code_results.insert(
            "m-assistant:1".into(),
            AgentCodeResult {
                output: "{\"rows\":[[1]]}".into(),
                is_error: false,
            },
        );
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-code-run-m-assistant:1").is_some());
        assert!(rt.find("agent-code-result-m-assistant:1").is_some());
        assert!(rt.find("agent-code-run-m-user:0").is_none());
    }

    #[test]
    fn assistant_markdown_tables_render_in_agent_messages() {
        let mut s = fixture();
        s.agent_session_id = Some("s1".into());
        s.agent_detail = Some(AgentSessionDetail {
            session: AgentSession {
                id: "s1".into(),
                project_id: Some("p1".into()),
                title: "Markdown 表格".into(),
                ..AgentSession::default()
            },
            messages: vec![AgentMessage {
                id: "m-table".into(),
                session_id: "s1".into(),
                role: "assistant".into(),
                content:
                    "| 工具 | 用途 | 状态 |\n| :--- | :--- | ---: |\n| `workspace` | 工作区数据库 | 可用 |"
                        .into(),
                ..AgentMessage::default()
            }],
        });
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-markdown-table-m-table-0").is_some());
        assert!(rt.find("agent-markdown-table-m-table-0-head-1").is_some());
        assert!(rt.find("agent-markdown-table-m-table-0-r0-c1").is_some());
    }

    #[test]
    fn agent_send_button_is_highlighted_when_input_has_content() {
        let find_send = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some("agent-send"))
                .expect("agent-send button")
        };

        let mut empty_s = fixture();
        empty_s.mobile_agent_open = true;
        let mut empty = Runtime::new(
            empty_s,
            crate::ui::view,
            PHONE_VIEWPORT,
            Env::new(true, 1.0),
        );
        empty.frame(0.0);
        let empty_button = find_send(&empty);
        assert!(empty_button.disabled);
        assert_eq!(empty_button.fill, crate::theme::palette().button_ghost);

        let mut s = fixture();
        s.mobile_agent_open = true;
        s.agent_input = rune::TextEdit::new("写一句测试消息");
        let mut typed = Runtime::new(s, crate::ui::view, PHONE_VIEWPORT, Env::new(true, 1.0));
        typed.frame(0.0);
        let typed_button = find_send(&typed);
        assert!(!typed_button.disabled);
        assert_eq!(typed_button.fill, crate::theme::palette().button_primary);
        assert_ne!(typed_button.fill, empty_button.fill);
    }

    #[test]
    fn mobile_agent_collapse_returns_to_workspace_instead_of_showing_desktop_rail() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.mobile_agent_open = true;
        s.agent_collapsed = true;
        let mut rt = Runtime::new(s, crate::ui::view, PHONE_VIEWPORT, Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("agent-input").is_some());
        assert!(
            rt.find("agent-rail").is_none(),
            "手机端打开 Agent 时不应沿用桌面端收起状态显示窄条"
        );

        rt.update(|state, _| state.agent_collapsed = false);
        rt.click("agent-collapse");
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.mobile_agent_open);
        assert!(!rt.state.agent_collapsed);
        assert!(rt.find("agent-rail").is_none());
        assert!(rt.find("review-grid").is_some());
    }

    #[test]
    fn mobile_agent_markdown_wraps_inside_the_message_card() {
        let mut s = fixture();
        s.mobile_agent_open = true;
        s.agent_session_id = Some("s1".into());
        s.agent_detail = Some(AgentSessionDetail {
            session: AgentSession {
                id: "s1".into(),
                project_id: Some("p1".into()),
                title: "移动端换行".into(),
                ..AgentSession::default()
            },
            messages: vec![AgentMessage {
                id: "m-wrap".into(),
                session_id: "s1".into(),
                role: "assistant".into(),
                content:
                    "这是 **移动端 Agent** 的 `ask_user` 工具说明，后面跟着需要在窄屏里自动换行的很长消息，不能向右溢出屏幕，也不能被裁掉。"
                        .repeat(6),
                ..AgentMessage::default()
            }],
        });
        let mut rt = Runtime::new(s, crate::ui::view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        let card = rect_of(&rt, "agent-msg-m-wrap");
        let markdown = rect_of(&rt, "agent-markdown-m-wrap");
        let paragraph = rect_of(&rt, "md-block-0");
        assert!(card[0] >= 0.0 && card[0] + card[2] <= 391.0);
        assert!(markdown[0] + markdown[2] <= card[0] + card[2] + 0.5);
        assert!(paragraph[0] + paragraph[2] <= card[0] + card[2] + 0.5);
        assert!(paragraph[3] > 30.0, "长消息应换成多行而不是单行溢出");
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
    fn review_config_exposes_manual_import_auto_approve_choice() {
        let mut s = fixture();
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Review;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("review-manual-import-review").is_some());
        assert!(rt.find("review-manual-import-auto-approve").is_some());
        rt.click("review-manual-import-auto-approve");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.toast.is_some() || rt.state.review_auto_approve);
    }

    #[test]
    fn review_and_editor_render_image_thumbnails_and_review_opens_large_preview() {
        let pixel = || rune::Pixels::from_rgba(2, 2, [255u8, 90, 40, 255].repeat(4));
        let mut s = fixture();
        s.assets
            .iter_mut()
            .find(|asset| asset.id == "a1")
            .expect("a1 fixture")
            .review_state = "approved".into();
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
        assert!(
            rt.find("asset-a3").is_none(),
            "未通过素材不应出现在剪辑素材库"
        );
        rt.click("asset-a1");
        rt.frame(0.0);
        assert!(rt.find("asset-thumb-a1").is_some());
        assert!(rt.find("editor-image-preview").is_some());
    }

    #[test]
    fn diagnostics_page_shows_loading_retry_and_logs_error_states() {
        let mut s = fixture();
        s.diagnostics = None;
        s.diagnostics_logs = None;
        s.tab = Tab::Config;
        s.config_cat = ConfigCat::Diagnostics;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("config-diagnostics").is_some());
        assert!(rt.find("diagnostics-retry").is_some());

        rt.update(|state, _| {
            state.diagnostics_loading = true;
            state.diagnostics_error = None;
        });
        rt.frame(0.0);
        assert!(rt.find("config-diagnostics").is_some());

        rt.update(|state, _| {
            state.diagnostics_loading = false;
            state.diagnostics_error = Some("无法连接服务".into());
        });
        rt.frame(0.0);
        assert!(rt.find("diagnostics-retry").is_some());

        rt.update(|state, _| {
            state.diagnostics = Some(crate::model::Diagnostics::default());
            state.diagnostics_logs_error = Some("日志加载失败".into());
        });
        rt.frame(0.0);
        assert!(rt.find("diagnostics-log-refresh").is_some());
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
        assert!(rt.find("review-rework-param-width").is_some());
        assert!(rt.find("review-rework-param-height").is_some());
        assert!(rt.find("review-rework-extra").is_some());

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
            state
                .review_rework_fields
                .get_mut("width")
                .unwrap()
                .replace_text("1920");
            state
                .review_rework_extra
                .replace_text(r#"{"denoise": 0.55}"#);
        });
        rt.frame(0.0);
        rt.click("review-rework-submit");
        rt.frame(0.0);
        assert!(rt.state.review_rework_ids.is_empty());
        assert!(rt.state.review_picked.is_empty());
        assert!(rt.find("review-rework-dialog").is_none());
    }

    #[test]
    fn review_rework_requires_note_or_prompt_and_blocks_reopen_while_pending() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("review-rework-a1");
        rt.frame(0.0);
        rt.click("review-rework-submit");
        rt.frame(0.0);
        assert!(!rt.state.review_rework_ids.is_empty());
        assert!(
            rt.state
                .action_error
                .as_deref()
                .is_some_and(|error| error.contains("修改要求或提示词"))
        );
        assert!(rt.find("review-rework-dialog").is_some());

        rt.update(|state, _| {
            state.review_rework_note = rune::TextEdit::new("把背景换成海边");
        });
        rt.frame(0.0);
        rt.click("review-rework-submit");
        rt.frame(0.0);
        assert!(rt.state.review_rework_ids.is_empty());
        assert!(rt.find("review-rework-dialog").is_none());

        rt.update(|state, _| {
            state.action_pending = true;
        });
        rt.frame(0.0);
        rt.click("review-rework-a1");
        rt.frame(0.0);
        assert!(
            rt.state.review_rework_ids.is_empty(),
            "提交请求进行中不应再次弹出修改界面"
        );
        assert!(rt.find("review-rework-dialog").is_none());
    }

    #[test]
    fn review_rework_model_picker_uses_provider_catalog() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        s.provider_catalog = Some(
            serde_json::from_value(serde_json::json!({
                "providers": [
                    {
                        "id": "ark",
                        "name": "火山方舟",
                        "models": [{"id": "seedream-5-0", "model_type": "image"}]
                    },
                    {
                        "id": "bailian",
                        "name": "阿里百炼",
                        "models": [{"id": "qwen-image-2.0", "model_type": "image"}]
                    }
                ]
            }))
            .unwrap(),
        );
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.click("review-rework-a1");
        rt.frame(0.0);
        rt.click("review-rework-param-provider");
        rt.frame(0.0);
        assert!(rt.find("review-rework-option-provider-bailian").is_some());
        rt.click("review-rework-option-provider-bailian");
        rt.frame(0.0);
        assert_eq!(
            rt.state.review_rework_fields.get("provider").unwrap().text,
            "bailian"
        );
        assert_eq!(
            rt.state.review_rework_fields.get("model").unwrap().text,
            "qwen-image-2.0"
        );
        rt.click("review-rework-param-model");
        rt.frame(0.0);
        assert!(
            rt.find("review-rework-option-model-bailian-qwen-image-2.0")
                .is_some()
        );
    }

    #[test]
    fn review_versions_default_to_latest_and_keep_the_selected_version() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        s.assets[0].slot_id = Some("slot-a1".into());
        s.assets[0].created_at = 10;
        let mut latest = s.assets[0].clone();
        latest.id = "a1-v2".into();
        latest.rel_path = "clips/a1-v2.png".into();
        latest.created_at = 20;
        s.assets.push(latest);
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        rt.click("review-detail-a1");
        rt.frame(0.0);
        assert_eq!(rt.state.review_detail_id.as_deref(), Some("a1-v2"));
        assert!(rt.find("review-detail-version-1").is_some());
        assert!(rt.find("review-detail-version-2").is_some());

        rt.click("review-detail-version-1");
        rt.frame(0.0);
        assert_eq!(rt.state.review_detail_id.as_deref(), Some("a1"));

        rt.click("detail-rework");
        rt.frame(0.0);
        assert_eq!(rt.state.review_rework_ids, vec!["a1-v2".to_string()]);
        assert!(rt.find("review-rework-version-1").is_some());
        assert!(rt.find("review-rework-version-2").is_some());
        assert!(
            rt.find("review-rework-thumb-a1-v2").is_some(),
            "修改素材弹窗应显示当前版本缩略图"
        );

        rt.click("review-rework-version-1");
        rt.frame(0.0);
        assert_eq!(rt.state.review_rework_ids, vec!["a1".to_string()]);
        assert_eq!(rt.state.review_detail_id.as_deref(), Some("a1"));
        assert!(
            rt.find("review-rework-thumb-a1").is_some(),
            "切换版本后缩略图应跟随 V1"
        );
        assert!(rt.find("review-rework-thumb-a1-v2").is_none());
    }

    #[test]
    fn editor_preview_has_no_asset_rail_and_photo_keeps_side_rail() {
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
        let body = rect_of(&rt, "editor-preview-body");
        let image = rect_of(&rt, "editor-image-preview");
        assert!(
            rt.find("editor-asset-rail").is_none(),
            "剪辑预览右侧不应再显示无用的素材操作栏"
        );
        assert!(
            image[2] >= body[2] - 14.0,
            "预览画面应占满预览内容宽度：preview={preview:?}, body={body:?}, image={image:?}"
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
        assert_eq!(rt.state.selected_asset_id, None);
        rt.pointer_up(first_x, first_y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected_asset_id.as_deref(), Some("a1"));

        let drag_start = first[0] + first[2] * 0.25;
        let drag_end = first[0] + first[2] * 0.75;
        rt.check_live_only(false);
        let commits_before_down = rt.stats.commits;
        rt.pointer_down(drag_start, first_y);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.stats.commits, commits_before_down,
            "按下播放头应只更新 Live 状态，避免慢设备上整页提交阻塞手势"
        );
        assert!(!rt.state.timeline_is_scrubbing());
        let commits_before_move = rt.stats.commits;
        rt.pointer_move(drag_end, first_y);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.timeline_is_scrubbing());
        assert_eq!(rt.state.selected_clip_id, None);
        assert_eq!(
            rt.state.playhead_ms, 750,
            "未选中片段拖动时应在 Move 阶段连续更新播放头"
        );
        assert_eq!(
            rt.stats.commits, commits_before_move,
            "播放头 Move 只应更新 Live 句柄，不应重建整页"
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
    fn timeline_clip_drag_uses_nearest_track_gap_and_removes_outside_tracks() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.selected_clip_id = Some("c1".into());
        s.timeline_doc = Some(serde_json::json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [
                {
                    "id": "v1",
                    "kind": "video",
                    "clips": [
                        { "id": "c1", "asset_id": "a1", "start_ms": 0, "duration_ms": 3000, "label": "一" },
                        { "id": "c2", "asset_id": "a2", "start_ms": 3000, "duration_ms": 3000, "label": "二" }
                    ]
                },
                { "id": "v2", "kind": "video", "clips": [] }
            ]
        }));
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.settle_all();
        rt.frame(0.0);

        let clip = rect_of(&rt, "clip-c1");
        let start_x = clip[0] + clip[2] * 0.5;
        let start_y = clip[1] + clip[3] * 0.5;
        let v1 = rect_of(&rt, "timeline-lane-v1");
        let v2 = rect_of(&rt, "timeline-lane-v2");
        let vertical = (v2[1] + v2[3] * 0.5) - (v1[1] + v1[3] * 0.5);
        rt.pointer_down(start_x, start_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(start_x + 200.0, start_y + vertical);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(start_x + 200.0, start_y + vertical);
        rt.frame(1.0 / 60.0);

        let doc = rt.state.timeline_doc.as_ref().expect("timeline");
        assert_eq!(crate::timeline::track_index_of_clip(doc, "c1"), Some(1));
        assert_eq!(
            crate::timeline::clip_value(doc, "c1")
                .as_ref()
                .map(crate::timeline::clip_start),
            Some(3600)
        );

        let moved = rect_of(&rt, "clip-c1");
        let start_x = moved[0] + moved[2] * 0.5;
        let start_y = moved[1] + moved[3] * 0.5;
        rt.pointer_down(start_x, start_y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(start_x + 30.0, start_y + 300.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(start_x + 30.0, start_y + 300.0);
        rt.frame(1.0 / 60.0);
        assert!(
            crate::timeline::clip_value(rt.state.timeline_doc.as_ref().unwrap(), "c1").is_none()
        );
        assert_eq!(rt.state.selected_clip_id, None);
    }

    #[test]
    fn dragging_asset_into_agent_composer_inserts_reference() {
        let mut state = fixture();
        state
            .assets
            .iter_mut()
            .find(|asset| asset.id == "a1")
            .expect("a1 fixture")
            .review_state = "approved".into();
        let mut rt = Runtime::new(state, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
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
    fn dragging_review_asset_into_agent_composer_inserts_reference() {
        let mut state = fixture();
        state.tab = Tab::Review;
        let mut rt = Runtime::new(state, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let card = rect_of(&rt, "review-card-a1");
        let sx = card[0] + card[2] * 0.5;
        let sy = card[1] + card[3] * 0.5;
        rt.pointer_down(sx, sy);
        rt.pointer_move(sx + 18.0, sy);
        rt.frame(1.0 / 60.0);
        assert!(rt.is_app_dragging(), "审阅素材应进入应用内拖拽");
        let (dx, dy) = rt.find("agent-composer").expect("agent composer");
        rt.pointer_move(dx, dy);
        rt.frame(2.0 / 60.0);
        rt.pointer_up(dx, dy);
        rt.frame(3.0 / 60.0);
        assert!(!rt.is_app_dragging());
        assert!(
            rt.state.agent_input.text.contains("[素材: a1.png (a1)]"),
            "input={:?}",
            rt.state.agent_input.text
        );
    }

    #[test]
    fn dropping_media_file_anywhere_requests_import_and_shows_overlay() {
        let mut rt = Runtime::new(
            fixture(),
            crate::ui::view,
            (1440.0, 900.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let path = std::path::PathBuf::from("/tmp/dropped-picture.png");
        rt.drag_files(vec![path.clone()], Some((720.0, 420.0)));
        rt.frame(1.0 / 60.0);
        assert!(rt.state.file_drop_over);
        assert!(rt.find("global-file-drop-overlay").is_some());

        rt.drop_files(vec![path], Some((720.0, 420.0)));
        rt.frame(1.0 / 60.0);
        assert!(!rt.state.file_drop_over);
        assert_eq!(
            rt.state.toast.as_deref(),
            Some("测试状态：动作未发送到服务")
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
            "family": "graphic",
            "scope": "project",
            "tags": ["工程"]
        })];
        s.global_styles = vec![serde_json::json!({
            "id": "style-global",
            "name": "内置风格",
            "family": "graphic",
            "scope": "global",
            "builtin": true,
            "readonly": true,
            "tags": ["电影"]
        })];
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("style-card-style-project").is_some());
        assert!(rt.find("style-card-style-global").is_none());
        rt.click("style-family-toggle-graphic");
        rt.frame(1.0 / 60.0);
        assert!(rt.find("style-card-style-project").is_none());
        rt.click("style-family-toggle-graphic");
        rt.frame(1.0 / 60.0);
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

    #[test]
    fn review_hides_approve_for_approved_assets_and_reject_for_rejected_assets() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        let mut rt = Runtime::new(s, crate::ui::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);

        assert!(rt.find("review-approve-a1").is_some());
        assert!(rt.find("review-reject-a1").is_some());
        assert!(
            rt.find("review-approve-a2").is_none(),
            "已通过的素材不应再显示通过按钮"
        );
        assert!(rt.find("review-reject-a2").is_some());
        assert!(rt.find("review-approve-a4").is_some());
        assert!(
            rt.find("review-reject-a4").is_none(),
            "已打回的素材不应再显示打回按钮"
        );

        rt.click("review-detail-a2");
        rt.frame(0.0);
        assert!(rt.find("detail-approve").is_none());
        assert!(rt.find("detail-reject").is_some());
        rt.click("review-detail-close");
        rt.click("review-detail-a4");
        rt.frame(0.0);
        assert!(rt.find("detail-approve").is_some());
        assert!(rt.find("detail-reject").is_none());
    }

    #[test]
    fn mobile_review_detail_replaces_list_and_fills_viewport_without_clipping() {
        let mut s = fixture();
        s.tab = Tab::Review;
        s.review_filter = 0;
        s.review_detail_id = Some("a1".into());
        let mut rt = Runtime::new(s, crate::ui::view, PHONE_VIEWPORT, Env::new(true, 1.0));
        rt.set_safe_area(PHONE_SAFE);
        rt.frame(0.0);

        assert!(rt.find("review-detail-pane").is_some());
        assert!(
            rt.find("review-grid").is_none(),
            "手机端打开详情时应隐藏素材列表，改为整页详情"
        );
        let pane = rect_of(&rt, "review-detail-pane");
        let available_left = PHONE_SAFE[3] + 7.0;
        let available_right = PHONE_VIEWPORT.0 - PHONE_SAFE[1] - 7.0;
        assert!(
            pane[0] >= available_left
                && pane[0] + pane[2] <= available_right + 0.6
                && pane[2] >= (available_right - available_left) * 0.75,
            "详情页应接近铺满手机可用宽度: pane={pane:?}"
        );
        for key in [
            "review-detail-close",
            "review-detail-thumb-a1",
            "detail-approve",
            "detail-rework",
            "detail-reject",
            "detail-download",
        ] {
            let rect = rect_of(&rt, key);
            assert!(
                rect[0] >= pane[0] - 0.6 && rect[0] + rect[2] <= pane[0] + pane[2] + 0.6,
                "{key} 不应横向超出详情页: item={rect:?}, pane={pane:?}"
            );
        }

        rt.click("detail-download");
        assert!(
            rt.state
                .toast
                .as_deref()
                .is_some_and(|toast| toast.contains("测试状态")),
            "点击下载素材应触发下载动作"
        );

        rt.click("review-detail-close");
        rt.frame(1.0 / 60.0);
        assert!(rt.state.review_detail_id.is_none());
        assert!(rt.find("review-detail-pane").is_none());
        assert!(rt.find("review-grid").is_some());
    }

    #[test]
    fn mobile_export_panel_shows_download_buttons_without_horizontal_clipping() {
        let mut s = fixture();
        s.tab = Tab::Exports;
        s.export_message = Some("已生成剪映草稿「演示」\n/tmp/demo.zip".into());
        s.export_check.as_mut().unwrap().export_total_bytes = 6 * 1024 * 1024 * 1024;
        let mut rt = Runtime::new(s, crate::ui::view, PHONE_VIEWPORT, Env::new(true, 1.0));
        rt.set_safe_area(PHONE_SAFE);
        rt.frame(0.0);

        assert!(rt.find("create-export").is_some());
        assert!(rt.find("create-jianying-export").is_some());
        assert!(rt.find("export-download-e1").is_some());
        let record = rect_of(&rt, "export-record-e1");
        let download = rect_of(&rt, "export-download-e1");
        let right_limit = PHONE_VIEWPORT.0 - PHONE_SAFE[1] - 7.0;
        assert!(
            record[0] >= PHONE_SAFE[3] + 7.0
                && record[0] + record[2] <= right_limit
                && download[0] + download[2] <= record[0] + record[2] + 0.6,
            "手机端导出记录卡片与下载按钮不应横向溢出: record={record:?}, download={download:?}"
        );

        rt.click("export-download-e1");
        assert!(
            rt.state
                .toast
                .as_deref()
                .is_some_and(|toast| toast.contains("测试状态")),
            "点击导出记录下载按钮应触发下载动作"
        );
    }
}
