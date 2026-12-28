use anyhow::{anyhow, bail, Result};
use autoresume::cron_expr;
use autoresume::model::{
    AgyQuotaGroup, CreateScheduleRequest, QuotaGroupStatus, ResumeAction, SidebarSide, TargetApp,
    TriggerKind,
};
use autoresume::paths;
use autoresume::platform;
use autoresume::quota;
use autoresume::scheduler::{self, short_id, Scheduler};
use autoresume::store::Store;
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use clap::{Parser, Subcommand};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "autoresume",
    version,
    about = "Auto-Resume for Antigravity, Codex, and VS Code sidebars"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Detect currently open Antigravity, Codex, and VS Code windows (and optionally inspect UIA controls).
    Detect {
        /// Inspect UIA buttons and inputs inside the first matching window (or given --hwnd).
        #[arg(long)]
        inspect: bool,
        /// Optional window handle (decimal) to inspect.
        #[arg(long)]
        hwnd: Option<i64>,
    },
    /// Show remaining quota and reset times for the local CLI account.
    Quota {
        /// Target app: antigravity | codex | vscode-agy | vscode-codex
        #[arg(long, default_value = "antigravity")]
        app: String,
        /// Print a machine-readable quota snapshot.
        #[arg(long)]
        json: bool,
    },
    /// Schedule a resume task for Antigravity, Codex, or a VS Code sidebar.
    Schedule {
        /// Target app: antigravity | codex | vscode-agy | vscode-codex
        #[arg(long)]
        app: String,
        /// Optional window title filter (matches substring if multiple windows exist).
        #[arg(long, default_value = "")]
        window: String,
        /// Optional friendly label for this task.
        #[arg(long, default_value = "")]
        label: String,
        /// Action mode: click | prompt | auto (defaults per target app)
        #[arg(long)]
        action: Option<String>,
        /// Trigger after N minutes from now.
        #[arg(long)]
        in_min: Option<f64>,
        /// Trigger at local time ("YYYY-MM-DD HH:MM" or RFC3339).
        #[arg(long)]
        at: Option<String>,
        /// Recurring cron expression (5-field or 6-field, evaluated in local time).
        #[arg(long)]
        cron: Option<String>,
        /// Trigger automatically after the selected app's quota reset.
        #[arg(long)]
        after_reset: bool,
        /// Silently watch the target window in the background via UIA and click once the button appears.
        #[arg(long)]
        watch_button: bool,
        /// Polling interval in seconds for --watch-button (default: 15).
        #[arg(long)]
        watch_interval: Option<u32>,
        /// Keep watching after clicking (60s cooldown) instead of completing after first click.
        #[arg(long)]
        watch_continuous: bool,
        /// Do not wait for 3s keyboard/mouse idle before clicking in --watch-button mode.
        #[arg(long)]
        no_idle_guard: bool,
        /// Quota group for --after-reset: gemini (AGY default) | third_party | codex (Codex default) | limit ID
        #[arg(long, requires = "after_reset")]
        quota_group: Option<String>,
        /// Minutes to wait after reset (0-30, default 2).
        #[arg(long, requires = "after_reset", value_parser = clap::value_parser!(i64).range(0..=30))]
        reset_margin_min: Option<i64>,
        /// Prompt to send when action uses prompt mode (default: "继续").
        #[arg(long)]
        prompt: Option<String>,
        /// Comma-separated button keywords to match (e.g. "Resume task,Resume").
        #[arg(long)]
        buttons: Option<String>,
        /// Seconds to wait/poll for the button to appear after trigger time.
        #[arg(long)]
        wait_secs: Option<u32>,
        /// VS Code sidebar side: auto | left | right
        #[arg(long)]
        sidebar: Option<String>,
        /// Keep computer awake until trigger fires.
        #[arg(long, default_value_t = true)]
        keep_awake: bool,
        /// Fall back to sending prompt if ClickButton does not find the button.
        #[arg(long)]
        fallback_prompt: bool,
    },
    /// List scheduled tasks.
    List {
        /// Include completed, failed, and canceled schedules.
        #[arg(long)]
        all: bool,
    },
    /// Cancel an active schedule by ID or prefix.
    Cancel { id: String },
    /// Permanently delete a schedule by ID or prefix.
    Delete { id: String },
    /// Immediately execute a schedule (supports --dry-run).
    Trigger {
        id: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Show recent execution history.
    Log {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Run the background scheduler loop.
    Run {
        #[arg(long)]
        once: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Preview the next 5 fire times of a cron expression.
    CronCheck { expr: String },
    /// Read-only environment & target health check.
    Doctor,
}

fn parse_local_time(raw: &str) -> Result<DateTime<Utc>> {
    let s = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            let local = Local
                .from_local_datetime(&naive)
                .single()
                .ok_or_else(|| anyhow!("本地时间不唯一或无效: {s}"))?;
            return Ok(local.with_timezone(&Utc));
        }
    }
    // Also allow today/tomorrow "HH:MM" shorthand.
    if let Ok(t) = chrono::NaiveTime::parse_from_str(s, "%H:%M") {
        let now_local = Local::now();
        let today = now_local.date_naive().and_time(t);
        let candidate = Local
            .from_local_datetime(&today)
            .single()
            .ok_or_else(|| anyhow!("本地时间无效: {s}"))?;
        let final_dt = if candidate <= now_local {
            candidate + chrono::Duration::days(1)
        } else {
            candidate
        };
        return Ok(final_dt.with_timezone(&Utc));
    }
    bail!("无法解析时间 '{s}'，请使用 'YYYY-MM-DD HH:MM'、'HH:MM' 或 RFC3339 格式")
}

