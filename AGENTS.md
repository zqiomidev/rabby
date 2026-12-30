# AGENTS.md — Rabby 仓库协作规范

本文件面向在此仓库工作的所有 AI Agent 与协作者。动手前先读本文件与 [docs/PROGRESS.md](docs/PROGRESS.md)（唯一进度与待办真相源；历史变更见 [CHANGELOG.md](CHANGELOG.md)）；设计细节以 [docs/00-index.md](docs/00-index.md) 列出的现行文档为准。

## 1. 项目定位（必须遵守）

- **禁止考虑任何兼容（总则，优先级最高）**：产品当前**未发布**，在版本 **`< 1.0.0`** 之前，**一律禁止考虑、设计或实现任何形式的向后/向前兼容**——涵盖旧名/别名兼容、旧数据目录与配置文件迁移、keyring 服务名回退、协议/IPC/错误码兼容、插件 API 与 ID 前缀兼容、CLI 参数兼容、旧版本行为兼容等**所有兼容**。改名、改结构、改字段时直接全量替换并删除旧路径，不写兼容分支、不保留回退、不加迁移层；直到版本达到 `1.0.0` 才重新评估兼容策略。（本条优先于其余所有条款中任何暗示兼容或迁移的表述。）
- 产品名 **Rabby**（`Cargo.toml`、crate、二进制、默认路径、keyring 服务名均已是 rabby；不做旧名兼容/别名）。品牌唯一源为 `crates/brand/src/lib.rs`（包 `rabby-brand`）静态 Rust 常量，业务代码优先引用 `rabby_brand::*` 而非散写字面量；校验与改名逻辑内置在 `rabby_brand::tool`（不保留独立 `brand-tool` target），`cargo test -p rabby-brand` 校验与 Cargo 元信息一致，未来整体改名调用 `rabby_brand::tool::rename` 并同步检查/提交。
- 以配置文件为唯一控制面：**YAML 单格式，不支持 TOML**（`docs/03-profile-spec.md`）；用户界面统一称「配置 / 配置和连接 / 配置文件」，协议/内部数据结构沿用 `Profile` 命名。
- **Core daemon 是唯一事实来源**；GUI / CLI / MCP Server 是薄客户端；不直接读写终端模型/PTY/SSH 连接或用户配置文件（经 Core）。
- **MCP 身份是 MCP Server**（`docs/06-mcp-server.md`）：本产品对外暴露终端控制 Tools 供外部 Agent 调用；**不做 MCP Client**，不连接第三方 MCP Server，不做 MCP 管理面板。可选的嵌入式 Streamable HTTP 安全配置见 docs/06 §4。
- 所有客户端输入统一走 Core 的 `session.input` / `command.run`；`source` 由适配器固定（`gui`/`cli`/`mcp`/`sdk`/`plugin`），不可由调用方伪造。**插件身份与 source 分离**：GUI/CLI/MCP/SDK 分别以 `gui`/`cli`/`mcp`/`sdk` 来源执行，只有外部进程插件使用 `source=plugin`（Core 强制固定）；`kind: wasm` 插件在 Core 内嵌 Wasmtime 沙箱执行，无 IPC 插件身份（详见 docs/10）。
- 秘密（keychain 值、SSH 密码/passphrase、MCP HTTP Token 等）永远不进入日志、错误、MCP 响应、SDK/插件载荷；密钥/secret 读取是硬禁止，不可被权限配置覆盖。

## 2. 进程与通信边界

