(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const $ = (id) => document.getElementById(id);

  let state = {
    open: false,
    dashboard: null,
    quotas: { agy: {}, codex: {} },
    submitting: false,
    selectedHwnd: 0,
    selectedTargetApp: "codex",
    vscodeExt: "vscode_antigravity",
    triggerKind: "countdown",
    activeBtab: "schedules",
    theme: "dark",
  };

  let toastTimer = null;
  function showToast(msg, ms = 3200) {
    const el = $("toast");
    el.textContent = msg;
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      el.hidden = true;
    }, ms);
  }

  function badgeOf(app) {
    switch (app) {
      case "antigravity": return "AGY";
      case "codex": return "Codex";
      case "vscode_antigravity": return "VS·AGY";
      case "vscode_codex": return "VS·Codex";
      default: return "APP";
    }
  }

  function defaultActionFor(app) {
    if (app === "codex") return "click_button";
    if (app === "antigravity") return "click_button_or_prompt";
    return "send_prompt";
  }

  function defaultButtonsFor(app) {
    if (app === "codex" || app === "vscode_codex") {
      return "Resume task, Resume, 继续任务, Continue task";
    }
    return "Retry, Try again, Continue, 重试, 继续";
  }

  function isVscode(app) {
    return app === "vscode_antigravity" || app === "vscode_codex";
  }

  function quotaSource() {
    const app = state.selectedTargetApp;
    return app === "codex" || app === "vscode_codex" ? "codex" : "agy";
  }

  function formatCountdown(iso) {
    if (!iso) return "";
    const diffSec = Math.max(0, Math.floor((new Date(iso).getTime() - Date.now()) / 1000));
    const h = Math.floor(diffSec / 3600);
    const m = Math.floor((diffSec % 3600) / 60);
    const s = diffSec % 60;
    const pad = (n) => String(n).padStart(2, "0");
    if (h > 0) return `${h}:${pad(m)}:${pad(s)}`;
    return `${pad(m)}:${pad(s)}`;
  }

  function formatLocalShort(iso) {
    if (!iso) return "-";
    const d = new Date(iso);
    const pad = (n) => String(n).padStart(2, "0");
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function setDefaultAtInput(addMins = 30) {
    const d = new Date(Date.now() + addMins * 60000);
    const pad = (n) => String(n).padStart(2, "0");
    $("at-datetime").value =
      `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function applyTheme(theme) {
    state.theme = theme === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", state.theme);
  }

  function syncPanelHeight() {
    if (!state.open) return;
    requestAnimationFrame(() => {
      const card = $("card");
      if (!card) return;
      const h = Math.ceil(card.getBoundingClientRect().height);
      if (h > 200) invoke("resize_panel", { height: h }).catch(() => {});
    });
  }

  function syncPillWidth() {
    if (state.open) return;
    requestAnimationFrame(() => {
      const pill = $("pill");
      if (!pill) return;
      const w = Math.ceil(pill.getBoundingClientRect().width);
      if (w >= 90) invoke("resize_pill", { width: w }).catch(() => {});
    });
  }

  function updatePillView() {
    const dash = state.dashboard;
    const activeWin = dash?.active_window;
    const app = activeWin?.target_app === "vscode_antigravity"
      ? state.vscodeExt
      : (activeWin?.target_app || state.selectedTargetApp);

    $("pill-app").textContent = badgeOf(app);

    const activeSchedules = (dash?.schedules || []).filter(
      (s) => s.state === "pending" || s.state === "waiting_reset"
    );
    const watchingCount = activeSchedules.filter((s) => s.trigger_kind === "watch_button").length;
    const nextTimed = activeSchedules
      .filter((s) => s.trigger_kind !== "watch_button" && s.next_fire_at)
      .sort((a, b) => new Date(a.next_fire_at) - new Date(b.next_fire_at))[0];

    const dot = $("pill-dot");
    dot.classList.remove("armed", "watching", "paused");
    if (dash?.scheduler_paused) {
      dot.classList.add("paused");
      $("pill-text").textContent = "已暂停";
      $("pill-countdown").hidden = true;
    } else if (nextTimed) {
      dot.classList.add(watchingCount > 0 ? "watching" : "armed");
      $("pill-text").textContent = watchingCount > 0 ? `监听+${activeSchedules.length - watchingCount}` : `${activeSchedules.length}条`;
      $("pill-countdown").textContent = formatCountdown(nextTimed.next_fire_at);
      $("pill-countdown").hidden = false;
    } else if (watchingCount > 0) {
      dot.classList.add("watching");
      $("pill-text").textContent = `静默监听 (${watchingCount})`;
      $("pill-countdown").hidden = true;
    } else {
      $("pill-text").textContent = "定时恢复";
      $("pill-countdown").hidden = true;
    }
    syncPillWidth();
  }

  function updateTargetControls(resetActionDefaults = false) {
    const app = state.selectedTargetApp;
    $("vscode-bar").hidden = !isVscode(app);
    $("vs-agy").classList.toggle("active", app === "vscode_antigravity");
    $("vs-codex").classList.toggle("active", app === "vscode_codex");
    $("sidebar-row").hidden = !isVscode(app);

    if (resetActionDefaults) {
      const defAction = defaultActionFor(app);
      $("action-select").value = defAction;
      $("btn-keywords").value = defaultButtonsFor(app);
      $("sidebar-side").value = app === "vscode_codex" ? "right" : "auto";
    }

    updateActionFields();
    updateCalibrationStatus();
    if (state.open) {
      const cache = state.quotas[quotaSource()];
      if (!cache.loading && (!cache.updated || Date.now() - cache.updated >= 60000)) {
        refreshQuota();
      } else if (resetActionDefaults) {
        renderQuota();
      }
    }
    syncPanelHeight();
  }

  function updateActionFields() {
    const act = $("action-select").value;
    $("cfg-button").hidden = act === "send_prompt";
    $("cfg-prompt").hidden = act === "click_button" && !$("fallback-prompt").checked;
    syncPanelHeight();
  }

  function updateCalibrationStatus() {
    const pts = state.dashboard?.calibrated_points || {};
    const pt = pts[state.selectedTargetApp];
    const hasPt = Boolean(pt);
    $("calib-status").hidden = !hasPt;
    $("prefer-calib-wrap").hidden = !hasPt;
    $("btn-clear-calib").hidden = !hasPt;
    if (hasPt) {
      $("calib-status").textContent = `已标定 (${Math.round(pt.rx * 100)}%, ${Math.round(pt.ry * 100)}%)`;
    }
  }

  function selectTriggerTab(kind) {
    const leavingWatch = state.triggerKind === "watch_button" && kind !== "watch_button";
    state.triggerKind = kind;
    document.querySelectorAll("#trigger-tabs .tab").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.trigger === kind);
    });
    ["countdown", "at", "cron", "quota_reset", "watch_button"].forEach((k) => {
      $(`pane-${k}`).hidden = k !== kind;
    });
    if (kind === "watch_button") {
      $("action-select").value = "click_button";
      updateActionFields();
      $("btn-schedule").textContent = "开始后台静默监听";
    } else {
      if (leavingWatch) {
        $("action-select").value = defaultActionFor(state.selectedTargetApp);
        updateActionFields();
      }
      $("btn-schedule").textContent = kind === "quota_reset" ? "预约重置后恢复" : "开始计时 · 预约";
    }
    if (kind === "cron") updateCronPreview();
    if (kind === "countdown") updateCountdownEta();
    updateQuotaEta();
    syncPanelHeight();
  }

  function updateCountdownEta() {
    const mins = parseFloat($("in-minutes").value);
    if (!Number.isFinite(mins) || mins <= 0) {
      $("countdown-eta").textContent = "";
      return;
    }
    const target = new Date(Date.now() + mins * 60000);
    $("countdown-eta").textContent = `预计 ${formatLocalShort(target.toISOString())}`;
  }

  async function updateCronPreview() {
    const expr = $("cron-input").value.trim();
    if (!expr) {
      $("cron-preview").textContent = "请输入 5 段或 6 段 Cron 表达式";
      return;
    }
    try {
      const next = await invoke("preview_cron", { expr });
      $("cron-preview").textContent = `下次触发：${next.join(" · ")}`;
    } catch (err) {
      $("cron-preview").textContent = `表达式无效：${err}`;
    }
  }

  async function refreshQuota() {
    const source = quotaSource();
    const cache = state.quotas[source];
    if (cache.loading) return;
    cache.loading = true;
    renderQuota();
    try {
      cache.data = await invoke(`get_${source}_quota`);
    } catch (err) {
      cache.data = { error: String(err), available: false };
    } finally {
      cache.loading = false;
      cache.updated = Date.now();
      if (source === quotaSource()) renderQuota();
    }
  }

  function renderQuota() {
    const source = quotaSource();
    const codex = source === "codex";
    const { data: q, loading } = state.quotas[source];
    const rows = $("quota-rows");
    $("quota-title").textContent = codex ? "Codex 剩余额度" : "AGY 剩余额度";
    $("quota-updated").textContent = q?.checked_at ? formatLocalShort(q.checked_at).slice(-5) + " 更新" : "";
    $("btn-refresh-quota").disabled = loading;
    $("btn-refresh-quota").textContent = loading ? "查询中…" : "↻ 刷新";
    $("agy-group-row").hidden = codex;
    $("codex-group-row").hidden = !codex || !(q?.groups?.length > 1);
    if (!q || q.available === false) {
      rows.textContent = loading ? "正在读取额度…" : (q?.error || "额度暂不可用");
    } else if (codex) {
      const cards = q.reset_cards == null ? "未知" : `${q.reset_cards} 张`;
      $("quota-title").textContent += ` · 重置卡 ${cards}`;
      const select = $("codex-group");
      const chosen = select.value || state.quotas.codex.selectedGroup;
      state.quotas.codex.selectedGroup = chosen;
      select.replaceChildren(...q.groups.map((g) => new Option(g.name, g.group)));
      if (chosen && q.groups.length && !q.groups.some((g) => g.group === chosen)) {
        // Never silently switch the user's intended meter after a refresh.
        select.add(new Option("原额度组不可用，请重新选择", ""), 0);
        select.value = "";
        $("codex-group-row").hidden = false;
      } else if (chosen) {
        select.value = chosen;
      }
      rows.innerHTML = q.groups.map((g) => {
        const label = q.groups.length > 1 || g.group !== "codex"
          ? `<div class="mini-label">${escapeHtml(g.name)}</div>` : "";
        return label + g.buckets.map((b) => {
          const pct = Math.round(b.remaining_fraction * 1000) / 10;
          const cls = pct === 0 ? "quota-zero" : (pct <= 20 ? "quota-low" : "");
          const windowName = escapeHtml(b.window);
          const reset = b.reset_time ? `重置 ${formatLocalShort(b.reset_time)}` : "暂无重置时间";
          return `<div class="quota-window">
            <span>${windowName}</span>
            <progress class="${cls}" value="${pct}" max="100" aria-label="${windowName}剩余额度"></progress>
            <strong class="${cls}">${pct}%</strong>
            <time>${reset}</time>
          </div>`;
        }).join("");
      }).join("") || "本次仅返回了重置卡信息";
    } else {
      rows.innerHTML = q.groups.map((g) => {
        const b5 = g.buckets.find((b) => b.window === "5h");
        const bw = g.buckets.find((b) => b.window === "weekly");
        const p5 = b5 ? Math.round(b5.remaining_fraction * 100) : 100;
        const pw = bw ? Math.round(bw.remaining_fraction * 100) : 100;
        const cls = p5 <= 1 || pw <= 1 ? "quota-zero" : (p5 <= 20 || pw <= 20 ? "quota-low" : "");
        const resetTxt = g.next_reset_time ? `重置 ${formatLocalShort(g.next_reset_time)}` : "满额";
        return `<div class="quota-line"><span>${g.group === "gemini" ? "Gemini" : "Claude/GPT"}</span><span class="${cls}">5h ${p5}% · 周 ${pw}% · ${resetTxt}</span></div>`;
      }).join("");
    }
    updateQuotaEta();
    syncPanelHeight();
  }

  function updateQuotaEta() {
    $("btn-schedule").disabled = state.submitting;
    if (state.triggerKind !== "quota_reset") return;
    const codex = quotaSource() === "codex";
    const { data, loading } = state.quotas[quotaSource()];
    const group = $(codex ? "codex-group" : "quota-group").value;
    const found = data?.groups?.find((g) => g.group === group);
    const reset = Date.parse(found?.next_reset_time);
    const eta = $("quota-gate-eta");
    if (!$("reset-margin").checkValidity()) {
      eta.textContent = "请输入 0–30 的整数";
      $("btn-schedule").disabled = true;
    } else if (codex && (loading || !(reset > Date.now()))) {
      eta.textContent = loading ? "正在查询…" : "暂无重置时间";
      $("btn-schedule").disabled = true;
    } else if (Number.isFinite(reset)) {
      const fire = new Date(reset + Number($("reset-margin").value || 2) * 60000);
      eta.textContent = `预计 ${formatLocalShort(fire.toISOString())}`;
    } else {
      eta.textContent = "当前无重置倒计时";
    }
  }

  function renderWindowDropdown(preferActive) {
    const sel = $("window-select");
    const wins = state.dashboard?.windows || [];
    const active = state.dashboard?.active_window;
    sel.innerHTML = "";

    if (wins.length === 0) {
      // Allow creating schedules even before opening target apps.
      [
        { hwnd: 0, app: "codex", label: "Codex 桌面端（未检测到窗口）" },
        { hwnd: 0, app: "antigravity", label: "Antigravity 桌面端（未检测到窗口）" },
        { hwnd: 0, app: state.vscodeExt, label: "VS Code 侧边栏（未检测到窗口）" },
      ].forEach((opt) => {
        const el = document.createElement("option");
        el.value = `${opt.hwnd}|${opt.app}`;
        el.textContent = opt.label;
        sel.appendChild(el);
      });
      state.selectedHwnd = 0;
      sel.value = `0|${state.selectedTargetApp}`;
      return;
    }

    wins.forEach((w) => {
      const el = document.createElement("option");
      const appVal = isVscode(w.target_app) ? state.vscodeExt : w.target_app;
      el.value = `${w.hwnd}|${appVal}`;
      const shortTitle = w.title.length > 34 ? `${w.title.slice(0, 34)}…` : w.title;
      el.textContent = `[${badgeOf(appVal)}] ${shortTitle}`;
      sel.appendChild(el);
    });

    const selected = !preferActive && wins.find((w) => w.hwnd === state.selectedHwnd);
    const preferred = selected || wins.find((w) => w.hwnd === active?.hwnd) || wins[0];
    if (preferred) {
      const appVal = isVscode(preferred.target_app) ? state.vscodeExt : preferred.target_app;
      const targetVal = `${preferred.hwnd}|${appVal}`;
      if ([...sel.options].some((o) => o.value === targetVal)) {
        sel.value = targetVal;
      }
      state.selectedHwnd = preferred.hwnd;
      state.selectedTargetApp = appVal;
    }
  }

  function renderSchedules() {
    const list = $("list-schedules");
    const items = state.dashboard?.schedules || [];
    const activeCount = items.filter((s) => s.state === "pending" || s.state === "waiting_reset").length;
    $("btab-schedules").textContent = `计划列表 (${activeCount})`;
    $("btn-toggle-global-pause").textContent = state.dashboard?.scheduler_paused ? "恢复调度" : "暂停调度";

    if (items.length === 0) {
      list.innerHTML = `<div class="empty-state">暂无预约计划 · 在上方设置倒计时、闹钟或 Cron 即可自动恢复</div>`;
      return;
    }

    list.innerHTML = items
      .slice(0, 20)
      .map((s) => {
        const isActive = s.state === "pending" || s.state === "waiting_reset";
        const isPaused = s.state === "paused";
        const isWatch = s.trigger_kind === "watch_button";
        const isCodexReset = s.trigger_kind === "codex_quota_reset";
        const cd = isActive && isWatch
          ? (s.last_message || `每 ${s.watch_interval_secs || 15}s 静默监听`)
          : (isActive && s.next_fire_at
              ? `剩 ${formatCountdown(s.next_fire_at)} (${formatLocalShort(s.next_fire_at)})`
              : (s.last_message || s.state));
        const actionDesc = s.action === "click_button"
          ? `点击按钮 [${(s.button_keywords || []).slice(0, 2).join("/")}]`
          : s.action === "send_prompt"
            ? `发送「${(s.prompt || "继续").slice(0, 14)}」`
            : `按钮优先/发「${(s.prompt || "继续").slice(0, 10)}」`;
        const extraBadge = isWatch
          ? ` · 静默监听 ${s.watch_interval_secs || 15}s${s.watch_continuous ? "(持续)" : ""}`
          : (s.cron_expr ? ` · Cron ${s.cron_expr}` : "");
        return `
          <div class="item-row">
            <div class="item-top">
              <span class="pill-badge">${badgeOf(s.target_app)}</span>
              <span class="item-title" title="${escapeHtml(s.window_title)}">${escapeHtml(s.window_title || s.target_app)}</span>
              <span class="status-tag st-${s.state}">${isActive && isWatch ? "监听中" : stateLabel(s.state)}</span>
            </div>
            <div class="item-meta">
              <span>${escapeHtml(actionDesc)}${escapeHtml(extraBadge)}</span>
              <span>${escapeHtml(cd)}</span>
            </div>
            ${isActive && isCodexReset ? `<div class="item-meta">${escapeHtml(s.codex_limit_id)} · ${escapeHtml(s.last_message)}</div>` : ""}
            <div class="item-actions">
              <button class="link-btn" data-act="trigger" data-id="${s.id}">▶ 立即执行</button>
              <button class="link-btn" data-act="dry" data-id="${s.id}">演练</button>
              ${isActive ? `<button class="link-btn" data-act="pause" data-id="${s.id}">暂停</button>` : ""}
              ${isPaused ? `<button class="link-btn" data-act="resume" data-id="${s.id}">恢复</button>` : ""}
              ${(isActive || isPaused) ? `<button class="link-btn danger" data-act="cancel" data-id="${s.id}">取消</button>` : `<button class="link-btn danger" data-act="delete" data-id="${s.id}">删除</button>`}
            </div>
          </div>
        `;
      })
      .join("");
  }

  function renderLogs() {
    const list = $("list-logs");
    const logs = state.dashboard?.logs || [];
    if (logs.length === 0) {
      list.innerHTML = `<div class="empty-state">暂无执行日志</div>`;
      return;
    }
    list.innerHTML = logs
      .map(
        (l) => `
      <div class="item-row">
        <div class="item-top">
          <span class="pill-badge">${badgeOf(l.target_app)}</span>
          <span class="item-title">${escapeHtml(l.window_title || l.action_taken)}</span>
          <span class="status-tag ${l.success ? "st-ok" : "st-err"}">${l.success ? "成功" : "失败"}</span>
        </div>
        <div class="item-meta">
          <span>${escapeHtml(l.detail)}</span>
          <span>${formatLocalShort(l.started_at)}</span>
        </div>
      </div>`
      )
      .join("");
  }

  function stateLabel(st) {
    switch (st) {
      case "pending": return "等待中";
      case "waiting_reset": return "等额度重置";
      case "running": return "执行中";
      case "completed": return "已完成";
      case "failed": return "失败";
      case "paused": return "已暂停";
      case "canceled": return "已取消";
      default: return st;
    }
  }

  function escapeHtml(s) {
    return String(s || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function updateFloatModeButton() {
    const free = Boolean(state.dashboard?.free_float);
    const btn = $("btn-float-mode");
    btn.textContent = free ? "📌" : "🧲";
    btn.classList.toggle("active", free);
    btn.title = free
      ? "当前：屏幕自由悬浮（不依附、不自动隐藏）· 点击切换为依附窗口"
      : "当前：自动依附目标窗口 · 点击切换为屏幕自由悬浮";
    $("pill").title = free
      ? "点击打开面板 · 自由悬浮模式（可拖到屏幕任意位置，不自动隐藏）"
      : "点击打开面板 · 拖动吸附到当前窗口任意边角";
  }

  async function refreshDashboard(resetDefaults = false) {
    try {
      const prevApp = state.selectedTargetApp;
      state.dashboard = await invoke("get_dashboard_state");
      applyTheme(state.dashboard.theme);
      updateFloatModeButton();
      renderWindowDropdown(resetDefaults);
      renderSchedules();
      renderLogs();
      updatePillView();
      updateTargetControls(resetDefaults || prevApp !== state.selectedTargetApp);
    } catch (err) {
      showToast(`刷新失败: ${err}`);
    }
  }

  async function openPanel() {
    state.open = true;
    $("pill-wrap").hidden = true;
    $("panel").hidden = false;
    setDefaultAtInput(30);
    await refreshDashboard(true);
    const h = Math.ceil($("card").getBoundingClientRect().height) || 520;
    await invoke("set_panel_open", { open: true, height: h });
    syncPanelHeight();
  }

  async function closePanel() {
    state.open = false;
    $("panel").hidden = true;
    $("pill-wrap").hidden = false;
    $("uia-drawer").hidden = true;
    await invoke("set_panel_open", { open: false, height: null });
    updatePillView();
  }

  // ---- Pill Click & Drag-to-Dock ----
  let dragInfo = null;
  $("pill").addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    dragInfo = {
      startX: e.screenX,
      startY: e.screenY,
      dragging: false,
      pointerId: e.pointerId,
    };
    $("pill").setPointerCapture(e.pointerId);
  });

  $("pill").addEventListener("pointermove", (e) => {
    if (!dragInfo) return;
    const dx = e.screenX - dragInfo.startX;
    const dy = e.screenY - dragInfo.startY;
    if (!dragInfo.dragging && Math.hypot(dx, dy) > 6) {
      dragInfo.dragging = true;
      invoke("drag_pill_start").catch(() => {});
    }
    if (dragInfo.dragging) {
      invoke("drag_pill_move", { dxCss: dx, dyCss: dy }).catch(() => {});
    }
  });

  $("pill").addEventListener("pointerup", (e) => {
    if (!dragInfo) return;
    const dx = e.screenX - dragInfo.startX;
    const dy = e.screenY - dragInfo.startY;
    const wasDragging = dragInfo.dragging;
    dragInfo = null;
    if (wasDragging) {
      invoke("drag_pill_end", { dxCss: dx, dyCss: dy }).catch(() => {});
    } else {
      openPanel();
    }
  });

  // ---- Panel Controls ----
  $("btn-close").addEventListener("click", closePanel);

  $("btn-float-mode").addEventListener("click", async () => {
    const next = !state.dashboard?.free_float;
    await invoke("set_free_float", { enabled: next });
    await refreshDashboard(false);
    showToast(next ? "已切换为屏幕自由悬浮（可任意拖动，切窗口不隐藏）" : "已切换为自动依附目标窗口模式");
  });

  $("btn-theme").addEventListener("click", async () => {
    const next = state.theme === "dark" ? "light" : "dark";
    applyTheme(next);
    await invoke("set_app_setting", { key: "ui_theme", value: next });
  });

  $("window-select").addEventListener("change", () => {
    const [hwndStr, app] = $("window-select").value.split("|");
    state.selectedHwnd = parseInt(hwndStr || "0", 10);
    state.selectedTargetApp = app || "codex";
    updateTargetControls(true);
  });

  $("vs-agy").addEventListener("click", () => {
    state.vscodeExt = "vscode_antigravity";
    state.selectedTargetApp = "vscode_antigravity";
    renderWindowDropdown(false);
    updateTargetControls(true);
  });

  $("vs-codex").addEventListener("click", () => {
    state.vscodeExt = "vscode_codex";
    state.selectedTargetApp = "vscode_codex";
    renderWindowDropdown(false);
    updateTargetControls(true);
  });

  $("btn-refresh-quota").addEventListener("click", refreshQuota);
  $("quota-group").addEventListener("change", updateQuotaEta);
  $("codex-group").addEventListener("change", updateQuotaEta);
  $("reset-margin").addEventListener("input", updateQuotaEta);

  document.querySelectorAll("#trigger-tabs .tab").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (!btn.disabled) selectTriggerTab(btn.dataset.trigger);
    });
  });

  document.querySelectorAll("#pane-countdown .chip").forEach((chip) => {
    chip.addEventListener("click", () => {
      document.querySelectorAll("#pane-countdown .chip").forEach((c) => c.classList.remove("active"));
      chip.classList.add("active");
      $("in-minutes").value = chip.dataset.min;
      updateCountdownEta();
    });
  });

  $("in-minutes").addEventListener("input", updateCountdownEta);

  $("at-plus-15").addEventListener("click", () => setDefaultAtInput(15));
  $("at-plus-60").addEventListener("click", () => setDefaultAtInput(60));

  $("cron-input").addEventListener("input", updateCronPreview);
  document.querySelectorAll(".cron-preset").forEach((btn) => {
    btn.addEventListener("click", () => {
      $("cron-input").value = btn.dataset.cron;
      updateCronPreview();
    });
  });

  document.querySelectorAll(".watch-chip").forEach((chip) => {
    chip.addEventListener("click", () => {
      document.querySelectorAll(".watch-chip").forEach((c) => c.classList.remove("active"));
      chip.classList.add("active");
      $("watch-interval").value = chip.dataset.sec;
    });
  });

  $("action-select").addEventListener("change", updateActionFields);
  $("fallback-prompt").addEventListener("change", updateActionFields);

  $("btn-pick-point").addEventListener("click", async () => {
    showToast("请直接左键点击目标窗口里的按钮或侧边栏输入框（ESC 取消）…", 5000);
    try {
      const res = await invoke("pick_target_point", { targetApp: state.selectedTargetApp });
      await refreshDashboard(false);
      showToast(res.message, 3800);
    } catch (err) {
      showToast(`拾取失败: ${err}`);
    }
  });

  $("btn-clear-calib").addEventListener("click", async () => {
    await invoke("clear_target_point", { targetApp: state.selectedTargetApp });
    await refreshDashboard(false);
    showToast("已清除该目标的标定坐标");
  });

  $("btn-inspect-uia").addEventListener("click", async () => {
    if (!state.selectedHwnd) {
      showToast("请先打开目标窗口再探测 UIA");
      return;
    }
    $("uia-drawer").hidden = false;
    $("uia-body").textContent = "正在读取 Windows UI Automation 控件树…";
    syncPanelHeight();
    try {
      const rep = await invoke("inspect_target_ui", { hwnd: state.selectedHwnd });
      const btnLines = rep.buttons.slice(0, 14).map((b) => `  [按钮] ${b.name} (${b.context || "main"})`);
      const inpLines = rep.inputs.slice(0, 10).map((i) => `  [输入] ${i.name} (${i.context || "main"})`);
      $("uia-title").textContent = `UIA 探测 (${rep.visited} 节点 · DPI ${rep.dpi})`;
      $("uia-body").textContent = [
        `按钮 (${rep.buttons.length}):`,
        ...(btnLines.length ? btnLines : ["  (未发现可见按钮)"]),
        `输入框 (${rep.inputs.length}):`,
        ...(inpLines.length ? inpLines : ["  (未发现可见输入框，可用「拾取坐标」绑定)"]),
      ].join("\n");
    } catch (err) {
      $("uia-body").textContent = `探测失败: ${err}`;
    }
    syncPanelHeight();
  });

  $("btn-close-uia").addEventListener("click", () => {
    $("uia-drawer").hidden = true;
    syncPanelHeight();
  });

  async function submitSchedule() {
    updateQuotaEta();
    if ($("btn-schedule").disabled) return;
    const isReset = state.triggerKind === "quota_reset";
    const source = quotaSource();
    const wins = state.dashboard?.windows || [];
    const winObj = wins.find((w) => w.hwnd === state.selectedHwnd);
    const req = {
      target_app: state.selectedTargetApp,
      window_hwnd: state.selectedHwnd,
      window_title: winObj ? winObj.title : "",
      session_label: "",
      action: $("action-select").value,
      trigger_kind: isReset ? `${source}_quota_reset` : state.triggerKind,
      in_minutes: state.triggerKind === "countdown" ? parseFloat($("in-minutes").value) : null,
      fire_at:
        state.triggerKind === "at" && $("at-datetime").value
          ? new Date($("at-datetime").value).toISOString()
          : null,
      cron_expr: state.triggerKind === "cron" ? $("cron-input").value.trim() : null,
      agy_quota_group: isReset && source === "agy" ? $("quota-group").value : null,
      codex_limit_id: isReset && source === "codex" ? $("codex-group").value : null,
      reset_margin_min: isReset ? Number($("reset-margin").value || 2) : null,
      prompt: $("prompt-text").value.trim() || "继续",
      button_keywords: $("btn-keywords")
        .value.split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      button_wait_secs: parseInt($("btn-wait").value || "45", 10),
      sidebar_side: $("sidebar-side").value,
      calibrated_point: null,
      prefer_calibrated: $("prefer-calib").checked,
      keep_awake: $("keep-awake").checked,
      fallback_to_prompt: $("fallback-prompt").checked,
      watch_interval_secs:
        state.triggerKind === "watch_button"
          ? parseInt($("watch-interval").value || "15", 10)
          : null,
      watch_continuous: $("watch-continuous").checked,
      watch_idle_guard: $("watch-idle-guard").checked,
    };

    state.submitting = true;
    $("btn-schedule").disabled = true;
    try {
      const created = await invoke("create_schedule", { req });
      await refreshDashboard(false);
      if (created.trigger_kind === "watch_button") {
        showToast(`已开启后台静默监听（每 ${created.watch_interval_secs}s 检测按钮）`);
      } else {
        showToast(`已预约成功！下次触发：${formatLocalShort(created.next_fire_at)}`);
      }
    } catch (err) {
      showToast(`预约失败：${err}`, 4200);
    } finally {
      state.submitting = false;
      updateQuotaEta();
    }
  }

  $("btn-schedule").addEventListener("click", submitSchedule);
  document.addEventListener("keydown", (e) => {
    if (!state.open) return;
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      submitSchedule();
    } else if (e.key === "Escape") {
      closePanel();
    }
  });

  document.querySelectorAll(".btab").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.activeBtab = btn.dataset.btab;
      document.querySelectorAll(".btab").forEach((b) => b.classList.toggle("active", b === btn));
      $("list-schedules").hidden = state.activeBtab !== "schedules";
      $("list-logs").hidden = state.activeBtab !== "logs";
      syncPanelHeight();
    });
  });

  $("btn-toggle-global-pause").addEventListener("click", async () => {
    const next = !state.dashboard?.scheduler_paused;
    await invoke("set_app_setting", { key: "scheduler_paused", value: next ? "true" : "false" });
    await refreshDashboard(false);
    showToast(next ? "已暂停所有自动恢复任务" : "已恢复自动调度");
  });

  let actionInFlight = false;
  $("list-schedules").addEventListener("click", async (e) => {
    const btn = e.target.closest("button[data-act]");
    if (!btn || actionInFlight) return;
    const id = btn.dataset.id;
    const act = btn.dataset.act;
    actionInFlight = true;
    btn.disabled = true;
    try {
      if (act === "cancel") {
        await invoke("cancel_schedule", { id });
        showToast("已取消计划");
      } else if (act === "delete") {
        await invoke("delete_schedule", { id });
      } else if (act === "pause") {
        await invoke("toggle_pause_schedule", { id, paused: true });
      } else if (act === "resume") {
        await invoke("toggle_pause_schedule", { id, paused: false });
      } else if (act === "trigger" || act === "dry") {
        const res = await invoke("trigger_schedule_now", { id, dryRun: act === "dry" });
        const prefix = act === "dry" ? "" : (res.success ? "已执行并清理原计划 · " : "");
        showToast(`${res.success ? "✓" : "✕"} ${prefix}${res.detail}`, 4800);
      }
      await refreshDashboard(false);
    } catch (err) {
      showToast(`操作失败: ${err}`);
    } finally {
      actionInFlight = false;
      btn.disabled = false;
    }
  });

  // ---- Backend Events ----
  listen("schedules-updated", () => refreshDashboard(false));
  listen("target-window-changed", (ev) => {
    if (!state.open && state.dashboard) {
      state.dashboard.active_window = ev.payload;
      updatePillView();
    }
  });
  listen("open-standalone-panel", () => openPanel());
  listen("panel-closed-by-blur", () => {
    state.open = false;
    $("panel").hidden = true;
    $("pill-wrap").hidden = false;
    updatePillView();
  });

  // Live 1-second countdown ticker + periodic status refresh while panel is open
  let tickCounter = 0;
  setInterval(() => {
    if (!state.dashboard) return;
    tickCounter += 1;
    if (!state.open) {
      updatePillView();
    } else {
      if (state.activeBtab === "schedules") renderSchedules();
      if (tickCounter % 5 === 0) refreshDashboard(false);
    }
  }, 1000);

  // Initial load
  setDefaultAtInput(30);
  updateCountdownEta();
  refreshDashboard(true);
})();
