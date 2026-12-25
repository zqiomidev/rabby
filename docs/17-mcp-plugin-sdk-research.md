# MCP Server / CLI 插件化与 SDK 统一调研

> 调研日期：2026-12-25。范围：评估 `apps/mcp-server` 是否应改为 Core 托管的内置插件、是否应基于 `dotterm-sdk` 重写、CLI 等组件是否适合插件化；以及推荐路线。
>
> 关联文档：[02-architecture.md](02-architecture.md)（§2.4 MCP Server、§2.5 共享操作层）、[08-mcp-server.md](08-mcp-server.md)、[14-naming-and-packaging.md](14-naming-and-packaging.md)、[15-plugin-sdk.md](15-plugin-sdk.md)。
>
> 本调研**不改变**现有 MCP 协议、工具目录、权限/鉴权模型与进程边界；结论用于后续排期与决策。
>
> **决策更新（2026-12-25，用户最新拍板）**：不再坚持“仅独立进程且不做 Core 内嵌 HTTP MCP”的旧结论。**MCP Streamable HTTP 现可由 Core 进程内嵌运行**（`global.mcp_server.http.auto_start: true`，默认 false），并补齐 Token、IP/CIDR、可信代理、Host/Origin、请求限额等 `global.yaml` 可配置安全项；实现方式为 Core 复用 `apps/mcp-server` 库 + 本地 IPC 自连（固定 `source=mcp`），stdio 与外部手动 `--transport http` 保持独立进程不变。下文 §1/§3/§6/§7 的旧结论仅作为历史分析与风险记录保留，当前契约以 `08-mcp-server.md` §4 与 `04-profile-spec.md` §12.1 为准。

## 1. 结论摘要（历史，2026-12-25 先前调研；内嵌结论已由用户新决策覆盖）

| 问题 | 结论 |
| --- | --- |
| ① MCP Server 能否作为“内置插件”由 Core Plugin Host 管理？ | **不应/不能直接做**。生命周期方向、stdio 协议、权限面、审计来源、密钥边界五处冲突；保留独立 `apps/mcp-server` 进程与 `dotterm mcp` 集成入口。 |
| ② 能否/应否基于 `dotterm-sdk` 重写 MCP Server？ | **不应**。二者已共享 `dotterm-core-client` 操作层；SDK 现已补齐 `session_logging`、取消语义、`plugin`/`hooks` 模块与插件侧身份，但仍**不提供** MCP 必需的 `source=mcp` 固定身份、MCP JSON Schema 参数结构、本地默认会话语义及 MCP 认证/密钥解析（设计上永不暴露）；继续让 MCP 直接使用 `core-client`，SDK 作为外部用户/插件门面。 |
| ③ CLI / 其它组件是否适合插件化？ | **CLI、GUI、Core 都不适合**；真正适合插件体系的是通知、日志导出/转发、状态栏/工具栏数据、主题/图标包、Profile 模板与快速命令、观察型 Hook 等轻量扩展。 |
| 推荐方案（已被新决策部分覆盖） | 保持“独立 MCP Server + 共享 `core-client`”；补齐 `dotterm-sdk` 的 plugin/hooks/logging/read 能力供第三方插件与 SDK 用户使用；分发层面决定是否随包提供 `dotterm-mcp-server.exe`（或统一文档化 `dotterm mcp` 入口）；~~不做 Core 内嵌 HTTP MCP~~（**已由用户拍板改为可选内嵌，见顶部决策更新**：auto_start + 安全配置，默认关闭）、不扩插件 allowlist 到 Profile/会话生命周期、不新增可伪造 `source`。 |

## 1.1 新决策下的落地要点（2026-12-25）