- **Core 启动策略**：每用户唯一 daemon（`<data-root>/runtime/daemon.lock` 独占锁 + 绑定后写入 `daemon.json` 端点发现文件；第二个 daemon 立即拒绝并非零退出）。普通 CLI 命令与 GUI 启动时按共享 `core-client` 端点解析（显式 `--socket`/`RABBY_SOCKET` → 发现文件 → 默认 per-user socket）若 Core 未运行，自动后台拉起 Core（detached + 等待 socket 就绪）；已运行则直连。**MCP Server 与 `rabby mcp --json` 一律不得启动 Core**（`rabby mcp --json` 仅启动 daemon 的隐藏 `--mcp-stdio` stdio 适配模式，不启动 daemon/socket、不参与锁；不带 `--json` 的 `rabby mcp` 只打印用法提示并退出非零），Core 不可用返回 `core_unavailable`。CLI 管理子命令统一为 `rabby daemon ...`（无旧 `core` 别名）；普通 CLI 默认输出人类可读文本，全局 `--json` 输出结构化 JSON。
- **GUI 不维护 Core 状态**：不在界面上显示/管理 Core 在线/离线/版本状态，不提供重连 Core 的状态机；启动时连接或自动拉起 Core，**若拉起失败直接弹出异常对话框（包含错误信息）然后退出**。
- **关闭 GUI 与 Core 生命周期**：`app.exit_daemon_on_gui_close` 默认 `true`，GUI 真正退出（`close_behavior: exit` 关闭窗口或托盘菜单「退出 Rabby」）时先经 `system.shutdown` RPC 优雅关闭 Core daemon（2s 超时兜底，Core 不可用/失败仅退出 GUI）；`close_behavior: tray` 隐藏到托盘不退出 GUI/daemon；设为 `false` 时仅退出 GUI、Core 与会话继续运行。普通 IPC 断开永不触发 Core 退出。设置 → 常规 → 基础提供对应开关。
- CLI 与 MCP Server 必须共用 `crates/core-client` 共享操作层，参数、行为、结果与错误码保持一致。
- **不做二进制 IPC 协议**：所有控制面/非终端交互走现有长度前缀 JSON IPC。终端高吞吐输出先做 P0 优化（可见会话订阅过滤、脏行、按帧合并、有界最新态队列 + snapshot 重同步、GUI 后台解码）；共享内存数据面是 benchmark 门槛后的可选加速（`docs/02` §5.6），默认不启用。
- **配置同步由 Core 独占执行**：用户 Profile 目录直属 YAML 的文件夹 / WebDAV 双向同步由 `crates/config-sync` + `apps/core/src/sync.rs` 完成，配置位于 `global.yaml` 的 `sync` 段；GUI/CLI/MCP 只经 IPC（`sync.status` / `sync.run` / `sync.setPassword`）操作，不直接读写同步目录/WebDAV/密码。WebDAV 密码只存 OS 钥匙串，明文秘密阻止同步，冲突不覆盖任一方；详见 [docs/14-config-sync.md](docs/14-config-sync.md)。

## 3. GUI 硬性原则（用户明确要求）

违反即验收不通过：完整规范见 [docs/12-ui-design.md](docs/12-ui-design.md) 与项目 Skill `.agents/skills/ui-design/SKILL.md`（`.qoder/skills/ui-design`、`.workbuddy/skills/ui-design` 为软链；任何 GUI/控件/设置页/弹窗改动必须先遵循；除非用户明确要求，不要先生成 UI 示意图/截图供确认，直接实现并验证）。

