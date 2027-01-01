---
id: 06-mcp-server
title: "MCP Server"
summary: "对外 MCP Server 的 34 个工具、stdio 与内嵌 HTTP、安全配置与权限审计"
type: spec
status: current
order: 6
updated: 2027-01-01
---

# MCP Server

## 1. 边界

本产品作为 **MCP Server**，向外部 Agent（Claude、Cursor、脚本化 Agent 等）暴露受控的终端操作能力；不实现 MCP Client，不连接外部 MCP Server，不提供 MCP 管理面板或聊天 UI。

MCP Server 的业务实现位于共享库 **`crates/mcp-server`**（`rabby-mcp-server`，rmcp Server），本质上是 Core 的一个薄客户端，与 CLI 共用同一套操作层（见 `02-architecture.md` §2.5），禁止绕过 Core 直接读写 Profile、PTY 或文件。

**唯一两种入口**：① **Streamable HTTP 内嵌 Core**：`global.mcp_server.http.auto_start: true` 时由 Core 在本进程内复用 `crates/mcp-server` 库启动 `/mcp` 监听并自连 IPC（固定 `source=mcp`）；② **stdio 由 `rabby mcp --json`（CLI 子命令，必须显式 `--json`）提供**：CLI 不链接 MCP 依赖栈，而是启动同源的 `rabby-daemon --mcp-stdio` 内部模式运行同一库的 stdio 适配器（不启动 Core daemon/socket），由 MCP Host 作为子进程拉起。不带 `--json` 的 `rabby mcp` 只打印人类可读用法提示并非零退出。不再提供独立的 `rabby-mcp-server.exe` 或外部手动 HTTP 进程。

  ```text
  External Agent / MCP Host
          │  MCP (stdio / Streamable HTTP)
          ▼
  ┌───────────────────────────────┐   ┌──────────────────────────────┐
  │ rabby mcp --json → daemon --mcp-stdio │   │ Core 进程内 embedded HTTP      │
  │  嵌入 crates/mcp-server 库      │   │  复用同一 rmcp 工具库 + 安全守卫 │
  └───────────────┬───────────────┘   └───────────────┬──────────────┘
                  │  共享操作层（core-client，source=mcp） │（本地 IPC 自连，source=mcp）
                  ▼                                   ▼
  Core (IPC) ── Profile Registry / Session Supervisor / Terminal Actors / Secrets
  ```

- **唯一身份：MCP Server。** 对外暴露 Tools（可选 Resources/Notifications），把调用转成与 CLI 完全一致的 Core 操作。
- **GUI 设置页**：设置→MCP 提供 3 个 Tab（基本 / 访问控制 / 会话绑定），可查看服务状态并执行启动/停止/重启、查看当前认证连接（IP/时长/最近活动/请求数）与复制 JSON 配置；`rabby daemon status` 同样提供 `mcp_http` 状态（§4.4）。stdio 分段预览/复制的 `mcpServers` JSON 使用 `"args": ["mcp", "--json"]`。
- **不持有运行状态。** `rabby mcp --json` stdio 子进程崩溃或退出不影响 Core、Session 与终端输出；嵌入式监听异常/超时/取消/超大请求被限制隔离，不得拖垮 Core 或影响终端 I/O。
- **不直接读盘。** Profile 解析、校验、继承、秘密解析全部由 Core 负责；MCP Server 只经 IPC 调用 Core；嵌入式监听同样自连 IPC（settings 由 Core 按同一 YAML 解析逻辑读取，Tool 调用仍全部经 Core RPC）。HTTP Token 与 keychain 读取除外（§4）。

## 2. 进程与架构

`crates/mcp-server`（共享库）+ 两个宿主入口：

1. **stdio**：`rabby mcp --json [--socket <sock>] [--profile <id>] [--close-on-exit] [--background]` 由 MCP Host 作为子进程拉起；**必须显式带 `--json`** 才会运行 stdio MCP（不带时打印人类可读用法提示并退出非零，且不启动 Core）；CLI 通过共享 `core-client` 端点解析（显式 `--socket`/`RABBY_SOCKET` → 发现文件中的唯一 daemon endpoint → 默认 per-user socket；绝不 spawn）连接已有 daemon，并转发至同目录/安装布局的 `rabby-daemon --mcp-stdio`（共享库 stdio 适配器，不启动 Core daemon/不参与 daemon 锁），stdin/stdout 走 MCP JSON-RPC，日志写 stderr。
2. **Streamable HTTP**：由 Core 进程内嵌监听（`mcp_server.http.auto_start`）；不再提供独立 HTTP 二进制。
3. 工具调用全部经共享操作层 `core-client` 转成 Core RPC（`source=mcp` 由适配器固定，不可伪造）。
4. 优雅关闭：stdio 进程停止接受新调用并断开 Core（默认不关闭已打开 Session，`--close-on-exit` 才关闭）；Core 退出时停止内嵌监听并释放端口。

启动方式（示例）：

```bash
# stdio（MCP Host 子进程命令；必须显式 --json；需 Core 已运行，绝不自动拉起 Core）
rabby mcp --json --profile dev-server
rabby mcp --json --profile dev-server --background

# Streamable HTTP：在 global.yaml 配置后随软件启动
# mcp_server: { enabled: true, transports: [streamable-http], http: { auto_start: true, bind: 127.0.0.1:8787, auth: { token_secret: "<64 位随机 base64 Token>" } } }
```

- **MCP 服务默认禁用**：`mcp_server.enabled` 缺省为 `false`（`McpServerSettings::default()`、GUI 设置页表单与 `global.yaml` 未配置 `mcp_server` 时一致）；需在设置 → MCP 手动开启或显式写入 `enabled: true` 后，stdio 与嵌入式 HTTP 传输才可用。
- 嵌入式模式：在 `global.yaml` 设置 `mcp_server.http.auto_start: true`（并满足 `enabled: true`、`transports` 含 `streamable-http`、合法 `token_secret`），软件启动时自动在进程内监听 `http://<bind>/mcp`；默认 `auto_start: false`。GUI 设置页「基本」页包含三张卡片：「MCP 服务」（启用开关与 HTTP 服务状态/启停合并）、「监听与认证」（监听地址与端口拆分输入，默认 127.0.0.1 / 8787，默认生成 64 位随机 Token 并在输入框内提供显隐/重新生成，防抖校验即时写回，无保存按钮）、「客户端接入」（分段切换 HTTP 常驻服务 / stdio 子进程，分别展示 `mcpServers` JSON 配置并提供「复制配置」）；「MCP 服务」启用开关会联动写回 `enabled: true`、`transports` 同时包含 `stdio` 与 `streamable-http`、`auto_start: true` 并在缺失 Token 时生成有效 64 位 Token。临时抑制自动启动可使用 `rabby-daemon --no-mcp-autostart` 或环境变量 `RABBY_NO_MCP_AUTOSTART=1`。
- `rabby mcp --json --profile <id>`：**不负责启动 Core**；Core 已运行时直接连接，自动 `session.open` 指定 Profile 并将该会话设为默认，后续工具调用可省略 `session_id`；若 Core 未运行，立即返回结构化错误 `core_unavailable`（stderr JSON，stdout 保持干净）。不带 `--json` 的 `rabby mcp` 只打印面向人类的用法提示（说明需 `rabby mcp --json` 且不会启动 Core）并退出非零。
- **后台/非聚焦模式**：`rabby --background mcp --json --profile <id>`（或全局 `--background`）让启动默认会话与所有工具调用默认按 `background=true` 执行：不修改 Core focused session、不激活 GUI 标签/输入焦点、不抢占系统焦点；需要显式聚焦时调用 `session_focus`。
- **Core 启动边界（强约束）**：只有 GUI 与普通 CLI 命令可以在发现 Core 未运行时自动拉起 Core；`rabby mcp --json` 与嵌入式 HTTP 监听一律不得 spawn Core daemon/socket（`--mcp-stdio` 仅运行 stdio 适配器，不参与单实例锁/发现文件、不监听 socket；内嵌监听本身随 Core 生命周期）。
- `rabby mcp --json` 退出默认**不关闭**它打开的 Session；传 `--close-on-exit` 才关闭。
- 人用无 GUI 模式可提供 `rabby attach <session|profile>`（无 GUI 实时终端交互流：snapshot + `terminalDelta` 推送、行输入转发；`--no-input` 只读），与 MCP/CLI 共用共享操作层；与 MCP 协议无关，不是 Agent 入口。

