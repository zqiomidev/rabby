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

## 3. GUI 核心原则（摘要与规范入口）

任何 GUI / 控件 / 设置页 / 弹窗 / 图标 / 令牌改动，动手前必须先读并遵循完整规范 [docs/12-ui-design.md](docs/12-ui-design.md)（主题令牌见 [docs/07-theme-design.md](docs/07-theme-design.md)）与项目 Skill [.agents/skills/ui-design/SKILL.md](.agents/skills/ui-design/SKILL.md)（执行流程、检查清单与强制 Review 见 Skill 及其 `references/`；`.qoder/skills`、`.workbuddy/skills` 为软链，修改只改 `.agents` 源）。违反即验收不通过。除非用户明确要求先看示意图/截图，不先生成 mockup 等待确认，直接实现并验证。

- **设计语言硬红线**：方案 A 居中分组卡片 + 侧栏内嵌圆角面板；图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16，禁止 `<16`、档位误用、Unicode/Emoji 图标、为表单行/分区标题新增图标）；所有表单/控件/弹窗复用 `apps/gui/src/gpu_app/widgets/`（及 `crates/ui-kit`）共享组件与统一 `Dialog`，禁止页面私拼原生控件/弹窗或新增页面专属接口、禁止复制同类控件实现；所有颜色/尺寸/字号/圆角走 `tokens:`/`icons:`/`metrics:` 令牌，禁止裸色值/裸尺寸/斜体（高亮规则数据中的 italic 样式开关不属于 UI 文案）；设置项即时生效，不渲染常驻「应用/保存」按钮与「已保存」静态提示；每个可见控件必须落到真实 Core 字段或真实行为并逐项实测，无效果/不支持控件与占位页直接删除。
- **交互与信息密度**：默认 UI 文本 ≥13px（12px 仅紧凑 badge/key_badge 例外），禁止说明文字墙与重复信息/入口，非必要信息收进 tooltip/展开/配置文件；Tabby 表单行、anchored dropdown（禁止菜单式伪下拉）、有限枚举优先下拉/分段/开关、长页面按语义分 Tab；弹窗统一共享 `Dialog`、固定头尾且内容可滚动；图标 + 正常字号文字交互，纯图标控件带 tooltip/可访问名称；Tabby 控件形态与页面映射见 docs/12 §1 与 Skill `references/tabby-reference.md`。
- **页面与能力规范**（细节见 docs/12 §4 与对应文档，本文件不再重复）：设置为主内容区视图（`MainView::Terminal | Settings`，不占标签位，`Esc`/`Ctrl+W`/点击终端标签返回并保持会话/布局/滚动/焦点）；左侧 13 项固定导航（关于与帮助并入常规 Tab）、各页控件与分页（含 MCP 3 Tab、配置同步页、配置文件页、触发器页）、连接选择器/快速连接/密码与波特率浮层、状态栏右侧操作段固定顺序、底部命令 dock、SSH SFTP 文件侧边栏（docs/15）、原生会话日志/快速命令/触发器/插件边界（docs/08、docs/10、docs/14）。
- **UI 模块结构与文件规模**：`apps/gui/src/gpu_app/` 按职责目录化，单文件 ≤1200 行（源码守护测试约束），不得恢复 `settings_widgets.rs`、`connections_ui.rs` 等旧单文件，`main.rs` 仅保留入口与测试模块声明。详见 docs/12 §9。
- **保留能力与明确不做**：保留顶部标签栏、配置选择器（`Ctrl+Shift+P`）、连接自动检测（本机 Shell / `~/.ssh/config` / WSL / 串口）、统一打开文件夹路径控件、终端交互/主题/搜索/选区复制粘贴/IME/高 DPI/性能、紧凑短时 toast、MCP 安全配置表单、SSH SFTP 侧边栏；不再支持外部编辑器配置与右键编辑 Profile/外部编辑配置文件入口；分屏暂缓。详见 docs/12 §10。

## 4. 文档与进度