- **直接参照 Tabby 实现**：设置 UI、配置和连接页、连接选择器/快速连接/密码与波特率浮层以 Tabby 截图与源码为准（参考资料在 `D:\Workplace\Codes\tabby-ui-preview\preview\`）；图标可沿用同款。
- **简洁、可读**：默认 UI 文本 ≥13px（12px 仅必要性例外，如紧凑 badge/key_badge）；不要装饰性小字堆叠；图标 + 正常字号文字交互，图标带 tooltip/可访问名称；无重复信息/重复入口；非必要信息（路径/ID/技术字段）默认隐藏或放 tooltip/展开；**禁止说明文字墙**，说明只保留必要 1–2 行，长页面按语义分 Tab。
- **图标按角色分档**：只调整已有图标、不为表单行/分区标题新增图标；主导航/一级/独立主图标用 `metrics.icon.size.nav`（24，下限 24）；设置侧栏导航项用 `metrics.icon.size.nav_item`（20，线性描边 SVG，统一 `ui_icon_nav_item`）；按钮内/行内操作/输入框 affix/下拉 chevron/弹窗关闭用 `metrics.icon.size.inline`（16，下限 16，可点击命中区 ≥32、affix 区 36 高）；禁止 `<16` 图标、禁止 16 档用于导航或 24 档用于输入框内嵌、禁止 Unicode/Emoji 当图标；统一使用 `ui_icon_nav`/`ui_icon_nav_item`/`ui_icon_inline`/`ui_icon`/`ui_custom_svg`（Shell 徽标盒 `badge.height`、字形 `icon.size.inline`、自定义 SVG `ui_custom_svg` 24）。
- **方案 A + 全复用控件**：设置内容列水平居中（最大宽走 `metrics.content.max_width`），同语义分块进带 `bg.card` 底色、`border.subtle` 边框、圆角与行间分割线的 `section_card`；导航选中用柔和 `bg.active` + `text.primary`；所有表单/控件/弹窗复用 `apps/gui/src/gpu_app/widgets/` 共享组件（`PageShell`、`section_card`、`FormRow`、`TabStrip`、`SelectDropdown`/`anchored_select`、`Toggle`、`Input`、`button`/`icon_button`、统一 `Dialog` 等），禁止页面私拼原生控件/弹窗或新增页面专属控件接口，禁止复制粘贴同类控件实现；所有颜色/尺寸/字号/圆角走 `tokens:`/`icons:`/`metrics:` 令牌，禁止裸色值/裸尺寸/斜体（高亮规则数据中的 italic 样式开关不属于 UI 文案）。详细规范见 [docs/07-theme-design.md](docs/07-theme-design.md)、[docs/12-ui-design.md](docs/12-ui-design.md) 与 UI Skill。
- **UI 模块结构与文件规模**：`apps/gui/src/gpu_app/` 按职责目录化（`widgets/`、`controller/`、`chrome/`、`connections/`、`settings/`、`settings_view/`、`config_panels/`、`quick_connect/`、`connections_ui_tests/` 等），`settings_config/`、`config_file_edit/`、`source_tests/` 同样目录化；单文件 ≤1200 行（由源码守护测试约束），不得恢复 `settings_widgets.rs`、`connections_ui.rs` 等旧单文件；`main.rs` 仅保留入口与测试模块声明。详见 [docs/12-ui-design.md](docs/12-ui-design.md) §9。
- **统一表单/控件**：Tabby 表单行「左侧标题 + 简短说明（下方）、右侧固定宽度控件」；所有页面共用 FormRow/TabStrip/SelectDropdown/Toggle 等组件并严格对齐；下拉必须是贴控件下方的 anchored dropdown，禁止菜单式伪下拉；**有限枚举项优先用下拉/分段/开关，不让用户手输**（路径/自由文本/列表才用输入框）。
- **控件必须有效**：每个可见控件必须落到真实 Core 配置字段或真实行为并逐项实测（操作→UI 变化→Core 落盘/热更新→重载保持）；无效果/不支持的控件与占位页直接删除。
- **设置界面（Tabby 风格）**：顶栏「设置」胶囊打开内置设置页，设置为**主内容区视图状态**（`MainView::Terminal | Settings`），**不占用标签位**（标签栏不出现「设置」标签，不参与标签溢出/切换/持久化/恢复）；`Esc`/`Ctrl+W`/点击终端标签返回原终端画面（会话不重连，布局/滚动/输入焦点保持；`Ctrl+W` 在设置页只返回、不关闭终端标签）。使用左侧圆角面板导航（宽 `metrics.nav.width=200`，与标签宽度解耦）+ 右侧居中内容列，导航 12 项（顺序固定）：常规、外观、配置和连接、终端、配置同步、快捷键、插件、配置文件、会话日志、高亮、快速命令、MCP（保留配置同步页与配置文件 YAML 编辑页；删除保险库/Shell/SSH/关于与帮助独立导航；侧边栏不显示「返回工作区」、底部无用户/头像/账户卡片、无内部滚动条）；「关于与帮助」并入「常规」页作为第二个 Tab（`基础` / `关于与帮助`）；配置全部经 Core 读写 `global.yaml` 并保留用户已有 YAML 注释（内置/生成的最小 Profile 与 `global.yaml` 模板不带注释）。顶栏不再提供 `?` 帮助浮层；版本/GitHub/报告问题/配置文件夹入口集中在「常规 → 关于与帮助」Tab；外部编辑器配置项已彻底移除。顶栏右侧为「选择配置」「设置」胶囊按钮与 Windows 窗口控制按钮，左侧为标签 + 溢出 + `+`。
- **MCP/连接弹窗分页**：MCP 页使用顶部 Tab（3 个：基本 / 访问控制 / 会话绑定）；「基本」含 MCP 服务（启用开关 + HTTP 服务状态/启停/当前连接）、监听与认证（防抖校验即时生效，无保存按钮）、客户端接入（HTTP/stdio 分段预览与复制配置）；配置和连接弹窗按 Tabby `editProfileModal` 分 Tab，只展示 Rabby 支持的字段。
- **配置同步页（文件夹 / WebDAV）**：设置 → 配置同步页全部为真实控件（无占位信息卡）：启用开关（`sync.enabled`）、同步方式下拉（同步文件夹 / WebDAV → `sync.mode`）、自动同步开关（`sync.auto_sync`）、文件夹路径选择控件（`sync.folder`）、WebDAV URL/用户名/远端路径输入框（防抖校验精确 patch）、掩码只写密码输入 +「保存密码」（只能经 `sync.setPassword` 写入系统钥匙串，不进入 `global.yaml`/界面/日志/提示）、「立即同步」（`sync.run`）、状态/上次时间/统计/错误与冲突文件展示（冲突提示手动使两侧一致后重新同步，附打开配置文件夹入口）；全部即时生效、无保存配置按钮。详见 [docs/14-config-sync.md](docs/14-config-sync.md)。
- **连接交互**：候选 Profile 通过顶部居中的「选择配置或输入地址」选择器打开（Tabby 浮层风格：无全屏暗色遮罩、选中行高亮 + `BACKSPACE` / `ENTER →` 徽标；允许该徽标与设置→快捷键页展示键位）；连接选择器**不提供右键菜单**；支持 `ssh user@host[:port]` 等快速连接；SSH 缺密码时弹出顶部浮层密码框（可记住密码，写系统 keychain）；选择无波特率串口时弹出顶部浮层波特率选择（110–1500000，默认选中 115200）。「设为默认终端」入口在设置→配置和连接维护。
- **状态栏与底部 dock**：右侧操作段从左到右为「插件更多（如有）→ SFTP 文件（仅 SSH 会话，`status-sftp`）→ 命令栏显隐 → 日志录制 → 重新连接（最右）」；底栏显隐按钮不再放顶栏。底部命令 dock 默认隐藏、显隐状态跟随当前会话（每会话独立记住），可拖拽高度并持久化 `global.yaml workspace.bottom_bar_height`。SSH 会话右侧提供 dock 式 SFTP 文件侧边栏（`sftp-sidebar`，docs/15），Core 以独立 SFTP SSH 连接与 `sftp.*` RPC/事件承载，GUI 不持有连接或秘密，拖入上传与 staging 拖出下载/按钮下载均经 Core；CLI（`rabby sftp` / `rabby scp`）与 MCP（`sftp_*` / `scp_*` 工具）均支持文件传输；SCP v1 仅 CLI/MCP、无 GUI；插件对 `sftp.*` / `scp.*` 一律拒绝。
- **原生日志与命令栏**：日志录制是 Core 原生功能（`rabby_logging::SessionLogSink` + `session.logging` RPC + CLI `logs` 原生命令），底部快速命令/输入栏是 GUI 原生功能（快捷命令数据存于 Core 管理的 `kind: quick-commands` Profile，内置 `id: quick-commands`，经 Core `profile.*` RPC 读写 `profiles/` YAML）；二者不再作为插件，不受 `plugins.entries` 控制；按 §1 禁止兼容总则，不保留旧内置插件 ID/旧插件数据的迁移兼容。插件体系仅保留 `kind: external`（独立进程）与 `kind: wasm`（Core 内嵌 Wasmtime 沙箱，无 UI 贡献）。
- **保留能力**：顶部标签栏、Profile/配置选择器（快捷键 `Ctrl+Shift+P`）、连接自动检测（本机 Shell / `~/.ssh/config` / WSL / 串口）、统一打开文件夹路径控件（只读路径 + tooltip + 图标按钮）、终端交互/主题/搜索/选区复制粘贴/IME/高DPI/性能、紧凑自动消失 toast、MCP 安全配置表单、SSH 会话的 SFTP 文件侧边栏（docs/15）。**不再支持外部编辑器配置与右键编辑 Profile/外部编辑配置文件入口**；**分屏暂缓**。

## 4. 文档与进度

- 进度/待办唯一入口：[docs/PROGRESS.md](docs/PROGRESS.md)。完成一项请把 `- [ ]` 改为 `- [x]`。
- 历史变更唯一入口：[CHANGELOG.md](CHANGELOG.md)。每轮开发/合并结束后由主智能体补充；不要在功能分支里改 `docs/PROGRESS.md` 或 `CHANGELOG.md`。CHANGELOG 顶层按日期倒序使用 `### YYYY-MM-DD（中文摘要）`，自 2026-12-29 起顶层条目使用 `- **中文主题**：内容` 或 `- **中文主题**（补充）：内容`，摘要与正文统一中文；完整规范见 [CONTRIBUTING.md](CONTRIBUTING.md)。
- 变更需求先改文档再写代码；文档有矛盾时以用户最新拍板为准并同步修正所有文档。
- 文档规范与自动索引见 [docs/00-index.md](docs/00-index.md)：现行文档与 ADR 均用 `NN-kebab-case.md`（2 位编号；ADR 编号只增不改/不重排）；每篇文档顶部必须有 YAML front matter，H1 必须等于 `title`、H1 后直接进入 `## 1.`、H2 连续编号，ADR 正文固定 `## 1. 背景` / `## 2. 决策` / `## 3. 后果` / `## 4. 验证`；索引表位于标记区块内只能由脚本生成。更新文档元信息后运行 `cargo run -p rabby-docs -- --write`，提交前运行 `cargo run -p rabby-docs -- --check`。可运行 `bash scripts/dev/install-git-hooks.sh` 启用仓库 Git 钩子（docs 改动自动 `--write`/`--check`，每次提交运行 `cargo run -p rabby-i18n -- --check` 校验 locale YAML；见 `docs/11-i18n.md` §6）。
- 关键规范：以 `docs/00-index.md` 的自动索引为准；API/架构/配置/插件相关实现前先查对应现行文档与 `docs/adr/00-index.md`。
- **项目 Skill**：源目录 `.agents/skills/`（已纳入 git 版本管理；`.qoder/skills`、`.workbuddy/skills` 为软链，修改 Skill 只改 `.agents` 源）；当前包含 `ui-design`（GUI 设计系统、控件核验与 UI 改动强制 Review）与 `self-improvement`（每次任务后的复盘、优化账本登记与流程/Skill 提炼）。开始对应任务前必须先读相应 Skill。
- **优化账本与自我复盘**：见 [docs/13-optimization-ledger.md](docs/13-optimization-ledger.md)。每次任务（开发、重构、修复、审查、合并、编排、排障）结束后按 `.agents/skills/self-improvement/SKILL.md` 复盘：检查文档冲突/Skill 缺口/架构与共享组件优化/提示词与流程问题，新增或更新账本条目，并把重复 ≥2 次的可复用流程沉淀为项目 Skill。账本中的 `needs-decision` 项在报告中提交用户拍板。
- 开发产物：共享 target `D:/Workplace/Codes/.cargo-target/{debug,release}/rabby.exe`、`rabby-daemon.exe`、`rabby-gui.exe`（Core 包 `rabby-core` 通过 `[[bin]]` 输出 `rabby-daemon`；各 worktree `.cargo/config.toml` 指向共享 target）；安装布局与打包见 `scripts/packaging/package-windows.sh`（生成 NSIS 安装包 `dist/Rabby-<ver>-windows-x64-setup.exe` 与便携 ZIP，安装器把 `<install>\bin` 注册到用户 PATH；默认数据目录 Windows 为 `%APPDATA%\rabby`，`.portable`/`RABBY_PORTABLE=1` 才用 `<install-root>/data`）与 `docs/09-naming-and-packaging.md`。**并行 Agent 验证**须使用 `bash scripts/dev/cargo-parallel.sh <cargo 参数...>`（共享构建锁 + 跨 worktree 源时间戳刷新），避免共享 target 误判 fresh 运行到其他 worktree 的产物；禁止长期占用 `rabby-daemon.exe`/`rabby-gui.exe`，结束前清理残留进程。

