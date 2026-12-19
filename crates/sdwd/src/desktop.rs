//! Windows 桌面壳：把本地 HTTP 服务装进 WebView2。
//!
//! 其它平台返回错误，由 `main` 回退到系统浏览器。壳层只负责开窗口，
//! 不改变服务端行为，也不读取/注入演练开关。

/// 从 cmd/PowerShell 跑 CLI 时挂到父进程的控制台。
///
/// release 按 GUI 子系统链接，进程启动时没有控制台；不挂上去的话
/// `SDWorkflow.exe models list` 之类的输出会直接丢掉。
pub fn attach_parent_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// 只有本次进程独占控制台时才隐藏（双击/安装器启动）；
/// 从终端里跑（控制台被 shell 共享）时不隐藏，免得把用户终端一起藏掉。
pub fn hide_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{GetConsoleProcessList, GetConsoleWindow};
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            return;
        }
        let mut pids = [0u32; 4];
        let count = GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32);
        if count == 1 {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Windows 11 窗口外观：深色标题栏 + Mica 背景 + 圆角。
///
/// 这些是 DWM 的合成属性（Win11 原生应用用的同一套接口），Win10 上
/// 不支持的属性会返回错误，忽略即可；缺 Mica 时退回深色标题栏。
#[cfg(windows)]
fn apply_win11_frame(window: &tao::window::Window) {
    use std::ffi::c_void;
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;

    let hwnd = window.hwnd() as *mut c_void;
    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE：非客户区（标题栏/边框）用深色。
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, 20, &dark as *const _ as *const c_void, 4);

        // DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, 33, &round as *const _ as *const c_void, 4);

        // DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_MAINWINDOW（Mica）。Win11 22H2+。
        let mica: i32 = 2;
        let hr = DwmSetWindowAttribute(hwnd, 38, &mica as *const _ as *const c_void, 4);
        if hr != 0 {
            // Win11 21H2 还没公开 38，用旧的 Mica 开关兜底。
            let legacy: i32 = 1;
            let _ = DwmSetWindowAttribute(hwnd, 1029, &legacy as *const _ as *const c_void, 4);
        }

        // 标题栏文字/按钮跟随深色：不设 CAPTION_COLOR，让 Mica 透出来。
    }
}

/// 原生层（WinRT/托盘）推给窗口事件循环的事件。
#[cfg(windows)]
#[derive(Clone, Debug)]
pub enum DesktopEvent {
    Native(crate::winrt::NativeEvent),
}

