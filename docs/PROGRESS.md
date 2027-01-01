---
id: PROGRESS
title: "开发进度"
summary: "当前开发快照、已完成模块、待办与验证命令（唯一进度真相源）"
type: progress
status: current
order: 90
updated: 2027-01-02
---

# 开发进度

## 1. 当前快照（2027-01-02）

唯一进度与待办记录。每轮开发/合并结束后更新本页；历史变更见 [CHANGELOG.md](../CHANGELOG.md)，文档入口见 [00-index.md](00-index.md)。

- **最新（2027-01-02，五服务默认禁用、终端交互优化、统一连接文本流、SFTP 侧边栏重构与 WSL 测试环境）**：
  - 会话日志、高亮、快速命令、触发器、MCP 默认禁用（`feature_enabled`/`highlights_enabled`/`quick-commands.enabled`/`triggers.enabled`/`mcp_server.enabled` 均为 `false`），同步内置 YAML、Core/GUI 解析、测试与 docs/03/06/08/10/12。
  - 终端滚动条改为距右缘 `metrics.space.md` 悬浮圆角胶囊；`TerminalDelta.history_len` 携带 Core 权威历史行数，滑块尺寸/位置随输出实时刷新，完整历史加载后保留偏移/拖动目标。终端全缓冲区检索（`feat/terminal-search`）支持三开关/完整历史高亮/避让滚动条；清屏经 Core `session.clear` 同步清空视口与滚动历史。界面/终端默认字号 14px、选中标签绿色底部高亮条、去掉页面多余说明、WebDAV 密码独立卡片、复制的透明纯文字居中 toast（1.6s）与其他通知右下角（错误 8s 自动消失）、命令历史回填光标移至末尾、过期会话 `not_found` 静默清理。
  - 合并 `fix/ssh-sftp-hang-reconnect`、`fix/reconnect-tabby-parity` 返工（`86811e0`/`8565bf9`/`c8063b0`）与统一连接/重连文本流（`f8eaac2`）：Connected 先断旧传输再重建；状态栏/右键/任意键统一；初次连接失败保留真实 Failed 会话并走统一重连/密码重试；重连进度含失败 `error_code`；仅新连接成功后按 Tabby `clearServiceMessagesOnConnect` 清屏（SSH 默认清空视口/滚动历史，串口/Telnet 保留，标签/session id/录制保留）；pending/Starting/Reconnecting/Disconnected/Failed 统一在终端区以等宽文本流逐行显示连接阶段/失败原因/「按任意键重新连接」（移除居中卡片/浮层），修复失败时任意键无响应（root/terminal 焦点均触发）。
  - 合并 `feat/sftp-sidebar-redesign`（`deb41ab`/`3375db8`/`66c2bc7`/`47996de`/`98c4f8c`/`e8160f7`）：修复悬停触发 `stageDownload` + Core SFTP 连接级串行阻塞 `sftp.list` 导致的子目录一直 loading（移除 hover staging、list/stage 绕过连接级串行、staging 独立且不显示为用户传输）；侧边栏重构为单行头部/更多菜单/`..` 父目录行/行右键菜单/收纳式传输条（进度/取消/失败保留/完成自动清理）/左右停靠持久化 `workspace.sftp_sidebar_side`（默认 right）；状态栏 SSH 目标提示去掉尾随配置名；SFTP 底部常驻常用操作栏（上传文件/新建目录/刷新）与传输列表（空态/记录保留至清除/trash 清除图标），更多菜单仅保留上传文件夹与左右停靠，覆盖确认本地化并按操作类型显示目标名、冲突不产生失败传输行。前次 CLI 复现 `sftp_not_found` 实为 Git Bash MSYS 路径转换（需 `MSYS_NO_PATHCONV=1`），已记录 docs/15 §10。
  - 侧边栏分组结论：维持现有 2 组不进一步细分，矮窗口导航溢出风险记录为 OPT-025；新增 OPT-026 记录新 SFTP 交互真机 e2e 缺口。
  - WSL 测试环境：Ubuntu-24.04 新增 systemd `rabby-sftp-sshd.service`（端口 2222，用户 `pttest`，公钥认证，demo 目录 `/home/pttest/sftp-demo`）；用户配置已导入 `wsl-sftp-test`（「WSL SFTP 测试」，校验 0 诊断，真实 SSH/SFTP 已连通验证）。
  - 顶部标签图标开关与全屏（`660b29e`/`56df446`）：`app.show_tab_icons` 默认 `false`，设置 → 外观 → 界面新增 `settings-appearance-show-tab-icons`，顶部标签与溢出列表按开关显示/隐藏配置图标；顶栏新增 `win-fullscreen` 按钮（Windows 位于最小化前）与 `F11` 动作 `view.toggle_fullscreen`（`view.toggle_focus_mode` 保留但无默认键），全屏隐藏顶栏/底栏/状态栏并切换 OS 全屏，`F11`/`Ctrl+L` 退出恢复。
  - 合并 `test/ui-refresh-rate`（`87e0ef4`/`cab05f2`）：硬编码文案迁入 locale 并清理 allowlist、host:port 解析去重 `gpu_app/host_port.rs`、默认图标色统一 `DEFAULT_ICON_COLOR`、`TerminalMetrics` 占位色 transparent、`widgets/controls.rs` 拆分为 `inputs.rs`/`toggles.rs`/精简 `controls.rs`、新增 `source_tests/conventions.rs` 全仓 CJK/裸色值扫描；冲突解决保留 master 的 `InputBoxStyle.aria_label`、`progress_bar_with_id`、共享表格列 locale/断言。
  - 无终端空态与 SFTP 微调：空态改为单色 Tabby 风格启动器（24px 单色 `terminal` 图标 + `Rabby` 字样 + `menu_panel`/`menu_row` 操作面板），行依次为新终端、配置和连接、最近连接（最多 3 条，点击打开）、设置；无配置/打开失败态同风格展示，移除 tint 图标块/accent 按钮与废弃 `main.*` locale；SFTP 头部移除更多并改用 32px 按钮（修复选中背景侵入顶栏），更多移到底部操作栏（菜单锚定底栏上方并计入状态栏高度），传输列表开关改为纯图标+tooltip/aria；同步 docs/12/15、e2e 说明与源码断言。
  - 主题、标签与状态栏打磨（`8080496`/`cc764c0`）：顶部标签改为 1 开始序号、移除标签图标并彻底删除 `app.show_tab_icons`；新增 `tab.selected_indicator` 主题 token（亮色深绿/暗色柔和绿），精修内置 `graphite-dark` 中性灰阶/文字/边框/语义色；Local/WSL 不显示状态栏连接状态/目标块与连接过程文本流/日志（失败仍提示）；新增 `app.show_traffic` 默认 false + 外观界面开关 `settings-appearance-show-traffic`；状态栏「快速命令」固定文案/图标 + 中性选中态并保留显隐开关；移除底栏「发送命令」切换按钮与 `ui.send_input_expanded_profiles`，底栏可见时输入区常驻展开；快速命令栏选中态去蓝色改中性；状态栏无内容自动隐藏；清理设置说明冗余括号/默认值提示；修复 `git pull` 远端旧历史分叉冲突（`36a83b0` 用 `merge -s ours` 记录远端历史并保留本地最新树，master 可 fast-forward 推送）。
  - 合并两个未提交任务（`670ef52`/`81c6eb4`/`2b83206`）：① MCP P0–P2（`profile_show` 明文秘密脱敏 + `redacted_fields`、`profile_save` 禁写 `global`、background 不回退焦点、`session_open remember`、`session_list/focus` 不收编焦点；新增 `session_read`/`session_history`/`session_stats`、`session_wait` 上下文与历史回退；Core `session_logs.rs` 只读日志 list/read/search 与路径/上限保护、MCP 默认隐藏的 `log_*` + `log_access.enabled` 开关、CLI `logs`/`session wait --context-lines`、操作目录 28→34、GUI 日志读取工具组、文档/测试同步）；② 性能分析与优化（保存 `perf-analysis/REPORT.md` 记录；wtd 防抖 200→150ms，hot_update 284.9→233.7–243.2ms；`resolve_mono_family` 过滤已安装字体消除缺失字体 WARN）；docs/00/01/03/04/06/15/16 等同步。
  - 验证（真实结果）：`cargo check --tests -p rabby-gui -p rabby-profile -p rabby-core`、`cargo check --tests -p rabby-cli -p rabby-mcp-server -p rabby-core-client -p rabby-protocol -p rabby-sdk`、`rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check` 通过；`cargo build -p rabby-gui -p rabby-core -p rabby-cli` 重建二进制；未跑全量单元测试/E2E/真机 GUI（用户手动测试）；两项任务原 Agent 报告的定向单测/探针结果见 `.agents/fet.md` 与 `perf-analysis/REPORT.md`，本次集成未重跑。`scripts/e2e/gui-e2e/modules/reconnect.ps1` 与 `status-bar.ps1` 仍按本地终端重连断言，待后续适配（OPT-024）。

