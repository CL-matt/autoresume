#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use autoresume::cron_expr;
use autoresume::model::{
    AgyQuotaSnapshot, CalibratedPoint, CodexQuotaSnapshot, CreateScheduleRequest, RunLog, Schedule,
    TargetApp, WindowInfo,
};
use autoresume::platform::{self, UiInspectReport};
use autoresume::quota;
use autoresume::scheduler::{self, Scheduler};
use autoresume::store::Store;
use chrono::Local;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewWindow, WindowEvent};

const PILL_DEFAULT_W: f64 = 186.0;
const PILL_H: f64 = 38.0;
const PILL_PAD: f64 = 6.0;
const PANEL_W: f64 = 440.0;
const PANEL_DEFAULT_H: f64 = 520.0;
const PANEL_PAD: f64 = 14.0;
const EDGE_MARGIN: f64 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor {
    const ALL: [Anchor; 8] = [
        Anchor::TopLeft,
        Anchor::TopCenter,
        Anchor::TopRight,
        Anchor::MiddleLeft,
        Anchor::MiddleRight,
        Anchor::BottomLeft,
        Anchor::BottomCenter,
        Anchor::BottomRight,
    ];

    fn id(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top-left",
            Anchor::TopCenter => "top-center",
            Anchor::TopRight => "top-right",
            Anchor::MiddleLeft => "middle-left",
            Anchor::MiddleRight => "middle-right",
            Anchor::BottomLeft => "bottom-left",
            Anchor::BottomCenter => "bottom-center",
            Anchor::BottomRight => "bottom-right",
        }
    }

    fn from_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == s)
    }

    fn home(self, win: (f64, f64, f64, f64), w: f64, h: f64, margin: f64) -> (f64, f64) {
        let (bx, by, bw, bh) = win;
        let x = match self {
            Anchor::TopLeft | Anchor::MiddleLeft | Anchor::BottomLeft => bx + margin,
            Anchor::TopCenter | Anchor::BottomCenter => bx + (bw - w) / 2.0,
            Anchor::TopRight | Anchor::MiddleRight | Anchor::BottomRight => bx + bw - w - margin,
        };
        let y = match self {
            Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => by + margin + 36.0,
            Anchor::MiddleLeft | Anchor::MiddleRight => by + (bh - h) / 2.0,
            Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => {
                by + bh - h - margin - 12.0
            }
        };
        (x, y)
    }
}

#[derive(Clone, Copy, Debug)]
struct PillSpot {
    anchor: Anchor,
    dx: f64,
    dy: f64,
}

impl Default for PillSpot {
    fn default() -> Self {
        Self {
            anchor: Anchor::TopRight,
            dx: 0.0,
            dy: 0.0,
        }
    }
}

struct OverlayState {
    panel_open: AtomicBool,
    standalone_open: AtomicBool,
    free_float: AtomicBool,
    picking_point: AtomicBool,
    dragging: AtomicBool,
    overlay_focused: AtomicBool,
    last_target: Mutex<Option<WindowInfo>>,
    pill_w: Mutex<f64>,
    panel_h: Mutex<f64>,
    spots: Mutex<HashMap<String, PillSpot>>,
    free_pos: Mutex<Option<(f64, f64)>>,
    drag_origin_rect: Mutex<Option<(i32, i32, i32, i32)>>,
}

impl Default for OverlayState {
    fn default() -> Self {
        let store = Store::open().ok();
        let free_float = store
            .as_ref()
            .and_then(|s| s.get_setting("free_float").ok().flatten())
            .is_some_and(|v| v == "true");
        let free_pos = store
            .as_ref()
            .and_then(|s| s.get_setting("free_pill_pos").ok().flatten())
            .and_then(|raw| {
                let (xs, ys) = raw.split_once(',')?;
                let x = xs.trim().parse::<f64>().ok()?;
                let y = ys.trim().parse::<f64>().ok()?;
                (x.is_finite() && y.is_finite()).then_some((x, y))
            });
        Self {
            panel_open: AtomicBool::new(false),
            standalone_open: AtomicBool::new(false),
            free_float: AtomicBool::new(free_float),
            picking_point: AtomicBool::new(false),
            dragging: AtomicBool::new(false),
            overlay_focused: AtomicBool::new(false),
            last_target: Mutex::new(None),
            pill_w: Mutex::new(PILL_DEFAULT_W),
            panel_h: Mutex::new(PANEL_DEFAULT_H),
            spots: Mutex::new(HashMap::new()),
            free_pos: Mutex::new(free_pos),
            drag_origin_rect: Mutex::new(None),
        }
    }
}

struct FreeFloatTrayItem(tauri::menu::CheckMenuItem<tauri::Wry>);
struct PauseTrayItem(tauri::menu::CheckMenuItem<tauri::Wry>);

fn spot_key(app: TargetApp) -> &'static str {
    match app {
        TargetApp::Antigravity => "antigravity",
        TargetApp::Codex => "codex",
        TargetApp::VscodeAntigravity | TargetApp::VscodeCodex => "vscode",
    }
}

