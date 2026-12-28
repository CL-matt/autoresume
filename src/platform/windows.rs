use super::{classify_process_name, KeepAwake, PickedPointResult, UiElementHit, UiInspectReport};
use crate::model::{SidebarSide, TargetApp, WindowInfo};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use rand::Rng;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND,
    INVALID_HANDLE_VALUE, LPARAM, POINT, RECT,
};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest,
};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, CreateMutexW, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    REASON_CONTEXT, REASON_CONTEXT_0,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_KEYUP, LASTINPUTINFO, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEINPUT, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_RETURN, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindow,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetCursorPos,
    SetForegroundWindow, SetWindowPos, ShowWindow, WindowFromPoint, GA_ROOT, GWL_EXSTYLE,
    GW_OWNER, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, WS_EX_TOOLWINDOW,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "autoresume-desktop";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn process_image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..size as usize])))
    }
}

fn image_name(pid: u32) -> Option<String> {
    process_image_path(pid)?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

fn title_of(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let written = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

fn visible_frame(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr == 0 {
        return Some(rect);
    }
    (unsafe { GetWindowRect(hwnd, &mut rect) } != 0).then_some(rect)
}

fn is_candidate_top_window(hwnd: HWND, allow_minimized: bool) -> bool {
    unsafe {
        if hwnd.is_null() || IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
            return false;
        }
        if !allow_minimized && IsIconic(hwnd) != 0 {
            return false;
        }
        if !GetWindow(hwnd, GW_OWNER).is_null() {
            return false;
        }
        if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
            return false;
        }
        GetWindowTextLengthW(hwnd) > 0
    }
}

fn build_window_info(hwnd: HWND, allow_minimized: bool) -> Option<WindowInfo> {
    if !is_candidate_top_window(hwnd, allow_minimized) {
        return None;
    }
    let pid = window_pid(hwnd);
    if pid == 0 {
        return None;
    }
    let process_name = image_name(pid)?;
    let target_app = classify_process_name(&process_name)?;
    let rect = visible_frame(hwnd)?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if !allow_minimized && (width < 260 || height < 180) {
        return None;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    Some(WindowInfo {
        hwnd: hwnd as isize as i64,
        pid,
        process_name,
        target_app,
        title: title_of(hwnd),
        x: rect.left,
        y: rect.top,
        width,
        height,
        dpi,
    })
}

pub fn active_target_window() -> Option<WindowInfo> {
    let hwnd = unsafe { GetForegroundWindow() };
    build_window_info(hwnd, false)
}

pub fn window_info_by_hwnd(hwnd_raw: i64) -> Option<WindowInfo> {
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = hwnd_raw as isize as HWND;
    build_window_info(hwnd, true)
}

unsafe extern "system" fn collect_hwnds(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam as *mut Vec<HWND>);
    list.push(hwnd);
    1
}

pub fn list_target_windows() -> Vec<WindowInfo> {
    let foreground = unsafe { GetForegroundWindow() };
    let mut hwnds: Vec<HWND> = Vec::new();
    if !foreground.is_null() {
        hwnds.push(foreground);
    }
    unsafe { EnumWindows(Some(collect_hwnds), (&mut hwnds as *mut Vec<HWND>) as LPARAM) };

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for h in hwnds {
        let key = h as isize;
        if !seen.insert(key) {
            continue;
        }
        if let Some(info) = build_window_info(h, true) {
            out.push(info);
        }
    }
    out
}

/// Restore (if minimized) and bring the target window cleanly to the foreground.
pub fn activate_window(hwnd_raw: i64) -> Result<WindowInfo> {
    if hwnd_raw == 0 {
        bail!("Invalid target window handle (0)");
    }
    let hwnd = hwnd_raw as isize as HWND;
    if unsafe { IsWindow(hwnd) } == 0 {
        bail!("目标窗口已关闭 (HWND={hwnd_raw})");
    }

    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(Duration::from_millis(180));
        }

        let fg = GetForegroundWindow();
        if fg != hwnd {
            let fg_tid = if !fg.is_null() {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            } else {
                0
            };
            let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            let my_tid = GetCurrentThreadId();

            let attached_fg =
                fg_tid != 0 && fg_tid != my_tid && AttachThreadInput(my_tid, fg_tid, 1) != 0;
            let attached_target = target_tid != 0
                && target_tid != my_tid
                && target_tid != fg_tid
                && AttachThreadInput(my_tid, target_tid, 1) != 0;

            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);

            if attached_target {
                AttachThreadInput(my_tid, target_tid, 0);
            }
            if attached_fg {
                AttachThreadInput(my_tid, fg_tid, 0);
            }
        }
    }

    std::thread::sleep(Duration::from_millis(220));
    build_window_info(hwnd, false)
        .ok_or_else(|| anyhow!("窗口已激活但无法获取可见坐标，可能处于最小化或受保护状态"))
}

