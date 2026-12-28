use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Local, Utc};
use cron::Schedule as CronSchedule;
use std::str::FromStr;

/// Normalize either a standard 5-field cron expression (`min hour dom month dow`)
/// or a 6/7-field expression into the 6-field form expected by the `cron` crate
/// (`sec min hour dom month dow`).
///
/// Examples:
/// - `*/30 * * * *` -> `0 */30 * * * *`
/// - `0 */5 * * *`  -> `0 0 */5 * * *`
/// - `30 9 * * 1-5` -> `0 30 9 * * 1-5`
pub fn normalize_cron(expr: &str) -> Result<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        bail!("Cron expression cannot be empty");
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.len() {
        5 => {
            // In standard 5-field cron, `* * * * *` uses `*` for both DOM and DOW.
            // The `cron` crate accepts `*` in both fields cleanly.
            Ok(format!("0 {}", parts.join(" ")))
        }
        6 | 7 => Ok(parts.join(" ")),
        other => bail!(
            "Invalid cron expression ({other} fields): expected 5 fields (min hour day month weekday) or 6 fields (sec min hour day month weekday)"
        ),
    }
}

pub fn parse_cron(expr: &str) -> Result<CronSchedule> {
    let normalized = normalize_cron(expr)?;
    CronSchedule::from_str(&normalized)
        .map_err(|e| anyhow!("Invalid cron expression '{}': {}", expr.trim(), e))
}

/// Compute the next UTC firing time after `after_utc`, evaluated in the user's local timezone.
pub fn next_fire_after(expr: &str, after_utc: DateTime<Utc>) -> Result<DateTime<Utc>> {
    let schedule = parse_cron(expr)?;
    let local_after = after_utc.with_timezone(&Local);
    let next_local = schedule
        .after(&local_after)
        .next()
        .ok_or_else(|| anyhow!("Cron expression '{}' has no future trigger time", expr.trim()))?;
    Ok(next_local.with_timezone(&Utc))
}

/// Preview the next `count` firing times in local timezone (formatted for UI display) and UTC.
pub fn preview_next(expr: &str, count: usize) -> Result<Vec<DateTime<Utc>>> {
    let schedule = parse_cron(expr)?;
    let now_local = Local::now();
    Ok(schedule
        .after(&now_local)
        .take(count)
        .map(|dt| dt.with_timezone(&Utc))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parses_standard_five_field_cron() {
        let base = Utc.with_ymd_and_hms(2026, 12, 28, 10, 0, 0).unwrap();
        let next = next_fire_after("*/15 * * * *", base).unwrap();
        assert_eq!((next - base).num_minutes(), 15);
    }

    #[test]
    fn parses_six_field_cron() {
        let base = Utc.with_ymd_and_hms(2026, 12, 28, 10, 0, 0).unwrap();
        let next = next_fire_after("30 * * * * *", base).unwrap();
        assert_eq!((next - base).num_seconds(), 30);
    }

    #[test]
    fn rejects_invalid_cron() {
        assert!(parse_cron("not a cron").is_err());
        assert!(parse_cron("99 * * * *").is_err());
    }
}