fn load_spot(state: &OverlayState, app: TargetApp) -> PillSpot {
    let key = spot_key(app);
    if let Ok(map) = state.spots.lock() {
        if let Some(s) = map.get(key) {
            return *s;
        }
    }
    let loaded = Store::open()
        .ok()
        .and_then(|s| s.get_setting(&format!("pill_spot:{key}")).ok().flatten())
        .and_then(|raw| {
            let mut parts = raw.split(',');
            let anchor = Anchor::from_id(parts.next()?)?;
            let dx = parts.next()?.parse::<f64>().ok()?;
            let dy = parts.next()?.parse::<f64>().ok()?;
            (dx.is_finite() && dy.is_finite()).then_some(PillSpot { anchor, dx, dy })
        })
        .unwrap_or_default();
    if let Ok(mut map) = state.spots.lock() {
        map.insert(key.to_string(), loaded);
    }
    loaded
}

fn save_spot(state: &OverlayState, app: TargetApp, spot: PillSpot) {
    let key = spot_key(app);
    if let Ok(mut map) = state.spots.lock() {
        map.insert(key.to_string(), spot);
    }
    if let Ok(store) = Store::open() {
        let val = format!("{},{:.0},{:.0}", spot.anchor.id(), spot.dx, spot.dy);
        let _ = store.set_setting(&format!("pill_spot:{key}"), &val);
    }
}

fn reset_all_spots(state: &OverlayState) {
    if let Ok(mut map) = state.spots.lock() {
        map.clear();
    }
    if let Ok(mut fp) = state.free_pos.lock() {
        *fp = None;
    }
    if let Ok(store) = Store::open() {
        for key in ["antigravity", "codex", "vscode"] {
            let _ = store.set_setting(&format!("pill_spot:{key}"), "top-right,0,0");
        }
        let _ = store.set_setting("free_pill_pos", "");
    }
}

fn save_free_pos(state: &OverlayState, x: f64, y: f64) {
    if let Ok(mut fp) = state.free_pos.lock() {
        *fp = Some((x, y));
    }
    if let Ok(store) = Store::open() {
        let _ = store.set_setting("free_pill_pos", &format!("{:.0},{:.0}", x, y));
    }
}