pub fn find_button(
    hwnd: i64,
    keywords: &[String],
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    super::uia::find_button(hwnd, keywords, target_app, sidebar)
}

pub fn find_chat_input(
    hwnd: i64,
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    super::uia::find_chat_input(hwnd, target_app, sidebar)
}

pub fn inspect_window_ui(hwnd: i64) -> Result<UiInspectReport> {
    super::uia::inspect_window_ui(hwnd)
}

/// Move the mouse cursor smoothly along a subtle cubic Bezier curve and click like a human.
pub fn human_click_point(target_x: i32, target_y: i32) -> Result<()> {
    let mut start = POINT { x: target_x, y: target_y };
    unsafe { GetCursorPos(&mut start) };

    let mut rng = rand::rng();
    let dx = (target_x - start.x) as f64;
    let dy = (target_y - start.y) as f64;
    let dist = (dx * dx + dy * dy).sqrt();

    if dist > 4.0 {
        let steps = ((dist / 32.0).clamp(10.0, 26.0)) as usize;
        // Perpendicular arc offset for natural human curve.
        let arc_scale = (dist * 0.08).clamp(8.0, 48.0);
        let sign = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
        let nx = -dy / dist;
        let ny = dx / dist;

        let p0 = (start.x as f64, start.y as f64);
        let p3 = (target_x as f64, target_y as f64);
        let c1_arc = rng.random_range(0.3..1.0) * arc_scale * sign;
        let c2_arc = rng.random_range(0.1..0.7) * arc_scale * sign;
        let p1 = (
            p0.0 + dx * 0.30 + nx * c1_arc,
            p0.1 + dy * 0.30 + ny * c1_arc,
        );
        let p2 = (
            p0.0 + dx * 0.72 + nx * c2_arc,
            p0.1 + dy * 0.72 + ny * c2_arc,
        );

        for i in 1..=steps {
            let u = i as f64 / steps as f64;
            // Smoothstep easing (accelerates then decelerates gently onto the target).
            let t = u * u * (3.0 - 2.0 * u);
            let omt = 1.0 - t;
            let bx = omt * omt * omt * p0.0
                + 3.0 * omt * omt * t * p1.0
                + 3.0 * omt * t * t * p2.0
                + t * t * t * p3.0;
            let by = omt * omt * omt * p0.1
                + 3.0 * omt * omt * t * p1.1
                + 3.0 * omt * t * t * p2.1
                + t * t * t * p3.1;
            let jitter_x = if i < steps { rng.random_range(-1..=1) } else { 0 };
            let jitter_y = if i < steps { rng.random_range(-1..=1) } else { 0 };
            unsafe { SetCursorPos(bx.round() as i32 + jitter_x, by.round() as i32 + jitter_y) };
            std::thread::sleep(Duration::from_millis(rng.random_range(7..=14)));
        }
    } else {
        unsafe { SetCursorPos(target_x, target_y) };
    }

    // Trigger a tiny SendInput move so Chromium updates hover state reliably.
    send_mouse_flag(MOUSEEVENTF_MOVE);
    std::thread::sleep(Duration::from_millis(rng.random_range(45..=95)));
    send_mouse_flag(MOUSEEVENTF_LEFTDOWN);
    std::thread::sleep(Duration::from_millis(rng.random_range(55..=105)));
    send_mouse_flag(MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(rng.random_range(40..=75)));
    Ok(())
}