## 3. 传输

| 传输 | 适用场景 | 默认地址 | 认证 |
| --- | --- | --- | --- |
| `stdio` | MCP Host 拉起本地子进程 | stdin/stdout，日志只写 stderr | 本地进程信任（由宿主/OS 权限隔离） |
| `streamable-http` | 本地工具/多 Agent/脚本连接 | `127.0.0.1:8787` | **必须** `Authorization: Bearer <token>` |

要求：

- HTTP 默认只绑定 `127.0.0.1`；试图绑定非 loopback 地址时必须显式配置 `mcp_server.http.allow_non_loopback: true` 且提供合法 Token，否则 Profile 诊断报错且运行期拒绝启动；开启后仍记 warning，要求通过反向代理/TLS。
- Token 来源为 Profile 的 `mcp_server.http.auth.token_secret`：可为 `secret://` 引用（经 `secrets` 读取 keyring）或随机生成的 64 位 base64 明文 Token（由 GUI 设置页生成，存于 `global.yaml`）；运行时仅在内存中校验，不写日志、不出现在错误消息、响应或状态中。明文 Token 须为高熵 base64（≥43 字符、≥12 种字符），弱口令被拒绝。
- 校验使用常量时间比较；缺失/非法 Token 返回 HTTP 401。
- 非 loopback 使用应通过反向代理/TLS；首版不内置 TLS 终结。
- 请求体大小、并发、超时、每 IP 速率（可选）及 IP/CIDR、Host、Origin 访问限制均可配置且带安全默认（§4.1–§4.2）；超限/拒绝返回结构化错误。
- stdout 只能输出 MCP 协议消息（stdio 模式），日志/诊断输出到 stderr。

## 4. 认证与 Token

- **stdio**：由 MCP Host 启动本地子进程，视为当前用户信任边界；不要求 Token。
- **Streamable HTTP**：
  - 必须配置 `mcp_server.http.auth.token_secret`：可在 GUI 设置页点击「生成」得到 64 位随机 base64 Token（384 bit CSPRNG，明文写入 `global.yaml`），或使用 `secret://` 引用（如 `secret://mcp/server/token`）；未配置 Token 时 HTTP 传输不可用（拒绝启动）。
  - 客户端请求需携带 `Authorization: Bearer <token>`。
  - 使用 keychain 方式时可通过 CLI `secret set secret://mcp/server/token`（从 stdin/env 读取，不回显）生成/更新；GUI 设置页「客户端接入」的「复制配置」按当前 HTTP/stdio 分段复制对应 `mcpServers` JSON（HTTP 含监听地址与 Token/掩码语义，stdio 仅 `rabby mcp --json` 命令参数）。
  - 认证失败返回 401 且不泄露 token 是否存在等细节。
  - MCP Server 只能读取该 Token 进行校验，绝不通过任何 MCP Tool 返回 Token 或其它密钥值。

### 4.1 访问控制（IP/CIDR、Host、Origin、可信代理）

全部位于 `global.yaml` `mcp_server.http`，缺省即安全默认（字段定义/默认值/诊断见 `03-profile-spec.md` §12.1）：

- **IP 访问限制**（`http.access.allow` / `deny`）：支持单 IP 与 IPv4/IPv6 CIDR。`allow` 省略或为空时默认只允许 loopback（`127.0.0.1/32`、`::1/128`）；`deny` 永远优先于 `allow`；校验基于真实 TCP peer 地址（IPv4-mapped IPv6 归一化匹配）。拒绝统一返回 403 `{"code":"forbidden","message":"request is not allowed"}`，不暴露策略。
- **可信代理**（`http.access.trusted_proxies`）：默认空 = 完全忽略 `X-Forwarded-For`。仅当真实 TCP peer 命中可信代理规则时才解析该头，并从右向左跳过可信代理、取第一个不可信跳作为有效客户端 IP（防止伪造最左值绕过）；链路非法条目按拒绝处理（fail closed）。
- **Host 防护**（`http.access.allowed_hosts`）：校验 `Host` 头防 DNS rebinding。默认按 `bind` 推导（bind IP，loopback 时附 `localhost`）；可配置允许列表（`host` / `host:port` / `[v6]` / `[v6]:port`）。缺失/非法 Host 返回 400，不匹配返回 403。
- **Origin 防护**（`http.access.allowed_origins`）：有 `Origin` 头时必须命中允许列表，默认空 = 拒绝所有跨源 Origin；无 `Origin` 头的非浏览器客户端不受影响。**CORS 默认关闭、不反射任意 Origin**，也不返回 `Access-Control-Allow-*` 头。
- 检查顺序：真实对端/代理链 IP → Host → Origin → 每 IP 速率 → 并发 → 请求超时 → Bearer 鉴权 → 请求体上限 → MCP 服务；拒绝均使用统一 JSON 且 `Cache-Control: no-store`、无 `Set-Cookie`。

### 4.2 限额与滥用防护

`mcp_server.http.limits`（缺省值即安全默认，非法/越界在诊断报错且运行期拒绝监听）：

| 字段 | 默认 | 范围 | 超限行为 |
| --- | --- | --- | --- |
| `max_body_bytes` | 2 MiB | 1024–16777216 | 413 Payload Too Large（axum 与 rmcp 双层限制） |
| `max_concurrent_requests` | 32 | 1–1024 | 503 `overloaded` |
| `request_timeout_ms` | 120000 | 1000–600000 | 408 `request_timeout` |
| `rate_limit_per_minute` | 0（关闭） | 0–60000 | 429 `rate_limited`；按有效客户端 IP 令牌桶，burst = 每分钟上限 |

### 4.3 嵌入式监听生命周期与热更新

