//! Windows UI Automation (COM `CUIAutomation8`) element discovery for:
//! 1. Codex Desktop (`ChatGPT.exe` / `Codex.exe`): finding the "Resume task" button or composer.
//! 2. Antigravity Desktop (`Antigravity.exe`): finding Retry/Continue buttons or chat composer.
//! 3. VS Code (`Code.exe`): safely finding the Antigravity or Codex sidebar webview composer
//!    while strictly excluding Monaco code editors, terminals, and search inputs.

use super::{UiElementHit, UiInspectReport, UiRect};
use crate::model::{SidebarSide, TargetApp};
use anyhow::{anyhow, Result};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    AutomationElementMode_None, CUIAutomation8, IUIAutomation, IUIAutomationCacheRequest,
    IUIAutomationElement, TreeScope_Subtree, UIA_AriaRolePropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_ClassNamePropertyId,
    UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsTextPatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId,
    UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_TextControlTypeId, UIA_ToolBarControlTypeId,
    UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

const MAX_ELEMENTS: usize = 12000;
const MAX_DEPTH: usize = 96;
const WARMUP_ATTEMPTS: usize = 3;
const WARMUP_DELAY: Duration = Duration::from_millis(250);

struct ComGuard(bool);
impl ComGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct DpiGuard(DPI_AWARENESS_CONTEXT);
impl DpiGuard {
    fn per_monitor() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for DpiGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

#[derive(Debug, Clone)]
struct Node {
    name: String,
    class_name: String,
    aria_role: String,
    role: &'static str,
    control_type: UIA_CONTROLTYPE_ID,
    rect: UiRect,
    enabled: bool,
    focusable: bool,
    has_text_pattern: bool,
    has_value_pattern: bool,
    in_toolbar: bool,
    in_antigravity_view: bool,
    in_codex_view: bool,
    in_editor_area: bool,
    order: usize,
}

struct TreeSnapshot {
    window_title: Option<String>,
    window_rect: UiRect,
    doc_rect: Option<UiRect>,
    dpi: u32,
    visited: usize,
    nodes: Vec<Node>,
}

fn role_label(ct: UIA_CONTROLTYPE_ID) -> &'static str {
    if ct == UIA_ButtonControlTypeId {
        "button"
    } else if ct == UIA_EditControlTypeId {
        "edit"
    } else if ct == UIA_ComboBoxControlTypeId {
        "combobox"
    } else if ct == UIA_HyperlinkControlTypeId {
        "link"
    } else if ct == UIA_TextControlTypeId {
        "text"
    } else if ct == UIA_DocumentControlTypeId {
        "document"
    } else if ct == UIA_PaneControlTypeId {
        "pane"
    } else if ct == UIA_GroupControlTypeId {
        "group"
    } else {
        "other"
    }
}

fn to_ui_rect(r: RECT) -> UiRect {
    UiRect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn build_cache_request(uia: &IUIAutomation) -> windows::core::Result<IUIAutomationCacheRequest> {
    unsafe {
        let cr = uia.CreateCacheRequest()?;
        for prop in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsKeyboardFocusablePropertyId,
            UIA_IsTextPatternAvailablePropertyId,
            UIA_IsValuePatternAvailablePropertyId,
            UIA_ClassNamePropertyId,
            UIA_AriaRolePropertyId,
        ] {
            cr.AddProperty(prop)?;
        }
        cr.SetTreeScope(TreeScope_Subtree)?;
        cr.SetTreeFilter(&uia.RawViewCondition()?)?;
        cr.SetAutomationElementMode(AutomationElementMode_None)?;
        Ok(cr)
    }
}