fn send_mouse_flag(flags: u32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_vk(vk: u16, key_up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

fn open_clipboard_retry() -> Result<()> {
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    bail!("无法打开系统剪贴板（可能正被其他程序占用）")
}

fn read_clipboard_unicode() -> Option<Vec<u16>> {
    open_clipboard_retry().ok()?;
    let result = unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT as u32);
        if handle.is_null() {
            None
        } else {
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                None
            } else {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 1_000_000 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len + 1).to_vec();
                GlobalUnlock(handle);
                Some(slice)
            }
        }
    };
    unsafe { CloseClipboard() };
    result
}

fn write_clipboard_unicode(utf16_nul: &[u16]) -> Result<()> {
    open_clipboard_retry()?;
    let res = unsafe {
        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err(anyhow!("EmptyClipboard failed"));
        }
        let byte_len = utf16_nul.len() * std::mem::size_of::<u16>();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            CloseClipboard();
            return Err(anyhow!("GlobalAlloc failed"));
        }
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            CloseClipboard();
            return Err(anyhow!("GlobalLock failed"));
        }
        std::ptr::copy_nonoverlapping(utf16_nul.as_ptr(), dst, utf16_nul.len());
        GlobalUnlock(hmem);
        let ok = !SetClipboardData(CF_UNICODETEXT as u32, hmem).is_null();
        CloseClipboard();
        if !ok {
            return Err(anyhow!("SetClipboardData failed"));
        }
        Ok(())
    };
    res
}

/// Paste UTF-8 text via clipboard (`Ctrl+V`) and submit with `Enter`, restoring prior clipboard text.
pub fn paste_and_submit_prompt(text: &str) -> Result<()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        bail!("提示词不能为空");
    }
    let previous = read_clipboard_unicode();
    let payload = wide(trimmed);
    write_clipboard_unicode(&payload).context("写入剪贴板失败")?;

    let mut rng = rand::rng();
    std::thread::sleep(Duration::from_millis(rng.random_range(40..=70)));

    // Ctrl + V
    send_vk(VK_CONTROL, false);
    std::thread::sleep(Duration::from_millis(rng.random_range(20..=35)));
    send_vk(VK_V, false);
    std::thread::sleep(Duration::from_millis(rng.random_range(30..=50)));
    send_vk(VK_V, true);
    std::thread::sleep(Duration::from_millis(rng.random_range(20..=35)));
    send_vk(VK_CONTROL, true);

    // Let Electron / VS Code Webview settle the pasted content before submitting.
    std::thread::sleep(Duration::from_millis(rng.random_range(140..=210)));

    // Enter
    send_vk(VK_RETURN, false);
    std::thread::sleep(Duration::from_millis(rng.random_range(35..=55)));
    send_vk(VK_RETURN, true);

    // Restore prior clipboard text after Electron finishes reading clipboard.
    std::thread::sleep(Duration::from_millis(320));
    if let Some(prev) = previous {
        let _ = write_clipboard_unicode(&prev);
    }
    Ok(())
}

/// Wait for the user to perform a single left-click anywhere on screen (ESC cancels).
/// Used to calibrate an exact window-relative point (e.g. VS Code sidebar input or Codex button).
pub fn wait_for_user_click(timeout_secs: u64) -> Result<Option<PickedPointResult>> {
    // First wait for the user to release the left button from clicking the UI button itself.
    let release_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < release_deadline {
        if (unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } as u16 & 0x8000) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    std::thread::sleep(Duration::from_millis(120));

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(5));
    while Instant::now() < deadline {
        if (unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } as u16 & 0x8000) != 0 {
            return Ok(None);
        }
        if (unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } as u16 & 0x8000) != 0 {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut pt) };
            let hit_hwnd = unsafe { WindowFromPoint(pt) };
            let root_hwnd = if !hit_hwnd.is_null() {
                unsafe { GetAncestor(hit_hwnd, GA_ROOT) }
            } else {
                std::ptr::null_mut()
            };
            let window = build_window_info(root_hwnd, false);
            return Ok(Some(PickedPointResult {
                screen_x: pt.x,
                screen_y: pt.y,
                window,
            }));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(None)
}

#[derive(Default)]
struct PowerRequestKeepAwake {
    handle: isize,
    reason: Vec<u16>,
    active: bool,
}

