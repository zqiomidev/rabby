---
id: 02-architecture
title: "架构与核心契约"
summary: "Core/GUI/CLI/MCP 进程边界、会话模型、IPC、性能与安全边界"
type: spec
status: current
order: 2
updated: 2027-01-01
---

# 架构与核心契约

## 1. 总体形态

  ```mermaid
  flowchart LR
      subgraph Clients[客户端进程]
          GUI[GUI / GPUI]
          CLI[CLI / clap]
          MCPS[MCP Server / rmcp]
          OPS[共享操作层 / core-client]
      end

      subgraph Core[Core daemon]
          REG[Profile Registry]
          SES[Session Supervisor]
          TERM[Terminal Actors]
          EVT[Event Bus]
          CMD[Command Router]
          SEC[Secret Resolver]
          IPC[IPC Server]
          MCPE[Embedded MCP HTTP / mcp-server lib]
      end

      subgraph External[外部能力]
          AGENT[外部 Agent / MCP Host]
          PTY[PTY / ConPTY / WSL]
          SSH[SSH Server]
          SERIAL[Serial Device]
          TELNET[Telnet Device]
          KEY[OS Keychain]
      end

      GUI <--> IPC
      CLI --> OPS
      MCPS --> OPS
      OPS <--> IPC
      AGENT <-->|MCP stdio / Streamable HTTP| MCPS
      AGENT <-->|Streamable HTTP auto_start| MCPE
      MCPE --> OPS
      IPC <--> CMD
      CMD --> REG
      CMD --> SES
      SES --> TERM
      TERM <--> PTY
      TERM <--> SSH
      TERM <--> SERIAL
      TERM <--> TELNET
      SES --> EVT
      EVT --> IPC
      SEC <--> KEY
  ```

### 1.1 为什么不是“GUI 直连终端”

GUI 直连会导致：

- GUI 崩溃或退出时终端会话中断。

- CLI 无法复用同一个会话。

- MCP 无法把 Tool 结果写入已有会话。

- 多窗口、重连、恢复、审计各自实现。

- Profile 解析和秘密解析散落到多个进程。

因此采用 **薄客户端 + 常驻 Core**。Core 是单用户本地 daemon，不是远程多租户服务。

## 2. 进程职责

### 2.1 Core

**唯一事实来源**，负责：

- Profile 发现、解析、继承、Schema 校验、语义校验。

- Profile Registry 与 revision 管理；含只读动态自动检测（本机 Shell、`~/.ssh/config`、WSL 发行版、串口设备），以 `auto-*` Profile 暴露在同一个 Registry（不写盘，详见 `03-profile-spec.md` §6.7）。启动路径只同步做快速检测（Shell/SSH config/串口）；**WSL 自动检测延后到后台且从不被启动或 `profile.list` 等待**（WSL 慢/挂起时返回陈旧快照），`bind`/发现发布后立即进入 `accept` 处理 hello，不被自动检测阻塞。

- Session 创建、关闭、重连、输入、resize、快照、事件流。

- Terminal Model 与滚动缓冲区。

- 快速命令参数展开与执行路由。

- 终端输出触发器（`kind: triggers` Profile + `crates/trigger` 共享引擎）：按总开关、终端 Profile 绑定与单条规则三层启用编译规则，会话打开或 Profile 变化时注入 Terminal Actor 热重载；扫描器只观察输出、不修改输出，规则以明文保存在 Core 管理的 `triggers` Profile（与快速命令完全独立）。

- `global.mcp_server` 配置的校验与读取下发（认证 Token 引用、工具权限配置）；MCP Tool 调用统一经 `session.input` / `command.run` 路由并记录来源 `mcp` 审计。

- 可选嵌入式 MCP Streamable HTTP 监听（docs/06 §4.3–§4.5）：按 `global.mcp_server.http.auto_start`（默认 false）在 Core 进程内复用 `rabby-mcp-server` 库启动 `/mcp`，通过本地 IPC 自连保持 `source=mcp` 与单一操作层；负责 Token/keychain 解析、IP/CIDR、Host/Origin、限额、热更新、状态（`mcp.httpStatus` / `rabby daemon status`）与优雅退出释放端口；不在 GUI 显示/管理。停止/关闭监听有 2s 上限，超时 abort 监听任务并强制释放端口，绝不挂死 Core 优雅退出。

- 用户 Profile YAML 配置同步（`rabby-config-sync` + `apps/core/src/sync.rs`，见 [14-config-sync.md](14-config-sync.md)）：按 `global.sync` 将用户 Profile 目录直属 YAML 双向同步到本地文件夹或 WebDAV；独占清单/冲突/明文秘密扫描与 OS 钥匙串密码解析，`sync.status` / `sync.run` / `sync.setPassword` RPC 与 `syncStatus` 事件；Profile 变更后按 `sync.auto_sync` 防抖自动同步并重载 ProfileStore/全局子系统。GUI/CLI/MCP 不直接读写同步目录、WebDAV 或密码。

- 原生会话日志（`rabby_logging::SessionLogSink`，Core 直接持有，见 docs/08）、Core 内嵌 WASM 插件运行时（Wasmtime，仅 Core）、外部插件 Host 与 Hook 分发（docs/10）：WASM 插件为单个 `.wasm` 模块，独立 `Store` + 内存/fuel/超时限制 + trap 隔离，无 UI 贡献；外部插件由 Host 发现/校验插件目录与 Manifest，按 `global.plugins` 启停外部进程（有限退避重启、超时终止、崩溃隔离），校验 `plugin.hello` 连接权限并记录来源 `plugin` 审计；维护每个订阅连接的有界 Hook 队列、`terminal.output` 合并窗口/限流、`hook.dropped` 与来源排除/深度限制。禁止加载第三方动态库/脚本进 Core/GUI；密钥解析能力对插件/Hook 硬禁止。

- SSH 会话的 SFTP 文件后端（docs/15）：`CoreState::sftp: Arc<SftpManager>` 按 `session_id` 管理独立 SFTP SSH 连接（复用 `adapter-ssh` 的 `establish_chain` 认证/known_hosts/代理/跳板链），提供 `sftp.*` RPC 与 `sftpTransferProgress` 事件，后台执行 64 KiB 分块传输、目录递归、覆盖冲突、协作取消与会话生命周期清理；秘密不进入响应/事件/staging 路径；GUI（`sftp.*`）、CLI（`rabby sftp` / `rabby scp`）与 MCP（`sftp_*` / `scp_*`）为消费方，插件对 `sftp.*` / `scp.*` 一律拒绝；另见 SCP v1（仅 CLI/MCP，无 GUI）。

- 秘密引用解析（只把秘密注入连接层/认证校验，不返回给 GUI/CLI/MCP）。

- 结构化日志、指标与审计（时间戳与轮转、日志分类与脱敏规则见 [08-logging.md](08-logging.md)）。

- 每用户唯一实例锁（`<data-root>/runtime/daemon.lock`）、绑定后原子发布端点发现文件（`<data-root>/runtime/daemon.json`，仅 socket/pid/protocol_version/version/started_at_ms，无秘密）、优雅退出清理与 IPC 权限。同一用户只允许一个 daemon；第二个 daemon 启动即被拒绝并非零退出（不静默再起进程）。

Core **不做**：

- GPU 绘制、窗口、焦点、快捷键。

- 直接访问 GPUI Entity。

- 持有 GUI 的本地布局。

- MCP 协议/传输实现位于共享库 `crates/mcp-server`：stdio 入口由 `rabby mcp --json` 校验并启动 `rabby-daemon --mcp-stdio`（同一库内嵌于 daemon 二进制，仅运行 MCP stdio 适配器，不启动 Core daemon/socket，也不参与 daemon 锁/发现文件）；不带 `--json` 的 `rabby mcp` 只打印人类可读用法提示并非零退出；Streamable HTTP 由 Core 在 `mcp_server.http.auto_start: true` 时进程内嵌监听并通过本地 IPC 自连（`source=mcp`，详见 `06-mcp-server.md` §4.5）。CLI 二进制不链接 MCP 依赖栈，也不再提供独立 MCP 可执行程序。

- 不做 MCP Client，不连接第三方 MCP Server。

### 2.2 GUI

GPUI 进程，负责：