- 进度/待办唯一入口：[docs/PROGRESS.md](docs/PROGRESS.md)。完成一项请把 `- [ ]` 改为 `- [x]`。
- 历史变更唯一入口：[CHANGELOG.md](CHANGELOG.md)。每轮开发/合并结束后由主智能体补充；不要在功能分支里改 `docs/PROGRESS.md` 或 `CHANGELOG.md`。CHANGELOG 顶层按日期倒序使用 `### YYYY-MM-DD（中文摘要）`，自 2026-12-29 起顶层条目使用 `- **中文主题**：内容` 或 `- **中文主题**（补充）：内容`，摘要与正文统一中文；完整规范见 [CONTRIBUTING.md](CONTRIBUTING.md)。
- 变更需求先改文档再写代码；文档有矛盾时以用户最新拍板为准并同步修正所有文档。
- 文档规范与自动索引见 [docs/00-index.md](docs/00-index.md)：现行文档与 ADR 均用 `NN-kebab-case.md`（2 位编号；ADR 编号只增不改/不重排）；每篇文档顶部必须有 YAML front matter，H1 必须等于 `title`、H1 后直接进入 `## 1.`、H2 连续编号，ADR 正文固定 `## 1. 背景` / `## 2. 决策` / `## 3. 后果` / `## 4. 验证`；索引表位于标记区块内只能由脚本生成。更新文档元信息后运行 `cargo run -p rabby-docs -- --write`，提交前运行 `cargo run -p rabby-docs -- --check`。可运行 `bash scripts/dev/install-git-hooks.sh` 启用仓库 Git 钩子（docs 改动自动 `--write`/`--check`；每次提交运行 `rabby-docs --check`、`rabby-i18n --check` 与 `rabby-guard --check` 校验文档/主题表、locale 与源码/目录守护；见 `docs/11-i18n.md` §6 与 `docs/16-repo-guard.md`）。钩子工具由 `scripts/dev/repo-tool.sh` 从 `.deps/bin` 预编译缓存执行（源变更自动重建），避免每次提交触发 cargo 构建（`.deps/bin` 按 worktree 缓存，工具构建使用本地 `target/`）；预热：`sh scripts/dev/repo-tool.sh --build-only rabby-docs rabby-i18n rabby-guard`。
- 关键规范：以 `docs/00-index.md` 的自动索引为准；API/架构/配置/插件相关实现前先查对应现行文档与 `docs/adr/00-index.md`。
- **项目 Skill**：源目录 `.agents/skills/`（已纳入 git 版本管理；`.qoder/skills`、`.workbuddy/skills` 为软链，修改 Skill 只改 `.agents` 源）；当前包含 `ui-design`（GUI 设计系统、控件核验与 UI 改动强制 Review）与 `self-improvement`（每次任务后的复盘、优化账本登记与流程/Skill 提炼）。开始对应任务前必须先读相应 Skill。
- **优化账本与自我复盘**：见 [docs/13-optimization-ledger.md](docs/13-optimization-ledger.md)。每次任务（开发、重构、修复、审查、合并、编排、排障）结束后按 `.agents/skills/self-improvement/SKILL.md` 复盘：检查文档冲突/Skill 缺口/架构与共享组件优化/提示词与流程问题，新增或更新账本条目，并把重复 ≥2 次的可复用流程沉淀为项目 Skill。账本中的 `needs-decision` 项在报告中提交用户拍板。
- 开发产物：各 worktree 独立 `target/{debug,release}/rabby.exe`、`rabby-daemon.exe`、`rabby-gui.exe`（Core 包 `rabby-core` 通过 `[[bin]]` 输出 `rabby-daemon`；不提交 `.cargo/config.toml`，使用 Cargo 默认的 `<worktree>/target`；依赖下载缓存仍共享默认 `CARGO_HOME`）；安装布局与打包见 `scripts/packaging/package-windows.sh`（生成 NSIS 安装包 `dist/Rabby-<ver>-windows-x64-setup.exe` 与便携 ZIP，安装器把 `<install>\bin` 注册到用户 PATH；默认数据目录 Windows 为 `%APPDATA%\rabby`，`.portable`/`RABBY_PORTABLE=1` 才用 `<install-root>/data`）与 `docs/09-naming-and-packaging.md`。**并行 Agent 验证**建议使用 `bash scripts/dev/cargo-parallel.sh <cargo 参数...>`（默认固定到当前 worktree 的 `target/`，无共享锁/跨 worktree 刷新）；禁止长期占用 `rabby-daemon.exe`/`rabby-gui.exe`，结束前清理残留进程。

## 5. 开发流程（并行 Agent）