- Core 内嵌的是 **Streamable HTTP**（仅当 `mcp_server.http.auto_start: true`）；stdio 仍由 MCP Host 拉起独立进程，不进入 Core。
- 复用方式：`apps/core` 依赖 `dotterm-mcp-server` 库启动进程内监听，工具调用通过本地 IPC 自连 Core（`ClientSource::Mcp` 固定 `source=mcp`），不复制工具逻辑、不绕过 `core-client`、不直接访问 `CoreState`；`core` 仍不是插件宿主意义上的 MCP 托管方，插件权限面不扩大。
- 安全与运维：Bearer Token 仍为 `secret://` 引用并常量时间校验；新增可配置 IP/CIDR allow/deny、trusted proxies（默认不信任 XFF）、Host/Origin 防护、请求体/并发/超时/限速；非 loopback 需显式 `allow_non_loopback: true`；非法/缺 Token 记录状态并安全停止，不崩溃 Core；支持热更新与 `dotterm core status` 只读状态，不新增 GUI 面板。
- 体积：Core 因引入 rmcp/axum 等库而增大，基线见 `19-release-size-optimization.md`。历史调研中“不内嵌”的体积/边界权衡保留在本文件 §3/§7 供参考。

## 2. 现状事实（代码核对）

### 2.1 `apps/mcp-server`（独立 rmcp Server）

- 传输：`stdio`（默认，stdout 只输出 MCP 帧，日志走 stderr）与 `streamable-http`（`/mcp`，强制 Bearer Token）；`--profile`、`--close-on-exit`、`--background`、`--socket` 参数（`apps/mcp-server/src/main.rs`、`runner.rs`）。
- 工具：16 个（`server.rs` 单测 `tool_router_exposes_all_sixteen_tools_with_strict_schemas`）——`terminal_status`、`profile_list/show/validate/save`、`session_open/list/focus/reconnect/logging/close/input/resize/snapshot/wait`、`command_run`；参数结构直接复用 `dotterm_core_client` 的 `Params` 结构（通过 `schemars` 生成 JSON Schema），业务逻辑在 `core-client`。
- 会话解析：`ServerContext::resolve_session_id` 实现“显式 `session_id` > 本 MCP Server 默认会话（`--profile`/最近 `session_open`/`session_focus`）> Core 聚焦会话”；`--background` 时 `session_open` 不覆盖本地默认会话。
- 配置与鉴权：每次调用经 Core `profile.show("global")` 读取 `mcp_server` 段（`config.rs` → `dotterm_profile::parse_mcp_server_strict`），校验 `enabled`、`transports`、allow/deny/default 权限（`core_client::permissions::PermissionPolicy`，密钥类硬禁止）；HTTP Token 经 `dotterm_secrets::SecretResolver` 从 OS keychain 解析并仅保留内存中（`auth.rs`），常量时间比较。
- 来源/审计：`AsyncClient::new(socket, ClientSource::Mcp)` 固定 `source=mcp`；Core 侧不可被调用方伪造。
- 启动边界：`prepare_context`/`run_stdio`/`run_http` **从不启动 Core**；Core 缺失返回 `core_unavailable`（单测覆盖）。
- 取消：`session_wait` 使用 rmcp 传入的 `CancellationToken` + `tokio::select!` 协作取消。
- `cli mcp`：`apps/cli` 直接依赖 `dotterm-mcp-server` 库，`run_mcp` 调用 `run_stdio_blocking`；在连接 Core 之前处理，保证 `mcp` 模式绝不拉起 Core；stdout 保留给 MCP，启动失败以结构化 JSON 写 stderr。

### 2.2 `crates/sdk`（`dotterm-sdk`）

> 2026-12-25 补全后现状：本节原列缺口已全部关闭，详见 docs/15 §4.4 覆盖矩阵与 §9 验收。

