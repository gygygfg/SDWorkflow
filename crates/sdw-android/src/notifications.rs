//! Android 系统通知接线：rune-notify 的 JNI 初始化、点击 Intent 转发，以及
//! 应用退到后台时的任务轮询线程。
//!
//! 前台时由 Rune UI 的 `app::poll` 正常刷新作业并推送通知；退到后台后 Rune 暂停绘制和
//! 定时器，改由 `TaskWatchService` 保持进程前台，再由这里的后台线程每 2 秒拉取
//! `/api/v1/jobs`，用与桌面端相同的判定发送任务创建/完成/失败/自动检查通知。

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use jni_sys::{JNI_FALSE, JNI_OK, JNI_TRUE, JNIEnv, JavaVM, jboolean, jint, jobject, jstring};
use rune_notify::android as notify_android;

use crate::api::Client;
use crate::app::{APP_INSTANCE_ID, State, job_snapshot_notifications};

const APP_NAME: &str = "SDWorkflow";
const WATCH_POLL_INTERVAL: Duration = Duration::from_secs(2);

static BACKGROUND_WATCH: AtomicBool = AtomicBool::new(false);
static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

/// Registers notification channels and routes notification taps back into the Rune state.
pub(crate) fn configure(handle: &rune::AppHandle<State>) {
    register_identity();
    let click_handle = handle.clone();
    rune_notify::on_click(move |click| {
        click_handle.update(move |state, _| state.open_notification_click(&click));
    });
    start_background_watcher();
}

fn register_identity() {
    let identity = rune_notify::Identity::new(APP_INSTANCE_ID, APP_NAME);
    if let Err(error) = rune_notify::register(&identity) {
        eprintln!("notifications: {error}");
    }
}

pub(crate) fn set_background_watch(enabled: bool) {
    BACKGROUND_WATCH.store(enabled, Ordering::Release);
    if enabled {
        start_background_watcher();
    }
}

fn start_background_watcher() {
    if WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("sdw-android-task-watch".into())
        .spawn(watch_loop);
    if spawned.is_err() {
        WATCHER_STARTED.store(false, Ordering::Release);
    }
}

fn watch_loop() {
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut seeded = false;
    loop {
        if !BACKGROUND_WATCH.load(Ordering::Acquire) {
            if seeded || !seen.is_empty() {
                seen.clear();
                seeded = false;
            }
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        let client = Client::from_env();
        if let Ok(jobs) = client.fetch_jobs() {
            let context_changed = !seeded;
            let (next_seen, notices) = job_snapshot_notifications(&seen, &jobs, context_changed);
            seen = next_seen;
            seeded = true;
            for notice in notices {
                State::post_system_notification(&notice);
            }
        }
        let mut waited = Duration::ZERO;
        while waited < WATCH_POLL_INTERVAL && BACKGROUND_WATCH.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(250));
            waited += Duration::from_millis(250);
        }
    }
}

fn java_vm(env: *mut JNIEnv) -> *mut JavaVM {
    if env.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `env` is the valid JNIEnv passed to an exported JNI entry point; `**env` is the
    // ART function table, and `GetJavaVM` writes into the local out-pointer.
    unsafe {
        let Some(get_vm) = (**env).GetJavaVM else {
            return ptr::null_mut();
        };
        let mut vm: *mut JavaVM = ptr::null_mut();
        if get_vm(env, &mut vm) == JNI_OK && !vm.is_null() {
            vm
        } else {
            ptr::null_mut()
        }
    }
}

unsafe fn init_runtime(env: *mut JNIEnv, activity: jobject) -> bool {
    let vm = java_vm(env);
    if vm.is_null() || activity.is_null() {
        return false;
    }
    // SAFETY: both handles come from the live ART activity/JNIEnv; rune-notify clones the
    // application context and activity into process-lifetime global references.
    unsafe { notify_android::init(vm.cast::<c_void>(), activity.cast::<c_void>()) }
}

/// `TaskNotifications.nativeInit(activity, iconRes)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_sdworkflow_app_TaskNotifications_nativeInit(
    env: *mut JNIEnv,
    _this: jobject,
    activity: jobject,
    icon_res: jint,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !unsafe { init_runtime(env, activity) } {
            return;
        }
        if icon_res > 0 {
            notify_android::set_small_icon(icon_res);
        }
        register_identity();
    }));
}

unsafe fn read_jstring(env: *mut JNIEnv, value: jstring) -> Option<String> {
    if env.is_null() || value.is_null() {
        return None;
    }
    // SAFETY: `env` is a valid JNIEnv from an exported JNI entry point and `value` is a jstring.
    unsafe {
        let table = &**env;
        let get_len = table.GetStringLength?;
        let get_chars = table.GetStringChars?;
        let release = table.ReleaseStringChars?;
        let len = get_len(env, value);
        if len <= 0 {
            return Some(String::new());
        }
        let chars = get_chars(env, value, ptr::null_mut());
        if chars.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(chars, len as usize);
        let out = String::from_utf16_lossy(slice);
        release(env, value, chars);
        Some(out)
    }
}

/// `TaskNotifications.nativeSetAppDirs(filesDir, cacheDir)`：后台服务被系统单独拉起时
/// 让 rune 的 Android 目录与 MainActivity 写入的 `rune-runtime.json` 保持一致。
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_sdworkflow_app_TaskNotifications_nativeSetAppDirs(
    env: *mut JNIEnv,
    _this: jobject,
    files_dir: jstring,
    cache_dir: jstring,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let files = unsafe { read_jstring(env, files_dir) };
        let cache = unsafe { read_jstring(env, cache_dir) };
        match (files, cache) {
            (Some(files), Some(cache)) => {
                let _ = rune::android::set_app_dirs(files, cache);
            }
            (Some(files), None) => {
                let _ = rune::android::set_files_dir(files);
            }
            (None, Some(cache)) => {
                let _ = rune::android::set_cache_dir(cache);
            }
            (None, None) => {}
        }
    }));
}

/// `TaskNotifications.nativeHandleIntent(activity, intent, recreated): Boolean`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_sdworkflow_app_TaskNotifications_nativeHandleIntent(
    env: *mut JNIEnv,
    _this: jobject,
    activity: jobject,
    intent: jobject,
    recreated: jboolean,
) -> jboolean {
    let handled = catch_unwind(AssertUnwindSafe(|| {
        if intent.is_null() || !unsafe { init_runtime(env, activity) } {
            return false;
        }
        // SAFETY: `intent` is the live Intent passed from MainActivity.onCreate/onNewIntent.
        unsafe { notify_android::handle_intent(intent.cast::<c_void>(), recreated != 0) }
    }))
    .unwrap_or(false);
    if handled { JNI_TRUE } else { JNI_FALSE }
}

/// `TaskNotifications.nativeSetBackgroundWatch(enabled)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_sdworkflow_app_TaskNotifications_nativeSetBackgroundWatch(
    _env: *mut JNIEnv,
    _this: jobject,
    enabled: jboolean,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        set_background_watch(enabled != 0);
    }));
}