- 启动时直接连接 Core；若 Core 未运行则自动拉起（detached、每用户唯一 daemon 锁、等 socket 就绪），已运行则直连。GUI 真正退出时（`app.close_behavior: exit` 关闭窗口或托盘「退出 Rabby」）默认先经 `system.shutdown` RPC 优雅停止 Core daemon（`app.exit_daemon_on_gui_close: true`，2s 超时兜底不阻塞退出；Core 不可用/失败仅退出 GUI）；`close_behavior: tray` 隐藏到托盘不退出 GUI 也不停止 Core；关闭 `exit_daemon_on_gui_close` 后仅退出 GUI、Core 与会话继续运行。普通客户端 IPC 断开不会触发 daemon 退出。GUI 与 CLI/MCP 共用 `crates/core-client` 的端点解析/握手探测逻辑：显式 `--socket`/`RABBY_SOCKET` → 发现文件中的 endpoint（握手验证）→ 默认 per-user socket。
- **不维护/展示 Core 状态**：顶栏、状态栏、设置中都不显示 Core 在线/版本/重连状态；若 Core 拉起或连接失败，弹出错误对话框并退出 GUI（不进入离线主界面）。GUI 启动的 `system.hello` 探测有界（单次 2s 读超时，且不超过 10s 总 deadline 的剩余时间），接受连接但不回包的挂起 Core 不会拖穿 deadline 误弹错误框。

- 会话标签、底部命令 dock 与分段状态栏（标签/配置选择器/外观/终端交互等 UI 由 GUI 负责；底部命令 dock 与状态栏命令栏显隐段为 GUI 原生功能，录制段调用 Core 原生 `session.logging` RPC；状态栏右下操作段固定顺序 `[插件更多（有外部插件工具栏动作时）] → [SFTP 文件（仅 SSH）] → [快速命令（快捷命令总开关开启，展开时切换为隐藏态）] → [日志录制（会话日志总开关开启）] → [外部插件状态段（如有）] → [修改波特率（仅串口）] → [重新连接（最右，仅 SSH / 串口 / Telnet；本地终端与 WSL 省略）]`，省略的原生段不占位，详见 docs/12 §4）；水平/垂直分屏暂缓。
- SSH 会话的右侧停靠 SFTP 文件侧边栏（`apps/gui/src/gpu_app/sftp/`，docs/15）：只经 `sftp.*` RPC 与 `sftpTransferProgress` 事件读写远程文件，不持有 SSH/SFTP 连接或密钥；支持外部文件拖入上传与已 staging 文件的拖出下载（真实本地路径由 Core 准备）。
- 内置 GUI 插件注册表（`GuiPluginRegistry`）与外部插件声明式贡献的渲染（「更多」菜单等）；不加载插件 UI/DOM 代码。
- 终端网格渲染与输入编码。

- 主题 Token 到 GPUI 颜色的映射。

- 本地 Workspace 布局与恢复。

- 把用户输入转换为 Core RPC。

GUI **不持有**：

- SSH 连接、PTY master、串口句柄。

- Profile 的可写权威副本。

- MCP 连接。

### 2.3 CLI

`clap` 进程，薄客户端，负责：

- `daemon status` / `daemon metrics` / `daemon shutdown` / `daemon mcp <status|start|stop|restart>`：查询 Core 状态与性能计数、请求 Core 优雅退出（`system.shutdown`，关闭会话/收尾状态日志后退出）、查询或控制内嵌 MCP HTTP 监听（状态结构与 `daemon status` 的 `mcp_http` 一致，绝不含 Token）。`core` 子命令已整体改名为 `daemon`，不保留兼容别名。

- `profile list/validate/show/create/delete/save/watch/import`：`create/delete` 经 Core `profile.create/delete`；`import` 经 Core `profile.import` 校验并原子写入用户 Profile 目录；`save` 按文档语义经 Core 乐观锁保存。`watch` 输出 JSON Lines 事件流（机器流，见下）。

- `secret set/delete/status`：本地操作 OS keychain（不连接/不启动 Core，绝不打印秘密值）。

- `session open/open-dir/list/close/focus/reconnect/logging/stats/history/read/input/resize/snapshot/wait/stream`：
  - `open-dir <directory>` 对应 `session.openDirectory`（Shell 集成语义，按 Core 默认聚焦行为处理；该请求没有 `background` 字段）。
  - `stats/history/read` 对应 `session.stats/history/read`，参数默认与边界由 `core-client` 共享校验（`session.read` 非法值返回 `invalid_argument`）。
  - `snapshot <id> [--format text|json]` 对应 `session.snapshot`（默认 `text` 在默认文本模式直接展示终端文本，`--json` 输出结构化结果；`--format json` 额外包含 `lines`/`styles` 并保持 JSON 输出）。
  - `stream` 声明可见会话（`session.setVisible`），追踪 `seq`；遇到 `terminal.resync` 或 seq gap 时输出 `Event::TerminalResync` 对应 JSON 行并跳过缺帧，不静默输出不完整 delta 流。

- `attach <session|profile> [--timeout-ms N] [--no-input]`：无 GUI 的实时终端视图（快照 + 推送 delta + 行输入转发；默认转发行输入，`--no-input` 为只读；不做 raw TTY/方向键/全屏 ANSI 渲染）。`attach` 在订阅后通过 `session.setVisible` 声明可见会话、追踪已应用 `seq`，遇到 `terminal.resync` 或 seq gap 时用独立控制连接重新取完整 `TerminalSnapshot` 恢复画面并重置 `Screen`/`last_seq`（有界重试，不阻塞事件流）。所有客户端（GUI/CLI/MCP/SDK）在接收 delta 前通过 `session.setVisible` 声明可见集，Core 仅推送已声明可见会话的 delta（§5.6）。

- `command run`。

- `plugin list/status/action`（经 Core）与 `plugin validate/enable/disable`（本地配置，不连接 Core）；`logs` 原生只读日志元数据；`gui` 启动 GUI。

- `mcp --json [--socket <sock>] [--profile <id>] [--close-on-exit] [--background]`：**必须显式带 `--json`** 才以 stdio MCP Server 运行并自动打开指定 Profile（复用 `mcp-server` 库；**不启动 Core**，Core 未运行返回 `core_unavailable`）；不带 `--json` 的 `rabby mcp` 打印人类可读用法提示并非零退出，且任何情况下都不启动 Core。`--json` 模式下 stdout 只承载 MCP JSON-RPC，错误按 `{code, message}` 写 stderr。

- 自动启动 Core：普通 CLI 命令（含 `attach`）与 GUI 启动/连接时，先通过共享 `core-client` 解析端点（显式 `--socket`/`RABBY_SOCKET` 覆盖 → 发现文件中的存活 endpoint → 默认 per-user socket），若 Core 未运行则拉起 detached Core（每用户唯一 daemon 锁 + 等待 socket 就绪）后连接；已运行则直连。`mcp` 与 `secret` 保持 client-only（不启动 Core）；`plugin validate/enable/disable`、`logs`、`gui` 为本地命令（既不连接也不启动 Core）；`profile import` 经 Core `profile.import` RPC 校验并原子写入用户 Profile 目录（普通 Core 命令，可自动拉起 Core）。MCP Server 与 CLI `mcp --json` 模式不参与 Core 启动、不获取 daemon 锁、不绑定 socket。

- **输出模式**：普通 CLI 命令默认输出简洁、对齐的面向人类文本（状态/列表用对齐文本或简单表、`profile show`/`session snapshot`/`session read`/`session history` 直接展示内容、错误输出清晰消息到 stderr 并非零退出）；显式全局 `--json`（可放在子命令前后）时保持现有结构化 JSON 输出（`{result, data}`）与错误 `{code, message}`。`profile watch` 与 `session stream` 作为机器事件流例外，始终输出 JSON Lines（两种模式一致）。`attach` 保持交互式文本。秘密永不进入文本/JSON/日志（`secret` 只显示配置状态/成功消息）。`--help`/`--version` 保持 clap 标准行为。与 MCP 共用共享操作层（§2.5），不自研参数校验/等待/快照逻辑。

### 2.4 MCP Server

共享库 `crates/mcp-server`（`rmcp` Server），由 `rabby-daemon --mcp-stdio`（`rabby mcp --json` 启动）与 Core 内嵌 HTTP 复用，负责：

- 以 **MCP Server** 身份向外部 Agent 提供 Tools：stdio（显式 `rabby mcp --json --profile <id>` CLI 集成入口）与 Streamable HTTP。

- **嵌入式模式（Core 进程内）**：同一库被 Core 复用，在 `mcp_server.http.auto_start: true` 时由 Core 自动监听 `/mcp`，并自连 Core IPC（固定 `source=mcp`）；stdio 入口由 `rabby mcp --json` 启动 daemon 二进制的隐藏 `--mcp-stdio` 模式复用同一库（不启动 Core daemon）。访问守卫（IP/CIDR、可信代理、Host/Origin）、Bearer 鉴权与限额在库层共享；热更新/状态/优雅退出见 `06-mcp-server.md` §4。Core 通过 `apps/core → crates/mcp-server → core-client` 单一方向复用，不绕过操作层直连 `CoreState`。

- **不启动 Core**：Core 未运行时返回 `core_unavailable` 并提示通过 GUI/CLI 启动；Core 自动拉起只由 GUI 与普通 CLI 命令负责（共享操作层提供启动能力，但 MCP 模式禁用）。

