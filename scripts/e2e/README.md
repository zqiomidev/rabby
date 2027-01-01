# GUI 实机端到端测试（分模块）

`scripts/e2e/run-gui-e2e.ps1` 用真实 Windows 窗口（`rabby-gui.exe`）+ 真实隔离 Core + 真实键盘鼠标驱动 GUI 验证；已从单条全流程拆分为**可独立运行的模块**。每个模块各自创建隔离的临时 `HOME` / Profiles / Logs / DataDir / Core socket / Core 进程 / GUI 进程，互不依赖执行顺序。

> 注意：实机 e2e 脚本为 Windows PowerShell 5.1 编写，保持纯 ASCII（避免 BOM-less 编码问题）；`lib.ps1` 在启动时把控制台输出编码设为 UTF-8，以正确解析含中文的 CLI/Core JSON（如 `plugin list`）。

## 目录结构

```text
scripts/e2e/run-gui-e2e.ps1                 # 入口：参数解析、模块选择、-ListModules、汇总/退出码
scripts/e2e/gui-e2e/lib.ps1                 # Win32 输入/焦点校验/截图、Core+GUI 生命周期、fixture、Check/Pass/Fail、UI 坐标集中定义
scripts/e2e/gui-e2e/modules/<module>.ps1    # 各模块测试函数
```

共享 fixture：

- Profiles：`gui-local`（默认本地 cmd，含 `cwd`）、`gui-second`（第二个本地 cmd）。
- `global.yaml`：带 `# e2e-global-comment` 注释（用于验证设置保存保留注释）、`app.locale: null`、`workspace.default_profile: gui-local`、logging 关闭并指向隔离日志目录、MCP 服务关闭。要求 12 个导航项（`general` / `appearance` / `connections` / `terminal` / `config-sync` / `hotkeys` / `plugins` / `config-file` / `logging` / `highlights` / `quick-commands` / `mcp`）；设置页通过 `settings-nav-<page-key>` 切换。
- 数据根：`RABBY_DATA_DIR` 指向临时 `data/` 目录，隔离插件私有数据与 data-layout 探测；Core 仍通过 `--profile-dir` 指向临时 `profiles/`。
- 快速命令：由 Core 管理的 `kind: quick-commands` Profile（临时 `profiles/quick-commands.yaml`）预置
  `chip`（`Chip` → `echo CHIP_RESULT_%Q%`）；`gui-local.yaml` 不含 `quick_commands`。

## 运行方式

默认只跑 `smoke`（快速冒烟）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
```

指定单个/多个模块（逗号分隔）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module terminal
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module settings,connections
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module quick-connect
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module plugins
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module all
```

gpui-kit 无头集成测试（真实 GuiApp 组件 + 隔离真实 Core，不开 GPU 窗口）：

```bash
bash scripts/e2e/run-gui-headless-connections.sh
```

列出模块与状态（不启动 GUI/Core，退出码 0）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
```

参数解析 / 模块函数静态检查（dry-run，不启动 GUI/Core）：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke -DryRun
```

其它参数：

| 参数 | 说明 |
| --- | --- |
| `-Module <name[,name...]>` | 模块名（支持逗号分隔或数组）；`all` 按顺序运行全部已注册模块；默认 `smoke` |
| `-ListModules` | 列出模块与说明后退出 0 |
| `-DryRun` | 校验模块解析、函数与二进制路径，不启动进程 |
| `-BinDir <dir>` | 二进制目录，默认 `<repo>/target/debug`（也可用 `GUI_E2E_BIN_DIR`） |
| `-ArtifactDir <dir>` | 产物根目录，默认 `<repo>/target/gui-e2e`；每个模块写到 `<ArtifactDir>/<module>/` |
| `-Keep` | 保留临时 HOME/Profiles/Logs/DataDir/Core 日志目录（也可用 `GUI_E2E_KEEP=1`） |

前置构建（各 worktree 本地 `target/`）：

```bash
cargo build -p rabby-core -p rabby-cli -p rabby-gui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke -BinDir target/debug
```

`scripts/e2e/run-all-e2e.sh` 在 Windows 上会以 `-Module all` 运行全部 GUI 模块。

## 模块说明