- 定位：外部程序/脚本/插件的稳定 Rust 门面；薄封装 `dotterm-core-client`，常规 `Client` 固定 `ClientSource::Sdk`（`Client::source()` 返回 `"sdk"`），`PluginClient` 固定 `ClientSource::Plugin`（`source()` 返回 `"plugin"`）；`AsyncClient` 为 `pub(crate)`，外部无法绕过或改源。
- 已覆盖操作：`system.hello/negotiate/status/metrics`、`profile.list/show/read/validate/save/watch`、`session.open/list/close/focus/reconnect/logging/stats/history/read/snapshot/snapshotSlice/input/resize/wait/subscribe`（`session.setVisible` 经 `Events::subscribe_with_visible`）、`dataPlane.attach/detach`、`command.run`、`plugin.list/status/action`（`PluginOps`）；插件侧 `PluginClient` 覆盖 `plugin.hello` + `session.list/snapshot/snapshotSlice/read/input` + `hooks.subscribe/unsubscribe`；事件订阅覆盖全部协议事件（有界队列、`Event::Unknown`、`Event::Lagged`、强类型 `HookEvent`/`HookDropped`/`TerminalOutputBatch`）；`SdkError` 与共享层错误码一致。
- 连接/安全：能力门控（`session.background/focus/reconnect/subscribe/visible/stats/logging/history/read/snapshot.slice`、`profile.watch`、`plugins.*`、`hooks.subscribe`、`session.dataplane.shm`）；`system.negotiate` 握手（插件连接按 Core 要求跳过，先 `plugin.hello`）；可选 `RetryPolicy`（写操作永不重试）；`Cancellation` 协作取消 `session.wait`；`auto_start_core` 默认 `false`；阻塞门面 `BlockingClient`/`BlockingPluginClient` 与异步版共用实现。
- 仍不提供（设计边界，非缺口）：MCP `JsonSchema` 派生与本地默认会话解析；`source` 伪造/可选入口；任何 secret/keychain/MCP Token 读取或 Profile 文件直接访问；MCP Server 的 `mcp_server` 配置/鉴权逻辑。
- 原缺口状态（均已实现）：`session_logging`（查询 + 开关）、`session.read`（有界只读）、`plugin` 模块（`PluginOps` 管理 + `PluginClient` 绑定/权限查询）、`hooks` 模块（`HookFilter`/`HookEvent`）、`session_wait` 取消句柄（`Cancellation` + `cancelled`）、真实连接 Core 的示例 `crates/sdk/examples/plugin_hooks.rs`。

### 2.3 `crates/plugin` + `apps/core/src/plugins.rs`（Core Plugin Host）

- 模型：独立外部进程；`plugin.yaml` Manifest（`schema_version: 1`、`api_version: "1"`、id、runtime executable、`permissions`、`contributes`），目录发现（显式 `--plugin-dir` → `DOTTERM_PLUGIN_DIRS` → 用户目录 → 安装目录），默认不启用/默认拒绝，有效权限 = Manifest 声明 ∩ `global.yaml` `plugins.entries.<id>` 授权。
- 能力面（`crates/protocol`）：`PLUGIN_OPERATIONS = [session.list, session.snapshot, session.read, session.input, hooks.subscribe]`；事件 allowlist 仅观察型 Hook（`session.*`、`terminal.output`、`command.run`、`profile.saved/changed`、`theme/workspace.updated`、`hook.dropped`）。包含 `secret/keychain/keyring/credential/password/passphrase/vault/token` 的权限在 Manifest/global 配置阶段即报 error 并在运行期过滤。
- 生命周期：Core 在 `reload`/Profile watcher 触发时启动/停止插件进程；进程环境仅 `DOTTERM_PLUGIN_ID`/`DOTTERM_PLUGIN_DIR`/`DOTTERM_PLUGIN_API_VERSION`/`DOTTERM_SOCKET`，`CREATE_NO_WINDOW`，stderr 丢弃，stdout 逐行 JSON（单行 ≤64 KiB，非 JSON 忽略，超限按协议错误重启）；握手 `hello`→`ready`；动作 `action`→`action_result`，单插件串行（并发返回 `plugin_busy`），`runtime.timeout_ms` 超时终止并有限次退避重启；Core 优雅退出 `stop_all()`。
- Core 侧权限强制（`apps/core/src/rpc.rs`）：插件连接须先 `system.hello { client_source: "plugin" }` + `plugin.hello`；绑定后按有效权限逐请求校验；Profile / 会话生命周期 / 命令 / 插件管理请求一律 `permission_denied`；`session.input` 来源强制为 `plugin`；所有插件请求写审计记录（无输入载荷/秘密）。
- 贡献：声明式 actions/toolbar/status_bar/quick_commands/profiles/themes/icons；GUI 仅在存在合法 `session_toolbar_more` 项时显示“更多”菜单，不加载插件 UI 代码。

