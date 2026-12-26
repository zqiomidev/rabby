---
id: PROGRESS
title: "开发进度"
summary: "当前开发快照、已完成模块、待办与验证命令（唯一进度真相源）"
type: progress
status: current
order: 90
updated: 2026-12-26
---

# 开发进度

## 1. 当前快照（2026-12-26）

唯一进度与待办记录。每轮开发/合并结束后更新本页；历史变更见 [CHANGELOG.md](../CHANGELOG.md)，文档入口见 [00-index.md](00-index.md)。

- **分支/状态**：`master` 本地（未推送；未经用户明确指示不 push）。已线性合入：Tabby 设置/配置和连接/选择器/快速连接（`566b7ec`）、MCP 共享库收口（`9fde09a`）、多目标插件后端 + 内置 logging/command-bar + SDK Target API（`aa6bc59`）、GUI 编辑器/侧栏残留清理（`b87631c`）、分模块 GUI e2e 脚本（`3a34ea5`）、GUI 插件宿主与状态栏/浮层/插件页（`af6273b`）、文档精简重排与 Cargo 文档索引工具（`565091b`、`21390b3`）。
- **进行中**：主 Agent 实机调试与 GUI e2e 分模块适配（见待办），无后台 Agent 运行。
- **已验证**：`cargo run -p dotterm-docs -- --check`（13 现行文档 + 11 ADR 索引校验）通过；`cargo check -p dotterm-gui --all-targets`、`cargo test -p dotterm-gui --no-default-features`（99+7+5）、`cargo test -p dotterm-gui`（118+8+5）通过；`cargo test --workspace --exclude dotterm-gui` 通过；plugin e2e 61 checks、core e2e 252 assertions、MCP e2e 22 tests 通过；设置→配置文件页原始 YAML 编辑区按用户要求暂不处理。

## 2. 已完成功能

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| Core daemon | ✅ | session/PTY/SSH/WSL/Serial/Telnet、重连、持久化恢复/scrollback、插件 Host/Hook、内嵌 MCP HTTP、审计/安全边界 |
| CLI / MCP Server | ✅ | 共用 `crates/core-client`；MCP 16 工具，stdio 由 `dotterm mcp` 提供，HTTP 仅 Core 内嵌；独立 MCP 可执行程序已移除 |
| 外部 SDK | ✅ | `dotterm-sdk` 全量覆盖安全操作/事件、阻塞门面、`PluginClient`、`plugin_runtime`、Target API 重导出 |
| 多目标插件后端 | ✅ | `core`/`gui`/`cli` target；内置 `com.dotterm.builtin.logging`（Core 会话日志写盘/轮转/保留 + GUI 录制段 + CLI `logs`）与 `com.dotterm.builtin.command-bar`（GUI 契约）；禁用/热停用与 `plugin_disabled` |
| GUI 基础界面 | ✅ | Tabby 风格设置页、配置和连接管理、连接选择器/快速连接、SSH 密码/串口波特率浮层、标签/主题/搜索/IME/高 DPI、终端右键菜单、日志录制、底部命令栏 |
| GUI 插件化与状态栏调整 | ✅ | `GuiPluginHost` 注册内置 command-bar/logging 贡献；dock/快速命令数据归插件（`quick_commands.json`）；状态栏 `[插件更多?]→[命令栏显隐]→[日志录制]→[重连最右]`；顶栏移除底栏开关；三处弹窗统一顶部居中浮层；设置→插件页展示/启停内置与外部插件并即时降级 |
| 配置/文档/i18n | ✅ | YAML-only + 注释保留、便携数据目录、`zh-CN`/`en-US` 资源嵌入与热切换；文档 00–11 连续编号 + front matter 规范 + `cargo run -p dotterm-docs -- --write/--check` 自动索引（`docs/adr/00-index.md` 同步生成） |
| GUI e2e | 🟡 | `scripts/e2e/run-gui-e2e.ps1 -Module <name|all>` 分模块脚本已合入；待按 Agent 2 新 UI 调整坐标/断言、启用 `plugins` 模块并实机跑全量 |

## 3. 待办（按顺序）

1. 更新 `scripts/e2e/gui-e2e/`：状态栏新段坐标/顺序（`status-dock-toggle`/`status-recording`/`status-reconnect`）、顶栏 `toggle-bottom-bar` 移除、密码浮层 `Y=38`、快速命令数据源 `quick_commands.json`（默认 chip `clear`/`help`，提交走 `session.input`）、插件页开关、`plugins` 模块启用；构建 core/cli/gui 后由主 Agent **实机逐模块**调试并跑 `all`。
2. 按最终 UI/插件状态补齐 `CHANGELOG.md` 与 `AGENTS.md`/文档细节；保持 `cargo run -p dotterm-docs -- --check` 通过。
3. 最终验证：`cargo check/test --workspace --exclude dotterm-gui`、`cargo test -p dotterm-gui --no-default-features`、`cargo test -p dotterm-gui`、core/MCP/SDK/plugin/compat e2e、GUI 模块 `all`；确认 `git status` 干净且未 push。
4. 已知限制/后续：分屏暂缓；真实中文 IME/读屏人工复核；macOS/Linux 实机；MCP 流式通知/Resources；拦截型 Hook；SSH 高级认证实机项。

### 后续需求（用户 2026-12-26 拍板，晚点再做，先记录）