- 初始化与 IPC 连接由共享操作层统一实现（CLI 与 MCP 共用），但 Core 启动策略按调用方区分。

- 通过共享操作层（§2.5）调用 Core，不直接读盘、不绕过 Core；CLI 与 MCP 的参数、行为、错误码完全一致。

- HTTP 传输必须 Bearer Token 认证（`secret://` 引用）；默认仅绑定 `127.0.0.1`。

- 工具级权限：默认允许全部读写工具；可通过 `global.mcp_server.permissions` 配置 allow/deny；**密钥读取类能力永远硬禁止**（即使配置开启也不存在）。

- 所有输入工具固定 `source=mcp`；结构化日志不含秘密。

- 进程崩溃/退出不影响 Core 与 Session；不是 MCP Client，不连接外部 MCP Server，也不提供 MCP 管理面板。

详细契约见 [06-mcp-server.md](06-mcp-server.md)。

### 2.5 共享操作层（`crates/core-client`）

为避免 CLI、MCP Server 各自拼参数导致行为漂移，抽出一层共享操作层：

- 定义 canonical operation 目录：`system.*`、`profile.*`、`session.*`、`command.run`、`dataPlane.*`、`plugin.*`、`hooks.*`（插件/管理面操作由 Core 按连接来源与权限决定可见性）。

- 统一参数校验、`target` 解析、结果 DTO、错误 `{code, message}`、`session.wait` 轮询与 snapshot 文本化、超时/重试规则；扩展操作（`session.logging/stats/history/read/snapshotSlice`、`profile.read/watch`、`plugin.list/status/action`、`plugin.hello`、`hooks.subscribe/unsubscribe`、`dataPlane.attach/detach`）同样在共享层完成参数校验/能力门控/DTO/错误映射，CLI、MCP、SDK 不重复实现。

- 持有/管理 IPC 连接；适配器只负责协议转换：
  - CLI：argv → operation；
  - MCP Server：tool call → operation；
  - 外部 SDK（`rabby-sdk`，docs/10）：稳定 DTO/选项 → operation，常规 `Client` 固定 `source=sdk`，插件侧 `PluginClient` 固定 `source=plugin`（`plugin.hello` 绑定 + 受限操作 + Hooks）；支持异步与阻塞门面、`Cancellation` 协作取消与可选共享内存数据面 `DataPlaneSession`；
  - 各适配器固定各自的 `source`（`cli` / `mcp` / `sdk` / `plugin`），不接受调用方伪造。

- 版本/能力协商：`system.hello` 是唯一握手，客户端报告 `client_name`、`client_source` 与 `protocol_version`；协议版本不匹配返回 `unsupported_protocol_version`，匹配返回 `Hello { protocol_version, capabilities }`。新增操作/事件必须登记 capability 并在客户端发送前门控（缺失返回 `unsupported_capability`），能力仅用于当前版本的运行时特性检查；IPC 帧与事件统一严格解码，无宽松解码/未知事件保留路径。

- GUI 可继续使用 `ipc` + `protocol`（或复用 core-client 的只读/操作封装），但不得依赖适配器 crate。

- 同一操作的行为一致性由共享代码与契约测试保证，不在各客户端重复实现。

## 3. Crate 分层建议

  ```text
  apps/
    core/              # daemon 入口（组合根）
    gui/               # GPUI 入口
    cli/               # clap 薄入口（共享操作层适配器；默认人类文本/`--json`；`rabby mcp --json` 启动 daemon `--mcp-stdio`）

  crates/
    protocol/          # IPC DTO、RPC、事件、版本、能力协商
    ipc/               # interprocess 封装、帧编解码、连接管理
    core-client/       # 共享操作层：CLI/MCP/SDK 共用的参数校验、操作、错误、结果
    sdk/               # 外部 SDK `rabby-sdk`：稳定 DTO、操作封装、事件订阅、plugin_runtime（docs/10）
    wasm-plugin-sdk/   # WASM 插件 `no_std` ABI SDK（docs/10 §6.5）
    plugin/            # 插件 Manifest/发现/权限/外部进程 Host（docs/10）
    logging/           # 日志配置、会话日志 sink/轮转/保留、高亮规则模型/校验/编译/匹配
    trigger/           # 触发器共享引擎：正则编译/8 KiB 扫描器/发送转义/捕获变量/16 预设
    paths/             # 统一数据根/插件数据目录解析
    profile/           # Profile 模型、Schema、解析、继承、校验
    profile-detect/    # 动态自动检测（本机 Shell / ssh config / WSL / 串口，只读 auto Profile）
    profile-store/     # 文件发现、watch、原子保存、revision、自动检测合并与 TTL 缓存
    config-sync/       # 配置同步引擎：文件夹 / WebDAV 后端、三方清单、秘密扫描（仅 Core 依赖）
    session/           # Session Supervisor、状态机、重连、日志 sink 扩展点、末端流式终端高亮中间件
    terminal-model/    # alacritty_terminal / vte 封装
    terminal-render/   # GPUI 自定义 Element：网格、字形、背景、选区与高亮叠加
    terminal-input/    # 键盘、鼠标、粘贴到 ANSI 字节序列
    adapter-pty/       # portable-pty
    adapter-ssh/       # russh
    adapter-wsl/       # wsl.exe + ConPTY
    adapter-serial/    # tokio-serial
    adapter-telnet/    # 受控 Tokio TCP / telnet 协议子集
    mcp-server/        # rmcp Server 库（工具/传输/认证/内嵌 HTTP，不含业务语义）
    secrets/           # keyring + secret://
    theme/             # 语义 Token、主题解析、ANSI 调色板
    ui-kit/            # 纯状态模型：TabBar、ProfileList、QuickBar、Picker 等
  ```

> 注：本产品不实现 MCP Client；MCP 能力通过 `crates/mcp-server` 共享库 + `crates/core-client` 实现。

### 3.1 依赖方向

- `protocol` 不依赖 Tokio、GPUI 或任何适配器。

- `profile` 不依赖 GUI。

- `profile-detect` 只产生只读 `AutoProfile`（id/name/合成 YAML），不依赖适配器、GUI 或 Core；`profile-store` 依赖 `profile-detect` 并按 5 秒 TTL 缓存合并进 `profile.list`/`profile.read`/`resolve`（用户同 id Profile 优先，自动项对保存只读）。GUI 仍只消费 `profile.list`/`profile.read`，不直接执行检测。

- `session` 依赖 `profile`、`protocol`、`trigger` 和适配器 trait，不依赖具体 SSH/PTY 实现。

- `trigger`（`rabby-trigger`）仅依赖 `regex`/`tracing`，不依赖 Core/GUI/session；`profile` 校验、`session` 运行时、`core` 编译与 `gui` 测试匹配共用同一套正则编译、扫描器与发送转义实现（测试与运行时同一扫描器）。

- `cli` 与 `mcp-server` 依赖 `core-client`、`protocol`、`ipc`（MCP Server 额外依赖 `rmcp`/`secrets` 用于传输认证），不依赖具体适配器或 Core 内部模块；`core` 作为组合根可依赖 `mcp-server` 库以启动嵌入式 Streamable HTTP（`source=mcp` 经自连 IPC，无反向依赖/环）。

- `sdk`（`rabby-sdk`）依赖 `core-client`、`protocol`，不依赖 `apps/*`、GPUI 或具体适配器；不直接读写 PTY/终端模型/Profile 文件。
- `plugin`、`wasm-plugin-sdk` 是 UI 无关的插件模型/ABI 层，不依赖 GPUI/适配器；WASM 运行时（`wasmtime`）仅由 `apps/core` 依赖，GUI/CLI 不嵌入。
- `gui` 可以依赖 `ui-kit`、`theme`、`protocol`、`ipc`、`logging`、`trigger`，但不能依赖 `adapter-*` 或 `wasmtime`。

- `config-sync` 仅依赖 `profile`/`protocol`（及 HTTP 客户端/哈希库），由 `core` 调用；GUI/CLI/MCP/SDK 不直接依赖，不读写同步目录或 WebDAV。

- `core` 是组合根，负责装配所有适配器、原生会话日志、配置同步与 WASM 插件运行时。

- `core-client` 只依赖 `protocol`/`ipc`（及必要的基础类型），不依赖 Core 实现、GUI 或适配器。

这条依赖方向由 Cargo feature 与 CI 架构测试共同约束。

## 4. Session 模型

### 4.1 状态机

  ```mermaid
  stateDiagram-v2
      [*] --> Starting
      Starting --> Connected
      Starting --> Failed
      Connected --> Disconnected
      Disconnected --> Reconnecting
      Reconnecting --> Connected
      Reconnecting --> Failed
      Failed --> Reconnecting
      Connected --> Closed
      Disconnected --> Closed
      Reconnecting --> Closed
      Failed --> Closed
      Closed --> [*]
  ```

