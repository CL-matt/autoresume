use crate::model::{
    AgyQuotaGroup, CalibratedPoint, ResumeAction, RunLog, Schedule, ScheduleState, SidebarSide,
    TargetApp, TriggerKind,
};
use crate::paths;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Store {
    conn: Connection,
    path: PathBuf,
}

impl Store {
    pub fn open() -> Result<Self> {
        let path = paths::db_path()?;
        Self::open_at(&path)
    }

    pub fn open_at(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent dir {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("open sqlite db {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let store = Self {
            conn,
            path: path.to_path_buf(),
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn reopen(&self) -> Result<Self> {
        Self::open_at(&self.path)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS schedules (
                id                 TEXT PRIMARY KEY,
                target_app         TEXT NOT NULL,
                window_hwnd        INTEGER NOT NULL DEFAULT 0,
                window_title       TEXT NOT NULL DEFAULT '',
                session_label      TEXT NOT NULL DEFAULT '',
                action             TEXT NOT NULL,
                trigger_kind       TEXT NOT NULL,
                cron_expr          TEXT,
                agy_quota_group    TEXT NOT NULL DEFAULT 'gemini',
                codex_limit_id     TEXT NOT NULL DEFAULT 'codex',
                reset_margin_min   INTEGER NOT NULL DEFAULT 2,
                next_fire_at       INTEGER,
                prompt             TEXT NOT NULL DEFAULT '',
                button_keywords    TEXT NOT NULL DEFAULT '[]',
                button_wait_secs   INTEGER NOT NULL DEFAULT 45,
                sidebar_side       TEXT NOT NULL DEFAULT 'auto',
                calibrated_point   TEXT,
                prefer_calibrated  INTEGER NOT NULL DEFAULT 0,
                keep_awake         INTEGER NOT NULL DEFAULT 1,
                fallback_to_prompt INTEGER NOT NULL DEFAULT 0,
                watch_interval_secs INTEGER NOT NULL DEFAULT 15,
                watch_continuous   INTEGER NOT NULL DEFAULT 0,
                watch_idle_guard   INTEGER NOT NULL DEFAULT 1,
                state              TEXT NOT NULL,
                run_count          INTEGER NOT NULL DEFAULT 0,
                last_run_at        INTEGER,
                last_message       TEXT,
                created_at         INTEGER NOT NULL,
                updated_at         INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_schedules_state_fire
                ON schedules(state, next_fire_at);

            CREATE TABLE IF NOT EXISTS run_logs (
                id            TEXT PRIMARY KEY,
                schedule_id   TEXT NOT NULL,
                target_app    TEXT NOT NULL,
                window_title  TEXT NOT NULL,
                action_taken  TEXT NOT NULL,
                success       INTEGER NOT NULL,
                detail        TEXT NOT NULL,
                started_at    INTEGER NOT NULL,
                finished_at   INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_run_logs_started
                ON run_logs(started_at DESC);

            CREATE TABLE IF NOT EXISTS settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;
        // Forward-compatible column migrations for existing local SQLite databases.
        for (name, definition) in [
            ("watch_interval_secs", "INTEGER NOT NULL DEFAULT 15"),
            ("watch_continuous", "INTEGER NOT NULL DEFAULT 0"),
            ("watch_idle_guard", "INTEGER NOT NULL DEFAULT 1"),
            ("codex_limit_id", "TEXT NOT NULL DEFAULT 'codex'"),
            ("reset_margin_min", "INTEGER NOT NULL DEFAULT 2"),
        ] {
            let exists = || -> Result<bool> {
                Ok(self.conn.prepare("SELECT * FROM schedules")?.column_index(name).is_ok())
            };
            if !exists()? {
                let sql = format!("ALTER TABLE schedules ADD COLUMN {name} {definition}");
                if let Err(err) = self.conn.execute(&sql, []) {
                    // A second process may have just migrated the same database.
                    if !exists()? {
                        return Err(err.into());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn insert_schedule(&self, s: &Schedule) -> Result<()> {
        let keywords_json = serde_json::to_string(&s.button_keywords)?;
        let point_json = s
            .calibrated_point
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        self.conn.execute(
            r#"
            INSERT INTO schedules (
                id, target_app, window_hwnd, window_title, session_label,
                action, trigger_kind, cron_expr, agy_quota_group, next_fire_at,
                prompt, button_keywords, button_wait_secs, sidebar_side,
                calibrated_point, prefer_calibrated, keep_awake, fallback_to_prompt,
                watch_interval_secs, watch_continuous, watch_idle_guard,
                state, run_count, last_run_at, last_message, created_at, updated_at,
                codex_limit_id, reset_margin_min
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18,
                ?19, ?20, ?21,
                ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29
            )
            "#,
            params![
                s.id,
                s.target_app.as_str(),
                s.window_hwnd,
                s.window_title,
                s.session_label,
                s.action.as_str(),
                s.trigger_kind.as_str(),
                s.cron_expr,
                s.agy_quota_group.as_str(),
                s.next_fire_at.map(|t| t.timestamp()),
                s.prompt,
                keywords_json,
                s.button_wait_secs as i64,
                s.sidebar_side.as_str(),
                point_json,
                i32::from(s.prefer_calibrated),
                i32::from(s.keep_awake),
                i32::from(s.fallback_to_prompt),
                s.watch_interval_secs as i64,
                i32::from(s.watch_continuous),
                i32::from(s.watch_idle_guard),
                s.state.as_str(),
                s.run_count as i64,
                s.last_run_at.map(|t| t.timestamp()),
                s.last_message,
                s.created_at.timestamp(),
                s.updated_at.timestamp(),
                s.codex_limit_id,
                s.reset_margin_min,
            ],
        )?;
        Ok(())
    }

    pub fn list_schedules(&self, active_only: bool) -> Result<Vec<Schedule>> {
        let sql = if active_only {
            "SELECT * FROM schedules WHERE state IN ('pending', 'waiting_reset', 'running') ORDER BY COALESCE(next_fire_at, 9999999999) ASC, created_at ASC"
        } else {
            "SELECT * FROM schedules ORDER BY CASE state WHEN 'running' THEN 0 WHEN 'pending' THEN 1 WHEN 'waiting_reset' THEN 2 WHEN 'paused' THEN 3 ELSE 4 END, COALESCE(next_fire_at, created_at) DESC LIMIT 100"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], row_to_schedule)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_schedule(&self, id_or_prefix: &str) -> Result<Option<Schedule>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM schedules WHERE id = ?1 OR id LIKE ?2 ORDER BY created_at DESC LIMIT 1")?;
        let pattern = format!("{id_or_prefix}%");
        stmt.query_row(params![id_or_prefix, pattern], row_to_schedule)
            .optional()
            .map_err(Into::into)
    }

    pub fn update_next_fire_at(
        &self,
        id: &str,
        next_fire_at: Option<DateTime<Utc>>,
        state: ScheduleState,
        note: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().timestamp();
        self.conn.execute(
            "UPDATE schedules SET next_fire_at = ?1, state = ?2, last_message = COALESCE(?3, last_message), updated_at = ?4 WHERE id = ?5 AND state IN ('pending', 'waiting_reset')",
            params![next_fire_at.map(|t| t.timestamp()), state.as_str(), note, now, id],
        )?;
        Ok(())
    }

    pub fn cancel_schedule(&self, id_or_prefix: &str) -> Result<bool> {
        let Some(s) = self.get_schedule(id_or_prefix)? else {
            return Ok(false);
        };
        let now = Utc::now().timestamp();
        let n = self.conn.execute(
            "UPDATE schedules SET state = 'canceled', updated_at = ?1 WHERE id = ?2 AND state IN ('pending', 'waiting_reset', 'paused')",
            params![now, s.id],
        )?;
        Ok(n > 0)
    }

    pub fn delete_schedule(&self, id_or_prefix: &str) -> Result<bool> {
        let Some(s) = self.get_schedule(id_or_prefix)? else {
            return Ok(false);
        };
        let n = self
            .conn
            .execute("DELETE FROM schedules WHERE id = ?1", params![s.id])?;
        Ok(n > 0)
    }

    pub fn set_paused(&self, id: &str, paused: bool) -> Result<bool> {
        let now = Utc::now().timestamp();
        let sql = if paused {
            "UPDATE schedules SET state = 'paused', updated_at = ?1
             WHERE id = ?2 AND state IN ('pending', 'waiting_reset')"
        } else {
            "UPDATE schedules SET state = CASE
               WHEN trigger_kind IN ('agy_quota_reset', 'codex_quota_reset') THEN 'waiting_reset'
               ELSE 'pending' END, updated_at = ?1 WHERE id = ?2 AND state = 'paused'"
        };
        let n = self.conn.execute(sql, params![now, id])?;
        Ok(n > 0)
    }

    /// Atomically claim a due schedule (`pending` or `waiting_reset` -> `running`).
    /// Returns true only for the single worker that wins the claim.
    pub fn claim_for_execution(&self, id: &str) -> Result<bool> {
        let now = Utc::now().timestamp();
        let n = self.conn.execute(
            "UPDATE schedules SET state = 'running', updated_at = ?1 WHERE id = ?2 AND state IN ('pending', 'waiting_reset')",
            params![now, id],
        )?;
        Ok(n == 1)
    }

    /// Finish an execution attempt: transitions one-shot schedules to Completed/Failed,
    /// or re-arms Cron schedules for their next firing timestamp.
    pub fn complete_execution(
        &self,
        id: &str,
        next_state: ScheduleState,
        next_fire_at: Option<DateTime<Utc>>,
        message: &str,
    ) -> Result<()> {
        let now = Utc::now().timestamp();
        self.conn.execute(
            r#"
            UPDATE schedules
               SET state = ?1,
                   next_fire_at = ?2,
                   run_count = run_count + 1,
                   last_run_at = ?3,
                   last_message = ?4,
                   updated_at = ?3
             WHERE id = ?5
            "#,
            params![
                next_state.as_str(),
                next_fire_at.map(|t| t.timestamp()),
                now,
                message,
                id
            ],
        )?;
        Ok(())
    }

    /// Recover any schedule stuck in `running` for longer than `stale_secs` (e.g., crash during run).
    pub fn recover_stale_running(&self, stale_secs: i64) -> Result<usize> {
        let cutoff = Utc::now().timestamp() - stale_secs;
        let now = Utc::now().timestamp();
        let n = self.conn.execute(
            "UPDATE schedules SET state = 'failed', last_message = '进程异常中断，已标记失败以避免重复触发', updated_at = ?1 WHERE state = 'running' AND updated_at < ?2",
            params![now, cutoff],
        )?;
        Ok(n)
    }

    pub fn insert_run_log(&self, log: &RunLog) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO run_logs (
                id, schedule_id, target_app, window_title, action_taken,
                success, detail, started_at, finished_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
            params![
                log.id,
                log.schedule_id,
                log.target_app.as_str(),
                log.window_title,
                log.action_taken,
                i32::from(log.success),
                log.detail,
                log.started_at.timestamp(),
                log.finished_at.timestamp(),
            ],
        )?;
        Ok(())
    }

    pub fn list_run_logs(&self, limit: usize) -> Result<Vec<RunLog>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM run_logs ORDER BY started_at DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let app_str: String = row.get("target_app")?;
            let started: i64 = row.get("started_at")?;
            let finished: i64 = row.get("finished_at")?;
            Ok(RunLog {
                id: row.get("id")?,
                schedule_id: row.get("schedule_id")?,
                target_app: TargetApp::parse(&app_str).unwrap_or(TargetApp::Codex),
                window_title: row.get("window_title")?,
                action_taken: row.get("action_taken")?,
                success: row.get::<_, i32>("success")? != 0,
                detail: row.get("detail")?,
                started_at: DateTime::from_timestamp(started, 0).unwrap_or_else(Utc::now),
                finished_at: DateTime::from_timestamp(finished, 0).unwrap_or_else(Utc::now),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Save a reusable calibrated target point per `TargetApp` (e.g. VS Code Codex sidebar input).
    pub fn save_target_point(&self, app: TargetApp, point: Option<&CalibratedPoint>) -> Result<()> {
        let key = format!("calibrated_point:{}", app.as_str());
        match point {
            Some(pt) => self.set_setting(&key, &serde_json::to_string(pt)?),
            None => {
                self.conn
                    .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
                Ok(())
            }
        }
    }

    pub fn load_target_point(&self, app: TargetApp) -> Result<Option<CalibratedPoint>> {
        let key = format!("calibrated_point:{}", app.as_str());
        let Some(raw) = self.get_setting(&key)? else {
            return Ok(None);
        };
        Ok(serde_json::from_str(&raw).ok())
    }

    pub fn default_prompt(&self) -> String {
        self.get_setting("default_prompt")
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "继续".to_string())
    }

    pub fn scheduler_paused(&self) -> bool {
        self.get_setting("scheduler_paused")
            .ok()
            .flatten()
            .is_some_and(|v| v == "true")
    }
}

fn row_to_schedule(row: &rusqlite::Row<'_>) -> rusqlite::Result<Schedule> {
    let target_str: String = row.get("target_app")?;
    let action_str: String = row.get("action")?;
    let trigger_str: String = row.get("trigger_kind")?;
    let quota_str: String = row.get("agy_quota_group")?;
    let keywords_raw: String = row.get("button_keywords")?;
    let sidebar_str: String = row.get("sidebar_side")?;
    let point_raw: Option<String> = row.get("calibrated_point")?;
    let state_str: String = row.get("state")?;
    let next_fire_ts: Option<i64> = row.get("next_fire_at")?;
    let last_run_ts: Option<i64> = row.get("last_run_at")?;
    let created_ts: i64 = row.get("created_at")?;
    let updated_ts: i64 = row.get("updated_at")?;

    let target_app = TargetApp::parse(&target_str).unwrap_or(TargetApp::Codex);
    let action = ResumeAction::parse(&action_str).unwrap_or_else(|| target_app.default_action());
    let trigger_kind = TriggerKind::parse(&trigger_str).unwrap_or(TriggerKind::Countdown);

    Ok(Schedule {
        id: row.get("id")?,
        target_app,
        window_hwnd: row.get("window_hwnd")?,
        window_title: row.get("window_title")?,
        session_label: row.get("session_label")?,
        action,
        trigger_kind,
        cron_expr: row.get("cron_expr")?,
        agy_quota_group: AgyQuotaGroup::parse(&quota_str),
        codex_limit_id: row.get("codex_limit_id")?,
        reset_margin_min: row.get::<_, i64>("reset_margin_min")?.clamp(0, 30),
        next_fire_at: next_fire_ts.and_then(|ts| DateTime::from_timestamp(ts, 0)),
        prompt: row.get("prompt")?,
        button_keywords: serde_json::from_str(&keywords_raw).unwrap_or_default(),
        button_wait_secs: row.get::<_, i64>("button_wait_secs")?.max(0) as u32,
        sidebar_side: SidebarSide::parse(&sidebar_str),
        calibrated_point: point_raw.and_then(|s| serde_json::from_str(&s).ok()),
        prefer_calibrated: row.get::<_, i32>("prefer_calibrated")? != 0,
        keep_awake: row.get::<_, i32>("keep_awake")? != 0,
        fallback_to_prompt: row.get::<_, i32>("fallback_to_prompt")? != 0,
        watch_interval_secs: row
            .get::<_, i64>("watch_interval_secs")
            .unwrap_or(15)
            .clamp(3, 600) as u32,
        watch_continuous: row.get::<_, i32>("watch_continuous").unwrap_or(0) != 0,
        watch_idle_guard: row.get::<_, i32>("watch_idle_guard").unwrap_or(1) != 0,
        state: ScheduleState::parse(&state_str),
        run_count: row.get::<_, i64>("run_count")?.max(0) as u32,
        last_run_at: last_run_ts.and_then(|ts| DateTime::from_timestamp(ts, 0)),
        last_message: row.get("last_message")?,
        created_at: DateTime::from_timestamp(created_ts, 0).unwrap_or_else(Utc::now),
        updated_at: DateTime::from_timestamp(updated_ts, 0).unwrap_or_else(Utc::now),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn old_databases_gain_quota_defaults_without_changing_existing_plans() {
        let dir = tempdir().unwrap();
        let store = Store::open_at(&dir.path().join("old.db")).unwrap();
        store.conn.execute_batch(
            "ALTER TABLE schedules DROP COLUMN codex_limit_id;
             ALTER TABLE schedules DROP COLUMN reset_margin_min;
             INSERT INTO schedules (id, target_app, action, trigger_kind, state, created_at, updated_at)
             VALUES ('old', 'antigravity', 'send_prompt', 'agy_quota_reset', 'waiting_reset', 1, 1);"
        ).unwrap();
        let reopened = store.reopen().unwrap();
        let old = reopened.get_schedule("old").unwrap().unwrap();
        assert_eq!(old.trigger_kind, TriggerKind::AgyQuotaReset);
        assert_eq!(old.reset_margin_min, 2);
        assert_eq!(old.codex_limit_id, "codex");
        assert!(store.set_paused("old", true).unwrap());
        assert!(store.set_paused("old", false).unwrap());
        assert_eq!(reopened.get_schedule("old").unwrap().unwrap().state, ScheduleState::WaitingReset);
        assert!(store.cancel_schedule("old").unwrap());
        reopened.update_next_fire_at("old", Some(Utc::now()), ScheduleState::WaitingReset, None).unwrap();
        assert_eq!(store.get_schedule("old").unwrap().unwrap().state, ScheduleState::Canceled);
    }

    #[test]
    fn crud_and_atomic_claim() {
        let dir = tempdir().unwrap();
        let store = Store::open_at(&dir.path().join("test.db")).unwrap();
        let now = Utc::now();
        let s = Schedule {
            id: "sched-1".into(),
            target_app: TargetApp::Codex,
            window_hwnd: 12345,
            window_title: "ChatGPT".into(),
            session_label: "Refactor".into(),
            action: ResumeAction::ClickButton,
            trigger_kind: TriggerKind::Countdown,
            cron_expr: None,
            agy_quota_group: AgyQuotaGroup::Gemini,
            codex_limit_id: "codex".into(),
            reset_margin_min: 2,
            next_fire_at: Some(now),
            prompt: "继续".into(),
            button_keywords: vec!["Resume task".into()],
            button_wait_secs: 45,
            sidebar_side: SidebarSide::Auto,
            calibrated_point: None,
            prefer_calibrated: false,
            keep_awake: true,
            fallback_to_prompt: false,
            watch_interval_secs: 15,
            watch_continuous: false,
            watch_idle_guard: true,
            state: ScheduleState::Pending,
            run_count: 0,
            last_run_at: None,
            last_message: None,
            created_at: now,
            updated_at: now,
        };
        store.insert_schedule(&s).unwrap();
        assert_eq!(store.list_schedules(true).unwrap().len(), 1);
        assert!(store.claim_for_execution("sched-1").unwrap());
        // Second claim must fail atomically.
        assert!(!store.claim_for_execution("sched-1").unwrap());
        store
            .complete_execution("sched-1", ScheduleState::Completed, None, "Clicked Resume task")
            .unwrap();
        let loaded = store.get_schedule("sched-1").unwrap().unwrap();
        assert_eq!(loaded.state, ScheduleState::Completed);
        assert_eq!(loaded.run_count, 1);
    }
}