| 模块 | 覆盖内容 |
| --- | --- |
| `smoke` | 启动自动打开默认终端、窗口焦点双重确认（`GetForegroundWindow` + PID + 标题轮询）、紧凑 toast 自动消失、基础键盘输入/输出 |
| `terminal` | 终端右键菜单（全选/复制、清屏经 Core `session.clear` 同时清理视口与滚动历史且保持会话运行）、录制开关（状态栏 `status-recording` 原生段，调用 Core `session.logging`）、基础终端交互 |
| `command-bar` | 原生命令栏 dock：命令发送（校验 Core `session.input` 审计 `source=Gui` 且整行一次发送）、历史上下与重发、Esc/Ctrl+L/状态栏 `status-dock-toggle` 显隐、快速命令 chip 直接发送、添加/编辑对话框经 Core 写入 `quick-commands` Profile YAML（并断言不写 `gui-local` 终端 Profile YAML）、拖拽 resize 与双击复位 |
| `workspace` | `+` 新建默认终端、选择器打开第二会话、`Ctrl+1/2` 与 `Alt+1/2` 焦点同步、活动标签输入隔离、`Ctrl+W` 关闭/回退/清空、`Ctrl+Shift+T` 使用配置的默认终端 |
| `settings` | 顶栏「设置」胶囊打开设置页、12 个分类页面遍历截图（插件页不展示内置插件）、常规页 Basic / About Tab、语言/恢复布局/恢复会话/重置确认与取消、外观页「界面 / 终端 / 配色方案」三 Tab（系统字体下拉、主题导入入口、字体/光标/主题卡片）、会话日志/高亮/快速命令总开关关闭隐藏页面与状态栏段、配置文件页基础（不改 raw editor）、Esc 返回终端并可继续输入 |
| `mcp` | 设置→MCP：总开关 `settings-mcp-enabled` 关闭后仅显示总开关卡片并隐藏 3 个 Tab/卡片、Core 停止监听，重新开启恢复；3 个顶部 Tab（基本/访问控制/会话绑定）；基本页卡片（HTTP 状态/启停/当前连接；监听与认证即时防抖校验、无保存按钮；客户端接入 HTTP/stdio 分段预览与复制配置）；经 Core `profile.show`/`profile.validate` 验证 enabled/transports/auto_start/Token 联动、bind 即时写回、明文 Token 拒绝、access 5 列表、limits 4 数值、工具组、`allow_temporary`；`daemon status --json` 验证嵌入式 HTTP 热启停与 bind 绑定；离开/重开页面回显保存值 |
| `connections` | 真实 GPU 窗口 + Windows UIA AutomationId：配置和连接页定位、Local 编辑、SSH（密钥）/Serial（COM3 9600）/Telnet/WSL 通过真实弹窗新建或克隆并验证 Core YAML；通过行内启动按钮打开五类真实会话并验证输出（WSL sshd 2222 / telnetd 2323 自动拉起，临时 SSH 公钥测试后清理）。逐控件覆盖由 gpui-kit 无头测试承担 |
| `quick-connect` | 连接选择器分组/筛选/Esc、打开配置文件夹（空查询满高面板底部 footer，真实唤起资源管理器）、单击连接已有配置、SSH 快速连接顶部密码浮层（顶部探测 + 窗口中心保持空白，取消无会话且已创建配置）、串口 `COM3` 顶部波特率浮层（取消无会话不新建；默认 115200 持久化验证） |
| `reconnect` | 断开后状态栏 `status-reconnect`（最右）原地重连（保留 session id 与历史）、关闭 GUI 后重启附着现有会话、重启 Core 后恢复会话、自定义关闭按钮与最终进程状态 |
| `status-bar` | 状态栏右下操作段顺序/位置断言与行为验证：`[插件更多（有外部插件工具栏动作时）] → [命令栏显隐 72] → [日志录制 64] → [重连 64 最右]`；无 dock-toggle 顶栏按钮；录制开关、dock-toggle 显隐 dock、重连 |
| `plugins` | 原生功能与插件列表：Core `plugin.list` 不含 `com.rabby.builtin.*`、设置→插件页无内置插件行、原生状态栏录制段调用 `session.logging`（`source=gui`）、原生命令栏显隐段与快速命令 chip 经 `session.input source=gui` 提交 |
| `all` | 按注册顺序运行全部模块（每个模块独立环境） |

每个模块输出自己的汇总行：`GUI E2E MODULE <name> PASSED (N checks)`；失败时输出诊断日志尾部、Core 日志尾部与非 0 退出码，并清理进程与临时目录。截图和诊断日志在 `target/gui-e2e/<module>/`（或 `-ArtifactDir` 对应子目录）。