- **启动**：软件启动时读取 `global.mcp_server`（同一 YAML-only 解析；不依赖外部进程）。`enabled` 默认 `false`；只有 `enabled: true` + `streamable-http` + `auto_start` 全部满足才监听，否则状态为 `disabled`/`stopped`。`--no-mcp-autostart` 或 `RABBY_NO_MCP_AUTOSTART=1` 强制 `disabled`。
- **Token 解析**：明文高熵 Token 直接载入内存；`secret://` 引用复用 `rabby-secrets` 从 keychain 解析；缺失或不可解析时跳过监听，记录 `mcp_http_token_unavailable`（或配置缺失 `mcp_http_token_required`），状态 `failed` 且软件继续正常运行。
- **启动失败**：配置非法（`mcp_http_config_invalid`）、非 loopback 未显式允许（`mcp_http_non_loopback_not_allowed`）、端口占用/绑定失败（`http_bind_failed`）均不崩溃 Core，记录结构化日志与状态 `failed` + `error`（绝不含 Token）。
- **热更新与手动控制**：`global` Profile 变化（`profile.save` 或 Profile watcher 外部编辑）后重新评估：配置等价且监听健康则保留；需要变更时先停止旧监听（取消 + 最多 2s 等待 + abort 强制释放端口）再按新配置启动/重绑端口，刷新 IP/Host/Origin/限额/可信代理；禁用或非法配置则停止监听。`mcp.httpControl` 支持手动 `start`/`stop`/`restart`（手动状态保留到下一次显式操作或 Core 重启）；权限 `mcp_server.permissions` 按 Profile revision 缓存校验（每次工具调用先查轻量 `profile.revision`，变更即重新读取/解析），无需重启监听。GUI 点击「启动服务」时会先按启用联动补齐并持久化 `enabled` + `transports: [stdio, streamable-http]` + `http.auto_start` + 合法 Token（默认 `global.yaml` 没有 `mcp_server` 段时不会因 `mcp_transport_disabled` 失败），保存成功后再调用 `mcp.httpControl start`。
- **退避与隔离**：监听任务在 tokio 任务中运行，异常退出记录 `mcp_http_server_error` 并把状态置为 `failed`，不影响 Core IPC/终端会话；请求处理受并发/超时/体量限制，取消与超大请求不会拖垮 Core。
- **优雅退出**：Core shutdown 先停止 HTTP 监听（`MCP_HTTP_SHUTDOWN_TIMEOUT = 2s` 上限；超时 abort 监听任务并强制释放端口，记录日志与超时计数），再停止插件、保存状态并关闭会话；在途/挂起 HTTP 请求不能无限期挂死 Core；嵌入式监听没有 `--profile` 默认会话，不会关闭用户会话。
- **与 stdio 关系**：嵌入式 HTTP 与 `rabby mcp --json`（`rabby-daemon --mcp-stdio`）共用 `crates/mcp-server` 的工具实现、`core-client` 操作层、权限策略、Bearer 校验与访问守卫（`crates/mcp-server/src/security.rs`），HTTP 依赖通过 `http` feature 只编入 Core/daemon，CLI 不携带 `rmcp`/`axum` 依赖栈。

### 4.4 状态、控制与当前连接（`rabby daemon status` / `mcp.httpStatus` / `mcp.httpControl`）

- `mcp.httpStatus` 返回 `Response::McpHttpStatus` 中的一条状态（`id: "embedded"`, `transport: "streamable-http"`, `enabled`, `auto_start`, `state`(disabled/starting/connected/failed/stopped), `connected`, `bind`, `error`, `connections`）。
- `connections` 由认证后中间件按客户端 IP + User-Agent 汇总（`remote_addr`, `duration_seconds`, `idle_seconds`, `requests`），仅内存保存、监听停止即清空，**绝不含 Token/请求体或除 User-Agent 外的请求头**。
- `mcp.httpControl`（`action: start/stop/restart`）操作嵌入式监听并返回最新 `Response::McpHttpStatus`；绑定失败（如端口占用 `http_bind_failed`）返回 `state: failed` + 脱敏错误，由 GUI 转为可操作提示，不崩溃 Core。
- `rabby daemon status --json` 输出 `"mcp_http"` 对象（含 `connections`），**绝不含 Token**（默认文本模式同样展示状态/连接摘要，不含 Token）。

### 4.5 实现与代码复用（分层）

- Core 仅依赖 `rabby-mcp-server` **共享库**（`apps/core` → `crates/mcp-server` → `rabby-core-client` / `rabby-profile` / `rabby-secrets`，无环）；Core 不直接访问 `CoreState` 绕过操作层。CLI 的 `rabby mcp --json` 以薄 launcher 方式启动 daemon 的 `--mcp-stdio` 模式复用同一库，不再把 MCP 栈链接进 `rabby.exe`。
- 嵌入式监听使用 `ServerContext::new(core_socket, TransportMode::Http)`，工具调用经 `AsyncClient` 自连本地 IPC，固定 `ClientSource::Mcp`；`AsyncClient` 通过带请求 ID 多路复用的共享连接复用同一 IPC 连接（并发工具调用不交错帧，传输断开后下个请求自动重连；Core 对单连接请求顺序处理，长等待类工具使用独立事件连接）；参数/校验/错误码/权限/`session.input` 与 `command.run` 审计来源 `mcp` 与外部 MCP/CLI 完全一致。
- 安全守卫、Bearer 鉴权与限额在库层共享：`resolve_runtime_config`、`build_http_router_with_config`、`start_http_listener`；嵌入式 Core HTTP 使用该实现。
- 受控入口 `rabby-daemon --no-mcp-autostart` / `RABBY_NO_MCP_AUTOSTART` 仅作用于嵌入式自动启动。

## 5. 工具与 CLI 一致性（单一操作层）

MCP Tools 与 CLI **不是两套接口**：两者都是 `crates/core-client`（共享操作层）的薄适配器。

- **同一操作目录**：每个 MCP Tool 对应一个 canonical operation；CLI 子命令对应同一个 operation。
- **参数一致**：参数名（canonical 为 snake_case）、类型、枚举值、默认值、校验规则完全一致；CLI flag 只是 kebab-case 映射，不新增语义。
- **行为一致**：`target` 解析、`session.wait` 轮询、snapshot 文本化、超时、重试、错误码均复用共享操作层实现。
- **结果一致**：返回结构使用同一 DTO/字段；错误统一为 `{ "code": "...", "message": "..." }`（CLI JSON 与 MCP tool error 同码）。
- **来源固定**：`source` 由适配器自动填写（CLI → `cli`，MCP → `mcp`，SDK → `sdk`，插件 → `plugin`），调用方不可伪造；所有输入统一经 Core `session.input` / `command.run` 并记录审计。SDK（`rabby-sdk`）与 MCP/CLI 共用 `core-client` 操作层语义，错误码一致（docs/10）。
- **流式差异**：CLI 的 `session stream` 可持续输出；MCP 以 `session_snapshot` + `session_wait` 为主，流式事件后续可作为 MCP 通知/Resources 扩展，但不得改变核心操作语义。

### 5.1 Canonical Operations 与 MCP/CLI 对照

