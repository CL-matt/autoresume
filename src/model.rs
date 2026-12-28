use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Supported host applications and IDE extension sidebars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetApp {
    /// Google Antigravity desktop app (`Antigravity.exe`).
    Antigravity,
    /// OpenAI Codex desktop app (`ChatGPT.exe` / `Codex.exe`).
    Codex,
    /// VS Code (`Code.exe`) with the Google Antigravity sidebar webview.
    VscodeAntigravity,
    /// VS Code (`Code.exe`) with the OpenAI Codex sidebar webview.
    VscodeCodex,
}

impl TargetApp {
    pub const ALL: [TargetApp; 4] = [
        TargetApp::Antigravity,
        TargetApp::Codex,
        TargetApp::VscodeAntigravity,
        TargetApp::VscodeCodex,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
            Self::VscodeAntigravity => "vscode_antigravity",
            Self::VscodeCodex => "vscode_codex",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "antigravity" | "agy" => Some(Self::Antigravity),
            "codex" | "chatgpt" => Some(Self::Codex),
            "vscode_antigravity" | "vscode-antigravity" | "vscode_agy" | "vscode-agy" => {
                Some(Self::VscodeAntigravity)
            }
            "vscode_codex" | "vscode-codex" => Some(Self::VscodeCodex),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
            Self::VscodeAntigravity => "VS Code · Antigravity",
            Self::VscodeCodex => "VS Code · Codex",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Antigravity => "AGY",
            Self::Codex => "Codex",
            Self::VscodeAntigravity => "VS·AGY",
            Self::VscodeCodex => "VS·Codex",
        }
    }

    pub fn is_vscode(self) -> bool {
        matches!(self, Self::VscodeAntigravity | Self::VscodeCodex)
    }

    pub fn supports_agy_quota(self) -> bool {
        matches!(self, Self::Antigravity | Self::VscodeAntigravity)
    }

    pub fn supports_codex_quota(self) -> bool {
        matches!(self, Self::Codex | Self::VscodeCodex)
    }

    pub fn default_action(self) -> ResumeAction {
        match self {
            // Codex desktop updated UI exposes a "Resume task" button after reset.
            Self::Codex => ResumeAction::ClickButton,
            // Antigravity pauses on quota limit; try clicking Retry/Continue first, else send prompt.
            Self::Antigravity => ResumeAction::ClickButtonOrPrompt,
            // VS Code sidebar extensions expect sending "继续" into the sidebar webview composer.
            Self::VscodeAntigravity | Self::VscodeCodex => ResumeAction::SendPrompt,
        }
    }

    pub fn default_button_keywords(self) -> Vec<String> {
        match self {
            Self::Codex => vec![
                "Resume task".into(),
                "Resume".into(),
                "继续任务".into(),
                "Continue task".into(),
            ],
            Self::Antigravity => vec![
                "Retry".into(),
                "Try again".into(),
                "Continue".into(),
                "重试".into(),
                "继续".into(),
            ],
            Self::VscodeCodex => vec![
                "Resume task".into(),
                "Resume".into(),
                "Try again".into(),
                "继续任务".into(),
            ],
            Self::VscodeAntigravity => vec![
                "Retry".into(),
                "Try again".into(),
                "Continue".into(),
                "重试".into(),
            ],
        }
    }

    pub fn default_sidebar_side(self) -> SidebarSide {
        match self {
            Self::VscodeAntigravity => SidebarSide::Auto,
            Self::VscodeCodex => SidebarSide::Right,
            _ => SidebarSide::Auto,
        }
    }
}

impl fmt::Display for TargetApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which VS Code sidebar hosts the target extension webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSide {
    #[default]
    Auto,
    Left,
    Right,
}

impl SidebarSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" | "primary" => Self::Left,
            "right" | "secondary" => Self::Right,
            _ => Self::Auto,
        }
    }
}

/// How the resume action should interact with the target window when due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeAction {
    /// Locate a button via UIA (e.g., Codex "Resume task") or calibrated point and perform a human-like click.
    ClickButton,
    /// Locate the chat composer via UIA (or calibrated point), click to focus, paste prompt, and press Enter.
    SendPrompt,
    /// Try clicking a visible Retry/Resume button first; if none appears, fall back to focusing composer and sending prompt.
    ClickButtonOrPrompt,
}