### 2.4 分发现状

- `scripts/packaging/package-windows.sh` 只打包 `dotterm-gui.exe`、`dotterm-core.exe`、`bin/dotterm.exe`；**未打包 `dotterm-mcp-server.exe`**。安装版通过 `bin/dotterm.exe mcp`（CLI 内嵌 mcp-server 库）提供 stdio MCP；独立 `dotterm-mcp-server.exe` 目前主要面向开发/直接运行场景。
- `docs/14-naming-and-packaging.md` §2 的安装布局也仅包含上述三个二进制。

## 3. 问题①：MCP Server 能否作为“内置插件”由 Core Plugin Host 管理？

**结论：不能直接作为 v1 插件托管，也不建议为此扩展宿主。**

1. **生命周期与控制关系相反**：
   - stdio MCP 由外部 MCP Host（Claude Desktop/Cursor/脚本）作为子进程拉起，stdin/stdout 属于 Host；Core 无法代替 Host 提供 stdio 通道。若由 Core 启停 stdio MCP，它没有可用的 stdin 来源，且 Host 退出/重启时进程归属混乱。
   - HTTP MCP 是用户/运维独立启停的常驻服务；插件生命周期是“`global.yaml` 启用→Core 启动进程→状态机重启/停止”，且 Core 优雅退出会 `stop_all()` 插件进程。MCP 要求“MCP 进程崩溃/退出不影响 Core 与 Session，Core 退出也不应依赖 MCP”（docs/08 §1、§7），方向相反而非一致。
2. **协议不兼容**：Plugin Host 的 stdio 是 Core 主动下发的 `hello`/`ready`/`action`/`action_result` 行 JSON；MCP stdio 需要完整 MCP JSON-RPC（`initialize`、`tools/list`、`tools/call`、取消通知等）。Core 目前与 rmcp/axum 完全隔离（`apps/core/Cargo.toml` 无 rmcp/axum），docs/02 §2.3 也明确 Core 不实现 MCP 协议/传输。
3. **权限面冲突**：MCP 的 16 个工具包含 Profile 读取/保存、会话打开/关闭/聚焦/重连/录制/resize、命令执行等；而插件 v1 只开放 5 个操作且硬禁止 Profile/Lifecycle/Command 管理（`plugin_decision` 返回 `permission_denied`）。让 MCP 走插件权限模型必须把插件 allowlist 扩大到完整操作目录，直接破坏 docs/15 §6.4 的“精选能力面/最小权限”设计。
4. **来源语义冲突**：MCP 工具输入/命令必须以 `source=mcp` 审计（docs/08 §5/§8、MCP e2e 断言）；插件连接固定 `source=plugin` 且 `session.input` 被 Core 强制改写为 `plugin`。二者无法同时满足，除非给插件开“可选中 MCP 身份”的特例，违背“source 由适配器固定、不可伪造”（AGENTS §1、docs/02 §5）。
5. **密钥/鉴权边界**：HTTP MCP 需要从 keychain 读取 `mcp_server.http.auth.token_secret` 并校验 Bearer；插件权限模型对 `token/secret/keychain` 是硬禁止，Plugin Host 也不应把 Token 交给插件进程。若把 HTTP MCP 挪进 Core，则 Core 要持有 HTTP 服务与 Token 生命周期，增加常驻端口、认证攻击面与密钥接触面，违背“Core 薄、MCP 独立薄客户端”的进程边界。
6. **体积/编译耦合**：Core 当前 release 体积约 18 MB（默认配置，见 [19-release-size-optimization.md](19-release-size-optimization.md)）；引入 rmcp + axum + schemars + HTTP/TLS 栈会增加 Core 体积、依赖面与构建时间，并把 MCP 的 panic/依赖升级风险带入 daemon。