| Canonical operation | MCP Tool | CLI 命令 | 类型 |
| --- | --- | --- | --- |
| `system.status` | `terminal_status` | `daemon status` | 读 |
| `profile.list` | `profile_list` | `profile list` | 读 |
| `profile.show` | `profile_show` | `profile show` | 读 |
| `profile.validate` | `profile_validate` | `profile validate` | 读 |
| `profile.save` | `profile_save` | `profile save` | 写 |
| `session.open` | `session_open` | `session open` | 写 |
| `session.list` | `session_list` | `session list` | 读 |
| `session.focus` | `session_focus` | `session focus` | 写 |
| `session.reconnect` | `session_reconnect` | `session reconnect` | 写 |
| `session.logging` | `session_logging` | `session logging` | 写 |
| `session.close` | `session_close` | `session close` | 写 |
| `session.input` | `session_input` | `session input` | 写 |
| `session.resize` | `session_resize` | `session resize` | 写 |
| `session.snapshot` | `session_snapshot` | `session snapshot` | 读 |
| `session.wait` | `session_wait` | `session wait` | 读 |
| `session.read` | `session_read` | `session read` | 读 |
| `session.history` | `session_history` | `session history` | 读 |
| `session.stats` | `session_stats` | `session stats` | 读 |
| `session.logs.list` | `log_list` | `logs` | 读 |
| `session.logs.read` | `log_read` | `logs` | 读 |
| `session.logs.search` | `log_search` | `logs` | 读 |
| `command.run` | `command_run` | `command run` | 写 |

上表 22 项为 CLI 与 MCP 一致的 canonical operations；CLI 另有管理/本地命令（`daemon mcp <status|start|stop|restart>`、`profile create/delete/import`、`session open-dir/snapshot --format/stream`、`attach`、`plugin ...`、`gui`、`secret ...`）不属于 MCP canonical 工具目录，其中 Core 相关命令同样经 `core-client` 固定 `source=cli`，不改变上述 22 项一致的表述。CLI 默认输出人类文本，`--json` 输出与 MCP 一致的 DTO/错误码 JSON。

公共参数约定（CLI/ MCP 相同语义）：

- `session_id`：目标会话；MCP 省略时按 §5.4.1 的焦点规则解析
- `target`: `session`（默认）| `active` | `all-splits` | `session:<id>`
- 输入数据：`data`（文本）| `base64`（原始字节）；CLI 额外支持 stdin 只作为输入方式，不改变 operation 参数
- 等待/超时：`timeout_ms`、`interval_ms`（`session_wait`）
- `background`：非聚焦/后台模式（默认 `false`）；CLI 使用全局 `--background`（可放在子命令前后），MCP 使用各工具参数 `background` 与服务端 `--background` 默认；语义与错误码完全一致
- `source`：由适配器固定，不接受外部传入覆盖

### 5.2 暴露的 Tool 行为要求

- `terminal_status`：Core 版本、uptime、会话数。
- `profile_*`：仅经 Core Registry；`profile_show` 返回原始 Profile 文本（其中仅含 `secret://` 引用，绝无明文秘密）；诊断含行列。
- `session_open`：按 Profile 打开 Local PTY / SSH / WSL / Serial / Telnet 会话；成功后自动成为 Core 聚焦会话并作为本 MCP Server 的默认会话。`background: true` 时不修改 Core focused session、不激活 GUI 标签/输入焦点，也不替换本 MCP Server 本地默认会话（需显式 `session_id` 访问，或同时传 `remember: true` 把该后台会话记为本服务默认；`--profile --background` 启动时仍把该会话设为服务默认）。
- `session_focus`：设置/查询 Core 当前聚焦会话（`session_id` 可选；省略即查询）。未知会话返回 `not_found`。显式聚焦始终生效，不受 `background` 影响。
- `session_reconnect`：同会话原地重连（local PTY/SSH/WSL/Serial/Telnet 均支持），保留同一 `session_id`、终端输出/滚动历史与 `seq`；已连接时幂等返回，重连中重复调用合并为一次尝试；失败进入 `Failed` 可再次重试；错误不含秘密。
- `session_logging`：查询或实时开关会话日志录制（`enabled` 省略=查询；true=开始、false=停止），写入安全会话日志目录（复用 `rabby-logging`；默认不记录输入；任何日志/错误不出现秘密/Token）。
- `session_read` / `session_history` / `session_stats`：有界的只读会话视图。`session_read` 只返回可见网格尾部（默认 50 行 / 8 KiB，上限 200 行 / 64 KiB；`filter` 只匹配可见屏）；`session_history` 返回可见屏之上的滚动历史（默认 200 行，上限 2000 行，支持子串 `filter`）；`session_stats` 只返回输入/输出/控制计数，不含终端内容。三者均接受 `background` 且不修改焦点。
- `log_list` / `log_read` / `log_search`：只读查询已录制的会话日志（`session.logs.list/read/search`）。默认关闭：只有 `global.mcp_server.log_access.enabled: true` 时才在 `tools/list` 公布并允许调用，否则隐藏且返回 `mcp_log_access_disabled`。`file` 必须是 Core 解析的会话日志目录内的相对路径（仅 `.log`/`.log.gz`，禁止绝对路径、`..`、隐藏文件与符号链接逃逸）；默认剥离 ANSI/OSC 控制序列；读取/搜索受最大行数、字节数、匹配数、上下文与总扫描量上限约束。日志内容可能包含程序输出，启用方需自行评估敏感信息暴露，权限策略仍对三个工具生效。
- `session_close`：关闭会话；关闭聚焦会话时 Core 自动回退到剩余已连接/存在会话，最后一个关闭后焦点清空。关闭非聚焦会话在 `background` 模式下不改变焦点。
- `session_input`：写入终端字节；`source = mcp`；支持 `target` 与会话路由；省略 `session_id` 默认发往服务默认/聚焦会话。`background: true` 保证不改变 Core 焦点与 GUI 标签（输入本身从不聚焦；建议显式 `session_id`）。
- `session_snapshot` / `session_wait` / `session_resize` / `session_list`：返回可见网格文本/元数据或等待匹配文本；只读或非聚焦操作，任何模式下都不改变 Core focused session / GUI 活动标签；相关工具接受 `background` 参数（与 CLI 全局 `--background` 一致）。`session_snapshot` 支持 `format=json` 与结构化 `lines`/`styles`；超时返回 `wait_timeout`，取消返回 `cancelled`（MCP 传输层按规范可能丢弃已取消请求的响应体）。
- `session_wait` 采用**事件订阅等待**：先查一次 snapshot，再用独立可见性过滤连接监听 `terminalDelta`/`terminalResync`，仅在事件唤醒时重新取 snapshot 判断匹配（加 deadline 最终检查）；`interval_ms` 仅在事件连接建立失败时作为降级轮询间隔（默认 100ms），不再固定 100ms 全视口轮询。除 `text` 外返回 `matched_line`、匹配位置上下各 `context_lines` 行的 `context`（默认 3，最大 20）与 `source`（`screen` 或 `history`）：当目标文本滚出可见屏但仍在最近滚动历史（约 1000 行）中、且在等待开始前的历史基线中不存在时，通过历史回退匹配（`source: "history"`）；等待开始前已存在的历史文本不会误匹配。
- 超时/取消实现：`core-client` 每次 IPC 请求默认 60s 超时（`ipc_timeout`，附 `timeout_ms`），避免 Core 卡死拖住工具调用；`session_wait` 的等待由 rmcp `CancellationToken` 驱动协作取消（取消/超时前中止事件等待并关闭事件连接），取消只停止等待，不撤销已发送到终端的输入。
- `command_run`：校验参数、按目标 Shell 转义、写入会话并记录审计；`source = mcp`。`background: true` 时不改变 Core 焦点 / GUI 标签（路由仍按 `target`/`session_id` 或服务默认解析）。
- 任何工具失败不得 panic；连接 Core 失败/请求错误均转换为结构化 tool error。