/// 窗口左上角/任务栏图标：用和 exe 同一张 app 图标的 PNG 版本。
/// 只设置 exe 资源不够——tao 的窗口类默认没有图标，标题栏会显示空白。
#[cfg(windows)]
fn window_icon() -> Option<tao::window::Icon> {
    let image = image::load_from_memory(include_bytes!("../assets/app.png")).ok()?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    tao::window::Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

#[cfg(windows)]
pub fn open_window(url: &str) -> anyhow::Result<()> {
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
    use tao::window::WindowBuilder;
    use wry::WebViewBuilder;
    use wry::WebViewBuilderExtWindows;

    let event_loop = EventLoopBuilder::<DesktopEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        // 关掉 tao 的窗口级 OLE 投放：它会在顶层 HWND 注册 IDropTarget，
        // 外部文件拖进来时页面只收到 dragenter/over，松手拿不到 drop。
        // 文件拖放统一交给 WebView2 的页面事件（素材栏 / 剪辑主区）。
        .with_drag_and_drop(false)
        .with_title("SDWorkflow")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .with_window_icon(window_icon())
        .with_visible(false)
        .build(&event_loop)?;
    // 先套 Win11 外观再显示，避免启动时闪一下白色标题栏。
    apply_win11_frame(&window);

    // 强调色/深浅色在建 WebView 之前读一次，初始化脚本里先给页面一个正确的初始值，
    // 避免窗口显示后再闪一下默认蓝。
    let (accent, dark) = crate::winrt::accent_theme();
    // 关闭行为由界面通过 IPC 同步：0 = 收进托盘，1 = 退出进程。默认收托盘。
    let close_behavior = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
    let behavior_for_ipc = close_behavior.clone();
    let mut builder = WebViewBuilder::new()
        .with_url(url)
        .with_background_color((18, 20, 26, 255))
        .with_hotkeys_zoom(false)
        .with_initialization_script(init_script(&accent, dark))
        .with_ipc_handler(move |request| {
            if let Some(raw) = request.body().strip_prefix(IPC_CLOSE_BEHAVIOR) {
                if let Some(value) = parse_close_behavior(raw) {
                    behavior_for_ipc.store(value, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });

    // 仅验收用：设置 SDW_WEBVIEW_DEBUG_PORT 会给 WebView2 打开 CDP 调试端口，
    // 真机验收脚本据此读取 /json 目标、确认 UI 窗口真的加载了页面。
    // 未设置时行为完全不变（生产包不会带这个变量）。
    if let Some(port) = debug_port() {
        builder = builder.with_additional_browser_args(format!(
            "--remote-debugging-port={port} --remote-allow-origins=*"
        ));
        eprintln!("WebView2 CDP 调试端口: {port}");
    }

    let webview = builder.build(&window)?;
    // 系统通知/任务栏进度要在窗口建好后初始化（需要 hwnd 和事件循环代理）。
    crate::winrt::init(window.hwnd() as isize, proxy);
    tray::install();
    window.set_visible(true);
    let mut told_tray = false;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let quit = tray::quit_requested()
                    || close_behavior.load(std::sync::atomic::Ordering::SeqCst) == 1;
                if quit {
                    tray::uninstall();
                    window.set_visible(false);
                    // 后台服务是独立进程；真正退出时一起停掉。
                    stop_background_service();
                    *control_flow = ControlFlow::Exit;
                } else {
                    // 默认：关窗只收进托盘，服务/任务/下载继续。
                    window.set_visible(false);
                    if !told_tray {
                        told_tray = true;
                        crate::winrt::notify(
                            "SDWorkflow 还在后台运行",
                            "窗口已收进系统托盘；任务和本地服务不受影响。点托盘图标或再次打开应用即可回到前台。",
                            "tray",
                        );
                    }
                }
            }
            // 点了系统通知：窗口已经由通知回调拉到前台，这里顺手让页面跳到任务页。
            Event::UserEvent(DesktopEvent::Native(crate::winrt::NativeEvent::ToastClicked(tag))) => {
                let tag = serde_json::to_string(&tag).unwrap_or_else(|_| "\"\"".into());
                let _ = webview.evaluate_script(&format!(
                    "window.dispatchEvent(new CustomEvent('sdw:toast-click', {{ detail: {{ tag: {tag} }} }}));"
                ));
            }
            // 系统换了强调色/深浅色：更新页面 CSS 变量，界面即时跟随。
            Event::UserEvent(DesktopEvent::Native(crate::winrt::NativeEvent::Theme {
                accent,
                dark,
            })) => {
                let _ = webview.evaluate_script(&format!(
                    "window.__sdwNativeTheme && window.__sdwNativeTheme({{accent:{},dark:{dark}}});",
                    json_str(&accent)
                ));
            }
            _ => {}
        }
    });
}

/// 页面 → 原生壳的关闭行为 IPC 前缀；值只接受 tray / exit。
#[cfg(any(windows, test))]
const IPC_CLOSE_BEHAVIOR: &str = "sdw:close-behavior:";

#[cfg(any(windows, test))]
fn parse_close_behavior(raw: &str) -> Option<u8> {
    match raw.trim() {
        "tray" => Some(0),
        "exit" => Some(1),
        _ => None,
    }
}