**可替代的“内置”含义**（不需要插件机制）：

- **随包分发/发现**：决定是否把 `dotterm-mcp-server.exe` 加入安装布局，或文档/安装脚本统一引导 MCP Host 使用 `bin/dotterm.exe mcp --profile <id>`（当前已可用、零新增二进制）。
- **内置官方插件目录**：`default_plugin_dirs` 已支持 `<core 可执行文件目录>/plugins`；官方插件可作为随包数据/可执行文件放在该目录（仍默认禁用、需用户授权）。这适合通知/日志类扩展，不适合 MCP 入口。
- **管理面**：如需展示 MCP 状态，GUI 只能展示运行状态（docs/08 §1），不应把它等同于 Core 插件列表。

## 4. 问题②：能否/应否基于 `dotterm-sdk` 重写 MCP Server？

**结论：不应该重写；MCP 保持直接基于 `core-client`，SDK 与 MCP 是同一共享层的两个适配器。**

理由与数据：

1. **统一操作层目标已经实现**：MCP 的所有业务操作都经 `dotterm-core-client`（参数结构、`target` 解析、snapshot 文本化、`session.wait` 轮询、输入编码、错误码、权限策略）；SDK 也只是 `AsyncClient` 的 typed 封装（`crates/sdk/src/ops.rs` 注释明确“delegates … to dotterm-core-client，不能漂移”）。再叠一层 SDK 不会减少重复代码，只增加映射层。
2. **SDK 的定位与 MCP 核心需求不同**（原列缺口已在 2026-12-25 补全，但以下边界仍在）：
   - `session_logging`、`session.read`、`session_wait` 取消（`Cancellation`）、`plugin`/`hooks` 模块已实现，**不再**是重写理由；
   - MCP 的参数 JSON Schema 来自 `core-client` 参数结构 + `schemars`；SDK 的 options 是稳定 builder 类型且无 `JsonSchema`，重写需要重复 schema 或让公共 SDK 耦合 schema 生成；
   - MCP 的 `ServerContext` 本地默认会话/焦点回退解析与 `--background` 覆盖属于 MCP 适配器语义，SDK 只接受显式 `session_id`/选项，不内置该状态；
   - 插件绑定/握手已由 `PluginClient` 提供，但它是**插件权限面**（仅 `session.list/snapshot/snapshotSlice/read/input` + hooks），不是 MCP 的完整操作面。
3. **来源固定冲突**：`dotterm_sdk::Client` 硬编码 `ClientSource::Sdk`（`source()` 固定 `"sdk"`），`PluginClient` 硬编码 `ClientSource::Plugin`；MCP 必须记录 `source=mcp`（MCP e2e、Core 审计、docs/08 验收）。若为迁移在 SDK 上加 `source` 参数/构造器，任何外部 SDK 调用方都可伪造 `cli`/`mcp`/`plugin` 来源，直接违反 AGENTS §1 与 docs/02/15 的不可伪造约束。SDK 不提供 `mcp` 身份入口是设计选择，不是待补能力。
4. **配置/认证/密钥不属于 SDK**：MCP 需读取 `global` Profile 的 `mcp_server` 段（经 Core `profile.show` + 本地 `profile` 解析）、用 `dotterm-secrets` 解析 keyring Token、承载 rmcp 传输与 HTTP 中间件；docs/15 §8 明确 SDK/Plugin/Hook 不提供任何 secret/keychain 入口。把 MCP 认证塞进 SDK 会破坏公共 SDK 的安全契约。
5. **体积/依赖无收益**：SDK 依赖 `core-client`；MCP 改用 SDK 后依赖集合（rmcp、axum、schemars、profile、secrets）基本不变，`dotterm-mcp-server.exe` 与 `dotterm.exe` 体积不会下降。
6. **错误与控制粒度**：MCP 的 `ToolError` 需要保留 `ClientError.extra` 细节、`authorize` 双重校验、本地默认会话语义、`--background` 覆盖等；通过 SDK 的 `SdkError` 再映射会丢失或增加转换成本。