### 5.3 不得暴露的能力（硬禁止）

以下能力即使权限配置尝试开启也必须拒绝/不存在：

- 读取任何 `secret://` 对应的 keychain 明文、SSH 密码/passphrase、MCP Server HTTP Token、Profile 中引用的秘密值。
- 导出/批量读取密钥、环境变量中的秘密、返回包含秘密的原始错误/日志。
- 绕过 Core 直接访问文件系统、PTY、SSH 或修改 Core 内部状态。
- 其他未登记在操作目录中的隐藏后门工具。

`profile_show` 返回的 Profile 原文中 `secret://` 引用保留（不是秘密），任何明文秘密字段（如 `token_secret`/`password`）一律替换为 `"***REDACTED***"` 并在 `redacted_fields` 列出；任何 secret 解析 API 不在 MCP Tool 目录中。

### 5.4 完整 MCP 工具接口

所有工具结果均为 JSON；失败时 `isError=true`，正文为 `{ "code": "...", "message": "...", ...extra }`。参数 `snake_case`、未知字段直接拒绝（`invalid_argument`）。共 34 个工具（含 10 个 `sftp_*`、2 个 `scp_*` 与 3 个默认隐藏的 `log_*`；未开启日志内容访问时 `tools/list` 返回 31 个），CLI 与 MCP 共用 `crates/core-client`。所有工具都带 MCP `annotations`（`title` 与 `readOnlyHint` 等）。会话结果包含 Core 解析的 `display_name`（可重复，仅展示）与显式 `alias`；所有会话定位/工具参数仍只使用不可变 `session_id`（`session.rename` 为 Core RPC，供 GUI 标签重命名使用，不新增 MCP 工具）。

#### 5.4.1 会话焦点（focus）规则

"会话应该聚焦在什么地方"在 Rabby 中由 **Core 的聚焦会话（focused/active session）**统一决定，而不是由各客户端猜测：

1. `session_open` 成功后，新会话自动成为 Core 聚焦会话（GUI 打开新标签、CLI `session open`、MCP `session_open` 一致）；**`background: true` 时例外：不自动聚焦、不切换 GUI 活动标签、不改变 MCP Server 本地默认会话（除非同时传 `remember: true`，此时仅记为服务默认会话，仍不改变 Core 焦点/GUI）**。
2. `session_focus { session_id }` 显式设置焦点；`session_list` 返回 `focused_session_id`，`session_focus {}` 查询当前焦点。显式 focus 始终生效，即使服务端/命令启用 background。
3. 省略 `session_id` 的工具调用解析顺序：**显式 `session_id` > 本 MCP Server 默认会话（`--profile` / `session_open`（含 `remember: true` 的后台打开） / 显式 `session_focus`）> Core 当前聚焦会话**；都没有则 `invalid_argument`。`background: true` 时**不回退到 Core 当前聚焦会话**：必须显式提供 `session_id` 或已有服务默认会话，否则返回 `invalid_argument`（避免后台调用误写用户当前 GUI 焦点会话）。
4. `target: "active"`（`session_input` / `command_run`）与省略 `session_id` 使用同一焦点；`target: "all-splits"` 仍发送到所有已连接会话；显式 `session:<id>` 不受焦点影响。
5. 关闭聚焦会话时，Core 自动回退到剩余已连接会话（否则剩余第一个会话）；最后一个会话关闭后焦点清空（`focused: false, session_id: null`）。聚焦状态是运行时状态，不写入 Profile / runtime state 文件。
6. GUI 切换活动标签时同步 Core 焦点（`session.focus`），因此外部 Agent 的 `target: active` 会跟随 GUI 当前标签；GUI 关闭标签同样触发回退。
7. CLI：`rabby session focus [SESSION_ID]` 设置/查询；`rabby session list` 输出 `focused_session_id`；`--target active` 与 `command run` 默认目标遵循同一焦点。
8. `session_reconnect` / `session_logging` / `session_read` / `session_history` / `session_stats` 同样遵循“显式 `session_id` > 默认会话 > Core 聚焦会话”解析（`background: true` 时见规则 3）；重连不创建新会话/新标签，失败保留会话可重试。
9. **后台/非聚焦模式（CLI/MCP 一致）**：CLI 全局 `--background`（`rabby --background session open ...` 或放在子命令后）、MCP 工具参数 `background`（默认 `false`，未知字段拒绝）以及 MCP Server `--background` 默认；`background=true` 时 `session_open`/`session_input`/`command_run`/`session_snapshot`/`session_wait`/`session_read`/`session_history`/`session_stats`/`session_resize`/`session_close` 均不得修改 Core focused session、不得触发 GUI active tab/输入焦点切换或系统焦点变化；`session_focus` 为显式操作仍按调用生效。Core 不回显/不信任调用方 `source`。
10. 本 MCP Server 的默认会话只由 `--profile`、`session_open`（前台或 `remember: true`）与显式 `session_focus { session_id }` 更新；`session_list` 与 `session_focus {}` 查询不会把 Core 聚焦会话暗中收编为默认会话，`session_close` 仅在关闭的是当前默认会话时清除默认。

#### 5.4.2 工具清单与参数

