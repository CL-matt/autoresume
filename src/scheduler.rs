use crate::cron_expr;
use crate::executor::{self, ExecutionOutcome};
use crate::model::{
    AgyQuotaGroup, AgyQuotaSnapshot, CodexQuotaSnapshot, CreateScheduleRequest, QuotaGroupStatus,
    ResumeAction, Schedule, ScheduleState, TriggerKind,
};
use crate::platform::{self, KeepAwake};
use crate::quota;
use crate::store::Store;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Local, Utc};
use uuid::Uuid;

pub const DEFAULT_RESET_MARGIN_MIN: i64 = 2;
pub const DEFAULT_WATCH_INTERVAL_SECS: u32 = 15;
const WATCH_CONTINUOUS_COOLDOWN_SECS: i64 = 60;
const WATCH_IDLE_THRESHOLD_SECS: f64 = 3.0;
const STALE_RUNNING_SECS: i64 = 600;
const KEEP_AWAKE_GRACE_SECS: i64 = 300;

/// Create and persist a new resume schedule from a UI or CLI request.
pub fn create_schedule(store: &Store, req: CreateScheduleRequest) -> Result<Schedule> {
    let now = Utc::now();
    let action = req.action.unwrap_or_else(|| {
        if req.trigger_kind == TriggerKind::WatchButton {
            ResumeAction::ClickButton
        } else {
            req.target_app.default_action()
        }
    });
    let prompt = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| store.default_prompt());
    let button_keywords = req
        .button_keywords
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| req.target_app.default_button_keywords());
    let sidebar_side = req
        .sidebar_side
        .unwrap_or_else(|| req.target_app.default_sidebar_side());
    let agy_quota_group = req.agy_quota_group.unwrap_or(AgyQuotaGroup::Gemini);
    let codex_limit_id = req.codex_limit_id.unwrap_or_else(|| "codex".into());
    let margin = req.reset_margin_min.unwrap_or(DEFAULT_RESET_MARGIN_MIN).clamp(0, 30);
    let watch_interval_secs = req
        .watch_interval_secs
        .unwrap_or(DEFAULT_WATCH_INTERVAL_SECS)
        .clamp(3, 600);

    let (next_fire_at, cron_expr, state, initial_msg) = match req.trigger_kind {
        TriggerKind::Countdown => {
            let mins = req.in_minutes.unwrap_or(0.0);
            if !mins.is_finite() || mins <= 0.0 {
                bail!("倒计时分钟数必须大于 0");
            }
            let secs = (mins * 60.0).round().max(1.0) as i64;
            (Some(now + Duration::seconds(secs)), None, ScheduleState::Pending, None)
        }
        TriggerKind::At => {
            let Some(ts) = req.fire_at else {
                bail!("定时触发必须指定目标时间");
            };
            if ts <= now - Duration::seconds(30) {
                bail!("指定的定时时间已经过去");
            }
            (Some(ts), None, ScheduleState::Pending, None)
        }
        TriggerKind::Cron => {
            let raw = req.cron_expr.as_deref().unwrap_or("").trim();
            let next = cron_expr::next_fire_after(raw, now)?;
            (Some(next), Some(raw.to_string()), ScheduleState::Pending, None)
        }
        TriggerKind::AgyQuotaReset => {
            if !req.target_app.supports_agy_quota() {
                bail!("AGY 额度重置仅适用于 Antigravity 及其 VS Code 侧边栏");
            }
            let snap = quota::read_agy_quota();
            if let Some(gate) = quota::compute_reset_gate(&snap, agy_quota_group, margin) {
                let note = format!(
                    "已读取 AGY 额度重置时间（+{} 分钟缓冲）",
                    margin
                );
                (Some(gate), None, ScheduleState::WaitingReset, Some(note))
            } else {
                let note = snap
                    .error
                    .unwrap_or_else(|| "当前额度未消耗或无重置时间，将持续轮询等待重置点".into());
                (None, None, ScheduleState::WaitingReset, Some(note))
            }
        }
        TriggerKind::CodexQuotaReset => {
            if !req.target_app.supports_codex_quota() {
                bail!("Codex 额度重置仅适用于 Codex 及其 VS Code 侧边栏");
            }
            let snap = quota::read_codex_quota()?;
            let group = snap.groups.iter().find(|g| g.group == codex_limit_id)
                .context("未找到指定的 Codex 额度组，请刷新额度后重试")?;
            let gate = group.next_reset_time
                .and_then(|t| t.checked_add_signed(Duration::minutes(margin)))
                .context("Codex 暂无有效重置时间，可使用静默监听或倒计时")?;
            let note = format!("已读取 {} 额度重置时间（+{margin} 分钟缓冲）", group.name);
            (Some(gate), None, ScheduleState::WaitingReset, Some(note))
        }
        TriggerKind::WatchButton => {
            let mode_label = if req.watch_continuous { "持续监听" } else { "单次命中" };
            let note = format!(
                "后台静默监听中（每 {}s 检测按钮 · {}）",
                watch_interval_secs, mode_label
            );
            (Some(now), None, ScheduleState::Pending, Some(note))
        }
    };

    // Inherit saved app-level calibrated point if caller didn't pass an explicit one.
    let calibrated_point = req
        .calibrated_point
        .or_else(|| store.load_target_point(req.target_app).ok().flatten());

    let schedule = Schedule {
        id: Uuid::new_v4().to_string(),
        target_app: req.target_app,
        window_hwnd: req.window_hwnd,
        window_title: req.window_title,
        session_label: req.session_label,
        action,
        trigger_kind: req.trigger_kind,
        cron_expr,
        agy_quota_group,
        codex_limit_id,
        reset_margin_min: margin,
        next_fire_at,
        prompt,
        button_keywords,
        button_wait_secs: req.button_wait_secs.unwrap_or(45).clamp(3, 300),
        sidebar_side,
        calibrated_point,
        prefer_calibrated: req.prefer_calibrated,
        keep_awake: req.keep_awake,
        fallback_to_prompt: req.fallback_to_prompt,
        watch_interval_secs,
        watch_continuous: req.watch_continuous,
        watch_idle_guard: req.watch_idle_guard,
        state,
        run_count: 0,
        last_run_at: None,
        last_message: initial_msg,
        created_at: now,
        updated_at: now,
    };

    store.insert_schedule(&schedule)?;
    Ok(schedule)
}

