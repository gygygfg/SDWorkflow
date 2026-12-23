//! Windows 平台集成：控制台挂载、后台服务单实例与控制窗口。
//!
//! Windows 桌面窗口由 `sdw-desktop` 的 Rune 原生端负责；`sdwd` 只运行后台服务或 CLI，
//! 不再内置桌面 WebView。

/// 从 cmd/PowerShell 跑 CLI 时挂到父进程的控制台。
///
/// release 按 GUI 子系统链接，进程启动时没有控制台；不挂上去的话
/// `sdwd models list` 之类的输出会直接丢掉。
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

#[cfg(windows)]
pub fn reveal_file(path: &std::path::Path) -> Result<(), String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

    let path = normalize_shell_path(
        std::path::absolute(path).map_err(|error| format!("解析文件路径失败：{error}"))?,
    );
    let raw = path.to_string_lossy();
    let cleaned: OsString = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}").into()
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.into()
    } else {
        path.as_os_str().to_os_string()
    };
    let wide: Vec<u16> = cleaned.encode_wide().chain(std::iter::once(0)).collect();
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|error| format!("初始化 Shell COM 失败：{error}"))?;
        let item = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
        if item.is_null() {
            CoUninitialize();
            return Err(format!(
                "创建文件 Shell 项失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let result = SHOpenFolderAndSelectItems(item, None, 0)
            .map_err(|error| format!("在资源管理器中定位文件失败：{error}"));
        ILFree(Some(item));
        CoUninitialize();
        result
    })
    .join()
    .map_err(|_| "Shell 定位线程异常退出".to_string())?
}

#[cfg(windows)]
pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let path = normalize_shell_path(
        std::path::absolute(path).map_err(|error| format!("解析目录路径失败：{error}"))?,
    );
    if !path.is_dir() {
        return Err(format!("目录不存在：{}", path.display()));
    }
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(format!(
            "打开文件资源管理器失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn normalize_shell_path(path: std::path::PathBuf) -> std::path::PathBuf {
    std::path::PathBuf::from(path.to_string_lossy().replace('/', "\\"))
}

#[cfg(not(windows))]
pub fn reveal_file(_path: &std::path::Path) -> Result<(), String> {
    Err("当前平台不支持 Shell 文件定位".into())
}

#[cfg(not(windows))]
pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(not(target_os = "macos"))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(path);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动文件管理器失败：{error}"))
}

/// 后台服务（`sdwd --service`）单实例：已经有服务在跑时新进程直接退出。
#[cfg(windows)]
pub fn claim_service_instance() -> bool {
    single_instance::claim()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_shell_path_normalizes_forward_slashes() {
        assert_eq!(
            normalize_shell_path(std::path::PathBuf::from("C:/Users/A B/exports")),
            std::path::PathBuf::from(r"C:\Users\A B\exports")
        );
    }
}

#[cfg(windows)]
mod single_instance {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut c_void, owner: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    // 句柄故意留到进程结束：进程活着就一直占着这个名字，退出时系统自动释放。
    static MUTEX: OnceLock<usize> = OnceLock::new();

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn claim() -> bool {
        let name = wide("Local\\SDWorkflowService");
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
