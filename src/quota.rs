use crate::model::{AgyQuotaGroup, AgyQuotaSnapshot, QuotaBucket, QuotaGroupStatus};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::path::PathBuf;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod codex;
pub use codex::{read_codex_quota, resolve_codex_cli};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Locate the official Antigravity CLI (`agy` / `agy.exe`).
pub fn resolve_agy_cli() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("AUTORESUME_AGY_CLI") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }

    #[cfg(windows)]
    let exe_name = "agy.exe";
    #[cfg(not(windows))]
    let exe_name = "agy";

    // Search PATH first.
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // Standard Windows install location (%LOCALAPPDATA%\agy\bin\agy.exe).
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

#[derive(Debug, Deserialize)]
struct AgyUsageEnvelope {
    #[serde(default)]
    status: String,
    command: Option<AgyUsageCommand>,
}

#[derive(Debug, Deserialize)]
struct AgyUsageCommand {
    data: Option<AgyUsageData>,
}

#[derive(Debug, Deserialize)]
struct AgyUsageData {
    #[serde(default)]
    groups: Vec<RawQuotaGroup>,
}

#[derive(Debug, Deserialize)]
struct RawQuotaGroup {
    #[serde(default)]
    name: String,
    #[serde(default)]
    buckets: Vec<RawQuotaBucket>,
}

#[derive(Debug, Deserialize)]
struct RawQuotaBucket {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    window: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    remaining_fraction: f64,
    #[serde(default)]
    reset_time: Option<String>,
}

// Bound both the process lifetime and its output. An unavailable AGY CLI must
// not keep the shared scheduler from running Codex tasks indefinitely.
fn agy_usage(cmd: &mut Command) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 agy usage")?;
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut data = String::new();
        let result = stdout.take(1024 * 1024).read_to_string(&mut data);
        let _ = tx.send(result.map(|_| data));
    });
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                anyhow::bail!("agy usage 返回 {status}，请检查登录状态");
            }
            return rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .context("读取 AGY 额度超时")?
                .context("无法读取 AGY 额度");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("AGY 额度查询超时，请检查网络和登录状态");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Query Antigravity quota status via `agy usage --json`.