/// Trigger an existing schedule immediately (used for "立即执行" / "演练").
///
/// - When `dry_run == true`: read-only probe, never mutates the schedule.
/// - When `dry_run == false`: atomically claims the schedule so the background loop cannot
///   double-fire it, executes once, and then:
///   * One-shot schedules (`Countdown`, `At`, quota resets, non-continuous `WatchButton`):
///     deleted from `schedules` on success (execution record remains in `run_logs`), or marked
///     `Failed` with `next_fire_at = None` on error so it will never re-fire automatically.
///   * Recurring schedules (`Cron`, continuous `WatchButton`): advances `next_fire_at` to the
///     next future slot / cooldown window.
pub fn trigger_now(store: &Store, id_or_prefix: &str, dry_run: bool) -> Result<ExecutionOutcome> {
    let Some(schedule) = store.get_schedule(id_or_prefix)? else {
        bail!("未找到 ID 为 '{id_or_prefix}' 的计划");
    };
    if dry_run {
        return Ok(executor::execute_schedule(&schedule, store, true));
    }
    if schedule.state == ScheduleState::Running {
        bail!("该计划正在执行中，请勿重复触发");
    }
    if schedule.state.is_active() && !store.claim_for_execution(&schedule.id)? {
        bail!("该计划已被后台调度器认领执行，请勿重复触发");
    }

    let res = executor::execute_schedule(&schedule, store, false);
    settle_manual_trigger(store, &schedule, &res)?;
    Ok(res)
}

