use crate::model::{CalibratedPoint, ResumeAction, RunLog, Schedule, TargetApp, WindowInfo};
use crate::platform;
use crate::store::Store;
use chrono::Utc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

// Manual and scheduled actions in this process share one keyboard, mouse and clipboard.
static DESKTOP_INPUT: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone)]
pub struct ExecutionOutcome {
    pub success: bool,
    pub action_taken: String,
    pub detail: String,
    pub window_title: String,
}

/// Execute a due schedule against its bound Antigravity / Codex / VS Code window.
pub fn execute_schedule(schedule: &Schedule, store: &Store, dry_run: bool) -> ExecutionOutcome {
    let _input = (!dry_run).then(|| DESKTOP_INPUT.lock().unwrap_or_else(|e| e.into_inner()));
    let started_at = Utc::now();
    let outcome = execute_inner(schedule, store, dry_run);
    let finished_at = Utc::now();

    if !dry_run {
        let log = RunLog {
            id: Uuid::new_v4().to_string(),
            schedule_id: schedule.id.clone(),
            target_app: schedule.target_app,
            window_title: outcome.window_title.clone(),
            action_taken: outcome.action_taken.clone(),
            success: outcome.success,
            detail: outcome.detail.clone(),
            started_at,
            finished_at,
        };
        let _ = store.insert_run_log(&log);
    }
    outcome
}

fn execute_inner(schedule: &Schedule, store: &Store, dry_run: bool) -> ExecutionOutcome {
    let Some(win) = platform::resolve_target_window(
        schedule.window_hwnd,
        schedule.target_app,
        &schedule.window_title,
    ) else {
        return ExecutionOutcome {
            success: false,
            action_taken: "locate_window".into(),
            detail: format!(
                "未找到运行中的 {} 窗口（原绑定标题：{}），请保持目标应用处于打开状态",
                schedule.target_app.display_name(),
                if schedule.window_title.is_empty() {
                    "未指定"
                } else {
                    &schedule.window_title
                }
            ),
            window_title: schedule.window_title.clone(),
        };
    };

    let active_win = if dry_run {
        win
    } else {
        match platform::activate_window(win.hwnd) {
            Ok(w) => w,
            Err(e) => {
                return ExecutionOutcome {
                    success: false,
                    action_taken: "activate_window".into(),
                    detail: format!("激活目标窗口失败: {e:#}"),
                    window_title: win.title,
                };
            }
        }
    };

    // Fallback calibrated point: schedule-specific first, then app-level saved point.
    let saved_point = schedule
        .calibrated_point
        .clone()
        .or_else(|| store.load_target_point(schedule.target_app).ok().flatten());

    match schedule.action {
        ResumeAction::ClickButton => execute_click_button(
            schedule,
            &active_win,
            saved_point.as_ref(),
            dry_run,
            schedule.button_wait_secs.max(3),
            schedule.fallback_to_prompt,
        ),
        ResumeAction::SendPrompt => {
            execute_send_prompt(schedule, &active_win, saved_point.as_ref(), dry_run)
        }
        ResumeAction::ClickButtonOrPrompt => {
            // Quick probe (up to 4s) for a Retry/Continue button first; otherwise paste prompt into composer.
            let probe_secs = schedule.button_wait_secs.clamp(2, 5);
            let btn_res = try_click_uia_button(schedule, &active_win, dry_run, probe_secs);
            if btn_res.success {
                btn_res
            } else {
                execute_send_prompt(schedule, &active_win, saved_point.as_ref(), dry_run)
            }
        }
    }
}

fn execute_click_button(
    schedule: &Schedule,
    win: &WindowInfo,
    calibrated: Option<&CalibratedPoint>,
    dry_run: bool,
    wait_secs: u32,
    fallback_to_prompt: bool,
) -> ExecutionOutcome {
    if schedule.prefer_calibrated {
        if let Some(pt) = calibrated {
            return click_calibrated_point(win, pt, dry_run, "优先使用已标定按钮坐标");
        }
    }

    let uia_res = try_click_uia_button(schedule, win, dry_run, wait_secs);
    if uia_res.success {
        return uia_res;
    }

    if let Some(pt) = calibrated {
        return click_calibrated_point(
            win,
            pt,
            dry_run,
            "UIA 未匹配到按钮，已回退至标定坐标",
        );
    }

    if fallback_to_prompt {
        let prompt_res = execute_send_prompt(schedule, win, None, dry_run);
        if prompt_res.success {
            return ExecutionOutcome {
                success: true,
                action_taken: "fallback_send_prompt".into(),
                detail: format!("未找到按钮，已回退发送提示词：{}", prompt_res.detail),
                window_title: win.title.clone(),
            };
        }
    }

    uia_res
}