**低风险收敛建议（可选，不改变边界）**：

- 维持 “`core-client` = 唯一共享操作层；CLI / MCP / SDK / GUI 是适配器”。可在 docs/02 §2.5 补一句显式说明：MCP 与 SDK **并行**适配 `core-client`，SDK 不是 MCP 的内部依赖。
- 把 MCP 侧可复用的纯逻辑（`ServerContext` 默认会话/打开的会话跟踪、工具参数校验、工具错误映射）保留在 `apps/mcp-server` 库中；目前 `apps/cli` 已通过库复用 `run_stdio_blocking`，无需再拆 crate。
- **补齐 SDK（真正有用户价值）**：新增 `session_logging`、`session.read`、`plugin`（`plugin.hello` 绑定、Manifest digest/API 版本、granted 权限查询）与 `hooks`（订阅/过滤/`HookEvent`）模块，使第三方插件可以按 docs/15 的承诺“通过 SDK 连接 Core”，而不是只能手写 IPC/stdio。新增能力只增不改，保持 `source` 固定为 `sdk`/`plugin`。
  - 实现注意：Core 将插件身份绑定在**单条 IPC 连接**上（`system.hello {client_source: "plugin"}` → `plugin.hello`），而 `AsyncClient` 当前多数操作“每次调用新建连接且不发送 `system.hello`”（仅 `handshake`/`system_status` 发送）。因此 SDK 的 plugin 模式需要为每次操作连接执行 `system.hello + plugin.hello`（额外往返）或新增持久的插件连接通道；同时确保插件连接可调用的操作严格受 Core 有效权限约束（Core 已强制 `session.input` 来源为 `plugin`、拒绝 Profile/Lifecycle/Command 管理）。
- 若未来确实希望“单一入口启动 MCP”：已有 `dotterm mcp`（stdio）即可；HTTP 仍用独立 `dotterm-mcp-server --transport http`，不建议由 GUI/CLI 常驻管理。

## 5. 问题③：CLI / 其它组件是否适合插件化？

| 组件 | 是否适合插件化 | 理由 |
| --- | --- | --- |
| `dotterm` CLI | 否 | 用户主入口与本地网关：负责自动拉起 Core、本地 secret/profile/plugin 管理命令、`gui`/`mcp` 启动；插件默认拒绝 Profile/Secret/生命周期权限，也不能承担“Core 未运行时拉起 Core”的职责。CLI 复用 `dotterm-mcp-server` 库提供 `dotterm mcp` 是合理的进程内集成。 |
| `dotterm-gui` | 否 | GPUI 进程；docs/03/AGENTS 硬性原则要求不加载插件 UI/DOM 代码，仅渲染声明式贡献；GUI 崩溃/布局/主题不交给外部插件。 |
| `dotterm-core` | 否（不可插件化） | 唯一事实来源、组合根；插件代码永不进入 Core 进程（docs/15 §1.2）。 |
| 官方/内置扩展 | 是（用既有插件 v1） | 桌面通知、日志转发/导出、状态栏/工具栏数据、主题/图标/Profile 模板/快速命令、观察型 Hook 等轻量能力，可由 `<install>/plugins` 目录随包提供，仍默认禁用、由 `global.yaml` 显式授权；无需新宿主机制。 |
| CLI 静态链接 mcp-server 库（体积优化） | 可选后续 | 当前 `bin/dotterm.exe`（12.37 MB）因 `dotterm mcp` 链接 rmcp/axum/secrets 等。备选：`dotterm mcp` 改为 exec sibling `dotterm-mcp-server.exe`。前提是安装布局加入该二进制，并保持 stdout 纯 MCP、stderr JSON 错误、不拉起 Core、退出码语义一致；且 `cargo build --workspace` 下 feature 统一仍可能保留依赖（除非按包构建）。收益约数 MB，但增加部署/测试面，**本轮不做**。 |