fn settle_manual_trigger(store: &Store, schedule: &Schedule, res: &ExecutionOutcome) -> Result<()> {
    let is_recurring_cron = schedule.trigger_kind == TriggerKind::Cron;
    let is_continuous_watch =
        schedule.trigger_kind == TriggerKind::WatchButton && schedule.watch_continuous;

    if is_recurring_cron {
        let expr = schedule.cron_expr.as_deref().unwrap_or("");
        match cron_expr::next_fire_after(expr, Utc::now()) {
            Ok(next) => {
                store.complete_execution(
                    &schedule.id,
                    ScheduleState::Pending,
                    Some(next),
                    &res.detail,
                )?;
            }
            Err(e) => {
                store.complete_execution(
                    &schedule.id,
                    ScheduleState::Failed,
                    None,
                    &format!("{}（Cron 下次计算失败: {e:#}）", res.detail),
                )?;
            }
        }
    } else if is_continuous_watch {
        let delay = if res.success {
            WATCH_CONTINUOUS_COOLDOWN_SECS
        } else {
            i64::from(schedule.watch_interval_secs.max(15))
        };
        let next_poll = Utc::now() + Duration::seconds(delay);
        store.complete_execution(
            &schedule.id,
            ScheduleState::Pending,
            Some(next_poll),
            &res.detail,
        )?;
    } else if res.success {
        // One-shot schedule succeeded via immediate execution: remove it from active/pending
        // schedules so it can never be executed a second time (audit trail stays in `run_logs`).
        store.delete_schedule(&schedule.id)?;
    } else {
        // Failed one-shot execution: transition to terminal `Failed` with no next fire time
        // so the scheduler will never silently fire it again later.
        store.complete_execution(
            &schedule.id,
            ScheduleState::Failed,
            None,
            &res.detail,
        )?;
    }
    Ok(())
}

/// At the planned time only a fresh, positive result for the chosen group permits execution.
fn codex_deferral(
    snapshot: Option<&CodexQuotaSnapshot>,
    limit_id: &str,
    margin: i64,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, String)> {
    let group = snapshot.and_then(|s| s.groups.iter().find(|g| g.group == limit_id));
    quota_deferral(group, "Codex", margin, now)
}

fn agy_deferral(
    snapshot: &AgyQuotaSnapshot,
    selected: AgyQuotaGroup,
    margin: i64,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, String)> {
    let group = snapshot.groups.iter().find(|g| {
        snapshot.available && g.group == selected && !g.buckets.is_empty()
    });
    quota_deferral(group, "AGY", margin, now)
}

fn quota_deferral<G>(
    group: Option<&QuotaGroupStatus<G>>,
    provider: &str,
    margin: i64,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, String)> {
    let retry = now + Duration::seconds(90);
    let Some(group) = group else {
        return Some((retry, format!("无法确认 {provider} 额度，90 秒后复查")));
    };
    if !group.exhausted {
        return None;
    }
    let gate = group.next_reset_time
        .and_then(|t| t.checked_add_signed(Duration::minutes(margin)))
        .filter(|t| *t > now);
    Some(match gate {
        Some(at) => (at, format!("{provider} 额度仍受限，已顺延至下次重置")),
        None => (retry, format!("{provider} 额度仍受限，90 秒后复查")),
    })
}

pub struct Scheduler {
    store: Store,
    dry_run: bool,
    keep_awake: Box<dyn KeepAwake>,
    last_quota_poll: Option<DateTime<Utc>>,
}

impl Scheduler {
    pub fn new(store: Store, dry_run: bool) -> Self {
        Self {
            store,
            dry_run,
            keep_awake: platform::keep_awake(),
            last_quota_poll: None,
        }
    }

