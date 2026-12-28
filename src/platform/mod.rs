use crate::model::{SidebarSide, TargetApp, WindowInfo};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod windows;
#[cfg(not(windows))]
mod fallback;

#[cfg(windows)]
use self::windows as imp;
#[cfg(not(windows))]
use self::fallback as imp;

/// Screen-space rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl UiRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn center(&self) -> (i32, i32) {
        (
            self.left + self.width() / 2,
            self.top + self.height() / 2,
        )
    }

    /// Pick a slightly randomized human-looking click point inside the central 40% of the box.
    pub fn human_target_point(&self) -> (i32, i32) {
        use rand::Rng;
        let mut rng = rand::rng();
        let w = self.width();
        let h = self.height();
        let rx = (w as f64 * 0.20).min(12.0).max(0.0) as i32;
        let ry = (h as f64 * 0.20).min(8.0).max(0.0) as i32;
        let (cx, cy) = self.center();
        let dx = if rx > 0 { rng.random_range(-rx..=rx) } else { 0 };
        let dy = if ry > 0 { rng.random_range(-ry..=ry) } else { 0 };
        (
            (cx + dx).clamp(self.left + 2, (self.right - 2).max(self.left + 2)),
            (cy + dy).clamp(self.top + 2, (self.bottom - 2).max(self.top + 2)),
        )
    }
}

/// A UI element discovered via Windows UI Automation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElementHit {
    pub name: String,
    pub role: String,
    pub rect: UiRect,
    pub score: i32,
    pub context: String,
}

/// Diagnostic inspection snapshot of a window's buttons & inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiInspectReport {
    pub window_title: Option<String>,
    pub dpi: u32,
    pub visited: usize,
    pub buttons: Vec<UiElementHit>,
    pub inputs: Vec<UiElementHit>,
}

/// Result of interactive screen point picking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PickedPointResult {
    pub screen_x: i32,
    pub screen_y: i32,
    pub window: Option<WindowInfo>,
}

/// Keep-awake lease so idle sleep doesn't interrupt armed timers.
pub trait KeepAwake: Send {
    fn ensure(&mut self, until: Option<DateTime<Utc>>) -> Result<bool>;
    fn stop(&mut self);
}

pub fn active_target_window() -> Option<WindowInfo> {
    imp::active_target_window()
}

pub fn list_target_windows() -> Vec<WindowInfo> {
    imp::list_target_windows()
}

pub fn window_info_by_hwnd(hwnd: i64) -> Option<WindowInfo> {
    imp::window_info_by_hwnd(hwnd)
}

/// Resolve the live target window for a schedule:
/// 1) Exact bound HWND (if still alive and matching the target app family),
/// 2) If that window was closed, accept only a unique title match in the same app,
/// 3) Unbound schedules may use a title hint or the most prominent matching window.
pub fn resolve_target_window(
    hwnd: i64,
    target_app: TargetApp,
    title_hint: &str,
) -> Option<WindowInfo> {
    let same_host = |a: TargetApp, b: TargetApp| -> bool {
        a == b || (a.is_vscode() && b.is_vscode())
    };
    if hwnd != 0 {
        if let Some(mut info) = window_info_by_hwnd(hwnd) {
            if same_host(info.target_app, target_app) {
                info.target_app = target_app;
                return Some(info);
            }
        }
    }
    let all = list_target_windows();
    let matching_host: Vec<WindowInfo> = all
        .into_iter()
        .filter(|w| same_host(w.target_app, target_app))
        .map(|mut w| {
            w.target_app = target_app;
            w
        })
        .collect();
    if matching_host.is_empty() {
        return None;
    }
    let hint = title_hint.trim().to_ascii_lowercase();
    if hwnd != 0 {
        // A second open project must never silently inherit a closed window's task.
        let index = unique_title_match(matching_host.iter().map(|w| w.title.as_str()), &hint)?;
        return matching_host.into_iter().nth(index);
    }
    if !hint.is_empty() {
        if let Some(exact) = matching_host
            .iter()
            .find(|w| w.title.trim().to_ascii_lowercase() == hint)
        {
            return Some(exact.clone());
        }
        if let Some(partial) = matching_host
            .iter()
            .find(|w| w.title.to_ascii_lowercase().contains(&hint))
        {
            return Some(partial.clone());
        }
    }
    matching_host.into_iter().next()
}

