---
id: 10-plugin-sdk
title: "SDK、插件与 Hook"
summary: "外部 SDK 覆盖、外部进程与 Core 内嵌 WASM 插件、权限审计与 Hook"
type: spec
status: current
order: 10
updated: 2026-12-30
related: [02-architecture, 01-product-principles, 03-profile-spec, 06-mcp-server, 08-logging]
---

# SDK、插件与 Hook

## 1. 目标与非目标

### 1.1 目标

- 提供稳定的 **外部 SDK**（Rust crate `rabby-sdk`），让外部程序、脚本化工具与插件通过 Core 操作会话、Profile、命令和事件。
- 支持 **两类可安装插件**：`kind: external` 为独立外部进程（声明式贡献、经 `rabby-sdk` 连接 Core）；`kind: wasm` 为单个 `.wasm` 模块，在 Core 内嵌 Wasmtime 沙箱运行（仅后端动作，无 UI 贡献）。日志录制与底部命令栏是 Core/GUI 原生内置功能，不再是插件。
- 支持 **Hook / 事件订阅**：Core 在关键生命周期事件发生时向插件推送事件，插件可通过 SDK 调用 Core 响应。
- 固定**单一协议版本、严格握手与事件/错误模型、权限与审计边界**、插件身份与 `source` 分离；`<1.0.0` 阶段不做跨版本兼容（见 §3）。

### 1.2 非目标（v1 不做）

- 不做任意第三方动态库插件（不加载任意 `.dll`/`.so` 到 Core/GUI）。WASM 插件以 `wasm32-wasip1` 编译的独立模块在 Core 内嵌 Wasmtime 沙箱运行，零 host 导入、无 UI 能力；GUI/CLI 不嵌入 WASM 运行时。
- 不做任意 Lua/JS/Rhai 脚本注入 Core（脚本必须隔离在独立进程）。
- 不做插件市场、在线安装商店、云同步。
- 不改变“Core 是唯一事实来源、GUI/CLI/MCP 是薄客户端、YAML 配置是控制面”的架构。
- 不改变秘密边界：keychain 值、SSH 密码/passphrase、MCP Token、`secret://` 解析结果永远不进入 SDK、插件、Hook 载荷、日志、错误或界面。
- SDK 不允许绕过 Core 直接读写 PTY、终端模型、SSH 连接或 Profile 文件。

## 2. 分层架构

```text
External program / Script / MCP Host / GUI
                │
                ▼
        rabby-sdk (stable facade)
   client / operations / events / plugin / hooks / plugin_runtime
                │
                ▼
        crates/core-client (shared operation layer)
  参数校验 / target / DTO / 错误码 / 权限 / 超时
                │
                ▼
        Core daemon (唯一事实来源)
  Profile Registry / Session Supervisor / Event Bus / Hook Dispatcher
        │                    │
        │                    ├── WASM 运行时（Wasmtime 内嵌 Core：kind: wasm 模块）
        │                    └── Plugin Host（kind: external 外部进程生命周期管理）
        └── IPC server（本地同用户权限）
```

- **公共 SDK（`rabby-sdk`）**：唯一对外承诺语义稳定的 API 层，隐藏 wire protocol 细节（`crates/sdk`）；`plugin_runtime` 供外部插件进程快速接入 Host 协议；`rabby-wasm-plugin-sdk`（`crates/wasm-plugin-sdk`）提供 WASM 插件的 `no_std` ABI SDK。
- **共享操作层（`core-client`）**：CLI / MCP / SDK / GUI 的统一行为来源；SDK 仅依赖 `rabby-core-client` + `rabby-protocol`（不依赖 `apps/*`、GPUI、适配器）。
- **插件身份与 `source` 分离**：审计 `source` 由适配器固定——GUI/CLI/MCP/SDK 分别以 `gui`/`cli`/`mcp`/`sdk` 来源执行，只有外部插件进程使用 `source=plugin`（Core 强制固定，不可伪造）。WASM 插件在 Core 内执行，动作经 `plugin.action` 路由并记录审计，无 IPC 插件身份。
- **外部 vs WASM**：`kind: external` 为独立进程，通过 SDK 连接 Core，可声明声明式贡献；`kind: wasm` 为单个 `.wasm` 模块，在 Core 内嵌 Wasmtime 运行（Core-only，无 UI 贡献）。`kind: builtin` 已移除，磁盘目录声明会被拒绝；原内置 logging / command-bar 已改为 Core/GUI 原生功能，`plugins.entries.com.rabby.builtin.*` 只是普通配置条目，不匹配任何已发现插件。
- **传输**：`crates/protocol` + `crates/ipc`（长度前缀 UTF-8 JSON、本地 named pipe / Unix socket）继续作为控制面；不引入二进制协议替代控制面，SHM 数据面为可选加速（`docs/02 §5.6`）。

## 3. 当前版本契约（核心）

`AGENTS.md §1` 禁兼容总则优先于本节：产品版本 `<1.0.0`（当前 `0.x`）期间**不做任何向后/向前兼容**——不保证新旧 SDK、新旧 Core、不同 `protocol_version` 或不同 Manifest 版本之间互通，不保留 deprecated 字段/方法/事件，也不维护旧/新组合兼容矩阵。破坏性变更直接全量替换协议、客户端、插件 Manifest 与测试夹具，并同步更新所有客户端与文档；达到 `1.0.0` 后再评估兼容策略。

### 3.1 三层版本标识（当前版本）

| 层面 | 标识 | 当前契约 |
| --- | --- | --- |
| SDK 公共 API | `rabby-sdk` SemVer（当前 `0.x`） | `<1.0.0` 前允许直接破坏性变更；不承诺跨版本编译/行为兼容 |
| Wire Protocol | `protocol_version`（当前 `2`）+ `capabilities: Vec<String>` | 单一协议版本；`system.hello` 校验 `protocol_version`，不匹配直接拒绝；无兼容增量矩阵 |
| 插件 Manifest | `schema_version`（当前 `1`）+ `api_version`（当前字符串 `"1"`） | `schema_version`、`api_version`、`kind`、`targets` 必填；`api_version` 仅接受字符串且主版本必须匹配；贡献键仅接受 canonical 名称 |

- **唯一握手**：客户端发送 `system.hello { client_name, client_source, protocol_version }`；Core 校验版本（不匹配返回结构化错误 `unsupported_protocol_version`）并返回 `Hello { protocol_version, capabilities }`。不存在独立的 `system.negotiate` 握手或旧 `system.hello` 线格式路径。
- **能力检查**：`capabilities` 仅表示**当前版本** Core 的运行时能力（如 `sdk.source`、`session.background`、`session.subscribe`、`session.visible`、`session.logging` 等）；客户端/插件在调用对应操作前检查能力，缺失返回 `unsupported_capability` 且不发送请求。能力列表不是跨版本兼容协商。
- **严格解码与错误模型**：IPC 帧与事件统一严格解码，不存在宽松解码或 `Event::Unknown` 保留映射；SDK `Event` 为当前版本封闭枚举（本地 `Event::Lagged` 除外）。错误码为当前版本封闭集合（见 §9）；SDK 收到未知错误码按结构化 `internal_error` 处理并在 `details.wire_code` 保留原始字符串，不保留为未知错误变体。
- **无弃用保留期**：字段/方法/事件/错误码需要改动或移除时直接替换/删除，全部客户端与测试同步修改；不维持 deprecated 保留 2 个 minor 版本、不保留旧别名。

### 3.2 Manifest 与插件契约（当前版本）

- `schema_version: 1` 必填；`api_version` 必填且只接受字符串（如 `"1"`，数字形式报 `plugin.manifest.api_version` error），主版本必须匹配当前 Core API 主版本。
- `kind` 必填且仅接受 `external` / `wasm`；缺失、`builtin` 或未知值报 `plugin.manifest.kind` error，插件无效。
- `targets` 必填列表；缺失/null 报 `plugin.manifest.targets` error。`wasm` 仅允许 `[core]`（声明非 core target 产生 warning 并忽略）；未知 target 产生 `plugin.manifest.unknown_target` warning 并忽略。
- `contributes` 只接受 canonical 键：`actions`、`toolbar`、`status_bar`、`command_bar`、`quick_commands`、`profiles`、`themes`、`icons`；不存在 `gui.status_bar` / `gui.command_bar` 等别名。
- 当前解析器对未知字段/未知贡献类型产生 warning 诊断并忽略该项；必需字段缺失、类型错误、非法权限（含 `secret`/`keychain`）等为 error，插件标记为无效。该行为是当前 schema 的解析诊断规则，不代表未来版本兼容承诺。

### 3.3 协议编码与 SDK API 约定

- 协议编码固定：长度前缀 `u32 LE` + UTF-8 JSON；方法/结果/事件名 camelCase，字段 snake_case，不混用命名风格。
- 错误统一为 `SdkError { code: ErrorCode, message, details?, retryable? }`；`code` 为当前版本封闭错误码集合（`ErrorCode` 实现严格反序列化，未知值失败）。
- 不把 `crates/protocol` 的内部枚举直接暴露为公共 API；SDK 定义自身 DTO 并做内部映射。
- 不暴露内部锁/线程/连接类型别名；连接生命周期由 `Client` 管理，事件订阅由独立 `Subscription` 管理。
- SDK 所有 API 默认不打印/记录输入输出与秘密；`Debug` 对敏感字段脱敏。

## 4. Rust SDK 公开面（目标形态）

crate：`crates/sdk`，包名 `rabby-sdk`，依赖 `rabby-core-client`、`rabby-protocol`（内部使用），不依赖 `apps/*`、GPUI 或具体适配器。

### 4.1 模块

| 模块 | 内容 |
| --- | --- |
| `client` | `Client`、`ClientOptions`、`RetryPolicy`、`Handshake`、`Cancellation`、连接/超时/单一版本握手与能力检查、`system()/profiles()/sessions()/commands()/plugins()/events()` |
| `ops` | `SystemOps` / `ProfileOps` / `SessionOps` / `CommandOps` 与会话选项；对应 canonical operation |
| `events` | `Events` / `EventFilter` / `Event` / `Subscription` / `SessionSubscription`、`next_timeout`、有界队列 `Lagged`、强类型 `Event::HookEvent` |
| `plugin` | 插件管理 `PluginOps`（`plugin.list`/`plugin.status`/`plugin.action`）、插件侧 `PluginClient`（固定 `source=plugin`、`plugin.hello` 绑定、`session.list/snapshot/snapshotSlice/read/input/logging`、`hooks.subscribe/unsubscribe`）、Manifest/状态/权限/贡献 DTO |
| `plugin_runtime` | 外部插件进程运行时：Host 逐行 JSON 协议 `serve/run_stdio`、`RuntimeHello`、`RuntimeAction`、`ActionReply` |
| `plugin_api` | 重导出 `rabby-plugin` 的 Target API：`CorePlugin`/`CoreExtensions`/`SessionLogProvider`、`GuiPlugin`/`GuiPluginRegistry`、`CliPlugin`/`CliPluginRegistry`、`PluginActionRequest`/`PluginActionOutcome`/`TargetError` |
| `hooks` | `HookEvent`、`HookFilter`、`HookDropped`、`TerminalOutputBatch`、`HooksSubscribed`（观察型 Hook，含 `hook.dropped` 与 `terminal.output` 类型化辅助） |
| `data_plane` | `DataPlaneSession`：可选共享内存数据面 `dataPlane.attach/detach`、`terminalDeltaShm` 读取、JSON `terminalDelta` 回退与 `terminalResync` 重同步错误 |
| `blocking` | `BlockingClient` 及 `Blocking*Ops`、`BlockingSubscription`、`BlockingPluginClient`、`BlockingDataPlaneSession`：驱动同一异步实现，语义/错误码/取消/重试不漂移 |
| `types` / `error` | 稳定 DTO、`SessionId`/`ProfileId`、`ErrorCode`/`SdkError` |