fn read_snapshot(hwnd_raw: i64) -> Result<TreeSnapshot> {
    let _com = ComGuard::init();
    let _dpi = DpiGuard::per_monitor();
    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| anyhow!("CoCreateInstance(CUIAutomation8) failed: {e}"))?;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);

    let mut best: Option<TreeSnapshot> = None;
    for attempt in 0..WARMUP_ATTEMPTS {
        let snap = snapshot_once(&uia, hwnd, dpi)?;
        let has_input = snap.nodes.iter().any(|n| n.is_input_like());
        let settled = best
            .as_ref()
            .is_some_and(|prev| prev.visited == snap.visited && snap.visited > 20);
        best = Some(snap);
        if has_input || settled {
            break;
        }
        if attempt + 1 < WARMUP_ATTEMPTS {
            std::thread::sleep(WARMUP_DELAY);
        }
    }
    best.ok_or_else(|| anyhow!("UI Automation snapshot returned no data"))
}

impl Node {
    /// Editable chat composers in Chromium/Electron use either `Edit`/`textbox` or
    /// `ComboBox`/`combobox` (for `@` mentions & `/` slash commands) with TextPattern + ValuePattern.
    fn is_input_like(&self) -> bool {
        self.control_type == UIA_EditControlTypeId
            || self.aria_role.eq_ignore_ascii_case("textbox")
            || ((self.control_type == UIA_ComboBoxControlTypeId
                || self.aria_role.eq_ignore_ascii_case("combobox"))
                && self.focusable
                && self.has_text_pattern
                && self.has_value_pattern)
    }
}

fn snapshot_once(uia: &IUIAutomation, hwnd: HWND, dpi: u32) -> Result<TreeSnapshot> {
    let cr = build_cache_request(uia).map_err(|e| anyhow!("CreateCacheRequest failed: {e}"))?;
    let root = unsafe {
        uia.ElementFromHandle(hwnd)
            .map_err(|e| anyhow!("ElementFromHandle failed: {e}"))?
            .BuildUpdatedCache(&cr)
            .map_err(|e| anyhow!("BuildUpdatedCache failed: {e}"))?
    };

    let window_title = cached_string(|| unsafe { root.CachedName() });
    let window_rect = unsafe { root.CachedBoundingRectangle() }
        .map(to_ui_rect)
        .unwrap_or(UiRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        });

    let mut doc_rect = None;
    let mut nodes = Vec::new();
    let mut visited = 0usize;

    // Stack item: (element, depth, in_toolbar, in_antigravity, in_codex, in_editor)
    let mut stack: Vec<(IUIAutomationElement, usize, bool, bool, bool, bool)> =
        vec![(root, 0, false, false, false, false)];

    while let Some((elem, depth, in_tb, in_agy, in_codex, in_editor)) = stack.pop() {
        if visited >= MAX_ELEMENTS {
            break;
        }
        visited += 1;

        let ct = unsafe { elem.CachedControlType() }.unwrap_or_default();
        let name = cached_string(|| unsafe { elem.CachedName() }).unwrap_or_default();
        let class_name = cached_string(|| unsafe { elem.CachedClassName() }).unwrap_or_default();
        let aria_role = cached_string(|| unsafe { elem.CachedAriaRole() }).unwrap_or_default();
        let lower_name = name.to_ascii_lowercase();
        let lower_class = class_name.to_ascii_lowercase();

        let offscreen = unsafe { elem.CachedIsOffscreen() }.map_or(false, |b| b.as_bool());
        let enabled = unsafe { elem.CachedIsEnabled() }.map_or(true, |b| b.as_bool());
        let focusable = unsafe { elem.CachedIsKeyboardFocusable() }.map_or(false, |b| b.as_bool());
        let has_text_pattern = cached_bool_prop(&elem, UIA_IsTextPatternAvailablePropertyId);
        let has_value_pattern = cached_bool_prop(&elem, UIA_IsValuePatternAvailablePropertyId);
        let rect = unsafe { elem.CachedBoundingRectangle() }
            .map(to_ui_rect)
            .unwrap_or(UiRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            });

        if ct == UIA_DocumentControlTypeId && doc_rect.is_none() && rect.width() > 100 {
            doc_rect = Some(rect);
        }

        let next_tb = in_tb || ct == UIA_ToolBarControlTypeId;
        let next_agy = in_agy
            || lower_name.contains("antigravity")
            || lower_class.contains("antigravity");
        let next_codex = in_codex
            || lower_name.contains("codex")
            || (lower_name.contains("chatgpt") && depth > 0);
        let next_editor = in_editor
            || lower_class.contains("monaco-editor")
            || lower_class.contains("editor-instance")
            || lower_name.contains("editor content")
            || lower_name.contains("press alt+f1")
            || lower_name.contains("integrated terminal");

        let visible = !offscreen && rect.width() >= 10 && rect.height() >= 10;
        let role = role_label(ct);
        let keep_role = matches!(role, "button" | "edit" | "combobox" | "link" | "text" | "document")
            || aria_role.eq_ignore_ascii_case("textbox")
            || aria_role.eq_ignore_ascii_case("combobox")
            || aria_role.eq_ignore_ascii_case("button");
        if depth > 0 && visible && keep_role {
            nodes.push(Node {
                name,
                class_name,
                aria_role,
                role,
                control_type: ct,
                rect,
                enabled,
                focusable,
                has_text_pattern,
                has_value_pattern,
                in_toolbar: next_tb,
                in_antigravity_view: next_agy,
                in_codex_view: next_codex,
                in_editor_area: next_editor,
                order: visited,
            });
        }

        if depth >= MAX_DEPTH {
            continue;
        }
        if let Ok(kids) = unsafe { elem.GetCachedChildren() } {
            let len = unsafe { kids.Length() }.unwrap_or(0);
            for i in (0..len).rev() {
                if let Ok(child) = unsafe { kids.GetElement(i) } {
                    stack.push((child, depth + 1, next_tb, next_agy, next_codex, next_editor));
                }
            }
        }
    }

    Ok(TreeSnapshot {
        window_title,
        window_rect,
        doc_rect,
        dpi,
        visited,
        nodes,
    })
}

