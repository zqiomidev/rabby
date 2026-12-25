# AGENTS.md — Dotterm 仓库协作规范

本文件面向在此仓库工作的所有 AI Agent 与协作者。动手前先读本文件与 [docs/PROGRESS.md](docs/PROGRESS.md)（唯一进度与待办真相源；历史变更见 [CHANGELOG.md](CHANGELOG.md)）；设计细节以 `docs/00`–`docs/15` 为准。

## 1. 项目定位（必须遵守）

- 产品名 **Dotterm**（`Cargo.toml`、crate、二进制、默认路径、keyring 服务名均已是 dotterm；不做旧名兼容/别名）。
- 以配置文件为唯一控制面：**Profile 只支持 YAML 单格式，不支持 TOML**（`docs/04` §17）。
- **Core daemon 是唯一事实来源**；GUI / CLI / MCP Server 是薄客户端；不直接读写终端模型/PTY/SSH 连接。
- **MCP 身份是 MCP Server**（`docs/08-mcp-server.md`）：本产品对外暴露终端控制 Tools 供外部 Agent 调用；**不做 MCP Client**，不连接第三方 MCP Server，不做 MCP 管理面板。
- 所有客户端输入统一走 Core 的 `session.input` / `command.run`；`source` 由适配器固定（`gui`/`cli`/`mcp`），不可由调用方伪造。
- 秘密（keychain 值、SSH 密码/passphrase、MCP HTTP Token 等）永远不进入日志、错误、MCP 响应；MCP 密钥读取是硬禁止，不可被权限配置覆盖。

## 2. 进程与通信边界

- **Core 启动策略**：普通 CLI 命令与 GUI 启动时若 Core 未运行，自动后台拉起 Core（detached + 单实例锁 + 等待 socket 就绪）；已运行则直连。**MCP Server 与 `cli mcp` 一律不得启动 Core**，Core 不可用返回 `core_unavailable`。
- **GUI 不维护 Core 状态**：不在界面上显示/管理 Core 在线/离线/版本状态，不提供重连 Core 的状态机；启动时连接或自动拉起 Core，**若拉起失败直接弹出异常对话框（包含错误信息）然后退出**。
- CLI 与 MCP Server 必须共用 `crates/core-client` 共享操作层，参数、行为、结果与错误码保持一致。
- **不做二进制 IPC 协议**：所有控制面/非终端交互走现有长度前缀 JSON IPC。终端高吞吐输出先做 P0 优化（可见会话订阅过滤、脏行、按帧合并、有界最新态队列 + snapshot 重同步、GUI 后台解码）；共享内存数据面是 benchmark 门槛后的可选加速（`docs/02` §5.6），默认不启用。

## 3. GUI 硬性原则（用户明确要求）

详见 `docs/03-ui-design.md` §1.1，违反即验收不通过：

- **简洁第一：能少一个控件就少一个**；默认只保留主流程必需控件，次要操作放右键/下拉/更多菜单、hover 或快捷键。
- **去掉大量小字**：默认 UI 文本 ≥13px；12px 仅限确有必要；不得用 10–11px 装饰小字堆叠信息。
- **图标 + 正常字号文字**交互；图标带 tooltip/可访问名称。
- **禁止在界面文字中显示快捷键串**（按钮、占位符、状态栏、空状态、侧栏、速查条都不行）；只放 tooltip/菜单/帮助。例外：底部命令输入框允许静态提示“输入命令，回车发送，Shift+Enter 换行”。
- **禁止重复信息/重复入口**：同一 Profile/状态/按钮只出现一次；删除装饰性微标签、计数、英文标语、类型双层徽标、`valid` 小字、底部快捷键速查、重复主题名/Core 状态等。
- **非必要信息不显示**：完整路径/ID/技术字段默认隐藏或放 tooltip/展开面板；空状态只留图标 + 短标题 + 最多 1–2 个主操作。
- 底部命令 dock 支持拖拽调整高度并持久化到 `global.yaml` `workspace.bottom_bar_height`；**默认隐藏，显隐状态跟随当前会话**（每个会话独立记住，`workspace.bottom_bar_hidden` 不再作为显隐来源）。
- GUI 必须保留：顶部标签栏与 **Profile 选择器（唯一连接/管理入口，含打开 Profile 文件夹、外部编辑器打开、右键设为默认/编辑文件）**、连接自动检测（本机 Shell / `~/.ssh/config` / WSL / 串口）、外部编辑器配置（`global.yaml` `app.editor` > `DOTTERM_EDITOR` > `EDITOR` > 系统默认）、终端交互/主题/搜索/选区复制粘贴/IME/高DPI/性能、紧凑自动消失 toast。**侧边栏与内置 YAML 编辑器已按用户决定移除**；Profile 通过外部编辑器/CLI 模板/`profile validate` 维护，不再内置编辑器。**分屏暂缓**。
- 界面只展示 YAML（不再有 TOML 徽标/模板/高亮分支）。

## 4. 文档与进度