> 异步 `Client` 为主 API，阻塞门面已实现（可选特性，不改变主 API 稳定性）；`Debug` 对输入/终端内容/快照/事件标题/Hook 载荷等敏感字段脱敏；SDK 不提供任何 secret/keychain/MCP Token 读取或解析 API。

### 4.2 连接与操作示例（已实现 API）

```rust
use rabby_sdk::{Client, ClientOptions, Event, SessionOpenOptions, SessionState};

#[tokio::main]
async fn main() -> Result<(), rabby_sdk::SdkError> {
    // 默认不启动 Core；Core 不可用返回 core_unavailable（与 MCP 一致）。
    let client = Client::connect(ClientOptions::default()).await?;
    println!(
        "core {} protocol {}",
        client.handshake().core_version,
        client.handshake().protocol_version
    );

    // 来源固定为 sdk，不能由调用方伪造；background 不改变 Core 焦点/GUI 标签。
    let session = client
        .sessions()
        .open("dev-server", SessionOpenOptions::default().background(true))
        .await?;

    // 文本输入默认追加 CR（与 CLI/MCP 一致）；需要原始字节用 input_with + SessionInput::bytes。
    client.sessions().input(&session.session_id, "echo READY").await?;
    let snapshot = client.sessions().snapshot(&session.session_id).await?;
    println!("{}", snapshot.text);

    // 事件订阅（独立连接 + 有界队列，非阻塞 Core）
    let mut sub = client.events().subscribe_all().await?;
    while let Some(event) = sub.next().await {
        match event? {
            Event::SessionStateChanged { session_id, state }
                if session_id == session.session_id && state == SessionState::Closed =>
            {
                break;
            }
            Event::Lagged { dropped } => eprintln!("dropped {dropped} events; refreshing snapshot"),
            _ => {}
        }
    }
    Ok(())
}
```

操作面遵循“单一操作目录”原则，与 CLI/MCP 一致的语义包括：

- `system.hello` / `system.status` / `system.metrics`
- `profile.list/show/read/validate/save/watch`（不提供 secret 解析；Profile 内容只含 `secret://` 引用）
- `session.open/list/close/focus/reconnect/logging/stats/history/read/snapshot/snapshotSlice/input/resize/wait/subscribe`
- `session.setVisible`：通过 `events().subscribe_with_visible(filter, session_ids)`（或 `subscribe` 按 `filter.session_id` 自动设置）生效；该请求是**连接级**状态，单次请求连接上设置无意义，因此 SDK 不提供误导性的独立一次性方法。
- `dataPlane.attach/detach`：`sessions().attach_data_plane()` 返回 `DataPlaneSession`（`session.dataplane.shm` 能力门控；默认关闭，JSON IPC 始终是控制面与回退）。
- `command.run`
- `plugin.list/status/action`（常规 `sdk` 连接；`PluginAction` 结果含可选 `data`）；`plugin.hello` + 插件侧受限操作（含 `session.logging`）与 `hooks.subscribe/unsubscribe` 仅通过 `PluginClient`（固定 `source=plugin` 的持久连接；Core 要求该连接先 `system.hello{client_source:"plugin"}` 后立即 `plugin.hello`，随后按插件有效权限逐请求校验）。
- 后台非聚焦语义：会话操作默认接受显式 `session_id`；选项 `background(true)` 不改变 Core focused session、GUI 标签与焦点，且需要 `session.background` capability。
- 示例程序：
  - `crates/sdk/examples/quickstart.rs`（扩展后的全操作冒烟：`cargo run -p rabby-sdk --example quickstart -- <profile-id>`）；
  - `crates/sdk/examples/plugin_hooks.rs`（插件侧 `PluginClient` + 真实 `session.opened`/`session.closed` Hook + 插件管理/`session.read`：`cargo run -p rabby-sdk --example plugin_hooks -- <plugin-id> <manifest-sha256> <profile-id>`）。

### 4.3 错误、并发、取消与事件语义

- 错误结构：`SdkError { code: ErrorCode, message, details?, retryable? }`，序列化为 `{ code, message, details?, retryable }`；已知 code 与 CLI/MCP 一致（见 `docs/06 §5.4.5`），并覆盖插件/数据面/日志/配置类错误码（`plugin_*`、`plugin_disabled`、`plugin_action_unknown`、`plugin_action_failed`、`permission_denied`、`data_plane_unavailable`、`data_plane_error`、`session_log_error`、`builtin_read_only`、`extends_error`、`internal_error` 等，完整列表见 §9 错误码表与 `crates/sdk/src/error.rs`）；错误码为当前版本封闭集合（`ErrorCode::parse` 仅识别当前版本错误码），未知 code 映射为结构化 `internal_error` 并在 `details.wire_code` 保留原文；`details` 来自 `ClientError.extra`（如 `wait_timeout` 的 `session_id/text/timeout_ms`，`data_plane_error` 的 `reason/seq` 或 `reason=resync` 的 `session_id/latest_seq`）。`retryable` 仅表示瞬时传输类错误（`core_unavailable` / `ipc_timeout` / `ipc_error`），SDK 不会因此自动重试写操作。
- 连接策略：复用 `rabby-core-client::AsyncClient` 语义——每次操作建立独立 IPC 请求连接（与 MCP Server 一致，避免并发帧交错且可取消）；事件订阅/会话订阅/`profile.watch`/数据面/插件绑定使用独立长连接（`AsyncEventConnection`）。`ClientOptions` 提供 `socket`、`client_name`、`call_timeout`、`connect_timeout`、`event_queue_capacity`、`retry`、`auto_start_core`。`auto_start_core` 默认 `false`（不隐式拉起 Core，避免隐藏副作用；显式开启后采用与 CLI 相同的 `ensure_core_running`）。`PluginClient` 与 SDK 一样默认不拉起 Core。
- 能力门控：所有新增操作在发送前检查 `system.hello` 能力列表，缺失返回 `unsupported_capability { capability, required_by }` 且不发送请求（`session.background`、`session.focus`、`session.reconnect`、`session.subscribe`、`session.visible`、`session.stats`、`session.logging`、`session.history`、`session.read`、`session.snapshot.slice`、`profile.watch`、`plugins.manifest-v1`、`plugins.actions`、`plugins.wasm`、`plugins.action-data`、`hooks.subscribe`、`session.dataplane.shm` 等）；缺失时不发送请求，能力检查仅针对当前版本 Core。
- 取消与超时：单次请求超时由 `call_timeout` 控制（默认 60s，错误 `ipc_timeout`）。`SessionOps::wait_with(..., SessionWaitOptions::default().cancellation(token))` 通过 `Cancellation`（`Arc` 共享、可跨线程 `cancel()`）驱动协作取消，返回 `cancelled`，且不撤销已发送到终端的输入；其他操作通过丢弃 future 取消请求（写操作可能已被 Core 受理，调用方需自行重查/幂等处理）。事件读取提供 `Subscription::next_timeout(duration)`（超时返回 `Ok(None)`）与 `try_next()`；`PluginClient`/`DataPlaneSession` 的连接是请求/事件复用连接，事件读取不是帧中取消安全的，若要停止消费请丢弃客户端并重连。
- 重试：默认 `RetryPolicy` 禁用；仅幂等读（`system.*`、`profile.list/show/validate`、`session.list/snapshot/wait/stats/logging` 查询、`session.history/read/snapshotSlice`、`plugin.list/status`）与 `session.reconnect`、`Client::connect` 握手可选重试；写操作（`profile.save`、`session.open/close/focus/input/resize`、`session.logging` 开关、`command.run`、`plugin.action`）永不自动重试，避免重复输入/动作。
- 事件语义：`Event` 覆盖当前版本全部协议事件（含 `TerminalResync`、`TerminalDeltaShm`、`HookEvent`、`SyncStatus`、`CoreShutdown`）；IPC 统一严格解码，未知事件直接解码失败（SDK 无 `Event::Unknown` 变体），Core 关闭/断连映射为错误或 `CoreShutdown`；`EventFilter` 可按名称、session、profile 过滤，默认不包含高频终端输出（`include_terminal_output(false)` 同时排除 `TerminalDelta`/`TerminalDeltaShm` 与 `terminal.output` Hook）；`Subscription` 为有界队列，消费者落后时读取任务不阻塞 Core，丢弃事件并向消费者投递 `Event::Lagged { dropped }`（可重新订阅或取 snapshot 重同步）；Core 的 delta 溢出仍由 `Event::TerminalResync` 通知。
- 数据面：默认关闭。`attach_data_plane` 只在 Core 声明 `session.dataplane.shm` 时可用；成功后 `DataPlaneSession::next_delta()` 自动读取 `terminalDeltaShm { seq }` 对应的共享内存载荷，也接受 JSON `terminalDelta` 回退；`terminalResync` 返回 `data_plane_error`（`details.reason="resync"`）提示调用方取新快照；`read_delta` 的 `not_ready`/`gap`/`decode`/`detached` 均带结构化 details；`detach()` 后同连接恢复 JSON delta。共享内存名称不出现在 `Debug` 输出。
- 阻塞门面：`BlockingClient` / `BlockingPluginClient` 在私有 Tokio runtime（单 worker，保证后台事件任务持续读取）上调用同一异步方法，不复制任何校验/错误/重试逻辑；方法名与异步版一一对应（`next`/`next_timeout`/`try_next`、`BlockingSubscription`、`BlockingSessionSubscription`、`BlockingDataPlaneSession`）。
- 当前限制：拦截型 `before_*` Hook 未开放；产品不做 MCP Client，协议不提供 `mcp.invoke`/`mcp.status` 请求（SDK 无 MCP Client 入口）；所有客户端（GUI/CLI/MCP/SDK/插件连接）统一使用严格 IPC 解码。

### 4.4 Core 操作/事件覆盖矩阵

> 审计基线：`crates/protocol` 的 `Request`/`Response`/`Event` 与 `crates/core-client` 共享操作层。除下表“不暴露”项（均有硬性理由）外，SDK 均提供强类型入口；阻塞门面（`BlockingClient`/`BlockingPluginClient`）与异步版一一对应，不单列。

