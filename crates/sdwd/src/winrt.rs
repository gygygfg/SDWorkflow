//! Windows 原生集成（WinRT + Win32）：
//!
//! - **系统通知**：作业完成/失败时发真正的 Windows 通知（通知中心可回看）；
//! - **任务栏进度**：后台任务运行时在任务栏图标上显示进度，结束后自动清除；
//! - **任务栏闪烁**：作业结束时提醒用户（不抢焦点）；
//! - **打开文件夹**：导出目录/日志目录直接在资源管理器里打开。
//!
//! 未打包（没有 MSIX）的 Win32 程序要发 Toast，必须在开始菜单里有一个带
//! AppUserModelID 的快捷方式；`ensure_shortcut()` 在首次运行时自己写一个，
//! 安装器建的快捷方式也会被补上 AUMID（目标/参数保持不变）。
//!
//! 所有 WinRT 调用都放在一个常驻的 MTA 工作线程里：WebView2 主线程是 STA，
//! 在那里直接建通知器偶发 `RPC_E_WRONG_THREAD`。

#[cfg(windows)]
use std::sync::atomic::{AtomicIsize, Ordering};
#[cfg(windows)]
use std::sync::{mpsc, OnceLock};

/// 系统通知/任务栏共用的 AppUserModelID（开始菜单快捷方式里写的是同一个）。
#[cfg(any(windows, test))]
pub const APP_ID: &str = "SDWorkflow.Desktop";

/// 原生层推给窗口事件循环的事件。
#[cfg(windows)]
#[derive(Clone, Debug)]
pub enum NativeEvent {
    /// 用户点了系统通知（tag 是发送时带的作业 id）。
    ToastClicked(String),
    /// 系统强调色或深浅色变了。
    Theme { accent: String, dark: bool },
}

#[cfg(windows)]
static HWND: AtomicIsize = AtomicIsize::new(0);

#[cfg(windows)]
static TX: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();

#[cfg(windows)]
enum Cmd {
    Notify {
        title: String,
        body: String,
        tag: String,
    },
    Progress {
        done: u64,
        total: u64,
        state: String,
    },
    Open(String),
    Flash,
}

/// 初始化原生能力。`hwnd` 用于任务栏进度和通知点击后回前台。
#[cfg(windows)]
pub fn init(hwnd: isize, proxy: tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>) {
    HWND.store(hwnd, Ordering::Relaxed);
    claim_app_id();
    start_worker(Some(proxy.clone()));
    std::thread::Builder::new()
        .name("sdw-theme".into())
        .spawn(move || theme_loop(proxy))
        .ok();
}

#[cfg(windows)]
fn start_worker(proxy: Option<tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>>) {
    let (tx, rx) = mpsc::channel::<Cmd>();
    if TX.set(tx).is_ok() {
        std::thread::Builder::new()
            .name("sdw-winrt".into())
            .spawn(move || worker(rx, proxy))
            .ok();
    }
}

/// 声明 AUMID：任务栏分组、通知标题、快捷方式都用同一个 id。
/// 要在建窗口之前调用，否则任务栏按钮已经按 exe 路径分好组了。
#[cfg(windows)]
pub fn claim_app_id() {
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(
            APP_ID
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<u16>>()
                .as_ptr(),
        );
    }
}

/// 发一条系统通知。`tag` 建议用作业 id，点击时原样回传。
#[cfg(windows)]
pub fn notify(title: &str, body: &str, tag: &str) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Notify {
            title: clip(title, 80),
            body: clip(body, 200),
            tag: clip(tag, 64),
        });
    }
}

/// 任务栏进度。`state`：`none` 清除、`indeterminate` 转圈、`normal` 用 done/total、
/// `error` 红条、`paused` 黄条。
#[cfg(windows)]
pub fn progress(done: u64, total: u64, state: &str) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Progress {
            done,
            total,
            state: state.to_ascii_lowercase(),
        });
    }
}

/// 当前系统强调色（`#rrggbb`）和是否深色主题。
#[cfg(windows)]
pub fn accent_theme() -> (String, bool) {
    imp::read_theme()
}