- **最新（2026-12-31，PR #26~#31 合并后统一集成复跑与文档收尾）**：
  - 已合入 PR #26~#31：性能优化（IPC/会话/渲染/日志/SFTP/WebDAV/观测）、顶底栏与本地默认 cwd、启动关闭与客户端连接复用、日志目录配置丢失/协议与 SDK 断言/profile 测试导入/GUI E2E 回归修复；合并策略改为保留完整历史的普通 Merge commit。
  - 本地 `master` 基线 `4521887` 与远端 `07b6cc5` 树内容等价（本任务未执行 fetch/push）；本轮在独立 worktree `terminal-wt-2` 基于 `4521887`、使用本地独立 `target/` 完成集成复跑，并修复 `EventEmitter` 溢出后队列空闲不补发 `TerminalResync` 的回归（`6ed04e1`）。
  - 集成验证（真实结果）：`cargo test --workspace --exclude rabby-gui` 938 passed / 11 ignored；`cargo test -p rabby-gui --lib` 318 passed / 1 ignored（修复前 1 failed）；`cargo test -p rabby-gui --bin rabby-gui` 35 passed；真机 GUI E2E 模块 `terminal`/`status-bar`/`settings`/`mcp`/`reconnect` 5 模块 / 236 checks 全通过；core e2e 261 断言、mcp-server e2e 25 tests、sdk e2e 39 checks 全通过；`rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check`、`check-conventions.mjs --local` 通过。
  - 未验证/未完成：其余 GUI E2E 模块（smoke/command-bar/workspace/connections/quick-connect/plugins）未在本轮重跑；真机性能基线（`scripts/perf/run-perf.sh`）与自动更新真机安装升级（OPT-016）未重跑；`FrameCoalescer` 丢弃计数未接入 `system.metrics`、`session.history` 分页/协议字段仍未实施；`OPT-022`（`disable_dynamic_title` 字段/开关）保留 `needs-decision` 待用户拍板。