| 工具 | 参数（`*` 必填） | 结果（关键字段） |
| --- | --- | --- |
| `terminal_status` | 无 | `version`, `uptime_seconds`, `session_count`, `protocol_version`, `capabilities`, `core_socket` |
| `profile_list` | 无 | `profiles[]`: `id`, `name`, `kind`, `favorite`, `diagnostic_error_count`, `diagnostic_warning_count` |
| `profile_show` | `id*` | `profile`: `id`, `path`, `format`(=`yaml`), `revision`, `content`（`secret://` 引用保留，明文秘密值替换为 `***REDACTED***`）；有脱敏时附 `redacted_fields[]` |
| `profile_validate` | `id*` | `diagnostics[]`: `severity`, `code`, `message`, `file`, `start_line/start_column/end_line/end_column`, `pointer` |
| `profile_save` | `id*`, `expected_revision*`, `content*` | `saved: true`, `id`, `revision`（旧 revision 返回 `revision_conflict`；`id: global` 返回 `profile_save_forbidden`） |
| `session_open` | `profile_id*`, `background`, `remember` | `session_id`, `profile_id`, `state`, `connection_type`, `profile_revision`, `display_name`, `alias` |
| `session_list` | 无 | `sessions[]`: `id`, `profile_id`, `state`, `connection_type`, `profile_revision`, `recording`, `display_name`, `alias`；`focused_session_id` |
| `session_focus` | `session_id`（省略=查询） | `focused`, `session_id`, `session`（存在时含会话信息） |
| `session_reconnect` | `session_id`（省略=默认/聚焦） | `accepted`, `session`（含 `id`, `state`, `recording` 等；同一 id/历史保留） |
| `session_logging` | `session_id`（省略=默认/聚焦）, `enabled`（省略=查询；true/false 开关） | `session_id`, `recording` |
| `session_close` | `session_id`（省略=默认/聚焦）, `background` | `closed: true`, `session_id` |
| `session_input` | `data` 或 `base64` 二选一；`session_id`, `target`, `append_cr`, `background` | `sent: true`, `session_id`, `target`, `bytes`, `source: "mcp"` |
| `session_resize` | `cols*`, `rows*`；`session_id`, `pixel_width`, `pixel_height`, `background` | `resized: true`, `session_id`, `cols`, `rows`, `pixel_width`, `pixel_height` |
| `session_snapshot` | `session_id`, `format`(`text`默认/`json`), `background` | `session_id`, `seq`, `revision`, `cols`, `rows`, `cursor{row,column}`, `text`；`format=json` 额外含 `lines`/`styles`；同时返回 second text content 便于 Agent 直接读取屏幕 |
| `session_wait` | `text*`；`session_id`, `timeout_ms`(默认10000), `interval_ms`(默认100), `context_lines`(默认3, 最大20), `background` | `matched: true`, `session_id`, `seq`, `revision`, `text`, `matched_line`, `context[]`, `source`(`screen`/`history`)；超时 `wait_timeout`，客户端取消 `cancelled` |
| `session_read` | `session_id`, `max_lines`(默认50, 最大200), `max_bytes`(默认8192, 最大65536), `filter`(最大256字节), `background` | `session_id`, `seq`, `text`, `line_count`, `byte_len`, `truncated`（只读可见网格；`filter` 只过滤可见屏） |
| `session_history` | `session_id`, `max_lines`(默认200, 最大2000), `filter`(最大256字节), `background` | `session_id`, `seq`, `revision`, `cols`, `total_lines`, `line_count`, `truncated`, `text`（可见屏之上的滚动历史，按最旧→最新输出） |
| `session_stats` | `session_id`, `background` | `session_id`, `stats{input_bytes, output_bytes, control_events, oob_events, oob_bytes}`（仅计数，无终端内容） |
| `log_list` | 无 | `dir`, `exists`, `files[]`: `name`(相对路径), `bytes`, `modified_ms`；`truncated`（只返回元数据；需开启 `log_access`） |
| `log_read` | `file*`(相对日志路径，`.log`/`.log.gz`), `max_lines`(默认200, 最大2000), `strip_ansi`(默认true) | `file`, `lines[]`: `line`(1-based), `text`；`text`, `line_count`, `total_lines`, `truncated`；同时返回 second text content 便于 Agent 直接读取 |
| `log_search` | `query*`(最大512字节), `case_sensitive`(默认false), `file`, `max_matches`(默认50, 最大500), `context_lines`(默认0, 最大20), `offset`, `strip_ansi`(默认true) | `dir`, `query`, `matches[]`: `file`, `line`, `text`, `before[]`, `after[]`；`scanned_files`, `scanned_bytes`, `truncated`, `next_offset`（新文件优先） |
| `command_run` | `profile_id*`, `command_id*`；`args{k:v}`, `session_id`, `target`, `background` | `sent: true`, `profile_id`, `command_id`, `target`, `source: "mcp"` |
| `sftp_open` | `session_id`（省略=默认/聚焦） | `session_id`, `path`, `files[]`（`name`, `path`, `is_dir`, `is_symlink`, `size`, `modified`, `mode`, `mode_string`） |
| `sftp_close` | `session_id`（省略=默认/聚焦） | `ok: true` |
| `sftp_list` | `path*`；`session_id` | `session_id`, `path`, `files[]` |
| `sftp_mkdir` | `path*`；`session_id` | `ok: true` |
| `sftp_rename` | `from*`, `to*`；`session_id`, `overwrite` | `ok: true` |
| `sftp_delete` | `path*`；`session_id`, `recursive` | `ok: true` |
| `sftp_upload` | `local_paths*`, `remote_dir*`；`session_id`, `overwrite` | `transfer`: `transfer_id`, `session_id`, `direction`, `source`, `target`, `transferred`, `total`, `state` |
| `sftp_download` | `remote_paths*`, `local_dir*`；`session_id`, `overwrite` | `transfer`（同上） |
| `sftp_transfers` | `session_id`（省略=默认/聚焦） | `transfers[]` |
| `sftp_cancel` | `transfer_id*`；`session_id` | `ok: true` |
| （SFTP 错误） | — | 远程 SSH 服务器拒绝 `sftp` 子系统时返回稳定错误 `sftp_unsupported`，message 提示可改用 `scp_upload`/`scp_download`（不自动回退；连接/TCP/认证/握手失败为 `sftp_connect_failed`） |
| `scp_upload` | `local_paths*`, `remote_target*`；`session_id`, `recursive`, `preserve_times` | `transfer`（SCP v1 `scp -t`，无 GUI） |
| `scp_download` | `remote_paths*`, `local_target*`；`session_id`, `recursive` | `transfer`（SCP v1 `scp -f`，无 GUI） |

输入参数补充：

- `session_input.data`：字面文本；默认追加 CR（`\r`），`append_cr: false` 可关闭（输入框/单字符场景）。
- `session_input.base64`：原始字节按 Base64 解码后原样写入（不追加 CR），与 `data` 互斥。
- `target`: `session`（默认，解析到 `session_id`/焦点）| `active`（聚焦会话）| `all-splits`（所有已连接会话）| `session:<id>`。
- `session_resize` 的 `cols`/`rows` 必须 >0；像素宽高可省略（0）。
- `background`：各会话工具可选布尔（默认 `false`，schema 不是必填）；服务端 `--background` 开启时任何调用等效 `background=true`；显式 `session_focus` 始终聚焦。CLI 的全局 `--background` 与 MCP 参数同名同义，二者都经 `core-client` 校验并传同一 `background` 字段。

#### 5.4.3 编辑 Profile（读-改-写）

MCP 没有单独的"编辑"工具，编辑通过 `profile_show` → 修改 YAML 文本 → `profile_save` 完成，并用 `expected_revision` 做乐观锁：

```json
// 1) 读取当前内容与 revision
{"name": "profile_show", "arguments": {"id": "dev-server"}}
// → {"profile": {"revision": 3, "content": "schema_version: 1\nid: dev-server\n...", "format": "yaml", ...}}

// 2) 保存完整 YAML（content 必须为整份文档）
{"name": "profile_save", "arguments": {
  "id": "dev-server",
  "expected_revision": 3,
  "content": "schema_version: 1\nid: dev-server\nname: Dev Server (edited)\nconnection:\n  type: ssh\n  ...\n"
}}
// → {"saved": true, "id": "dev-server", "revision": 4}

// 3) 可选校验（语法/Schema/语义诊断）
{"name": "profile_validate", "arguments": {"id": "dev-server"}}
// → {"diagnostics": []}
```