#### 4.4.1 请求/响应

| 协议请求 → 响应 | SDK 入口（异步） | 状态 | 门控/说明 |
| --- | --- | --- | --- |
| `system.hello` → `Hello` | `Client::connect` 握手、`SystemOps::hello()` | 已支持 | 唯一握手；固定 `source=sdk`；`PluginClient` 发送 hello 后立即 `plugin.hello` |
| `system.status` → `Status` | `SystemOps::status()` | 已支持 | 幂等读，可重试 |
| `system.metrics` → `Metrics` | `SystemOps::metrics()` | 已支持 | 含 `hook_*` 与 shm 指标；不含终端内容/秘密 |
| `profile.list` → `Profiles` | `profiles().list()` | 已支持 | 读，可重试 |
| `profile.read` → `Profile` | `profiles().read()`（返回 `ProfileDocument`） | 已支持 | 只含 `secret://` 引用；不解析秘密 |
| `profile.validate` → `Diagnostics` | `profiles().validate()` | 已支持 | 读，可重试 |
| `profile.save` → `Saved` | `profiles().save()` | 已支持 | 写，乐观锁，永不自动重试 |
| `profile.watch` → `Ok` + 事件 | `profiles().watch()` | 已支持 | 能力 `profile.watch`；独立连接 + `Subscription`，过滤 `profileChanged`/`profileDiagnostics` |
| `session.open` → `Session` | `sessions().open(profile, SessionOpenOptions)` | 已支持 | 写；`background(true)` 需 `session.background` |
| `session.list` → `Sessions` | `sessions().list()` | 已支持 | 读；`SessionListResult.focused_session_id` |
| `session.close` → `Ok` | `sessions().close()` | 已支持 | 写；`background` 可选 |
| `session.focus` → `SessionFocus` | `sessions().focus(Some/None)` | 已支持 | 能力 `session.focus`；查询 `None` 为读，设置写 |
| `session.input` → `Ok` | `sessions().input()/input_with()` | 已支持 | 写；`SessionInput::{text,raw_text,bytes,base64}`、`Target`、`background`；`source=sdk`（插件连接由 Core 强制 `plugin`） |
| `session.resize` → `Ok` | `sessions().resize()/resize_with()` | 已支持 | 写；像素尺寸可选 |
| `session.subscribe` → `Snapshot` + 事件 | `sessions().subscribe(session_id, last_seq)` | 已支持 | 能力 `session.subscribe`；返回初始 snapshot + 会话 `Subscription`；按需设置 `session.visible` |
| `session.snapshot` → `Snapshot` | `sessions().snapshot()/snapshot_with()` | 已支持 | 读；`SnapshotFormat::{Text,Json}` |
| `session.history` → `History` | `sessions().history()/history_with()` | 已支持 | 能力 `session.history`；`max_lines(0)` 表示全部滚动历史 |
| `session.reconnect` → `SessionReconnect` | `sessions().reconnect()` | 已支持 | 能力 `session.reconnect`；幂等读语义，可选重试 |
| `session.stats` → `SessionStats` | `sessions().stats()` | 已支持 | 能力 `session.stats`；读，可重试 |
| `session.logging` → `SessionLogging` | `sessions().logging()/set_logging()/logging_with()` | 已支持 | 能力 `session.logging`；查询为读（可重试），开关为写（不重试） |
| `session.snapshotSlice` → `SnapshotSlice` | `sessions().snapshot_slice()/snapshot_slice_with()` | 已支持 | 能力 `session.snapshot.slice`；读，可重试 |
| `session.setVisible` → `Ok` | `events().subscribe_with_visible(filter, ids)`；`subscribe` 自动按 `filter.session_id` 设置 | 已支持（连接级） | 能力 `session.visible`；不提供一次性独立方法（新连接上无效果） |
| `dataPlane.attach` → `DataPlane` | `sessions().attach_data_plane(session_id)` | 已支持 | 能力 `session.dataplane.shm`；返回 `DataPlaneSession` |
| `dataPlane.detach` → `Ok` | `DataPlaneSession::detach()` | 已支持 | 恢复 JSON delta |
| `command.run` → `CommandRun` | `commands().run()/run_with()` | 已支持 | 写；参数校验/转义复用共享层；`source=sdk` |
| `plugin.hello` → `PluginHello` | `PluginClient::connect(options, PluginIdentity)` | 已支持 | 仅 `ClientSource::Plugin` 持久连接；校验 digest/API 版本/启用状态；返回授权操作与事件 |
| `plugin.list` → `PluginList` | `plugins().list()`（`PluginOps`） | 已支持 | 能力 `plugins.manifest-v1`；读，可重试 |
| `plugin.status` → `PluginStatus` | `plugins().status(plugin_id)` | 已支持 | 同上；未知插件 `plugin_not_found` |
| `plugin.action` → `PluginAction` | `plugins().action()/action_with()` | 已支持 | 能力 `plugins.actions`；写，不重试；参数 Debug 脱敏 |
| `session.read` → `SessionRead` | `sessions().read()/read_with()`；`PluginClient::session_read()` | 已支持 | 能力 `session.read`；`max_lines`/`max_bytes` 经 `core-client` 校验并映射硬上限错误 |
| `hooks.subscribe` → `HooksSubscribed` | `PluginClient::hooks_subscribe(HookFilter)` | 已支持 | 仅绑定 `plugin.hello` 的连接；能力/授权 `hooks.subscribe`；事件名由 `HookFilter` 构造并复用共享参数校验 |
| `hooks.unsubscribe` → `Ok` | `PluginClient::hooks_unsubscribe()` | 已支持 | 写；断开连接时 Core 亦清理订阅 |

#### 4.4.2 事件

| 协议事件 | SDK `Event` 变体 / 入口 | 状态 | 说明 |
| --- | --- | --- | --- |
| `profileChanged` / `profileDiagnostics` | `Event::{ProfileChanged, ProfileDiagnostics}` | 已支持 | `events().subscribe*` 或 `profiles().watch()` |
| `sessionCreated` / `sessionStateChanged` | `Event::{SessionCreated, SessionStateChanged}` | 已支持 | `session_id()`/`profile_id()` 可查询；`SessionInfo` 含 `display_name`/`alias`/`recording` |
| `sessionRenamed` | `Event::SessionRenamed { session_id, display_name, alias }` | 已支持 | 显示名变化（显式别名/Profile 改名）；`session_id()` 可查询，定位仍用 `session_id` |
| `terminalDelta` | `Event::TerminalDelta(TerminalDelta)` | 已支持 | 高频；默认被 `EventFilter` 过滤；`Debug` 脱敏 |
| `terminalResync` | `Event::TerminalResync { session_id, latest_seq }` | 已支持 | 溢出/重同步通知；`DataPlaneSession::next_delta` 转为结构化 `data_plane_error` |
| `terminalTitleChanged` / `terminalBell` | `Event::{TerminalTitleChanged, TerminalBell}` | 已支持 | 标题仅作观察事件（不覆盖显示名）；`Debug` 只显示长度 |
| `terminalDeltaShm` | `Event::TerminalDeltaShm { session_id, seq }`；`DataPlaneSession::{next_event,next_delta,read_delta}` | 已支持 | 需 `session.dataplane.shm`；`next_delta` 自动读 SHM，失败可回退 JSON |
| `hookEvent` | `Event::HookEvent(HookEvent)`；`PluginClient::next_hook_event()` | 已支持 | 强类型 `HookEvent` + `HookFilter`；`hook.dropped`/`terminal.output` 类型化辅助；`Debug` 脱敏 |
| `syncStatus` | `Event::SyncStatus(SyncStatus)` | 已支持 | 配置同步阶段/计数/冲突/错误状态事件（不含秘密）；SDK 不提供同步请求封装 |
| `coreShutdown` | `Event::CoreShutdown` | 已支持 | 事件管线通知；`Subscription` 随后以 `ipc_error` 结束/由调用方重连 |
| （SDK 本地）队列溢出 | `Event::Lagged { dropped }` | 已支持 | 有界队列合并丢弃计数，不阻塞 Core |
| 非 Hook 事件穿越 Hook 过滤 | `EventFilter::matches` 同时匹配 `hookEvent` 线名与内部 Hook 名（如 `session.opened`） | 已支持 | `include_terminal_output(false)` 过滤 `terminal.output` |

#### 4.4.3 不暴露能力与硬性理由

| 能力 | 状态 | 理由 |
| --- | --- | --- |
| `secret://` 解析、keychain/keyring 读取、SSH 密码/passphrase、MCP HTTP Token 读取 | 永不暴露 | 安全红线（AGENTS §1、docs/10 §8）：协议无此能力，SDK/插件/Hook 不可经配置或权限开启；秘密永不进入日志/错误/Debug/事件 |
| 直接读写 PTY/终端模型/Profile 文件、直接访问 Core 内部状态 | 永不暴露 | SDK 是薄客户端，所有操作必须经 Core IPC；`ClientSource` 由 SDK/`PluginClient` 固定，外部不可伪造 |
| 以 `sdk` 连接调用 `plugin.hello`/`hooks.subscribe` 或插件管理越权 | 不暴露（由 Core 拒绝） | Core 要求插件身份绑定在 `plugin` 来源连接上；SDK 不提供伪造 `source` 的参数，插件连接也不暴露 Profile/生命周期/命令/插件管理 |
| `plugin` 连接调用 `session.open/close/input` 等 allowlist 外操作 | 不暴露（由 Core 拒绝） | 插件最小权限 allowlist（docs/10 §6.4.1）；`PluginClient` 只封装 `session.list/snapshot/snapshotSlice/read/input` 与 hooks |
| 配置同步管理请求 `sync.status`/`sync.run`/`sync.setPassword` | 不暴露给 SDK/插件（仅 GUI 经 Core IPC） | `sync.setPassword` 携带 WebDAV 明文密码（协议 `SecretInput` Debug 脱敏），属用户本地管理面；Core 对插件连接硬拒绝同步请求（能力 `sync.config`）；插件最小权限 allowlist 不含该能力 |
| MCP Client 请求 | 协议不提供 | 不暴露 | 产品不做 MCP Client，Core 无 MCP Client 运行时 |

## 5. 协议增量

当前版本协议能力登记（仅用于本版本运行时能力检查，不承诺跨版本兼容）：