fn unique_title_match<'a>(titles: impl Iterator<Item = &'a str>, hint: &str) -> Option<usize> {
    if hint.is_empty() {
        return None;
    }
    let mut matches = titles.enumerate().filter(|(_, s)| s.trim().eq_ignore_ascii_case(hint));
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

#[test]
fn closed_window_never_falls_back_to_another_project() {
    let titles = ["Codex · other", "Codex · build"];
    assert_eq!(unique_title_match(titles.into_iter(), "codex · build"), Some(1));
    assert_eq!(unique_title_match(titles.into_iter(), "Codex"), None);
    assert_eq!(unique_title_match(titles.into_iter(), ""), None);
    assert_eq!(unique_title_match(["Codex", "Codex"].into_iter(), "Codex"), None);
}

pub fn activate_window(hwnd: i64) -> Result<WindowInfo> {
    imp::activate_window(hwnd)
}

pub fn find_button(
    hwnd: i64,
    keywords: &[String],
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    imp::find_button(hwnd, keywords, target_app, sidebar)
}

pub fn find_chat_input(
    hwnd: i64,
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    imp::find_chat_input(hwnd, target_app, sidebar)
}

pub fn inspect_window_ui(hwnd: i64) -> Result<UiInspectReport> {
    imp::inspect_window_ui(hwnd)
}

pub fn human_click_point(x: i32, y: i32) -> Result<()> {
    imp::human_click_point(x, y)
}

pub fn paste_and_submit_prompt(text: &str) -> Result<()> {
    imp::paste_and_submit_prompt(text)
}

pub fn wait_for_user_click(timeout_secs: u64) -> Result<Option<PickedPointResult>> {
    imp::wait_for_user_click(timeout_secs)
}

pub fn keep_awake() -> Box<dyn KeepAwake> {
    imp::keep_awake()
}

pub fn login_item_enabled() -> bool {
    imp::login_item_enabled()
}

pub fn set_login_item(on: bool, exe: &Path) -> Result<()> {
    imp::set_login_item(on, exe)
}

pub fn acquire_single_instance() -> bool {
    imp::acquire_single_instance()
}

pub fn place_overlay_noactivate(raw_hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    imp::place_overlay_noactivate(raw_hwnd, x, y, w, h)
}

pub fn set_window_bounds(raw_hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> bool {
    imp::set_window_bounds(raw_hwnd, x, y, w, h)
}

pub fn hide_overlay_native(raw_hwnd: isize) -> bool {
    imp::hide_overlay_native(raw_hwnd)
}

pub fn show_overlay_native(raw_hwnd: isize) -> bool {
    imp::show_overlay_native(raw_hwnd)
}

pub fn is_own_window_foreground(raw_hwnd: isize) -> bool {
    imp::is_own_window_foreground(raw_hwnd)
}

pub fn user_idle_secs() -> Option<f64> {
    imp::user_idle_secs()
}

pub fn is_window_minimized(hwnd: i64) -> bool {
    imp::is_window_minimized(hwnd)
}

pub fn is_window_foreground(hwnd: i64) -> bool {
    imp::is_window_foreground(hwnd)
}

/// Classify a process executable name into one of our supported target apps.
/// Note: VS Code defaults to `VscodeAntigravity` at the host-window level and the UI lets
/// the user toggle between `VS Code · Antigravity` and `VS Code · Codex` (or remembers the last choice).
pub fn classify_process_name(exe_name: &str) -> Option<TargetApp> {
    let lower = exe_name.trim().to_ascii_lowercase();
    if let Ok(custom) = std::env::var("AUTORESUME_CODEX_PROCESS") {
        if custom
            .split(',')
            .any(|c| !c.trim().is_empty() && c.trim().eq_ignore_ascii_case(&lower))
        {
            return Some(TargetApp::Codex);
        }
    }
    match lower.as_str() {
        "antigravity.exe" | "antigravity" => Some(TargetApp::Antigravity),
        "chatgpt.exe" | "codex.exe" | "chatgpt" | "codex" => Some(TargetApp::Codex),
        "code.exe" | "code - insiders.exe" | "code" => Some(TargetApp::VscodeAntigravity),
        _ => None,
    }
}
