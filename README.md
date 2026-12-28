# AutoResume

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#环境要求与构建)

AutoResume 是一款 Windows 桌面工具。它能在额度恢复、到达指定时间或检测到恢复按钮时，继续 Codex、Antigravity（AGY）和 VS Code 侧边栏中的任务。

## 最近更新 · 2026-12-28

- **一次性任务成功后自动删除。** 后台触发和「立即执行」遵循相同规则。可在「执行记录」查看结果，详见[任务执行后会怎样](#任务执行后会怎样)。
- **一个面板同时管理 Codex 和 AGY。** 新版面板支持浅色和深色主题，切换窗口时保留各自的设置。收起后可在悬浮胶囊上同时查看两边的倒计时。
- **支持查询 Codex 额度。** 可查看剩余比例、重置时间和可用重置卡数。按额度重置预约时，程序会在执行前再次检查所选额度组。

[快速开始](#快速开始) · [额度查询](#额度查询) · [环境要求与构建](#环境要求与构建) · [命令行](#命令行)

## 快速开始

1. 从源码安装时，先按[构建说明](#环境要求与构建)生成程序。已有旧版在运行时，先从系统托盘选择「退出」。
2. 运行 `target\release\autoresume-desktop.exe`，切到目标应用，点击窗口边缘的悬浮胶囊。也可以从系统托盘选择「打开 AutoResume 面板」。
3. 选择应用、窗口和触发方式，核对恢复动作后添加任务。首次使用时，建议展开任务详情，点「演练」检查目标。

### 同时设置 Codex 和 AGY 两个任务

1. 在 **Codex** 标签下选择对应窗口。选「倒计时」和「15m」，保留「点击恢复按钮」，点「添加 Codex 任务」。
2. 切到 **Antigravity** 标签并选择另一个窗口。在「剩余额度」选择 Gemini 或 Claude / GPT，再选「额度重置」。核对提示词和等待分钟数，点「添加 Antigravity 任务」。
3. 在底部 **全部任务** 查看两条任务。点击某一行的暂停或恢复按钮只影响该任务。展开右侧箭头可查看目标、规则，或进行演练、立即执行和取消。点击「全部暂停」会暂停整个调度器。

按上面的例子，15 分钟后如果 Codex 成功点击了恢复按钮，「全部任务」的数量会从 2 变成 1。AGY 继续等待额度重置，Codex 的点击结果可在「执行记录」中查看。

未提交的表单按应用和窗口分别保留到本次运行结束。已预约但尚未执行的任务保存在本机，重启后仍可查看。同一应用有多条任务时，胶囊会显示数量和优先执行的任务。

**只需运行一个 AutoResume 桌面端。** 两条任务独立计时。若同时到期，程序依次切窗并操作键鼠和剪贴板，前一条任务等待按钮时，后一条可能稍晚执行。暂停会保留原定触发时间，恢复时已到期的任务可能立即执行。

> 任务绑定的是窗口。请让每个窗口停留在需要继续的对话上。如果原窗口已关闭，程序只会尝试匹配同一应用中标题完全相符且唯一的窗口。创建时未绑定窗口的任务会在执行时自动查找目标。

### 面板与悬浮胶囊

- 顶部标签显示各应用的任务数。在「更多设置」中可以给任务命名、设置按钮关键字和等待时间，或使用「探测 UIA」和「拾取坐标」。
- 默认使用浅色主题，点击月亮或太阳切换并保存偏好。点击图钉可在依附窗口和自由悬浮之间切换。
- 依附模式会记住各应用的停靠位置，切到其他软件时自动隐藏。自由悬浮模式可拖到屏幕任意位置。系统托盘还支持全局暂停、开机自启和重置位置。
- 按 `Ctrl + Enter` 添加当前任务，按 `Esc` 收起面板。可在「执行记录」查看最近的结果。

## 恢复方式

| 目标 | 默认动作 | 使用建议 |
| --- | --- | --- |
| Codex 桌面端 | 点击 `Resume task` 等匹配按钮 | 有明确重置时间时选「额度重置」，否则可用「静默监听」 |
| Antigravity 桌面端 | 先找 `Retry` 或 `Continue`，找不到就发送提示词 | 核对使用的模型组，默认提示词为「继续」 |
| VS Code 侧边栏 | 向插件聊天框发送提示词 | 先选 Codex 或 Antigravity 插件，再核对侧边栏位置和输入框 |

| 触发方式 | 行为 |
| --- | --- |
| 倒计时 | 选择 5、15、30 分钟或 1、3、5 小时，也可自定义分钟数 |
| 定时 | 按本地日期和时间触发一次 |
| Cron | 使用 5 段或含秒的 6 段表达式，预览未来 3 次触发时间 |
| 额度重置 | 等到目标额度重置，再等待 0–30 分钟，默认 2 分钟，执行前复查 |
| 静默监听 | 默认每 15 秒通过 Windows UI Automation 检查按钮。保持目标窗口未最小化，检测期间不切窗。可以等待键鼠空闲 3 秒再切窗，持续监听时成功后冷却 60 秒 |

## 任务执行后会怎样

**「全部任务」用来管理预约，「执行记录」用来查看结果。** 成功表示 AutoResume 已执行点击或发送操作，目标应用中的工作进度仍需在对应对话中查看。

| 任务类型 | 执行成功 | 执行失败 |
| --- | --- | --- |
| 倒计时、定时、额度重置 | 自动删除该条预约 | 保留在「历史任务」，可查看原因或手动重试 |
| 单次静默监听 | 自动删除该条预约 | 后台点击失败时继续监听。手动执行失败时保留在「历史任务」 |
| 持续监听 | 冷却 60 秒后继续监听 | 按检测间隔重试，至少等待 15 秒 |
| Cron | 按表达式安排下一次执行 | 继续安排下一次执行。若无法计算下次时间，则保留失败记录 |

「演练」只探测目标，不会点击、发送或删除任务。**「立即执行」会跳过时间和额度等待**，成功后同样会删除一次性预约。自动复查时如果无法确认额度已恢复，预约会保留并等待下一次检查。

### 查找执行结果

桌面面板底部的「执行记录」显示最近 25 条结果，包括应用、时间、成功或失败状态和操作详情。需要查看更多记录时，在项目根目录运行以下命令。

```powershell
.\target\release\autoresume.exe log --limit 50
```

旧版留下的「已完成」条目在新版桌面列表中隐藏，原有数据仍保留在本机。用 `list --all` 仍可能看到这些旧条目。若桌面上仍出现带「已完成」标签的「计划列表」，请从托盘退出旧版，再启动新版，确认面板底部显示「全部任务」和「执行记录」。

## 额度查询

展开面板后按当前应用读取额度，结果缓存约 1 分钟，也可手动刷新。收起后停止面板轮询，调度器仍会复查已预约的任务。每次 CLI 查询限时 15 秒。桌面端和 VS Code 插件均使用相应 CLI 当前登录的账号，请先确认它与目标窗口的账号一致。

- **Codex** 通过本机 `codex app-server --listen stdio://` 调用 [`account/rateLimits/read`](https://developers.openai.com/codex/app-server/)。显示各时间窗口的剩余比例、重置时间和可用重置卡数。接口未返回卡数时显示「未知」。查询不会使用重置卡。
- **Antigravity** 通过 `agy usage --json` 获取 Gemini 和 Claude / GPT 两组额度。暂时没有重置时间时，任务可先进入等待状态，调度器每 90 秒尝试获取时间。

Codex 通常返回 5 小时和 7 天两个窗口，实际以接口为准。有窗口耗尽时，按已耗尽窗口中最晚的已知重置时间预约。均有余量时选最近一次重置。创建任务时会重新查询，缺少有效时间时可改用倒计时或静默监听。

两种应用的额度任务到期时都会复查指定额度组。若仍受限则顺延，若查询失败、找不到该组或没有新的重置时间则在 90 秒后再查。

## 运行与数据

- 通过 Windows UI Automation 定位控件。VS Code 会过滤代码编辑器、终端和搜索框，无法定位输入框且未标定坐标时会中止并记录原因。
- 「拾取坐标」只接受选定窗口内的点击。标定按应用或插件保存，使用窗口角点和 DPI 归一化偏移。布局变化后请重新演练。
- 发送提示词时会短暂使用剪贴板，并尝试恢复原有文本。勾选「防止休眠」可在任务等待期间请求系统保持唤醒。执行时需保持桌面已解锁。
- 任务、提示词、标定和日志存储在本机 SQLite 数据库 `%LOCALAPPDATA%\autoresume\state.db`。额度查询由本机 CLI 联网完成，AutoResume 不读取或保存登录令牌。

## 环境要求与构建

使用 Windows 10 / 11、Microsoft Edge WebView2 运行时和 Rust 工具链（MSVC 或 GNU）。额度查询需要已登录的 Codex CLI 或 Antigravity CLI。其他触发方式可独立使用。

```powershell
cargo test --workspace --locked
cargo build --release --workspace --locked
```

生成的桌面端 `autoresume-desktop.exe` 和命令行工具 `autoresume.exe` 位于 `target\release\`。GNU 构建如需复制到其他目录，请同时带上 `WebView2Loader.dll`。

## 命令行

下面的示例在项目根目录运行。桌面端已包含调度器，使用 CLI 创建计划后，无需同时运行第二个调度器。

```powershell
$cli = ".\target\release\autoresume.exe"

# 检查窗口和额度
& $cli detect --inspect
& $cli quota --app antigravity
& $cli quota --app codex
& $cli quota --app vscode-codex --json

# 同时添加两个计划
& $cli schedule --app codex --in-min 15 --action click
& $cli schedule --app antigravity --after-reset --quota-group gemini --prompt "继续"

# 其他触发方式示例，按需选择
& $cli schedule --app codex --after-reset --quota-group codex --reset-margin-min 2
& $cli schedule --app codex --watch-button --watch-interval 15 --watch-continuous
& $cli schedule --app vscode-codex --cron "0 */5 * * *" --sidebar right --prompt "继续"

# 查看任务，用实际 ID 前缀替换示例
& $cli list --all
& $cli trigger "计划ID前缀" --dry-run
& $cli cancel "计划ID前缀"
& $cli log --limit 20
& $cli cron-check "0 */5 * * *"
& $cli doctor

# 仅在桌面端未运行时启动 CLI 调度器
& $cli run
```

## 环境变量

| 变量 | 用途 |
| --- | --- |
| `AUTORESUME_HOME` | 数据目录，默认位于 `%LOCALAPPDATA%\autoresume` |
| `AUTORESUME_CODEX_PROCESS` | 识别 Codex 桌面窗口的进程名，多个名称用逗号分隔 |
| `AUTORESUME_CODEX_CLI` | 查询 Codex 额度的 `codex.exe` 路径 |
| `AUTORESUME_AGY_CLI` | 查询 Antigravity 额度的 `agy.exe` 路径 |

未指定路径时，程序先查找 `PATH` 中的可执行文件，再查找 `%LOCALAPPDATA%\OpenAI\Codex\bin\*\codex.exe` 或 `%LOCALAPPDATA%\agy\bin\agy.exe`。指定的 Codex 路径无效时，查询会直接报错。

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

## 设计参考与许可证

悬浮胶囊交互参考 [auto-resume-for-codex](https://github.com/Rigel-Prometheus/auto-resume-for-codex)。面板的配色、间距和控件样式参考 [Arco Design](https://github.com/arco-design/arco-design)，使用原生 HTML、CSS 和 JavaScript 实现，构建无需安装 Node.js。

本项目为独立开源工具，与 Google、OpenAI 或 Microsoft 无关联。

基于 **[MIT License](LICENSE)** 开源。