| 能力 | 请求/事件 | 状态 | 说明 |
| --- | --- | --- | --- |
| `sdk.source` | `ClientSource` 增加 `Sdk` / `Plugin` | 已实现 | 来源由 SDK/Plugin Host 固定写入，审计不可伪造 |
| `session.background` | `SessionOpen` 等可选 `background: bool`（默认 false） | 已实现 | 与 CLI/MCP 后台模式共用 core-client 语义，不切换焦点/GUI；SDK 调用前校验该能力 |
| `session.focus` / `session.reconnect` / `session.subscribe` | 既有请求 | 已实现 | SDK 调用前按 capability 门控，并复用 core-client 语义 |
| `session.logging` / `session.stats` / `session.history` / `session.read` / `session.snapshot.slice` / `session.visible` | 既有请求（`session.read` 为 Phase 2 新增） | 已实现 | SDK 提供强类型读/写/查询与连接级可见会话设置（`subscribe_with_visible`） |
| `session.dataplane.shm` | `DataPlaneAttach` / `DataPlaneDetach` + `terminalDeltaShm` / `terminalResync` | 已实现 | 可选共享内存数据面，默认关闭；SDK `DataPlaneSession` 读取 SHM 并支持 JSON 回退 |
| `plugins.manifest-v1` | `PluginHello` / `PluginStatus` / `PluginList`（管理面 + 插件侧绑定） | 已实现 | 插件身份、manifest 摘要、权限与状态；SDK `PluginClient` 负责绑定与受限访问，`PluginOps` 负责管理 |
| `plugins.actions` | `PluginAction` → `PluginAction` 响应（含可选 `data`） | 已实现 | 外部调用插件声明式 action（有界超时/隔离）；SDK `plugins().action*()`，写操作不重试 |
| `plugins.wasm` / `plugins.action-data` | Core 内嵌 WASM 插件运行时、`PluginActionResult.data` | 已实现 | `kind: wasm` 在 Core 内 Wasmtime 沙箱执行（无 UI 贡献）；外部插件固定 `source=plugin` |
| `hooks.subscribe` | `HooksSubscribe` / `HooksUnsubscribe` + `Event::HookEvent` | 已实现 | 只读观察型 Hook；SDK `PluginClient` + `HookFilter` + 强类型 `HookEvent`/`HookDropped`/`TerminalOutputBatch` |
| `sync.config` | `sync.status` / `sync.run` / `sync.setPassword` + `Event::SyncStatus` | 已实现 | 配置同步管理面（见 [14-config-sync.md](14-config-sync.md)）；插件连接硬拒绝；GUI 经 Core IPC 调用，SDK 仅暴露 `syncStatus` 事件 |

> SDK 侧覆盖全部可安全暴露的请求/响应/事件及不暴露理由见 §4.4；插件/数据面能力均在发送前门控。

```json
{
  "event": "hookEvent",
  "data": {
    "id": "evt_01...",
    "seq": 42,
    "name": "session.state_changed",
    "version": 1,
    "emitted_at_ms": 1760000000000,
    "plugin_id": null,
    "session_id": "s-1",
    "profile_id": "dev-server",
    "data": { "state": "disconnected" }
  }
}
```

- `name` 使用点分命名空间，`version` 为当前事件 schema 版本（当前 `1`）。
- 已知事件在 SDK 中强类型化（如 `HookEvent`、`hook.dropped`、`terminal.output`）；IPC 严格解码，未知事件不会进入事件流。HTTP/日志/审计永不含 Hook 原始载荷。

## 6. 插件模型（外部进程与 Core 内嵌 WASM）

### 6.1 包布局与 Manifest

插件是独立目录/压缩包，由用户或后续 Plugin Host 管理：

```text
my-plugin/
  plugin.yaml
  bin/rabby-my-plugin(.exe)
  themes/                 # 可选：主题/图标资产
  README.md
```

`plugin.yaml` 示例（草案）：

```yaml
schema_version: 1
id: com.example.notifier
name: Desktop Notifier
version: 1.2.0
api_version: "1"            # 目标 rabby-sdk API 主版本
description: 会话断开时发送系统通知
kind: external              # 必填：external | wasm
targets: [core, gui, cli]   # 必填；wasm 仅 [core]

runtime:
  type: executable
  command: ["bin/rabby-my-plugin.exe"]
  args: []
  timeout_ms: 5000

permissions:
  operations:
    - session.list
    - session.snapshot
    - session.input
  events:
    - session.opened
    - session.closed
    - session.state_changed
  # 默认拒绝未声明操作；密钥读取永远硬禁止，不允许在权限中开启

contributes:
  quick_commands: []
  themes: []
  icons: []
  commands: []
```

多目标字段规则：

- `kind: external | wasm`（必填；缺失、未知值或已移除的 `builtin` 报 `plugin.manifest.kind` error，插件无效）。磁盘插件目录声明 `kind: builtin` 会被拒绝（防伪造内置插件）。
- `targets` 必填（缺失/null 报 `plugin.manifest.targets` error）；`wasm` 强制 `[core]`（声明非 core target 产生 `plugin.manifest.wasm_target` warning 并忽略）；未知 target 产生 `plugin.manifest.unknown_target` warning 并忽略。
- 贡献（`contributes`）：只接受 canonical 键 `actions`、`toolbar`、`status_bar`、`command_bar`、`quick_commands`、`profiles`、`themes`、`icons`（不存在 `gui.*` 别名；`status_bar` 支持 `slot: left|right`、`order: i32`、`kind: status|toggle|button`、`toggle` data 键）；`wasm` 插件**不支持任何 UI 贡献**（出现 toolbar/status_bar/command_bar/quick_commands/cli_commands/profiles/themes/icons 时产生 `plugin.manifest.wasm_ui_contribution` warning 并忽略，但后端 `actions` 不受影响）。
- `runtime`：`external` 为 `type: executable` + `command`、`args`、`timeout_ms`；`wasm` 为 `type: wasm` + `file`（默认 `plugin.wasm`）、`timeout_ms`（100..=60000）、`max_memory_bytes`（1..=64 MiB，默认 16 MiB）、`max_fuel`（默认 500,000,000）、可选 `sha256`。非法路径/越界限额/摘要格式分别报 `plugin.manifest.wasm_file`/`wasm_limit`/`wasm_sha256`。`wasm` 的 `timeout_ms`/`max_memory_bytes`/`max_fuel` 均可省略：未显式声明时取 `global.yaml` 的 `plugins.wasm` 默认值（`profile.semantic.plugin_wasm_limit` 校验 100–60000 / 1–64 MiB / 1000–10000000000），再回退内置默认；显式值始终优先。

规则：

- `schema_version: 1`、`api_version`（字符串如 `"1"`，主版本必须匹配）、`kind`、`targets` 必填；未知字段/未知贡献类型按当前 schema 产生 warning 诊断并忽略该项，必需字段缺失或非法产生 error 诊断。
- 插件权限最小化：未声明的 operation/event 一律拒绝；`secret` 相关能力永远不出现在权限模型。
- 插件只能通过 SDK 调 Core；插件尝试绕过 SDK 直连 Core 的 socket 仍按本地同用户信任边界处理（同用户进程可连 IPC），但审计来源与权限由 Core 校验；插件不得解析/读取 Profile 文件或 keychain 作为替代路径。

### 6.2 生命周期

1. 安装：把插件目录（含 `plugin.yaml` 与可执行入口或 `plugin.wasm`）放入 `<data-root>/plugins/`（设置 → 插件页的插件目录路径控件可直接打开；GUI 重新进入插件页时 Core `plugin.list` 会重新扫描目录），由 Core/CLI 发现并校验 Manifest（版本、权限、二进制/模块存在性）；
2. 启用：在用户配置（全局 Profile 的 `plugins.entries.<id>` 启用/权限覆盖）或设置 → 插件页开关中启用；
3. 启动：由后续 `Plugin Host`（独立进程或 CLI 管理）启动插件进程，传入 Core socket 与插件标识；插件通过 SDK 发送 `plugin.hello { plugin_id, manifest_digest, sdk_version, api_version }`；
4. 订阅：插件声明需要的 Hook 过滤；Core 校验权限后返回 granted capabilities；
5. 运行：插件接收事件、调用允许的操作；插件退出/崩溃不影响 Core 与终端会话；
6. 停止：先取消订阅/关闭连接，超时后由 Host 终止；Core 清理该插件订阅与授权。

插件崩溃恢复由 Host 做有限次退避重启；Hook 派发不等待插件响应，慢插件不会阻塞 Core 事件循环。

### 6.3 贡献类型（增量开放）

v1 先支持纯数据贡献，避免 UI 代码注入：

- **Profile 模板 / 快速命令**：生成 YAML 文本，由 Core 校验后再写入 Profile；
- **主题 / 图标包**：作为 `kind: theme` Profile 与图标资产被发现/注册（详见主题图标补全待办）；
- **命令动作**：通过 Core/CLI/GUI 调用的插件命令，输入参数经 JSON Schema 校验；
- **状态栏/菜单声明项**（后续）：仅声明文本/图标/触发命令，不执行任意 GUI 回调；具体 schema 以新增 `contributes` 版本管理。

### 6.4 精选插件能力面（2026-12-25 拍板）

参考 Tabby：Tabby 插件是进程内 Angular/Node 扩展，通过 `ToolbarButtonProvider` 注册工具栏按钮、`TerminalMiddleware` 拦截/修改终端输出，并可提供连接类型、设置页组件、主题与快捷键等；能力很强但直接依赖内部实现、权限无边界。Rabby 不照搬“全部暴露”，只提供**精选能力 + 声明式扩展点 + 权限门控**；插件始终是外部进程，只通过 SDK 调 Core。

v1 能力面（Manifest `permissions` / `contributes` 声明，未声明默认拒绝）：

| 能力 | 权限 / 贡献 | 行为与边界 |
| --- | --- | --- |
| 工具栏/动作注册 | `contributes.toolbar` + `contributes.actions`；权限 `ui.toolbar` / `actions.invoke` | 声明式按钮：`id`、`label`/`icon`、位置（会话工具栏更多菜单、顶栏菜单、命令面板）、触发动作 `id`；点击由 Core/Host 向插件进程投递 action 事件并等待有界超时，不允许任意 UI/DOM 回调 |
| 终端数据读取（只读） | 权限 `session.read`；复用 `session.snapshot` / `session.history` 并提供有界 `session.read`（尾部 N 行/字节、可选过滤） | `max_lines`/`max_bytes` 硬上限；不返回秘密；读取受权限与审计约束 |
| 终端输出订阅 | 权限 `terminal.output.subscribe`（默认关闭、显式授权） | 按合并窗口/速率上限批量投递 `terminal.output`；有界队列溢出发 `hook.dropped`，由插件按需 `session.read`/`snapshot` 补齐；不阻塞 Core/终端 I/O |
| 输入/写操作 | 权限 `session.input`（独立授权、审计） | 与 CLI/MCP 共用 `session.input` 语义；默认拒绝；不得由 Hook 隐式触发 |
| 观察型 Hook | 权限 `hooks.subscribe`；事件声明在 `permissions.events` | `session.opened/closed/state_changed/reconnected/focus_changed`、`command.run`、`profile.saved/changed`、`theme/workspace.updated`（按 schema 逐步开放）；只观察不等待、不修改结果；防循环、丢弃通知、at-most-once |
| 声明式数据贡献 | `contributes.quick_commands` / `profiles` / `themes` / `icons` / `status_bar` | 纯数据/YAML/SVG 资产；主题图标资产需安全校验（路径/大小/SVG 校验）；状态栏项仅文本/图标/触发命令，不执行任意 GUI 代码 |