fn print_groups<G: std::fmt::Display>(groups: &[QuotaGroupStatus<G>]) {
    for g in groups {
        let state = if g.exhausted { "已达限额" } else { "有余量" };
        println!("\n[{}] {} ({state})", g.group, g.name);
        for b in &g.buckets {
            let reset = b.reset_time
                .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_else(|| "-".into());
            println!("  {:8} 剩余 {:>5.1}%  重置: {}", b.window, b.remaining_fraction * 100.0, reset);
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Detect { inspect, hwnd } => {
            let windows = platform::list_target_windows();
            if windows.is_empty() {
                println!("未检测到运行中的 Antigravity / Codex (ChatGPT) / VS Code 窗口。");
            } else {
                println!("检测到 {} 个受支持窗口：", windows.len());
                for w in &windows {
                    println!(
                        "  [{}] HWND={} PID={} ({}) {}x{} @({},{}) DPI={} | {}",
                        w.target_app.display_name(),
                        w.hwnd,
                        w.pid,
                        w.process_name,
                        w.width,
                        w.height,
                        w.x,
                        w.y,
                        w.dpi,
                        w.title
                    );
                }
            }
            if inspect {
                let target_hwnd = hwnd.or_else(|| windows.first().map(|w| w.hwnd));
                if let Some(h) = target_hwnd {
                    println!("\n正在通过 Windows UI Automation 检测 HWND={h} ...");
                    let report = platform::inspect_window_ui(h)?;
                    println!(
                        "窗口标题: {:?} | DPI: {} | 遍历节点: {}",
                        report.window_title, report.dpi, report.visited
                    );
                    println!("--- 按钮 ({}) ---", report.buttons.len());
                    for b in report.buttons.iter().take(25) {
                        println!(
                            "  [{}] '{}' ({}x{} @{},{}) ctx={}",
                            b.role,
                            b.name,
                            b.rect.width(),
                            b.rect.height(),
                            b.rect.left,
                            b.rect.top,
                            b.context
                        );
                    }
                    println!("--- 输入框 ({}) ---", report.inputs.len());
                    for i in report.inputs.iter().take(15) {
                        println!(
                            "  [{}] '{}' ({}x{} @{},{}) ctx={}",
                            i.role,
                            i.name,
                            i.rect.width(),
                            i.rect.height(),
                            i.rect.left,
                            i.rect.top,
                            i.context
                        );
                    }
                } else {
                    println!("没有可供 UIA 检查的窗口。");
                }
            }
        }
        Command::Quota { app, json } => {
            let target = TargetApp::parse(&app).ok_or_else(|| anyhow!("不支持的 --app '{app}'"))?;
            if target.supports_codex_quota() {
                let snap = quota::read_codex_quota()?;
                if json {
                    println!("{}", serde_json::to_string(&snap)?);
                } else {
                    let cards = snap.reset_cards.map(|n| format!("{n} 张")).unwrap_or_else(|| "未知".into());
                    println!("Codex · 可用重置卡 {cards}");
                    print_groups(&snap.groups);
                }
                return Ok(());
            }
            let snap = quota::read_agy_quota();
            if json {
                println!("{}", serde_json::to_string(&snap)?);
                return Ok(());
            }
            if !snap.available {
                println!(
                    "Antigravity 额度查询不可用: {}",
                    snap.error.as_deref().unwrap_or("未知错误")
                );
                return Ok(());
            }
            println!(
                "Antigravity CLI: {}",
                snap.cli_path.as_deref().unwrap_or("agy")
            );
            print_groups(&snap.groups);
        }
        Command::Schedule {
            app,
            window,
            label,
            action,
            in_min,
            at,
            cron,
            after_reset,
            watch_button,
            watch_interval,
            watch_continuous,
            no_idle_guard,
            quota_group,
            reset_margin_min,
            prompt,
            buttons,
            wait_secs,
            sidebar,
            keep_awake,
            fallback_prompt,
        } => {
            let target_app = TargetApp::parse(&app).ok_or_else(|| {
                anyhow!("不支持的 --app '{app}'，可选：antigravity | codex | vscode-agy | vscode-codex")
            })?;
            let action = match action {
                Some(a) => Some(
                    ResumeAction::parse(&a)
                        .ok_or_else(|| anyhow!("不支持的 --action '{a}'，可选：click | prompt | auto"))?,
                ),
                None => None,
            };
            let mode_count = usize::from(in_min.is_some())
                + usize::from(at.is_some())
                + usize::from(cron.is_some())
                + usize::from(after_reset)
                + usize::from(watch_button);
            if mode_count != 1 {
                bail!("请恰好指定一种触发方式：--in-min / --at / --cron / --after-reset / --watch-button");
            }
            let (trigger_kind, fire_at) = if in_min.is_some() {
                (TriggerKind::Countdown, None)
            } else if let Some(ref at_str) = at {
                (TriggerKind::At, Some(parse_local_time(at_str)?))
            } else if cron.is_some() {
                (TriggerKind::Cron, None)
            } else if watch_button {
                (TriggerKind::WatchButton, None)
            } else if target_app.supports_codex_quota() {
                (TriggerKind::CodexQuotaReset, None)
            } else {
                (TriggerKind::AgyQuotaReset, None)
            };

            let button_keywords = buttons.map(|s| {
                s.split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
            });
            let resolved_win = platform::resolve_target_window(0, target_app, &window);
            let store = Store::open()?;
            let sched = scheduler::create_schedule(
                &store,
                CreateScheduleRequest {
                    target_app,
                    window_hwnd: resolved_win.as_ref().map_or(0, |w| w.hwnd),
                    window_title: resolved_win
                        .as_ref()
                        .map(|w| w.title.clone())
                        .unwrap_or(window),
                    session_label: label,
                    action,
                    trigger_kind,
                    in_minutes: in_min,
                    fire_at,
                    cron_expr: cron,
                    agy_quota_group: quota_group.as_deref().filter(|_| target_app.supports_agy_quota())
                        .map(AgyQuotaGroup::parse),
                    codex_limit_id: quota_group.filter(|_| target_app.supports_codex_quota()),
                    reset_margin_min,
                    prompt,
                    button_keywords,
                    button_wait_secs: wait_secs,
                    sidebar_side: sidebar.as_deref().map(SidebarSide::parse),
                    calibrated_point: None,
                    prefer_calibrated: false,
                    keep_awake,
                    fallback_to_prompt: fallback_prompt,
                    watch_interval_secs: watch_interval,
                    watch_continuous,
                    watch_idle_guard: !no_idle_guard,
                },
            )?;
            let next_str = sched
                .next_fire_at
                .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_else(|| "等待重置时间".into());
            println!(
                "已创建计划 {} | 目标: {} | 动作: {} | 下次触发: {}",
                short_id(&sched.id),
                sched.target_app.display_name(),
                sched.action.as_str(),
                next_str
            );
        }
        Command::List { all } => {
            let store = Store::open()?;
            let items = store.list_schedules(!all)?;
            if items.is_empty() {
                println!("当前没有{}计划。", if all { "" } else { "待执行" });
            } else {
                for s in items {
                    let fire = s
                        .next_fire_at
                        .map(|t| t.with_timezone(&Local).format("%m-%d %H:%M:%S").to_string())
                        .unwrap_or_else(|| "-".into());
                    let extra = if s.trigger_kind == TriggerKind::WatchButton {
                        format!(
                            " watch={}s{}",
                            s.watch_interval_secs,
                            if s.watch_continuous { "(持续)" } else { "" }
                        )
                    } else if s.trigger_kind == TriggerKind::CodexQuotaReset {
                        format!(" 额度组={} 缓冲={}min", s.codex_limit_id, s.reset_margin_min)
                    } else if let Some(c) = s.cron_expr.as_deref() {
                        format!(" cron=\"{c}\"")
                    } else {
                        String::new()
                    };
                    println!(
                        "{} [{:13}] {:20} {:20} 下次:{}{} | {} {}",
                        short_id(&s.id),
                        s.state.as_str(),
                        s.target_app.display_name(),
                        s.action.as_str(),
                        fire,
                        extra,
                        s.window_title,
                        s.last_message.as_deref().unwrap_or("")
                    );
                }
            }
        }
        Command::Cancel { id } => {
            let store = Store::open()?;
            if store.cancel_schedule(&id)? {
                println!("已取消计划 {id}");
            } else {
                println!("未找到可取消的活跃计划 {id}");
            }
        }
        Command::Delete { id } => {
            let store = Store::open()?;
            if store.delete_schedule(&id)? {
                println!("已删除计划 {id}");
            } else {
                println!("未找到计划 {id}");
            }
        }
        Command::Trigger { id, dry_run } => {
            let store = Store::open()?;
            let res = scheduler::trigger_now(&store, &id, dry_run)?;
            println!(
                "[{}] {} | {}",
                if res.success { "OK" } else { "FAILED" },
                res.action_taken,
                res.detail
            );
        }
        Command::Log { limit } => {
            let store = Store::open()?;
            let logs = store.list_run_logs(limit)?;
            if logs.is_empty() {
                println!("暂无执行记录。");
            } else {
                for l in logs {
                    println!(
                        "{} [{}] {} ({}) | {}",
                        l.started_at.with_timezone(&Local).format("%m-%d %H:%M:%S"),
                        if l.success { "OK" } else { "ERR" },
                        l.target_app.display_name(),
                        l.action_taken,
                        l.detail
                    );
                }
            }
        }
        Command::Run { once, dry_run } => {
            let store = Store::open()?;
            let mut sched = Scheduler::new(store, dry_run);
            if once {
                let n = sched.tick()?;
                println!("单次调度完成，处理 {n} 条计划。");
            } else {
                println!("Auto-Resume 调度器已启动（Ctrl+C 退出）...");
                loop {
                    if let Err(e) = sched.tick() {
                        eprintln!("[scheduler error] {e:#}");
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
        Command::CronCheck { expr } => {
            let next = cron_expr::preview_next(&expr, 5)?;
            println!("Cron '{}' 未来 5 次本地触发时间：", expr);
            for dt in next {
                println!("  {}", dt.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S"));
            }
        }
        Command::Doctor => {
            println!("数据目录: {}", paths::data_dir()?.display());
            println!("数据库:   {}", paths::db_path()?.display());
            println!(
                "开机自启: {}",
                if platform::login_item_enabled() {
                    "已开启"
                } else {
                    "未开启"
                }
            );
            match quota::resolve_codex_cli() {
                Some(cli) => println!("Codex CLI: {}", cli.display()),
                None => println!("Codex CLI: 未找到（可设置 AUTORESUME_CODEX_CLI）"),
            }
            let snap = quota::read_agy_quota();
            println!(
                "AGY CLI:  {}",
                if snap.available {
                    format!("可用 ({})", snap.cli_path.as_deref().unwrap_or("agy"))
                } else {
                    format!("不可用 ({})", snap.error.as_deref().unwrap_or(""))
                }
            );
            let wins = platform::list_target_windows();
            println!("运行中目标窗口: {} 个", wins.len());
            for w in wins {
                println!(
                    "  - {} [{}] HWND={} ({})",
                    w.target_app.display_name(),
                    w.process_name,
                    w.hwnd,
                    w.title
                );
            }
        }
    }
    Ok(())
}
