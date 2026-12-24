# 架构与核心契约（Architecture / Spec）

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

- Profile Registry 与 revision 管理。

- Session 创建、关闭、重连、输入、resize、快照、事件流。

- Terminal Model 与滚动缓冲区。

- 快速命令参数展开与执行路由。

- `global.mcp_server` 配置的校验与读取下发（认证 Token 引用、工具权限配置）；MCP Tool 调用统一经 `session.input` / `command.run` 路由并记录来源 `mcp` 审计。

- 秘密引用解析（只把秘密注入连接层/认证校验，不返回给 GUI/CLI/MCP）。

- 结构化日志、指标与审计（时间戳与轮转、日志分类与脱敏规则见 [13-logging.md](13-logging.md)）。

- 单实例锁、IPC 权限、优雅退出。

Core **不做**：

- GPU 绘制、窗口、焦点、快捷键。

- 直接访问 GPUI Entity。

- 持有 GUI 的本地布局。

- 直接实现 MCP 协议/传输（由独立 `apps/mcp-server` 薄客户端实现）。

- 不做 MCP Client，不连接第三方 MCP Server。

### 2.2 GUI

GPUI 进程，负责：

- 启动时直接连接 Core；若 Core 未运行则自动拉起（detached、单实例锁、等 socket 就绪），已运行则直连；GUI 关闭不停止 Core/Session。
- **不维护/展示 Core 状态**：顶栏、状态栏、设置中都不显示 Core 在线/版本/重连状态；若 Core 拉起或连接失败，弹出错误对话框并退出 GUI（不进入离线主界面）。

- 会话标签、侧栏、底部命令栏（悬浮卡片）与会话状态栏（侧栏与底部命令栏支持拖拽调整大小；状态栏显示活动会话连接状态/重新连接/录制开关/IO 统计）；水平/垂直分屏暂缓。

- Profile 编辑器。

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

- `core status`。

- `profile list/validate/show/save/watch`。

- `secret set/delete/status`。

- `session open/list/close/input/resize/snapshot/wait/stream`。

- `attach <session|profile>`：无 GUI 的实时终端交互流（可选，人用）。

- `mcp --profile <id>`：以 stdio MCP Server 运行并自动打开指定 Profile（复用 `mcp-server` 库；**不启动 Core**，Core 未运行返回 `core_unavailable`）。

- 自动启动 Core：普通 CLI 命令与 GUI 启动/连接时，若 Core 未运行则拉起 detached Core（单实例锁 + 等待 socket 就绪）后连接；已运行则直连。MCP Server 与 CLI `mcp` 模式不参与 Core 启动。

- `command run`。

- 统一输出 JSON 与结构化错误 `{code, message}`；与 MCP 共用共享操作层（§2.5），不自研参数校验/等待/快照逻辑。

### 2.4 MCP Server

独立进程 `apps/mcp-server`（`rmcp` Server），负责：

- 以 **MCP Server** 身份向外部 Agent 提供 Tools：stdio（默认，含 `terminal mcp --profile <id>` CLI 集成入口）与 Streamable HTTP。

- **不启动 Core**：Core 未运行时返回 `core_unavailable` 并提示通过 GUI/CLI 启动；Core 自动拉起只由 GUI 与普通 CLI 命令负责（共享操作层提供启动能力，但 MCP 模式禁用）。

- 初始化与 IPC 连接由共享操作层统一实现（CLI 与 MCP 共用），但 Core 启动策略按调用方区分。

- 通过共享操作层（§2.5）调用 Core，不直接读盘、不绕过 Core；CLI 与 MCP 的参数、行为、错误码完全一致。

- HTTP 传输必须 Bearer Token 认证（`secret://` 引用）；默认仅绑定 `127.0.0.1`。

- 工具级权限：默认允许全部读写工具；可通过 `global.mcp_server.permissions` 配置 allow/deny；**密钥读取类能力永远硬禁止**（即使配置开启也不存在）。

- 所有输入工具固定 `source=mcp`；结构化日志不含秘密。

- 进程崩溃/退出不影响 Core 与 Session；不是 MCP Client，不连接外部 MCP Server，也不提供 MCP 管理面板。