/// `0xAARRGGBB` → `#rrggbb`（注册表里 ColorizationColor 的低 24 位是强调色）。
#[cfg(any(windows, test))]
fn accent_hex(argb: u32) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (argb >> 16) & 0xff,
        (argb >> 8) & 0xff,
        argb & 0xff
    )
}

#[cfg(windows)]
fn theme_loop(proxy: tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>) {
    imp::theme_loop(proxy)
}

/// 在资源管理器里打开一个已存在的文件/文件夹。
#[cfg(windows)]
pub fn open_path(path: &str) -> bool {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return false;
    }
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Open(path.to_string()));
        return true;
    }
    false
}

/// 任务栏图标闪烁（提醒用户任务已结束，但不抢焦点）。
#[cfg(windows)]
pub fn flash() {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Cmd::Flash);
    }
}

#[cfg(any(windows, test))]
fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect::<String>() + "…"
}

#[cfg(any(windows, test))]
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // 控制字符在 XML 1.0 里非法，直接丢掉
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::Win32::Foundation::{PROPERTYKEY, WIN32_ERROR};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoTaskMemFree, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        FOLDERID_Programs, IShellLinkW, ITaskbarList3, SHGetKnownFolderPath, ShellExecuteW,
        TaskbarList, KF_FLAG_DEFAULT, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL,
        TBPF_PAUSED,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, IsIconic, SetForegroundWindow, ShowWindow, FLASHWINFO, FLASHW_ALL,
        FLASHW_TIMERNOFG, SW_RESTORE, SW_SHOWNORMAL,
    };
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};

    /// 自己声明，免得为了一个常量打开 EnhancedStorage 整个 feature。
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };

    fn dbg(msg: &str) {
        if std::env::var_os("SDW_WINRT_DEBUG").is_some() {
            eprintln!("[winrt] {msg}");
        }
    }

    pub fn worker(
        rx: mpsc::Receiver<Cmd>,
        proxy: Option<tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>>,
    ) {
        dbg("worker start");
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if std::env::var_os("SDW_WINRT_NO_SHORTCUT").is_none() {
            if let Err(e) = ensure_shortcut() {
                // 没有快捷方式时 Toast 会被系统静默丢掉，日志里必须留痕
                crate::logging::log(
                    crate::logging::Level::Warn,
                    "winrt",
                    serde_json::json!({"error": e.to_string(), "app_id": APP_ID}),
                );
            }
        }
        let notifier =
            match ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID)) {
                Ok(n) => Some(n),
                Err(e) => {
                    crate::logging::log(
                        crate::logging::Level::Warn,
                        "winrt",
                        serde_json::json!({"error": e.to_string(), "app_id": APP_ID}),
                    );
                    None
                }
            };
        let taskbar = taskbar();
        // 通知对象要在 Show 之后继续持有，否则点通知时回调可能已经没了
        let mut live: Vec<ToastNotification> = Vec::new();
        while let Ok(cmd) = rx.recv() {
            match cmd {
                Cmd::Notify { title, body, tag } => {
                    let Some(n) = notifier.as_ref() else { continue };
                    match show_toast(n, &proxy, &title, &body, &tag) {
                        Ok(t) => {
                            live.push(t);
                            if live.len() > 8 {
                                live.remove(0);
                            }
                        }
                        Err(e) => crate::logging::log(
                            crate::logging::Level::Warn,
                            "winrt",
                            serde_json::json!({"error": e.to_string(), "tag": tag}),
                        ),
                    }
                }
                Cmd::Progress { done, total, state } => {
                    if let Some(tb) = taskbar.as_ref() {
                        set_progress(tb, &state, done, total);
                    }
                }
                Cmd::Open(path) => open(&path),
                Cmd::Flash => flash_window(HWND.load(Ordering::Relaxed)),
            }
        }
    }

    fn taskbar() -> Option<ITaskbarList3> {
        unsafe {
            let tb: ITaskbarList3 =
                CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
            tb.HrInit().ok()?;
            Some(tb)
        }
    }

    fn set_progress(tb: &ITaskbarList3, state: &str, done: u64, total: u64) {
        let hwnd = windows::Win32::Foundation::HWND(HWND.load(Ordering::Relaxed) as *mut _);
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            let flag = match state {
                "none" => TBPF_NOPROGRESS,
                "indeterminate" => TBPF_INDETERMINATE,
                "error" => TBPF_ERROR,
                "paused" => TBPF_PAUSED,
                _ => TBPF_NORMAL,
            };
            let _ = tb.SetProgressState(hwnd, flag);
            if flag == TBPF_NORMAL && total > 0 {
                let _ = tb.SetProgressValue(hwnd, done.min(total), total);
            }
        }
    }

    fn show_toast(
        notifier: &ToastNotifier,
        proxy: &Option<tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>>,
        title: &str,
        body: &str,
        tag: &str,
    ) -> windows::core::Result<ToastNotification> {
        let xml = format!(
            "<toast duration=\"short\"><visual><binding template=\"ToastGeneric\">\
             <text>{}</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>",
            xml_escape(title),
            xml_escape(body)
        );
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        if !tag.is_empty() {
            toast.SetTag(&HSTRING::from(tag))?;
        }
        let p = proxy.clone();
        let tag = tag.to_string();
        let hwnd = HWND.load(Ordering::Relaxed);
        toast.Activated(&TypedEventHandler::new(move |_sender, _args| {
            focus_window(hwnd);
            if let Some(p) = p.as_ref() {
                let _ = p.send_event(crate::desktop::DesktopEvent::Native(
                    NativeEvent::ToastClicked(tag.clone()),
                ));
            }
            Ok(())
        }))?;
        notifier.Show(&toast)?;
        Ok(toast)
    }

    fn focus_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }

    fn flash_window(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        unsafe {
            let info = FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd: windows::Win32::Foundation::HWND(hwnd as *mut _),
                dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&info);
        }
    }

    fn open(path: &str) {
        let Some(p) = Path::new(path).to_str().map(|s| s.to_string()) else {
            return;
        };
        unsafe {
            let r = ShellExecuteW(
                None,
                windows::core::w!("open"),
                &HSTRING::from(p),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            // ShellExecuteW 返回值 <= 32 表示失败
            if r.0 as isize <= 32 {
                crate::logging::log(
                    crate::logging::Level::Warn,
                    "winrt",
                    serde_json::json!({"path": path, "code": r.0 as isize}),
                );
            }
        }
    }

    /// 开始菜单里的 SDWorkflow.lnk，带 AppUserModelID（Toast 的前提）。
    /// 安装器已经建过快捷方式时这里会补上 AUMID，参数保持 `--desktop`。
    fn ensure_shortcut() -> anyhow::Result<()> {
        let exe = std::env::current_exe()?;
        let dir = programs_dir()?;
        let link_path = dir.join("SDWorkflow.lnk");
        unsafe {
            let link: IShellLinkW = CoCreateInstance(
                &windows::Win32::UI::Shell::ShellLink,
                None,
                CLSCTX_INPROC_SERVER,
            )?;
            let exe_w = HSTRING::from(exe.to_string_lossy().as_ref());
            shell_link_set_path(&link, &exe_w)?;
            link.SetArguments(&HSTRING::from("--desktop"))?;
            link.SetDescription(&HSTRING::from("SDWorkflow 视频工作流"))?;
            link.SetIconLocation(&exe_w, 0)?;
            let store: IPropertyStore = link.cast()?;
            // 用 CoTaskMem 自己分配 AUMID 字符串，不要借用 HSTRING 的缓冲区：
            // 属性存储对 VT_LPWSTR 的所有权语义在不同 Windows 版本上不一致，
            // 借用 HSTRING 时会在它析构时双重释放（真机上是 0xC0000374 堆损坏）。
            let wide: Vec<u16> = APP_ID.encode_utf16().chain(std::iter::once(0)).collect();
            let mem = CoTaskMemAlloc(wide.len() * 2) as *mut u16;
            anyhow::ensure!(!mem.is_null(), "CoTaskMemAlloc 分配 AUMID 失败");
            std::ptr::copy_nonoverlapping(wide.as_ptr(), mem, wide.len());
            let mut pv = PROPVARIANT::default();
            {
                let inner = &mut *pv.Anonymous.Anonymous;
                inner.vt = VT_LPWSTR;
                inner.Anonymous.pwszVal = PWSTR(mem);
            }
            store.SetValue(&PKEY_APP_USER_MODEL_ID, &pv)?;
            store.Commit()?;
            // mem 故意不释放：SetValue 可能接管指针，重复释放会破坏堆；一次运行 40 字节可忽略
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(link_path.to_string_lossy().as_ref()), true)?;
        }
        Ok(())
    }

    /// windows 0.61 的元数据把 `IShellLinkW::SetPath` 的 `dwFlags` 参数丢了，
    /// 直接调生成的方法会少传一个参数（x64 上等于把路径当 flags、把垃圾当指针）。
    /// 这里按 COM vtable 的真实 ABI 调：IUnknown(3) + 17 个方法之后是 SetPath（索引 20）。
    unsafe fn shell_link_set_path(link: &IShellLinkW, path: &HSTRING) -> windows::core::Result<()> {
        let raw = Interface::as_raw(link);
        let vtbl = *(raw as *mut *const usize);
        let slot = *vtbl.add(20);
        let set_path: extern "system" fn(
            *mut core::ffi::c_void,
            PCWSTR,
            u32,
        ) -> windows::core::HRESULT = std::mem::transmute(slot);
        set_path(raw, PCWSTR(path.as_ptr()), 0).ok()
    }

    fn programs_dir() -> anyhow::Result<PathBuf> {
        unsafe {
            let p: PWSTR = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
            let s = p.to_string()?;
            CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
            Ok(PathBuf::from(s))
        }
    }

    pub fn read_theme() -> (String, bool) {
        // 系统关掉“透明效果/强调色”时这个值可能是 0，回落到 Win11 默认蓝
        let accent = match reg_dword("Software\\Microsoft\\Windows\\DWM", "ColorizationColor") {
            Some(v) if v & 0x00ff_ffff != 0 => v,
            _ => 0xC4_00_78_D4,
        };
        let light = reg_dword(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            "AppsUseLightTheme",
        )
        .unwrap_or(0);
        (super::accent_hex(accent), light == 0)
    }

    pub fn theme_loop(proxy: tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>) {
        let mut last = read_theme();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            let now = read_theme();
            if now != last {
                last = now.clone();
                let _ =
                    proxy.send_event(crate::desktop::DesktopEvent::Native(NativeEvent::Theme {
                        accent: now.0,
                        dark: now.1,
                    }));
            }
        }
    }

    fn reg_dword(sub: &str, name: &str) -> Option<u32> {
        unsafe {
            let mut v: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let rc = RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(sub),
                &HSTRING::from(name),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut v as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            );
            (rc == WIN32_ERROR(0)).then_some(v)
        }
    }
}