## 6. 分阶段实施建议

- **阶段 A（本轮，不改代码）**：在文档中固化边界：MCP Server 不是插件；CLI/GUI 不是插件；统一层是 `core-client`（MCP/SDK 并行适配，不互相依赖）。
- **已完成（2026-12-25）**：`dotterm-sdk` 补齐 `session_logging`、`session.stats/history/read/snapshotSlice`、`profile.read/watch`、`dataPlane`、`plugin` 模块（`PluginOps` 管理 + `PluginClient` 的 `system.hello source=plugin` + `plugin.hello` + 授权查询 + 受限操作）与 `hooks` 订阅（`HookFilter`/`HookEvent`/`HookDropped`/`TerminalOutputBatch`）、`Cancellation` 取消语义、阻塞门面；新增真实使用 SDK 连接 Core 的示例 `crates/sdk/examples/plugin_hooks.rs`；扩展 SDK×Plugin Host/real-Core e2e（`scripts/e2e/run-sdk-e2e.sh`）与 fake-Core 集成测试。保持 `source` 固定（`sdk`/`plugin` 两个独立入口），`secret/keychain` 永不进入 SDK。覆盖矩阵见 docs/15 §4.4。
- **阶段 C（分发决策）**：确认安装布局是否增加 `dotterm-mcp-server.exe`：
  - 方案 1：继续只发 `bin/dotterm.exe`，文档统一写 MCP Host 命令为 `dotterm mcp --profile <id>`（当前 `package-windows.sh` 即此形态，零改动）；
  - 方案 2：安装包同时提供 `dotterm-mcp-server.exe`，便于直接配置 MCP Host 与独立 HTTP；需更新 `docs/14`、打包脚本、体积基线（+约 12.4 MB）。若采用，HTTP 模式仍由用户手动启停，Core 不托管。
- **阶段 D（可选评估）**：CLI 与 mcp-server 的依赖拆分（exec 或 feature 拆分）仅在确实需要压缩安装包时评估；先量化发布包体积目标与用户启动延迟，不建议为体积增加一套非库调用路径。

## 7. 风险与不做项

- 不做：~~Core 内嵌 rmcp/HTTP MCP~~（**已被用户新决策覆盖**：仅可选内嵌 Streamable HTTP，见顶部）；Plugin Host 托管 MCP 进程；扩展插件 allowlist 到 Profile 读写/会话生命周期/命令/插件管理；给 SDK 增加可伪造 `source` / secret 解析入口；MCP Client、MCP 管理面板、聊天 UI（AGENTS §1 / docs/08）。
- 风险（如强行插件化）：权限模型放宽导致审计与最小权限失效；Token 进入插件进程或 Core 扩大密钥面；stdio 生命周期被 Core 与 MCP Host 双重管理产生孤儿/误杀；Core 依赖膨胀与体积回退；现有 MCP e2e（stdio/HTTP、权限矩阵、来源 `mcp`、Bearer 鉴权、`core_unavailable` 等）断言需整体重写。
- 文档缺口（已处理）：`docs/15-plugin-sdk.md` §9 的 Phase 1/2/3 复选框、§4.4 覆盖矩阵与 §7.4/§7.5 实际 API 已由 2026-12-25 补全同步；本调研不修改 `docs/PROGRESS.md`/`CHANGELOG.md`。