## 5. 开发流程（并行 Agent）

- 在独立 git worktree/分支工作；开始前先核对自己的文件所有权，**不要修改其他并行任务正在改的目录**。
- **常驻并行工作区（复用，禁止每次新建/删除）**：`../terminal-wt-1`、`../terminal-wt-2`、`../terminal-wt-3`、`../terminal-wt-4` 为固定槽位。新任务只需在槽位内切换分支（如 `git -C ../terminal-wt-1 switch -c <branch> master`）；各 worktree 的 `.cargo/config.toml` 指向共享 target `D:/Workplace/Codes/.cargo-target`，不要反复 `git worktree add/remove`。
- **主分支保护与 PR 流程**：`master` 开启分支保护，只允许 Pull Request（Merge Request）合并；禁止直接 push、force push 与删除分支（管理员同样受限）。主智能体推送功能分支并创建 PR，PR 标题、源分支名、提交信息、描述模板（`.github/pull_request_template.md`）与 CHANGELOG 格式由 `pr-conventions` workflow 校验；合并采用 Rebase/Squash 保持线性历史，禁止 merge commit。
- **分支命名固定格式（强制）**：`<type>/<kebab-case>`；`type` 仅允许 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf`，描述为小写英文/数字/连字符。
- 禁止：直接改主 worktree、并行功能分支执行 `git push`（统一由主智能体推送）、直接向 `master` push、删除/合并别人的 worktree 或分支、破坏性 git 操作（reset --hard 等）、在日志/输出中泄露秘密。
- 禁止在功能分支修改 `docs/PROGRESS.md` 或 `CHANGELOG.md`，统一由主智能体合并后更新。
- 提交前必须自测并贴出真实结果；不要伪造测试或 UI 验证。提交信息简洁说明 why（可用 `feat(scope): ...` / `fix(scope): ...`）。
- **提交信息固定格式（强制）**：`<type>(<scope>): <中文摘要>`；`type` 使用 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf` / `merge`，`scope` 为小写英文模块名（可省略），摘要与正文统一使用中文；禁止整条英文与中英文混用（代码标识符与标准缩写如 GUI/MCP/IPC/SSH 可保留）。同一仓库/作者不得混用提交语言。
- 合并由主智能体负责；**短命分支合并到主分支采用线性合并（PR Rebase/Squash，保持无 merge commit 的线性历史）**；遇到 `Cargo.lock`/共享文件冲突手工保留双方有效改动并重新生成锁文件。
- 本地规范自检：`node scripts/dev/check-conventions.mjs --local`；PR 描述必须填写 `.github/pull_request_template.md` 的全部章节与检查项。
- 完成后报告：改动文件、验证命令与结果、已知限制/未完成项、提交哈希（与 PR 模板章节一致）。