状态定义：

| 状态 | 含义 |
| --- | --- |
| `Starting` | 正在解析秘密、建立连接、启动 PTY |
| `Connected` | 已建立传输，可以输入输出 |
| `Disconnected` | 曾连接但当前不可用（会话/终端历史保留，可手动重连） |
| `Reconnecting` | 正在自动（退避）或手动重连 |
| `Failed` | 不可恢复或重试耗尽；会话与历史保留，可再次手动重试 |
| `Closed` | 用户主动关闭或 Core 退出时关闭所有会话 |

**三种“重连”必须区分，不可混用**：

| 类型 | 参与方 | 触发 | 恢复机制 |
| --- | --- | --- | --- |
| 客户端重连 | GUI/CLI ↔ Core | 客户端进程退出/网络断开后重启 | 按 `last_seq + 1` 补事件，落后过多则请求完整 snapshot；Session 与 PTY 不受影响 |
| 传输重连 | Core ↔ SSH/串口/Telnet | 远端断线或设备故障 | 按 `runtime.reconnect` 指数退避重建连接；仅适用于有独立传输层的适配器 |
| 会话重连（手动） | GUI/CLI/MCP → Core → Transport | 状态栏/右键菜单「重新连接」/ 终端聚焦按任意键（GUI，仅断开/失败提示后）/ `session.reconnect` / `session_reconnect` | **Tabby 断开重连语义**：无论当前是否 Connected，均先排空缓冲输出并关闭旧传输（`io.close()`）、重置 highlight/trigger 流与终端协议模式（参考 Tabby `resetTerminalModes`，保留 `seq`），再通过 reconnect factory 建立新传输；状态按 `Connected → Disconnected → Reconnecting → Connected/Failed` 迁移；适用于 Local/SSH/WSL/Serial/Telnet 的 Core RPC；并发/重复请求在重连期间合并；失败进入 `Failed` 并可再次重试；重连/失败错误不含秘密。重连成功打开新连接后按 Tabby `clearServiceMessagesOnConnect` 默认值处理：**SSH 默认清空终端视口与滚动历史**（`reset_for_new_connection`，呈现全新登录画面），**Serial/Telnet 默认保留旧输出与历史**（Profile 显式 `clear_service_messages_on_connect` 覆盖；清理仅在新连接成功且会话打开后发生，重连中旧错误/进度仍可见；session id/标签/日志录制保留）。GUI 仅对 SSH/Serial/Telnet 展示重连入口（本地终端与 WSL 不显示状态栏按钮/右键菜单/断开提示/任意键重连）。**GUI 初次连接失败也进入同一流程**：GUI `session.open` 对 SSH/Serial/Telnet 的初始传输失败由 Core 保留真实 `Failed` 会话（占位 `FailedTransport` + reconnect factory、同一 session id/日志录制）并在 `Response::Error.details.session` 返回，GUI 将占位标签原地转为 Failed（红色状态 + 错误原因 + 「连接失败 / 按任意键重新连接」/重连按钮）；`ssh_secret_error`/`ssh_auth_failed` 仍优先密码弹窗（取消或其它失败进入 Failed 可重连状态，提交通过同一 `session.reconnect` 流程）；CLI/MCP/SDK 的 `session.open` 保持只返回错误、不保留会话。Core 在 SSH/Serial/Telnet 连接/重连期间经 `session.connectProgress` 事件上报目标、阶段、host key fingerprint、认证方式/私钥尝试、失败原因与稳定 `error_code`（见 §5.4，不含秘密） |

本地 PTY 与 WSL 没有自动传输重连：进程退出进入 `Disconnected`（不再直接销毁会话），可由 `session.reconnect` 手动重建（保留历史）；`runtime.reconnect` 仅控制 SSH/Serial/Telnet 的自动退避。GUI/CLI 与 Core 之间的客户端重连仍走 `last_seq` + snapshot 路径，不得重建本地 Shell。

### 4.2 Terminal Actor

每个 Session 一个 actor：

- 拥有 `Term<Vec<u8>>` 或同等 terminal model。

- 从适配器读取字节块，调用 `vte::Processor` / `alacritty_terminal`。

- 接收 GUI 输入并写入适配器。

- 处理 resize、resync、关闭、取消。

- 对启用触发器的会话持有独立 `rabby-trigger` 扫描器：异步处理原始输出并维护最近 8 KiB 清洗文本缓冲；匹配命中只入队发送模板（文本段/延时段），由 Actor 主循环按到期时间异步写入并每步重新检查启用状态，规则变更/关闭/断线/备用屏幕切换时取消未发送内容；扫描器 panic 时自动重建且不影响终端输出。

- 输出有界滚动历史与事件序号。

如果 `alacritty_terminal` 的类型不能安全跨线程共享，采用 **一线程一会话**，通过 `tokio::sync::mpsc` 与 Core Supervisor 通信。不要用全局大锁包住所有终端。

### 4.3 输出流

- 原始字节先进入 terminal parser。

- parser 产生可见网格变化后，actor 生成 `TerminalDelta`（含 `history_len`：Core 终端模型当前保留的滚动历史行数，供 GUI 滚动条实时刷新）。

- 低延迟自适应合并：空闲后的首块输出立即生成 delta（不等定时器）；同一突发后续块在 2ms 空闲间隔或最多 20ms 合并窗口后 flush（`DELTA_IDLE_FLUSH_MS=2`、`DELTA_COALESCE_MS=20`），持续高吞吐输出仍按 20ms 合并。交互键入回显不再承受固定 20ms tick 延迟。

- 每个事件带 `session_id`、`seq`、`revision`。`seq` 为单调递增的 `u64`（实际不可达溢出；一旦回绕则强制 snapshot 重置），不复用、不跳号。

- GUI 保存 `last_seq`；重连时请求 `last_seq + 1` 之后的事件。

- 环形缓冲区只保留最近 N 个事件；超出时 GUI 请求完整 snapshot。

- **snapshot 与 delta 的原子衔接**：snapshot 携带其对应的 `seq`（记为 `S`），并包含该时刻完整可见网格与滚动历史。GUI 应用 snapshot 后把 `last_seq` 置为 `S`，只接受 `seq > S` 的 delta；Core 在 `S` 之后发出的 delta 与 snapshot 共用同一 actor 串行队列，保证不丢、不重、不出现网格撕裂。详见 IPC 版本 ADR。

## 5. IPC 协议

### 5.1 传输

- Unix：`tokio::net::UnixStream`，socket 位于用户运行目录，权限 `0600`。

- Windows：命名管道，使用 owner-only DACL。

- 跨平台封装：`interprocess` 的 local socket API。

- 单实例：每用户唯一 daemon。daemon 启动即对 `<data-root>/runtime/daemon.lock` 获取独占 OS 文件锁并持有至退出；锁与 socket 名无关，用户使用不同 `--socket`/`RABBY_SOCKET` 也不能再启动第二个 daemon（第二个进程立即以清晰错误非零退出）。绑定 IPC 后原子写入 `<data-root>/runtime/daemon.json`（socket、pid、protocol_version、version、started_at_ms，无秘密）；优雅退出时仅在文件属于当前 pid 时删除；启动时在持有锁后清理陈旧的发现文件再覆盖。`--mcp-stdio` 内部模式不参与锁/socket。
- 客户端探测顺序（`crates/core-client` 共享，GUI/CLI/MCP stdio 复用）：显式 `--socket`/`RABBY_SOCKET`（测试/开发/高级覆盖，按原值使用）→ 发现文件中的 endpoint（必须通过 `system.hello` 握手验证）→ 默认 per-user socket；普通 CLI/GUI 在全部不可达时自动拉起 daemon 并等待就绪，MCP 永不拉起。

### 5.2 帧格式

首版使用长度前缀 + UTF-8 JSON：

  ```text
  u32 little-endian length | JSON payload
  ```

原因：

- 易于调试、CLI 脚本化、可视化。

- Serde 可直接生成 DTO。

- 协议可演进；后续如确需性能，可升级为 CBOR/Postcard，并保留版本协商。

限制：

- 单帧最大 8 MiB。

- 终端输出不得直接塞进巨型 JSON；使用 snapshot/delta 分块。

- 所有 frame 必须通过能力协商中的 `protocol_version`。

### 5.3 RPC 方法

