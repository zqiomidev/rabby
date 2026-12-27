# GUI 实机端到端测试（分模块）

`scripts/e2e/run-gui-e2e.ps1` 用真实 Windows 窗口（`dotterm-gui.exe`）+ 真实隔离 Core + 真实键盘鼠标驱动 GUI 验证；已从单条全流程拆分为**可独立运行的模块**。每个模块各自创建隔离的临时 `HOME` / Profiles / Logs / DataDir / Core socket / Core 进程 / GUI 进程，互不依赖执行顺序。

> 注意：实机 e2e 脚本为 Windows PowerShell 5.1 编写，保持纯 ASCII（避免 BOM-less 编码问题）；`lib.ps1` 在启动时把控制台输出编码设为 UTF-8，以正确解析含中文的 CLI/Core JSON（如 `plugin list`）。

## 目录结构

```text
scripts/e2e/run-gui-e2e.ps1                 # 入口：参数解析、模块选择、-ListModules、汇总/退出码
scripts/e2e/gui-e2e/lib.ps1                 # Win32 输入/焦点校验/截图、Core+GUI 生命周期、fixture、Check/Pass/Fail、UI 坐标集中定义
scripts/e2e/gui-e2e/modules/<module>.ps1    # 各模块测试函数
```

共享 fixture：

- Profiles：`gui-local`（默认本地 cmd，含 `cwd`）、`gui-second`（第二个本地 cmd）。
- `global.yaml`：带 `# e2e-global-comment` 注释（用于验证设置保存保留注释）、`workspace.default_profile: gui-local`、logging 关闭并指向隔离日志目录、`app.editor` 指向临时 helper。
- 数据根：`DOTTERM_DATA_DIR` 指向临时 `data/` 目录，隔离插件私有数据与 data-layout 探测；Core 仍通过 `--profile-dir` 指向临时 `profiles/`。
- 快速命令：由原生命令栏数据文件 `<data-root>/state/quick_commands.json` 预置
  `chip`（`Chip` → `echo CHIP_RESULT_%Q%`）；不再写入 Profile YAML
  （`gui-local.yaml` 不再含 `quick_commands`）。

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
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module connections-real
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

前置构建（共享 target）：

```bash
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke -BinDir D:/Workplace/Codes/.cargo-target/debug
```

`scripts/e2e/run-all-e2e.sh` 在 Windows 上会以 `-Module all` 运行全部 GUI 模块。

## 模块说明