## 6. 构建与测试命令（Windows 11 + Git Bash）

```bash
# 非 GUI 全量
cargo check --workspace --exclude rabby-gui
cargo test  --workspace --exclude rabby-gui

# GUI
cargo test -p rabby-gui --lib          # 默认 feature：覆盖 gpu_app 模块单测/结构测试/令牌测试
cargo test -p rabby-gui --no-default-features  # 仅非 GPU 逻辑/源码测试（会覆盖 exe 为非 GPU 桩）
cargo check -p rabby-gui
cargo build -p rabby-gui

# 并行槽位推荐（共享构建锁 + 刷新当前 worktree 源时间戳，避免共享 target 产物串用）
bash scripts/dev/cargo-parallel.sh test -p rabby-gui --no-default-features

# 开发钩子与 locale 校验
bash scripts/dev/install-git-hooks.sh   # 启用 scripts/git-hooks/pre-commit
cargo run -p rabby-i18n -- --check      # 校验 locale YAML 规范/缺失翻译/未使用 key

# 端到端（先构建二进制）
cargo build -p rabby-core -p rabby-cli
bash scripts/e2e/run-core-e2e.sh
bash scripts/e2e/run-mcp-server-e2e.sh
# GUI 实机端到端（Windows：真实窗口/键盘鼠标/IPC/PTY；按模块运行，不再每次全流程）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module settings
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
# 模块：smoke/terminal/command-bar/status-bar/plugins/workspace/settings/connections/quick-connect/reconnect/all（按脚本实际列表为准）
# 或一次跑完非 GUI 全部 e2e
bash scripts/e2e/run-all-e2e.sh

# 运行时/真实验证脚本
bash scripts/runtime/run-wsl-e2e.sh
bash scripts/runtime/run-ssh-reconnect.sh
bash scripts/runtime/run-ssh-stress.sh
bash scripts/runtime/run-windows-lifecycle.sh
bash scripts/perf/run-perf.sh
```