    pub fn tick(&mut self) -> Result<usize> {
        if !self.dry_run {
            let _ = self.store.recover_stale_running(STALE_RUNNING_SECS);
        }

        if self.store.scheduler_paused() {
            let _ = self.keep_awake.ensure(None);
            return Ok(0);
        }

        let active = self.store.list_schedules(true)?;
        let now = Utc::now();

        // Update keep-awake based on active schedules requesting wake lock.
        if !self.dry_run {
            let awake_until = active
                .iter()
                .filter(|s| s.keep_awake && s.state.is_active())
                .filter_map(|s| {
                    if s.trigger_kind == TriggerKind::WatchButton {
                        Some(now + Duration::seconds(KEEP_AWAKE_GRACE_SECS))
                    } else {
                        s.next_fire_at
                            .map(|t| t + Duration::seconds(KEEP_AWAKE_GRACE_SECS))
                    }
                })
                .max();
            let _ = self.keep_awake.ensure(awake_until);
        }

        // Refresh missing AGY reset timestamps at most once per 90 seconds.
        let needs_quota_refresh = active.iter().any(|s| {
            s.trigger_kind == TriggerKind::AgyQuotaReset
                && s.state == ScheduleState::WaitingReset
                && s.next_fire_at.is_none()
        });
        if needs_quota_refresh
            && self
                .last_quota_poll
                .is_none_or(|t| (now - t).num_seconds() >= 90)
        {
            self.last_quota_poll = Some(now);
            let snap = quota::read_agy_quota();
            for s in &active {
                if s.trigger_kind == TriggerKind::AgyQuotaReset
                    && s.state == ScheduleState::WaitingReset
                    && s.next_fire_at.is_none()
                {
                    if let Some(gate) =
                        quota::compute_reset_gate(&snap, s.agy_quota_group, s.reset_margin_min)
                    {
                        if !self.dry_run {
                            let _ = self.store.update_next_fire_at(
                                &s.id,
                                Some(gate),
                                ScheduleState::WaitingReset,
                                Some("已同步最新 AGY 额度重置时间"),
                            );
                        }
                    }
                }
            }
        }

        let mut handled = 0usize;
        let mut codex_snapshot = None;
        for schedule in active {
            if !schedule.state.is_active() {
                continue;
            }
            let Some(fire_at) = schedule.next_fire_at else {
                continue;
            };
            if fire_at > now {
                continue;
            }
            if self.store.scheduler_paused() {
                break;
            }

            // Silent background button watcher: read-only UIA probe WITHOUT stealing focus!
            if schedule.trigger_kind == TriggerKind::WatchButton {
                handled += self.poll_watch_button(&schedule, now)?;
                continue;
            }

            let deferral = match schedule.trigger_kind {
                TriggerKind::CodexQuotaReset => {
                    let snap = codex_snapshot.get_or_insert_with(|| quota::read_codex_quota().ok());
                    codex_deferral(
                        snap.as_ref(),
                        &schedule.codex_limit_id,
                        schedule.reset_margin_min,
                        Utc::now(),
                    )
                }
                TriggerKind::AgyQuotaReset => agy_deferral(
                    &quota::read_agy_quota(),
                    schedule.agy_quota_group,
                    schedule.reset_margin_min,
                    Utc::now(),
                ),
                _ => None,
            };
            if let Some((next, note)) = deferral {
                if !self.dry_run {
                    self.store.update_next_fire_at(
                        &schedule.id,
                        Some(next),
                        ScheduleState::WaitingReset,
                        Some(&note),
                    )?;
                }
                continue;
            }
            // An action can consume quota. Re-read before the next execution.
            codex_snapshot = None;

            if self.dry_run {
                let res = executor::execute_schedule(&schedule, &self.store, true);
                println!("[dry-run] {}: {}", short_id(&schedule.id), res.detail);
                handled += 1;
                continue;
            }

            if self.store.scheduler_paused() || !self.store.claim_for_execution(&schedule.id)? {
                continue;
            }

            let res = executor::execute_schedule(&schedule, &self.store, false);
            handled += 1;

            if schedule.trigger_kind == TriggerKind::Cron {
                let expr = schedule.cron_expr.as_deref().unwrap_or("");
                match cron_expr::next_fire_after(expr, Utc::now()) {
                    Ok(next) => {
                        let _ = self.store.complete_execution(
                            &schedule.id,
                            ScheduleState::Pending,
                            Some(next),
                            &res.detail,
                        );
                    }
                    Err(e) => {
                        let _ = self.store.complete_execution(
                            &schedule.id,
                            ScheduleState::Failed,
                            None,
                            &format!("{}（Cron 下次计算失败: {e:#}）", res.detail),
                        );
                    }
                }
            } else {
                let final_state = if res.success {
                    ScheduleState::Completed
                } else {
                    ScheduleState::Failed
                };
                let _ = self.store.complete_execution(
                    &schedule.id,
                    final_state,
                    None,
                    &res.detail,
                );
            }
        }

        Ok(handled)
    }

