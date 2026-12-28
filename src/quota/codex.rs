use crate::model::{CodexQuotaSnapshot, QuotaBucket, QuotaGroupStatus};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_OUTPUT: u64 = 1024 * 1024;

pub fn resolve_codex_cli() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AUTORESUME_CODEX_CLI") {
        return PathBuf::from(path)
            .canonicalize()
            .ok()
            .filter(|p| p.is_file());
    }
    let exe = if cfg!(windows) { "codex.exe" } else { "codex" };
    if let Some(path) = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(exe))
        .find(|path| path.is_file())
    {
        return Some(path);
    }
    // The Windows desktop app installs its own CLI in version-specific directories.
    let bins = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("OpenAI/Codex/bin");
    std::fs::read_dir(bins)
        .ok()?
        .flatten()
        .map(|dir| dir.path().join(exe))
        .filter(|path| path.is_file())
        .max_by_key(|path| path.metadata().and_then(|m| m.modified()).ok())
}

pub fn read_codex_quota() -> Result<CodexQuotaSnapshot> {
    let cli = resolve_codex_cli()
        .context("找不到 Codex CLI，请安装 Codex 或设置 AUTORESUME_CODEX_CLI")?;
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(super::CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .current_dir(env::temp_dir())
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 Codex app-server")?;
    let input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    // Keep ownership of the child here so a blocked pipe cannot defeat the timeout.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(query(input, output));
    });
    let reply = rx.recv_timeout(TIMEOUT);
    if child.try_wait()?.is_none() {
        let _ = child.kill();
    }
    child.wait()?;
    reply.map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => {
            anyhow::anyhow!("Codex 额度查询超时，请检查网络和登录状态")
        }
        mpsc::RecvTimeoutError::Disconnected => anyhow::anyhow!("Codex 额度查询意外中断"),
    })?
}

fn query(mut input: impl Write, output: impl Read) -> Result<CodexQuotaSnapshot> {
    let init = json!({"method":"initialize","id":1,"params":{"clientInfo":{
        "name":"autoresume","version":env!("CARGO_PKG_VERSION")
    }}});
    writeln!(input, "{init}")?;
    input.flush()?;
    let mut expected = 1;
    for line in BufReader::new(output.take(MAX_OUTPUT)).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = serde_json::from_str(&line).context("Codex 响应格式无效")?;
        if message["id"].as_u64() != Some(expected) || message.get("method").is_some() {
            continue; // Notifications and server requests can be interleaved with replies.
        }
        if !message["result"].is_object() || !message["error"].is_null() {
            // Do not surface arbitrary server output, account details or tokens to logs/IPC.
            if expected == 1 {
                bail!("Codex 初始化失败，请检查 CLI 版本");
            }
            bail!("Codex 无法读取额度，请检查网络及 CLI 的 ChatGPT 登录状态");
        }
        if expected == 2 {
            return parse_limits(&message["result"], Utc::now());
        }
        writeln!(input, "{}", json!({"method":"initialized"}))?;
        let read = json!({"method":"account/rateLimits/read","id":2,
            "params":{"excludeResetCreditDetails":true}});
        writeln!(input, "{read}")?;
        input.flush()?;
        expected = 2;
    }
    bail!("Codex 未返回完整响应，请检查 CLI 版本及登录状态")
}

fn parse_limits(data: &Value, now: DateTime<Utc>) -> Result<CodexQuotaSnapshot> {
    let mut groups = Vec::new();
    if let Some(map) = data["rateLimitsByLimitId"]
        .as_object()
        .filter(|m| !m.is_empty())
    {
        for (id, value) in map {
            if let Some(group) = parse_group(id, value, now) {
                groups.push(group);
            }
        }
        groups.sort_by_key(|g| g.group != "codex");
    } else {
        // Older versions expose only the single-bucket view. Never count it twice.
        let value = &data["rateLimits"];
        let id = value["limitId"].as_str().unwrap_or("codex");
        if let Some(group) = parse_group(id, value, now) {
            groups.push(group);
        }
    }
    let reset_cards = data["rateLimitResetCredits"]["availableCount"].as_u64();
    if groups.is_empty() && reset_cards.is_none() {
        bail!("当前账号未返回 Codex 额度，请确认 CLI 已用 ChatGPT 登录");
    }
    Ok(CodexQuotaSnapshot {
        checked_at: now,
        reset_cards,
        groups,
    })
}