详细契约见 [08-mcp-server.md](08-mcp-server.md)。

### 2.5 共享操作层（`crates/core-client`）

为避免 CLI、MCP Server 各自拼参数导致行为漂移，抽出一层共享操作层：

- 定义 canonical operation 目录：`system.status`、`profile.*`、`session.*`、`command.run`。

- 统一参数校验、`target` 解析、结果 DTO、错误 `{code, message}`、`session.wait` 轮询与 snapshot 文本化、超时/重试规则。

- 持有/管理 IPC 连接；适配器只负责协议转换：
  - CLI：argv → operation；
  - MCP Server：tool call → operation；
  - 两者固定各自的 `source`（`cli` / `mcp`），不接受调用方伪造。

- GUI 可继续使用 `ipc` + `protocol`（或复用 core-client 的只读/操作封装），但不得依赖适配器 crate。

- 同一操作的行为一致性由共享代码与契约测试保证，不在各客户端重复实现。

## 3. Crate 分层建议

  ```text
  apps/
    core/              # daemon 入口
    gui/               # GPUI 入口
    cli/               # clap 入口（共享操作层适配器）
    mcp-server/        # MCP Server 入口（rmcp Server，共享操作层适配器）

  crates/
    protocol/          # IPC DTO、RPC、事件、版本、能力协商
    ipc/               # interprocess 封装、帧编解码、连接管理
    core-client/       # 共享操作层：CLI/MCP 共用的参数校验、操作、错误、结果
    profile/           # Profile 模型、Schema、解析、继承、校验
    profile-store/     # 文件发现、watch、原子保存、revision
    session/           # Session Supervisor、状态机、重连
    terminal-model/    # alacritty_terminal / vte 封装
    terminal-render/   # GPUI 自定义 Element：网格、字形、背景、选区
    terminal-input/    # 键盘、鼠标、粘贴到 ANSI 字节序列
    adapter-pty/       # portable-pty
    adapter-ssh/       # russh
    adapter-wsl/       # wsl.exe + ConPTY
    adapter-serial/    # tokio-serial
    adapter-telnet/    # 受控 Tokio TCP / telnet 协议子集
    mcp-server/        # rmcp Server 封装（工具/传输/认证，不含业务语义）
    secrets/           # keyring + secret://
    theme/             # 语义 Token、主题解析、ANSI 调色板
    ui-kit/            # 应用组件：TabBar、ProfileList、QuickBar 等
    observability/     # tracing、指标、审计
  ```

> 注：仓库中旧 `crates/mcp` / `apps/mcp-client` 为历史 MCP Client 产物，已废弃，待清理；新能力一律通过 `apps/mcp-server` + `crates/mcp-server` + `crates/core-client` 实现。

### 3.1 依赖方向

- `protocol` 不依赖 Tokio、GPUI 或任何适配器。

- `profile` 不依赖 GUI。

- `session` 依赖 `profile`、`protocol` 和适配器 trait，不依赖具体 SSH/PTY 实现。

- `cli` 与 `mcp-server` 依赖 `core-client`、`protocol`、`ipc`（MCP Server 额外依赖 `rmcp`/`secrets` 用于传输认证），不依赖具体适配器或 Core 内部模块。

- `gui` 可以依赖 `ui-kit`、`theme`、`protocol`、`ipc`（可选复用 core-client），但不能依赖 `adapter-*`。

- `core` 是组合根，负责装配所有适配器。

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
| 会话重连（手动） | GUI/CLI/MCP → Core → Transport | 用户点击“重新连接” / `session.reconnect` / `session_reconnect` | 同一 session id/actor 内重建传输连接，保留终端模型、滚动历史与 `seq`；适用于 Local/SSH/WSL/Serial/Telnet；并发/重复请求合并为一次尝试；失败进入 `Failed` 并可再次重试；重连/失败错误不含秘密 |

本地 PTY 与 WSL 没有自动传输重连：进程退出进入 `Disconnected`（不再直接销毁会话），可由 `session.reconnect` 手动重建（保留历史）；`runtime.reconnect` 仅控制 SSH/Serial/Telnet 的自动退避。GUI/CLI 与 Core 之间的客户端重连仍走 `last_seq` + snapshot 路径，不得重建本地 Shell。