## UI 几何与适配要点

优先使用 accessibility id（UIA AutomationId）驱动交互；`lib.ps1` 提供 `Wait-E2EUiaId` / `Click-E2EUiaId` / `Set-E2EUiaInput` / `Select-E2EUiaDropdownByName` / `Get-E2EUiaEdits` 等 helper，新代码不要再依赖大段静态坐标。`Get-UiLayout` 仅保留仍需坐标的浮动区域（状态栏段中心、底部 dock、选择器行、终端右键菜单、Toast 探针）：

- 顶栏：左侧 `[tabs...] [overflow] [+]`，右侧 `[选择配置 胶囊] [设置 胶囊] [min][max][close]`；无帮助按钮、无底栏按钮。操作使用 id：`new-default-tab`、`open-profile-picker`、`open-global`、`win-close`。
- 状态栏（默认 100% 缩放高 26px）：右侧操作段从左到右 `命令栏显隐` → `日志录制` → `重新连接`（最右），宽度随文本与 padding 自适应；e2e 通过 UIA id（`status-dock-toggle`/`status-recording`/`status-reconnect`）动态取中心点，布局表仅作近似兜底。
- 状态栏/dock 联动：`settings-logging-enabled` 关闭时 `status-recording` 不渲染；`settings-quick-commands-enabled` 关闭时 `status-dock-toggle` 不渲染、底部 dock 对全部会话隐藏且 `Ctrl+L` 安全无操作。
- 底部命令 dock：默认高 108（按 `ui_scale` 缩放，默认 100%），chip 行与 `+` 按钮使用布局近似坐标；添加/编辑命令弹窗统一为共享 `Dialog`，使用 id `quick-add`、`quick-dialog-name`、`quick-dialog-command`、`quick-dialog-save`。
- 连接选择器：共享 `Dialog` Top（宽 `overlay.width=520` rem，顶部偏移 `top_bar_height`），过滤后首行中心由布局表按 `scale=1.0` 计算（约 `(w/2, 154)`）；不包含「打开配置文件夹」底部操作栏（`picker-open-folder` 已移除）。
- 顶部浮层弹窗（密码框/波特率选择）：共享 `Dialog` Top/Small，`TopDialogProbe` 检测顶部浮层出现，`CenterProbe` 证明不是居中模态/无全屏遮罩；波特率行 id `baud-row-115200`。
- 设置页：左侧圆角面板导航 12 项（`docs/12` §4 顺序），通过 id `settings-nav-<page-key>` 切换；「关于与帮助」并入「常规」页第二个 Tab（`settings-general-tab-basic` / `settings-general-tab-about`）。页面内控件通过共享控件的 accessibility id 操作（`settings-general-*`、`settings-appearance-tab-interface/terminal/colors`、`settings-window-density`、`settings-window-ui-font/size/scale`、`settings-appearance-*`、`settings-theme-import`、`theme-import-dialog`、`settings-logging-enabled`、`settings-highlights-enabled`、`settings-quick-commands-enabled`、`settings-terminal-*`（含 `settings-terminal-scrollback`）、`settings-hotkeys-search`、`hotkey-add-*`、`settings-config-*`、`settings-mcp-*`、`settings-about-*` 等），下拉选项行 id `settings-dropdown-<index>`；统一打开文件夹控件为只读路径输入框 + 尾部图标按钮。
- 设置→MCP 页：3 Tab（`settings-mcp-tab-basic/access/sessions`）；基本页三张卡片（`settings-mcp-enabled`、`settings-mcp-service-start/stop/restart`、`settings-mcp-connections`、`settings-mcp-token-eye/generate`、`settings-mcp-client-http/stdio`、`settings-mcp-install-prompt`）；无保存按钮。输入框按页面内 UIA Edit 顺序定位（`Get-E2EUiaEdits`）。
- 配置和连接页：行与操作使用 UIA id（`connections-new`、`conn-row-<id>`、`conn-play/dup/edit/del-<id>`、`connection-modal-*` 等）。
- 终端右键菜单：锚点 `(600, 300)`，行高 36 rem + 2 rem 间距（首行中心约 +25，步长约 44）；菜单项无 accessibility id 时按该几何点击。

## 已知限制与说明