impl ResumeAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClickButton => "click_button",
            Self::SendPrompt => "send_prompt",
            Self::ClickButtonOrPrompt => "click_button_or_prompt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "click_button" | "click" | "button" => Some(Self::ClickButton),
            "send_prompt" | "prompt" | "type" => Some(Self::SendPrompt),
            "click_button_or_prompt" | "auto" | "hybrid" => Some(Self::ClickButtonOrPrompt),
            _ => None,
        }
    }
}

/// When a schedule should fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    /// One-shot timer after N minutes/seconds (stored as concrete `next_fire_at`).
    Countdown,
    /// One-shot alarm at a specific local wall-clock timestamp.
    At,
    /// Recurring cron expression (5-field standard or 6-field with seconds) evaluated in local time.
    Cron,
    /// Automatically track Antigravity's quota reset time via `agy usage --json`.
    AgyQuotaReset,
    /// Recheck the selected account limit before resuming after a Codex reset.
    CodexQuotaReset,
    /// Silently poll the target window in the background via read-only UIA and click as soon as the button appears.
    WatchButton,
}

impl TriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::At => "at",
            Self::Cron => "cron",
            Self::AgyQuotaReset => "agy_quota_reset",
            Self::CodexQuotaReset => "codex_quota_reset",
            Self::WatchButton => "watch_button",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "countdown" | "in" | "timer" => Some(Self::Countdown),
            "at" | "alarm" => Some(Self::At),
            "cron" => Some(Self::Cron),
            "agy_quota_reset" | "after_reset" | "quota" => Some(Self::AgyQuotaReset),
            "codex_quota_reset" => Some(Self::CodexQuotaReset),
            "watch_button" | "watch" | "listen" => Some(Self::WatchButton),
            _ => None,
        }
    }
}

/// Which Antigravity quota group to watch when `TriggerKind::AgyQuotaReset` is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgyQuotaGroup {
    #[default]
    Gemini,
    ThirdParty,
}

impl AgyQuotaGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::ThirdParty => "third_party",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "third_party" | "3p" | "claude" | "gpt" => Self::ThirdParty,
            _ => Self::Gemini,
        }
    }
}

impl fmt::Display for AgyQuotaGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleState {
    Pending,
    WaitingReset,
    Running,
    Completed,
    Failed,
    Canceled,
    Paused,
}

impl ScheduleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::WaitingReset => "waiting_reset",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Paused => "paused",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" => Self::Pending,
            "waiting_reset" => Self::WaitingReset,
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "canceled" => Self::Canceled,
            "paused" => Self::Paused,
            _ => Self::Failed,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::WaitingReset)
    }
}

/// Anchor corner used to reconstruct a calibrated point even when a window is resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PointAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// A user-calibrated point relative to a target window's visible frame.
/// Stores both normalized ratios `(rx, ry)` and edge-anchored DPI-normalized offsets
/// `(anchor, dx_dip, dy_dip)` so resizing a window keeps sidebar inputs & corner buttons aligned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibratedPoint {
    pub rx: f64,
    pub ry: f64,
    pub anchor: PointAnchor,
    pub dx_dip: f64,
    pub dy_dip: f64,
    /// Optional label describing what was picked (e.g., "Resume task button" or "VS Code Codex input").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl CalibratedPoint {
    /// Build a calibrated point from a physical click `(px, py)` inside a window rectangle
    /// `(left, top, width, height)` at `dpi_scale` (1.0 = 96 DPI).
    pub fn from_window_click(
        px: i32,
        py: i32,
        win_x: i32,
        win_y: i32,
        win_w: i32,
        win_h: i32,
        dpi_scale: f64,
        label: Option<String>,
    ) -> Self {
        let scale = dpi_scale.max(0.5);
        let w = (win_w.max(1)) as f64;
        let h = (win_h.max(1)) as f64;
        let rel_x = (px - win_x) as f64;
        let rel_y = (py - win_y) as f64;
        let rx = (rel_x / w).clamp(0.0, 1.0);
        let ry = (rel_y / h).clamp(0.0, 1.0);
        let anchor = match (rx >= 0.5, ry >= 0.5) {
            (false, false) => PointAnchor::TopLeft,
            (true, false) => PointAnchor::TopRight,
            (false, true) => PointAnchor::BottomLeft,
            (true, true) => PointAnchor::BottomRight,
        };
        let dx_phys = match anchor {
            PointAnchor::TopLeft | PointAnchor::BottomLeft => rel_x,
            PointAnchor::TopRight | PointAnchor::BottomRight => w - rel_x,
        };
        let dy_phys = match anchor {
            PointAnchor::TopLeft | PointAnchor::TopRight => rel_y,
            PointAnchor::BottomLeft | PointAnchor::BottomRight => h - rel_y,
        };
        Self {
            rx,
            ry,
            anchor,
            dx_dip: dx_phys / scale,
            dy_dip: dy_phys / scale,
            label,
        }
    }

    /// Resolve back to physical screen coordinates `(x, y)` for a window's current visible frame.
    pub fn to_screen_point(
        &self,
        win_x: i32,
        win_y: i32,
        win_w: i32,
        win_h: i32,
        dpi_scale: f64,
    ) -> (i32, i32) {
        let scale = dpi_scale.max(0.5);
        let w = win_w.max(1) as f64;
        let h = win_h.max(1) as f64;
        let dx = self.dx_dip * scale;
        let dy = self.dy_dip * scale;
        let x = match self.anchor {
            PointAnchor::TopLeft | PointAnchor::BottomLeft => win_x as f64 + dx,
            PointAnchor::TopRight | PointAnchor::BottomRight => win_x as f64 + w - dx,
        };
        let y = match self.anchor {
            PointAnchor::TopLeft | PointAnchor::TopRight => win_y as f64 + dy,
            PointAnchor::BottomLeft | PointAnchor::BottomRight => win_y as f64 + h - dy,
        };
        let min_x = win_x + 4;
        let max_x = (win_x + win_w - 4).max(min_x);
        let min_y = win_y + 4;
        let max_y = (win_y + win_h - 4).max(min_y);
        (
            (x.round() as i32).clamp(min_x, max_x),
            (y.round() as i32).clamp(min_y, max_y),
        )
    }
}