- 在独立 git worktree/分支工作；开始前先核对自己的文件所有权，**不要修改其他并行任务正在改的目录**。
- **常驻并行工作区（复用，禁止每次新建/删除）**：`../terminal-wt-1`、`../terminal-wt-2`、`../terminal-wt-3`、`../terminal-wt-4` 为固定槽位。新任务只需在槽位内切换分支（如 `git -C ../terminal-wt-1 switch -c <branch> master`）；各 worktree 使用各自本地 `target/`（Cargo 默认，不提交 `.cargo/config.toml`，不要写回任何共享 target 目录），依赖下载缓存共用默认 `CARGO_HOME`（当前通过联接共享 `D:\.cache\cargo`），不要反复 `git worktree add/remove`。
- **主分支与直接合并（当前约定）**：仓库 PR 功能已关闭、`master` 仅仓库 owner 可推送（仅 owner 为协作者；禁止 force push/删除分支，允许普通 fast-forward 推送/直接更新）。功能分支完成后由主智能体直接合并/更新 `master`（保留完整提交历史；允许 merge commit），**不走 PR、不等待 PR 检查**；**分支完成后不要删除分支**，保留分支以便追溯；不要执行 force push 或删除 `master`。
- **分支命名固定格式（强制）**：`<type>/<kebab-case>`；`type` 仅允许 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf`，描述为小写英文/数字/连字符。
- 禁止：直接改主 worktree、并行功能分支执行 `git push`（统一由主智能体合并）、删除/合并别人的 worktree 或分支、破坏性 git 操作（reset --hard 等）、在日志/输出中泄露秘密。
- 禁止在功能分支修改 `docs/PROGRESS.md` 或 `CHANGELOG.md`，统一由主智能体合并后更新。
- **小步提交与进度监控（强制）**：禁止长时间憋一个超大改动不提交。每完成一个可编译/可独立审阅的小阶段（通常 ≤20–30 分钟）必须立即按中文规范提交一次并简短汇报进度（做到哪、下一步、是否有阻塞）；单个分支禁止出现 50+ 文件、90 分钟仍全部未提交的情况；范围膨胀时先提交已完成的阶段成果并收尾，不要无限扩展。
- **冲突/变基与合并纪律（强制）**：变基或合并遇到冲突时只做冲突解决并提交（必要时 `git diff --check` 确认无冲突标记），**禁止在 rebase/合并后运行全量测试、多包 `cargo check`/`cargo test` 串联或 e2e**；编译/测试验证统一留到所有分支合并后的唯一一次集成验证阶段。无法确定冲突归属时先记录并汇报，不要盲目重写他人模块。
- **测试策略（强制，用户要求）**：功能分支开发期间**只做与改动直接相关的必要定向验证**，能省则省：单个 crate 的定向单测/过滤测试或最多一次 `cargo check -p <受影响包>`；**禁止**反复运行 `cargo test --workspace`、全量 GUI 测试、全部 crate 测试、多个包/多个 bin 串联 `cargo test --lib/--bin`、或 e2e/真机 GUI e2e。不要在每次小改后立即重跑检查，攒到一个阶段完成后最多跑一次必要验证；改动提交后即可收尾。**所有分支合并后的统一集成阶段**再由主智能体统一运行一次全量构建/测试与必要集成/e2e 验证（串行执行，禁止并行分支抢占 e2e 锁）。`rabby-docs`/`rabby-i18n`/`rabby-guard` 轻量钩子按 pre-commit 自动执行，不属于“大量测试”。报告必须如实写明已跑与未跑项，不得伪造测试或 UI 验证。
- **环境红线**：若发现 cargo/rustup 不可用或工具链异常，先检查 `C:\Users\admin\.cargo` / `.rustup` 联接与 `D:\.cache` 缓存并汇报；**严禁运行 `rustup-init`/`curl https://sh.rustup.rs` 重装/覆盖 Rust toolchain，严禁修改 `CARGO_HOME`/`RUSTUP_HOME` 或重建独立下载缓存**。
- **提交信息固定格式（强制）**：`<type>(<scope>): <中文摘要>`；`type` 使用 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf` / `merge`，`scope` 为小写英文模块名（可省略），摘要与正文统一使用中文；禁止整条英文与中英文混用（代码标识符与标准缩写如 GUI/MCP/IPC/SSH 可保留）。同一仓库/作者不得混用提交语言。
- 合并由主智能体负责；**分支直接合入主分支，保留完整提交历史（允许 merge commit，不做线性历史强制/squash）**；遇到 `Cargo.lock`/共享文件冲突由主智能体或指定 Agent 手工保留双方有效改动并重新生成锁文件；不要删除已完成分支。
- 本地规范自检：`node scripts/dev/check-conventions.mjs --local`；不需要填写 PR 模板（仓库已关闭 PR 流程）。
- 完成后报告：改动文件、真实跑过的验证命令与结果、未跑项、已知限制/未完成项、提交哈希；无需等待 PR 检查。

## 6. 构建与测试命令（Windows 11 + Git Bash）

> **不要每次修改都跑下面全部命令**：开发/功能分支阶段只运行与改动相关的**定向单元测试**和最小编译检查（见 §5 测试策略）；全量测试、集成验证与 e2e 留到所有分支合并后的统一集成阶段由主智能体串行执行。

```bash
# 非 GUI 全量
cargo check --workspace --exclude rabby-gui
cargo test  --workspace --exclude rabby-gui

