//! SDWorkflow 的 Rune Android 原生入口。
//!
//! 该包只生成 `libsdw_android.so`，由 `dev.rune.RuneView` 通过 JNI 加载。界面与桌面端
//! 共用同一份 Rust 源码，避免 WebView、桌面端和测试证据出现三套控件样式。

#![deny(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "../../sdw-desktop/src/api.rs"]
pub mod api;
#[path = "../../sdw-desktop/src/app.rs"]
pub mod app;
#[path = "../../sdw-desktop/src/jianying_launcher.rs"]
pub mod jianying_launcher;
#[path = "../../sdw-desktop/src/job_fields.rs"]
pub mod job_fields;
#[path = "../../sdw-desktop/src/labels.rs"]
pub mod labels;
#[path = "../../sdw-desktop/src/model.rs"]
pub mod model;
#[path = "../../sdw-desktop/src/photo.rs"]
pub mod photo;
#[path = "../../sdw-desktop/src/scene3d.rs"]
pub mod scene3d;
#[path = "../../sdw-desktop/src/system_files.rs"]
pub mod system_files;
#[path = "../../sdw-desktop/src/theme.rs"]
pub mod theme;
#[path = "../../sdw-desktop/src/timeline.rs"]
pub mod timeline;
#[path = "../../sdw-desktop/src/ui.rs"]
pub mod ui;
#[path = "../../sdw-desktop/src/video_preview.rs"]
pub mod video_preview;
#[path = "../../sdw-desktop/src/workflow.rs"]
pub mod workflow;

#[cfg(target_os = "android")]
mod notifications;

static UI_READY_LOGGED: AtomicBool = AtomicBool::new(false);

fn poll(state: &mut app::State, now: f64, tx: &mut rune::Tx) -> bool {
    let changed = app::poll(state, now, tx);
    if !UI_READY_LOGGED.load(Ordering::Relaxed)
        && state.health.is_some()
        && !state.waiting_for_first_snapshot()
    {
        UI_READY_LOGGED.store(true, Ordering::Release);
        let text_len = state.projects.len() + state.assets.len() + state.jobs.len() + 1;
        println!("ui_ready text={text_len}");
    }
    changed
}

/// 由 `RuneView.nativeInit` 调用；Android 上 `run()` 只把窗口规格交给宿主并立即返回。
pub fn run() {
    UI_READY_LOGGED.store(false, Ordering::Release);
    labels::configure();
    let mut spec = app::app_spec();
    spec.size = (390.0, 844.0);
    spec.min_size = None;
    spec.view = ui::view;
    spec.poll = Some(poll);
    let app = rune::App::new(spec).keep_running();
    let handle = app.handle();
    #[cfg(target_os = "android")]
    notifications::configure(&handle);
    let state = app::State::new().with_service_waker(Arc::new(move || handle.wake()));
    app.with_state(state).run();
}

rune::android_main!(run);