v1 不开放（硬边界）：任意 GUI/DOM 渲染或进程内插件；密钥读取/keychain/secret 解析（永远硬禁止）；直接访问 PTY/终端模型/Profile 文件；拦截型 Hook（`before_*`）；连接适配器/协议扩展（后续单独 capability 与安全评审）。所有插件动作、读取与 Hook 投递记录来源 `plugin_id` 与审计摘要（不含载荷秘密）。

> 实现对应（2026-12-25）：上表权限列映射到实际 Manifest 字段——`session.read`/`session.input`/`hooks.subscribe` 写入 `permissions.operations`；`terminal.output` 与 `session.input` 的高频订阅写入 `permissions.events` 并由用户在 `global.yaml` 显式授权（默认关闭）；`contributes.toolbar`/`actions` 的声明本身即启用声明式按钮，点击动作由 Core 校验 `contributes.actions` 后投递给插件进程，没有额外的 `ui.toolbar`/`actions.invoke` 操作名；`contributes.status_bar`/`quick_commands`/`profiles`/`themes`/`icons` 为纯数据贡献。

### 6.4.1 v1 实际实现（2026-12-25）

**crate 与分层**：新增 `crates/plugin`（包名 `rabby-plugin`，只依赖 `rabby-protocol`/`rabby-profile`/tokio/serde 等，不依赖 Core/GUI/适配器），提供 Manifest 解析校验、权限模型、目录发现、`global.yaml` 配置补丁与外部进程 Host；Core 的 `apps/core/src/plugins.rs` 负责注册表、启动/停止、握手、动作调用与审计环；`apps/core/src/hooks.rs` 负责 Hook 分发、合并窗口、防循环与指标。

**目录发现**（`rabby_plugin::default_plugin_dirs`）：显式 `rabby-daemon --plugin-dir <DIR>` → 环境变量 `RABBY_PLUGIN_DIRS`（平台路径分隔符）→ 用户目录 `<data-root>/plugins`（crates/paths 解析，见 docs/09 §4）→ 安装目录 `<install-root>/plugins`。每个插件目录包含 `plugin.yaml`；也允许把 `plugin.yaml` 所在目录直接作为插件根。硬限制：最多 64 个插件、`plugin.yaml` ≤ 256 KiB、资产路径必须是插件目录内的相对路径（禁绝对路径/盘符/`..`/逃逸符号链接）；可执行入口必须存在；`profiles`/`themes` 资产 ≤ 1 MiB 且为合法 YAML；`icons` 资产 `.svg` ≤ 64 KiB 且通过 `rabby_profile::is_safe_svg`；数量/大小/路径/语法问题产生 `PluginDiagnostic` 而不是崩溃。

**Manifest 实际字段**（`schema_version: 1`、`api_version: "1"`、`kind`、`targets` 必填；未知字段/未知贡献类型按当前 schema 产生 warning 诊断并忽略，必需字段缺失/非法为 error 诊断）：

```yaml
schema_version: 1
api_version: "1"
kind: external
targets: [core, gui]
id: com.example.notifier          # 1–128 位小写 [a-z0-9._-]
name: Desktop Notifier
version: 1.2.0                    # MAJOR.MINOR.PATCH
description: 可选
runtime:
  type: executable                # 外部插件唯一类型；缺省按 executable
  command: ["bin/plugin.ps1"]     # command[0] 相对路径；支持 .exe/.cmd/.bat/.ps1/.sh（Windows 下 .ps1 经 powershell.exe -File，.cmd/.bat 经 cmd.exe /C）
  args: []
  timeout_ms: 5000                # 100..=60000，默认 5000
permissions:
  operations: [session.list, session.snapshot, session.read, session.input, hooks.subscribe]
  events: [session.opened, session.closed, session.state_changed, session.reconnected,
           session.focus_changed, session.input, terminal.output, command.run,
           profile.saved, profile.changed, theme.updated, workspace.updated]
contributes:
  actions:                        # 动作声明（供 toolbar/status_bar 引用）
    - { id: refresh, label: 刷新, description: 可选 }
  toolbar:
    - { id: refresh-btn, label: 刷新, icon: rotate, location: session_toolbar_more, action: refresh, tooltip: 可选 }
  status_bar:
    - { id: status, text: Ready, icon: terminal, action: refresh }
  quick_commands:
    - { id: tail-logs, name: 查看日志, command: "tail -f app.log" }
  profiles: [templates/hello-terminal.yaml]   # 相对 YAML 模板路径
  themes: []                                  # 相对 YAML 主题路径
  icons: [assets/hello.svg]                   # 相对安全 SVG 路径
```

- 贡献 `toolbar.location` 仅允许 `session_toolbar_more`（默认）/`top_bar_menu`/`command_palette`；未知位置/未知动作引用/重复 id 为 error 诊断（该贡献项被跳过）。
- 权限 allowlist 定义在 `crates/protocol`：`PLUGIN_OPERATIONS` / `PLUGIN_EVENTS` / `is_plugin_forbidden_permission`；任何含 `secret`/`keychain`/`keyring`/`credential`/`password`/`passphrase`/`vault`/`token` 的权限在 Manifest 产生 `plugin.manifest.forbidden_permission` **error**（插件不可启用），在 `global.yaml` 产生 `profile.semantic.plugin_forbidden_permission` **error**，且 `PermissionSet` 永远过滤掉，不可能通过配置开启。
- 示例插件：`examples/plugins/hello-plugin/`（含 `plugin.yaml`、PowerShell/POSIX 入口、Profile 模板与 SVG 图标，并有 `checked_in_example_plugin_is_valid` 测试）。

**启用与授权（Profile-first）**：放在用户 `global.yaml` 的 `plugins` 段（`docs/03` §5），默认关闭、默认拒绝；有效权限 = Manifest 声明 ∩ 用户显式授权：

```yaml
plugins:
  entries:
    com.example.notifier:
      enabled: true
      operations: [session.list, session.read, hooks.subscribe]
      events: [session.opened, session.state_changed]
```

`rabby plugin enable <id> [--operation OP]... [--event EVENT]...` / `rabby plugin disable <id>` 本地编辑用户 `<data-root>/profiles/global.yaml`（无用户文件时从内置 global 模板生成最小无注释 YAML；行级 patch 保留用户已有注释与其他段；未知/禁止权限返回 `invalid_argument`）；`rabby plugin validate <dir|plugin.yaml>` 本地校验；`rabby plugin list` 经 `core-client`（`BlockingClient`/`AsyncClient::plugin_list`）调用 Core `plugin.list`。Core watcher 检测到 `global` 变化后自动 `reload_plugins()` 启动/停止进程。

**外部进程 Host 协议**（`rabby_plugin::PluginProcess`，`apps/core` 托管）：独立子进程（Windows `CREATE_NO_WINDOW`），stdio 逐行 JSON；启动后 Host 发送 `{"type":"hello","plugin_id","manifest_digest","api_version","protocol_version":1,"socket"}`，插件须回复 `{"type":"ready","plugin_id":"<id>"}`；动作请求为 `{"type":"action","request_id","plugin_id","action_id","session_id","args"}`，插件回复 `{"type":"action_result","request_id","ok","message","data"?}`（`data` 可选 JSON，≤64 KiB）。约束：单插件串行处理（并发调用返回 `plugin_busy`）；动作超时按 `runtime.timeout_ms` 终止并重启；stdout 单行 ≤ 64 KiB（`BoundedLineReader`，超限视为协议错误并重启，内存有界）；非 JSON 行忽略；握手失败/崩溃有限次指数退避重启（默认 3 次、250ms 起、上限 5s），超过后置 `Failed` 等待显式重启；`stderr` 丢弃；插件崩溃/超时/恶意输出不影响 Core 与终端；Core 优雅退出时 `stop_all()` 终止全部插件进程。进程环境仅传 `RABBY_PLUGIN_ID`/`RABBY_PLUGIN_DIR`/`RABBY_PLUGIN_API_VERSION`/`RABBY_SOCKET`，不传任何秘密。

**协议请求（均登记 `system.hello` capabilities：`plugins.manifest-v1`、`plugins.actions`、`session.read`、`hooks.subscribe`、`hooks.observe-only`、`hooks.high-frequency`；`ClientSource` 含 `sdk`/`plugin`；字段缺省使用当前 schema 默认值）**：

| 方法 | 请求 → 响应 | 说明 |
| --- | --- | --- |
| `plugin.hello` | `PluginHello { plugin_id, manifest_digest, sdk_version, api_version }` → `PluginHello { granted_operations, granted_events, ... }` | 连接须先 `system.hello { client_source: "plugin" }`；校验发现摘要、API 主版本、启用状态；绑定连接身份；失败错误码 `plugin_not_found` / `plugin_invalid` / `plugin_disabled` / `plugin_digest_mismatch` / `plugin_api_incompatible` |
| `plugin.list` / `plugin.status` | `PluginList` → `{ plugins: PluginStatus[] }`；`PluginStatus { plugin_id }` → `PluginStatus` | 仅 GUI/CLI/SDK 管理（插件连接调用返回 `permission_denied`）；`PluginStatus` 含 declared/granted/effective 权限、runtime 状态、诊断、声明式贡献、最近审计摘要（≤20 条） |
| `plugin.action` | `PluginAction { plugin_id, action_id, session_id?, args? }` → `PluginActionResult` | 仅已启用且声明该动作；外部插件经进程投递、WASM 插件经 Core 内嵌 Wasmtime 执行，均有界等待；错误码 `plugin_action_unknown` / `plugin_disabled` / `plugin_not_running` / `plugin_busy` / `plugin_timeout` / `plugin_crashed` / `plugin_protocol_error` / `plugin_wasm_load_failed` / `plugin_wasm_trap` / `plugin_wasm_limit` |
| `session.read` | `SessionRead { session_id, max_lines?, max_bytes?, filter? }` → `SessionReadResult { session_id, seq, text, line_count, byte_len, truncated }` | 复用 `session.snapshot` 文本；默认 50 行/8 KiB，硬上限 **200 行 / 64 KiB**（超限 `invalid_argument`）；尾部截取、可选子串过滤（≤256 字节）、UTF-8 字符边界截断；插件需 `session.read` |
| `hooks.subscribe` / `hooks.unsubscribe` | `HooksSubscribe { events?, session_id?, profile_id? }` → `HooksSubscribed { events }`；`HooksUnsubscribe` → `Ok` | 仅绑定插件连接；需 `hooks.subscribe` 操作 + 每个事件在有效事件 allowlist 内；`events` 为空表示全部已授权事件；未知/未授权事件返回 `permission_denied` |
| `Event::HookEvent` | `{"event":"hookEvent","data": HookEvent}` | 信封字段：`id`、`seq`（同连接单调递增）、`name`（点分）、`version`（当前 1）、`emitted_at_ms`、`plugin_id`（触发该事件的来源插件，无则为 `null`）、`session_id`、`profile_id`、`data` |