# GUI
cargo test -p rabby-gui --lib          # 默认 feature：覆盖 gpu_app 模块单测/结构测试/令牌测试
cargo test -p rabby-gui --no-default-features  # 仅非 GPU 逻辑/源码测试（会覆盖 exe 为非 GPU 桩）
cargo check -p rabby-gui
cargo build -p rabby-gui

# 并行槽位推荐（cargo-parallel.sh 固定当前 worktree 的本地 target/，无共享锁）
bash scripts/dev/cargo-parallel.sh test -p rabby-gui --no-default-features

# 开发钩子与仓库校验
bash scripts/dev/install-git-hooks.sh   # 启用 scripts/git-hooks/pre-commit
cargo run -p rabby-docs -- --check      # 文档元信息/索引/链接 + docs/07 主题表与内置主题
cargo run -p rabby-i18n -- --check      # locale YAML/缺失翻译/未使用 key/SUPPORTED_LOCALES/硬编码文案
cargo run -p rabby-guard -- --check     # 全仓行数 ratchet/GUI 样式红线/主题令牌消费/操作目录对齐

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
- 构建产物隔离注意：每个 worktree 使用独立 `target/`（不再共享 target，依赖下载缓存仍共享 `CARGO_HOME`）；`--no-default-features` 测试仍会覆盖本 worktree 的 `target/debug/rabby-gui.exe` 为非 GPU 桩，跑真机 GUI e2e 前必须重新 `cargo build -p rabby-gui`（默认 feature）；并行槽位可用 `scripts/dev/cargo-parallel.sh` 包装（默认 `$ROOT/target`，尊重显式 `CARGO_TARGET_DIR`），提交前确认测试产物来自当前 worktree；真机 GUI e2e 仍须持独占锁串行运行（全局桌面/Core 资源），结束后清理残留 `rabby-daemon.exe`/`rabby-gui.exe` 进程。

## 7. 代码规范

- Rust 2021；workspace 元信息与依赖版本统一在根 `Cargo.toml` 的 `[workspace.package]` / `[workspace.dependencies]`，子 crate 使用 `*.workspace = true` 继承，禁止写死元信息。品牌名/环境变量前缀/二进制名/数据目录名/服务名不散写，统一引用 `crates/brand`（源：`crates/brand/src/lib.rs`，校验/改名逻辑在 `rabby_brand::tool`，被 CLI/Core/GUI 三个目标共用）；一致性用 `cargo test -p rabby-brand`，改调用 `rabby_brand::tool::rename`。
- 分层依赖：`protocol` 不依赖 tokio/gpui/适配器；`profile` 不依赖 GUI；`config-sync` 仅依赖 `profile`/`protocol`（由 `core` 调用，GUI/CLI/MCP/SDK 不依赖）；`session` 依赖 `profile`/`protocol`/`TerminalIo`，不依赖具体适配器；`cli`/`mcp-server` 经 `core-client` 调 Core，可依赖 `protocol`/`ipc`；`gui` 不依赖 `adapter-*`；`core` 是组合根。
- 错误：库用 `thiserror`，应用用 `anyhow`；面向 CLI/MCP 的错误统一 `{code, message}`，错误码稳定可测。
- 秘密用 `secrecy`/`SecretString`，`Debug`/日志必须脱敏；不记录完整环境变量/敏感参数。
- 新增外部依赖前确认必要性；能用成熟库不重造（`alacritty_terminal`+`vte`、`russh`、`portable-pty`、`tokio-serial`、`rmcp`、`gpui-pre 0.3.12` 等已钉版本，勿随意升级）。
- 测试优先纯逻辑单测；修改行为必须补/改对应单元测试；真实 Core/CLI e2e 与全量测试在最终统一集成阶段按需串行执行（见 §5 测试策略）。

## 8. 当前已知约束 / 待办

见 `docs/PROGRESS.md`（唯一进度与待办真相源）。核心约束：YAML-only 配置、Core 唯一事实来源、external/WASM 插件权限与密钥硬禁止、原生日志/命令栏、Tabby 风格设置/连接 UI、分模块 GUI e2e。