/// A persisted resume schedule bound to a target app/window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub target_app: TargetApp,
    /// Raw Win32 HWND captured when the user armed the schedule (0 if created from CLI without HWND).
    pub window_hwnd: i64,
    /// Window title at bind time (used to re-find the window if HWND changed or multiple windows exist).
    pub window_title: String,
    /// Optional human note or session label.
    pub session_label: String,
    pub action: ResumeAction,
    pub trigger_kind: TriggerKind,
    /// Cron expression when `trigger_kind == TriggerKind::Cron`.
    pub cron_expr: Option<String>,
    /// Antigravity quota group when `trigger_kind == TriggerKind::AgyQuotaReset`.
    pub agy_quota_group: AgyQuotaGroup,
    /// Metered group key returned by Codex (independent of the UI display name).
    pub codex_limit_id: String,
    pub reset_margin_min: i64,
    /// Next UTC time when this schedule should fire.
    pub next_fire_at: Option<DateTime<Utc>>,
    /// Prompt text to paste and submit for `SendPrompt` / `ClickButtonOrPrompt`.
    pub prompt: String,
    /// Button text keywords for `ClickButton` / `ClickButtonOrPrompt` (case-insensitive substring match).
    pub button_keywords: Vec<String>,
    /// How long to poll UIA waiting for a button to appear once due (seconds).
    pub button_wait_secs: u32,
    /// VS Code sidebar preference.
    pub sidebar_side: SidebarSide,
    /// Optional calibrated window-relative click point (overrides or backs up UIA).
    pub calibrated_point: Option<CalibratedPoint>,
    /// Whether calibrated point takes priority over UIA search.
    pub prefer_calibrated: bool,
    /// Keep the PC awake while waiting for this schedule.
    pub keep_awake: bool,
    /// Allow fallback to sending `prompt` if `ClickButton` cannot find the button.
    pub fallback_to_prompt: bool,
    /// Background polling interval in seconds for `TriggerKind::WatchButton`.
    pub watch_interval_secs: u32,
    /// If true, a `WatchButton` schedule keeps watching after clicking (with cooldown).
    pub watch_continuous: bool,
    /// If true, defer stealing foreground focus until user keyboard/mouse has been idle >= 3s.
    pub watch_idle_guard: bool,
    pub state: ScheduleState,
    pub run_count: u32,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Request payload to create a new schedule (from UI or CLI).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateScheduleRequest {
    pub target_app: TargetApp,
    #[serde(default)]
    pub window_hwnd: i64,
    #[serde(default)]
    pub window_title: String,
    #[serde(default)]
    pub session_label: String,
    pub action: Option<ResumeAction>,
    pub trigger_kind: TriggerKind,
    /// Minutes from now when `trigger_kind == Countdown`.
    pub in_minutes: Option<f64>,
    /// Concrete RFC3339 timestamp when `trigger_kind == At`.
    pub fire_at: Option<DateTime<Utc>>,
    /// Cron expression when `trigger_kind == Cron`.
    pub cron_expr: Option<String>,
    /// Quota group when `trigger_kind == AgyQuotaReset`.
    pub agy_quota_group: Option<AgyQuotaGroup>,
    /// Defaults to the main "codex" group.
    pub codex_limit_id: Option<String>,
    /// Minutes after quota reset before firing (default: 2).
    pub reset_margin_min: Option<i64>,
    pub prompt: Option<String>,
    pub button_keywords: Option<Vec<String>>,
    pub button_wait_secs: Option<u32>,
    pub sidebar_side: Option<SidebarSide>,
    pub calibrated_point: Option<CalibratedPoint>,
    #[serde(default)]
    pub prefer_calibrated: bool,
    #[serde(default = "default_true")]
    pub keep_awake: bool,
    #[serde(default)]
    pub fallback_to_prompt: bool,
    /// Background poll interval in seconds for `WatchButton` (default: 15).
    pub watch_interval_secs: Option<u32>,
    /// Keep watching after clicking (default: false = one-shot).
    #[serde(default)]
    pub watch_continuous: bool,
    /// Wait for user input idle >= 3s before activating background window (default: true).
    #[serde(default = "default_true")]
    pub watch_idle_guard: bool,
}