- **最新（2026-12-29，合并 9 个功能/修复分支并发布 `v0.1.0-beta.2`）**：
  - 集成 PR #22 线性合并 #13–#21 全部 9 个分支：设置主内容区视图（`feat/settings-main-view`）、会话日志模板/轮转/分组（`feat/session-logging`）、快速命令迁移为 `kind: quick-commands` Profile（`feat/quick-commands-profile`）、串口修复与终端滚动条（`fix/serial-terminal-issues`）、文件夹/WebDAV 配置同步（`feat/config-sync-folder-webdav`，docs/14）、关闭 GUI 优雅退出 Core（`feat/exit-daemon-on-gui-close`）、自动更新（`feat/auto-update`）、SFTP 文件侧边栏与 CLI/MCP SFTP/SCP（`feat/sftp-file-panel`，docs/15，MCP 28 工具）、每用户唯一 daemon 与人类友好 CLI（`feat/daemon-unique-cli`）。
  - 冲突统一：`SystemShutdown` 保留单一实现（能力/插件拒绝/审计/监听释放/CLI `daemon shutdown`）并复用 auto-update 离线抑制；CLI `daemon ...` / `sftp` / `scp` 默认人类文本 + 全局 `--json`、`rabby mcp --json`；设置视图 `settings_ui.is_open()`；主题 metrics 127 键；`docs/13` OPT 重编号（016/017 auto-update、018 config-sync、019 serial）。
  - 合并态验证：非 GUI 全量 `check/test --workspace --exclude rabby-gui`、GUI `check`/`--lib`（286 passed/1 ignored）/`--bin` 源码守护（34 passed）、`rabby-docs --check`、`check-conventions --local`、core e2e 261 断言、mcp-server e2e 25 项通过；真机 GUI e2e 本轮按任务要求未重跑（各分支已独立核验，已知 `settings` 模块偶发 `ui-dropdown-row-2` 抖动）。
  - 发布：`master` 打 annotated tag `v0.1.0-beta.2` 触发 Windows CI（docs 校验、非 GUI 检查/测试、GUI 检查、release 构建、NSIS 打包与 GitHub Release）。

- **最新（2026-12-29，Windows CI/Release、分支保护与规范校验、主题导入完善）**：
  - CI 修复 Linux/macOS 编译与 Windows 测试并发碰撞后，按用户要求收敛为仅推送 tag 时运行 Windows；启用 `Swatinem/rust-cache` 缓存并构建 release 可执行文件发布 GitHub Release；已推送内测 tag `v0.1.0-beta.1`，Release 资产包含便携 ZIP、`SHA256SUMS.txt` 与三个 exe；CI 流水线后续改为仅 Windows（Linux/macOS 平台校验不再跑）。
  - 仓库改为 public 并开启 `master` 分支保护：只允许 PR 合并、线性历史、禁 force push/删除、管理员受限并要求 `pr-conventions` 状态检查；新增 `CONTRIBUTING.md` 规范、`.github/pull_request_template.md`、`.github/workflows/pr-conventions.yml` 与 `scripts/dev/check-conventions.mjs`，校验分支命名、提交信息、PR 描述模板/检查项与 CHANGELOG 格式；已通过 PR #1/#3/#4 合入并验证规范工作流。
  - GUI 主题导入完善：原生选择器提示并校验 `.yaml`/`.yml`/`.json`（缺失/非法扩展名不读取不落盘）、规范化 `.theme.yaml`/多后缀/大小写/非 ASCII 文件名的主题 id/name、补强 YAML/JSON 语法与 schema 字段形状/颜色/继承/未知键校验；新增无头 GUI 测试覆盖导入入口、合法导入经 Core 持久化、非法语法/扩展名与冲突取消/重命名；验证 GUI lib 226 passed/1 ignored、theme_import 15 passed、headless connections theme_import 2 passed、docs 校验通过。
  - 品牌工具与仓库清理：移除 `tools/brand` 独立 target，品牌校验/改名并入 `crates/brand::tool`（CLI/Core/GUI 共用）；清空 Git 历史为单个初始提交，删除旧远端分支/tag/Release 后以新内测 tag 重建 Release（含 NSIS 一键安装包 `Rabby-<version>-windows-x64-setup.exe`）。