5. **配置和连接管理增强（参考 Tabby 截图）**：
   - **新建配置先选基础配置模板**：点击「新建」先弹出顶部/居中模板选择器「选择一个基本配置作为模板」，包含 `Template`（SSH 连接、Telnet 会话、串口连接、原始套接字连接等 Dotterm 支持类型）与 `Duplicate an existing profile`（按组列出已有配置/内置配置/自动检测项，选择后复制内容预填）；内置/自动检测配置只读，作为模板创建用户可编辑副本；不再直接打开空白新建表单。
   - **高级配置页/高级设置 Tab**：在「配置和连接」页提供 `配置 | 高级设置` 两个 Tab；高级设置包含：在选择器中显示最近的配置（数量，0 禁用最近配置）、在选择器中显示内置配置（开关，禁用时选择器只显示自定义配置）、终端标识（通过环境变量标识自身，如 Windows Terminal 选项）、默认「连接到」类型（SSH/Telnet 等，用于快速连接默认类型）、默认配置设置（按类型：本地终端/已保存的布局/串口/SSH/Telnet 的默认配置设置入口）；需设计并实现对应 `global.yaml` 字段、Core schema/校验、GUI 与持久化/热更新。
   - **新建分组**：`+ 新建` 下拉提供「新配置」「新建分组（New profile group）」，支持配置分组（组名/图标/排序等，参考 Tabby profileTree/group；配置可归组/移动/展示），需补数据模型、Core 校验、GUI 弹窗与测试。
   - 配置列表页补齐：默认新标签页配置选择、筛选、新建下拉等与 Tabby 对齐的布局与控件，逐控件验证生效。
6. **三个功能需要 GUI 配置界面（逐项真实生效并写回 Core 配置）**：
   - **日志配置界面**：支持配置日志时间戳（是否启用/格式/时区等）、轮转大小（`max_size_mb`）、轮转计划（`hourly/daily/weekly/none`）、保留文件数（`max_files`）、保留天数（`max_age_days`）、压缩、app/session 日志开关与格式/目录等；保存/热更新到 `global.yaml logging`，按 UI 规范分页/对齐。
   - **快速命令栏配置界面**：支持配置快速命令（查看/添加/编辑/删除/排序/默认命令等）与命令栏相关选项（含高亮/显示相关设置，具体范围设计时与用户确认）；真实持久化并热更新生效（数据归属按最终原生/WASM 插件架构确定）。
   - **高亮配置界面**：支持配置日志/终端高亮规则（`logging.highlights`：pattern、scope、颜色/粗体等样式、priority、enabled，增删改与校验/诊断）及命令栏/输入高亮（若指该范围需设计确认）；规则校验、诊断展示与热更新生效。
   - 以上三个配置界面必须遵守 `docs/12-ui-design.md` 与 `.qoder/skills/dotterm-ui-design/SKILL.md`，逐控件核验（操作→UI 变化→Core 落盘/热更新→重载保持）并补单测/真机 e2e。
7. **交互与主题导入补充（用户 2026-12-26）**：
   - **能枚举就优先选择控件**：有限枚举项（连接类型、认证方式、终端标识、默认连接类型、轮转计划、编码/行尾、主题/配色方案等）一律用下拉/分段/开关，不让用户手输；仅自由文本、路径、数字或开放列表用输入框，路径/文件/目录提供浏览/选择按钮；不支持项不展示。已写入 `docs/12-ui-design.md` §3.1 与 UI Skill 清单。
   - **配色方案/主题文件导入**：设置→配色方案（及合适入口）支持从文件导入主题/配色方案；至少支持合法 Dotterm YAML `kind: theme` Profile，并设计常见终端/Tabby 配色 JSON 转换（支持格式范围实现前与用户确认）；导入前做路径/大小/YAML/SVG/字段校验与预览，同名冲突需确认覆盖或重命名；导入后保存为用户主题 Profile（文件/经 Core 写入）并热加载；非法文件明确报错、不写入目标目录。
8. **设置页按实际功能合并 + 顶部帮助按钮（用户 2026-12-26）**：
   - **不逐页复刻 Tabby**：按 Dotterm 实际功能组织/合并设置页，不为对齐 Tabby 保留空页或重复页。建议在现有 UI Agent 合并后收敛导航为：
     - `通用`：原「应用」+「窗口」——语言、动画、启动恢复布局（`restore_layout`）；应用信息/仓库/Issue/版本号移入顶部帮助；
     - `外观与主题`：原「外观」+「配色方案」+ 窗口外观项——主题模式/深色/亮色主题/主题导入、密度、UI 字体/字号、终端字体/字号/行高/连字（页内可按需分「外观 / 配色方案」Tab）；
     - `终端`、`配置和连接`、`配置同步`（保留）、`快捷键`、`MCP`、`插件`、`配置文件`。
     - 合并后更新 `AGENTS.md`、UI 规范、Skill、locale 与 e2e。
   - **顶部栏帮助按钮**：在顶部栏右侧（设置齿轮左侧/窗口控制附近）增加问号/帮助图标按钮（带 tooltip 与 aria label）；点击打开帮助浮层/帮助页，展示应用名与版本号（`CARGO_PKG_VERSION`）、项目仓库页面（按实际仓库地址）与「提交 Issue」链接、文档/反馈入口等；从设置→应用页移除重复的仓库/Issue/版本展示；外链用系统浏览器打开，不展示敏感信息；按 UI 规范实现并补测试/e2e。

## 4. 常用验证命令

```bash
cargo check --workspace --exclude dotterm-gui
cargo test  --workspace --exclude dotterm-gui
cargo test  -p dotterm-gui --no-default-features
cargo test  -p dotterm-gui
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-plugin-e2e.sh
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-core-e2e.sh
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-mcp-server-e2e.sh
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
```

资源基线脚本见 `scripts/perf/`；WSL 实测脚本见 `scripts/runtime/`；打包布局见 `scripts/packaging/package-windows.sh` 与 [09-naming-and-packaging.md](09-naming-and-packaging.md)。
