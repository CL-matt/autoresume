use super::{KeepAwake, PickedPointResult, UiElementHit, UiInspectReport};
use crate::model::{SidebarSide, TargetApp, WindowInfo};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use std::path::Path;

struct NoopKeepAwake;
impl KeepAwake for NoopKeepAwake {
    fn ensure(&mut self, _until: Option<DateTime<Utc>>) -> Result<bool> {
        Ok(false)
    }
    fn stop(&mut self) {}
}

pub fn active_target_window() -> Option<WindowInfo> {
    None
}
pub fn list_target_windows() -> Vec<WindowInfo> {
    Vec::new()
}
pub fn window_info_by_hwnd(_hwnd: i64) -> Option<WindowInfo> {
    None
}
pub fn activate_window(_hwnd: i64) -> Result<WindowInfo> {
    bail!("Window automation is only implemented on Windows")
}
pub fn find_button(
    _hwnd: i64,
    _keywords: &[String],
    _target_app: TargetApp,
    _sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    Ok(None)
}
pub fn find_chat_input(
    _hwnd: i64,
    _target_app: TargetApp,
    _sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    Ok(None)
}
pub fn inspect_window_ui(_hwnd: i64) -> Result<UiInspectReport> {
    bail!("UI Automation inspection is only implemented on Windows")
}
pub fn human_click_point(_x: i32, _y: i32) -> Result<()> {
    bail!("Human click simulation is only implemented on Windows")
}
pub fn paste_and_submit_prompt(_text: &str) -> Result<()> {
    bail!("Prompt submission is only implemented on Windows")
}
pub fn wait_for_user_click(_timeout_secs: u64) -> Result<Option<PickedPointResult>> {
    bail!("Point picker is only implemented on Windows")
}
pub fn keep_awake() -> Box<dyn KeepAwake> {
    Box::new(NoopKeepAwake)
}
pub fn login_item_enabled() -> bool {
    false
}
pub fn set_login_item(_on: bool, _exe: &Path) -> Result<()> {
    Ok(())
}
pub fn acquire_single_instance() -> bool {
    true
}
pub fn place_overlay_noactivate(_raw_hwnd: isize, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
    false
}
pub fn set_window_bounds(_raw_hwnd: isize, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
    false
}
pub fn hide_overlay_native(_raw_hwnd: isize) -> bool {
    false
}
pub fn show_overlay_native(_raw_hwnd: isize) -> bool {
    false
}
pub fn is_own_window_foreground(_raw_hwnd: isize) -> bool {
    false
}
pub fn user_idle_secs() -> Option<f64> {
    None
}
pub fn is_window_minimized(_hwnd: i64) -> bool {
    false
}
pub fn is_window_foreground(_hwnd: i64) -> bool {
    false
}