| 方法 | 说明 |
| --- | --- |
| `system.hello` | 唯一握手：协议版本校验、能力列表、客户端信息 |
| `system.status` | Core 状态、版本、运行时间 |
| `system.shutdown` | 请求 Core 优雅退出（返回 `Ok` 后主循环停止 MCP HTTP、关闭会话并收尾日志/状态、持久化恢复快照、广播 `core.shutdown`、释放 IPC socket 后进程退出；插件连接被拒绝；普通 IPC 断开不触发退出） |
| `profile.list` | Profile 摘要列表 |
| `profile.revision` | 轻量 revision 查询（不传 Profile 正文；供 MCP 配置缓存按 revision 失效，无需重复传输/解析 YAML） |
| `profile.read` | 原始文本、revision、来源 |
| `profile.validate` | 语法、Schema、语义诊断 |
| `profile.save` | 乐观锁保存，返回新 revision |
| `profile.watch` | 订阅 Profile 变更 |
| `session.open` | 按 Profile 创建 Session（成功后自动成为聚焦会话） |
| `session.openDirectory` | Shell 集成：在指定本地目录打开终端；默认 Profile 为本地 Shell 时使用它，否则回退本地 PowerShell/CMD（仅本次会话覆盖 `cwd`） |
| `session.list` | 会话列表与状态 |
| `session.close` | 关闭会话（关闭聚焦会话时自动回退到剩余会话） |
| `session.rename` | 设置/清除会话级显式显示别名（`alias` 省略/null 清除；仅展示名，不影响不可变 `session_id` 定位；广播 `session.renamed`） |
| `session.focus` | 设置/查询 Core 当前聚焦（active）会话 |
| `session.input` | 写入输入字节（GUI 键盘、CLI、MCP/Agent 共用此单一入口） |
| `session.resize` | 修改 rows/cols/pixel size |
| `session.subscribe` | 订阅终端 delta 与状态事件 |
| `session.snapshot` | 请求可见网格与滚动历史 |
| `session.history` | 查询可见视口上方的滚动历史（`max_lines: 0` 为全部配置滚动区） |
| `session.snapshotSlice` | 分页可见网格快照切片（减少首屏大帧） |
| `session.setVisible` | 连接级设置可见/活跃会话集合，用于 delta 推送过滤 |
| `session.reconnect` | 同会话断开重连（Tabby 语义：Connected 时也先断开旧传输再经 factory 重建；保留 session id/终端模型/输出/滚动历史/`seq`；Local/SSH/WSL/Serial/Telnet；重连中重复请求合并；失败可重试） |
| `session.stats` | 查询会话输入/输出/控制/带外计数（不含内容或秘密） |
| `session.logging` | 查询或实时开关会话日志录制（安全日志目录；不记录秘密/默认不记录输入） |
| `session.read` | 有界只读终端尾部读取（`max_lines`/`max_bytes` 硬上限，可选过滤，供插件/自动化使用） |
| `command.run` | 按 Profile 展开快速命令模板并写入 Session（Agent 自动化主入口） |
| `dataPlane.attach` / `dataPlane.detach` | 可选共享内存数据面（默认关闭；`session.dataplane.shm` 能力门控；JSON IPC 始终保留为控制面与回退） |
| `plugin.hello` | 插件连接身份绑定（需先 `system.hello{client_source:"plugin"}`；校验 manifest 摘要/API 版本/启用状态） |
| `plugin.list` / `plugin.status` / `plugin.action` | 插件发现/状态/声明式动作调用（管理面，需对应能力；插件连接不可调用） |
| `hooks.subscribe` / `hooks.unsubscribe` | 已绑定插件连接订阅/退订观察型 Hook（按事件名/会话/Profile 过滤） |
| `sync.status` / `sync.run` | 读取配置同步状态 / 立即执行一次双向同步（返回 `SyncStatus`；能力 `sync.config`；插件连接硬拒绝；语义见 [14-config-sync.md](14-config-sync.md)） |
| `sync.setPassword` | 将 WebDAV 同步密码写入 OS 钥匙串（不落入 `global.yaml`/日志/响应；插件连接硬拒绝） |

**Agent 输入契约**：大模型 Agent 不经过 GUI 自由输入框，而是通过外部 MCP Host 连接本产品的 **MCP Server**（或脚本直接使用 CLI）调用 Core 的 `session.input` / `command.run`。CLI 与 MCP Server 共用 `core-client` 共享操作层，因此：

- 同一 canonical operation 在 CLI 与 MCP 上参数名（snake_case）、类型、默认值、校验、结果结构与错误码完全一致；CLI flag 仅做 kebab-case 映射。

- `source` 由适配器固定填写（CLI=`cli`、MCP=`mcp`、SDK=`sdk`、GUI=`gui`、插件=`plugin`），不接受外部伪造，保证审计可信。

- 输入统一经 Core 的会话路由、权限校验与审计日志，GUI 不持有自由命令草稿。

- `command.run` 按 `03-profile-spec.md` §9 做参数校验与目标 Shell 转义；`session.input` 写入原始字节，调用方负责编码。

- 所有输入携带 `session_id` 与目标（`active` / `all-splits` / 指定 ID）。Core 维护当前聚焦会话：新打开会话自动聚焦；`session.focus` 可设置/查询；`target=active`（以及 MCP/CLI 省略 `session_id` 时）路由到聚焦会话；关闭聚焦会话自动回退到剩余已连接/存在会话；最后关闭后焦点清空。GUI 活动标签切换时同步 Core 焦点，CLI `session focus`/`session list` 与 MCP `session_focus`/`session_list` 共用同一状态。

- **后台/非聚焦模式（`background`）**：CLI 全局 `--background`、MCP Server `--background`（服务端默认）与各工具 `background` 参数（`session_open` / `session_input` / `command_run` / `session_snapshot` / `session_wait` / `session_resize` / `session_close`）、`core-client` 参数结构、SDK `background(true)` 选项共用同一语义，默认 `false`（SDK 调用前要求 `session.background` capability）。`background=true` 时：`session.open` 创建会话但不修改 Core focused session、不切换 GUI 活动标签/输入焦点（GUI 收到 `sessionCreated` 仅后台加标签，不激活）；`session.input`/`command.run`/只读查询/输出工具按设计本就不修改焦点，并保证不触发 GUI 切页或系统焦点变化；显式 `session_focus` 始终按用户调用生效（不受 background 影响）。`source` 仍由适配器固定，不可伪造。CLI/MCP 参数解析、结果与错误码完全一致；MCP `session_open background=true` 也不覆盖本 MCP Server 本地默认会话。

- MCP Tool 权限（allow/deny/default、密钥硬禁止）与 HTTP Token 认证见 `06-mcp-server.md`。

### 5.4 事件

| 事件 | 说明 |
| --- | --- |
| `profile.changed` | Profile 新增、修改、删除、revision 变化 |
| `profile.diagnostics` | 校验结果 |
| `session.created` | 会话创建（`SessionInfo` 含 `display_name`/`alias`） |
| `session.renamed` | 会话显示名变化（显式 `session.rename` 或 Profile 改名刷新默认名；`session_id` 定位不变） |
| `session.stateChanged` | 状态机迁移 |
| `session.connectProgress` | SSH/Serial/Telnet 连接/重连进度（能力 `session.connect-progress`；`SessionConnectProgress`：`session_id`、`stage` ∈ `connecting/handshake/host_key/auth/auth_attempt/opening/connected/failed`、可选 `target`/`fingerprint`/`auth_method`/`key_path`/`attempt`/`message`/`error_code`（失败时的稳定适配器错误码，供密码弹窗判断重试/关闭）；绝不含密钥/密码等秘密） |
| `terminal.delta` | 终端网格增量 |
| `terminal.deltaShm` | 共享内存数据面通知（载荷由 `dataPlane.attach` 返回的 segment 读取；未启用时走 `terminal.delta`） |
| `terminal.resync` | delta 队列溢出/重同步请求（客户端取新 snapshot；数据面会话转为 `data_plane_error(reason=resync)`） |
| `terminal.titleChanged` | OSC 标题变化（仅观察事件，不覆盖标签/会话显示名） |
| `terminal.bell` | 铃声 |
| `hookEvent` | 观察型 Hook 信封（`HookEvent`：`id/seq/name/version/emitted_at_ms/plugin_id/session_id/profile_id/data`；含 `hook.dropped`、`terminal.output`） |
| `syncStatus` | 配置同步状态变化（阶段、计数、冲突、错误与 `password_configured` 布尔值；绝不含秘密） |
| `core.shutdown` | Core 即将退出（`system.shutdown` 或进程退出信号触发优雅退出时广播） |

`<1.0.0` 阶段不做向后/向前兼容，协议、事件与错误码按当前版本契约直接全量替换（见 `docs/10 §3`）：IPC 帧与事件严格解码，不存在宽松解码或未知事件保留映射；SDK 错误码为当前版本封闭集合，未知错误码按结构化 `internal_error`（`details.wire_code` 保留原文）拒绝。SDK 完整操作/事件覆盖与不暴露理由见 `docs/10 §4.4`。