环境说明：

- WSL `Ubuntu-24.04` 可用 `wsl.exe -d Ubuntu-24.04 -u root -- bash -lc '...'` 免密操作；已安装 `openssh-server`（测试 sshd 端口 2222 等）与 `inetutils-telnetd`（2323），测试用户 `pttest`。WSL 无 Rust 工具链；**不要求开发/发布 Linux 版终端**，WSL 用于测试 SSH/Telnet/WSL 连接。
- 真实串口：COM3 CH340 接 ESP8266EX（ESP-12E，9600 8N1），可发送 `help` 验证。
- 终端是 Windows 桌面环境，GUI 无头自动化验证不可靠；至少做 `cargo check/build/test`，必要时短时启动冒烟并结束进程。
- 共享 target 并发注意：`--no-default-features` 测试会把共享 target 的 `rabby-gui.exe` 覆盖为非 GPU 桩，跑真机 GUI e2e 前必须重新 `cargo build -p rabby-gui`（默认 feature）；并行 Agent 运行 cargo 前用 `scripts/dev/cargo-parallel.sh` 或设置独立 `CARGO_TARGET_DIR`，提交前确认测试产物来自当前 worktree；真机 GUI e2e 必须持独占锁串行运行，结束后清理残留 `rabby-daemon.exe`/`rabby-gui.exe` 进程。

