# GUI 实机端到端测试（分模块）

`scripts/e2e/run-gui-e2e.ps1` 用真实 Windows 窗口（`dotterm-gui.exe`）+ 真实隔离 Core + 真实键盘鼠标驱动 GUI 验证；已从单条全流程拆分为**可独立运行的模块**。每个模块各自创建隔离的临时 `HOME` / Profiles / Logs / Core socket / Core 进程 / GUI 进程，互不依赖执行顺序。

## 目录结构

```text
scripts/e2e/run-gui-e2e.ps1                 # 入口：参数解析、模块选择、-ListModules、汇总/退出码
scripts/e2e/gui-e2e/lib.ps1                 # Win32 输入/焦点校验/截图、Core+GUI 生命周期、fixture、Check/Pass/Fail、UI 坐标集中定义
scripts/e2e/gui-e2e/modules/<module>.ps1    # 各模块测试函数
```

共享 fixture 固定包含 `gui-local`（含快速命令 chip）、`gui-second` 与带 `# e2e-global-comment` 注释的 `global.yaml`（`workspace.default_profile: gui-local`、logging 关闭并指向隔离日志目录、app.editor 指向临时 helper）；各模块在自己的临时目录里独立生成。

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
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module all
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
| `-ListModules` | 列出模块、说明与 pending 状态后退出 0 |
| `-DryRun` | 校验模块解析、函数与二进制路径，不启动进程 |
| `-BinDir <dir>` | 二进制目录，默认 `<repo>/target/debug`（也可用 `GUI_E2E_BIN_DIR`） |
| `-ArtifactDir <dir>` | 产物根目录，默认 `<repo>/target/gui-e2e`；每个模块写到 `<ArtifactDir>/<module>/` |
| `-Keep` | 保留临时 HOME/Profiles/Logs/Core 日志目录（也可用 `GUI_E2E_KEEP=1`） |

前置构建：

```bash
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
```

## 模块说明

| 模块 | 覆盖内容 |
| --- | --- |
| `smoke` | 启动自动打开默认终端、窗口焦点双重确认（`GetForegroundWindow` + PID + 标题轮询）、紧凑 toast 自动消失、基础键盘输入/输出 |
| `terminal` | 终端右键菜单（全选/复制/清屏，清屏仅本地且 Core 输出保留）、录制开关（经状态栏录制段，坐标参数化）、基础终端交互 |
| `command-bar` | 底部 dock 显隐（Esc / Ctrl+L / 布局定义的切换按钮）、命令发送、上下历史与重发、快速命令 chip 直接发送、添加/编辑对话框、拖拽 resize 与双击复位 |
| `workspace` | `+` 新建默认终端、选择器打开第二会话、`Ctrl+1/2` 与 `Alt+1/2` 焦点同步、活动标签输入隔离、`Ctrl+W` 关闭/回退/清空、`Ctrl+Shift+T` 使用配置的默认终端 |
| `settings` | 齿轮打开设置页、所有分类页面遍历截图、应用页动画开关持久化到 `global.yaml` 且保留注释、配置文件页基础、Esc 返回终端并可继续输入 |
| `connections` | 设置→配置和连接：分组/筛选截图与列表变化、新建弹窗保存（Core `profile.create`）、编辑弹窗与 Esc、复制、删除确认取消/确认、只读内置项不可编辑 |
| `quick-connect` | 连接选择器分组/筛选/Esc、打开配置文件夹、单击连接已有配置、SSH 快速连接密码浮层（取消无会话、已创建配置）、串口 `COM3` 波特率浮层（默认 115200，取消无会话） |
| `reconnect` | 断开后状态栏原地重连（保留 session id 与历史）、关闭 GUI 后重启附着现有会话、重启 Core 后恢复会话、自定义关闭按钮与最终进程状态 |
| `status-bar` | 状态栏右侧布局/顺序截图与断言、录制开关、重连按钮 |
| `plugins` | **pending**：内置插件（logging/command-bar）默认启用、可禁用与降级提示、命令栏经 GUI 插件发送仍为 `source=gui`；待后端/GUI 插件合并后启用（`-ListModules` 标注 pending，`all` 中跳过） |
| `all` | 按注册顺序运行全部模块（每个模块独立环境；`plugins` 目前跳过并提示） |

每个模块输出自己的汇总行：`GUI E2E MODULE <name> PASSED (N checks)`；失败时输出诊断日志尾部、Core 日志尾部与非 0 退出码，并清理进程与临时目录。截图和诊断日志在 `target/gui-e2e/<module>/`（或 `-ArtifactDir` 对应子目录）。

## 已移除/不再测试的旧用例

- 连接选择器右键菜单（编辑 Profile 文件、设为默认终端）已随产品移除；对应测试已删除。默认终端设置入口迁到「设置 → 配置和连接」，当前在 `connections` 模块留 TODO 待新控件确定后补充。
- 齿轮右键外部编辑器、选择器右键编辑 Profile YAML、外部写文件热重载测试已移除；`lib.ps1` 保留 `Wait-EditorMarker` helper 供未来「设置 → 配置文件 → 显示配置文件」按钮按需使用（不强制测试外部编辑器）。
- 旧内置编辑器/侧边栏/Built-in 模板/editors 相关旧断言不再存在。

## 主 Agent 合并后需要微调的点

所有 UI 坐标集中在 `scripts/e2e/gui-e2e/lib.ps1` 的 `Get-UiLayout`（及 `Get-TopPlusX` / `Get-TopPickerX` / `Get-BottomDockTogglePoint` / `Get-ConnectionRowPoint`），按代码内 `TODO(GUI merge)` 标记调整：

- 状态栏右侧顺序：当前为 `[重连][录制]`（录制最右）；规划为 `[命令栏显隐][录制][重连]`（最右重连）。更新 `Get-UiLayout` 的 `StatusSegments` 列表即可自动重算坐标；`status-bar` 模块行为检查自动适配，若出现 `dock-toggle` 段可补充显隐断言。
- 底部 dock 显隐按钮将从顶栏移到右下角状态栏：`Get-BottomDockTogglePoint` 已优先读取 `StatusBar.Segments["dock-toggle"]`，无需改模块逻辑。
- 连接选择器行/文件夹 footer 坐标（Picker 布局）、设置页导航 y 坐标、连接页行/操作按钮/删除确认坐标、应用页开关坐标等均已集中，实机跑模块后按截图微调。
- `scripts/e2e/run-all-e2e.sh` 目前未传 `-Module`，默认只会跑 `smoke`；如需全量回归请改为 `-Module all` 或由主 Agent 调整包装脚本。
- `plugins` 模块待后端/GUI 插件合并后在 `run-gui-e2e.ps1` 注册表改为 `Enabled = $true` 并实现 `modules/plugins.ps1` 断言。