### 5.5 并发与背压

- 每个客户端连接有独立的有界 outbound channel。

- 慢客户端只丢旧 delta，不阻塞终端 actor。

- RPC 超时、取消、断线均有明确错误。

- 写操作使用 revision 乐观锁，防止 GUI 覆盖外部文件修改。

- 所有秘密字段使用 `SecretString`，`Debug` 必须脱敏。

### 5.6 通信与性能：JSON IPC 为主 + 可选共享内存数据面（默认关闭）

**不做二进制 IPC 协议。** 当前默认全部流量走现有 JSON IPC；先做低风险 P0 优化并建立指标，只有当测量证明 IPC 传输/拷贝仍是瓶颈时，才为终端高吞吐输出启用**可选的共享内存数据面**，且始终保留 JSON IPC 回退路径。

职责划分（共享内存启用后仍适用）：

| 通道 | 传输 | 承载内容 |
| --- | --- | --- |
| 控制面（始终必需） | 现有本地 IPC（named pipe / Unix socket），长度前缀 UTF-8 JSON | `system.*`、`profile.*`、`session.open/list/close/focus/input/resize`、`command.run`、`session.subscribe` 握手、`session.snapshot` 请求、状态/Profile 事件、MCP/审计等非终端数据与低频交互；**默认情况下终端 delta/snapshot 也走此通道** |
| 数据面（可选加速） | 共享内存 ring buffer（Core 写、客户端只读） | 仅在 benchmark 达标/触发条件满足后承载终端高吞吐输出：`TerminalDelta` / `TerminalSnapshot` 等 UTF-8 JSON/文本负载（沿用现有 DTO，不引入新的二进制协议） |

#### P0 优先优化（先做这些，保持 JSON IPC 不变）

1. **按会话/可见订阅过滤**：只给当前可见/活跃会话推 delta；后台标签不推，切回时用 `session.snapshot` 同步。
2. **只发必要数据**：仅脏行、仅可见视口（滚动历史按需/分页）；`snapshot` 分块，避免全量滚回历史。
3. **有界最新态队列与背压**：每客户端有界队列；队列满时丢弃中间 delta，只保留脏行标记/最新态，标记 `needs_resync`，下一周期请求 snapshot；绝不阻塞 Actor。
4. **GUI 后台解码 + 按帧合并渲染**：IPC 读/JSON 反序列化在后台线程；UI 线程按刷新周期合并多个 delta，只重绘脏行，不逐 delta 重绘。
5. **指标与压测**：记录 IPC 字节/帧数、delta 合并率、序列化/反序列化耗时、队列丢弃/resync 次数、GUI 帧耗时 p95、RSS；用大输出/多会话/长历史场景验证。

##### P0 落地状态（2026-12-24）

- **可见会话过滤**：客户端在接收 delta 前通过 `session.setVisible` 声明可见/活跃会话集合（GUI 在活动标签/终端切换时发送，CLI/MCP/SDK 在订阅/附着时声明）；Core 每客户端 outbox 只推已声明可见会话的 `terminalDelta`，后台标签不排队；切回时 GUI 自动 `session.snapshot` 补齐。隐藏会话 100 个 delta 入队数为 0。
- **只发脏行/可见视口 + 分块 snapshot**：`terminal-model` 只发送 damaged 行/列、snapshot 仅可见视口；新增 `session.snapshotSlice`（`start_row`/`max_rows`）分页响应与 `TerminalSnapshotSlice`/`SnapshotAssembler`（所有分片共享 seq，尺寸/行序校验，变更时重启）；80×24 整屏 snapshot 3092 B，8 行分片单帧最大 1155 B。
- **有界最新态队列与背压**：`ClientOutbox` 默认容量 32；溢出丢弃中间 delta 并按会话折叠为单个 `terminal.resync` 标记（附 `latestSeq`），写循环永不阻塞 Session Actor/事件广播；客户端收到 `terminal.resync` 后请求 snapshot 恢复。压测 100 个 delta 拥堵 → 100 dropped/coalesced、1 个 resync 标记。
- **GUI 后台解码 + 按帧合并**：IPC 读帧/JSON 解码已在独立 Tokio worker 线程；UI 线程新增 `FrameCoalescer`（8 ms 刷新周期前缘节流：距离上次 flush ≥8ms 立即 apply/notify，否则合并到周期结束，避免固定 8ms 延迟），`TerminalGrid` 按 `row_versions` 只重建脏行（`frame_build_stats`），`TerminalElement` 按行版本+样式 epoch 缓存 shaped 行并记录 prepaint+paint 耗时 p95。100k 行滚动模拟（4 delta/帧）：25k 帧、p95 0.97 ms（进程内模型帧构建，非真实 GPU 光栅化）、有效 1312 fps、合并率 0.75；真实 GUI 实测 `TerminalElement` prepaint+paint p50 由 9.20ms 降至 0.92ms。
- **指标**：`system.metrics` + `rabby daemon metrics` 输出帧数/字节、序列化/反序列化耗时、delta 发送/丢弃/合并、resync、snapshot 分片、连接客户端数与进程 RSS（无会话内容/秘密）；另提供热路径滚动分位（`encode_p{50,95,99}_us`、`decode_p{50,95,99}_us`，1024 样本窗口）、每客户端 delta 队列深度/峰值（`outbox_delta_queue_{depth,max}`）与 SHM 回退按原因分解（`shm_fallback_{too_large,full}`）；实测典型 2 脏行 × 80 列 delta 387 B，debug 下 JSON 编/解码平均约 22/23 µs、p95 约 34/38 µs；进程 RSS 约 9.9 MiB。
- **滚动缓冲内存**：`terminal-model` 按每会话 12 MiB 预算封顶有效历史行数（80 列 10000 请求 → 6144 行）；GUI 本地滚动缓冲同样以 12 MiB 估算字节预算封顶（`TerminalGrid::MAX_HISTORY_BYTES`，按 `draw_line_bytes` 估算，与 Core `MAX_SCROLLBACK_BYTES` 对齐；`terminal.scrollback_lines` 继续限制行数上限，超限先淘汰最旧行）；`session.history` 响应按行增量序列化长度截取最新后缀并置 `truncated`，GUI 替换历史前先释放旧滚动缓冲（PERF-06）；1M 行持续输出 RSS 稳定（warm/end 均 18.9 MiB，单会话增量 14.2 MiB ≤ 16 MiB，额外 800k 行增长 0.0 MiB）。
- **压测脚本**：`bash scripts/perf/run-ipc-p0.sh`（上述三项 ignore 测试 + 断言门槛）；`run-core-e2e.sh` 增加 `daemon metrics` 检查；Core 集成测试 `p0_visibility_filter_snapshot_resync_slices_and_metrics` 覆盖真实 IPC 过滤/分片/resync/指标。

- **输入延迟优化（2026-12-24 第二轮实测）**：依据真实基准定位到瓶颈（非 JSON IPC：`session.input` RPC p50 0.23ms；而是 Actor 固定 20ms tick 合并等待 + GUI 每帧全量重新 shaping/绘制每行 glyph + 固定 8ms 合并定时器 + 输入 ACK 触发多余重绘）。措施：① Session Actor 低延迟自适应 flush（空闲后首块立即发，突发 2ms 空闲/20ms 上限）；② GUI `TerminalElement` 按 `row_versions`+样式 epoch 缓存已 shaping 行（prepaint 0.5ms）；③ Frame coalescer 前缘节流（距上次 flush ≥8ms 时立即应用，否则剩余时间合并；`frame_pipeline::flush_delay` 单测）；④ 输入/ACK 不再触发无变化重绘（`Pending::SessionInput`/`Ignore` 的 `Response::Ok` 静默、输入本地不发 `cx.notify`）；⑤ dev 构建对 GPUI 渲染热路径（`gpui-pre*`/`gpui-kit`/`gpui-base`/`rabby-gui`）`opt-level=2`，避免 debug 未优化 glyph 绘制主导延迟。实测（debug 二进制，`scripts/perf/run-input-latency.sh`）：
  - Core+PTY+JSON IPC `ll` 逐键（30 次）：首键→首字可见 p50 0.43ms / p95 14.99ms，首键→全部可见 p50 14.91ms / p95 30.80ms（优化前统一约 31.8ms p50；剩余主要为 ConPTY/cmd 回显批处理延迟）；`session.input` RPC p50 0.23ms。
  - 真实 GUI 窗口（SendInput `ll`，20 次，JSON 数据面）：GUI 内 input→首字绘制 p50 3.42ms，input→全部绘制 p50 23.23ms；优化前的探针实测 p50 分别为 50.90ms / 80.75ms；脚本感知首键→首字可见 p50 1.13ms，首键→全部可见 p50 21.46ms（优化前脚本粗时钟 p50 61.15/92.98ms；脚本 `GetSystemTimePreciseAsFileTime` 与 GUI 探针时钟噪声约 ±2ms，paint 为 GPUI prepaint+paint 完成，GPU present 未计入）；`TerminalElement` prepaint+paint p50 由 9.20ms 降至 0.92ms。GUI 共享内存数据面同条件 p50：首字 1.41ms / 全部 20.54ms（与 JSON 差异在噪声内）。