### 4.2 Terminal Actor

每个 Session 一个 actor：

- 拥有 `Term<Vec<u8>>` 或同等 terminal model。

- 从适配器读取字节块，调用 `vte::Processor` / `alacritty_terminal`。

- 接收 GUI 输入并写入适配器。

- 处理 resize、resync、关闭、取消。

- 输出有界滚动历史与事件序号。

如果 `alacritty_terminal` 的类型不能安全跨线程共享，采用 **一线程一会话**，通过 `tokio::sync::mpsc` 与 Core Supervisor 通信。不要用全局大锁包住所有终端。

### 4.3 输出流

- 原始字节先进入 terminal parser。

- parser 产生可见网格变化后，actor 生成 `TerminalDelta`。

- 16–32ms 合并一次 delta。

- 每个事件带 `session_id`、`seq`、`revision`。`seq` 为单调递增的 `u64`（实际不可达溢出；一旦回绕则强制 snapshot 重置），不复用、不跳号。

- GUI 保存 `last_seq`；重连时请求 `last_seq + 1` 之后的事件。

- 环形缓冲区只保留最近 N 个事件；超出时 GUI 请求完整 snapshot。

- **snapshot 与 delta 的原子衔接**：snapshot 携带其对应的 `seq`（记为 `S`），并包含该时刻完整可见网格与滚动历史。GUI 应用 snapshot 后把 `last_seq` 置为 `S`，只接受 `seq > S` 的 delta；Core 在 `S` 之后发出的 delta 与 snapshot 共用同一 actor 串行队列，保证不丢、不重、不出现网格撕裂。详见 IPC 版本 ADR。

## 5. IPC 协议

### 5.1 传输

- Unix：`tokio::net::UnixStream`，socket 位于用户运行目录，权限 `0600`。

- Windows：命名管道，使用 owner-only DACL。

- 跨平台封装：`interprocess` 的 local socket API。

- 单实例：文件锁或 OS 级锁，避免两个 Core 同时绑定。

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
| `system.hello` | 协议版本、能力、客户端信息 |
| `system.status` | Core 状态、版本、运行时间 |
| `profile.list` | Profile 摘要列表 |
| `profile.read` | 原始文本、revision、来源 |
| `profile.validate` | 语法、Schema、语义诊断 |
| `profile.save` | 乐观锁保存，返回新 revision |
| `profile.watch` | 订阅 Profile 变更 |
| `session.open` | 按 Profile 创建 Session（成功后自动成为聚焦会话） |
| `session.list` | 会话列表与状态 |
| `session.close` | 关闭会话（关闭聚焦会话时自动回退到剩余会话） |
| `session.focus` | 设置/查询 Core 当前聚焦（active）会话 |
| `session.input` | 写入输入字节（GUI 键盘、CLI、MCP/Agent 共用此单一入口） |
| `session.resize` | 修改 rows/cols/pixel size |
| `session.subscribe` | 订阅终端 delta 与状态事件 |
| `session.snapshot` | 请求可见网格与滚动历史 |
| `session.reconnect` | 同会话原地重连（保留 session id/输出/滚动历史；Local/SSH/WSL/Serial/Telnet；重复请求合并；失败可重试） |
| `session.stats` | 查询会话输入/输出/控制/带外计数（不含内容或秘密） |
| `session.logging` | 查询或实时开关会话日志录制（安全日志目录；不记录秘密/默认不记录输入） |
| `command.run` | 按 Profile 展开快速命令模板并写入 Session（Agent 自动化主入口） |

**Agent 输入契约**：大模型 Agent 不经过 GUI 自由输入框，而是通过外部 MCP Host 连接本产品的 **MCP Server**（或脚本直接使用 CLI）调用 Core 的 `session.input` / `command.run`。CLI 与 MCP Server 共用 `core-client` 共享操作层，因此：

- 同一 canonical operation 在 CLI 与 MCP 上参数名（snake_case）、类型、默认值、校验、结果结构与错误码完全一致；CLI flag 仅做 kebab-case 映射。

