//! Windows 原生集成（WinRT + Win32）：后台服务发送作业通知。
//!
//! 桌面窗口由 `sdw-desktop` 的 Rune 原生端负责，这里不依赖任何窗口库。
//! 未打包的 Win32 程序要发 Toast，必须在开始菜单里有带 AppUserModelID 的快捷方式；
//! 安装目录存在 `SDWorkflow.exe` 时，服务工作线程会确保该快捷方式带同一 AUMID。

#[cfg(windows)]
use std::sync::{mpsc, OnceLock};

/// 系统通知共用的 AppUserModelID（开始菜单快捷方式里写的是同一个）。
#[cfg(any(windows, test))]
pub const APP_ID: &str = "SDWorkflow.Desktop";

#[cfg(windows)]
static TX: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();

#[cfg(windows)]
enum Cmd {
    Notify {
        title: String,
        body: String,
        tag: String,
    },
}

/// 初始化通知工作线程（重复调用只生效一次）。
#[cfg(windows)]
pub fn init() {
    let (tx, rx) = mpsc::channel::<Cmd>();
    if TX.set(tx).is_ok() {
        std::thread::Builder::new()
            .name("sdw-winrt".into())
            .spawn(move || worker(rx))
            .ok();
    }
}

/// 发一条系统通知。`tag` 建议用作业 id。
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

/// 声明 AUMID：任务栏分组、通知标题、快捷方式都用同一个 id。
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
fn worker(rx: mpsc::Receiver<Cmd>) {
    imp::worker(rx)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoTaskMemFree, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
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

    pub fn worker(rx: mpsc::Receiver<Cmd>) {
        dbg("worker start");
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if std::env::var_os("SDW_WINRT_NO_SHORTCUT").is_none() {
            if let Some(desktop) = desktop_exe() {
                if let Err(e) = ensure_shortcut(&desktop) {
                    // 没有快捷方式时 Toast 会被系统静默丢掉，日志里必须留痕。
                    crate::logging::log(
                        crate::logging::Level::Warn,
                        "winrt",
                        serde_json::json!({"error": e.to_string(), "app_id": APP_ID}),
                    );
                }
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
        // 通知对象要在 Show 之后继续持有，否则点击通知时回调可能已经没了。
        let mut live: Vec<ToastNotification> = Vec::new();
        while let Ok(cmd) = rx.recv() {
            match cmd {
                Cmd::Notify { title, body, tag } => {
                    let Some(n) = notifier.as_ref() else { continue };
                    match show_toast(n, &title, &body, &tag) {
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
            }
        }
    }

    fn show_toast(
        notifier: &ToastNotifier,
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
        notifier.Show(&toast)?;
        Ok(toast)
    }

    /// 开始菜单里的 SDWorkflow.lnk，带 AppUserModelID（Toast 的前提）。
    /// 目标始终是原生桌面端 `SDWorkflow.exe`，不带参数。
    fn ensure_shortcut(desktop: &Path) -> anyhow::Result<()> {
        let dir = programs_dir()?;
        let link_path = dir.join("SDWorkflow.lnk");
        unsafe {
            let link: IShellLinkW = CoCreateInstance(
                &windows::Win32::UI::Shell::ShellLink,
                None,
                CLSCTX_INPROC_SERVER,
            )?;
            let exe_w = HSTRING::from(desktop.to_string_lossy().as_ref());
            shell_link_set_path(&link, &exe_w)?;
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
            // mem 故意不释放：SetValue 可能接管指针，重复释放会破坏堆；一次运行 40 字节可忽略。
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(link_path.to_string_lossy().as_ref()), true)?;
        }
        Ok(())
    }

    fn desktop_exe() -> Option<PathBuf> {
        let current = std::env::current_exe().ok()?;
        let desktop = current.with_file_name("SDWorkflow.exe");
        if desktop.is_file() {
            return Some(desktop);
        }
        Some(current)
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
    fn app_id_is_stable() {
        // 开始菜单快捷方式、Toast、任务栏分组都用它，改了会让旧通知点不开
        assert_eq!(APP_ID, "SDWorkflow.Desktop");
    }
}