**权限强制与审计**：Core 对绑定 `plugin.hello` 的连接按当前 `PluginStatus` 的有效权限逐请求校验（每次重新读取 `global.yaml`，撤销即时生效）；`SessionList`→`session.list`、`SessionSnapshot`/`SessionSnapshotSlice`→`session.snapshot`、`SessionRead`→`session.read`、`SessionInput`→`session.input`、`HooksSubscribe`→`hooks.subscribe`；其余请求（Profile/Lifecycle/Command/Plugin 管理等）一律 `permission_denied`。`SessionInput` 的 `source` 对插件连接强制为 `plugin`（忽略伪造值）并记录 `session.input` 审计与 hook 来源；所有插件连接请求记录 `PluginAuditEntry { at_ms, plugin_id, operation, outcome, detail? }`（操作名/结果码/摘要，不含输入载荷、命令参数或秘密），最近 20 条随 `PluginStatus.audit` 返回，同时写结构化日志 `audit="plugin"`。插件声明或配置 `secret`/`keychain` 等能力被硬拒绝（见上）；`profile.read`/`profile.save` 等不在 v1 插件 allowlist，插件无法经 Core 读取 Profile 或 keychain。

**GUI 接入**：日志录制与底部命令栏是 GUI 原生功能，不再由插件宿主驱动。`apps/gui/src/quick_commands.rs` 提供 `QuickCommandsStore`：快捷命令数据存于 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`，YAML，位于用户 Profile 目录，经 Core `profile.read`/`profile.save`/`profile.create` 与 Profile 事件读写；GUI 不直接读写文件）。Profile 含 `enabled` 功能总开关（默认 `false`，默认禁用）、`default_group` 与多个命令组，每组命令可带 `enabled`（默认 `true`；`false`=休眠，设置页可见但不出现在底部命令栏 chip），按会话/配置分组绑定（含内置与 `~/.ssh/config` 导入虚拟分组 `__builtin__`/`__sshconfig__`，默认不绑定需手动设置）；默认组内置 `clear`/`help`；读取失败或非法时回退默认组；每会话显隐保存在内存；功能总开关关闭时底部命令栏与状态栏命令栏段隐藏（保留每组数据与每会话显隐状态）；发送命令与快速命令均经 GUI Core 客户端 `session.input`（`source=gui`）。状态栏原生录制段点击调用 Core `session.logging` RPC（`IpcClient::session_logging`，`source=gui`）；`global.logging.sessions.feature_enabled` 关闭时录制段隐藏、Core 不自动录制且拒绝显式开启；状态栏右侧操作段严格为 `[插件更多（有外部插件工具栏动作时）] → [命令栏显隐] → [日志录制] → [外部插件数据段] → [重新连接（最右）]`（被功能总开关关闭的原生段不渲染）；顶栏不再有底栏显隐按钮。`apps/gui/src/gpu_app/plugin_actions.rs` 仍负责外部插件 `session_toolbar_more` 工具栏项的「更多」菜单（调用 `plugin.action` 带当前 session id）。设置 → 插件页顶部仅有标题与统一插件目录路径控件（只读路径 + 文件夹图标按钮，打开并显示用户插件目录，作为安装入口），主体仅有已安装插件行（名称/版本/kind/描述/诊断/启用开关，无空态说明与旧内置/贡献描述）以及 WASM 默认资源限制表单（内存 MiB、CPU fuel、超时 ms，写入 `plugins.wasm.*`，注释保留保存队列，非法输入就地报错）；启用开关经注释保留的 `global.yaml` 保存队列写回。不加载插件 UI/DOM 代码；`top_bar_menu`/`command_palette` 位置当前仅下发数据。

### 6.4.2 Core 内嵌 WASM 插件运行时（2026-12-26）

**选型**：单个 `.wasm` 模块（`wasm32-wasip1` 目标编译的 core WASM，零 host/WASI 导入），由固定版本 `wasmtime = "=32.0.1"`（裁剪默认特性 `cranelift`/`runtime`/`std`）在 **Core 进程内**执行。GUI/CLI 不嵌入 WASM 运行时；不另起插件进程、不加载 DLL 进 Core/GUI。记录于本节与 `apps/core/src/wasm_plugins.rs` 文件头。

**插件包与发现**：`<data-root>/plugins/<id>/`（及 `--plugin-dir` / `RABBY_PLUGIN_DIRS`），包含 `plugin.yaml` + `plugin.wasm`（或 `runtime.file` 声明的安全相对 `.wasm` 路径，防穿越）。发现期校验模块存在、大小 8..=8 MiB、WASM 魔数、可选 `runtime.sha256` 摘要（诊断码 `plugin.discovery.wasm_missing`/`wasm_size`/`wasm_invalid`/`wasm_unreadable`/`wasm_digest_mismatch`）。

**ABI / SDK**：`crates/wasm-plugin-sdk`（`rabby-wasm-plugin-sdk`，`no_std` + `dlmalloc`）导出三个 WASM 函数：`rabby_alloc(len: i32) -> i32`、`rabby_dealloc(ptr: i32, len: i32)`、`rabby_invoke(req_ptr: i32, req_len: i32) -> i64`（返回打包的 `(out_ptr as u64) | ((out_len as u64) << 32)`，`out_ptr=0` 表示错误）；JSON 请求 `{"action_id","session_id","args","payload"}`，响应 `{"ok","message"?,"data"?}`（data ≤64 KiB）。用 `export_rabby_plugin!(handler)` 宏导出。示例见 `examples/plugins/wasm-hello/`（`greet`/`echo` 动作，构建 `bash build.sh` 或 `powershell -File build.ps1`，需 `rustup target add wasm32-wasip1`）。

**沙箱与安全**：

- 每个插件编译一次缓存 `Module`，每次动作在全新独立 `Store` 中执行；`ResourceLimiter` 限制线性内存（默认 16 MiB，1..=64 MiB）；Wasmtime fuel（`max_fuel`，默认 500,000,000）+ `tokio::time::timeout(timeout_ms)` 双重限制执行时间；`max_wasm_stack` 512 KiB。单插件显式声明的 `runtime.*` 优先；省略字段按 `global.plugins.wasm` 默认值解析，每次动作调用时读取当前配置，修改后下次调用即生效。
- 零 host 导入：无 WASI 文件/网络/时钟/secret 能力；manifest 权限默认拒绝，`secret`/`keychain` 等硬禁止；`plugin.action` 路由要求插件已启用且声明该动作；审计仅记录插件 id/动作 id/结果码（不含 args/payload/秘密），`source` 不可伪造。
- trap / panic / OOM / 超时 / 非法响应被捕获为稳定错误码，插件进入 `Failed` 状态并记录短诊断（`last_error`），Core 与终端会话不受影响；`reload`（配置变更或 `plugin enable/disable`）可重新加载/重试。

**启用/禁用与错误码**：沿用 `global.yaml plugins.entries.<id>.enabled`（默认 `false`，与 external 插件一致；`rabby plugin enable/disable` 切换），热生效。`plugin.list/status` 返回 `kind: wasm`、`targets: [core]`、`enabled/state/diagnostics/last_error/audit`（UI 贡献被诊断并丢弃）。错误码：`plugin_disabled`、`plugin_action_unknown`、`plugin_invalid`、`plugin_wasm_load_failed`（编译/加载/缺导出）、`plugin_wasm_trap`（trap/非法响应）、`plugin_wasm_limit`（内存限制）、`plugin_timeout`（fuel/墙钟超时）。

**原生功能**：`com.rabby.builtin.logging` 与 `com.rabby.builtin.command-bar` 已移除，改为 Core/GUI 原生功能（见 docs/08 §5 与上文 GUI 接入）；`crates/builtin-plugins`、`kind: builtin`、`CorePlugin`/`GuiPlugin`/`CliPlugin` Target API 已清理；`plugins.entries.com.rabby.builtin.*` 只是普通配置条目，不匹配任何已发现插件（不产生插件、不影响原生功能）。外部进程插件（`kind: external` + `rabby-plugin` Host + `rabby-sdk`）为当前唯一外部插件形态。

**SDK 扩展**：`PluginClient::{session_logging, session_logging_with, set_session_logging}`（`session.logging` 能力门控；`BlockingPluginClient` 同步补齐）；`PLUGIN_OPERATIONS` 增加 `session.logging`，外部插件需 Manifest 声明 + `global.yaml` 授权，审计 `source=plugin`。`crates/sdk/src/plugin_runtime.rs` 的 `serve/run_stdio` 处理外部插件 Host 逐行 JSON 协议（hello→ready、action→action_result、忽略非 JSON/未知类型、EOF 正常退出、校验 `RABBY_PLUGIN_ID` 与 hello 一致）；`RuntimeHello::{client_options, connect_client}`、`RuntimeAction`、`ActionReply`。`system.hello` capabilities 为 `plugins.manifest-v1`、`plugins.actions`、`plugins.wasm`、`plugins.action-data`（`plugins.builtin`/`plugins.command-bar`/`plugins.targets` 已移除）。

**外部进程 Host 动作响应扩展**：`{"type":"action_result","request_id","ok","message","data"?}`；`data` 为可选 JSON（≤64 KiB），插件未返回时 Core 记录 `None`；协议/SDK `PluginActionResult.data` 透传。

## 7. Hook 事件体系

### 7.1 事件分类（建议命名）

| 命名空间 | 事件 | 说明 |
| --- | --- | --- |
| `session` | `session.opened` / `session.closed` | 会话创建/关闭（含 session_id、profile_id） |
| `session` | `session.state_changed` | 状态迁移（Starting/Connected/Disconnected/Reconnecting/Failed） |
| `session` | `session.reconnected` / `session.focus_changed` | 重连成功/焦点变化 |
| `session` | `session.input` / `terminal.output` | 输入/输出通知；**高频、需显式权限与过滤，默认不订阅** |
| `command` | `command.before` / `command.after`（后续） | 快速命令执行前后；before 可在后续版本支持拦截 |
| `profile` | `profile.before_save`（后续） / `profile.saved` / `profile.changed` / `profile.validated` | Profile 生命周期，载荷只含 `secret://` 引用 |
| `workspace` | `workspace.updated`（后续可选） | GUI 布局变更投影事件，仅非敏感字段 |
| `plugin` | `hook.dropped` / `plugin.error` | 插件自身投递/运行诊断 |

- `session.input` / `terminal.output` 默认关闭，订阅需显式权限；终端输出可能包含敏感数据，用户在启用插件时需明确知悉；Core 永不把 keychain/secret 解析值放入事件。
- 高频事件允许设置合并窗口/最大字节速率；溢出时向插件发送 `hook.dropped { name, dropped_count, last_seq }`，由插件按需调用 `session.snapshot` 补齐；Core 不保留无限队列。

### 7.2 交付语义（v1）