    /// Silently poll the bound window via read-only UI Automation without stealing focus.
    /// Only activates & clicks once a matching button (e.g. Codex "Resume task") actually appears.
    fn poll_watch_button(&self, schedule: &Schedule, now: DateTime<Utc>) -> Result<usize> {
        let interval = Duration::seconds(i64::from(schedule.watch_interval_secs.clamp(3, 600)));
        let Some(win) = platform::resolve_target_window(
            schedule.window_hwnd,
            schedule.target_app,
            &schedule.window_title,
        ) else {
            if !self.dry_run {
                let _ = self.store.update_next_fire_at(
                    &schedule.id,
                    Some(now + interval),
                    ScheduleState::Pending,
                    Some("静默监听：等待目标窗口打开…"),
                );
            }
            return Ok(0);
        };

        if platform::is_window_minimized(win.hwnd) {
            if !self.dry_run {
                let _ = self.store.update_next_fire_at(
                    &schedule.id,
                    Some(now + interval),
                    ScheduleState::Pending,
                    Some("静默监听：目标窗口已最小化，请保持未最小化状态以便后台检测"),
                );
            }
            return Ok(0);
        }

        let keywords = if schedule.button_keywords.is_empty() {
            schedule.target_app.default_button_keywords()
        } else {
            schedule.button_keywords.clone()
        };

        let hit = match platform::find_button(
            win.hwnd,
            &keywords,
            schedule.target_app,
            schedule.sidebar_side,
        ) {
            Ok(Some(h)) => h,
            Ok(None) => {
                if !self.dry_run {
                    let note = format!(
                        "静默监听中（{} 检测未出现按钮）",
                        Local::now().format("%H:%M:%S")
                    );
                    let _ = self.store.update_next_fire_at(
                        &schedule.id,
                        Some(now + interval),
                        ScheduleState::Pending,
                        Some(&note),
                    );
                }
                return Ok(0);
            }
            Err(e) => {
                if !self.dry_run {
                    let note = format!("静默监听 UIA 暂不可用，稍后重试: {e:#}");
                    let _ = self.store.update_next_fire_at(
                        &schedule.id,
                        Some(now + interval),
                        ScheduleState::Pending,
                        Some(&note),
                    );
                }
                return Ok(0);
            }
        };

        // Button appeared! Respect user's active typing/mouse in other apps unless idle >= 3s.
        if !self.dry_run
            && schedule.watch_idle_guard
            && !platform::is_window_foreground(win.hwnd)
            && platform::user_idle_secs().is_some_and(|s| s < WATCH_IDLE_THRESHOLD_SECS)
        {
            let note = format!(
                "已发现按钮 '{}'，等待键鼠空闲 3 秒后自动点击…",
                hit.name
            );
            let _ = self.store.update_next_fire_at(
                &schedule.id,
                Some(now + Duration::seconds(2)),
                ScheduleState::Pending,
                Some(&note),
            );
            return Ok(0);
        }

        if self.dry_run {
            let (tx, ty) = hit.rect.human_target_point();
            println!(
                "[dry-run] 静默监听 {} 命中按钮 '{}' ({},{})",
                short_id(&schedule.id),
                hit.name,
                tx,
                ty
            );
            return Ok(1);
        }

        if self.store.scheduler_paused() || !self.store.claim_for_execution(&schedule.id)? {
            return Ok(0);
        }

        let res = executor::execute_schedule(schedule, &self.store, false);
        if res.success {
            if schedule.watch_continuous {
                let next_poll = Utc::now() + Duration::seconds(WATCH_CONTINUOUS_COOLDOWN_SECS);
                let _ = self.store.complete_execution(
                    &schedule.id,
                    ScheduleState::Pending,
                    Some(next_poll),
                    &format!("{}（持续监听冷却 60s 后继续）", res.detail),
                );
            } else {
                let _ = self.store.complete_execution(
                    &schedule.id,
                    ScheduleState::Completed,
                    None,
                    &res.detail,
                );
            }
        } else {
            // Re-arm on transient failure so watch mode keeps protecting the task.
            let retry_at = Utc::now() + Duration::seconds(i64::from(schedule.watch_interval_secs.max(15)));
            let _ = self.store.complete_execution(
                &schedule.id,
                ScheduleState::Pending,
                Some(retry_at),
                &format!("{}（稍后继续监听）", res.detail),
            );
        }
        Ok(1)
    }
}