- **最新优化（2026-12-28，CLI 薄壳化，Release 11.29 MB → 3.40 MB，未推送）**：
  - `rabby mcp` 改为薄 launcher，启动 `rabby-daemon --mcp-stdio`（隐藏内部模式，不启动 Core daemon/socket）复用 `crates/mcp-server` stdio 适配器；`crates/mcp-server` 增加默认开启的 `http` feature，只由 Core 启用，CLI 不再链接 `rmcp`/`axum`/`hyper`/`tower` 等 MCP/HTTP 栈；
  - 新增 `profile.import` Core RPC（`Request::ProfileImport`、`ProfileImportResult`、core-client 阻塞/异步方法与 Core `profile_import` 模块），CLI `profile import` 只读文件并调用 Core 校验/原子写入；移除 CLI 本地导入校验逻辑；
  - `rabby-profile` 增加可选 `validation` feature（默认开启，仅 Core/GUI/profile-store 启用），CLI 构建图不再包含 `jsonschema`/`fancy-regex`/`url`；将 `BUILTIN_PROFILES`/`builtin_profile_ids` 上移到 `crates/profile`，CLI 移除 `rabby-profile-store`、`rabby-logging`、`serde_yaml` 直接依赖并使用 `rabby-paths`；
  - CLI Release 体积 `11,293,696 → 3,396,608` 字节（约 **-69.9%**）；`rabby-daemon` 保有完整 MCP stdio/HTTP 共享库，GUI 仍 23 MB、daemon 仍 27 MB；
  - 验证：core e2e 236 assertions、mcp-server e2e 24 tests、CLI 单测 15、Core `profile_import` 单测 2、非 GUI workspace 测试、GUI 默认 lib 223/1、源码守护 27、gpu-test 无头 272/1 全通过；真机 GUI e2e 未重跑（改动不涉 UI）。
- **最新重构（2026-12-28，全面改名 Rabby、品牌单一源与界面微调，未推送）**：全仓工作树从旧名切换为 **Rabby / rabby**（按禁兼容总则，无旧名别名/迁移）：Cargo 包/库/二进制 `rabby-*`、CLI `rabby`、Core 包 `rabby-core` 通过 `[[bin]]` 输出 `rabby-daemon`、GUI `rabby-gui`；环境变量 `RABBY_*`、数据目录 `%APPDATA%\rabby`、keyring/IPC/项目配置目录 `.rabby/profiles`、打包产物 `Rabby-<ver>-windows-x64-*`、脚本 `rabby-path-env.ps1`、文档/CI/e2e/示例全同步；新增品牌唯一源 `crates/brand/src/lib.rs`（静态 `rabby_brand` 常量）+ `tools/brand`（`brand-tool check`/`rename`），运行时展示名/路径/IPC/keyring/环境变量/二进制名/MCP 名称/User-Agent 等引用常量；自动检测 PowerShell 名称精简为 `PowerShell`（`Windows PowerShell` 仅保留系统路径/说明），顶栏胶囊宽度收紧为 `128/96` 且「选择配置」移除尾部箭头，快速命令栏 chip 间距 `space.sm`（8px）、加号按钮图标改为内联 16px。
- **最新合并（2026-12-28，UI 方案 B、设置/配置/打包批次，未推送）**：线性合入 C–H 六条分支：
  - 侧栏方案 B（圆角卡片、`metrics.nav.width=200` 与标签宽度解耦）、设置侧栏 16-viewBox 线性图标 20 档（`ui_icon_nav_item`）、顶栏右侧「选择配置」「设置」胶囊按钮：`f27b22d`、`b2ac0d5`；
  - 下拉面板分组头/行 `flex_shrink_0` 修复截断、anchored select 改为 mouse-down 切换且鼠标 click 不重复触发、连接页筛选行补垂直间距、统一只读路径 + 尾部图标按钮的 `OpenFolderField`、选择器移除「打开配置文件夹」底部栏：`6452eaa`、`c85c75f`；
  - 高亮与快速命令统一组/行布局、默认组星标、命令休眠（`enabled=false` 不显示但保留配置）、四功能总开关短文案：`5c7a0b7`、`ba72b45`、`e10fd82`；
  - 终端缓存行数全局 `terminal.scrollback_lines`（默认 10000，范围 1000–100000，Profile 可显式覆盖）、内置/SSH 导入虚拟会话组（`__builtin__`/`__sshconfig__` 默认不绑定、默认拒绝 MCP/日志，用户手动启用绑定）：`33d481f`、`713112d`；
  - 常规页合并「关于与帮助」为 Basic / About 两个 Tab（导航 12 项）、`workspace.restore_sessions`、开机自启动（HKCU Run）、恢复默认设置确认弹窗与完整落盘/快速命令重置流程、彻底移除外部编辑器配置：`35d90e6`、`2f67e72`；
  - Windows 打包：默认数据目录改为 Roaming AppData（`%APPDATA%\rabby`，仅 `.portable` 或 `RABBY_PORTABLE=1` 用便携目录）、Core 安装布局 `bin` 定位、NSIS 安装包（开始菜单/桌面快捷方式 + HKCU PATH 注册 + 卸载清理且保留用户数据）、便携 ZIP 与 `SHA256SUMS`：`e1c1d85`、`a145382`、`4dd9cfa`；
  - 整合修复：顶栏胶囊控件抽取到共享 `widgets/pill.rs`（保持单文件 ≤1200 行）、无头测试与下拉 `test_support` 适配、源码断言更新、e2e 夹具移除 `app.editor` 并适配 12 导航/About Tab/选择器无文件夹：`34eec08`、`8db41ed`。