- **共享内存数据面（可选，默认不启用；已实现并实测）**：按上述门槛完成了 Windows 优先的可选 ring/bounded queue 实现（`crates/ipc/src/data_plane.rs` + Core `--data-plane shm`/`RABBY_DATA_PLANE=shm` + GUI 自动 opt-in），默认仍全部走 JSON IPC。实测大数据量（1200 行约 99.6 KB 一次输出，3 次中位数）：JSON 模式 IPC 100,394 B / 31 delta / 70.0ms；SHM 模式 IPC 3,383 B（仅小通知）+ 共享内存负载 111,408 B / 35 帧 / 80.1ms（wall time 差异在噪声内，瓶颈在 PTY/Actor/渲染，不在 IPC 拷贝/JSON 体积）。因此**默认保持 JSON IPC**；共享内存适合后续多窗口/高吞吐/流式历史场景下作为可选加速（可将 IPC 传输字节降低约 97%），不改变控制面协议且失败自动回退（见下）。

#### 共享内存数据面（可选加速：实现与启用方式）

启用条件：仅当需要把高吞吐终端输出从 IPC 管道负载中移走，或需要验证/压测可选传输路径时启用；默认关闭，所有客户端行为与正确性不依赖它。

- **启用方式**：Core 启动加 `--data-plane shm`（或环境变量 `RABBY_DATA_PLANE=shm` / `1`），`system.hello` 能力列表才包含 `session.dataplane.shm`；GUI 检测到该能力后对可见会话自动发送 `dataPlaneAttach`（失败静默回退 JSON）。CLI/MCP 不 opt-in，继续 JSON IPC。可用 `rabby daemon metrics` 查看 `shm_frames_sent`/`shm_bytes_sent`/`shm_fallbacks`；对比脚本 `bash scripts/perf/run-input-latency.sh`（含 `-CoreDataPlane shm`）。
- **传输契约**：控制面仍是长度前缀 JSON IPC；新增 `Request::DataPlaneAttach/DataPlaneDetach`、`Response::DataPlane(DataPlaneInfo{segment_name,slot_count,slot_size,version})`；数据面每段为 32 槽 × 64 KiB 的有界 SPSC ring（Windows `Local\rabby-shm-<pid>-<nanos>-<n>`，owner-only DACL `D:P(A;;GA;;;OW)`；非 Windows 编译为 `Unsupported` 桩）。每槽携带 `seq` + 长度 + UTF-8 JSON `TerminalDelta` 负载（不引入新二进制协议）。
- **小通知与顺序**：Core 先发布负载到 ring，再经现有 IPC 发送极小 `terminalDeltaShm {session_id, seq}` 事件（about 100 B），payload 不经管道；Attach 响应先入 outbox 再激活 writer，避免通知早于客户端打开映射。
- **背压与回退**：writer 不覆盖未读槽（`seq > read_seq + slot_count` 即满）；ring 满/负载超过单槽/读取 gap 时移除 writer 并发送 `terminalResync`，客户端请求 snapshot 恢复，后续 delta 自动回退 JSON IPC（`shm_fallbacks` 计数）；Detach 后立即恢复 JSON。读取方在 worker 线程解码 payload，不阻塞 UI。
- **安全与生命周期**：仅本机同用户映射（owner-only DACL，命名不可预测）；校验 magic/version/布局与槽 tag；段随连接断开/Detach 释放（最后一个句柄关闭即销毁）；不包含秘密/会话内容以外的数据；Attach 需会话存在且 Core 启用数据面。
- **输入路径不变**：键盘/`session.input`/`command.run` 仍走 JSON IPC 单一入口与审计；不引入输入共享内存。
- **可观测性**：`CoreMetrics` 新增 `shm_frames_sent`/`shm_bytes_sent`/`shm_fallbacks`（默认 0）与按原因分解的 `shm_fallback_too_large`/`shm_fallback_full`；`scripts/perf/run-input-latency.sh` 输出 JSON vs SHM 的 IPC 字节/共享内存负载/耗时对比。

### 5.7 会话身份、显示名与分组

- **不可变 `session_id`**：所有 RPC/CLI/MCP/SDK 定位都用 `session_id`（用户不编辑）。新会话 ID 为 `s-<启动命名空间>-<进程内递增计数>`（启动命名空间来自 Core 进程启动时间 + PID，跨 Core 重启不复用、同一进程内也不碰撞）；`runtime.restore` 恢复的会话复用持久化的旧 `session_id`（旧进程已不存在，且按 ID 持久化的状态/引用可延续；已存在时跳过恢复）。
- **显示名 `display_name`**：允许重复；统一解析优先级为 **显式别名 `alias` > Profile `name` > Profile `id`**。`SessionInfo` 携带解析后的 `display_name` 与显式 `alias`（`None` 表示自动）；OSC 标题仅经 Terminal Actor/Core 作为 `terminal.titleChanged` 观察事件发出，不覆盖 `display_name`/标签名（cmd.exe/powershell.exe 控制台路径不会替换 Profile 名称）。Profile 改名时刷新该 Profile 下未设别名会话的默认名并广播 `session.renamed`。显式改名经 `session.rename`，清除别名后回退 Profile 名。GUI 标签/重命名弹窗（双击标签或 F2，复用共享 `Dialog`；空输入清除别名）与 CLI/MCP 输出均消费同一 `display_name`；标签 tooltip 保持 `{name} · {type}`（状态栏身份块仅显示状态点 + 状态文案）；CLI/MCP 输出包含 `display_name`/`alias`，定位仍只用 `session_id`。
- **分组**：第一阶段复用 Profile 分组（`Profile.group` + `global.profiles.groups`），不新增会话级分组覆盖；`Profile.group` 必须引用存在的普通分组（`group_unknown`），禁止虚拟组 `__builtin__`/`__sshconfig__`（`group_virtual`）；分组 id/name/parent 校验见 docs/03 §5；Profile id 采用统一字符规则且不可变。
- **会话级状态持久化**：每会话日志录制状态由 Core 持久化在 `runtime-state.json` 的 `PersistedSession.recording` 并随恢复重新应用（按不可变 `session_id`，同名会话互不串扰）。底部命令栏展开状态、一次性输入区状态与输入高度按终端 Profile 记忆在 quick-commands Profile（`ui.expanded_profiles` / `ui.send_input_expanded_profiles` / `ui.input_heights`），已打开会话即时同步。

## 6. Profile 与 Session 的关系

  ```text
  Profile Registry（配置、可编辑、可版本化）
          │ create(session template)
          ▼
  Session Supervisor（运行事实、可重连、可关闭）
          │
          ▼
  Terminal Actor + Transport Adapter
  ```

- 修改 Profile 不会自动杀死正在运行的 Session。

- `runtime.restart_on_profile_change` 决定：`none` / `new-sessions-only` / `restart` / `prompt`。

- `restart` 只用于明确安全的场景，并保留输出快照。

- Session 的 `profile_revision` 必须记录，用于审计和排错。

## 7. Workspace 归谁管

- **统一数据布局（docs/09 §4）**：Core / CLI / GUI / MCP Server 共用 `crates/paths`（`rabby-paths`）解析唯一 `<data-root>/{profiles,logs,state,plugins}`：`RABBY_DATA_DIR` 覆盖 > 显式便携 `<安装根>/data`（`.portable` 标记或 `RABBY_PORTABLE=1` 且安装根可写；只读自动回退）> 每用户数据目录（Windows `%APPDATA%\rabby`；安装版与开发/测试二进制默认均使用用户目录）。不读取/不迁移旧版 `~/.config/rabby` 数据。GUI 打开配置文件夹与新建 Profile 写入均使用同一 `rabby_paths::profiles_dir()`，插件私有数据使用 `rabby_paths::plugin_data_dir(id)`，不得各自硬编码路径。

- Core 只关心 Session，不关心 GUI 标签排列。

- Workspace 布局（标签顺序、底部 dock 高度/显隐、恢复策略）属于 GUI 的本地运行状态，其**持久化配置统一落在 `global.yaml` 的 `workspace` 段**（遵循 P1：一切配置皆 Profile），由 GUI 读写、Core 不解释其语义。不引入独立的 `workspace profile` 或 `kind: workspace`；`global.yaml` 即唯一布局配置来源。GUI 无侧栏，旧 `sidebar_*` 字段已从 `workspace` schema 移除，配置出现时按未知字段拒绝。