#[cfg(windows)]
fn worker(
    rx: mpsc::Receiver<Cmd>,
    proxy: Option<tao::event_loop::EventLoopProxy<crate::desktop::DesktopEvent>>,
) {
    imp::worker(rx, proxy)
}

// `SetCurrentProcessExplicitAppUserModelID`（shell32）
#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(appid: *const u16) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_is_char_safe() {
        assert_eq!(clip("短视频工作流", 3), "短视频…");
        assert_eq!(clip("ok", 8), "ok");
    }

    #[test]
    fn xml_escape_blocks_markup() {
        assert_eq!(xml_escape("a<b&c>\"d\""), "a&lt;b&amp;c&gt;&quot;d&quot;");
        assert_eq!(xml_escape("很\u{1}好"), "很好");
    }

    #[test]
    fn accent_hex_keeps_low_24_bits() {
        assert_eq!(accent_hex(0xC4_00_78_D4), "#0078d4");
        assert_eq!(accent_hex(0xFF_AA_BB_CC), "#aabbcc");
        assert_eq!(accent_hex(0x00000000), "#000000");
    }

    #[test]
    fn app_id_is_stable() {
        // 开始菜单快捷方式、Toast、任务栏分组都用它，改了会让旧通知点不开
        assert_eq!(APP_ID, "SDWorkflow.Desktop");
    }
}