- `source` 由适配器固定填写（CLI=`cli`、MCP=`mcp`、GUI=`gui`），不接受外部伪造，保证审计可信。

- 输入统一经 Core 的会话路由、权限校验与审计日志，GUI 不持有自由命令草稿。

- `command.run` 按 `04-profile-spec.md` §9 做参数校验与目标 Shell 转义；`session.input` 写入原始字节，调用方负责编码。

- 所有输入携带 `session_id` 与目标（`active` / `all-splits` / 指定 ID）。Core 维护当前聚焦会话：新打开会话自动聚焦；`session.focus` 可设置/查询；`target=active`（以及 MCP/CLI 省略 `session_id` 时）路由到聚焦会话；关闭聚焦会话自动回退到剩余已连接/存在会话；最后关闭后焦点清空。GUI 活动标签切换时同步 Core 焦点，CLI `session focus`/`session list` 与 MCP `session_focus`/`session_list` 共用同一状态。

- MCP Tool 权限（allow/deny/default、密钥硬禁止）与 HTTP Token 认证见 `08-mcp-server.md`。

### 5.4 事件

| 事件 | 说明 |
| --- | --- |
| `profile.changed` | Profile 新增、修改、删除、revision 变化 |
| `profile.diagnostics` | 校验结果 |
| `session.created` | 会话创建 |
| `session.stateChanged` | 状态机迁移 |
| `terminal.delta` | 终端网格增量 |
| `terminal.titleChanged` | OSC 标题变化 |
| `terminal.bell` | 铃声 |
| `core.shutdown` | Core 即将退出 |

### 5.5 并发与背压

- 每个客户端连接有独立的有界 outbound channel。

- 慢客户端只丢旧 delta，不阻塞终端 actor。

- RPC 超时、取消、断线均有明确错误。

- 写操作使用 revision 乐观锁，防止 GUI 覆盖外部文件修改。

- 所有秘密字段使用 `SecretString`，`Debug` 必须脱敏。

### 5.6 通信与性能：JSON IPC 为主 + 可选共享内存数据面（benchmark 门槛后）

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

- **可见会话过滤**：`session.setVisible` 请求（`Request::SessionSetVisible`）由 GUI 在活动标签/编辑器切换时发送；Core 每客户端 outbox 只推可见会话的 `terminalDelta`，后台标签不排队；切回时 GUI 自动 `session.snapshot` 补齐。未声明可见性的旧客户端（CLI/MCP）保持兼容，仍接收全部 delta。隐藏会话 100 个 delta 入队数为 0。
- **只发脏行/可见视口 + 分块 snapshot**：`terminal-model` 只发送 damaged 行/列、snapshot 仅可见视口；新增 `session.snapshotSlice`（`start_row`/`max_rows`）分页响应与 `TerminalSnapshotSlice`/`SnapshotAssembler`（所有分片共享 seq，尺寸/行序校验，变更时重启）；80×24 整屏 snapshot 3092 B，8 行分片单帧最大 1155 B。
- **有界最新态队列与背压**：`ClientOutbox` 默认容量 32；溢出丢弃中间 delta 并按会话折叠为单个 `terminal.resync` 标记（附 `latestSeq`），写循环永不阻塞 Session Actor/事件广播；客户端收到 `terminal.resync` 后请求 snapshot 恢复。压测 100 个 delta 拥堵 → 100 dropped/coalesced、1 个 resync 标记。
- **GUI 后台解码 + 按帧合并**：IPC 读帧/JSON 解码已在独立 Tokio worker 线程；UI 线程新增 `FrameCoalescer`（8 ms 刷新周期，同一会话多个 delta 合并为一次 apply/notify），`TerminalGrid` 按 `row_versions` 只重建脏行（`frame_build_stats`），`TerminalElement` 记录 prepaint+paint 耗时 p95。100k 行滚动模拟（4 delta/帧）：25k 帧、p95 0.97 ms（debug，进程内模型帧构建，非真实 GPU 光栅化）、有效 1312 fps、合并率 0.75。
- **指标**：`system.metrics` + `dotterm core metrics` 输出帧数/字节、序列化/反序列化耗时、delta 发送/丢弃/合并、resync、snapshot 分片、连接客户端数与进程 RSS（无会话内容/秘密）；实测典型 2 脏行 × 80 列 delta 387 B，debug 下 JSON 编/解码平均约 22/23 µs、p95 约 34/38 µs；进程 RSS 约 9.9 MiB。
- **滚动缓冲内存**：`terminal-model` 按每会话 12 MiB 预算封顶有效历史行数（80 列 10000 请求 → 6144 行）；1M 行持续输出 RSS 稳定（warm/end 均 18.9 MiB，单会话增量 14.2 MiB ≤ 16 MiB，额外 800k 行增长 0.0 MiB）。
- **压测脚本**：`bash scripts/perf/run-ipc-p0.sh`（上述三项 ignore 测试 + 断言门槛）；`run-core-e2e.sh` 增加 `core metrics` 检查；Core 集成测试 `p0_visibility_filter_snapshot_resync_slices_and_metrics` 覆盖真实 IPC 过滤/分片/resync/指标。
- **共享内存数据面结论（默认不启用）**：P0 后 debug 构建下 JSON IPC 单 delta 仅 387 B、编解码约 22 µs/帧，100k 行滚动模型帧 p95 < 1 ms，队列无阻塞；未观察到 IPC 复制/JSON 体积成为瓶颈，且真实 GUI GPU 光栅化尚未在桌面实机验收，因此**不实现共享内存数据面**。若后续真实 GPU/桌面验收显示 p95 不达标且定位在传输/拷贝，或出现流式全历史/多窗口高吞吐需求，再按上述可选 transport 设计启用（保留 JSON IPC 回退）。

