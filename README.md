# AutoResume

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#环境要求与构建)

面向 **Google Antigravity**、**OpenAI Codex 桌面端** 与 **VS Code 侧边栏插件（Antigravity / Codex）** 的 Rust 自动恢复定时工具。

参考 [Rigel-Prometheus/auto-resume-for-codex](https://github.com/Rigel-Prometheus/auto-resume-for-codex) 的悬浮胶囊交互设计，使用 **Rust + Tauri v2 + Windows UI Automation (COM)** 实现：当长任务触发额度上限暂停后，你可以在对应窗口上点一下悬浮胶囊，设置**后台静默监听按钮**、**倒计时**、**定时闹钟**、**Cron 表达式**或 **Codex / AGY 额度重置自动触发**，到点后自动模拟人类点击 `Resume task` 按钮或向聊天框发送 `"继续"`。

---

## 三端适配逻辑

| 目标应用 | 限额后行为 | 默认恢复策略 | 推荐触发模式 |
| :--- | :--- | :--- | :--- |
| **Codex 桌面端**<br>(`ChatGPT.exe` / `Codex.exe`) | 新版额度恢复后，对话底部会出现 `You can now resume the task` 与黑色 **`▶ Resume task`** 按钮 | **模拟人类点击按钮**：通过 UIA 匹配 `Resume task` 按钮，贝塞尔曲线平滑移动鼠标并模拟真实按压释放点击（支持标定坐标与提示词兜底） | **Codex 额度重置** / 静默监听 / 倒计时 / 闹钟 / Cron |
| **Antigravity 桌面端**<br>(`Antigravity.exe`) | 基础额度耗尽（且未开 AI Credits 超额）后任务暂停，额度重置后**不会自动继续** | **按钮优先 / 否则发消息**：先探测 `Retry / Continue / 重试` 按钮；若无按钮则自动定位 `'消息输入框'` 并粘贴发送 `"继续"` | **AGY 额度重置**（直连 `agy usage --json` 自动读取 5h/周精确重置时间）或 倒计时 / 闹钟 / Cron |
| **VS Code 侧边栏**<br>(`Code.exe` · `Antigravity` / `Codex` 插件) | 侧边栏插件到达限额后停止，需在重置后重新输入一次 `"继续"` | **侧边栏安全输入并发送**：UIA 严格过滤 Monaco 代码编辑器、终端与搜索框，优先定位侧边栏聊天框；也可一键「拾取坐标」锁定相对位置 | **额度重置**（随插件切换 Codex 或 AGY）/ 倒计时 / 闹钟 / Cron |

---

## 核心特性

### 1. 五种触发模式
- **静默监听（Watch Button）**：后台通过只读 Windows UI Automation 按设定间隔（默认 15s）静默检测目标窗口是否出现 `Resume task` / `Retry` 等按钮，**轮询期间完全不抢前台焦点**。一旦检测到按钮出现，默认等待键鼠空闲 ≥ 3 秒（避免打断你正在其他窗口打字/操作），再自动切窗并模拟人类点击；支持**单次命中即完成**或**持续监听（冷却 60s）**。
- **倒计时（Countdown）**：快捷选择 `+5m / +15m / +30m / +1h / +3h / +5h` 或自定义分钟数。
- **定时闹钟（At）**：指定精确的本地日期时间触发。
- **Cron 表达式（Cron）**：支持标准 5 段（`分 时 日 月 周`）与 6 段秒级 Cron，面板实时预览未来 3 次本地触发时间，每次触发后自动续期下一次。
- **额度重置（After Reset）**。在 Codex 或 Antigravity 重置后等待设定的缓冲时间（默认 2 分钟，可设 0–30 分钟），再复查额度并尝试恢复任务。
  - **Codex** 通过本机 `codex app-server --listen stdio://` 调用 [`account/rateLimits/read`](https://developers.openai.com/codex/app-server/)。面板按实际窗口显示剩余比例、本地重置时间和可用重置卡数量。未提供卡数时显示「未知」。只查询，不消耗重置卡。
  - **Antigravity** 使用 `agy usage --json`，支持 Gemini 和 Claude/GPT 模型组。

### 2. 双模式悬浮胶囊与系统托盘
- **依附窗口模式（默认，🧲）**：切换至 Antigravity、Codex 或 VS Code 窗口时，悬浮胶囊自动吸附在目标窗口边缘并实时显示倒计时 / 监听状态，切到其他软件自动隐藏；拖动可吸附停靠到目标窗口 8 个边缘锚点并按应用分别记忆。
- **屏幕自由悬浮模式（📌）**：点击面板顶部 `🧲 / 📌` 按钮或在系统托盘勾选「屏幕自由悬浮（不依附隐藏）」，悬浮胶囊可拖放到屏幕任意位置常驻显示，切窗口不自动隐藏、也不强制吸附。
- **系统托盘**：支持随时打开面板、切换自由悬浮模式、一键暂停/恢复全部调度、开关 Windows 开机自启与重置悬浮位置。

### 3. 安全与防误触设计
- **VS Code 编辑器防污染保护**：若 UIA 未能在侧边栏容器内精确定位输入框且用户未标定坐标，执行器会**安全中止并记录日志**，绝不向代码编辑器误粘贴 `"继续"`。
- **缩放无关的「拾取坐标」**：点击面板中的「🎯 拾取坐标」后直接点一下目标按钮或侧边栏输入框，程序记录**最近窗口角锚定 + DPI 归一化偏移**，移动或缩放窗口后依然准确命中。
- **剪贴板无损恢复**：发送中文/多行提示词采用 `CF_UNICODETEXT` 剪贴板粘贴 + `Enter`（避免输入法中英文状态异常），发送后自动还原原有剪贴板文本。
- **防空闲休眠**：存在活跃计划或静默监听任务时，自动通过 Win32 `PowerCreateRequest(PowerRequestSystemRequired)` 保持系统唤醒（无需管理员权限）。
- **本地存储**。计划、坐标与执行日志保存在 SQLite（`%LOCALAPPDATA%\autoresume\state.db`）。额度查询由本机对应的 CLI 联网完成，AutoResume 不读取或保存登录令牌。

---

## 环境要求与构建

- **操作系统**：Windows 10 / 11（需已安装系统内置 Microsoft Edge WebView2 运行时）
- **工具链**：Rust（`cargo`，支持 `x86_64-pc-windows-msvc` 与 `x86_64-pc-windows-gnu`）
- **额度查询（可选）**。Codex 需通过 ChatGPT 登录本机 Codex CLI 或桌面端配套 CLI。Antigravity 需安装并登录官方 `agy` CLI。其余触发方式不依赖额度接口。

```powershell
# 运行单元测试
cargo test --workspace

# 编译 Release 版本（桌面悬浮应用 + CLI）
cargo build --release --workspace
```

编译产物位于 `target\release\`：
- `autoresume-desktop.exe`：桌面悬浮胶囊与系统托盘主程序
- `WebView2Loader.dll`：GNU 工具链下 WebView2 动态加载器（若将 `autoresume-desktop.exe` 复制到其他目录运行，请务必把同目录下的 `WebView2Loader.dll` 一并带上）
- `autoresume.exe`：命令行管理工具

---

## 使用说明

### 桌面端快速上手
1. 双击运行 `target\release\autoresume-desktop.exe`（程序将常驻系统托盘）。
2. 切到 **Codex (`ChatGPT`)**、**Antigravity** 或 **VS Code** 窗口，窗口右上角会自动出现悬浮胶囊。
3. 点击悬浮胶囊打开预约卡片：
   - **Codex**。点击「额度重置」，选择额度组（仅多个组时显示），设置缓冲分钟数并预约。默认点击 `Resume task`。如果没有有效的重置时间，可以改用「静默监听」，并保持目标窗口未最小化。
   - 在 **Antigravity** 中选择「额度重置」，选择 Gemini 或 Claude/GPT 模型组并点击「预约重置后恢复」。
   - **VS Code**：顶部切换 `Antigravity 侧边栏` 或 `Codex 侧边栏`，建议首次点一下 **「🔍 探测 UIA」** 或 **「🎯 拾取坐标」** 点选一次侧边栏输入框，再用列表中的 **「演练」** 验证命中效果。

### 同时预约 Codex 和 Antigravity

1. 在窗口列表中选择 Codex，设置触发方式和动作，创建第一条计划。
2. 在同一个面板选择 Antigravity，再创建第二条计划。两个窗口可以使用不同的时间、模型组和恢复动作。
3. 在计划列表中分别暂停、恢复或取消。托盘的全局暂停对全部计划生效。

只需运行一个 AutoResume 桌面端。两个计划独立计时。同一轮调度中有多条计划到期时，程序按顺序操作窗口，前一个任务等待按钮的时间可能推迟下一个任务。请将两个窗口分别停留在要恢复的对话上。

### Codex 额度和自动恢复

桌面端与 VS Code 侧边栏都查询本机 CLI 当前登录的账号。若多个客户端使用不同账号，预约前请核对登录状态。展开面板时查询并缓存约 1 分钟，支持手动刷新。收起面板后停止界面轮询，已预约任务仍会到点复查。

- 窗口通常为 5 小时和 7 天，实际时长以接口为准。有窗口耗尽时等待已耗尽窗口中最晚的重置时间。均有余量时预约最近一次重置。
- 预约时会重新查询，缺少有效重置时间时不创建计划。到点后，只有指定额度组确认可用才执行。仍受限时等待新的重置时间。查询失败、额度组丢失或缺少新时间时，90 秒后复查。手动「立即执行」仍会跳过等待。
- 查询程序依次查找 `AUTORESUME_CODEX_CLI` 指定的可执行文件、`PATH` 中的 `codex.exe`、`%LOCALAPPDATA%\OpenAI\Codex\bin\*\codex.exe`（按修改时间取最新）。手动指定的路径无效时会报错。单次查询超时为 15 秒。

### CLI 命令行参考

```powershell
# 查看当前打开的受支持窗口（加 --inspect 探测 UIA 按钮与输入框）
autoresume detect
autoresume detect --inspect

# 查看 Antigravity 实时额度与精确重置时间
autoresume quota

# 查看 Codex 额度，或输出 JSON 供脚本使用
autoresume quota --app codex
autoresume quota --app vscode-codex --json

# 按额度重置预约，默认额度组为 codex，其他组使用查询结果中的组 ID
autoresume schedule --app codex --after-reset --reset-margin-min 2
autoresume schedule --app vscode-codex --after-reset --quota-group codex

# 若桌面端未运行，保持 CLI 调度器运行以执行已预约的任务
autoresume run

# Codex：开启后台静默监听 Resume task 按钮（每 15 秒检测一次，单次命中即完成）
autoresume schedule --app codex --watch-button --watch-interval 15

# Codex：持续静默监听（每次点击后冷却 60 秒继续监听）
autoresume schedule --app codex --watch-button --watch-interval 15 --watch-continuous

# Codex：30 分钟后模拟人类点击 Resume task 按钮
autoresume schedule --app codex --in-min 30 --action click --buttons "Resume task,Resume"

# Antigravity：读取 Gemini 额度重置时间并在重置后自动继续
autoresume schedule --app antigravity --after-reset --quota-group gemini --prompt "继续"

# VS Code Codex 侧边栏：每 5 小时自动发送一次 "继续"
autoresume schedule --app vscode-codex --cron "0 */5 * * *" --sidebar right --prompt "继续"

# 查看计划、只读演练测试、执行日志与环境体检
autoresume list --all
autoresume trigger <计划ID前缀> --dry-run
autoresume cancel <计划ID前缀>
autoresume log --limit 20
autoresume cron-check "0 */5 * * *"
autoresume doctor
```

### 环境变量

| 变量 | 用途 |
| --- | --- |
| `AUTORESUME_HOME` | 数据目录，默认位于 `%LOCALAPPDATA%\autoresume` |
| `AUTORESUME_CODEX_PROCESS` | 识别 Codex 桌面窗口的进程名，多个名称用逗号分隔 |
| `AUTORESUME_CODEX_CLI` | 查询 Codex 额度的 `codex.exe` 路径 |
| `AUTORESUME_AGY_CLI` | 查询 Antigravity 额度的 `agy.exe` 路径 |

---

## 项目结构

```text
├── src/
│   ├── model.rs         # 目标应用、触发模式、坐标锚定、计划与日志模型
│   ├── store.rs         # SQLite 持久化与原子认领
│   ├── cron_expr.rs     # 5/6 段 Cron 解析与本地时区推算
│   ├── quota.rs         # Antigravity `agy usage --json` 额度解析
│   ├── quota/codex.rs   # Codex app-server 查询、额度窗口与重置卡解析
│   ├── executor.rs      # 三端恢复执行器（按钮点击 / 提示词发送 / 演练）
│   ├── scheduler.rs     # 后台调度器、静默监听轮询与防休眠控制
│   ├── main.rs          # CLI 入口
│   └── platform/
│       ├── windows.rs   # Win32 窗口管理、贝塞尔鼠标模拟、剪贴板、空闲检测、开机自启
│       └── uia.rs       # Windows UI Automation (COM) 按钮与侧边栏输入框定位
└── desktop/
    ├── src/main.rs      # Tauri v2 悬浮胶囊跟随、拖动吸附、系统托盘与 IPC
    └── ui/              # 纯原生 HTML / CSS / JS 悬浮胶囊与控制面板
```

---

## 免责声明与许可证

本项目为独立开源工具，与 Google、OpenAI 或 Microsoft 无关联。

基于 **[MIT License](LICENSE)** 开源。
