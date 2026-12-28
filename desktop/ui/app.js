(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const $ = (id) => document.getElementById(id);

  const state = {
    open: false,
    dashboard: null,
    quotas: { agy: {}, codex: {} },
    submitting: false,
    selectedHwnd: 0,
    selectedTargetApp: "codex",
    vscodeExt: "vscode_antigravity",
    triggerKind: "countdown",
    activeBtab: "schedules",
    theme: "light",
    drafts: new Map(),
    windows: new Map(),
    editing: null,
    quotaGroup: null,
    expanded: new Set(),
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

  const paths = {
    brand: "M16.5 3.9a9.25 9.25 0 1 1-9 0",
    codex: "m4 6 6 6-6 6m8-1h8",
    antigravity: "M2 18c5 0 5-13 10-13s5 13 10 13M8.5 16l3.5-4 3.5 4",
    vscode: "m3 7 3-2 14 12V3l-4 2L3 17l3 2 10-9m4 7v4l-4-2L3 7",
    window: "M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM3 9h18M6 6.5h.2M9 6.5h.2",
    pin: "m13 3 8 8m-7-7L8 9l-3 .5-2 2L12.5 21l2-2 .5-3 5-6M8 16l-5 5",
    moon: "M20.5 14.5A9 9 0 0 1 9.5 3.5a9 9 0 1 0 11 11Z",
    sun: "M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5",
    minus: "M4 12h16",
    plus: "M4 12h16M12 4v16",
    refresh: "M20 5v5h-5m5 0a8 8 0 1 0-.8 6",
    down: "m6 9 6 6 6-6",
    target: "M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0ZM12 2v5m0 10v5M2 12h5m10 0h5M12 12h.1",
    scan: "M4 8V4h4m8 0h4v4m0 8v4h-4m-8 0H4v-4M2 12h20",
    x: "M5 5l14 14m0-14L5 19",
    pause: "M8 5v14m8-14v14",
    play: "M6 4v16l13-8Z",
  };
  function icon(name) {
    const play = name === "brand" ? '<path stroke="none" fill="currentColor" d="M9 6.5v11l9-5.5Z"/>' : "";
    return `<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${name === "brand" ? 2.6 : 1.8}" stroke-linecap="round" stroke-linejoin="round"><path d="${paths[name]}"/>${play}</svg>`;
  }
  document.querySelectorAll("[data-icon]").forEach((el) => { el.innerHTML = icon(el.dataset.icon); });

  const appNames = { codex: "Codex", antigravity: "Antigravity", vscode_codex: "VS · Codex", vscode_antigravity: "VS · AGY" };
  const hostOf = (app) => isVscode(app) ? "vscode" : app;
  const isLive = (s) => ["pending", "waiting_reset", "running"].includes(s.state);
  const isListed = (s) => isLive(s) || s.state === "paused";
  const taskTime = (s) => s.trigger_kind !== "watch_button" && s.next_fire_at ? Date.parse(s.next_fire_at) : Infinity;
  const press = (el, active) => el.setAttribute("aria-pressed", String(active));

  function applyTheme(theme) {
    state.theme = theme === "dark" ? "dark" : "light";
    document.documentElement.dataset.theme = state.theme;
    $("btn-theme").innerHTML = icon(state.theme === "dark" ? "sun" : "moon");
  }

  let pendingResize = 0;
  let lastHeight = 0;
  function panelHeight() {
    $("card").style.maxHeight = `${Math.max(280, Math.min(760, screen.availHeight - 60))}px`;
    return Math.ceil($("card").getBoundingClientRect().height);
  }
  function syncPanelHeight() {
    if (!state.open || pendingResize) return;
    pendingResize = requestAnimationFrame(() => {
      pendingResize = 0;
      if (!state.open) return;
      const height = panelHeight();
      if (height > 200 && height !== lastHeight) {
        lastHeight = height;
        invoke("resize_panel", { height }).catch(() => {});
      }
    });
  }
  new ResizeObserver(syncPanelHeight).observe($("card"));

  function taskStatus(s) {
    if (s.state === "running") return "执行中";
    if (s.state === "paused") return "已暂停";
    if (s.trigger_kind === "watch_button") return "监听中";
    return s.next_fire_at ? formatCountdown(s.next_fire_at) : "等重置";
  }

  function updatePillView() {
    if (state.open) return;
    const dash = state.dashboard;
    const active = dash?.active_window?.target_app;
    const app = isVscode(active) ? state.vscodeExt : active || state.selectedTargetApp;
    const tasks = (dash?.schedules || []).filter(isListed).sort((a, b) =>
      Number(isLive(b)) - Number(isLive(a)) || taskTime(a) - taskTime(b));
    const groups = new Map();
    for (const task of tasks) {
      if (!groups.has(task.target_app)) groups.set(task.target_app, []);
      groups.get(task.target_app).push(task);
    }
    const items = [...groups.entries()];
    let html = `<span class="pill-item">${badgeOf(app)}<span class="hint">添加任务</span></span>`;
    if (dash?.scheduler_paused) {
      html = '<span class="pill-item warn">调度已暂停</span>';
    } else if (items.length) {
      html = items.slice(0, 2).map(([key, group]) => {
        const count = group.length > 1 ? ` ×${group.length}` : "";
        return `<span class="pill-item">${badgeOf(key)}${count}<time>${taskStatus(group[0])}</time></span>`;
      }).join("") + (items.length > 2 ? `<small>+${items.length - 2}</small>` : "");
    }
    const content = $("pill-content");
    if (content.innerHTML !== html) content.innerHTML = html;
    const tips = tasks.map((s) => `${appNames[s.target_app]} · ${s.session_label || s.window_title || s.id.slice(0, 8)} · ${taskStatus(s)}`);
    $("pill").title = [...tips, "点击打开面板，拖动调整位置"].join("\n");
    syncPillWidth();
  }

  // Keep the entire unsaved form, including hidden fields, local to this app and HWND.
  const inputs = [...document.querySelectorAll(".setup input, .setup textarea, .setup select")]
    .filter((el) => !["window-select", "quota-group"].includes(el.id));
  const readForm = () => Object.fromEntries(inputs.map((el) =>
    [el.id, el.type === "checkbox" ? el.checked : el.value]));
  const defaults = readForm();

  function setAdvanced(open) {
    $("advanced").hidden = !open;
    $("more").setAttribute("aria-expanded", String(open));
    if (!open) $("uia-drawer").hidden = true;
    syncPanelHeight();
  }

  function switchTarget(app, hwnd) {
    const key = `${app}:${hwnd}`;
    if (state.editing === key) return;
    if (state.editing) {
      state.drafts.set(state.editing, {
        fields: readForm(), kind: state.triggerKind, advanced: !$("advanced").hidden,
        group: state.quotaGroup, previousAction: state.previousAction,
      });
    }
    state.editing = key;
    state.selectedTargetApp = app;
    state.selectedHwnd = hwnd;
    state.windows.set(hostOf(app), hwnd);
    if (isVscode(app)) state.vscodeExt = app;
    const draft = state.drafts.get(key);
    const fields = draft?.fields || {
      ...defaults, "action-select": defaultActionFor(app), "btn-keywords": defaultButtonsFor(app),
      "sidebar-side": app === "vscode_codex" ? "right" : "auto",
      "prompt-text": state.dashboard?.default_prompt || "继续",
    };
    for (const el of inputs) el[el.type === "checkbox" ? "checked" : "value"] = fields[el.id];
    if (!draft) setDefaultAtInput(30);
    state.quotaGroup = draft?.group || (quotaSource() === "agy" ? "gemini" : null);
    state.previousAction = draft?.previousAction || defaultActionFor(app);
    state.triggerKind = draft?.kind || "countdown";
    $("uia-drawer").hidden = true;
    setAdvanced(!!draft?.advanced);
    selectTriggerTab(state.triggerKind);
    renderQuota();
    if (state.open) ensureQuota();
  }

  function targetWindows(app) {
    return (state.dashboard?.windows || []).filter((w) => hostOf(w.target_app) === hostOf(app));
  }

  function selectApp(app, preferred) {
    const windows = targetWindows(app);
    const remembered = preferred ?? state.windows.get(hostOf(app));
    const win = windows.find((w) => w.hwnd === remembered) || windows[0];
    switchTarget(app, win?.hwnd || 0);
    renderTarget();
    updatePillView();
  }

  function renderTarget() {
    const app = state.selectedTargetApp;
    const windows = targetWindows(app);
    const sel = $("window-select");
    const options = windows.map((w) => [String(w.hwnd), w.title || appNames[app]]);
    const missing = !windows.some((w) => w.hwnd === state.selectedHwnd);
    if (missing) options.unshift([String(state.selectedHwnd), state.selectedHwnd
      ? "原窗口已关闭，请重新选择窗口" : "尚未绑定窗口，执行时自动查找"]);
    const serialized = JSON.stringify(options);
    if (sel.dataset.options !== serialized) {
      sel.replaceChildren(...options.map(([id, title]) => new Option(title, id)));
      sel.dataset.options = serialized;
    }
    sel.value = String(state.selectedHwnd);
    sel.title = sel.selectedOptions[0]?.text || "选择窗口";
    sel.parentElement.classList.toggle("missing", missing);
    $("btn-pick-point").disabled = missing;
    $("btn-inspect-uia").disabled = missing;
    $("vscode-bar").hidden = !isVscode(app);
    $("sidebar-row").hidden = !isVscode(app);
    press($("vs-agy"), app === "vscode_antigravity");
    press($("vs-codex"), app === "vscode_codex");
    document.querySelectorAll("[data-app]").forEach((btn) => {
      press(btn, hostOf(app) === btn.dataset.app);
      const n = (state.dashboard?.schedules || []).filter((s) => isListed(s) && hostOf(s.target_app) === btn.dataset.app).length;
      const count = btn.querySelector("small");
      count.textContent = n;
      count.hidden = !n;
    });
    updateCalibrationStatus();
    updateEta();
  }

  function updateActionFields() {
    const act = $("action-select").value;
    $("cfg-button").hidden = act === "send_prompt";
    $("wait-row").hidden = act !== "click_button";
    $("cfg-prompt").hidden = act === "click_button" && !$("fallback-prompt").checked;
    syncPanelHeight();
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
    if (kind === "watch_button" && state.triggerKind !== kind) {
      state.previousAction = $("action-select").value;
      $("action-select").value = "click_button";
    } else if (state.triggerKind === "watch_button" && kind !== state.triggerKind) {
      $("action-select").value = state.previousAction;
    }
    state.triggerKind = kind;
    document.querySelectorAll("[data-trigger]").forEach((btn) => {
      const active = btn.dataset.trigger === kind;
      press(btn, active);
      $(`pane-${btn.dataset.trigger}`).hidden = !active;
    });
    if (kind === "cron") updateCronPreview();
    updateActionFields();
    updateEta();
  }

  function selectedGroup() {
    return state.quotas[quotaSource()].data?.groups?.find((g) => g.group === state.quotaGroup);
  }

  function updateEta() {
    const kind = state.triggerKind;
    let hint = "";
    let allowed = !state.submitting && (!state.selectedHwnd ||
      targetWindows(state.selectedTargetApp).some((w) => w.hwnd === state.selectedHwnd));
    const eta = (ms) => `预计 ${formatLocalShort(new Date(ms))}`;
    if (kind === "countdown") {
      const mins = $("in-minutes").valueAsNumber;
      document.querySelectorAll("[data-min]").forEach((b) => press(b, Number(b.dataset.min) === mins));
      if ($("in-minutes").checkValidity() && Number.isFinite(new Date(Date.now() + mins * 60000).getTime())) {
        hint = eta(Date.now() + mins * 60000);
      } else {
        hint = "请填写有效分钟数";
        allowed = false;
      }
    } else if (kind === "at") {
      if (!(Date.parse($("at-datetime").value) > Date.now())) {
        allowed = false;
        hint = "请选择未来时间";
      }
    } else if (kind === "watch_button") {
      hint = "请保持窗口未最小化";
      const secs = $("watch-interval").valueAsNumber;
      document.querySelectorAll("[data-sec]").forEach((b) => press(b, Number(b.dataset.sec) === secs));
      allowed &&= $("watch-interval").checkValidity();
    } else if (kind === "quota_reset") {
      const group = selectedGroup();
      const cache = state.quotas[quotaSource()];
      const reset = Date.parse(group?.next_reset_time);
      $("reset-hint").textContent = group?.name || (quotaSource() === "agy" ? $("quota-group").selectedOptions[0]?.text : "");
      $("reset-hint").title = $("reset-hint").textContent;
      if (!$("reset-margin").checkValidity()) {
        hint = "请输入 0–30 分钟";
        allowed = false;
      } else if (cache.loading) {
        hint = "正在读取额度";
        allowed = false;
      } else if (reset > Date.now()) {
        hint = eta(reset + $("reset-margin").valueAsNumber * 60000);
      } else if (quotaSource() === "agy") {
        hint = "等待重置时间";
      } else {
        hint = "暂无重置时间";
        allowed = false;
      }
    }
    $("eta").textContent = hint;
    $("btn-schedule").disabled = !allowed;
    $("submit-label").textContent = state.submitting ? "正在添加…" : `添加 ${appNames[state.selectedTargetApp]} 任务`;
  }

  let cronRequest = 0;
  async function updateCronPreview() {
    const id = ++cronRequest;
    const expr = $("cron-input").value.trim();
    const preview = $("cron-preview");
    if (!expr) {
      preview.textContent = "请输入 Cron 表达式";
      return;
    }
    try {
      const next = await invoke("preview_cron", { expr });
      if (id === cronRequest) preview.textContent = `下次触发 ${next.join(" · ")}`;
    } catch (err) {
      if (id === cronRequest) preview.textContent = `表达式无效 ${err}`;
    }
  }

  function ensureQuota() {
    const cache = state.quotas[quotaSource()];
    if (!cache.updated || Date.now() - cache.updated >= 60000) refreshQuota();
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
    const codex = quotaSource() === "codex";
    const { data: q, loading } = state.quotas[quotaSource()];
    const rows = $("quota-rows");
    const groups = q?.groups || [];
    const select = $("quota-group");
    const choices = codex ? groups.map((g) => [g.group, g.name]) :
      [["gemini", "Gemini"], ["third_party", "Claude / GPT"]];
    if (!state.quotaGroup && choices.length) state.quotaGroup = choices[0][0];
    const missing = codex && choices.length && !selectedGroup();
    if (missing) choices.unshift(["", "请重新选择"]);
    select.replaceChildren(...choices.map(([id, name]) => new Option(name, id)));
    select.value = missing ? "" : state.quotaGroup || "";
    select.hidden = choices.length < 2;
    $("cards").hidden = !codex || !q || q.available === false;
    $("cards").textContent = q?.reset_cards == null ? "重置卡未知" : `重置卡 ${q.reset_cards}`;
    $("quota-updated").textContent = q?.checked_at ? formatLocalShort(q.checked_at).slice(-5) + " 更新" : "";
    $("btn-refresh-quota").disabled = !!loading;
    const group = selectedGroup();
    if (!q || q.available === false) {
      rows.textContent = loading ? "正在读取额度…" : (q?.error || "额度暂不可用");
    } else if (!group?.buckets.length) {
      rows.textContent = missing ? "原额度组不可用，请重新选择。" : "当前账号未提供该组额度";
    } else {
      rows.innerHTML = group.buckets.map((b) => {
        const pct = Math.round(b.remaining_fraction * 1000) / 10;
        const cls = pct === 0 ? "none" : (pct <= 20 ? "low" : "");
        const period = escapeHtml(({weekly:"7 天", "5h":"5 小时", daily:"1 天"})[b.window] || b.window || b.name);
        const reset = b.reset_time ? `重置 ${formatLocalShort(b.reset_time)}` : "暂无重置时间";
        return `<div class="quota-line ${cls}"><span>${period}</span>
          <progress value="${pct}" max="100" aria-label="${period}剩余额度"></progress>
          <b>${pct}%</b><time>${reset}</time></div>`;
      }).join("");
    }
    updateEta();
    syncPanelHeight();
  }

  const triggerNames = {
    countdown: "倒计时", at: "定时", cron: "Cron", watch_button: "静默监听",
    agy_quota_reset: "额度重置", codex_quota_reset: "额度重置",
  };
  function actionButton(s, act, title, symbol) {
    const name = escapeHtml(`${title} ${appNames[s.target_app]} ${s.session_label || s.window_title}`.trim());
    const cls = symbol ? "icon" : `text-btn ${["cancel","delete"].includes(act) ? "danger" : ""}`;
    const expanded = act === "expand" ? `aria-expanded="${state.expanded.has(s.id)}"` : "";
    return `<button class="${cls}" data-id="${escapeHtml(s.id)}" data-act="${act}" title="${title}" aria-label="${name}" ${expanded}>${
      symbol ? `<i data-icon="${symbol}">${icon(symbol)}</i>` : title}</button>`;
  }

  function appSymbol(app) {
    return `<span class="symbol ${app}">${icon(hostOf(app))}</span>`;
  }

  function renderTask(s) {
    const live = isLive(s);
    const paused = s.state === "paused";
    const running = s.state === "running";
    const expand = state.expanded.has(s.id);
    const action = s.action === "click_button" ? "点击按钮" : s.action === "send_prompt" ? "发送提示词" : "按钮优先";
    const name = s.session_label || s.window_title;
    const trigger = triggerNames[s.trigger_kind];
    const group = s.trigger_kind === "agy_quota_reset"
      ? (s.agy_quota_group === "third_party" ? "Claude / GPT" : "Gemini")
      : s.trigger_kind === "codex_quota_reset" ? s.codex_limit_id : "";
    const rule = group ? `${trigger} · ${group} · 等待 ${s.reset_margin_min} 分钟`
      : s.trigger_kind === "watch_button" ? `每 ${s.watch_interval_secs} 秒${s.watch_continuous ? "持续" : ""}监听`
      : s.cron_expr || trigger;
    const next = s.next_fire_at && s.trigger_kind !== "watch_button" ? ` · ${formatLocalShort(s.next_fire_at)}` : "";
    const status = live || paused ? taskStatus(s) : stateLabel(s.state);
    const controls = running ? "" : paused ? actionButton(s,"resume","恢复","play") : live ? actionButton(s,"pause","暂停","pause") : "";
    const message = s.action === "click_button" ? (s.button_keywords || []).join(" / ") : s.prompt;
    return `<article class="entry" data-task="${escapeHtml(s.id)}">
      <div class="row">
        ${appSymbol(s.target_app)}
        <div class="grow">
          <div class="name" title="${escapeHtml(s.window_title)}">${appNames[s.target_app]}${name ? " · " + escapeHtml(name) : ""}</div>
          <div class="meta">${trigger} · ${action}${next}</div>
        </div>
        <time class="${paused ? "warn" : s.state === "failed" ? "danger" : ""}">${status}</time>
        ${controls}${actionButton(s,"expand",expand ? "收起" : "任务详情","down")}
      </div>
      ${expand ? `<div class="info">
        <div>${escapeHtml(s.window_title || "执行时自动查找窗口")}</div>
        <div>${escapeHtml(rule)} · ${escapeHtml(message)}</div>
        <div>${escapeHtml(s.last_message)}</div>
        ${running ? "" : `<div class="actions">
          ${actionButton(s,"dry","演练")}${actionButton(s,"trigger","立即执行")}
          <span class="space"></span>${live || paused ? actionButton(s,"cancel","取消任务") : actionButton(s,"delete","删除记录")}
        </div>`}
      </div>` : ""}
    </article>`;
  }

  let lastTasks = "";
  function renderSchedules(force = false) {
    const list = $("list-schedules");
    const items = state.dashboard?.schedules || [];
    const paused = state.dashboard?.scheduler_paused;
    $("paused").hidden = !paused;
    $("btn-toggle-global-pause").innerHTML = `${icon(paused ? "play" : "pause")}${paused ? "全部恢复" : "全部暂停"}`;
    const key = JSON.stringify(items);
    if (!force && key === lastTasks) return;
    lastTasks = key;
    const pending = items.filter(isListed).sort((a,b) => taskTime(a) - taskTime(b));
    // Older versions kept successful one-shots as "completed" schedules.
    // Their results are already available under 执行记录.
    const history = items.filter((s) => !isListed(s) && s.state !== "completed");
    $("count").textContent = pending.length;
    const html = pending.map(renderTask).join("") || '<div class="empty">暂无待执行任务</div>';
    const wasOpen = list.querySelector("details")?.open;
    list.innerHTML = html + (history.length ? `<details ${wasOpen ? "open" : ""}><summary>历史任务 · ${history.length}</summary>${history.map(renderTask).join("")}</details>` : "");
  }

  function tickTasks() {
    const byId = new Map(state.dashboard.schedules.map((s) => [s.id, s]));
    for (const row of $("list-schedules").querySelectorAll("[data-task]")) {
      const task = byId.get(row.dataset.task);
      if (task && isLive(task)) row.querySelector("time").textContent = taskStatus(task);
    }
  }

  function renderLogs() {
    const logs = state.dashboard?.logs || [];
    $("list-logs").innerHTML = logs.map((l) => `<article class="entry">
      <div class="row">${appSymbol(l.target_app)}
        <div class="grow name">${appNames[l.target_app]} · ${escapeHtml(l.window_title || l.action_taken)}</div>
        <span class="${l.success ? "good" : "danger"}">${l.success ? "成功" : "失败"}</span>
        <span class="meta">${formatLocalShort(l.started_at)}</span>
      </div><div class="info">${escapeHtml(l.detail)}</div></article>`).join("") || '<div class="empty">暂无执行记录</div>';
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
    press(btn, free);
    btn.title = free ? "切换为依附窗口" : "切换为自由悬浮";
  }

  let dashboardRequest = 0;
  async function refreshDashboard(preferActive = false) {
    const id = ++dashboardRequest;
    try {
      const dash = await invoke("get_dashboard_state");
      if (id !== dashboardRequest) return;
      state.dashboard = dash;
      applyTheme(dash.theme);
      updateFloatModeButton();
      const active = dash.active_window;
      if (preferActive || !state.editing) {
        const app = active?.target_app || state.selectedTargetApp;
        selectApp(isVscode(app) ? state.vscodeExt : app, active?.hwnd);
      } else {
        renderTarget();
      }
      renderSchedules();
      renderLogs();
      updatePillView();
      if (state.open) {
        ensureQuota();
        syncPanelHeight();
      }
    } catch (err) {
      showToast(`刷新失败 ${err}`);
    }
  }

  async function openPanel() {
    state.open = true;
    $("pill-wrap").hidden = true;
    $("panel").hidden = false;
    await refreshDashboard(true);
    if (!state.open) return;
    renderQuota();
    lastHeight = panelHeight();
    await invoke("set_panel_open", { open: true, height: lastHeight });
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

  $("pill").addEventListener("click", (e) => { if (!e.detail && !state.open) openPanel(); });
  $("pill").addEventListener("pointercancel", () => { dragInfo = null; });
  document.querySelectorAll("[data-app]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const app = btn.dataset.app === "vscode" ? state.vscodeExt : btn.dataset.app;
      selectApp(app);
    });
  });
  $("window-select").addEventListener("change", () => {
    selectApp(state.selectedTargetApp, Number($("window-select").value));
  });
  $("vs-agy").addEventListener("click", () => selectApp("vscode_antigravity"));
  $("vs-codex").addEventListener("click", () => selectApp("vscode_codex"));
  $("btn-refresh-quota").addEventListener("click", refreshQuota);
  $("quota-group").addEventListener("change", () => {
    state.quotaGroup = $("quota-group").value;
    renderQuota();
  });
  $("more").addEventListener("click", () => setAdvanced($("advanced").hidden));
  document.querySelectorAll("[data-trigger]").forEach((btn) => {
    btn.addEventListener("click", () => selectTriggerTab(btn.dataset.trigger));
  });
  document.querySelectorAll("[data-min], [data-sec]").forEach((chip) => {
    chip.addEventListener("click", () => {
      const field = chip.dataset.min ? "in-minutes" : "watch-interval";
      $(field).value = chip.dataset.min || chip.dataset.sec;
      updateEta();
    });
  });
  ["reset-margin", "in-minutes", "watch-interval", "at-datetime"].forEach((id) =>
    $(id).addEventListener("input", updateEta));
  $("at-plus-15").addEventListener("click", () => { setDefaultAtInput(15); updateEta(); });
  $("at-plus-60").addEventListener("click", () => { setDefaultAtInput(60); updateEta(); });
  $("cron-input").addEventListener("input", updateCronPreview);
  $("cron-presets").addEventListener("change", () => {
    const preset = $("cron-presets");
    if (preset.value) {
      $("cron-input").value = preset.value;
      preset.value = "";
      updateCronPreview();
    }
  });
  $("action-select").addEventListener("change", updateActionFields);
  $("fallback-prompt").addEventListener("change", updateActionFields);

  $("btn-pick-point").addEventListener("click", async () => {
    showToast("请直接左键点击目标窗口里的按钮或侧边栏输入框（ESC 取消）…", 5000);
    try {
      const res = await invoke("pick_target_point", { targetApp: state.selectedTargetApp, hwnd: state.selectedHwnd });
      await refreshDashboard(false);
      showToast(res.message, 3800);
    } catch (err) {
      showToast(`拾取失败 ${err}`);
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
    updateEta();
    if ($("btn-schedule").disabled) return;
    if ($("action-select").value === "click_button" && !$("btn-wait").checkValidity()) {
      setAdvanced(true);
      $("btn-wait").reportValidity();
      return;
    }
    const isReset = state.triggerKind === "quota_reset";
    const source = quotaSource();
    const wins = state.dashboard?.windows || [];
    const winObj = wins.find((w) => w.hwnd === state.selectedHwnd);
    const req = {
      target_app: state.selectedTargetApp,
      window_hwnd: state.selectedHwnd,
      window_title: winObj ? winObj.title : "",
      session_label: $("task-label").value.trim(),
      action: $("action-select").value,
      trigger_kind: isReset ? `${source}_quota_reset` : state.triggerKind,
      in_minutes: state.triggerKind === "countdown" ? parseFloat($("in-minutes").value) : null,
      fire_at:
        state.triggerKind === "at" && $("at-datetime").value
          ? new Date($("at-datetime").value).toISOString()
          : null,
      cron_expr: state.triggerKind === "cron" ? $("cron-input").value.trim() : null,
      agy_quota_group: isReset && source === "agy" ? state.quotaGroup : null,
      codex_limit_id: isReset && source === "codex" ? state.quotaGroup : null,
      reset_margin_min: isReset ? Number($("reset-margin").value || 2) : null,
      prompt: $("prompt-text").value.trim() || "继续",
      button_keywords: $("btn-keywords")
        .value.split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      button_wait_secs: parseInt($("btn-wait").value || "45", 10),
      sidebar_side: $("sidebar-side").value,
      calibrated_point: null,
      prefer_calibrated: !$("prefer-calib-wrap").hidden && $("prefer-calib").checked,
      keep_awake: $("keep-awake").checked,
      fallback_to_prompt: $("action-select").value === "click_button" && $("fallback-prompt").checked,
      watch_interval_secs:
        state.triggerKind === "watch_button"
          ? parseInt($("watch-interval").value || "15", 10)
          : null,
      watch_continuous: $("watch-continuous").checked,
      watch_idle_guard: $("watch-idle-guard").checked,
    };

    state.submitting = true;
    updateEta();
    const key = state.editing;
    try {
      const created = await invoke("create_schedule", { req });
      if (state.editing === key && state.open) {
        showList("schedules");
        setAdvanced(false);
      }
      await refreshDashboard(false);
      const what = appNames[created.target_app];
      const when = created.trigger_kind === "watch_button" ? "已开启静默监听" :
        created.next_fire_at ? `已预约 ${formatLocalShort(created.next_fire_at)}` : "正在等待额度重置时间";
      showToast(`${what} ${when}`);
    } catch (err) {
      showToast(`预约失败 ${err}`, 4200);
    } finally {
      state.submitting = false;
      updateEta();
    }
  }

  $("btn-schedule").addEventListener("click", submitSchedule);
  document.addEventListener("keydown", (e) => {
    if (!state.open) return;
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !e.repeat && !e.isComposing) {
      e.preventDefault();
      submitSchedule();
    } else if (e.key === "Escape") {
      closePanel();
    }
  });

  function showList(tab) {
    state.activeBtab = tab;
    document.querySelectorAll("[data-btab]").forEach((btn) => press(btn, btn.dataset.btab === tab));
    $("list-schedules").hidden = tab !== "schedules";
    $("list-logs").hidden = tab !== "logs";
    syncPanelHeight();
  }
  document.querySelectorAll("[data-btab]").forEach((btn) => {
    btn.addEventListener("click", () => showList(btn.dataset.btab));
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
    if (act === "expand") {
      if (state.expanded.has(id)) state.expanded.delete(id);
      else state.expanded.add(id);
      renderSchedules(true);
      syncPanelHeight();
      return;
    }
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
        const prefix = act === "dry" ? "演练 · " : "";
        showToast(`${res.success ? "✓" : "✕"} ${prefix}${res.detail}`, 4800);
      }
      await refreshDashboard(false);
    } catch (err) {
      showToast(`操作失败 ${err}`);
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
      if (state.activeBtab === "schedules") tickTasks();
      updateEta();
    }
    if (tickCounter % (state.open ? 5 : 15) === 0) refreshDashboard(false);
  }, 1000);

  refreshDashboard(true);
})();