fn parse_group(id: &str, value: &Value, now: DateTime<Utc>) -> Option<QuotaGroupStatus<String>> {
    let mut buckets = Vec::new();
    for (field, fallback) in [("primary", "主要额度"), ("secondary", "次要额度")] {
        let window = &value[field];
        if window.is_null() {
            continue;
        }
        // A malformed window must never turn a partially known limit into permission to resume.
        let used = window["usedPercent"]
            .as_f64()
            .filter(|v| (0.0..=100.0).contains(v))?;
        let label = match window["windowDurationMins"].as_u64() {
            Some(10080) => "7 天".to_owned(),
            Some(n) if n > 0 && n % 60 == 0 => format!("{} 小时", n / 60),
            Some(n) if n > 0 => format!("{n} 分钟"),
            _ => fallback.to_owned(),
        };
        buckets.push(QuotaBucket {
            id: field.into(),
            name: fallback.into(),
            window: label,
            remaining_fraction: (100.0 - used) / 100.0,
            reset_time: window["resetsAt"]
                .as_i64()
                .filter(|t| *t > 0)
                .and_then(|t| DateTime::from_timestamp(t, 0)),
            description: String::new(),
        });
    }
    if buckets.is_empty() {
        return None;
    }
    let depleted = buckets.iter().any(|b| b.remaining_fraction == 0.0);
    let exhausted = depleted
        || !value["rateLimitReachedType"].is_null()
        || value["spendControlReached"].as_bool() == Some(true);
    let next_reset_time = if depleted {
        // Every depleted window must recover. Never substitute a healthy window's time.
        buckets
            .iter()
            .filter(|b| b.remaining_fraction == 0.0)
            .filter_map(|b| b.reset_time)
            .max()
    } else {
        buckets
            .iter()
            .filter_map(|b| b.reset_time)
            .filter(|t| *t > now)
            .min()
    }
    .filter(|t| *t > now);
    let default_name = if id == "codex" { "Codex" } else { id };
    Some(QuotaGroupStatus {
        group: id.into(),
        name: value["limitName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(default_name)
            .into(),
        buckets,
        exhausted,
        next_reset_time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).unwrap()
    }

    #[test]
    fn stdio_handshake_only_requests_limits_and_ignores_notifications() {
        let output = [
            r#"{"method":"account/rateLimits/updated","params":{}}"#,
            r#"{"id":1,"result":{}}"#,
            r#"{"id":2,"method":"server/request"}"#,
            r#"{"id":42,"result":{}}"#,
            r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":22,"windowDurationMins":300},"secondary":{"usedPercent":100,"windowDurationMins":10080,"resetsAt":20000}},"rateLimitResetCredits":{"availableCount":0}}}"#,
        ].join("\n");
        let mut sent = Vec::new();
        let snapshot = query(&mut sent, output.as_bytes()).unwrap();
        let requests: Vec<Value> = std::str::from_utf8(&sent)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["method"], "initialize");
        assert_eq!(requests[1]["method"], "initialized");
        assert_eq!(requests[2]["method"], "account/rateLimits/read");
        assert_eq!(requests[2]["params"]["excludeResetCreditDetails"], true);
        assert_eq!(snapshot.reset_cards, Some(0));
        let group = &snapshot.groups[0];
        assert_eq!(group.group, "codex");
        assert_eq!(group.buckets[0].window, "5 小时");
        assert_eq!(group.buckets[0].remaining_fraction, 0.78);
        assert_eq!(group.buckets[1].window, "7 天");
        assert_eq!(group.buckets[1].reset_time, Some(time(20000)));
        assert!(group.exhausted);
        assert!(group.next_reset_time.is_none()); // Historical timestamp is not a new gate.
    }

    #[test]
    fn separate_groups_and_use_server_card_count_without_exporting_details() {
        let data = json!({
            "rateLimits": {"primary":{"usedPercent":100}},
            "rateLimitsByLimitId":{
                "another":{"limitName":"Other","primary":{"usedPercent":100,"windowDurationMins":15}},
                "codex":{"primary":{"usedPercent":99,"resetsAt":800},"secondary":{"usedPercent":0,"resetsAt":900}}
            },
            "rateLimitResetCredits":{"availableCount":3,"credits":[{"id":"private-id"}]}
        });
        let result = parse_limits(&data, time(500)).unwrap();
        assert_eq!(result.groups.len(), 2);
        assert_eq!(result.groups[0].group, "codex");
        assert!(!result.groups[0].exhausted);
        assert_eq!(result.groups[0].next_reset_time, Some(time(800)));
        assert_eq!(result.groups[1].name, "Other");
        assert_eq!(result.groups[1].buckets[0].window, "15 分钟");
        assert!(result.groups[1].exhausted);
        assert_eq!(result.reset_cards, Some(3));
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("private-id"));
    }

    #[test]
    fn waits_for_last_depleted_window_and_honors_service_blocks() {
        for (primary, secondary, expected) in [(100, 100, 900), (0, 100, 900), (100, 0, 700)] {
            let data = json!({"rateLimitsByLimitId":{}, "rateLimits":{
                "primary":{"usedPercent":primary,"resetsAt":700},
                "secondary":{"usedPercent":secondary,"resetsAt":900}
            }});
            let result = parse_limits(&data, time(500)).unwrap();
            assert_eq!(result.reset_cards, None);
            assert!(result.groups[0].exhausted);
            assert_eq!(result.groups[0].next_reset_time, Some(time(expected)));
        }
        let blocked = json!({"rateLimits":{"primary":{"usedPercent":90},"rateLimitReachedType":"usageLimitReached"}});
        assert!(parse_limits(&blocked, time(500)).unwrap().groups[0].exhausted);
        let missing = json!({"rateLimits":{"primary":{"usedPercent":100},"secondary":{"usedPercent":12,"resetsAt":900}}});
        assert!(parse_limits(&missing, time(500)).unwrap().groups[0]
            .next_reset_time
            .is_none());
    }

    #[test]
    fn rejects_invalid_windows_and_redacts_rpc_errors() {
        for used in [json!(-1), json!(null), json!(101), json!("100")] {
            let data = json!({"rateLimits":{"primary":{"usedPercent":used},"secondary":{"usedPercent":24}}});
            assert!(parse_limits(&data, time(500)).is_err());
        }
        assert!(parse_limits(&json!({"rateLimits":null}), time(500)).is_err());
        let cards = parse_limits(
            &json!({"rateLimitResetCredits":{"availableCount":1}}),
            time(500),
        )
        .unwrap();
        assert!(cards.groups.is_empty());
        assert_eq!(cards.reset_cards, Some(1));
        let error = b"{\"id\":1,\"result\":{}}\n{\"id\":2,\"error\":{\"message\":\"sensitive\"}}";
        assert!(!query(Vec::new(), &error[..])
            .unwrap_err()
            .to_string()
            .contains("sensitive"));
        assert!(query(Vec::new(), &b""[..]).is_err());
    }
}