| 模块 | 覆盖内容 |
| --- | --- |
| `smoke` | 启动自动打开默认终端、窗口焦点双重确认（`GetForegroundWindow` + PID + 标题轮询）、紧凑 toast 自动消失、基础键盘输入/输出 |
| `terminal` | 终端右键菜单（全选/复制/清屏，清屏仅本地且 Core 输出保留）、录制开关（状态栏 `status-recording` 原生段，调用 Core `session.logging`）、基础终端交互 |
| `command-bar` | 原生命令栏 dock：命令发送（校验 Core `session.input` 审计 `source=Gui` 且整行一次发送）、历史上下与重发、Esc/Ctrl+L/状态栏 `status-dock-toggle` 显隐、快速命令 chip 直接发送、添加/编辑对话框写入 `<data-root>/state/quick_commands.json`（并断言不写 Profile YAML）、拖拽 resize 与双击复位 |
| `workspace` | `+` 新建默认终端、选择器打开第二会话、`Ctrl+1/2` 与 `Alt+1/2` 焦点同步、活动标签输入隔离、`Ctrl+W` 关闭/回退/清空、`Ctrl+Shift+T` 使用配置的默认终端 |
| `settings` | 齿轮打开设置页、所有分类页面遍历截图（插件页不展示内置插件）、应用页动画开关持久化到 `global.yaml` 且保留注释、配置文件页基础（不改 raw editor）、Esc 返回终端并可继续输入 |
| `mcp` | 设置→MCP：5 个顶部 Tab（基本/监听与认证/访问控制/限额/工具权限）内容与草稿保留；逐项操作全部 `mcp_server` 控件并经 Core `profile.show`/`profile.validate` 验证保存与回显（enabled、transports、auto_start、bind、allow_non_loopback、token_secret 只写 `secret://` 且拒绝明文、access 5 列表、limits 4 数值、permissions.default、tools allow/deny）；校验错误拦截、Reset 恢复；`core status` 验证 `auto_start` 触发的嵌入式 HTTP 热启停与 bind 绑定；Core 语义警告展示；离开/重开页面回显保存值 |
| `connections` | 设置→配置和连接：分组/筛选、新建弹窗保存（Core `profile.create`）、编辑弹窗与 Esc、复制（并通过删除确认清理副本）、删除确认取消/确认、只读内置项不可编辑、默认终端按钮（`conn-default-<id>`，断言 `workspace.default_profile` 更新/恢复且保留注释） |
| `quick-connect` | 连接选择器分组/筛选/Esc、打开配置文件夹（空查询满高面板底部 footer，真实唤起资源管理器）、单击连接已有配置、SSH 快速连接顶部密码浮层（顶部探测 + 窗口中心保持空白，取消无会话且已创建配置）、串口 `COM3` 顶部波特率浮层（取消无会话不新建；默认 115200 持久化验证） |
| `reconnect` | 断开后状态栏 `status-reconnect`（最右）原地重连（保留 session id 与历史）、关闭 GUI 后重启附着现有会话、重启 Core 后恢复会话、自定义关闭按钮与最终进程状态 |
| `status-bar` | 状态栏右下操作段顺序/位置断言与行为验证：`[插件更多（有外部插件工具栏动作时）] → [命令栏显隐 72] → [日志录制 64] → [重连 64 最右]`；无 dock-toggle 顶栏按钮；录制开关、dock-toggle 显隐 dock、重连 |
| `plugins` | 原生功能与插件列表：Core `plugin.list` 不含 `com.dotterm.builtin.*`、设置→插件页无内置插件行、原生状态栏录制段调用 `session.logging`（`source=gui`）、原生命令栏显隐段与快速命令 chip 经 `session.input source=gui` 提交 |
| `connections-real` | 真实 GPU 窗口 + Windows UIA AutomationId：配置和连接页定位、Local 编辑、SSH（密钥）/Serial（COM3 9600）/Telnet/WSL 通过真实弹窗新建或克隆并验证 Core YAML；通过行内启动按钮打开五类真实会话并验证输出（WSL sshd 2222 / telnetd 2323 自动拉起，临时 SSH 公钥测试后清理） |
| `all` | 按注册顺序运行全部模块（每个模块独立环境） |

每个模块输出自己的汇总行：`GUI E2E MODULE <name> PASSED (N checks)`；失败时输出诊断日志尾部、Core 日志尾部与非 0 退出码，并清理进程与临时目录。截图和诊断日志在 `target/gui-e2e/<module>/`（或 `-ArtifactDir` 对应子目录）。

## UI 几何与适配要点

所有 UI 坐标集中在 `scripts/e2e/gui-e2e/lib.ps1` 的 `Get-UiLayout`（及 `Get-TopPlusX` / `Get-TopPickerX` / `Get-BottomDockTogglePoint` / `Get-ConnectionRowPoint` / `Open-Settings`）：

