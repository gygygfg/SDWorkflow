//! 在 Windows 上把剪映首页里的新草稿卡片点开。
//!
//! 剪映没有稳定公开的“打开指定草稿”命令行参数，但首页卡片提供了
//! `FullDescription = HomePageDraftTitle:<草稿名>` 的无障碍属性。这里用
//! UIAutomation 找到卡片并触发它，避免“程序已打开但还停在首页”的假成功。

use std::time::Duration;

pub fn open_draft(draft_name: &str, timeout: Duration, direct_launch: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return imp::open_draft(draft_name, timeout, direct_launch);
    }
    #[cfg(not(windows))]
    {
        let _ = (draft_name, timeout, direct_launch);
        Err("当前平台不支持剪映草稿自动打开".into())
    }
}

#[cfg(windows)]
mod imp {
    use std::time::{Duration, Instant};

    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
        IUIAutomationInvokePattern, TreeScope_Descendants, UIA_FullDescriptionPropertyId,
        UIA_InvokePatternId,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT, MOUSE_EVENT_FLAGS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, IsWindowVisible, SetCursorPos, SetForegroundWindow, ShowWindow,
        SW_RESTORE,
    };

    pub fn open_draft(
        draft_name: &str,
        timeout: Duration,
        direct_launch: bool,
    ) -> Result<(), String> {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let result = open_draft_inner(draft_name, timeout, direct_launch);
        if initialized {
            unsafe { CoUninitialize() };
        }
        result
    }

    fn open_draft_inner(
        draft_name: &str,
        timeout: Duration,
        direct_launch: bool,
    ) -> Result<(), String> {
        let automation: IUIAutomation = unsafe {
            CoCreateInstance(
                &CUIAutomation,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
        }
        .map_err(|error| format!("无法初始化 Windows UI Automation：{error}"))?;
        let deadline = Instant::now() + timeout;
        let mut editor_seen_at = None;
        let mut click_attempts = 0u8;

        while Instant::now() < deadline {
            if let Some(home) = find_window_by_class("homepage") {
                if let Some(card) = find_draft_card(&automation, home, draft_name) {
                    foreground_window(home);
                    click_card(&automation, home, &card)?;
                    click_attempts = click_attempts.saturating_add(1);
                    let opened = Instant::now() + Duration::from_secs(5);
                    while Instant::now() < opened && Instant::now() < deadline {
                        if find_window_by_class("mainwindow").is_some() {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    if click_attempts >= 3 {
                        break;
                    }
                }
            } else if find_window_by_class("mainwindow").is_some() {
                if direct_launch {
                    return Ok(());
                }
                let seen = editor_seen_at.get_or_insert_with(Instant::now);
                if seen.elapsed() >= Duration::from_secs(2) {
                    return Err("剪映当前停留在其他草稿编辑页，请回到首页后重试".into());
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }

        Err("等待剪映自动打开新草稿超时；草稿已装入草稿库，可在剪映首页手动打开".into())
    }

    fn find_draft_card(
        automation: &IUIAutomation,
        home: HWND,
        draft_name: &str,
    ) -> Option<IUIAutomationElement> {
        let root = unsafe { automation.ElementFromHandle(home) }.ok()?;
        let query = format!("HomePageDraftTitle:{draft_name}");
        let condition = full_description_condition(automation, &query).ok()?;
        unsafe { root.FindFirst(TreeScope_Descendants, &condition) }.ok()
    }

    fn full_description_condition(
        automation: &IUIAutomation,
        description: &str,
    ) -> windows::core::Result<IUIAutomationCondition> {
        let mut value = VARIANT::default();
        unsafe {
            let inner = &mut *value.Anonymous.Anonymous;
            inner.vt = VT_BSTR;
            inner.Anonymous.bstrVal =
                core::mem::ManuallyDrop::new(windows::core::BSTR::from(description));
        }
        let result =
            unsafe { automation.CreatePropertyCondition(UIA_FullDescriptionPropertyId, &value) };
        unsafe {
            let _ = VariantClear(&mut value);
        }
        result
    }

    fn click_card(
        automation: &IUIAutomation,
        home: HWND,
        element: &IUIAutomationElement,
    ) -> Result<(), String> {
        foreground_window(home);
        let parent = unsafe { automation.ControlViewWalker() }
            .ok()
            .and_then(|walker| unsafe { walker.GetParentElement(element) }.ok());
        for target in parent.iter().chain(std::iter::once(element)) {
            let pattern = unsafe {
                target.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            };
            if let Ok(pattern) = pattern {
                if unsafe { pattern.Invoke() }.is_ok() {
                    return Ok(());
                }
            }
        }

        let rect = parent
            .as_ref()
            .and_then(|target| unsafe { target.CurrentBoundingRectangle() }.ok())
            .or_else(|| unsafe { element.CurrentBoundingRectangle() }.ok())
            .ok_or_else(|| "剪映草稿卡片没有可点击区域".to_string())?;
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return Err("剪映草稿卡片尺寸无效".into());
        }
        let x = rect.left + (rect.right - rect.left) / 2;
        let y = rect.top + (rect.bottom - rect.top) / 2;
        unsafe {
            SetCursorPos(x, y).map_err(|error| format!("移动鼠标失败：{error}"))?;
        }
        let size = std::mem::size_of::<INPUT>() as i32;
        let down = mouse_input(MOUSEEVENTF_LEFTDOWN);
        let up = mouse_input(MOUSEEVENTF_LEFTUP);
        if unsafe { SendInput(&[down], size) } == 0 {
            return Err("发送剪映草稿点击失败".into());
        }
        std::thread::sleep(Duration::from_millis(40));
        if unsafe { SendInput(&[up], size) } == 0 {
            return Err("发送剪映草稿释放点击失败".into());
        }
        Ok(())
    }

    fn mouse_input(flags: MOUSE_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        }
    }

    fn foreground_window(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn find_window_by_class(needle: &str) -> Option<HWND> {
        struct Search<'a> {
            needle: &'a str,
            found: Option<HWND>,
        }

        unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let search = unsafe { &mut *(lparam.0 as *mut Search<'_>) };
            if search.found.is_some() {
                return false.into();
            }
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                return true.into();
            }
            let mut buffer = [0u16; 256];
            let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
            if length > 0 {
                let class_name = String::from_utf16_lossy(&buffer[..length as usize]);
                if class_name
                    .to_ascii_lowercase()
                    .contains(&search.needle.to_ascii_lowercase())
                {
                    search.found = Some(hwnd);
                    return false.into();
                }
            }
            true.into()
        }

        let mut search = Search {
            needle,
            found: None,
        };
        let pointer = (&mut search as *mut Search<'_>).cast::<core::ffi::c_void>() as isize;
        unsafe {
            let _ = EnumWindows(Some(callback), LPARAM(pointer));
        }
        search.found
    }
}