fn try_click_uia_button(
    schedule: &Schedule,
    win: &WindowInfo,
    dry_run: bool,
    wait_secs: u32,
) -> ExecutionOutcome {
    let keywords = if schedule.button_keywords.is_empty() {
        schedule.target_app.default_button_keywords()
    } else {
        schedule.button_keywords.clone()
    };
    let deadline = Instant::now() + Duration::from_secs(u64::from(wait_secs));
    let mut last_err = None;

    loop {
        match platform::find_button(win.hwnd, &keywords, schedule.target_app, schedule.sidebar_side)
        {
            Ok(Some(hit)) => {
                let (tx, ty) = hit.rect.human_target_point();
                if dry_run {
                    return ExecutionOutcome {
                        success: true,
                        action_taken: "dry_run_click_button".into(),
                        detail: format!(
                            "[演练] 匹配到按钮 '{}' ({}, 坐标 {},{})",
                            hit.name, hit.context, tx, ty
                        ),
                        window_title: win.title.clone(),
                    };
                }
                match platform::human_click_point(tx, ty) {
                    Ok(()) => {
                        return ExecutionOutcome {
                            success: true,
                            action_taken: "click_button".into(),
                            detail: format!(
                                "已模拟人类点击按钮 '{}'（坐标 {},{}，{}）",
                                hit.name, tx, ty, hit.context
                            ),
                            window_title: win.title.clone(),
                        };
                    }
                    Err(e) => {
                        return ExecutionOutcome {
                            success: false,
                            action_taken: "click_button".into(),
                            detail: format!("点击按钮 '{}' 失败: {e:#}", hit.name),
                            window_title: win.title.clone(),
                        };
                    }
                }
            }
            Ok(None) => {}
            Err(e) => last_err = Some(format!("{e:#}")),
        }

        if dry_run || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(1200));
    }

    let detail = if let Some(err) = last_err {
        format!(
            "等待 {}s 未找到按钮 [{}]（UIA 错误：{}）",
            wait_secs,
            keywords.join(" / "),
            err
        )
    } else {
        format!(
            "等待 {}s 未找到匹配按钮 [{}]，可在面板中点击「拾取坐标」作为兜底",
            wait_secs,
            keywords.join(" / ")
        )
    };
    ExecutionOutcome {
        success: false,
        action_taken: "click_button".into(),
        detail,
        window_title: win.title.clone(),
    }
}

fn click_calibrated_point(
    win: &WindowInfo,
    pt: &CalibratedPoint,
    dry_run: bool,
    reason: &str,
) -> ExecutionOutcome {
    let (tx, ty) = pt.to_screen_point(win.x, win.y, win.width, win.height, win.dpi_scale());
    if dry_run {
        return ExecutionOutcome {
            success: true,
            action_taken: "dry_run_click_calibrated".into(),
            detail: format!("[演练] {reason} -> 点击 ({tx},{ty})"),
            window_title: win.title.clone(),
        };
    }
    match platform::human_click_point(tx, ty) {
        Ok(()) => ExecutionOutcome {
            success: true,
            action_taken: "click_calibrated".into(),
            detail: format!("{reason}，已模拟人类点击坐标 ({tx},{ty})"),
            window_title: win.title.clone(),
        },
        Err(e) => ExecutionOutcome {
            success: false,
            action_taken: "click_calibrated".into(),
            detail: format!("点击标定坐标 ({tx},{ty}) 失败: {e:#}"),
            window_title: win.title.clone(),
        },
    }
}

fn execute_send_prompt(
    schedule: &Schedule,
    win: &WindowInfo,
    calibrated: Option<&CalibratedPoint>,
    dry_run: bool,
) -> ExecutionOutcome {
    let prompt = if schedule.prompt.trim().is_empty() {
        "继续"
    } else {
        schedule.prompt.trim()
    };

    let target_point: Option<(i32, i32, String)> = if schedule.prefer_calibrated {
        calibrated.map(|pt| {
            let (x, y) = pt.to_screen_point(win.x, win.y, win.width, win.height, win.dpi_scale());
            (x, y, "已标定输入框坐标".to_string())
        })
    } else {
        None
    };

    let resolved = target_point.or_else(|| {
        if let Ok(Some(hit)) =
            platform::find_chat_input(win.hwnd, schedule.target_app, schedule.sidebar_side)
        {
            let (x, y) = hit.rect.human_target_point();
            Some((x, y, format!("UIA 输入框 '{}' ({})", hit.name, hit.context)))
        } else {
            calibrated.map(|pt| {
                let (x, y) =
                    pt.to_screen_point(win.x, win.y, win.width, win.height, win.dpi_scale());
                (x, y, "已标定输入框坐标（UIA 回退）".to_string())
            })
        }
    });

    let Some((tx, ty, source)) = resolved else {
        let hint = if schedule.target_app.is_vscode() {
            "为防止误输入到代码编辑器，已安全中止。请在面板点击「拾取坐标」点一下 VS Code 侧边栏聊天输入框即可完成绑定。"
        } else if schedule.target_app == TargetApp::Antigravity {
            "未通过 UIA 定位到 Antigravity 聊天输入框，请点击「拾取坐标」标定一次输入框位置。"
        } else {
            "未通过 UIA 定位到聊天输入框，请点击「拾取坐标」标定一次输入框位置。"
        };
        return ExecutionOutcome {
            success: false,
            action_taken: "send_prompt".into(),
            detail: hint.into(),
            window_title: win.title.clone(),
        };
    };

    if dry_run {
        return ExecutionOutcome {
            success: true,
            action_taken: "dry_run_send_prompt".into(),
            detail: format!(
                "[演练] 定位到 {source} ({tx},{ty})，将粘贴并发送 '{}'",
                truncate_preview(prompt, 32)
            ),
            window_title: win.title.clone(),
        };
    }

    if let Err(e) = platform::human_click_point(tx, ty) {
        return ExecutionOutcome {
            success: false,
            action_taken: "send_prompt".into(),
            detail: format!("点击输入框 ({tx},{ty}) 失败: {e:#}"),
            window_title: win.title.clone(),
        };
    }

    std::thread::sleep(Duration::from_millis(160));
    match platform::paste_and_submit_prompt(prompt) {
        Ok(()) => ExecutionOutcome {
            success: true,
            action_taken: "send_prompt".into(),
            detail: format!(
                "已定位 {source} ({tx},{ty}) 并发送「{}」",
                truncate_preview(prompt, 32)
            ),
            window_title: win.title.clone(),
        },
        Err(e) => ExecutionOutcome {
            success: false,
            action_taken: "send_prompt".into(),
            detail: format!("发送提示词失败: {e:#}"),
            window_title: win.title.clone(),
        },
    }
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.chars().count() <= max_chars {
        clean
    } else {
        let mut out: String = clean.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}