- **分支/状态**：`master`（已线性合入 WASM 插件原生化 `fd44fa7`/`f387463`、wt-1 设置页合并/外观/放大模式分支、MCP Token 与配置页改造 `960e294`/`c2515a2`、wt-3 配置和连接 UI 与真实逻辑 `604a767`/`dd60f2f`、选择器分组与连接反馈 `7fe063e`、新会话标签先打开再连接 `95ea5f6`、弹窗下拉层叠与共享基础控件 `250b503`→`42b0207`、多高亮组与快速命令组配置页 `fcf2b27`；未推送）。已完成：WASM 插件原生化；插件页清理 + `plugins.wasm` 默认资源限制；设置导航扩展为 12 项（新增日志/高亮/快速命令配置页）、顶部帮助浮层、字体/字号/间隔下拉、UI 缩放与放大模式、持久设置标签；Shell 集成（资源管理器右键从目录打开终端、GUI 单实例转发、Core 本地 Shell 回退与 cwd 覆盖）；终端字体粗细、光标形状与光标闪烁配置；MCP 默认生成 64 位明文 Token（输入框内刷新/显隐）/安装提示词、监听地址直接输入与工具分组开关；配置和连接页/弹窗接入真实 Profile 持久化、分组、默认值、模板、密钥串密码与会话行为。
- **进行中**：最新 UI 与 Rabby 改名后的真机 GUI e2e 已全量重跑通过（11 模块 / 351 checks）；无头测试套件由子 Agent 复跑全通过（非 GUI 749 passed / 11 ignored、GUI 默认 lib 223 passed / 1 ignored、gpu-test 272 passed / 1 ignored、源码守护 27 passed）；旧 target 成果物清理后后台重建 debug/release 已完成（debug 1m20s，release CLI/Core 6m12s + GUI 4m27s）。
- **最新合并（2026-12-27，兼容清理收尾）**：线性整合任务 1/2 + 收尾验证（`chore/compat-cleanup-verify`：`b6b3266`、`d2ad695`、`f7d6029` 及后续整合修复）：删除 `local-default`/`hidden_compat_profile` 兼容链路并统一解析到检测到的具体本地 Shell（保留 `git-bash`/`local-bash` 平台展示去重）；所有内置/生成 Profile 与 `global.yaml` 模板改为无注释最小 YAML（保存/写回与行级 patch 仍保留用户已有注释）；移除主题旧序列化回退；同步当前版本契约文档（无兼容矩阵）；整合更新 GUI 源码断言、plugin e2e（校验用户注释保留与 YAML 合法）及 mcp-server e2e 的 target 二进制定位（现按 PR #33 使用各 worktree 本地 `target/`）；验证非 GUI 全量测试、GUI lib/源码断言/`yaml_comments`/`connections_ui_tests`、docs 校验、core e2e 236 断言、plugin e2e 48 checks 通过；未推送。
- **最新合并（2026-12-27）**：CLI/GUI 对齐阶段 1（`8ac43a3`/`8a629d9`：`core mcp`、`profile create/delete`、`session stats/history/read/open-dir`、`session snapshot --format`、`attach` 可见性/seq/重同步）、关于与帮助页精简（`b9c2850`：移除复制路径按钮与轮转说明）、兼容清理阶段 1（`8146423`/`39b382c`：删除旧数据目录迁移层、CLI `profile migrate`/`--source`/旧 `data.id` 输出、低风险别名与 SDK 死错误码，`runtime-state.json` 严格反序列化）；文档同步并验证非 GUI 全量测试、core e2e 236 断言、plugin e2e 42 checks 通过；未推送。
- **配置和连接 GUI 测试体系（2026-12-27）**：线性合入 `ac886e1`→`c5da024`（未推送）：新增 `gpu-test` feature 与 gpui-kit 无头集成测试（真实 `GuiApp` + 隔离真实 Core，`connections_ui_tests` 共 46 项通过、0 失败），覆盖配置和连接页、弹窗、分组、选择器、高级设置、弹窗点击阻断、新增代理/分页/流处理/脚本/色彩/输入控件及 SSH/Local/WSL/Serial/Telnet 全部可见控件；共享控件/配置连接页补充 `accessibility_id`（UIA AutomationId）与输入框 TextInput 角色；替换过期 `connections` 真机 e2e 为基于 UIA 的真实 GPU 端到端（配置页编辑/新建/克隆 + Local/WSL/SSH 密钥/Serial COM3/Telnet 真实会话与新分页控件，33 项通过）；`scripts/e2e/run-gui-headless-connections.sh` 统一运行无头测试。
- **配置和连接缺陷修复（2026-12-27，`45e5bc4`）**：修复默认配置下拉内置项索引错位、分组图标/颜色校验、非空分组删除缺少保留按钮及后代分组残留；Serial 数据位/停止位校验与归一化并移除 Mark/Space；Local argv 切换按当前命令行拆分并保留 Windows 路径反斜杠、扩展 PATH 改为普通文本；WSL 参数引号往返并新增 WSL 默认值行；`show_recent` 非法输入内联报错；选择器遵循 `show_builtin` 开关。补充/更新对应无头测试后共 43 项通过。
- **配置和连接 Tabby 对齐与弹窗遮罩修复（2026-12-27，`b8ce560`→本轮）**：所有弹窗/浮层遮罩统一 `.occlude()` 阻断点击穿透并新增无头回归；内置模板行补齐 SSH/Telnet/串口/原始套接字四项（无异常提示文案，Tabby 端口/流处理默认值）并同步顶部选择器；逐项对齐中英文文案（数据位数/一般/一次发送一个字节数据/用户名 Ask every time 等，移除奇怪模板描述）；Profile schema、Core 会话中间件与适配器补齐 Tabby 字段：SSH 代理命令/SOCKS5/HTTP CONNECT、算法偏好、X11/Agent 转发、高级开关、登录脚本与退格键；Serial/Telnet 流处理（输入模式/换行符/输出模式/十六进制转储/回显/readline）、XOFF/Xany、Windows Mark/Space 校验（DCB）；Local 管理员运行与目录选择、WSL/Local/SSH/Serial/Telnet 色彩主题（`appearance.theme` 按配置渲染）；编辑弹窗分页补齐 SSH 7 Tab（通用/端口/高级设置/加密方法/色彩/登录脚本/输入）、Serial 5 Tab、Telnet 3 Tab、Local/WSL 通用+色彩。无头测试扩充至 46 项通过；真机 GPU `connections` 模块 33 checks 通过（Local/WSL/SSH/Serial COM3/Telnet + 新分页控件可见性）。
- **已验证（2026-12-28，Rabby 改名后）**：`cargo run -p brand-tool -- check` 通过；`cargo run -p rabby-docs -- --check`（14 现行文档 + 11 ADR）通过；`cargo test --workspace --exclude rabby-gui` 749 passed / 11 ignored 通过；`cargo test -p rabby-gui --lib`（默认 feature）223 passed / 1 ignored；`cargo test -p rabby-gui --bin rabby-gui -- --test-threads=1` 27 passed；`cargo test -p rabby-gui --lib --features gpu-test -- --test-threads=1` 272 passed / 1 ignored；真机 GUI e2e 全量 11 模块 / 351 checks 通过（smoke 11、settings 120、mcp 60、quick-connect 27、terminal 8、command-bar 22、workspace 20、status-bar 18、plugins 10、connections 33、reconnect 22；修复 `1f23bb5`）；旧 target 成果物清理后后台重建 debug/release 完成。