#### 共享内存数据面（可选加速，按指标触发）

只有满足以下任一条件才值得启用：P0 优化后 IPC 复制/排队或 JSON 体积仍是主要瓶颈；需要连续流式发送完整滚动历史/原始日志；多窗口/多高刷会话并排导致的传输量超出本地 IPC 预算；p95 帧耗时/延迟验收不达标且定位到传输层。

设计要点（作为可选 transport，藏于统一传输抽象之后）：

- **不新造二进制协议**：共享内存 ring 中帧负载仍使用现有 UTF-8 JSON DTO（或纯 UTF-8 文本块），仅替换传输层，避免 socket 拷贝/排队；未来即使优化负载编码，也属于数据面内部，不影响 JSON IPC 控制面。

- **按需挂载**：客户端在 `session.subscribe` 握手中由 Core 分配该客户端-会话的共享内存段，JSON 响应返回段名、大小、版本与初始 seq；客户端只读映射；失败/不支持共享内存的客户端（如 CLI、其他工具）自动回退纯 JSON IPC 的 delta/snapshot，**正确性不依赖共享内存**。

- **小通知**：数据写入共享内存后，仅通过极小的控制通知（IPC 事件或平台事件句柄/信号量）告知有新帧/seq 推进；帧数据本身不经过管道。

- **Ring 与背压（最新态优先）**：
  - 每段是有界 ring（按会话/客户端隔离），帧带 seq 与长度；写满覆盖最旧未读帧并置 `overflow`/`gap` 标记，绝不阻塞 Actor。
  - 读取方发现 gap/overflow 时经 JSON IPC 请求 snapshot（仅可见视口/分块），写入共享内存或走 JSON 回退；恢复后按 seq 消费。
  - 只给可见/活跃会话建数据流；后台标签暂停。

- **安全与生命周期**：仅本机同用户可访问（Windows 命名对象 per-user ACL / Unix 0600，命名不可预测）；段随订阅/会话关闭或 Core 崩溃清理；校验 magic/version/pid 防陈旧段；共享内存不含秘密。

- **输入路径**：键盘/`session.input`/`command.run` 等低带宽输入始终走 JSON IPC 与 Core 单一入口（保留审计与权限）；超大粘贴可后续分块，暂不引入输入共享内存。

- **可观测性**：记录 shm 帧数/字节、IPC 控制消息数、ring 溢出/回退 JSON/重连次数、序列化耗时与 GUI 帧耗时，作为性能验收指标（见 §8 性能与 `docs/11`）。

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