fn default_true() -> bool {
    true
}

/// Execution history record stored in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunLog {
    pub id: String,
    pub schedule_id: String,
    pub target_app: TargetApp,
    pub window_title: String,
    pub action_taken: String,
    pub success: bool,
    pub detail: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
}

/// Information about a live window discovered on the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: i64,
    pub pid: u32,
    pub process_name: String,
    pub target_app: TargetApp,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
}

impl WindowInfo {
    pub fn dpi_scale(&self) -> f64 {
        (self.dpi.max(96) as f64) / 96.0
    }
}

/// One usage window within a quota group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaBucket {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_fraction: f64,
    pub reset_time: Option<DateTime<Utc>>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuotaGroupStatus<G = AgyQuotaGroup> {
    pub group: G,
    pub name: String,
    pub buckets: Vec<QuotaBucket>,
    /// Whether this group is currently blocked, using the provider's limits.
    pub exhausted: bool,
    /// Reset to wait for before checking this group again.
    pub next_reset_time: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgyQuotaSnapshot {
    pub available: bool,
    pub cli_path: Option<String>,
    pub error: Option<String>,
    pub checked_at: DateTime<Utc>,
    pub groups: Vec<QuotaGroupStatus>,
}

#[derive(Debug, Serialize)]
pub struct CodexQuotaSnapshot {
    pub checked_at: DateTime<Utc>,
    /// None means the server did not report a count. Zero is authoritative.
    pub reset_cards: Option<u64>,
    pub groups: Vec<QuotaGroupStatus<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibrated_point_survives_window_resize() {
        // Click at (1100, 740) in a 1200x800 window at (100, 50), 100% DPI -> bottom-right anchored (dx=200, dy=110)
        let pt = CalibratedPoint::from_window_click(1100, 740, 100, 50, 1200, 800, 1.0, None);
        assert_eq!(pt.anchor, PointAnchor::BottomRight);
        // Window moved to (200, 100) and resized to 1500x900: bottom-right sidebar input should stay 200px from right, 110px from bottom!
        let (sx, sy) = pt.to_screen_point(200, 100, 1500, 900, 1.0);
        assert_eq!(sx, 200 + 1500 - 200);
        assert_eq!(sy, 100 + 900 - 110);
    }

    #[test]
    fn target_app_defaults_match_user_requirements() {
        assert_eq!(TargetApp::Codex.default_action(), ResumeAction::ClickButton);
        assert_eq!(
            TargetApp::Antigravity.default_action(),
            ResumeAction::ClickButtonOrPrompt
        );
        assert_eq!(
            TargetApp::VscodeAntigravity.default_action(),
            ResumeAction::SendPrompt
        );
        assert_eq!(
            TargetApp::VscodeCodex.default_action(),
            ResumeAction::SendPrompt
        );
    }
}