## 2. 已完成功能

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| Core daemon | ✅ | session/PTY/SSH/WSL/Serial/Telnet、重连、持久化恢复/scrollback、插件 Host/Hook、内嵌 MCP HTTP、审计/安全边界 |
| CLI / MCP Server | ✅ | 共用 `crates/core-client`；MCP 28 工具（含 SFTP/SCP），stdio 由 `rabby mcp --json` 提供，HTTP 仅 Core 内嵌；CLI 默认人类文本 + 全局 `--json`，管理子命令 `rabby daemon ...`（含 `shutdown`）；独立 MCP 可执行程序已移除 |
| 外部 SDK | ✅ | `rabby-sdk` 全量覆盖安全操作/事件、阻塞门面、`PluginClient`、`plugin_runtime`、Target API 重导出 |
| 插件后端（external + WASM） | ✅ | `kind: external` 独立进程 Host + `rabby-sdk`；`kind: wasm` 单个 `.wasm` 在 Core 内嵌 Wasmtime 32.0.1 沙箱执行（`global.plugins.wasm` 可配默认内存 1–64 MiB/CPU fuel/超时，manifest 显式值优先；trap 隔离、无 UI 贡献、零 host 导入）；`rabby-wasm-plugin-sdk` + `examples/plugins/wasm-hello`；`kind: builtin` 已移除 |
| 原生日志与命令栏 | ✅ | logging 为 Core 原生（`rabby_logging::SessionLogSink` + `session.logging` RPC + CLI `logs` 原生，支持文件名/时间戳模板、轮转与分组目录）；command-bar 为 GUI 原生，数据存于 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`，经 `profile.*` RPC 读写 `profiles/` YAML）；旧内置插件 ID 与旧本地数据路径已删除（禁兼容） |
| GUI 基础界面 | ✅ | Tabby 风格设置页（方案 B 圆角侧栏 + 12 项导航 + 20 档线性图标、常规 Basic/About Tab、关于帮助并入常规、恢复布局/恢复会话/自启动/重置默认、持久设置标签、字体/字号/间隔下拉、放大模式）、顶栏胶囊按钮与统一打开文件夹控件、终端缓存行数配置、高亮/快速命令统一行布局+默认星标+休眠、内置/SSH 虚拟会话绑定组（默认不启用）、配置和连接页与编辑弹窗接入真实 Profile/global.yaml/Core（列表/父子分组/四类内置模板/克隆/隐藏/默认配置/高级设置/密钥串密码；SSH 7 Tab/Local 2 Tab/WSL 2 Tab/Serial 5 Tab/Telnet 3 Tab 与流处理中间件、SSH 代理与算法、色彩主题、弹窗遮罩防穿透）、MCP 页（3 Tab：基本/访问控制/会话绑定；服务状态与启停/重启、当前连接弹窗、监听 IP/端口分行、默认 Token 首尾掩码与框内眼睛/框外重新生成、常驻 JSON 配置预览、访问控制合并工具权限与限额）、连接选择器/快速连接（新建会话标签先打开再连接，连接中/失败都在标签内呈现）、SSH 密码/串口波特率浮层、共享基础控件（FormRow/TabStrip/输入框/下拉/按钮/开关/分段等，弹窗内下拉叠加在弹窗之上）、标签/主题/搜索/IME/高 DPI、终端字体粗细/光标形状/闪烁、右键菜单、原生日志录制、原生底部命令栏（v2 多命令组按非内置会话绑定）、多高亮组按非内置会话绑定、日志配置页、Shell 集成（Windows 资源管理器目录右键打开终端） |
| GUI 状态栏与插件页 | ✅ | 原生状态栏 `[插件更多?]→[SFTP 文件(仅 SSH)]→[命令栏显隐]→[日志录制]→[外部插件段]→[修改波特率(仅串口)]→[重连最右]`；SFTP 文件侧边栏（仅 SSH，docs/15）；顶栏移除底栏开关；三处弹窗统一顶部居中浮层；设置→插件页顶部插件目录安装入口 + 已安装插件启停 + WASM 默认资源限制表单（内存/CPU fuel/超时），移除过时空态/内置/贡献/YAML 描述 |
| 配置/文档/i18n | ✅ | YAML-only + 用户已有注释保留（内置/生成的 Profile/global 模板无注释）、Windows 默认 Roaming AppData 数据目录（仅 `.portable`/`RABBY_PORTABLE=1` 便携）、NSIS 安装包 + 便携 ZIP 打包（PATH 注册与卸载保留数据）、配置同步（文件夹/WebDAV，docs/14）、自动更新（GitHub Release 检查/校验/安装）、`zh-CN`/`en-US` 资源嵌入与热切换；文档 00–15 连续编号 + front matter 规范 + `cargo run -p rabby-docs -- --write/--check` 自动索引（`docs/adr/00-index.md` 同步生成） |
| GUI e2e | 🟡 | `scripts/e2e/run-gui-e2e.ps1 -Module <name|all>` 分模块脚本；配置和连接已有 gpui-kit 无头全套与真机 UIA `connections` 模块覆盖；脚本已适配 12 导航/About Tab/选择器移除文件夹/移除 `app.editor`；2026-12-31 复跑 `terminal`/`status-bar`/`settings`/`mcp`/`reconnect` 5 模块 / 236 checks 通过，其余模块待独占锁下补跑（已知 `settings` 曾偶发 `ui-dropdown-row-2` 抖动，本轮未复现） |

## 3. 待办（按顺序）

1. 真机 GUI e2e：2026-12-31 已持独占锁复跑 `terminal`/`status-bar`/`settings`/`mcp`/`reconnect` 5 模块 / 236 checks 通过；剩余 `smoke`/`command-bar`/`workspace`/`connections`/`quick-connect`/`plugins` 待独占锁下补跑（已知 `settings` 偶发 `ui-dropdown-row-2` 抖动，本轮未复现）。
2. 最终验证：补跑剩余真机 GUI e2e 模块、真机性能基线（`scripts/perf/run-perf.sh`）与自动更新真机安装包升级验证（OPT-016）；确认 `v0.1.0-beta.2` 的 Windows CI 全流程与 Release 资产。
3. 已知限制/后续：WASM 插件暂不提供 UI 贡献（toolbar/status_bar/command_bar/settings/WebView）；示例 `.wasm` 不入库，需 `rustup target add wasm32-wasip1` 后由 `build.sh`/`build.ps1` 构建；分屏暂缓；真实中文 IME/读屏人工复核；macOS/Linux 实机；MCP 流式通知/Resources；拦截型 Hook；SSH 高级认证实机项。

### 后续需求（用户 2026-12-26 拍板，晚点再做，先记录）

5. **配置和连接 1:1 复刻（2026-12-27 已恢复 Tabby 分页与控件并接入真实逻辑；剩余限制见 `docs/03-profile-spec.md` §6.8）**：
   - 用户提供的全部截图保存在 `D:\Workplace\Codes\tabby-ui-preview\preview\user-screenshots\`（01-09），完整逐项核对清单见 `D:\Workplace\Codes\tabby-ui-preview\preview\connections-1to1-checklist.md`；**截图里的功能与控件必须全部复刻**，不能以“暂不支持”删掉控件；Rabby 缺少的 Profile schema/Core/适配器能力需补齐并写校验/测试（确属平台不可用的按平台条件隐藏并在核对表注明）。
   - 范围包括但不限于：顶栏 `配置 | 高级设置` Tabs；配置列表（默认新标签页配置下拉、筛选、`+ 新建` 下拉含新配置/新建分组、分组树折叠/编辑/删除/嵌套、分组默认配置设置、行图标/颜色/名称/描述/类型徽标/启动/更多菜单 Duplicate/Hide/Show/Delete、内置只读、默认终端）；高级设置（在选择器中显示最近配置数量、在选择器中显示内置配置开关、终端标识下拉、默认“连接到”类型下拉、默认配置设置按类型编辑/删除）；新建模板选择器（`选择一个基本配置作为模板` + Template（SSH 连接/Telnet 会话/串口连接/原始套接字连接）/ Duplicate an existing profile 列表）；编辑配置弹窗左列（名称/分组/图标/颜色/禁用动态标签页标题/在会话结束时关闭 自动/保留/重连/关闭/连接后清空终端）与按类型 Tabs（SSH：通用（连接模式 Direct/Proxy command/Jump host/SOCKS proxy/HTTP proxy、Host/Port、用户名、身份验证方法 自动/密码/密钥/代理/交互式、保存/忘记密码 keychain、私钥列表增删）/端口（端口转发）/高级设置（X11、Agent forwarding、Skip MoTd/banner、Reuse session、Remember current directory、Terminal type、Keep Alive Interval、Max Keep Alive Count、Ready Timeout）/加密方法（Ciphers/Key exchange/HMAC/Host key/Compression）/色彩（配色方案选择器）/登录脚本/输入；串口：通用（Device/Baud rate/Stream processing settings）/高级设置（Data bits/Stop bits/Parity/RTS-CTS/XON/XOFF/Xany/Slow feed）/色彩/登录脚本/输入；Local：通用（命令行编辑器、Run as administrator、Working directory+文件夹选择、Environment 编辑器）/色彩；Telnet：通用（Host/Port/Stream processing settings）/登录脚本/输入；WSL 与原始套接字模板对应控件）；分组编辑弹窗（名称/父分组选择/图标/颜色/分组默认配置设置/删除）；以及这些控件的真实 Core 持久化/热更新/校验与真机 e2e。
   - 验收必须逐项对照上述清单截图/源码检查功能缺失与控件缺失，并提交核对表；不得以“窗口存活”代替。
6. **三个功能需要 GUI 配置界面（逐项真实生效并写回 Core 配置）**：
   - **日志配置界面**：支持配置日志时间戳（是否启用/格式/时区等）、轮转大小（`max_size_mb`）、轮转计划（`hourly/daily/weekly/none`）、保留文件数（`max_files`）、保留天数（`max_age_days`）、压缩、app/session 日志开关与格式/目录等；保存/热更新到 `global.yaml logging`，按 UI 规范分页/对齐。
   - **快速命令栏配置界面**：支持配置快速命令（查看/添加/编辑/删除/排序/默认命令等）与命令栏相关选项（含高亮/显示相关设置，具体范围设计时与用户确认）；真实持久化并热更新生效（数据归属按最终原生/WASM 插件架构确定）。
   - **高亮配置界面**：支持配置日志/终端高亮规则（`logging.highlights`：pattern、scope、颜色/粗体等样式、priority、enabled，增删改与校验/诊断）及命令栏/输入高亮（若指该范围需设计确认）；规则校验、诊断展示与热更新生效。
   - 以上三个配置界面必须遵守 `docs/12-ui-design.md` 与 `.agents/skills/ui-design/SKILL.md`，逐控件核验（操作→UI 变化→Core 落盘/热更新→重载保持）并补单测/真机 e2e。
7. **交互与主题导入补充（用户 2026-12-26）**：
   - **能枚举就优先选择控件**：有限枚举项（连接类型、认证方式、终端标识、默认连接类型、轮转计划、编码/行尾、主题/配色方案等）一律用下拉/分段/开关，不让用户手输；仅自由文本、路径、数字或开放列表用输入框，路径/文件/目录提供浏览/选择按钮；不支持项不展示。已写入 `docs/12-ui-design.md` §3.1 与 UI Skill 清单。
   - **配色方案/主题文件导入**：设置→配色方案（及合适入口）支持从文件导入主题/配色方案；至少支持合法 Rabby YAML `kind: theme` Profile，并设计常见终端/Tabby 配色 JSON 转换（支持格式范围实现前与用户确认）；导入前做路径/大小/YAML/SVG/字段校验与预览，同名冲突需确认覆盖或重命名；导入后保存为用户主题 Profile（文件/经 Core 写入）并热加载；非法文件明确报错、不写入目标目录。
8. **设置页按实际功能合并 + 顶部帮助按钮（用户 2026-12-26）**：
   - **不逐页复刻 Tabby**：按 Rabby 实际功能组织/合并设置页，不为对齐 Tabby 保留空页或重复页。建议在现有 UI Agent 合并后收敛导航为：
     - `通用`：原「应用」+「窗口」——语言、动画、启动恢复布局（`restore_layout`）；应用信息/仓库/Issue/版本号移入顶部帮助；
     - `外观与主题`：原「外观」+「配色方案」+ 窗口外观项——主题模式/深色/亮色主题/主题导入、密度、UI 字体/字号、终端字体/字号/行高/连字（页内可按需分「外观 / 配色方案」Tab）；
     - `终端`、`配置和连接`、`配置同步`（保留）、`快捷键`、`MCP`、`插件`、`配置文件`。
     - 合并后更新 `AGENTS.md`、UI 规范、Skill、locale 与 e2e。
   - **顶部栏帮助按钮**：在顶部栏右侧（设置齿轮左侧/窗口控制附近）增加问号/帮助图标按钮（带 tooltip 与 aria label）；点击打开帮助浮层/帮助页，展示应用名与版本号（`CARGO_PKG_VERSION`）、项目仓库页面（按实际仓库地址）与「提交 Issue」链接、文档/反馈入口等；从设置→应用页移除重复的仓库/Issue/版本展示；外链用系统浏览器打开，不展示敏感信息；按 UI 规范实现并补测试/e2e。

## 4. 常用验证命令

```bash
cargo check --workspace --exclude rabby-gui
cargo test  --workspace --exclude rabby-gui
cargo test  -p rabby-gui --no-default-features
cargo test  -p rabby-gui
cargo build -p rabby-core -p rabby-cli -p rabby-gui
SKIP_BUILD=1 BIN_DIR="$PWD/target/debug" bash scripts/e2e/run-plugin-e2e.sh
SKIP_BUILD=1 BIN_DIR="$PWD/target/debug" bash scripts/e2e/run-wasm-plugin-e2e.sh
SKIP_BUILD=1 BIN_DIR="$PWD/target/debug" bash scripts/e2e/run-core-e2e.sh
SKIP_BUILD=1 BIN_DIR="$PWD/target/debug" bash scripts/e2e/run-mcp-server-e2e.sh
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
```

资源基线脚本见 `scripts/perf/`；WSL 实测脚本见 `scripts/runtime/`；打包布局见 `scripts/packaging/package-windows.sh` 与 [09-naming-and-packaging.md](09-naming-and-packaging.md)。