- CLI 目前没有 `profile delete` 子命令（`core-client` 有 `profile_delete`，但 CLI 未暴露）；脚本不再用无效的 `Invoke-Cli profile delete` 做假清理：`connections` 模块通过 GUI 删除确认清理复制副本；`quick-connect` 模块创建的 SSH/串口临时配置保留在该模块隔离的临时 Profile 目录中，随模块清理销毁。
- `Open-Settings` / `Open-SettingsPage` 会校验左侧区域或内容区域 hash 是否切换成功；关键点击（应用页开关、插件开关、默认终端按钮）使用 `Click-Until` 轮询可观察结果并在点击丢失时重试（重试前先复查条件，避免重复切换），所有重试计入 `FocusRetries` 并写诊断日志（不掩盖真实失败）。
- 密码/波特率浮层与连接选择器均无全屏暗色遮罩，因此检测使用顶部区域/中心区域像素 hash 对比，而非依赖 backdrop hash。
- 日志录制与底部命令栏为原生功能，不受 `plugins.entries` 控制；`com.rabby.builtin.*` 不再是插件（`entries` 中同名项不会匹配到插件）。
- 配置和连接界面的逐控件覆盖由 gpui-kit 无头集成测试承担：`cargo test -p rabby-gui --lib --features gpu-test connections_ui_tests`（或 `scripts/e2e/run-gui-headless-connections.sh`）。测试用真实 `GuiApp` + 隔离 `rabby-daemon`，无需 GPU 窗口和系统焦点；`gpu-test` feature 仅用于测试构建，不要用它构建真机 `rabby-gui.exe`（应使用默认 `gpu` feature）。

## SFTP 文件侧边栏实机验证

- 状态栏右侧新增仅 SSH 会话显示的 `status-sftp`（位于 `plugin-more` 之后、`status-dock-toggle` 之前，`status-reconnect` 仍最右）；本地会话 e2e 夹具 `gui-local` 不渲染该段，现有 `status-bar` 模块顺序断言继续有效。
- `connections` 模块在真实 SSH 会话（WSL `Ubuntu-24.04` sshd:2222，`pttest`）内检查：`status-sftp` 按钮存在并点击打开侧栏、侧栏渲染紧凑头部路径编辑 `sftp-edit-path`、底部常用操作栏 `sftp-actions`（上传文件/新建目录/刷新 + 纯图标传输列表开关 + 更多操作 `sftp-more`）、经同一会话调用 `sftp list` 验证远端主目录条目、点击 `sftp-close` 关闭侧栏；底部「更多」`sftp-more` 仅收纳上传文件夹与左右停靠，菜单锚定在底部操作栏上方。
- 行级 UIA id `sftp-row-*`/`sftp-parent-row`/`sftp-crumb-*`、底部操作栏（`sftp-actions` / `sftp-upload-files` / `sftp-mkdir` / `sftp-refresh`）、更多菜单（`sftp-more-menu` / `sftp-upload-folder` / `sftp-dock-left` / `sftp-dock-right`）、行右键菜单（`sftp-row-menu` / `sftp-menu-download` / `sftp-menu-rename` / `sftp-menu-delete`）、传输列表与覆盖确认（`sftp-transfers-toggle` / `sftp-transfers-panel` / `sftp-transfers-empty` / `sftp-transfers-clear` / `sftp-overwrite-dialog`）与拖入上传/拖出下载（真实窗口鼠标/文件拖拽；拖出仅在拖拽开始时按需 staging，仅对已 staging 完成的行生效，见 docs/15 §7）尚未纳入真机 e2e 自动化；SFTP/SCP 文件传输语义由 Core 单测、GUI 源码/状态单测与真实 sshd CLI 实测覆盖。

## 已移除/不再测试的旧用例

- 连接选择器右键菜单（编辑 Profile 文件、设为默认终端）已随产品移除；默认配置入口为「设置 → 配置和连接」顶部的默认配置下拉，由 `connections_ui_tests::pages` 覆盖。
- 外部编辑器配置（`app.editor` / `RABBY_EDITOR` / `EDITOR`）、外部编辑器 helper、选择器右键编辑 Profile YAML、外部写文件热重载测试已全部移除；打开文件夹统一使用只读路径字段 + 尾部图标按钮。
- 旧内置编辑器/侧边栏/Built-in 模板/editors 相关旧断言不再存在。