- 若磁盘已被其他客户端/GUI 修改，`profile_save` 返回 `revision_conflict`，不会覆盖；重新 `profile_show` 合并后再保存。
- `profile_save` 只保存已存在的非 `global` Profile（新建请在 GUI/CLI `profile import` 完成）。`global` Profile 保存 MCP 权限、会话访问与 HTTP Token，禁止经 MCP 修改（返回 `profile_save_forbidden`），请在设置界面或 CLI 中编辑。
- `profile_show` 返回前会脱敏明文秘密字段（`token_secret`/`password`/`passphrase`/`*_secret` 等替换为 `***REDACTED***` 并在 `redacted_fields` 列出），`secret://` 引用保持原样。
- 保存后 Core 通过 `profile.changed` 事件让 GUI 与后续会话使用新内容；秘密字段仍只允许 `secret://` 引用，明文值不会出现在读取/保存/错误中。

#### 5.4.4 一整串调用示例（打开→聚焦→编辑→输入输出→关闭）

```text
1. session_open {"profile_id":"local-dev"}                 → {"session_id":"s-1", ...}        (自动聚焦 s-1)
2. session_focus {}                                       → {"focused":true,"session_id":"s-1"}
3. session_focus {"session_id":"s-2"}                     → {"focused":true,"session_id":"s-2"}  (切到已有会话)
4. profile_show {"id":"local-dev"} → 修改 → profile_save  (乐观锁编辑配置)
5. session_input {"data":"echo READY_42"}                 (省略 session_id → 聚焦 s-2)
6. session_wait {"text":"READY_42","timeout_ms":10000}    → {"matched":true,"session_id":"s-2",...}
7. session_snapshot {"format":"json"}                     → 可见屏幕文本 + 原始行/样式
8. session_resize {"cols":120,"rows":40}                  → {"resized":true,...}
9. session_close {}                                       → 关闭聚焦 s-2；焦点回退到剩余会话
10. session_list {}                                       → {"sessions":[...],"focused_session_id":"s-1"}
```

#### 5.4.5 常见错误码

| `code` | 触发场景 |
| --- | --- |
| `invalid_argument` | 缺少必填参数、未知字段、空字符串、`data`/`base64` 同时提供或都缺失、非法 `target`、无焦点且未给 `session_id` |
| `not_found` | Profile 或 Session 不存在（含 `session_focus`/`session_reconnect`/`session_logging` 未知会话、已关闭会话），或 `log_read`/`log_search` 指定的日志文件不存在 |
| `revision_conflict` | `profile_save` 的 `expected_revision` 过期 |
| `profile_save_forbidden` | 试图通过 MCP `profile_save` 修改 `global` Profile |
| `wait_timeout` | `session_wait` 在 `timeout_ms` 内未匹配到文本（附 `session_id`/`text`/`timeout_ms`） |
| `cancelled` | 客户端通过 `notifications/cancelled` 取消 `session_wait` |
| `session_not_connected` | 会话处于断线/重连中，输入被拒绝 |
| `core_unavailable` | Core 未运行或不可达（MCP Server 不会自行拉起 Core） |
| `mcp_tool_not_allowed` | 被 `global.mcp_server.permissions` 的 `deny`/白名单/`default: deny` 拒绝或秘密类工具硬禁止 |
| `mcp_log_access_disabled` | 未开启 `global.mcp_server.log_access.enabled` 时调用 `log_list`/`log_read`/`log_search`（三个工具同时从 `tools/list` 隐藏） |
| `mcp_server_disabled` / `mcp_transport_disabled` | 全局配置关闭 MCP Server 或当前传输未启用 |
| `mcp_http_token_required` / `mcp_http_token_unavailable` | HTTP 缺少 `token_secret` / `secret://` 引用在 keychain 中无法解析（嵌入式状态 `failed`，不崩溃软件） |
| `mcp_http_config_invalid` / `mcp_http_non_loopback_not_allowed` | 安全配置非法（CIDR/Host/Origin/限额越界等） / 非 loopback 绑定未显式 `allow_non_loopback: true` |
| `http_bind_failed` / `mcp_http_server_error` | 端口占用/绑定失败 / 嵌入式监听异常退出（状态记录，Core 继续运行） |
| `ipc_timeout` | 单次 Core IPC 请求超过 60s 客户端超时 |
| `unsupported_capability` | Core 未声明客户端/插件所需 capability（本版本运行时能力门控） |
| `unsupported_protocol_version` | 客户端 `system.hello` 声明的 `protocol_version` 与 Core 协议版本不兼容 |

## 6. 权限策略

### 6.1 默认策略

- **默认允许全部读写工具**（终端/配置操作），唯一例外是 §5.3 硬禁止的密钥读取。
- 通过 Profile 配置可进一步限制「哪些工具允许、哪些不允许」。
- 优先级：**硬禁止（密钥相关） > deny 列表 > allow 白名单（非空时） > `default` 策略（默认 `allow`）**。
- `allow` 为空（或未配置）表示不启用白名单；一旦非空，仅允许其中的 Tool。
- 未声明的工具在 `default: allow` 时允许，`default: deny` 时拒绝。
- 权限拒绝返回结构化错误码 `mcp_tool_not_allowed`（不透露敏感细节）。

### 6.2 配置位置（`kind: global` 的 `mcp_server` 段）

  ```yaml
  schema_version: 1
  id: global
  kind: global

  mcp_server:
    enabled: false            # 默认 false（默认禁用）；显式 true 才启用 MCP 服务
    transports:
      - stdio
      - streamable-http
    http:
      auto_start: true        # 默认 false；true 时软件启动自动监听（需 enabled + streamable-http + token）
      bind: 127.0.0.1:8787
      allow_non_loopback: false
      auth:
        token_secret: "<64 位随机 base64 Token>"  # 或 secret://mcp/server/token
      access:
        allow: []             # 空=默认仅 loopback [127.0.0.1/32, ::1/128]
        deny: []              # 永远优先于 allow
        allowed_hosts: []     # 空=按 bind 推导（bind 主机 + loopback 时 localhost）
        allowed_origins: []   # 空=拒绝所有跨源 Origin；不启用 CORS
        trusted_proxies: []   # 空=忽略 X-Forwarded-For
      limits:
        max_body_bytes: 2097152
        max_concurrent_requests: 32
        request_timeout_ms: 120000
        rate_limit_per_minute: 0
    log_access:
      enabled: false          # 默认 false；开启后 MCP 可 list/read/search 已录制的会话日志
    permissions:
      default: allow          # allow | deny；默认 allow（仅读写工具，密钥永远禁止）
      tools:
        allow: []             # 非空时仅允许列出的工具名
        deny: []              # 永远拒绝；优先级高于 allow
    session_access:           # 会话控制权限（独立于工具权限）
      groups: {}              # <profile_group_id>: bool；未列出分组默认拒绝（仅显式 true 放行）
      profiles: {}            # <profile_id>: bool；单会话显式覆盖
      allow_temporary: false  # 未分组/内置/临时会话默认不允许
  ```

- 完整字段默认值、校验规则与诊断码见 `03-profile-spec.md` §12 / §12.1。