## 7. 代码规范

- Rust 2021；workspace 元信息与依赖版本统一在根 `Cargo.toml` 的 `[workspace.package]` / `[workspace.dependencies]`，子 crate 使用 `*.workspace = true` 继承，禁止写死元信息。品牌名/环境变量前缀/二进制名/数据目录名/服务名不散写，统一引用 `crates/brand`（源：`crates/brand/src/lib.rs`，校验/改名逻辑在 `rabby_brand::tool`，被 CLI/Core/GUI 三个目标共用）；一致性用 `cargo test -p rabby-brand`，改调用 `rabby_brand::tool::rename`。
- 分层依赖：`protocol` 不依赖 tokio/gpui/适配器；`profile` 不依赖 GUI；`config-sync` 仅依赖 `profile`/`protocol`（由 `core` 调用，GUI/CLI/MCP/SDK 不依赖）；`session` 依赖 `profile`/`protocol`/`TerminalIo`，不依赖具体适配器；`cli`/`mcp-server` 经 `core-client` 调 Core，可依赖 `protocol`/`ipc`；`gui` 不依赖 `adapter-*`；`core` 是组合根。
- 错误：库用 `thiserror`，应用用 `anyhow`；面向 CLI/MCP 的错误统一 `{code, message}`，错误码稳定可测。
- 秘密用 `secrecy`/`SecretString`，`Debug`/日志必须脱敏；不记录完整环境变量/敏感参数。
- 新增外部依赖前确认必要性；能用成熟库不重造（`alacritty_terminal`+`vte`、`russh`、`portable-pty`、`tokio-serial`、`rmcp`、`gpui-pre 0.3.12` 等已钉版本，勿随意升级）。
- 测试优先纯逻辑单测 + 真实 Core/CLI e2e；修改行为必须补/改测试。

## 8. 当前已知约束 / 待办

见 `docs/PROGRESS.md`（唯一进度与待办真相源）。核心约束：YAML-only 配置、Core 唯一事实来源、external/WASM 插件权限与密钥硬禁止、原生日志/命令栏、Tabby 风格设置/连接 UI、分模块 GUI e2e。