- 顶栏：`[tabs...] [+] [picker] ... [gear] [min][max][close]`；无底栏按钮。`+` / picker 中心分别为 `TabCount*190 + 19` / `TabCount*190 + 57`；齿轮中心 `w - 138 - 21`。
- 状态栏（高 26）：右侧操作段从左到右 `dock-toggle`(72) → `record`(64) → `reconnect`(64，最右)；二者为原生段，始终可见。
- 底部命令 dock：默认高 108（5px resizer + 32px 快捷行 + 1px 分隔 + 输入区）；chip 行中心 `cardTop + 21`，`+` 按钮中心 `w - 29`。
- 连接选择器：面板 top=38、搜索 44、分组头 40（实测）、行高 38、列表底部 padding 8、footer 34；空查询列表超出 700px 上限，footer 中心 `38 + 700 - 17 = 721`。过滤后首行中心 `38 + 44 + 40 + 19 = 141`。
- 顶部浮层弹窗：密码框 top=38、宽 420；波特率框 top=38、宽 340（默认选中 115200）。`QuickConnect.PasswordDialog` / `BaudDialog` 提供几何；`TopDialogProbe` 检测顶部浮层出现，`CenterProbe` 证明密码框不是居中模态/无全屏遮罩。
- 设置页：左侧导航项高 34 + 间距 1，top bar 下 20px，中心 `75 + 35*i`；应用页动画开关 `(1153, 443)`；插件页保留插件目录按钮（中心 `(1122, 74)`）。
- 设置→MCP 页：标题 36 + 说明 20 + 间距 10 后为 40px 高 TabStrip（5×104px）；内容区行高 64、最小高度 332（动作栏位置在 5 行内稳定）；底部保存/重置右对齐。`mcp.ps1` 内 `Get-McpUi()` 集中计算 Tab、输入框、开关、分段控件、保存/重置与探针坐标（不改 `lib.ps1`）。
- 配置和连接页：列表首行中心 Y=202、行高 40；行操作从右到左为 `删除(0) / 复制(1) / 编辑(2) / 启动(3) / 默认终端(4)`（默认终端按钮宽 26，位于 play 之前，hover 显示，默认项常显 accent check）。
- 终端右键菜单：锚点 `(600, 300)`，首行中心 +21，行步长 33。

## 已知限制与说明

- CLI 目前没有 `profile delete` 子命令（`core-client` 有 `profile_delete`，但 CLI 未暴露）；脚本不再用无效的 `Invoke-Cli profile delete` 做假清理：`connections` 模块通过 GUI 删除确认清理复制副本；`quick-connect` 模块创建的 SSH/串口临时配置保留在该模块隔离的临时 Profile 目录中，随模块清理销毁。
- `Open-Settings` / `Open-SettingsPage` 会校验左侧区域或内容区域 hash 是否切换成功；关键点击（应用页开关、插件开关、默认终端按钮）使用 `Click-Until` 轮询可观察结果并在点击丢失时重试（重试前先复查条件，避免重复切换），所有重试计入 `FocusRetries` 并写诊断日志（不掩盖真实失败）。
- 密码/波特率浮层与连接选择器均无全屏暗色遮罩，因此检测使用顶部区域/中心区域像素 hash 对比，而非依赖 backdrop hash。
- 日志录制与底部命令栏为原生功能，不受 `plugins.entries` 控制；旧 `com.dotterm.builtin.*` 条目被忽略。
- 配置和连接界面的逐控件覆盖由 gpui-kit 无头集成测试承担：`cargo test -p dotterm-gui --lib --features gpu-test connections_ui_tests`（或 `scripts/e2e/run-gui-headless-connections.sh`，内部对共享 target 加锁串行编译）。测试用真实 `GuiApp` + 隔离 `dotterm-core`，无需 GPU 窗口和系统焦点；`gpu-test` feature 仅用于测试构建，不要用它构建真机 `dotterm-gui.exe`（应使用默认 `gpu` feature）。

## 已移除/不再测试的旧用例

- 连接选择器右键菜单（编辑 Profile 文件、设为默认终端）已随产品移除；对应测试已删除。默认终端设置入口在「设置 → 配置和连接」行内 `conn-default-<id>`，已由 `connections` 模块覆盖。
- 齿轮右键外部编辑器、选择器右键编辑 Profile YAML、外部写文件热重载测试已移除；`lib.ps1` 保留 `Wait-EditorMarker` helper 供未来「设置 → 配置文件 → 显示配置文件」按钮按需使用（不强制测试外部编辑器）。
- 旧内置编辑器/侧边栏/Built-in 模板/editors 相关旧断言不再存在。