/// 注入到每个页面的原生桥。
///
/// 现在的 UI 只用到强调色/深浅色（CSS 变量 `--accent`），但保留 v1 的
/// `window.sdwNative` 形状，后续接「打开目录」等能力时不用再改注入方式。
#[cfg(any(windows, test))]
fn init_script(accent: &str, dark: bool) -> String {
    format!(
        r#"(() => {{
  window.sdwNative = {{
    version: 1,
    platform: 'windows',
    accent: {accent},
    dark: {dark},
    setCloseBehavior: (mode) => {{
      try {{
        if (window.ipc) window.ipc.postMessage('{ipc}' + mode);
      }} catch (e) {{}}
    }},
  }};
  const paint = (a) => {{
    const el = document.documentElement;
    if (!el) return false;
    el.style.setProperty('--accent', a);
    return true;
  }};
  window.__sdwNativeTheme = (p) => {{
    const n = window.sdwNative;
    if (n) {{ n.accent = p.accent; n.dark = !!p.dark; }}
    if (p.accent) paint(p.accent);
    window.dispatchEvent(new CustomEvent('sdw:theme', {{ detail: p }}));
  }};
  // 初始化脚本在文档创建时执行，这时 documentElement 可能还不存在；
  // 没写上就等 DOM 就绪再写一次，避免界面一直用内置蓝。
  if (!paint({accent})) {{
    const retry = () => paint({accent});
    document.addEventListener('DOMContentLoaded', retry, {{ once: true }});
    setTimeout(retry, 0);
  }}
}})();"#,
        accent = json_str(accent),
        dark = dark,
        ipc = IPC_CLOSE_BEHAVIOR,
    )
}

#[cfg(any(windows, test))]
fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

#[cfg(not(windows))]
pub fn open_window(_url: &str) -> anyhow::Result<()> {
    anyhow::bail!("桌面壳只在 Windows 上可用")
}

/// 单实例：第一个 `--desktop` 占住命名互斥量；后续启动只把已有窗口拉到前台并退出。
/// 非 Windows 直接返回 true（没有桌面壳，也就没有单实例需求）。
#[cfg(windows)]
pub fn claim_single_instance() -> bool {
    single_instance::claim()
}

#[cfg(not(windows))]
pub fn claim_single_instance() -> bool {
    true
}

/// 后台服务（`sdwd --service`）单实例：已经有服务在跑时新进程直接退出。
#[cfg(windows)]
pub fn claim_service_instance() -> bool {
    single_instance::claim_service()
}

#[cfg(not(windows))]
pub fn claim_service_instance() -> bool {
    true
}

/// 服务进程的隐藏控制窗口：前台退出时用 WM_CLOSE 让后台服务干净结束。
#[cfg(windows)]
pub fn install_service_control() {
    service_control::install();
}

#[cfg(not(windows))]
pub fn install_service_control() {}

#[cfg(windows)]
pub fn stop_background_service() {
    service_control::stop();
}

#[cfg(not(windows))]
pub fn stop_background_service() {}

/// 后台服务是否已经存在（用于区分「正在启动」和「端口被别的程序占用」）。
#[cfg(windows)]
pub fn background_service_running() -> bool {
    service_control::running() || single_instance::service_exists()
}

#[cfg(not(windows))]
pub fn background_service_running() -> bool {
    false
}

#[cfg(windows)]
mod single_instance {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const SW_RESTORE: i32 = 9;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
        fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn BringWindowToTop(hwnd: *mut c_void) -> i32;
        fn IsIconic(hwnd: *mut c_void) -> i32;
    }

    // 句柄故意留到进程结束：进程活着就一直占着这个名字，退出时系统自动释放。
    static MUTEX: OnceLock<usize> = OnceLock::new();

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn claim_named(name: &str) -> bool {
        let name = wide(name);
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            // 拿不到互斥量时不要阻止启动：宁可多开，也别打不开。
            return true;
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return false;
        }
        let _ = MUTEX.set(handle as usize);
        true
    }

    /// 桌面窗口单实例：第二个进程只把已有窗口拉到前台。
    pub fn claim() -> bool {
        if claim_named("Local\\SDWorkflowDesktop") {
            true
        } else {
            focus_existing();
            false
        }
    }

    /// 后台服务单实例：已经有一个 sdwd --service 在跑时，新进程直接退出。
    pub fn claim_service() -> bool {
        claim_named("Local\\SDWorkflowService")
    }

    /// 只探测服务互斥量是否存在，不占住它。
    pub fn service_exists() -> bool {
        let name = wide("Local\\SDWorkflowService");
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            return false;
        }
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        unsafe { CloseHandle(handle) };
        exists
    }

    fn focus_existing() {
        let title = wide("SDWorkflow");
        let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if hwnd.is_null() {
            return;
        }
        unsafe {
            // 关窗后窗口是 hidden（不是 minimized）：先 SW_SHOW 再 SW_RESTORE，
            // 两下都做才能覆盖「托盘隐藏 / 最小化 / 普通显示」三种状态。
            const SW_SHOW: i32 = 5;
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
    }
}