- 进度/待办唯一入口：[docs/PROGRESS.md](docs/PROGRESS.md)。完成一项请把 `- [ ]` 改为 `- [x]`。
- 历史变更唯一入口：[CHANGELOG.md](CHANGELOG.md)。每轮开发/合并结束后由主智能体补充；不要在功能分支里改 `docs/PROGRESS.md` 或 `CHANGELOG.md`。
- 变更需求先改文档再写代码；文档有矛盾时以用户最新拍板为准并同步修正所有文档。
- 关键规范：`docs/02-architecture.md`（架构/通信）、`docs/03-ui-design.md`（UI 硬性规则）、`docs/04-profile-spec.md`（YAML Profile）、`docs/08-mcp-server.md`（MCP Server）、`docs/13-logging.md`（日志，低优先级）、`docs/14-naming-and-packaging.md`（Dotterm 命名/安装布局）、`docs/15-plugin-sdk.md`（SDK/插件/Hook）、`docs/17-mcp-plugin-sdk-research.md`、`docs/18-editor-options-research.md`、`docs/19-release-size-optimization.md`。
- 开发产物：共享 target `D:/Workplace/Codes/.cargo-target/{debug,release}/dotterm.exe`、`dotterm-core.exe`、`dotterm-gui.exe`、`dotterm-mcp-server.exe`（各 worktree `.cargo/config.toml` 指向共享 target）；安装布局与打包见 `scripts/packaging/package-windows.sh` 与 `docs/14-naming-and-packaging.md`。

## 5. 开发流程（并行 Agent）

- 在独立 git worktree/分支工作；开始前先核对自己的文件所有权，**不要修改其他并行任务正在改的目录**。
- **常驻并行工作区（复用，禁止每次新建/删除）**：`../terminal-wt-1`、`../terminal-wt-2`、`../terminal-wt-3`、`../terminal-wt-4` 为固定槽位。新任务只需在槽位内切换分支（如 `git -C ../terminal-wt-1 switch -c <branch> master`）；各 worktree 的 `.cargo/config.toml` 指向共享 target `D:/Workplace/Codes/.cargo-target`，不要反复 `git worktree add/remove`。
- 禁止：直接改主 worktree、并行功能分支执行 `git push`（统一由主智能体推送）、删除/合并别人的 worktree 或分支、破坏性 git 操作（reset --hard 等）、在日志/输出中泄露秘密。
- 禁止在功能分支修改 `docs/PROGRESS.md` 或 `CHANGELOG.md`，统一由主智能体合并后更新。
- 提交前必须自测并贴出真实结果；不要伪造测试或 UI 验证。提交信息简洁说明 why（可用 `feat(scope): ...` / `fix(scope): ...`）。
- **提交信息固定格式（强制）**：`<type>(<scope>): <中文摘要>`；`type` 使用 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf` / `merge`，`scope` 为小写英文模块名（可省略），摘要与正文统一使用中文；禁止整条英文与中英文混用（代码标识符与标准缩写如 GUI/MCP/IPC/SSH 可保留）。同一仓库/作者不得混用提交语言。
- 合并由主智能体负责；**短命分支合并到主分支采用线性合并（rebase 后 fast-forward 或 cherry-pick），禁止产生 merge commit**；遇到 `Cargo.lock`/共享文件冲突手工保留双方有效改动并重新生成锁文件。
- 完成后报告：改动文件、验证命令与结果、已知限制/未完成项、提交哈希。

## 6. 构建与测试命令（Windows 11 + Git Bash）

```bash
# 非 GUI 全量
cargo check --workspace --exclude dotterm-gui
cargo test  --workspace --exclude dotterm-gui

# GUI
cargo test -p dotterm-gui --no-default-features
cargo check -p dotterm-gui
cargo build -p dotterm-gui

# 端到端（先构建二进制）
cargo build -p dotterm-core -p dotterm-cli -p dotterm-mcp-server
bash scripts/e2e/run-core-e2e.sh
bash scripts/e2e/run-mcp-server-e2e.sh
# GUI 实机端到端（Windows：真实窗口/键盘鼠标/IPC/PTY，含焦点、编辑、输入输出、关闭）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1
# 或一次跑完三者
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

## 7. 代码规范

- Rust 2021；workspace 元信息与依赖版本统一在根 `Cargo.toml` 的 `[workspace.package]` / `[workspace.dependencies]`，子 crate 使用 `*.workspace = true` 继承，禁止写死元信息。
- 分层依赖：`protocol` 不依赖 tokio/gpui/适配器；`profile` 不依赖 GUI；`session` 依赖 `profile`/`protocol`/`TerminalIo`，不依赖具体适配器；`cli`/`mcp-server` 经 `core-client` 调 Core，可依赖 `protocol`/`ipc`；`gui` 不依赖 `adapter-*`；`core` 是组合根。
- 错误：库用 `thiserror`，应用用 `anyhow`；面向 CLI/MCP 的错误统一 `{code, message}`，错误码稳定可测。
- 秘密用 `secrecy`/`SecretString`，`Debug`/日志必须脱敏；不记录完整环境变量/敏感参数。
- 新增外部依赖前确认必要性；能用成熟库不重造（`alacritty_terminal`+`vte`、`russh`、`portable-pty`、`tokio-serial`、`rmcp`、`gpui-pre 0.3.12` 等已钉版本，勿随意升级）。
- 测试优先纯逻辑单测 + 真实 Core/CLI e2e；修改行为必须补/改测试。

## 8. 当前已知约束 / 待办

见 `docs/PROGRESS.md`。特别注意：Profile 的 YAML-only 清理、旧 MCP Client 删除、Dotterm 改名与安装布局、GUI 视觉整改、性能 P0、日志正则高亮（等 GUI 后做）等事项的状态以该文件为准。