impl PowerRequestKeepAwake {
    fn create(&mut self) -> Result<()> {
        let mut reason = wide("autoresume is waiting to resume an AI task");
        let ctx = REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        let handle = unsafe { PowerCreateRequest(&ctx) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            bail!("PowerCreateRequest failed (err {})", unsafe { GetLastError() });
        }
        if unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } == 0 {
            let err = unsafe { GetLastError() };
            unsafe { CloseHandle(handle) };
            bail!("PowerSetRequest failed (err {err})");
        }
        self.handle = handle as isize;
        self.reason = reason;
        self.active = true;
        Ok(())
    }
}

impl KeepAwake for PowerRequestKeepAwake {
    fn ensure(&mut self, until: Option<DateTime<Utc>>) -> Result<bool> {
        if until.is_some_and(|t| t > Utc::now()) {
            if !self.active {
                self.create()?;
            }
            Ok(true)
        } else {
            self.stop();
            Ok(false)
        }
    }

    fn stop(&mut self) {
        if self.active {
            unsafe {
                PowerClearRequest(self.handle as *mut _, PowerRequestSystemRequired);
                CloseHandle(self.handle as *mut _);
            }
            self.active = false;
            self.handle = 0;
            self.reason.clear();
        }
    }
}

impl Drop for PowerRequestKeepAwake {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn keep_awake() -> Box<dyn KeepAwake> {
    Box::new(PowerRequestKeepAwake::default())
}

pub fn login_item_enabled() -> bool {
    let (key, name) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut size = 0u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    rc == ERROR_SUCCESS
}

pub fn set_login_item(on: bool, exe: &Path) -> Result<()> {
    let (key, name) = (wide(RUN_KEY), wide(RUN_VALUE));
    if !on {
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            bail!("移除开机自启失败 (error {rc})");
        }
        return Ok(());
    }
    let data = wide(&format!("\"{}\"", exe.display()));
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    if rc != ERROR_SUCCESS {
        bail!("设置开机自启失败 (error {rc})");
    }
    Ok(())
}

pub fn acquire_single_instance() -> bool {
    let name = wide("Local\\autoresume-desktop-single-instance");
    let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    if handle.is_null() {
        return true;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return false;
    }
    let _ = handle;
    true
}

pub fn place_overlay_noactivate(raw_hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    if raw_hwnd == 0 || w <= 0 || h <= 0 {
        return false;
    }
    let hwnd = raw_hwnd as HWND;
    let flags = SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, flags) } == 0 {
        return false;
    }
    let mut actual = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut actual) } != 0 {
        let aw = actual.right - actual.left;
        let ah = actual.bottom - actual.top;
        if (aw - w).abs() > 1 || (ah - h).abs() > 1 {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
    true
}

pub fn set_window_bounds(raw_hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    if raw_hwnd == 0 || w <= 0 || h <= 0 {
        return false;
    }
    let hwnd = raw_hwnd as HWND;
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags) } == 0 {
        return false;
    }
    let mut actual = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut actual) } != 0
        && ((actual.right - actual.left - w).abs() > 1
            || (actual.bottom - actual.top - h).abs() > 1)
    {
        unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w, h, flags) };
    }
    true
}

pub fn hide_overlay_native(raw_hwnd: isize) -> bool {
    if raw_hwnd == 0 {
        return false;
    }
    unsafe { ShowWindow(raw_hwnd as HWND, SW_HIDE) };
    true
}

pub fn show_overlay_native(raw_hwnd: isize) -> bool {
    if raw_hwnd == 0 {
        return false;
    }
    unsafe { ShowWindow(raw_hwnd as HWND, SW_SHOWNOACTIVATE) };
    true
}

pub fn is_own_window_foreground(raw_hwnd: isize) -> bool {
    if raw_hwnd == 0 {
        return false;
    }
    unsafe { GetForegroundWindow() == raw_hwnd as HWND }
}

pub fn user_idle_secs() -> Option<f64> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return None;
    }
    let ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
    Some(f64::from(ms) / 1000.0)
}

pub fn is_window_minimized(hwnd_raw: i64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe { IsIconic(hwnd_raw as isize as HWND) != 0 }
}

pub fn is_window_foreground(hwnd_raw: i64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe { GetForegroundWindow() == hwnd_raw as isize as HWND }
}