/// 后台服务的隐藏控制窗口。服务本身没有界面，前台退出时通过它的 WM_CLOSE
/// 让服务进程结束，避免留下一个用户看不见也关不掉的 sdwd。
#[cfg(windows)]
mod service_control {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type Hwnd = *mut c_void;

    const WM_CLOSE: u32 = 0x0010;
    const WM_DESTROY: u32 = 0x0002;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        point: Point,
        private: u32,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn install() {
        let _ = std::thread::Builder::new()
            .name("sdw-service-control".into())
            .spawn(|| unsafe {
                let instance = GetModuleHandleW(ptr::null());
                let class = wide("SDWorkflowServiceCtl");
                let wc = WndClassW {
                    style: 0,
                    lpfn_wnd_proc: Some(wndproc),
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: instance,
                    h_icon: ptr::null_mut(),
                    h_cursor: ptr::null_mut(),
                    hbr_background: ptr::null_mut(),
                    lpsz_menu_name: ptr::null(),
                    lpsz_class_name: class.as_ptr(),
                };
                let _ = RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null_mut(),
                );
                if hwnd.is_null() {
                    return;
                }
                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            });
    }

    pub fn stop() {
        let class = wide("SDWorkflowServiceCtl");
        let hwnd = unsafe { FindWindowW(ptr::null(), class.as_ptr()) };
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    pub fn running() -> bool {
        let class = wide("SDWorkflowServiceCtl");
        !unsafe { FindWindowW(ptr::null(), class.as_ptr()) }.is_null()
    }

    unsafe extern "system" fn wndproc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        match msg {
            WM_CLOSE => {
                crate::logging::log(
                    crate::logging::Level::Info,
                    "service",
                    serde_json::json!({ "event": "stop_by_frontend" }),
                );
                let _ = DestroyWindow(hwnd);
                std::process::exit(0);
            }
            WM_DESTROY => 0,
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// 系统托盘：Win32 隐藏窗口 + Shell_NotifyIcon，菜单“显示 / 退出”。
/// 用固定窗口类名和内嵌命令 ID，验收脚本可以直接 PostMessage 测菜单动作。
#[cfg(windows)]
mod tray {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    type Hwnd = *mut c_void;

    const WM_COMMAND: u32 = 0x0111;
    const WM_CLOSE: u32 = 0x0010;
    const WM_DESTROY: u32 = 0x0002;
    const WM_NULL: u32 = 0x0000;
    const WM_TRAY: u32 = 0x8001;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;

    const NIM_ADD: u32 = 0x0000;
    const NIM_DELETE: u32 = 0x0002;
    const NIF_MESSAGE: u32 = 0x0001;
    const NIF_ICON: u32 = 0x0002;
    const NIF_TIP: u32 = 0x0004;

    pub const ID_SHOW: usize = 1001;
    pub const ID_EXIT: usize = 1002;
    const IDI_APPLICATION: usize = 32512;

    const SW_RESTORE: i32 = 9;
    const MF_STRING: u32 = 0x0000;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;

    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_ADDED: AtomicBool = AtomicBool::new(false);
    /// 托盘「退出」必须绕过界面的关闭行为设置（tray/exit）强制退出。
    static FORCE_QUIT: AtomicBool = AtomicBool::new(false);

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    // 只作为 Shell_NotifyIconW 的 FFI 布局，字段不直接读取。
    #[allow(dead_code)]
    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        uid: u32,
        flags: u32,
        callback_message: u32,
        h_icon: *mut c_void,
        tip: [u16; 128],
        state: u32,
        state_mask: u32,
        info: [u16; 256],
        version: u32,
        info_title: [u16; 64],
        info_flags: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn UnregisterClassW(class: *const u16, instance: *mut c_void) -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn BringWindowToTop(hwnd: Hwnd) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn CreatePopupMenu() -> *mut c_void;
        fn AppendMenuW(menu: *mut c_void, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: *mut c_void,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: *mut c_void) -> i32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn LoadIconW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
    }

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn main_hwnd() -> Hwnd {
        MAIN_HWND.load(Ordering::SeqCst) as Hwnd
    }

    /// 托盘/窗口用 exe 里嵌入的 app.ico（资源 ID 1，见 build.rs）；
    /// 资源缺失时退回系统默认图标，不会影响托盘功能。
    fn app_icon() -> *mut c_void {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let icon = LoadIconW(instance, 1 as *const u16);
            if icon.is_null() {
                LoadIconW(ptr::null_mut(), IDI_APPLICATION as *const u16)
            } else {
                icon
            }
        }
    }

    pub fn quit_requested() -> bool {
        FORCE_QUIT.load(Ordering::SeqCst)
    }

    pub fn install() {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = wide("SDWorkflowTray");
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(wndproc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: instance,
                h_icon: app_icon(),
                h_cursor: ptr::null_mut(),
                hbr_background: ptr::null_mut(),
                lpsz_menu_name: ptr::null(),
                lpsz_class_name: class.as_ptr(),
            };
            let _ = RegisterClassW(&wc);

            let title = wide("SDWorkflowTray");
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            );
            if hwnd.is_null() {
                eprintln!("tray: 创建托盘窗口失败");
                return;
            }
            TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);

            let main_title = wide("SDWorkflow");
            let main = FindWindowW(ptr::null(), main_title.as_ptr());
            if main.is_null() {
                eprintln!("tray: 找不到主窗口");
                return;
            }
            MAIN_HWND.store(main as isize, Ordering::SeqCst);

            let mut nid: NotifyIconDataW = std::mem::zeroed();
            nid.cb_size = size_of::<NotifyIconDataW>() as u32;
            nid.hwnd = hwnd;
            nid.uid = 1;
            nid.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.callback_message = WM_TRAY;
            nid.h_icon = app_icon();
            let tip = wide("SDWorkflow");
            let tip_len = tip.len().min(nid.tip.len());
            nid.tip[..tip_len].copy_from_slice(&tip[..tip_len]);

            if Shell_NotifyIconW(NIM_ADD, &mut nid) != 0 {
                TRAY_ADDED.store(true, Ordering::SeqCst);
                eprintln!("tray: 图标已添加");
            } else {
                eprintln!("tray: Shell_NotifyIcon 添加失败");
            }
        }
    }

    pub fn uninstall() {
        unsafe {
            remove_icon();
            let hwnd = TRAY_HWND.swap(0, Ordering::SeqCst) as Hwnd;
            if !hwnd.is_null() {
                DestroyWindow(hwnd);
                let class = wide("SDWorkflowTray");
                let _ = UnregisterClassW(class.as_ptr(), GetModuleHandleW(ptr::null()));
            }
            MAIN_HWND.store(0, Ordering::SeqCst);
        }
    }

    unsafe fn remove_icon() {
        if !TRAY_ADDED.swap(false, Ordering::SeqCst) {
            return;
        }
        let hwnd = TRAY_HWND.load(Ordering::SeqCst) as Hwnd;
        if hwnd.is_null() {
            return;
        }
        let mut nid: NotifyIconDataW = std::mem::zeroed();
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = hwnd;
        nid.uid = 1;
        let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }

    unsafe fn show_menu(hwnd: Hwnd) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let show_label = wide("显示 SDWorkflow");
        let exit_label = wide("退出");
        AppendMenuW(menu, MF_STRING, ID_SHOW, show_label.as_ptr());
        AppendMenuW(menu, MF_STRING, ID_EXIT, exit_label.as_ptr());

        let mut point = Point { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);

        if command == ID_SHOW as i32 {
            show_main();
        } else if command == ID_EXIT as i32 {
            exit_main();
        }
    }

    unsafe fn show_main() {
        let main = main_hwnd();
        if !main.is_null() {
            const SW_SHOW: i32 = 5;
            ShowWindow(main, SW_SHOW);
            ShowWindow(main, SW_RESTORE);
            if IsIconic(main) != 0 {
                ShowWindow(main, SW_RESTORE);
            }
            BringWindowToTop(main);
            SetForegroundWindow(main);
        }
    }

    unsafe fn exit_main() {
        let main = main_hwnd();
        if !main.is_null() {
            // 标记强制退出，CloseRequested 不再按 tray/exit 设置拦下。
            FORCE_QUIT.store(true, Ordering::SeqCst);
            PostMessageW(main, WM_CLOSE, 0, 0);
        }
    }

    unsafe extern "system" fn wndproc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
        match msg {
            WM_TRAY => {
                let event = (lparam as u32) & 0xFFFF;
                if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                    show_menu(hwnd);
                }
                0
            }
            WM_COMMAND => match wparam & 0xFFFF {
                ID_SHOW => {
                    show_main();
                    0
                }
                ID_EXIT => {
                    exit_main();
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            },
            WM_DESTROY => {
                remove_icon();
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// 读取 `SDW_WEBVIEW_DEBUG_PORT`，只接受纯数字端口，避免把任意参数塞给浏览器。
#[cfg(windows)]
fn debug_port() -> Option<u16> {
    let raw = std::env::var("SDW_WEBVIEW_DEBUG_PORT").ok();
    parse_debug_port(raw.as_deref())
}

/// 只接受 1..=65535 的纯数字；空串、0、非数字一律忽略。
#[cfg(any(windows, test))]
fn parse_debug_port(raw: Option<&str>) -> Option<u16> {
    raw?.trim().parse::<u16>().ok().filter(|port| *port != 0)
}

#[cfg(test)]
mod tests {
    use super::{init_script, parse_close_behavior, parse_debug_port};

    #[test]
    fn init_script_applies_accent_after_dom_ready() {
        let js = init_script("#0078d7", true);
        assert!(js.contains("\"#0078d7\""));
        assert!(js.contains("dark: true"));
        // 初始化脚本执行时 documentElement 可能还不存在，必须留 DOMContentLoaded 兜底。
        assert!(js.contains("DOMContentLoaded"));
        assert!(js.contains("__sdwNativeTheme"));
    }

    #[test]
    fn init_script_exposes_close_behavior_bridge() {
        let js = init_script("#0078d7", false);
        assert!(js.contains("setCloseBehavior"));
        assert!(js.contains("sdw:close-behavior:"));
    }

    #[test]
    fn close_behavior_only_accepts_tray_or_exit() {
        assert_eq!(parse_close_behavior("tray"), Some(0));
        assert_eq!(parse_close_behavior(" exit "), Some(1));
        assert_eq!(parse_close_behavior("close"), None);
        assert_eq!(parse_close_behavior(""), None);
    }

    #[test]
    fn debug_port_accepts_plain_numbers() {
        assert_eq!(parse_debug_port(Some("9333")), Some(9333));
        assert_eq!(parse_debug_port(Some(" 9333 ")), Some(9333));
        assert_eq!(parse_debug_port(Some("65535")), Some(65535));
    }

    #[test]
    fn debug_port_ignores_junk_and_zero() {
        assert_eq!(parse_debug_port(None), None);
        assert_eq!(parse_debug_port(Some("")), None);
        assert_eq!(parse_debug_port(Some("0")), None);
        assert_eq!(parse_debug_port(Some("70000")), None);
        assert_eq!(parse_debug_port(Some("--proxy-server=x")), None);
    }
}

/// 启动失败时给用户一个可见的错误框；非 Windows 只打印到 stderr。
pub fn show_error(message: &str) {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        const MB_ICONERROR: u32 = 0x0000_0010;
        const MB_SETFOREGROUND: u32 = 0x0001_0000;

        extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }

        let text: Vec<u16> = OsStr::new(message)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let caption: Vec<u16> = OsStr::new("SDWorkflow")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("{message}");
    }
}

/// WebView2 失败时的兜底：用系统默认浏览器打开。
pub fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}