fn cached_string<F>(f: F) -> Option<String>
where
    F: FnOnce() -> windows::core::Result<windows::core::BSTR>,
{
    let raw = f().ok()?.to_string();
    let trimmed = raw.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn cached_bool_prop(
    elem: &IUIAutomationElement,
    prop: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
) -> bool {
    unsafe { elem.GetCachedPropertyValue(prop) }
        .ok()
        .and_then(|v| bool::try_from(&v).ok())
        .unwrap_or(false)
}

fn in_sidebar_region(rect: UiRect, host: UiRect, side: SidebarSide) -> bool {
    let w = host.width().max(1);
    let cx = rect.center().0;
    match side {
        SidebarSide::Left => cx <= host.left + (w as f64 * 0.44) as i32,
        SidebarSide::Right => cx >= host.left + (w as f64 * 0.56) as i32,
        SidebarSide::Auto => {
            cx <= host.left + (w as f64 * 0.44) as i32
                || cx >= host.left + (w as f64 * 0.56) as i32
        }
    }
}

/// Locate a clickable button matching any of `keywords` (e.g. Codex "Resume task", AGY "Retry").
pub fn find_button(
    hwnd: i64,
    keywords: &[String],
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    let snap = read_snapshot(hwnd)?;
    let host = snap.doc_rect.unwrap_or(snap.window_rect);
    let cleaned_keywords: Vec<String> = keywords
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .collect();
    if cleaned_keywords.is_empty() {
        return Ok(None);
    }

    let mut best: Option<UiElementHit> = None;
    for node in &snap.nodes {
        if !node.enabled || node.name.is_empty() {
            continue;
        }
        // Reject tiny icons or giant containers.
        if node.rect.width() < 24
            || node.rect.height() < 16
            || node.rect.width() > 600
            || node.rect.height() > 120
        {
            continue;
        }
        // Only buttons, links, ARIA buttons, or button-like text labels.
        let base_role_score = if node.control_type == UIA_ButtonControlTypeId
            || node.aria_role.eq_ignore_ascii_case("button")
        {
            50
        } else if node.control_type == UIA_HyperlinkControlTypeId {
            35
        } else if node.control_type == UIA_TextControlTypeId {
            20
        } else {
            continue;
        };

        let lower = node.name.to_ascii_lowercase();
        let mut keyword_score = 0;
        let mut matched_kw = "";
        for kw in &cleaned_keywords {
            if lower == *kw {
                keyword_score = keyword_score.max(100);
                matched_kw = kw;
            } else if lower.contains(kw) {
                // Penalize very long paragraphs that happen to contain "continue" or "resume".
                if lower.chars().count() <= kw.chars().count() + 28 {
                    let s = 75;
                    if s > keyword_score {
                        keyword_score = s;
                        matched_kw = kw;
                    }
                }
            }
        }
        if keyword_score == 0 {
            continue;
        }

        let mut score = base_role_score + keyword_score;
        let mut ctx = format!("matched '{matched_kw}'");

        if node.in_toolbar {
            score -= 25;
        }

        // For VS Code targets, strongly prefer buttons inside the matching extension sidebar.
        if target_app == TargetApp::VscodeAntigravity {
            if node.in_antigravity_view {
                score += 40;
                ctx.push_str(", antigravity-view");
            } else if in_sidebar_region(node.rect, host, sidebar) {
                score += 15;
            } else {
                score -= 40;
            }
        } else if target_app == TargetApp::VscodeCodex {
            if node.in_codex_view {
                score += 40;
                ctx.push_str(", codex-view");
            } else if in_sidebar_region(node.rect, host, sidebar) {
                score += 15;
            } else {
                score -= 40;
            }
        } else {
            // For Codex / Antigravity desktop, buttons in the lower main area are usually the active turn's action.
            if node.rect.top >= host.top + host.height() / 3 {
                score += 10;
            }
        }

        // Later elements in document order are closer to the latest message at the bottom of the chat.
        let order_bonus = ((node.order.min(2000)) / 200) as i32;
        score += order_bonus;

        if best.as_ref().is_none_or(|b| score > b.score) {
            best = Some(UiElementHit {
                name: node.name.clone(),
                role: node.role.to_string(),
                rect: node.rect,
                score,
                context: ctx,
            });
        }
    }
    Ok(best)
}

/// Locate the chat composer input box safely for Antigravity Desktop, Codex Desktop, or VS Code sidebars.
pub fn find_chat_input(
    hwnd: i64,
    target_app: TargetApp,
    sidebar: SidebarSide,
) -> Result<Option<UiElementHit>> {
    let snap = read_snapshot(hwnd)?;
    let host = snap.doc_rect.unwrap_or(snap.window_rect);
    let host_h = host.height().max(1);
    let host_w = host.width().max(1);

    let mut best: Option<UiElementHit> = None;

    for node in &snap.nodes {
        if !node.enabled || node.in_toolbar {
            continue;
        }
        let is_edit = node.is_input_like();
        let is_editable_doc = node.control_type == UIA_DocumentControlTypeId
            && node.focusable
            && node.rect.height() >= 22
            && node.rect.height() <= 240
            && node.rect.width() >= 140;
        if !is_edit && !is_editable_doc {
            continue;
        }

        let w = node.rect.width();
        let h = node.rect.height();
        if w < 120 || h < 20 || h > 280 {
            continue;
        }

        let lower_name = node.name.to_ascii_lowercase();
        let lower_class = node.class_name.to_ascii_lowercase();

        // Never pick search/filter/find/terminal boxes or Monaco source-code editors!
        if node.in_editor_area
            || lower_class.contains("monaco")
            || lower_name.contains("editor content")
            || lower_name.contains("press alt+f1")
            || lower_name.contains("search")
            || lower_name.contains("find")
            || lower_name.contains("filter")
            || lower_name.contains("搜索")
            || lower_name.contains("查找")
            || lower_name.contains("terminal")
        {
            continue;
        }

        let mut score = if is_edit { 60 } else { 40 };
        let mut ctx = String::new();

        // Bonus for composer-like accessibility names/placeholders.
        if lower_name.contains("ask")
            || lower_name.contains("message")
            || lower_name.contains("prompt")
            || lower_name.contains("chat")
            || lower_name.contains("follow")
            || lower_name.contains("continue")
            || lower_name.contains("输入")
            || lower_name.contains("发送")
            || lower_name.contains("提问")
        {
            score += 35;
            ctx.push_str("composer-label");
        }

        // Must be below the top header/toolbar band.
        if node.rect.top < host.top + (host_h as f64 * 0.25) as i32 {
            continue;
        }

        // Stronger preference for inputs near the bottom half of the window.
        let rel_y = (node.rect.top - host.top) as f64 / host_h as f64;
        if rel_y >= 0.55 {
            score += 30;
        } else if rel_y >= 0.40 {
            score += 10;
        }

        if target_app.is_vscode() {
            let view_match = match target_app {
                TargetApp::VscodeAntigravity => node.in_antigravity_view,
                TargetApp::VscodeCodex => node.in_codex_view,
                _ => false,
            };
            let side_match = in_sidebar_region(node.rect, host, sidebar);

            // Safety gate: in VS Code, NEVER click an unknown central edit control!
            if !view_match && !side_match {
                continue;
            }
            if view_match {
                score += 60;
                if !ctx.is_empty() {
                    ctx.push_str(", ");
                }
                ctx.push_str("matched-extension-view");
            }
            if side_match {
                score += 20;
                if !ctx.is_empty() {
                    ctx.push_str(", ");
                }
                ctx.push_str("sidebar-region");
            }
            // Sidebar inputs are narrower than full-width editors.
            if w > (host_w as f64 * 0.65) as i32 && !view_match {
                continue;
            }
        } else {
            // Antigravity Desktop / Codex Desktop: chat composer sits in the main pane (wider than sidebar search).
            if w >= 260 {
                score += 25;
            }
            if node.rect.left > host.left + (host_w as f64 * 0.14) as i32 {
                score += 15;
            }
        }

        if best.as_ref().is_none_or(|b| score > b.score) {
            best = Some(UiElementHit {
                name: if node.name.is_empty() {
                    format!("<{} {}x{}>", node.role, w, h)
                } else {
                    node.name.clone()
                },
                role: node.role.to_string(),
                rect: node.rect,
                score,
                context: if ctx.is_empty() { "uia-composer".into() } else { ctx },
            });
        }
    }

    Ok(best)
}

/// Inspect visible buttons and editable inputs inside a target window (for `autoresume detect` and UI diagnostics).
pub fn inspect_window_ui(hwnd: i64) -> Result<UiInspectReport> {
    let snap = read_snapshot(hwnd)?;
    let mut buttons = Vec::new();
    let mut inputs = Vec::new();
    for node in snap.nodes {
        if !node.enabled {
            continue;
        }
        let mut ctx_parts = Vec::new();
        if node.in_antigravity_view {
            ctx_parts.push("agy-view");
        }
        if node.in_codex_view {
            ctx_parts.push("codex-view");
        }
        if node.in_editor_area {
            ctx_parts.push("editor");
        }
        if node.in_toolbar {
            ctx_parts.push("toolbar");
        }
        let ctx = ctx_parts.join(",");

        if (node.control_type == UIA_ButtonControlTypeId
            || node.aria_role.eq_ignore_ascii_case("button"))
            && !node.name.is_empty()
        {
            buttons.push(UiElementHit {
                name: node.name,
                role: node.role.to_string(),
                rect: node.rect,
                score: 0,
                context: ctx,
            });
        } else if node.is_input_like() && node.rect.width() >= 80 {
            inputs.push(UiElementHit {
                name: if node.name.is_empty() {
                    format!(
                        "<{} {}x{}>",
                        if node.aria_role.is_empty() { node.role } else { &node.aria_role },
                        node.rect.width(),
                        node.rect.height()
                    )
                } else {
                    node.name
                },
                role: if node.aria_role.is_empty() {
                    node.role.to_string()
                } else {
                    node.aria_role
                },
                rect: node.rect,
                score: 0,
                context: ctx,
            });
        }
    }
    buttons.truncate(60);
    inputs.truncate(30);
    Ok(UiInspectReport {
        window_title: snap.window_title,
        dpi: snap.dpi,
        visited: snap.visited,
        buttons,
        inputs,
    })
}