pub fn read_agy_quota() -> AgyQuotaSnapshot {
    let checked_at = Utc::now();
    let Some(cli) = resolve_agy_cli() else {
        return AgyQuotaSnapshot {
            available: false,
            cli_path: None,
            error: Some("未找到 Antigravity CLI (agy.exe)，仍可使用倒计时 / 定时 / Cron 触发".into()),
            checked_at,
            groups: Vec::new(),
        };
    };

    let cli_str = cli.to_string_lossy().into_owned();
    let mut cmd = Command::new(&cli);
    cmd.args(["usage", "--json"]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match agy_usage(&mut cmd).and_then(|stdout| parse_agy_usage_json(&stdout)) {
        Ok(groups) => AgyQuotaSnapshot {
            available: true,
            cli_path: Some(cli_str),
            error: None,
            checked_at,
            groups,
        },
        Err(e) => AgyQuotaSnapshot {
            available: false,
            cli_path: Some(cli_str),
            error: Some(format!("查询 AGY 额度失败 {e:#}")),
            checked_at,
            groups: Vec::new(),
        },
    }
}

/// Parse the JSON payload produced by `agy usage --json`.
pub fn parse_agy_usage_json(raw: &str) -> Result<Vec<QuotaGroupStatus>> {
    // Some CLI builds may print non-JSON warning lines before the JSON object; extract from first `{`.
    let json_slice = raw
        .find('{')
        .map(|idx| &raw[idx..])
        .unwrap_or(raw)
        .trim();
    let env: AgyUsageEnvelope =
        serde_json::from_str(json_slice).context("invalid agy usage json")?;
    if !env.status.is_empty() && !env.status.eq_ignore_ascii_case("SUCCESS") {
        anyhow::bail!("agy usage status was {}", env.status);
    }
    let raw_groups = env
        .command
        .and_then(|c| c.data)
        .map(|d| d.groups)
        .unwrap_or_default();

    let mut groups = Vec::new();
    for g in raw_groups {
        let lower_name = g.name.to_ascii_lowercase();
        let group_kind = if lower_name.contains("claude")
            || lower_name.contains("gpt")
            || g.buckets.iter().any(|b| b.id.starts_with("3p"))
        {
            AgyQuotaGroup::ThirdParty
        } else {
            AgyQuotaGroup::Gemini
        };

        let mut buckets = Vec::new();
        for b in g.buckets {
            let reset_time = b
                .reset_time
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));
            buckets.push(QuotaBucket {
                id: b.id,
                name: b.name,
                window: b.window,
                remaining_fraction: b.remaining_fraction.clamp(0.0, 1.0),
                reset_time,
                description: b.description,
            });
        }

        let exhausted = buckets.iter().any(|b| b.remaining_fraction <= 0.01);

        // Gate rule (aligned with auto-resume-for-codex):
        // If weekly bucket is exhausted, we must wait for weekly reset;
        // else if 5h bucket is exhausted, wait for 5h reset;
        // else (still has quota right now), pick the earliest upcoming reset_time (prefer 5h).
        let weekly = buckets.iter().find(|b| b.window.eq_ignore_ascii_case("weekly"));
        let five_h = buckets.iter().find(|b| b.window.eq_ignore_ascii_case("5h"));
        let next_reset_time = if weekly.is_some_and(|w| w.remaining_fraction <= 0.01) {
            weekly.and_then(|w| w.reset_time)
        } else if five_h.is_some_and(|f| f.remaining_fraction <= 0.01) {
            five_h.and_then(|f| f.reset_time)
        } else {
            five_h
                .and_then(|f| f.reset_time)
                .or_else(|| weekly.and_then(|w| w.reset_time))
        };

        groups.push(QuotaGroupStatus {
            group: group_kind,
            name: g.name,
            buckets,
            exhausted,
            next_reset_time,
        });
    }
    Ok(groups)
}

/// Compute the recommended fire time for an `AgyQuotaReset` schedule.
pub fn compute_reset_gate(
    snapshot: &AgyQuotaSnapshot,
    group: AgyQuotaGroup,
    margin_minutes: i64,
) -> Option<DateTime<Utc>> {
    let g = snapshot.groups.iter().find(|g| g.group == group)?;
    let reset = g.next_reset_time?;
    let margin = chrono::Duration::minutes(margin_minutes.max(0));
    Some(reset + margin)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
      "status": "SUCCESS",
      "command": {
        "name": "usage",
        "data": {
          "groups": [
            {
              "name": "Gemini Models",
              "buckets": [
                {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.16, "reset_time": "2026-12-28T10:59:37Z"},
                {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 0.0, "reset_time": "2026-12-28T03:14:47Z"}
              ]
            },
            {
              "name": "Claude and GPT models",
              "buckets": [
                {"id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.63, "reset_time": "2026-12-29T20:50:24Z"},
                {"id": "3p-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 1.0}
              ]
            }
          ]
        }
      }
    }"#;

    #[test]
    fn parses_real_agy_usage_output() {
        let groups = parse_agy_usage_json(SAMPLE_JSON).unwrap();
        assert_eq!(groups.len(), 2);
        let gemini = &groups[0];
        assert_eq!(gemini.group, AgyQuotaGroup::Gemini);
        assert!(gemini.exhausted);
        assert_eq!(
            gemini.next_reset_time.unwrap().to_rfc3339(),
            "2026-12-28T03:14:47+00:00"
        );

        let third_party = &groups[1];
        assert_eq!(third_party.group, AgyQuotaGroup::ThirdParty);
        assert!(!third_party.exhausted);
        assert_eq!(
            third_party.next_reset_time.unwrap().to_rfc3339(),
            "2026-12-29T20:50:24+00:00"
        );
    }
}