fn raw_hwnd(window: &WebviewWindow) -> isize {
    #[cfg(windows)]
    {
        window.hwnd().map(|h| h.0 as isize).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}

fn hide_window_now(window: &WebviewWindow) {
    let hwnd = raw_hwnd(window);
    if !platform::hide_overlay_native(hwnd) {
        let _ = window.hide();
    }
}

fn monitor_work_area(window: &WebviewWindow, cx: f64, cy: f64) -> (f64, f64, f64, f64, f64) {
    let monitors = window.available_monitors().unwrap_or_default();
    let picked = monitors
        .iter()
        .min_by(|a, b| {
            let dist = |m: &tauri::Monitor| {
                let wa = m.work_area();
                let x0 = wa.position.x as f64;
                let y0 = wa.position.y as f64;
                let x1 = x0 + wa.size.width as f64;
                let y1 = y0 + wa.size.height as f64;
                let dx = (x0 - cx).max(0.0).max(cx - x1);
                let dy = (y0 - cy).max(0.0).max(cy - y1);
                dx * dx + dy * dy
            };
            dist(a)
                .partial_cmp(&dist(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .cloned()
        .or_else(|| window.primary_monitor().ok().flatten());

    if let Some(m) = picked {
        let wa = m.work_area();
        (
            wa.position.x as f64,
            wa.position.y as f64,
            wa.size.width as f64,
            wa.size.height as f64,
            m.scale_factor(),
        )
    } else {
        (0.0, 0.0, 1920.0, 1040.0, 1.0)
    }
}

/// Place the floating pill or expanded panel relative to `target` window without stealing focus.
fn place_relative_to_target(
    window: &WebviewWindow,
    state: &OverlayState,
    target: &WindowInfo,
    open: bool,
) -> (i32, i32, i32, i32) {
    let cx = target.x as f64 + target.width as f64 / 2.0;
    let cy = target.y as f64 + target.height as f64 / 2.0;
    let (ax, ay, aw, ah, scale) = monitor_work_area(window, cx, cy);
    let unit = scale.max(1.0);

    let pill_w = state.pill_w.lock().map(|v| *v).unwrap_or(PILL_DEFAULT_W) * unit;
    let pill_h = PILL_H * unit;
    let spot = load_spot(state, target.target_app);
    let win_rect = (
        target.x as f64,
        target.y as f64,
        target.width as f64,
        target.height as f64,
    );
    let (hx, hy) = spot.anchor.home(win_rect, pill_w, pill_h, EDGE_MARGIN * unit);
    let mut px = hx + spot.dx * unit;
    let mut py = hy + spot.dy * unit;

    // Keep pill inside both the target window and the monitor work area.
    let min_x = (target.x as f64 + 6.0 * unit).max(ax + 6.0 * unit);
    let max_x = ((target.x + target.width) as f64 - pill_w - 6.0 * unit)
        .min(ax + aw - pill_w - 6.0 * unit)
        .max(min_x);
    let min_y = (target.y as f64 + 6.0 * unit).max(ay + 6.0 * unit);
    let max_y = ((target.y + target.height) as f64 - pill_h - 6.0 * unit)
        .min(ay + ah - pill_h - 6.0 * unit)
        .max(min_y);
    px = px.clamp(min_x, max_x);
    py = py.clamp(min_y, max_y);

    let (x, y, w, h) = if !open {
        let pad = PILL_PAD * unit;
        (px - pad, py - pad, pill_w + 2.0 * pad, pill_h + 2.0 * pad)
    } else {
        let pad = PANEL_PAD * unit;
        let card_w = PANEL_W * unit;
        let card_h = state
            .panel_h
            .lock()
            .map(|v| *v)
            .unwrap_or(PANEL_DEFAULT_H)
            .clamp(280.0, 760.0)
            * unit;
        // Align panel's right edge with pill's right edge if pill is on the right half, else left edge.
        let mut cx_card = if px + pill_w / 2.0 >= ax + aw / 2.0 {
            px + pill_w - card_w
        } else {
            px
        };
        let mut cy_card = if py + card_h <= ay + ah - 10.0 * unit {
            py
        } else {
            (ay + ah - card_h - 12.0 * unit).max(ay + 12.0 * unit)
        };
        cx_card = cx_card.clamp(ax + 10.0 * unit, (ax + aw - card_w - 10.0 * unit).max(ax + 10.0 * unit));
        cy_card = cy_card.clamp(ay + 10.0 * unit, (ay + ah - card_h - 10.0 * unit).max(ay + 10.0 * unit));
        (
            cx_card - pad,
            cy_card - pad,
            card_w + 2.0 * pad,
            card_h + 2.0 * pad,
        )
    };

    let rect = (
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    );
    let hwnd = raw_hwnd(window);
    if !platform::place_overlay_noactivate(hwnd, rect.0, rect.1, rect.2, rect.3) {
        let _ = window.set_size(tauri::PhysicalSize::new(rect.2 as u32, rect.3 as u32));
        let _ = window.set_position(tauri::PhysicalPosition::new(rect.0, rect.1));
        let _ = window.show();
    }
    rect
}

/// Place the pill or expanded panel freely anywhere on screen (does not attach to or hide with target apps).
fn place_free(window: &WebviewWindow, state: &OverlayState, open: bool) -> (i32, i32, i32, i32) {
    let saved = state.free_pos.lock().ok().and_then(|v| *v);
    let (probe_x, probe_y) = saved.unwrap_or((0.0, 0.0));
    let (ax, ay, aw, ah, scale) = monitor_work_area(window, probe_x, probe_y);
    let unit = scale.max(1.0);
    let pill_w = state.pill_w.lock().map(|v| *v).unwrap_or(PILL_DEFAULT_W) * unit;
    let pill_h = PILL_H * unit;

    let (raw_px, raw_py) = saved.unwrap_or((ax + aw - pill_w - 28.0 * unit, ay + 48.0 * unit));
    let px = raw_px.clamp(ax + 6.0 * unit, (ax + aw - pill_w - 6.0 * unit).max(ax + 6.0 * unit));
    let py = raw_py.clamp(ay + 6.0 * unit, (ay + ah - pill_h - 6.0 * unit).max(ay + 6.0 * unit));

    let (x, y, w, h) = if !open {
        let pad = PILL_PAD * unit;
        (px - pad, py - pad, pill_w + 2.0 * pad, pill_h + 2.0 * pad)
    } else {
        let pad = PANEL_PAD * unit;
        let card_w = PANEL_W * unit;
        let card_h = state
            .panel_h
            .lock()
            .map(|v| *v)
            .unwrap_or(PANEL_DEFAULT_H)
            .clamp(280.0, 760.0)
            * unit;
        let mut cx_card = if px + pill_w / 2.0 >= ax + aw / 2.0 {
            px + pill_w - card_w
        } else {
            px
        };
        let mut cy_card = if py + card_h <= ay + ah - 10.0 * unit {
            py
        } else {
            (ay + ah - card_h - 12.0 * unit).max(ay + 12.0 * unit)
        };
        cx_card = cx_card.clamp(ax + 10.0 * unit, (ax + aw - card_w - 10.0 * unit).max(ax + 10.0 * unit));
        cy_card = cy_card.clamp(ay + 10.0 * unit, (ay + ah - card_h - 10.0 * unit).max(ay + 10.0 * unit));
        (
            cx_card - pad,
            cy_card - pad,
            card_w + 2.0 * pad,
            card_h + 2.0 * pad,
        )
    };

    let rect = (
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    );
    let hwnd = raw_hwnd(window);
    if !platform::place_overlay_noactivate(hwnd, rect.0, rect.1, rect.2, rect.3) {
        let _ = window.set_size(tauri::PhysicalSize::new(rect.2 as u32, rect.3 as u32));
        let _ = window.set_position(tauri::PhysicalPosition::new(rect.0, rect.1));
        let _ = window.show();
    }
    rect
}

/// Place the panel in standalone mode (opened from the system tray when no target window is focused).
fn place_standalone(window: &WebviewWindow, state: &OverlayState) {
    let (ax, ay, aw, ah, scale) = monitor_work_area(window, 0.0, 0.0);
    let unit = scale.max(1.0);
    let pad = PANEL_PAD * unit;
    let card_w = PANEL_W * unit;
    let card_h = state
        .panel_h
        .lock()
        .map(|v| *v)
        .unwrap_or(PANEL_DEFAULT_H)
        .clamp(320.0, 760.0)
        * unit;
    let x = ax + aw - card_w - 24.0 * unit - pad;
    let y = (ay + ah - card_h - 24.0 * unit - pad).max(ay + 12.0 * unit);
    let w = card_w + 2.0 * pad;
    let h = card_h + 2.0 * pad;
    let hwnd = raw_hwnd(window);
    if !platform::place_overlay_noactivate(
        hwnd,
        x.round() as i32,
        y.round() as i32,
        w.round() as i32,
        h.round() as i32,
    ) {
        let _ = window.set_size(tauri::PhysicalSize::new(w.round() as u32, h.round() as u32));
        let _ = window.set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32));
        let _ = window.show();
    }
    let _ = window.set_focus();
}

#[derive(Serialize)]
struct DashboardState {
    active_window: Option<WindowInfo>,
    windows: Vec<WindowInfo>,
    schedules: Vec<Schedule>,
    logs: Vec<RunLog>,
    calibrated_points: HashMap<String, CalibratedPoint>,
    scheduler_paused: bool,
    autostart: bool,
    free_float: bool,
    theme: String,
    default_prompt: String,
    standalone: bool,
}

#[tauri::command]
async fn get_dashboard_state(app: tauri::AppHandle) -> Result<DashboardState, String> {
    let last = app
        .state::<OverlayState>()
        .last_target
        .lock()
        .ok()
        .and_then(|v| v.clone());
    let standalone = app
        .state::<OverlayState>()
        .standalone_open
        .load(Ordering::Relaxed);
    let free_float = app
        .state::<OverlayState>()
        .free_float
        .load(Ordering::Relaxed);

    tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        let windows = platform::list_target_windows();
        let active_window = platform::active_target_window()
            .or(last)
            .or_else(|| windows.first().cloned());
        let schedules = store.list_schedules(false).map_err(|e| format!("{e:#}"))?;
        let logs = store.list_run_logs(25).map_err(|e| format!("{e:#}"))?;
        let mut calibrated_points = HashMap::new();
        for target in TargetApp::ALL {
            if let Ok(Some(pt)) = store.load_target_point(target) {
                calibrated_points.insert(target.as_str().to_string(), pt);
            }
        }
        let theme = store
            .get_setting("ui_theme")
            .ok()
            .flatten()
            .unwrap_or_else(|| "light".into());
        Ok(DashboardState {
            active_window,
            windows,
            schedules,
            logs,
            calibrated_points,
            scheduler_paused: store.scheduler_paused(),
            autostart: platform::login_item_enabled(),
            free_float,
            theme,
            default_prompt: store.default_prompt(),
            standalone,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_agy_quota() -> Result<AgyQuotaSnapshot, String> {
    tauri::async_runtime::spawn_blocking(quota::read_agy_quota)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_codex_quota() -> Result<CodexQuotaSnapshot, String> {
    tauri::async_runtime::spawn_blocking(quota::read_codex_quota)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn preview_cron(expr: String) -> Result<Vec<String>, String> {
    let times = cron_expr::preview_next(&expr, 3).map_err(|e| format!("{e:#}"))?;
    Ok(times
        .into_iter()
        .map(|dt| dt.with_timezone(&Local).format("%m-%d %H:%M:%S").to_string())
        .collect())
}

#[tauri::command]
async fn create_schedule(
    app: tauri::AppHandle,
    req: CreateScheduleRequest,
) -> Result<Schedule, String> {
    let created = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        scheduler::create_schedule(&store, req).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("schedules-updated", ());
    Ok(created)
}

#[tauri::command]
async fn cancel_schedule(app: tauri::AppHandle, id: String) -> Result<bool, String> {
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        store.cancel_schedule(&id).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("schedules-updated", ());
    Ok(ok)
}

#[tauri::command]
async fn delete_schedule(app: tauri::AppHandle, id: String) -> Result<bool, String> {
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        store.delete_schedule(&id).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("schedules-updated", ());
    Ok(ok)
}

#[tauri::command]
async fn toggle_pause_schedule(
    app: tauri::AppHandle,
    id: String,
    paused: bool,
) -> Result<bool, String> {
    let ok = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        store.set_paused(&id, paused).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("schedules-updated", ());
    Ok(ok)
}

#[derive(Serialize)]
struct TriggerResultDto {
    success: bool,
    action_taken: String,
    detail: String,
}

#[tauri::command]
async fn trigger_schedule_now(
    app: tauri::AppHandle,
    window: WebviewWindow,
    id: String,
    dry_run: bool,
) -> Result<TriggerResultDto, String> {
    let state = app.state::<OverlayState>();
    if !dry_run {
        // Step aside cleanly so our overlay never blocks the simulated click.
        state.panel_open.store(false, Ordering::SeqCst);
        state.standalone_open.store(false, Ordering::SeqCst);
        hide_window_now(&window);
    }
    let res = tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        scheduler::trigger_now(&store, &id, dry_run).map_err(|e| format!("{e:#}"))
    })
    .await;
    if !dry_run {
        if state.free_float.load(Ordering::Relaxed) {
            place_free(&window, &state, false);
        }
        let _ = app.emit("panel-closed-by-blur", ());
    }
    let _ = app.emit("schedules-updated", ());
    let res = res.map_err(|e| e.to_string())??;
    Ok(TriggerResultDto {
        success: res.success,
        action_taken: res.action_taken,
        detail: res.detail,
    })
}

#[derive(Serialize)]
struct PickPointResponse {
    canceled: bool,
    point: Option<CalibratedPoint>,
    window_title: Option<String>,
    message: String,
}

#[tauri::command]
async fn pick_target_point(
    app: tauri::AppHandle,
    window: WebviewWindow,
    target_app: TargetApp,
    hwnd: i64,
) -> Result<PickPointResponse, String> {
    let state = app.state::<OverlayState>();
    state.picking_point.store(true, Ordering::SeqCst);
    hide_window_now(&window);

    let picked = tauri::async_runtime::spawn_blocking(move || platform::wait_for_user_click(20))
        .await
        .map_err(|e| e.to_string())
        .and_then(|result| result.map_err(|e| format!("{e:#}")));

    state.picking_point.store(false, Ordering::SeqCst);

    let response = match picked {
        Err(message) => PickPointResponse {
            canceled: true,
            point: None,
            window_title: None,
            message: format!("拾取失败 {message}"),
        },
        Ok(None) => PickPointResponse {
            canceled: true,
            point: None,
            window_title: None,
            message: "已取消坐标拾取（按 ESC 或超时）".into(),
        },
        Ok(Some(res)) => {
            if let Some(win) = res.window.filter(|win| {
                win.hwnd == hwnd && (win.target_app == target_app
                    || (target_app.is_vscode() && win.target_app.is_vscode()))
            }) {
                let pt = CalibratedPoint::from_window_click(
                    res.screen_x,
                    res.screen_y,
                    win.x,
                    win.y,
                    win.width,
                    win.height,
                    win.dpi_scale(),
                    Some(format!("{} 目标点", target_app.display_name())),
                );
                if let Ok(store) = Store::open() {
                    let _ = store.save_target_point(target_app, Some(&pt));
                }
                if let Ok(mut last) = state.last_target.lock() {
                    let mut updated = win.clone();
                    updated.target_app = target_app;
                    *last = Some(updated);
                }
                PickPointResponse {
                    canceled: false,
                    point: Some(pt),
                    window_title: Some(win.title.clone()),
                    message: format!(
                        "已标定 {} 窗口相对坐标（{}）",
                        target_app.display_name(),
                        win.title
                    ),
                }
            } else {
                PickPointResponse {
                    canceled: true,
                    point: None,
                    window_title: None,
                    message: "请在当前选定的目标窗口内拾取坐标".into(),
                }
            }
        }
    };

    // Reopen panel smoothly after picking.
    state.panel_open.store(true, Ordering::SeqCst);
    if state.free_float.load(Ordering::Relaxed) {
        place_free(&window, &state, true);
    } else {
        let target = state.last_target.lock().ok().and_then(|v| v.clone());
        if let Some(t) = target {
            place_relative_to_target(&window, &state, &t, true);
        } else {
            place_standalone(&window, &state);
        }
    }
    let _ = window.set_focus();
    let _ = app.emit("schedules-updated", ());
    Ok(response)
}

#[tauri::command]
async fn clear_target_point(app: tauri::AppHandle, target_app: TargetApp) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        store
            .save_target_point(target_app, None)
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())??;
    let _ = app.emit("schedules-updated", ());
    Ok(())
}

#[tauri::command]
async fn inspect_target_ui(hwnd: i64) -> Result<UiInspectReport, String> {
    tauri::async_runtime::spawn_blocking(move || platform::inspect_window_ui(hwnd))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn set_panel_open(
    app: tauri::AppHandle,
    window: WebviewWindow,
    open: bool,
    height: Option<f64>,
) -> Result<(), String> {
    let state = app.state::<OverlayState>();
    if let Some(h) = height {
        if h.is_finite() && h >= 240.0 {
            if let Ok(mut ph) = state.panel_h.lock() {
                *ph = h.clamp(280.0, 760.0);
            }
        }
    }
    state.panel_open.store(open, Ordering::SeqCst);
    if !open {
        state.standalone_open.store(false, Ordering::SeqCst);
    }
    if state.free_float.load(Ordering::Relaxed) {
        place_free(&window, &state, open);
        if open {
            let _ = window.set_focus();
        }
        return Ok(());
    }
    let target = platform::active_target_window()
        .or_else(|| state.last_target.lock().ok().and_then(|v| v.clone()));
    if let Some(t) = target {
        place_relative_to_target(&window, &state, &t, open);
        if open {
            let _ = window.set_focus();
        }
    } else if open {
        state.standalone_open.store(true, Ordering::SeqCst);
        place_standalone(&window, &state);
    } else {
        hide_window_now(&window);
    }
    Ok(())
}

#[tauri::command]
fn resize_panel(app: tauri::AppHandle, window: WebviewWindow, height: f64) {
    if !height.is_finite() || height < 220.0 {
        return;
    }
    let state = app.state::<OverlayState>();
    if let Ok(mut ph) = state.panel_h.lock() {
        *ph = height.clamp(280.0, 760.0);
    }
    if !state.panel_open.load(Ordering::Relaxed) {
        return;
    }
    if state.free_float.load(Ordering::Relaxed) {
        place_free(&window, &state, true);
    } else if state.standalone_open.load(Ordering::Relaxed) {
        place_standalone(&window, &state);
    } else if let Some(t) = state.last_target.lock().ok().and_then(|v| v.clone()) {
        place_relative_to_target(&window, &state, &t, true);
    }
}

#[tauri::command]
fn resize_pill(app: tauri::AppHandle, window: WebviewWindow, width: f64) {
    if !width.is_finite() {
        return;
    }
    let state = app.state::<OverlayState>();
    let clamped = width.clamp(116.0, 320.0);
    if let Ok(mut pw) = state.pill_w.lock() {
        if (*pw - clamped).abs() < 2.0 {
            return;
        }
        *pw = clamped;
    }
    if !state.panel_open.load(Ordering::Relaxed) && !state.dragging.load(Ordering::Relaxed) {
        if state.free_float.load(Ordering::Relaxed) {
            place_free(&window, &state, false);
        } else if let Some(t) = state.last_target.lock().ok().and_then(|v| v.clone()) {
            place_relative_to_target(&window, &state, &t, false);
        }
    }
}

#[tauri::command]
fn drag_pill_start(app: tauri::AppHandle, window: WebviewWindow) {
    let state = app.state::<OverlayState>();
    state.dragging.store(true, Ordering::SeqCst);
    let rect = if state.free_float.load(Ordering::Relaxed) {
        Some(place_free(&window, &state, false))
    } else {
        state
            .last_target
            .lock()
            .ok()
            .and_then(|v| v.clone())
            .map(|t| place_relative_to_target(&window, &state, &t, false))
    };
    if let Ok(mut origin) = state.drag_origin_rect.lock() {
        *origin = rect;
    };
}

#[tauri::command]
fn drag_pill_move(app: tauri::AppHandle, window: WebviewWindow, dx_css: f64, dy_css: f64) {
    let state = app.state::<OverlayState>();
    let Some((ox, oy, ow, oh)) = state.drag_origin_rect.lock().ok().and_then(|v| *v) else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let nx = ox + (dx_css * scale).round() as i32;
    let ny = oy + (dy_css * scale).round() as i32;
    let hwnd = raw_hwnd(&window);
    platform::set_window_bounds(hwnd, nx, ny, ow, oh);
}

#[tauri::command]
fn drag_pill_end(app: tauri::AppHandle, window: WebviewWindow, dx_css: f64, dy_css: f64) {
    let state = app.state::<OverlayState>();
    let origin = state.drag_origin_rect.lock().ok().and_then(|mut v| v.take());
    if state.free_float.load(Ordering::Relaxed) {
        if let Some((ox, oy, _ow, _oh)) = origin {
            let scale = window.scale_factor().unwrap_or(1.0).max(1.0);
            let pad = PILL_PAD * scale;
            let final_px = (ox as f64 + dx_css * scale) + pad;
            let final_py = (oy as f64 + dy_css * scale) + pad;
            save_free_pos(&state, final_px, final_py);
            place_free(&window, &state, false);
        }
        state.dragging.store(false, Ordering::SeqCst);
        return;
    }

    let target = state.last_target.lock().ok().and_then(|v| v.clone());
    if let (Some((ox, oy, ow, oh)), Some(t)) = (origin, target) {
        let scale = window.scale_factor().unwrap_or(1.0).max(1.0);
        let pad = PILL_PAD * scale;
        let final_px = (ox as f64 + dx_css * scale) + pad;
        let final_py = (oy as f64 + dy_css * scale) + pad;
        let pill_w = (ow as f64 - 2.0 * pad).max(100.0);
        let pill_h = (oh as f64 - 2.0 * pad).max(30.0);
        let win_rect = (t.x as f64, t.y as f64, t.width as f64, t.height as f64);

        // Snap to nearest of the 8 anchors and save logical offset.
        let best_anchor = Anchor::ALL
            .into_iter()
            .min_by(|a, b| {
                let (ax, ay) = a.home(win_rect, pill_w, pill_h, EDGE_MARGIN * scale);
                let (bx, by) = b.home(win_rect, pill_w, pill_h, EDGE_MARGIN * scale);
                let da = (final_px - ax).hypot(final_py - ay);
                let db = (final_px - bx).hypot(final_py - by);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(Anchor::TopRight);
        let (hx, hy) = best_anchor.home(win_rect, pill_w, pill_h, EDGE_MARGIN * scale);
        let spot = PillSpot {
            anchor: best_anchor,
            dx: (final_px - hx) / scale,
            dy: (final_py - hy) / scale,
        };
        save_spot(&state, t.target_app, spot);
        place_relative_to_target(&window, &state, &t, false);
    }
    state.dragging.store(false, Ordering::SeqCst);
}

fn apply_free_float_mode(app: &tauri::AppHandle, enabled: bool) {
    let state = app.state::<OverlayState>();
    state.free_float.store(enabled, Ordering::SeqCst);
    if let Ok(store) = Store::open() {
        let _ = store.set_setting("free_float", if enabled { "true" } else { "false" });
    }
    if let Some(tray_item) = app.try_state::<FreeFloatTrayItem>() {
        let _ = tray_item.0.set_checked(enabled);
    }
    if let Some(window) = app.get_webview_window("main") {
        let open = state.panel_open.load(Ordering::Relaxed);
        if enabled {
            place_free(&window, &state, open);
        } else if let Some(active) = platform::active_target_window() {
            place_relative_to_target(&window, &state, &active, open);
        } else if !open {
            hide_window_now(&window);
        }
    }
    let _ = app.emit("schedules-updated", ());
}

#[tauri::command]
fn set_free_float(app: tauri::AppHandle, enabled: bool) {
    apply_free_float_mode(&app, enabled);
}

#[tauri::command]
async fn set_app_setting(app: tauri::AppHandle, key: String, value: String) -> Result<(), String> {
    let pause = (key == "scheduler_paused").then_some(value == "true");
    tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open().map_err(|e| format!("{e:#}"))?;
        match key.as_str() {
            "autostart" => {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                platform::set_login_item(value == "true", &exe).map_err(|e| format!("{e:#}"))?;
            }
            "ui_theme" | "default_prompt" | "scheduler_paused" => {
                store.set_setting(&key, &value).map_err(|e| format!("{e:#}"))?;
            }
            _ => return Err(format!("未知设置项: {key}")),
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(paused) = pause {
        let _ = app.state::<PauseTrayItem>().0.set_checked(paused);
    }
    let _ = app.emit("schedules-updated", ());
    Ok(())
}

fn start_scheduler_loop(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let Ok(store) = Store::open() else {
            return;
        };
        let mut sched = Scheduler::new(store, false);
        loop {
            match sched.tick() {
                Ok(n) if n > 0 => {
                    let _ = app.emit("schedules-updated", ());
                }
                Err(e) => eprintln!("[scheduler] {e:#}"),
                _ => {}
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn start_window_follower(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_rect: Option<(i64, i32, i32, i32, i32)> = None;
        let mut fast_until = Instant::now();
        let mut away_since: Option<Instant> = None;

        loop {
            let now = Instant::now();
            let state = app.state::<OverlayState>();
            let Some(window) = app.get_webview_window("main") else {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };

            let visible = window.is_visible().unwrap_or(false);
            let sleep_ms = if now < fast_until {
                33
            } else if visible {
                80
            } else {
                160
            };
            std::thread::sleep(Duration::from_millis(sleep_ms));

            if state.dragging.load(Ordering::Relaxed)
                || state.picking_point.load(Ordering::Relaxed)
            {
                last_rect = None;
                continue;
            }

            if state.standalone_open.load(Ordering::Relaxed) {
                last_rect = None;
                continue;
            }

            let own_hwnd = raw_hwnd(&window);
            let own_fg = state.overlay_focused.load(Ordering::Relaxed)
                || platform::is_own_window_foreground(own_hwnd);

            // Free-floating mode: always stays visible at its screen position and never hides
            // when switching to other apps, while still passively tracking active target windows.
            if state.free_float.load(Ordering::Relaxed) {
                last_rect = None;
                if let Some(active) = platform::active_target_window() {
                    let changed = state
                        .last_target
                        .lock()
                        .ok()
                        .is_none_or(|lt| lt.as_ref().map(|w| w.hwnd) != Some(active.hwnd));
                    if let Ok(mut lt) = state.last_target.lock() {
                        *lt = Some(active.clone());
                    }
                    if changed {
                        let _ = app.emit("target-window-changed", &active);
                    }
                }
                if state.panel_open.load(Ordering::Relaxed) {
                    if visible && !own_fg {
                        let since = *away_since.get_or_insert(now);
                        if since.elapsed() >= Duration::from_millis(320) {
                            state.panel_open.store(false, Ordering::SeqCst);
                            place_free(&window, &state, false);
                            let _ = app.emit("panel-closed-by-blur", ());
                            away_since = None;
                        }
                    } else {
                        away_since = None;
                    }
                } else {
                    away_since = None;
                    if !visible {
                        place_free(&window, &state, false);
                    }
                }
                continue;
            }

            if state.panel_open.load(Ordering::Relaxed) {
                last_rect = None;
                if let Some(active) = platform::active_target_window() {
                    away_since = None;
                    if let Ok(mut lt) = state.last_target.lock() {
                        *lt = Some(active.clone());
                    }
                    if !visible {
                        place_relative_to_target(&window, &state, &active, true);
                    }
                } else if visible && !own_fg {
                    let since = *away_since.get_or_insert(now);
                    if since.elapsed() >= Duration::from_millis(320) {
                        state.panel_open.store(false, Ordering::SeqCst);
                        hide_window_now(&window);
                        let _ = app.emit("panel-closed-by-blur", ());
                        away_since = None;
                    }
                } else {
                    away_since = None;
                }
                continue;
            }

            away_since = None;
            if let Some(active) = platform::active_target_window() {
                let rect_key = (active.hwnd, active.x, active.y, active.width, active.height);
                let changed_window = state
                    .last_target
                    .lock()
                    .ok()
                    .is_none_or(|lt| lt.as_ref().map(|w| w.hwnd) != Some(active.hwnd));
                if let Ok(mut lt) = state.last_target.lock() {
                    *lt = Some(active.clone());
                }
                if visible && last_rect == Some(rect_key) && !changed_window {
                    continue;
                }
                if last_rect.is_some() {
                    fast_until = Instant::now() + Duration::from_millis(1200);
                }
                last_rect = Some(rect_key);
                place_relative_to_target(&window, &state, &active, false);
                let _ = app.emit("target-window-changed", &active);
            } else if visible && !own_fg {
                last_rect = None;
                hide_window_now(&window);
            } else if !visible {
                last_rect = None;
            }
        }
    });
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let open_item = MenuItemBuilder::with_id("open", "打开 AutoResume 面板").build(app)?;
    let free_checked = app
        .state::<OverlayState>()
        .free_float
        .load(Ordering::Relaxed);
    let free_item = CheckMenuItemBuilder::with_id("free_float", "屏幕自由悬浮（不依附隐藏）")
        .checked(free_checked)
        .build(app)?;
    app.manage(FreeFloatTrayItem(free_item.clone()));
    let pause_checked = Store::open().ok().is_some_and(|s| s.scheduler_paused());
    let pause_item = CheckMenuItemBuilder::with_id("pause", "暂停所有自动恢复")
        .checked(pause_checked)
        .build(app)?;
    app.manage(PauseTrayItem(pause_item.clone()));
    let autostart_item = CheckMenuItemBuilder::with_id("autostart", "开机自动启动")
        .checked(platform::login_item_enabled())
        .build(app)?;
    let reset_pos = MenuItemBuilder::with_id("reset_pos", "重置悬浮按钮位置").build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "退出").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&open_item)
        .item(&PredefinedMenuItem::separator(app)?)
        .item(&free_item)
        .item(&pause_item)
        .item(&autostart_item)
        .item(&reset_pos)
        .item(&PredefinedMenuItem::separator(app)?)
        .item(&quit_item)
        .build()?;

    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    let pause_item_clone = pause_item.clone();
    let autostart_item_clone = autostart_item.clone();

    TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip("AutoResume · Antigravity / Codex / VS Code")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let state = app.state::<OverlayState>();
                    state.panel_open.store(true, Ordering::SeqCst);
                    state.standalone_open.store(true, Ordering::SeqCst);
                    place_standalone(&window, &state);
                    let _ = app.emit("open-standalone-panel", ());
                }
            }
        })
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => {
                if let Some(window) = app.get_webview_window("main") {
                    let state = app.state::<OverlayState>();
                    state.panel_open.store(true, Ordering::SeqCst);
                    if state.free_float.load(Ordering::Relaxed) {
                        place_free(&window, &state, true);
                        let _ = window.set_focus();
                    } else {
                        state.standalone_open.store(true, Ordering::SeqCst);
                        place_standalone(&window, &state);
                    }
                    let _ = app.emit("open-standalone-panel", ());
                }
            }
            "free_float" => {
                let next = !app.state::<OverlayState>().free_float.load(Ordering::Relaxed);
                apply_free_float_mode(app, next);
            }
            "pause" => {
                if let Ok(store) = Store::open() {
                    let next = !store.scheduler_paused();
                    let _ = store.set_setting("scheduler_paused", if next { "true" } else { "false" });
                    let _ = pause_item_clone.set_checked(next);
                    let _ = app.emit("schedules-updated", ());
                }
            }
            "autostart" => {
                let next = !platform::login_item_enabled();
                if let Ok(exe) = std::env::current_exe() {
                    if platform::set_login_item(next, &exe).is_ok() {
                        let _ = autostart_item_clone.set_checked(next);
                        let _ = app.emit("schedules-updated", ());
                    }
                }
            }
            "reset_pos" => {
                let state = app.state::<OverlayState>();
                reset_all_spots(&state);
                if state.free_float.load(Ordering::Relaxed) {
                    if let Some(window) = app.get_webview_window("main") {
                        place_free(&window, &state, state.panel_open.load(Ordering::Relaxed));
                    }
                }
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

fn main() {
    if !platform::acquire_single_instance() {
        return;
    }

    tauri::Builder::default()
        .manage(OverlayState::default())
        .setup(|app| {
            setup_tray(app)?;
            if let Some(window) = app.get_webview_window("main") {
                let app_handle = app.handle().clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::Focused(focused) = event {
                        let state = app_handle.state::<OverlayState>();
                        state.overlay_focused.store(*focused, Ordering::SeqCst);
                    }
                });
            }
            start_scheduler_loop(app.handle().clone());
            start_window_follower(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            get_agy_quota,
            get_codex_quota,
            preview_cron,
            create_schedule,
            cancel_schedule,
            delete_schedule,
            toggle_pause_schedule,
            trigger_schedule_now,
            pick_target_point,
            clear_target_point,
            inspect_target_ui,
            set_panel_open,
            resize_panel,
            resize_pill,
            drag_pill_start,
            drag_pill_move,
            drag_pill_end,
            set_free_float,
            set_app_setting,
        ])
        .run(tauri::generate_context!())
        .expect("failed to launch AutoResume desktop overlay");
}