- 权限以 MCP Tool 名（见 §5.1）配置；也接受 canonical operation 名，二者等价。
- 日志内容访问为独立开关：`log_access.enabled` 默认 `false`，此时 `log_list`/`log_read`/`log_search` 不出现在 `tools/list` 中且调用返回 `mcp_log_access_disabled`（即使权限允许）；开启后仍受 `permissions` 与 Core 侧 `session.logs.*` 权限双重约束。日志读取只接受会话日志目录内的相对路径，拒绝绝对路径、`..`、隐藏文件、符号链接逃逸与非 `.log`/`.log.gz` 文件。
- 会话级访问控制独立于工具权限：`session_access.profiles` 覆盖单会话，其次 `session_access.groups`（仅显式为 `true` 的分组允许，未列出默认拒绝），未分组/内置/临时会话由 `allow_temporary` 决定（默认拒绝）；被拒绝时返回 `mcp_session_not_allowed`。
- 每次调用在 MCP Server 侧和共享操作层做双重校验（defense in depth）；Core 仍保留自身权限与审计。
- 权限配置来自 Core 返回的 `global` Profile；`ServerContext` 按 Core Profile revision 缓存解析后的 `mcp_server` 设置与 Profile 绑定组：每次工具调用只查轻量 `profile.revision`，revision 不变则复用缓存（不传 Profile 正文、不重复 YAML 解析），revision 变化（`profile.save`/外部编辑）时立即重新读取并解析，无需重启 MCP Server。

## 7. 生命周期与错误处理

- 启动：连接 Core（独立进程）或 Core 内自连 → 读取 `global` Profile 的 `mcp_server` 配置 → 初始化传输、安全守卫与认证 → 等待请求。
- 调用：访问守卫（IP/Host/Origin/速率/并发/超时）→ Bearer 鉴权 → 请求体上限 → Tool 权限校验 → 参数校验（共享操作层）→ Core RPC → 规范化结果/错误 → 返回。
- 取消/超时：遵守 MCP 请求取消语义；取消不代表已发送到终端的输入被撤销，结果需标注 `unknown` 或 `cancelled`。
- 关闭：独立进程停止新请求 → 取消进行中请求 → 断开 Core；不终止 Session。嵌入式监听由 Core shutdown 停止监听并释放端口，不关闭任何会话。
- Core 不可用时：独立 MCP Server 工具调用返回 `core_unavailable` 类错误并可重连；嵌入式监听随 Core 生命周期存在。
- 访问/限额/配置错误：统一结构化错误码与 HTTP 状态（400/401/403/408/413/429/503），不泄露策略/Token 细节，不崩溃 Core。
- 所有调用记录结构化日志（不带秘密），含 tool 名、参数摘要、耗时、错误码、来源 `mcp`。

## 8. 验收标准

1. 真实 MCP 客户端（`rmcp` 客户端或 JSON-RPC 规范握手）可完成 `initialize` → `tools/list` → `tools/call`，stdio 与 Streamable HTTP 均可工作。
2. 34 个 canonical operations 均可经 MCP 调用并返回与 CLI 一致的结构/错误码；共享操作层测试证明参数与语义一致。
2.1 会话焦点：`session_open` 自动聚焦、`session_focus` 设置/查询、`session_list` 报告焦点、省略 `session_id`/`target=active` 跟随焦点、关闭聚焦会话回退、最后关闭清空；CLI、MCP、GUI（活动标签）行为一致，且有 core e2e、MCP e2e 与 GUI 实机 e2e 覆盖。
2.2 会话重连/录制：`session_reconnect` 保留同一 `session_id`/历史、幂等合并重复调用、失败可重试；`session_logging` 实时开关真实写入安全日志且不泄露秘密；CLI/MCP/GUI 共用 Core RPC，有 core e2e、MCP e2e 与 GUI 实机 e2e 覆盖。
2.3 后台/非聚焦模式：CLI `--background`、MCP 工具 `background` 与 `--background` 默认下，`session_open`/`session_input`/`command_run`/只读查询/关闭不改变 `focused_session_id`、不切换 GUI 活动标签/输入焦点且不抢系统焦点；`background: true` 且无显式 `session_id`/服务默认会话时不得回退到 Core 聚焦会话，直接返回 `invalid_argument`；`session_focus` 显式调用仍生效；CLI/MCP 参数、行为、错误码一致，Core/MCP stdio e2e 与 GUI 实机检查覆盖（GUI 探针检查 active session 保持、OS foreground 仍为 GUI 窗口）。
2.4 读取与会话历史：`session_read` 只读可见网格尾部、`session_history` 返回滚动历史、`session_stats` 只返回计数；`session_wait` 返回 `matched_line`/`context`/`source`，目标文本滚出可见屏且为等待开始后新产生时经滚动历史回退匹配（`source: "history"`），基线中已存在的旧文本不误匹配。
2.5 日志检索与安全：`log_access` 关闭时三个日志工具隐藏在 `tools/list` 外并返回 `mcp_log_access_disabled`，开启后 `log_list`/`log_read`/`log_search` 可列出、读取（默认剥离 ANSI、支持 `.log.gz`、有界尾读）和搜索（大小写开关、上下文、分页、扫描上限）且拒绝路径穿越；`profile_show` 对明文秘密脱敏并报告 `redacted_fields`，`profile_save` 拒绝修改 `global`。
3. HTTP 无 Token/错 Token 返回 401；正确 Token 成功；Token 不出现在日志/响应/`daemon status` 中。
3.1 嵌入式监听：`auto_start: true` 后 Core 启动/热更新即监听，真实 MCP 握手 → `tools/list`（34 工具；未开启 `log_access` 时 31 个）→ `tools/call`（含会话 I/O `source=mcp`）成功；Token 缺失/不可解析 `failed` 且 Core 不崩溃；端口占用/非法配置安全停止并记录状态；Core 退出释放端口；`--no-mcp-autostart` / `RABBY_NO_MCP_AUTOSTART` 可临时禁用；stdio 与外部 `--transport http` 不回归。
3.2 HTTP 安全：IP 默认仅 loopback、CIDR allow/deny 与 deny 优先、可信代理默认不信任 XFF、Host/Origin 拒绝（400/403 不泄露策略）、请求体超限 413、并发 503、超时 408、限速 429、权限 deny 热更新生效、禁配/非法配置热停止；修改 `global.yaml` 后热启停/重绑端口/刷新规则无需重启 Core。
4. 权限测试：默认允许读写；`deny` 覆盖 `allow`；`allow` 白名单生效；`default: deny` 生效；任何配置都无法读取密钥值。
5. 输入工具审计 `source=mcp`，`session.input`/`command.run` 经 Core 单一入口生效；本地 PTY/SSH 真实会话验证打开、输入、wait、snapshot、resize、close。
6. MCP Server 崩溃/退出后 Core 与 Session 保持运行，重启后可恢复调用；Core 未运行时返回 `core_unavailable`，MCP Server/`rabby mcp --json` 绝不 spawn Core；不带 `--json` 的 `rabby mcp` 只打印人类用法提示并非零退出。

8. 启动策略测试：GUI/CLI 在 Core 未运行时自动拉起（并发多个 CLI 只产生一个 Core），Core 已运行时直连不重复启动；MCP 模式下 Core 不存在时返回 `core_unavailable` 且无 Core 进程产生。
7. 配置诊断能发现非法 `mcp_server` 配置（如 HTTP 无 Token、非法 bind、未知工具名）。