pub fn short_id(id: &str) -> &str {
    &id[..id.len().min(8)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn codex_rechecks_only_the_selected_group_and_preserves_margin() {
        let now = Utc::now();
        let reset = now + Duration::hours(2);
        let mut snapshot = CodexQuotaSnapshot {
            checked_at: now,
            reset_cards: Some(5),
            groups: vec![crate::model::QuotaGroupStatus {
                group: "codex".into(),
                name: "Codex".into(),
                buckets: Vec::new(),
                exhausted: true,
                next_reset_time: Some(reset),
            }],
        };
        let retry = now + Duration::seconds(90);
        assert_eq!(codex_deferral(None, "codex", 7, now).unwrap().0, retry);
        assert_eq!(
            codex_deferral(Some(&snapshot), "codex", 7, now).unwrap().0,
            reset + Duration::minutes(7)
        );
        snapshot.groups[0].next_reset_time = None;
        assert_eq!(codex_deferral(Some(&snapshot), "codex", 7, now).unwrap().0, retry);
        snapshot.groups[0].exhausted = false;
        assert_eq!(codex_deferral(Some(&snapshot), "other", 7, now).unwrap().0, retry);
        assert!(codex_deferral(Some(&snapshot), "codex", 7, now).is_none());
    }

    #[test]
    fn agy_waits_for_confirmed_quota_in_the_selected_group() {
        let now = Utc::now();
        let retry = now + Duration::seconds(90);
        let mut snapshot = AgyQuotaSnapshot {
            available: true,
            checked_at: now,
            cli_path: None,
            error: None,
            groups: quota::parse_agy_usage_json(r#"{"command":{"data":{"groups":[
                {"name":"Gemini","buckets":[{"window":"5h","remaining_fraction":0.5}]},
                {"name":"Claude","buckets":[]}
            ]}}}"#).unwrap(),
        };
        let check = |snap: &AgyQuotaSnapshot, group| {
            agy_deferral(snap, group, 3, now).map(|value| value.0)
        };
        assert_eq!(check(&snapshot, AgyQuotaGroup::ThirdParty), Some(retry));
        assert_eq!(check(&snapshot, AgyQuotaGroup::Gemini), None);
        snapshot.available = false;
        assert_eq!(check(&snapshot, AgyQuotaGroup::Gemini), Some(retry));
        snapshot.available = true;
        snapshot.groups[0].exhausted = true;
        assert_eq!(check(&snapshot, AgyQuotaGroup::Gemini), Some(retry));
        snapshot.groups[0].next_reset_time = Some(now + Duration::hours(1));
        assert_eq!(check(&snapshot, AgyQuotaGroup::Gemini), Some(now + Duration::minutes(63)));
    }

    #[test]
    fn two_apps_have_independent_actions_and_lifecycles() {
        use crate::model::TargetApp;
        let dir = tempdir().unwrap();
        let store = Store::open_at(&dir.path().join("two.db")).unwrap();
        let create = |app, hwnd, label: &str| {
            let req = serde_json::from_value(serde_json::json!({
                "target_app": app, "window_hwnd": hwnd, "session_label": label,
                "trigger_kind": "countdown", "in_minutes": 15
            })).unwrap();
            create_schedule(&store, req).unwrap()
        };
        let codex = create(TargetApp::Codex, 101, "build");
        let agy = create(TargetApp::Antigravity, 202, "review");
        assert_ne!(codex.id, agy.id);
        assert_eq!(store.list_schedules(true).unwrap().len(), 2);
        assert!(store.set_paused(&codex.id, true).unwrap());
        let active = store.reopen().unwrap().list_schedules(true).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].window_hwnd, 202);
        assert_eq!(active[0].session_label, "review");
        assert_eq!(active[0].action, ResumeAction::ClickButtonOrPrompt);
        assert!(store.cancel_schedule(&agy.id).unwrap());
        assert!(store.set_paused(&codex.id, false).unwrap());
        let active = store.list_schedules(true).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].window_hwnd, 101);
        assert_eq!(active[0].action, ResumeAction::ClickButton);
        assert_eq!(active[0].next_fire_at.unwrap().timestamp(), codex.next_fire_at.unwrap().timestamp());
    }

    #[test]
    fn creates_countdown_and_cron_schedules() {
        let dir = tempdir().unwrap();
        let store = Store::open_at(&dir.path().join("sched.db")).unwrap();

        let s1 = create_schedule(
            &store,
            CreateScheduleRequest {
                target_app: crate::model::TargetApp::Codex,
                window_hwnd: 0,
                window_title: "ChatGPT".into(),
                session_label: "Nightly".into(),
                action: None,
                trigger_kind: TriggerKind::Countdown,
                in_minutes: Some(15.0),
                fire_at: None,
                cron_expr: None,
                agy_quota_group: None,
                codex_limit_id: None,
                reset_margin_min: None,
                prompt: None,
                button_keywords: None,
                button_wait_secs: Some(30),
                sidebar_side: None,
                calibrated_point: None,
                prefer_calibrated: false,
                keep_awake: true,
                fallback_to_prompt: false,
                watch_interval_secs: None,
                watch_continuous: false,
                watch_idle_guard: true,
            },
        )
        .unwrap();
        assert_eq!(s1.action, crate::model::ResumeAction::ClickButton);
        assert!(s1.next_fire_at.is_some());

        let s2 = create_schedule(
            &store,
            CreateScheduleRequest {
                target_app: crate::model::TargetApp::VscodeCodex,
                window_hwnd: 0,
                window_title: "repo - Visual Studio Code".into(),
                session_label: String::new(),
                action: None,
                trigger_kind: TriggerKind::Cron,
                in_minutes: None,
                fire_at: None,
                cron_expr: Some("0 */5 * * *".into()),
                agy_quota_group: None,
                codex_limit_id: None,
                reset_margin_min: None,
                prompt: Some("继续".into()),
                button_keywords: None,
                button_wait_secs: None,
                sidebar_side: None,
                calibrated_point: None,
                prefer_calibrated: false,
                keep_awake: true,
                fallback_to_prompt: false,
                watch_interval_secs: None,
                watch_continuous: false,
                watch_idle_guard: true,
            },
        )
        .unwrap();
        assert_eq!(s2.action, crate::model::ResumeAction::SendPrompt);
        assert!(s2.next_fire_at.is_some());

        let s3 = create_schedule(
            &store,
            CreateScheduleRequest {
                target_app: crate::model::TargetApp::Codex,
                window_hwnd: 0,
                window_title: "ChatGPT".into(),
                session_label: String::new(),
                action: None,
                trigger_kind: TriggerKind::WatchButton,
                in_minutes: None,
                fire_at: None,
                cron_expr: None,
                agy_quota_group: None,
                codex_limit_id: None,
                reset_margin_min: None,
                prompt: None,
                button_keywords: None,
                button_wait_secs: None,
                sidebar_side: None,
                calibrated_point: None,
                prefer_calibrated: false,
                keep_awake: true,
                fallback_to_prompt: false,
                watch_interval_secs: Some(10),
                watch_continuous: true,
                watch_idle_guard: true,
            },
        )
        .unwrap();
        assert_eq!(s3.trigger_kind, TriggerKind::WatchButton);
        assert_eq!(s3.action, crate::model::ResumeAction::ClickButton);
        assert_eq!(s3.watch_interval_secs, 10);
        assert!(s3.watch_continuous);
    }

    #[test]
    fn manual_trigger_consumes_oneshot_and_advances_cron() {
        let dir = tempdir().unwrap();
        let store = Store::open_at(&dir.path().join("trigger.db")).unwrap();

        let oneshot = create_schedule(
            &store,
            CreateScheduleRequest {
                target_app: crate::model::TargetApp::Codex,
                window_hwnd: 0,
                window_title: "ChatGPT".into(),
                session_label: String::new(),
                action: None,
                trigger_kind: TriggerKind::Countdown,
                in_minutes: Some(30.0),
                fire_at: None,
                cron_expr: None,
                agy_quota_group: None,
                codex_limit_id: None,
                reset_margin_min: None,
                prompt: None,
                button_keywords: None,
                button_wait_secs: None,
                sidebar_side: None,
                calibrated_point: None,
                prefer_calibrated: false,
                keep_awake: true,
                fallback_to_prompt: false,
                watch_interval_secs: None,
                watch_continuous: false,
                watch_idle_guard: true,
            },
        )
        .unwrap();

        let ok_res = ExecutionOutcome {
            success: true,
            action_taken: "click_button".into(),
            detail: "ok".into(),
            window_title: "ChatGPT".into(),
        };
        settle_manual_trigger(&store, &oneshot, &ok_res).unwrap();
        // One-shot schedule must be removed on success so it never double-fires.
        assert!(store.get_schedule(&oneshot.id).unwrap().is_none());

        let failed_oneshot = create_schedule(
            &store,
            CreateScheduleRequest {
                target_app: crate::model::TargetApp::Codex,
                window_hwnd: 0,
                window_title: "ChatGPT".into(),
                session_label: String::new(),
                action: None,
                trigger_kind: TriggerKind::Countdown,
                in_minutes: Some(30.0),
                fire_at: None,
                cron_expr: None,
                agy_quota_group: None,
                codex_limit_id: None,
                reset_margin_min: None,
                prompt: None,
                button_keywords: None,
                button_wait_secs: None,
                sidebar_side: None,
                calibrated_point: None,
                prefer_calibrated: false,
                keep_awake: true,
                fallback_to_prompt: false,
                watch_interval_secs: None,
                watch_continuous: false,
                watch_idle_guard: true,
            },
        )
        .unwrap();
        let err_res = ExecutionOutcome {
            success: false,
            action_taken: "click_button".into(),
            detail: "not found".into(),
            window_title: "ChatGPT".into(),
        };
        settle_manual_trigger(&store, &failed_oneshot, &err_res).unwrap();
        let loaded = store.get_schedule(&failed_oneshot.id).unwrap().unwrap();
        assert_eq!(loaded.state, ScheduleState::Failed);
        assert!(loaded.next_fire_at.is_none());
    }
}