- Core 只关心 Session，不关心 GUI 标签排列。

- Workspace 布局（标签顺序、分屏、侧栏宽度、面板宽度、恢复策略）属于 GUI 的本地运行状态，其**持久化配置统一落在 `global.yaml` 的 `workspace` 段**（遵循 P1：一切配置皆 Profile），由 GUI 读写、Core 不解释其语义。不引入独立的 `workspace profile` 或 `kind: workspace`；`global.yaml` 即唯一布局配置来源。

- GUI 将当前打开的 Profile 列表按标签顺序记录在 `global.yaml` 的 `workspace.open_profiles`；重启 GUI 时：
  - 若 Core 仍在运行且会话仍存在，直接附着现有 Session（不重复打开）；
  - 若 Core 已重启/会话不存在，则按 `open_profiles` 重新 `session.open` 重连恢复；`open_profiles` 为空时回退到 `workspace.default_profile`（未配置则 `local-default`/首个终端 Profile）。
  - 焦点与未保存草稿仍属于纯运行时状态，不写回 Profile；是否恢复布局几何由 `workspace.restore_layout` 决定。GUI 在 `restore_layout: false` 时保留 `app.*`、`default_profile`、`open_profiles` 等设置但以默认侧栏/底栏几何启动（不套用上次保存的尺寸/隐藏状态），用户调整后仍写回 `global.yaml`。
- 会话级 `runtime.restore`（Core `--state-dir`/`--restore-sessions`）只恢复 Profile 允许的 Session 元数据；GUI 打开后通过 `session.list` 看到恢复出的 Session。**scrollback 内容恢复**（`runtime.restore.include_scrollback`/`max_scrollback_mb`）按 ADR-0010 属阶段 3，当前不持久化/不回注历史内容；需要时再定义独立的 scrollback 快照格式与回注协议。

- 若未来需要多客户端共享布局，再评估跨客户端同步方案；MVP 不做。

## 8. 安全边界

- IPC 仅本机、同用户、权限受限。

- Profile 中禁止明文密码/token；只允许 `secret://`。

- SSH known_hosts 默认 `strict` 或 `accept-new`，不允许静默接受变更。

- MCP 默认不自动执行高影响 Tool；按 Profile 配置审批策略。

- 日志不记录输入秘密、完整环境变量或敏感命令参数；日志记录/轮转与正则高亮规则见 `13-logging.md`（日志高亮是展示层叠加，不修改终端模型内容）。会话录制支持状态栏实时开关与 `global.logging.sessions.enabled` 持久化默认开启标志；实时录制复用同一安全日志目录且默认不记录输入；任何日志/错误/界面都不得出现 keychain/密码/passphrase/`secret://` 解析值/MCP Token。

- 子进程清理：Windows 使用 Job Object，Unix 使用进程组与父进程死亡信号。

## 9. 可参考架构

- [Zed Remote Development](https://zed.dev/docs/remote-development)：本地 UI + 远端 headless server + 多路复用连接，验证“UI 与运行后端分离”。

- [WezTerm mux](https://github.com/wezterm/wezterm/tree/main/mux)：会话、窗口、标签与客户端/服务器复用，验证 Terminal Session 抽象。

- [GPUI 官方文档](https://github.com/zed-industries/gpui)：Entity、Context、异步任务、测试与平台后端。

- [interprocess](https://github.com/kotauskas/interprocess)：跨平台 local socket，Unix Domain Socket / Windows Named Pipe。

## 10. 必须通过的架构验证

1. GUI 退出后 SSH Session 继续运行，重新打开 GUI 可恢复输出。

1. CLI 与 GUI 同时看到同一个 Session，并都能输入。

1. 慢 GUI 不拖慢终端输出；恢复后能通过 snapshot 对齐。

1. Profile 外部修改与 GUI 保存冲突时，不会静默覆盖。

1. Core 重启后客户端收到明确错误并重新握手。

1. MCP Server 崩溃不影响终端 Session。

1. Windows 上 Core 崩溃后无残留 PTY 子进程。