- **观察型（observe-only）**：Core 只通知不等待响应，插件失败/超时不影响主操作；这是 v1 唯一开放的 Hook 类型。
- **顺序**：同一插件连接上按 `seq` 递增投递；不保证跨插件顺序。
- **重试/持久化**：v1 为有界内存队列、至多一次（at-most-once）；插件重连后可重新订阅，不做跨重启事件重放（未来需要时作为新 capability 增加）。
- **防循环**：事件自带来源信息；由插件操作触发的事件默认不回送给同一插件（或通过 `exclude_origin` 过滤），并限制 Hook → 操作 → 事件链的最大深度；避免无限递归。
- **失败隔离**：插件发送/连接失败仅记录审计与状态，不阻塞 Core；后续 `hook.before_*` 拦截型 Hook 必须单独 capability、显式超时与 fail-open 策略（非关键路径不等待、绝不阻塞终端 I/O 和 GUI）。
- **可观测**：Core 记录 Hook 订阅数、投递成功/丢弃/失败计数（不含事件载荷/秘密），CLI `daemon metrics` 或日志可查。

### 7.4 v1 实际实现与限制（2026-12-25）

- **交付语义**：观察型、at-most-once、无跨重启重放；同一订阅连接 `seq` 单调递增（可因丢弃跳号）；不同连接/插件独立序号。`plugin.hello` 绑定后通过 `hooks.subscribe` 注册，`hooks.unsubscribe` 或连接断开清理（已建立的订阅在权限撤销后不会即时回收，重连/重新订阅时按最新授权重新校验）。
- **过滤**：`events`（空=全部已授权事件）、`session_id`、`profile_id`；事件名与操作均来自 `crates/protocol` 的 `PLUGIN_EVENTS`/`PLUGIN_OPERATIONS` allowlist，必须同时出现在 Manifest 与用户 `global.yaml` 授权中（默认关闭；高频 `terminal.output`、`session.input` 同样需要显式授权）。
- **有界队列与丢弃**：每个订阅连接在 `ClientOutbox` 内有独立 hook 队列（容量 64），与终端 delta 队列隔离；队列满或单窗口输出超限时丢弃事件（不阻塞 Core/终端/其他订阅），按订阅聚合计数并发送 `hook.dropped` 信封（`data: { name, dropped_count, last_seq }`，每订阅至多每 100ms 一条，走控制队列保证送达）。`hook.dropped` 不要求订阅者声明。`terminal.output` 按 50ms 合并窗口批量投递（`data: { text, chunks, last_seq }`），单窗口字节上限 16 KiB，超出丢块并报 `hook.dropped`；订阅者应使用 `session.read`/`session.snapshot` 补齐。
- **防循环**：插件操作（`session.input`）会在对应会话记录来源插件（TTL 1s）；由该会话产生的 `terminal.output` 携带 `plugin_id` 作为来源，不回送给同一插件（`exclude_origin` 行为默认开启）；跨插件 Hook → 操作 → 事件的来源链深度超过 4 时丢弃后续事件并报告并 `hook.dropped`。只记录插件触发的操作，不追踪普通 GUI/CLI 输入来源。
- **已实现事件映射**（来自现有 Core `Event` 与 rpc 触发点）：
  - `session.opened`（`Event::SessionCreated`；`data: {state, connection_type, profile_revision}`）
  - `session.state_changed`（`Event::SessionStateChanged`；`data: {state, previous_state}`）
  - `session.closed`（状态转移为 Closed；`data: {}`）
  - `session.reconnected`（Reconnecting → Connected；`data: {state}`）
  - `session.focus_changed`（`session.focus`/带焦点 `session.open` 实际改变焦点；`data: {focused}`）
  - `session.input`（`session.input` 成功；`data: {bytes, source, target}`，**不含输入内容**）
  - `terminal.output`（`Event::TerminalDelta` 可见行文本合并；`data: {text, chunks, last_seq}`；需显式授权）
  - `command.run`（`command.run` 成功；`data: {command_id, profile_id, source, byte_len}`，**不含展开命令/参数**）
  - `profile.saved`（`profile.save` 成功；`data: {revision}`）
  - `profile.changed`（`Event::ProfileChanged`；`data: {revision}`）
  - `theme.updated`（`kind: theme` Profile 变化或 `global` 变化；`data: {revision}`；为可观测投影，非精确字段级 diff）
  - `workspace.updated`（`global` Profile 变化；`data: {revision}`；同上）
- **未实现事件（如实标注）**：`command.before`/`command.after`、`profile.before_save`、`profile.validated`、`plugin.error`、`session.focus` 的关闭/回退焦点事件；拦截型 `before_*` Hook 未开放。
- **指标**：`system.metrics` 的 `CoreMetrics` 新增 `hook_subscriptions`、`hook_events_delivered`、`hook_events_dropped`、`hook_events_failed`（不含载荷）；CLI `rabby daemon metrics` 可查。
- **失败隔离**：投递只写每连接有界队列，从不等待插件响应；订阅连接断开/关闭只增加失败计数并清理订阅，不影响 Core 事件循环与终端 I/O。

### 7.5 SDK 侧 Hook 实际 API（已实现）

```rust
use rabby_sdk::{HookFilter, PluginClient, PluginIdentity};

let mut plugin = PluginClient::connect(
    ClientOptions::default(),
    PluginIdentity::new("com.example.notifier", manifest_digest),
).await?;
let subscribed = plugin
    .hooks_subscribe(HookFilter::new().events(["session.state_changed", "session.closed"]))
    .await?;
println!("subscribed: {}", subscribed.events.join(","));

loop {
    let event = match plugin.next_hook_event().await {
        Ok(event) => event,
        Err(err) => {
            eprintln!("hook stream ended: {err}");
            break;
        }
    };
    if event.is_dropped() {
        let dropped = event.dropped().unwrap();
        eprintln!("dropped {} x{} (last_seq {})", dropped.name, dropped.dropped_count, dropped.last_seq);
        continue;
    }
    if let Some(batch) = event.terminal_output() {
        println!("terminal output: {} chunks ({} chars)", batch.chunks, batch.text.len());
        continue;
    }
    if event.name == "session.state_changed" {
        // 观察型 Hook：通过同一插件连接或常规 SDK Client 调 Core，遵守插件权限。
        let _ = plugin.session_list().await?;
    }
    let _ = &event.data; // 原始 JSON 载荷（Debug 不打印内容）
}
plugin.hooks_unsubscribe().await?;
```

- `HookFilter` 支持 `event(s)`、`session_id`、`profile_id`，映射到 `HooksSubscribe` 共享参数并由 `core-client` 校验（空 `events` 表示全部已授权事件）。
- `HookEvent::data` 保留原始 JSON（`Debug` 只显示字节长度）；`hook.dropped` 与 `terminal.output` 提供类型化辅助方法；`EventFilter::matches` 同时匹配线名 `hookEvent` 与内部 Hook 名，并在 `include_terminal_output(false)` 时过滤 `terminal.output`。
- 常规 `Client`（`source=sdk`）不能订阅 Hook 或绑定 `plugin.hello`：Core 要求插件绑定连接；`Client` 只提供 `plugins().list/status/action` 管理面。`PluginClient` 的授权操作/事件可从 `hello()` / `granted_operations()` / `granted_events()` 与 `can_operate` / `can_subscribe` 读取。
- `session.input` 在插件连接上由 Core 强制 `source=plugin` 并记录审计；SDK 不提供覆盖入口。

节点侧（Core/Plugin Host）流程：

```text
事件产生 → Event Bus → Hook Dispatcher
  → 按订阅过滤（插件、事件、session/profile）
  → 有界队列/合并 → 插件 SDK 连接推送 hookEvent
  → 插件异步处理；失败/超时只审计告警，不阻塞来源操作
```

## 8. 安全、权限与审计

1. **秘密硬禁止**：任何 SDK/Plugin/Hook 接口都不提供 secret 解析、keychain 读取、MCP Token 读取；`profile_show`/`profile.read` 只返回 `secret://` 引用；SDK `Debug`、错误、日志与事件不打印秘密/终端内容/Hook 原始载荷（见 §4.3 与秘密扫描测试）；该能力不存在于协议与 SDK，无法通过配置或权限开启。
2. **来源固定与审计**：`Sdk`/`Plugin` 来源由传输/握手固定（`Client` 固定 `sdk`、`PluginClient` 固定 `plugin`），不存在调用方可传入的 `source` 参数；Core 审计记录来源、plugin_id、操作、目标 session/profile 与结果摘要；Hook 载荷不写审计详情。
3. **最小权限与边界分离**：插件 operation/event allowlist；未声明默认拒绝；`PluginClient` 只封装插件允许的操作，`Client` 的完整操作能力来自固定 `sdk` 身份而非插件授权；HTTP/stdio MCP 权限模型保持独立不变。SDK 不直接读写 PTY、终端模型、SSH 连接或 Profile 文件，所有调用经 Core IPC。
4. **进程隔离**：插件外部进程，崩溃、死循环、慢响应都不拖垮 Core/GUI；Plugin Host 负责超时终止/退避重启。
5. **本地信任边界**：首版为单用户本地 daemon，OS 本地 socket 仅同用户可连；插件权限是产品级能力控制与审计边界，不是内核沙箱；未来若需要强隔离再引入 OS 沙箱/签名分发。
6. **输出数据敏感性**：终端输出/输入 Hook 可能携带用户命令与数据，必须显式授权、默认关闭、可见提示；不自动上传任何数据；SDK 默认过滤高频终端输出事件。

## 9. 实现阶段与验收

### Phase 0：协议严格化（实现 SDK 前）— 已完成

- [x] 单一 `system.hello` 握手与版本校验（`protocol_version` 不匹配返回 `unsupported_protocol_version`）及能力列表测试。
- [x] IPC 严格解码：无宽松解码/未知事件保留路径；SDK 使用当前版本封闭 `ErrorCode`（未知错误码按结构化 `internal_error` 并保留 `details.wire_code`）。
- [x] `ClientSource::Sdk` / `ClientSource::Plugin` 审计来源（`sdk`/`plugin`），贯穿 `system.hello` / `session.input` / `command.run` 与测试。
- [x] 当前版本协议往返与严格拒绝测试覆盖（无跨版本兼容夹具/矩阵）。

### Phase 1：外部 SDK（`rabby-sdk`）— 已完成（异步主 API + 阻塞门面）