- GUI 将当前打开的 Profile 列表按标签顺序记录在 `global.yaml` 的 `workspace.open_profiles`；重启 GUI 时：
  - 若 Core 仍在运行且会话仍存在，直接附着现有 Session（不重复打开）；
  - 若 Core 已重启/会话不存在，则按 `open_profiles` 重新 `session.open` 重连恢复；`open_profiles` 为空时回退到 `workspace.default_profile`（未配置则回退到检测到的具体本地 Shell / 首个终端 Profile）。
  - 焦点与未保存草稿仍属于纯运行时状态，不写回 Profile；是否恢复布局几何由 `workspace.restore_layout` 决定。GUI 在 `restore_layout: false` 时保留 `app.*`、`default_profile`、`open_profiles` 等设置但以默认底栏几何启动（不套用上次保存的尺寸/隐藏状态），用户调整后仍写回 `global.yaml`。
- 会话级 `runtime.restore`（Core 默认状态目录 `<data-root>/state`，`--state-dir`/`RABBY_STATE_DIR` 可覆盖；启动参数 `--restore-sessions` 显式开启恢复）恢复 Profile 允许的 Session 元数据，并复用持久化的 `session_id`、显式 `alias` 与 `recording` 状态（见 §5.7）；恢复按有界并发（最多 4 个）执行；**WSL 会话不在启动恢复中打开**（不调用 `wsl.exe`/不等待发行版，记为跳过并记录需手动重连，由用户显式 `session.reconnect`/重新连接），确保 WSL 慢或挂起不阻塞启动；GUI 打开后通过 `session.list` 看到恢复出的 Session，并按终端 Profile 的 quick-commands Profile `ui` 偏好恢复底部命令栏展开状态。**scrollback 内容恢复**（`runtime.restore.include_scrollback`/`max_scrollback_mb`）为 opt-in：
  - Core 只在优雅退出时把 `runtime.restore.enabled` 且 `include_scrollback: true` 的会话渲染为**纯文本**（不含扩展样式、不重放控制序列），按 `max_scrollback_mb`（0 视为默认 16 MiB，硬上限 16 MiB）截断，写入 `runtime-state.json` 的会话条目 `scrollback` 字段；崩溃退出仅恢复元数据；不写日志、不包含 keychain/secret 解析值（终端显示内容由用户自行评估敏感性）。
  - 恢复时 Core 重新打开 Session 并把持久化文本回注到该 Session 终端历史（终端的可见网格随后由新连接输出覆盖/追加）；`Closed`、未启用 `restore` 或未开启 `include_scrollback` 的 Profile 不回注。
  - 协议新增 `session.history`（能力 `session.history`，返回 `TerminalHistory`：仅视口上方的历史行 + 完整样式表，`max_lines` 默认 0 表示全部，超过 IPC 单帧上限时保留最新行并置 `truncated`），可见网格仍由 `session.snapshot` 提供。GUI 按配置的 `terminal.scrollback_lines`（Profile 显式覆盖优先于全局，默认 10000）设置本地 scrollback 行数容量，并叠加单会话 12 MiB 估算字节预算（`TerminalGrid::MAX_HISTORY_BYTES`，与 Core `MAX_SCROLLBACK_BYTES` 对齐，超限先淘汰最旧行）；收到 snapshot 后若本地滚动历史为空则以 `max_lines: 0` 拉取 Core 完整历史填充本地 scrollback，并在 reconnect/resize 的 snapshot 替换时保留本地历史（`TerminalGrid::take_history`/`set_history`）；输出期间本地按 delta 增量捕获，用户向上滚动时若期间有新输出则以 `history.seq` 对齐刷新 Core 完整历史（grid seq 一致时整段替换、落后时挂起等待 delta 追平），避免快速输出跨多屏时丢失历史行；GUI 在 Core 声明 `session.history` 能力时拉取，未声明则不请求。

- 若未来需要多客户端共享布局，再评估跨客户端同步方案；MVP 不做。

## 8. 安全边界

- IPC 仅本机、同用户、权限受限。

- Profile 中禁止明文密码/token；只允许 `secret://`。密钥只存系统原生密钥库（Windows Credential Manager / macOS Keychain / Linux Secret Service），由 `crates/secrets` 的 `SecretStore` 经单一专用阻塞线程串行访问；mock/非持久化后端被自检拒绝（`BackendUnavailable`），禁止明文文件回退（见 `docs/03` §14）。

- 自定义 SVG 图标（`icon: custom:<name>`）只能由 Core 从该 Profile 所在目录的 `icons/<name>.svg` 读取并做路径/大小/内容安全校验后，经 `ProfileDocument.icon_svg` 下发；GUI 不直接读取任意文件，缺失/非法时回退默认图标（见 `docs/03` §4、`docs/07` §2.6）。主题外观与图标颜色只来自 `kind: theme` 的 `tokens`/`icons` 调色板与 Profile 显式 `icon_color`。

- 配置同步（docs/14）：只同步用户 Profile 目录直属 YAML；含非 `secret://` 明文秘密的文件阻止整次同步（错误只含文件名/指针）；冲突不覆盖任一方；WebDAV 密码仅存 OS 钥匙串并在内存中用于 Basic Auth，明文密码被 Profile 校验与同步引擎共同拒绝，`SyncSetPassword` 请求在 `Debug` 中脱敏。

- SSH known_hosts 默认 `strict` 或 `accept-new`，不允许静默接受变更。

- MCP 默认不自动执行高影响 Tool；按 Profile 配置审批策略。

- 日志不记录输入秘密、完整环境变量或敏感命令参数；日志记录/轮转与正则高亮规则见 `08-logging.md`（日志高亮是展示层叠加，不修改终端模型内容）。会话日志写盘/轮转/保留是 Core 原生功能（`rabby_logging::SessionLogSink` 直接由 `apps/core/src/rpc.rs` 持有）；会话录制支持状态栏实时开关（原生 `session.logging` RPC）、`global.logging.sessions.feature_enabled` 功能总开关与 `global.logging.sessions.enabled` 持久化默认开启标志；实时录制复用同一安全日志目录且默认不记录输入；任何日志/错误/界面都不得出现 keychain/密码/passphrase/`secret://` 解析值/MCP Token。

- 子进程清理：Windows 使用 Job Object，Unix 使用进程组与父进程死亡信号。

- 插件（docs/10 §6）：分 `kind: external`（独立进程，经 `plugin.hello` 绑定身份 + 权限校验，或 Host stdio 动作协议）与 `kind: wasm`（单个 `.wasm` 模块，在 Core 内嵌 Wasmtime 沙箱中执行，无 UI 贡献，零 host 导入）。日志录制与底部命令栏为 Core/GUI 原生内置功能，不再是插件。审计 `source` 由适配器固定：GUI/CLI/MCP/SDK 分别为 `gui`/`cli`/`mcp`/`sdk`，外部插件固定 `source=plugin` 且由 Core 强制；Manifest/`global.yaml` 授权默认拒绝（默认禁用），`secret`/`keychain` 等能力硬拒绝；声明式贡献仅下发数据，GUI 不加载插件 UI/DOM 代码；外部/WASM 插件崩溃/超时/越界只影响自身状态，不阻塞 Core/终端。`ClientSource::Plugin`/`Sdk` 由握手/适配器固定，不可伪造，插件连接的 `session.input` 来源由 Core 强制为 `plugin`。

## 9. 可参考架构

- [Zed Remote Development](https://zed.dev/docs/remote-development)：本地 UI + 远端 headless server + 多路复用连接，验证“UI 与运行后端分离”。

- [WezTerm mux](https://github.com/wezterm/wezterm/tree/main/mux)：会话、窗口、标签与客户端/服务器复用，验证 Terminal Session 抽象。

- [GPUI 官方文档](https://github.com/zed-industries/gpui)：Entity、Context、异步任务、测试与平台后端。

- [interprocess](https://github.com/kotauskas/interprocess)：跨平台 local socket，Unix Domain Socket / Windows Named Pipe。

## 10. 必须通过的架构验证

1. GUI 退出时默认通过 `system.shutdown` 优雅关闭 Core（会话/日志/状态收尾后 daemon 退出）；`app.exit_daemon_on_gui_close: false` 时 GUI 退出后 SSH Session 继续运行，重新打开 GUI 可恢复输出。

1. CLI 与 GUI 同时看到同一个 Session，并都能输入。

1. 慢 GUI 不拖慢终端输出；恢复后能通过 snapshot 对齐。

1. Profile 外部修改与 GUI 保存冲突时，不会静默覆盖。

1. Core 重启后客户端收到明确错误并重新握手。

1. MCP Server 崩溃不影响终端 Session。

1. Windows 上 Core 崩溃后无残留 PTY 子进程。