- [x] 封装连接、超时、单一版本握手/能力检查，以及 `system.*` / `profile.*` / `session.*` / `command.run` 操作与事件订阅；全部复用 `core-client` 语义，来源固定 `sdk`。
- [x] 事件订阅有界队列、`Event::Lagged { dropped }`（严格解码，无未知事件变体）；`session.subscribe` 返回初始 snapshot + 会话事件订阅；`EventFilter` 名称/会话/Profile 过滤与高频终端输出排除。
- [x] `SdkError { code, message, details?, retryable? }`；写操作不自动重试，幂等读/重连按 `RetryPolicy` 可选重试；当前版本封闭错误码映射（含插件/数据面/日志/配置类；未知错误码按结构化 `internal_error` + `details.wire_code` 拒绝）。
- [x] 补全 Core 可安全暴露操作：`system.hello`、`profile.read/watch`、`session.logging/stats/history/read/snapshotSlice`、`session.setVisible`（订阅连接）、`dataPlane.attach/detach`；`PluginOps` 管理插件、`PluginClient` 插件侧 `plugin.hello` + 受限操作、`HookFilter`/`HookEvent`/`HookDropped`/`TerminalOutputBatch` 观察型 Hook；覆盖矩阵与不暴露理由见 §4.4。
- [x] `Cancellation` 协作取消（`session.wait` 返回 `cancelled`）与 `next_timeout`；可选共享内存 `DataPlaneSession`（`terminalDeltaShm` 读取、JSON 回退、`terminalResync` 结构化错误）。
- [x] 文档示例、错误码表与 fake-Core 集成测试（`crates/sdk/tests/integration.rs`）；真实独立 Core e2e（`scripts/e2e/run-sdk-e2e.sh`，含插件管理/`plugin.hello`/真实 Hook/会话读取/不可达 Core）。
- [x] 可直接运行的示例外部程序：`crates/sdk/examples/quickstart.rs`（扩展操作冒烟）与 `crates/sdk/examples/plugin_hooks.rs`（插件侧 Hook + 管理）。
- [x] 秘密/敏感内容 `Debug` 脱敏与测试（输入、快照、终端事件、Hook 载荷、插件 action 参数；Profile 仅返回 `secret://` 引用）；SDK 不提供任何密钥/keychain/MCP Token 读取入口。
- [x] 阻塞客户端门面（`BlockingClient`/`BlockingPluginClient`/`BlockingSubscription`/`BlockingDataPlaneSession`），与异步版共用同一实现与错误语义。

### Phase 2：插件 Manifest 与 Host — 已完成（v1）

- [x] `plugin.yaml` 解析/校验/诊断、插件目录发现、启用/权限模型；
- [x] Plugin Host 启动/停止/重启、`plugin.hello`、审计与状态；
- [x] 数据类贡献（Profile/快速命令/主题图标包）优先，UI 扩展保持声明式（v1 渲染 `session_toolbar_more` → 状态栏「更多」分段；其余位置仅下发数据）。

### Phase 3：Hook 事件体系 — 已完成（v1 观察型）

- [x] 观察型 Hook 订阅（session/profile/command 基础事件）；过滤、有界队列、丢弃通知、防循环；SDK `PluginClient` + `HookEvent` 强类型消费（含 `hook.dropped`、`terminal.output` 辅助与过滤）。
- [x] 高频输入输出 Hook 的显式授权、合并/背压；
- [ ] 后续再评估拦截型 Hook（`before_*`）单独协议与安全评审。

### Phase 4：Core 内嵌 WASM 插件与内置功能原生化 — 已完成（2026-12-26）

- [x] 移除 `kind: builtin` 与 `crates/builtin-plugins` 内置插件注册表/Target API；原 `com.rabby.builtin.logging` 与 `com.rabby.builtin.command-bar` 改为 Core/GUI 原生功能（日志写盘/轮转/保留、GUI 状态栏录制段 + 命令栏显隐段、CLI `logs` 原生命令）；`plugins.entries.com.rabby.builtin.*` 只是普通配置条目，不匹配任何已发现插件。
- [x] 原生 command-bar 的快捷命令存于 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`，经 Core `profile.*` RPC 持久化与热更新）；每会话显隐保留。
- [x] Manifest `kind: external|wasm`；`kind: wasm` 为 Core-only、支持 `runtime.file/timeout_ms/max_memory_bytes/max_fuel/sha256` 与大小/魔数/摘要校验；UI 贡献诊断并忽略。
- [x] Core 内嵌 `wasmtime = "=32.0.1"`（仅 Core，GUI/CLI 无 WASM 运行时）；`rabby-wasm-plugin-sdk`（`no_std` JSON ABI）+ `examples/plugins/wasm-hello` 示例；`ResourceLimiter` 内存上限、fuel + 超时、trap/panic 隔离、错误状态与重载；`plugin.list/status/action` 与 CLI `plugin action` 路由；错误码 `plugin_wasm_*`。
- [x] 测试：`crates/plugin` manifest/discovery WASM 校验、`apps/core` WASM trap/非法模块隔离、Core 原生 logging 与 `com.rabby.builtin.*` 非插件语义、SDK runtime/PluginClient、plugin e2e 与 `run-wasm-plugin-e2e.sh`。

### 验收标准

- [x] 当前版本协议严格契约：单一 `system.hello` 握手与 `protocol_version` 校验、严格 IPC 解码、当前版本封闭错误码与 Manifest 严格规则（见 §3）。
- [x] SDK/CLI/MCP 同一操作结果与错误码一致：SDK 复用 `rabby-core-client` 参数/校验/DTO/错误码，不一致逻辑不在 SDK 重复实现。
- [x] 插件崩溃/超时/Hook 慢消费不影响终端输入输出与 Core 存活（Phase 2/3 验收：Host 超时终止/退避重启与有界 Hook 队列/丢弃通知已覆盖）。
- [x] 无跨版本兼容层：`<1.0.0` 阶段不保留 deprecated 字段/方法/事件，协议与 Manifest 的破坏性变更直接全量替换并同步客户端/测试/文档。
- [x] 秘密扫描测试：SDK 输入/快照/事件/错误/Debug 不出现秘密值；不提供密钥读取 API。

### Phase 2/3 已落地验收（v1 精选能力面，2026-12-25）

- [x] `plugin.yaml` 解析/校验/容错诊断（未知字段/未知贡献类型 warning、禁止权限 error、重复 id/路径/资产/SVG/入口校验）。
- [x] 插件目录发现（显式/`RABBY_PLUGIN_DIRS`/用户/安装目录、数量与大小上限、路径安全）。
- [x] 权限模型（Manifest ∩ `global.yaml` 授权、默认拒绝、secret/keychain 硬禁止、动态撤销）。
- [x] Plugin Host（外部进程、握手、动作调用、有界超时、崩溃/恶意输出隔离、有限退避重启、停止/重启、审计环）。
- [x] 声明式贡献暴露（`plugin.list`/`plugin.status`：toolbar/actions/status_bar/quick_commands/profiles/themes/icons）与 GUI 底部状态栏「更多」分段触发 action；CLI `plugin list/validate/enable/disable`。
- [x] `session.read` 有界只读读取（200 行 / 64 KiB 硬上限、尾部/过滤/UTF-8 截断、权限与审计）。
- [x] 观察型 Hook（过滤、同连接 seq、有界队列、`hook.dropped`、`terminal.output` 合并窗口与字节上限、`session.input` 显式权限、来源排除与深度限制、指标）。
- [x] 单测 + Core 集成测试（临时目录/独立 `CoreState`）：安全硬禁止、权限拒绝、审计不含载荷、严格解码/错误模型、溢出丢弃、防循环、慢插件不阻塞、崩溃重启隔离；示例插件校验。
- [x] 端到端冒烟脚本 `scripts/e2e/run-plugin-e2e.sh`：隔离 HOME/Profile/插件目录与独立 socket，验证 CLI `plugin validate/enable/disable/list`、禁止权限拒绝、Core watcher 热启停插件进程与声明式贡献下发。
- [ ] 拦截型 Hook（`before_*`）、`plugin.error` 等未实现事件、`top_bar_menu`/`command_palette`/状态栏渲染、跨进程安装/打包分发。（SDK 侧 `hooks`/`plugin` 模块已由 Phase 1 补全，见 §4.4。）

### 插件/权限错误码（v1，稳定字符串）

| code | 场景 |
| --- | --- |
| `permission_denied` | 插件未声明/未授权操作或事件、未完成 `plugin.hello`、非插件连接调用 `plugin.hello`/`hooks.subscribe`、插件调用管理/Profile/会话生命周期操作 |
| `plugin_not_found` | 插件 id 未发现 |
| `plugin_invalid` | Manifest 校验失败（含 secret/keychain 权限、资产/入口错误） |
| `plugin_disabled` | 外部/WASM 插件未启用/被禁用（`plugins.entries.<id>.enabled: false`）；运行期间被撤销权限/禁用。原生 `session.logging` 与 `rabby logs` 不受此影响 |
| `plugin_wasm_load_failed` | WASM 模块编译/加载失败、缺 ABI 导出、或处于错误状态需重载 |
| `plugin_wasm_trap` | WASM 插件 trap/panic/非法或超限响应 |
| `plugin_wasm_limit` | WASM 插件超出线性内存上限 |
| `plugin_not_found` | 插件 id 未发现 |
| `plugin_invalid` | Manifest 校验失败（含 secret/keychain 权限、资产/入口错误） |
| `plugin_digest_mismatch` | `plugin.hello` 的 `manifest_digest` 与磁盘 `plugin.yaml` 不一致 |
| `plugin_api_incompatible` | `plugin.hello` 的 `api_version` 主版本不受支持 |
| `plugin_action_unknown` | 动作未在 Manifest `contributes.actions` 声明 |
| `plugin_action_failed` | 动作执行失败（外部/WASM 插件统一错误码） |
| `session_log_error` | 会话日志打开失败或写入初始化失败 |
| `plugin_not_running` | 插件进程未就绪/已停止/失败 |
| `plugin_busy` | 插件进程正在处理上一个动作（单插件串行） |
| `plugin_timeout` | 动作超过 `runtime.timeout_ms`（进程被终止并有限退避重启） |
| `plugin_crashed` | 插件进程在响应前退出（隔离并重启） |
| `plugin_protocol_error` | 帧超长/握手标识不符/未知动作等协议错误 |
| `invalid_argument` | `session.read` 的 `max_lines`/`max_bytes` 超硬上限或 `session_id` 为空；非法插件配置命令 |
| `unsupported_capability` | 当前 Core 未声明所需能力（details 含 `capability`/`required_by`）；SDK 在发送请求前门控 |
| `cancelled` | 调用方通过 `Cancellation` 取消 `session.wait`（不撤销已发送终端输入） |
| `data_plane_unavailable` | Core 未启用共享内存数据面（`--data-plane shm`）或打开 segment 失败 |
| `data_plane_error` | 共享内存 delta `not_ready`/`gap`/`decode`/`detached`，或 `terminalResync`（details.reason=`resync`） |

## 10. 待定问题

- 插件分发/签名与自动更新策略（后续单独 ADR，不阻塞 SDK v1）。
- 拦截型 Hook 能修改哪些操作结果/输入（需要单独安全评审，不进入 v1）。
- 多语言 SDK（C ABI / Node / Python / 本地 HTTP 网关）的优先级；建议先稳定 Rust SDK 与 JSON IPC 文档，再按需求追加绑定。
- 插件权限覆盖遵循 Profile-first：`global.yaml` 的 `plugins.entries.<id>`，经 Core Profile watcher 热生效；外部与 WASM 插件默认禁用、权限 = Manifest 声明 ∩ 显式授权（默认拒绝）；`com.rabby.builtin.*` 不再是插件。`secret`/`keychain` 等能力硬禁止。
