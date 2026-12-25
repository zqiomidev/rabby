# MCP Server 设计

> 定位：**本产品作为 MCP Server**，向外部 Agent（Claude、Cursor、脚本化 Agent 等）暴露受控的终端操作能力。
> 本产品不实现 MCP Client，不连接外部 MCP Server，不提供 MCP 管理面板或聊天 UI。
> MCP Server 是 `apps/mcp-server` 独立进程，本质上是 Core 的一个薄客户端，与 CLI 共用同一套操作层（见 `02-architecture.md` §2.5），禁止绕过 Core 直接读写 Profile、PTY 或文件。

## 1. 边界

  ```text
  External Agent / MCP Host
          │  MCP (stdio / Streamable HTTP)
          ▼
  apps/mcp-server（rmcp Server）
          │  共享操作层（与 CLI 相同）
          ▼
  Core (IPC) ── Profile Registry / Session Supervisor / Terminal Actors / Secrets
  ```

- **唯一身份：MCP Server。** 对外暴露 Tools（可选 Resources/Notifications），把调用转成与 CLI 完全一致的 Core 操作。
- **无 UI 面板。** GUI 只可显示 MCP Server 状态（如 `MCP: running`），不展示 Tool 列表或聊天界面。
- **不持有运行状态。** MCP Server 进程崩溃或退出不影响 Core、Session 与终端输出；重启后重新连接 Core 即可。
- **不直接读盘。** Profile 解析、校验、继承、秘密解析全部由 Core 负责；MCP Server 只经 IPC 调用 Core（HTTP Token 除外见 §4）。

## 2. 进程与架构

`apps/mcp-server`：

1. 启动并连接本地 Core IPC（`--socket` 可覆盖，默认与 CLI/GUI 相同的 socket 发现规则）。
2. 按传输方式对外提供 MCP 服务。
3. 将 MCP Tool 调用映射为共享操作层调用（见 §5），再把规范化结果/错误返回给 Agent。
4. 处理会话级超时、工具权限校验结果、审计来源 `mcp` 标记（与 CLI 一致）。
5. 优雅关闭：停止接受新调用，等待/中止进行中的短操作，断开 Core IPC；不关闭 Core 的 Session。

启动方式（示例）：

```bash
# stdio：由 MCP Host 作为子进程拉起（推荐给 Claude Desktop / Cursor 等）
mcp-server --transport stdio

# CLI 集成入口（推荐）：单命令启动 stdio MCP 并自动打开指定 Profile
terminal mcp --profile dev-server
# 后台/非聚焦模式：启动默认会话不改变 Core 聚焦会话，所有工具默认 background=true
terminal mcp --profile dev-server --background

# Streamable HTTP：本地监听，必须配置 Token
mcp-server --transport http --bind 127.0.0.1:8787
```

- `terminal mcp --profile <id>` 是 stdio MCP 的易用入口（可复用 `apps/mcp-server` 的库实现）：**不负责启动 Core**；Core 已运行时直接连接，自动 `session.open` 指定 Profile 并将该会话设为默认，后续工具调用可省略 `session_id`；若 Core 未运行，立即返回结构化错误 `core_unavailable` 并提示先通过 GUI 或 CLI 启动 Core。
- **后台/非聚焦模式**：`mcp-server --background` 与 `terminal mcp --background`（或 `cli mcp --background`）让启动默认会话与所有工具调用默认按 `background=true` 执行：不修改 Core focused session、不激活 GUI 标签/输入焦点、不抢占系统焦点；工具显式传 `background: false` 仍无法覆盖服务端默认（语义为“参数为 true 或服务端默认开启”），需要显式聚焦时调用 `session_focus`。默认关闭，保持旧行为兼容。
- **Core 启动边界（强约束）**：只有 GUI 与 CLI（普通用户命令）可以在发现 Core 未运行时自动拉起 Core（detached 后台进程 + 单实例锁 + 等待 socket 就绪）；MCP Server（stdio/HTTP）与 `terminal mcp` 一律不得 spawn Core，避免 MCP Host 的临时生命周期/进程树清理误杀 Core 或产生孤儿进程。
- MCP 进程退出默认**不关闭**它打开的 Session（终端继续运行，可被 GUI/CLI 附着或再次连接）；传 `--close-on-exit` 才在退出时关闭。
- 人用无 GUI 模式可提供 `terminal attach <session|profile>`（实时流式输出与键盘输入），与 MCP/CLI 共用共享操作层；它与 MCP 协议无关，不是 Agent 入口。

## 3. 传输

| 传输 | 适用场景 | 默认地址 | 认证 |
| --- | --- | --- | --- |
| `stdio` | MCP Host 拉起本地子进程 | stdin/stdout，日志只写 stderr | 本地进程信任（由宿主/OS 权限隔离） |
| `streamable-http` | 本地工具/多 Agent/脚本连接 | `127.0.0.1:8787` | **必须** `Authorization: Bearer <token>` |

要求：

- HTTP 默认只绑定 `127.0.0.1`；试图绑定非 loopback 地址时必须显式配置 Token 且提示风险，否则拒绝启动。
- Token 来源为 Profile 的 `mcp_server.http.auth.token_secret`（`secret://` 引用），由 MCP Server 经 `secrets` 读取 keyring 并在内存中校验；不写日志、不出现在错误消息或响应中。
- 校验使用常量时间比较；缺失/非法 Token 返回 HTTP 401。
- 非 loopback 使用应通过反向代理/TLS；首版不内置 TLS 终结。
- 请求体大小、并发与单次调用超时有上限；超时与取消需返回结构化错误。
- stdout 只能输出 MCP 协议消息（stdio 模式），日志/诊断输出到 stderr。

## 4. 认证与 Token

- **stdio**：由 MCP Host 启动本地子进程，视为当前用户信任边界；不要求 Token。
- **Streamable HTTP**：
  - 必须配置 `mcp_server.http.auth.token_secret`（例如 `secret://mcp/server/token`）；未配置 Token 时 HTTP 传输不可用（拒绝启动）。
  - 客户端请求需携带 `Authorization: Bearer <token>`。
  - Token 可通过 CLI `secret set secret://mcp/server/token`（从 stdin/env 读取，不回显）生成/更新。
  - 认证失败返回 401 且不泄露 token 是否存在等细节。
  - MCP Server 只能读取该 Token 进行校验，绝不通过任何 MCP Tool 返回 Token 或其它密钥值。

## 5. 工具与 CLI 一致性（单一操作层）

MCP Tools 与 CLI **不是两套接口**：两者都是 `crates/core-client`（共享操作层）的薄适配器。

- **同一操作目录**：每个 MCP Tool 对应一个 canonical operation；CLI 子命令对应同一个 operation。
- **参数一致**：参数名（canonical 为 snake_case）、类型、枚举值、默认值、校验规则完全一致；CLI flag 只是 kebab-case 映射，不新增语义。
- **行为一致**：`target` 解析、`session.wait` 轮询、snapshot 文本化、超时、重试、错误码均复用共享操作层实现。
- **结果一致**：返回结构使用同一 DTO/字段；错误统一为 `{ "code": "...", "message": "..." }`（CLI JSON 与 MCP tool error 同码）。
- **来源固定**：`source` 由适配器自动填写（CLI → `cli`，MCP → `mcp`，SDK → `sdk`，插件 → `plugin`），调用方不可伪造；所有输入统一经 Core `session.input` / `command.run` 并记录审计。SDK（`dotterm-sdk`）与 MCP/CLI 共用 `core-client` 操作层语义，错误码一致（docs/15）。
- **流式差异**：CLI 的 `session stream` 可持续输出；MCP 以 `session_snapshot` + `session_wait` 为主，流式事件后续可作为 MCP 通知/Resources 扩展，但不得改变核心操作语义。

### 5.1 Canonical Operations 与 MCP/CLI 对照

| Canonical operation | MCP Tool | CLI 命令 | 类型 |
| --- | --- | --- | --- |
| `system.status` | `terminal_status` | `core status` | 读 |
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
| `command.run` | `command_run` | `command run` | 写 |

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
- `session_open`：按 Profile 打开 Local PTY / SSH / WSL / Serial / Telnet 会话；成功后自动成为聚焦会话并作为本 MCP Server 的默认会话。`background: true` 时不修改 Core focused session、不激活 GUI 标签/输入焦点，也不替换本 MCP Server 本地默认会话（需显式 `session_id` 访问；`--profile --background` 启动时仍把该会话设为服务默认）。
- `session_focus`：设置/查询 Core 当前聚焦会话（`session_id` 可选；省略即查询）。未知会话返回 `not_found`。显式聚焦始终生效，不受 `background` 影响。
- `session_reconnect`：同会话原地重连（local PTY/SSH/WSL/Serial/Telnet 均支持），保留同一 `session_id`、终端输出/滚动历史与 `seq`；已连接时幂等返回，重连中重复调用合并为一次尝试；失败进入 `Failed` 可再次重试；错误不含秘密。
- `session_logging`：查询或实时开关会话日志录制（`enabled` 省略=查询；true=开始、false=停止），写入安全会话日志目录（复用 `dotterm-logging`；默认不记录输入；任何日志/错误不出现秘密/Token）。
- `session_close`：关闭会话；关闭聚焦会话时 Core 自动回退到剩余已连接/存在会话，最后一个关闭后焦点清空。关闭非聚焦会话在 `background` 模式下不改变焦点。
- `session_input`：写入终端字节；`source = mcp`；支持 `target` 与会话路由；省略 `session_id` 默认发往服务默认/聚焦会话。`background: true` 保证不改变 Core 焦点与 GUI 标签（输入本身从不聚焦；建议显式 `session_id`）。
- `session_snapshot` / `session_wait` / `session_resize` / `session_list`：返回可见网格文本/元数据或等待匹配文本；只读或非聚焦操作，任何模式下都不改变 Core focused session / GUI 活动标签；相关工具接受 `background` 参数（与 CLI 全局 `--background` 一致）。`session_snapshot` 支持 `format=json` 与结构化 `lines`/`styles`；超时返回 `wait_timeout`，取消返回 `cancelled`（MCP 传输层按规范可能丢弃已取消请求的响应体）。
- 超时/取消实现：`core-client` 每次 IPC 请求默认 60s 超时（`ipc_timeout`，附 `timeout_ms`），避免 Core 卡死拖住工具调用；`session_wait` 的长轮询由 rmcp `CancellationToken` 驱动协作取消，取消只停止等待，不撤销已发送到终端的输入。
- `command_run`：校验参数、按目标 Shell 转义、写入会话并记录审计；`source = mcp`。`background: true` 时不改变 Core 焦点 / GUI 标签（路由仍按 `target`/`session_id` 或服务默认解析）。
- 任何工具失败不得 panic；连接 Core 失败/请求错误均转换为结构化 tool error。

### 5.3 不得暴露的能力（硬禁止）

以下能力即使权限配置尝试开启也必须拒绝/不存在：

- 读取任何 `secret://` 对应的 keychain 明文、SSH 密码/passphrase、MCP Server HTTP Token、Profile 中引用的秘密值。
- 导出/批量读取密钥、环境变量中的秘密、返回包含秘密的原始错误/日志。
- 绕过 Core 直接访问文件系统、PTY、SSH 或修改 Core 内部状态。
- 其他未登记在操作目录中的隐藏后门工具。

`profile_show`/`profile_read` 返回的 Profile 原文只包含 `secret://` 引用，这是允许的；任何 secret 解析 API 不在 MCP Tool 目录中。

### 5.4 完整 MCP 工具接口

所有工具结果均为 JSON；失败时 `isError=true`，正文为 `{ "code": "...", "message": "...", ...extra }`。参数 `snake_case`、未知字段直接拒绝（`invalid_argument`）。共 16 个工具，CLI 与 MCP 共用 `crates/core-client`。

#### 5.4.1 会话焦点（focus）规则

"会话应该聚焦在什么地方"在 Dotterm 中由 **Core 的聚焦会话（focused/active session）**统一决定，而不是由各客户端猜测：

1. `session_open` 成功后，新会话自动成为 Core 聚焦会话（GUI 打开新标签、CLI `session open`、MCP `session_open` 一致）；**`background: true` 时例外：不自动聚焦、不切换 GUI 活动标签、不改变 MCP Server 本地默认会话**。
2. `session_focus { session_id }` 显式设置焦点；`session_list` 返回 `focused_session_id`，`session_focus {}` 查询当前焦点。显式 focus 始终生效，即使服务端/命令启用 background。
3. 省略 `session_id` 的工具调用解析顺序：**显式 `session_id` > 本 MCP Server 默认会话（`--profile` / 最近一次 `session_open` / `session_focus`）> Core 当前聚焦会话**；都没有则 `invalid_argument`。
4. `target: "active"`（`session_input` / `command_run`）与省略 `session_id` 使用同一焦点；`target: "all-splits"` 仍发送到所有已连接会话；显式 `session:<id>` 不受焦点影响。
5. 关闭聚焦会话时，Core 自动回退到剩余已连接会话（否则剩余第一个会话）；最后一个会话关闭后焦点清空（`focused: false, session_id: null`）。聚焦状态是运行时状态，不写入 Profile / runtime state 文件。
6. GUI 切换活动标签时同步 Core 焦点（`session.focus`），因此外部 Agent 的 `target: active` 会跟随 GUI 当前标签；GUI 关闭标签同样触发回退。
7. CLI：`dotterm session focus [SESSION_ID]` 设置/查询；`dotterm session list` 输出 `focused_session_id`；`--target active` 与 `command run` 默认目标遵循同一焦点。
8. `session_reconnect` / `session_logging` 同样遵循“显式 `session_id` > 默认会话 > Core 聚焦会话”解析；重连不创建新会话/新标签，失败保留会话可重试。
9. **后台/非聚焦模式（CLI/MCP 一致）**：CLI 全局 `--background`（`dotterm --background session open ...` 或放在子命令后）、MCP 工具参数 `background`（默认 `false`，未知字段拒绝）以及 MCP Server `--background` 默认；`background=true` 时 `session_open`/`session_input`/`command_run`/`session_snapshot`/`session_wait`/`session_resize`/`session_close` 均不得修改 Core focused session、不得触发 GUI active tab/输入焦点切换或系统焦点变化；`session_focus` 为显式操作仍按调用生效。Core 不回显/不信任调用方 `source`。

#### 5.4.2 工具清单与参数

| 工具 | 参数（`*` 必填） | 结果（关键字段） |
| --- | --- | --- |
| `terminal_status` | 无 | `version`, `uptime_seconds`, `session_count`, `protocol_version`, `capabilities`, `core_socket` |
| `profile_list` | 无 | `profiles[]`: `id`, `name`, `kind`, `favorite`, `diagnostic_error_count`, `diagnostic_warning_count` |
| `profile_show` | `id*` | `profile`: `id`, `path`, `format`(=`yaml`), `revision`, `content`（仅含 `secret://` 引用） |
| `profile_validate` | `id*` | `diagnostics[]`: `severity`, `code`, `message`, `file`, `start_line/start_column/end_line/end_column`, `pointer` |
| `profile_save` | `id*`, `expected_revision*`, `content*` | `saved: true`, `id`, `revision`（旧 revision 返回 `revision_conflict`） |
| `session_open` | `profile_id*`, `background` | `session_id`, `profile_id`, `state`, `connection_type`, `profile_revision` |
| `session_list` | 无 | `sessions[]`: `id`, `profile_id`, `state`, `connection_type`, `profile_revision`；`focused_session_id` |
| `session_focus` | `session_id`（省略=查询） | `focused`, `session_id`, `session`（存在时含会话信息） |
| `session_reconnect` | `session_id`（省略=默认/聚焦） | `accepted`, `session`（含 `id`, `state`, `recording` 等；同一 id/历史保留） |
| `session_logging` | `session_id`（省略=默认/聚焦）, `enabled`（省略=查询；true/false 开关） | `session_id`, `recording` |
| `session_close` | `session_id`（省略=默认/聚焦）, `background` | `closed: true`, `session_id` |
| `session_input` | `data` 或 `base64` 二选一；`session_id`, `target`, `append_cr`, `background` | `sent: true`, `session_id`, `target`, `bytes`, `source: "mcp"` |
| `session_resize` | `cols*`, `rows*`；`session_id`, `pixel_width`, `pixel_height`, `background` | `resized: true`, `session_id`, `cols`, `rows`, `pixel_width`, `pixel_height` |
| `session_snapshot` | `session_id`, `format`(`text`默认/`json`), `background` | `session_id`, `seq`, `revision`, `cols`, `rows`, `cursor{row,column}`, `text`；`format=json` 额外含 `lines`/`styles`；同时返回 second text content 便于 Agent 直接读取屏幕 |
| `session_wait` | `text*`；`session_id`, `timeout_ms`(默认10000), `interval_ms`(默认100), `background` | `matched: true`, `session_id`, `seq`, `revision`, `text`；超时 `wait_timeout`，客户端取消 `cancelled` |
| `command_run` | `profile_id*`, `command_id*`；`args{k:v}`, `session_id`, `target`, `background` | `sent: true`, `profile_id`, `command_id`, `target`, `source: "mcp"` |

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
- `profile_save` 只保存已存在的 Profile（新建请在 GUI/CLI `profile import` 完成）。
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
| `not_found` | Profile 或 Session 不存在（含 `session_focus`/`session_reconnect`/`session_logging` 未知会话、已关闭会话） |
| `revision_conflict` | `profile_save` 的 `expected_revision` 过期 |
| `wait_timeout` | `session_wait` 在 `timeout_ms` 内未匹配到文本（附 `session_id`/`text`/`timeout_ms`） |
| `cancelled` | 客户端通过 `notifications/cancelled` 取消 `session_wait` |
| `session_not_connected` | 会话处于断线/重连中，输入被拒绝 |
| `core_unavailable` | Core 未运行或不可达（MCP Server 不会自行拉起 Core） |
| `mcp_tool_not_allowed` | 被 `global.mcp_server.permissions` 的 `deny`/白名单/`default: deny` 拒绝或秘密类工具硬禁止 |
| `mcp_server_disabled` / `mcp_transport_disabled` | 全局配置关闭 MCP Server 或当前传输未启用 |
| `ipc_timeout` | 单次 Core IPC 请求超过 60s 客户端超时 |
| `unsupported_capability` | 访问已移除的旧 MCP Client 运行时接口，或 Core 未声明客户端所需 capability（新 SDK/插件按能力门控） |
| `unsupported_protocol_version` | 客户端（SDK `system.negotiate`）与 Core 的协议主版本不兼容 |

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
    enabled: true
    transports:
      - stdio
      - streamable-http
    http:
      bind: 127.0.0.1:8787
      auth:
        token_secret: secret://mcp/server/token
    permissions:
      default: allow          # allow | deny；默认 allow（仅读写工具，密钥永远禁止）
      tools:
        allow: []             # 非空时仅允许列出的工具名
        deny: []              # 永远拒绝；优先级高于 allow
  ```

- 权限以 MCP Tool 名（见 §5.1）配置；也接受 canonical operation 名，二者等价。
- 每次调用在 MCP Server 侧和共享操作层做双重校验（defense in depth）；Core 仍保留自身权限与审计。
- 权限配置来自 Core 返回的 `global` Profile；修改后通过 `profile.changed` 事件或重新读取刷新（无需重启 MCP Server，若实现缓存需 TTL/事件刷新）。

## 7. 生命周期与错误处理

- 启动：连接 Core → 读取 `global` Profile 的 `mcp_server` 配置 → 初始化传输与认证 → 等待请求。
- 调用：校验 Tool 权限 → 参数校验（共享操作层）→ Core RPC → 规范化结果/错误 → 返回。
- 取消/超时：遵守 MCP 请求取消语义；取消不代表已发送到终端的输入被撤销，结果需标注 `unknown` 或 `cancelled`。
- 关闭：停止新请求 → 取消进行中请求 → 断开 Core；不终止 Session。
- Core 不可用时：工具调用返回 `core_unavailable` 类错误；MCP Server 可重连，不退出终端会话。
- 所有调用记录结构化日志（不带秘密），含 tool 名、参数摘要、耗时、错误码、来源 `mcp`。

## 8. 验收标准

1. 真实 MCP 客户端（`rmcp` 客户端或 JSON-RPC 规范握手）可完成 `initialize` → `tools/list` → `tools/call`，stdio 与 Streamable HTTP 均可工作。
2. 16 个 canonical operations 均可经 MCP 调用并返回与 CLI 一致的结构/错误码；共享操作层测试证明参数与语义一致。
2.1 会话焦点：`session_open` 自动聚焦、`session_focus` 设置/查询、`session_list` 报告焦点、省略 `session_id`/`target=active` 跟随焦点、关闭聚焦会话回退、最后关闭清空；CLI、MCP、GUI（活动标签）行为一致，且有 core e2e、MCP e2e 与 GUI 实机 e2e 覆盖。
2.2 会话重连/录制：`session_reconnect` 保留同一 `session_id`/历史、幂等合并重复调用、失败可重试；`session_logging` 实时开关真实写入安全日志且不泄露秘密；CLI/MCP/GUI 共用 Core RPC，有 core e2e、MCP e2e 与 GUI 实机 e2e 覆盖。
2.3 后台/非聚焦模式：CLI `--background`、MCP 工具 `background` 与 `--background` 默认下，`session_open`/`session_input`/`command_run`/只读查询/关闭不改变 `focused_session_id`、不切换 GUI 活动标签/输入焦点且不抢系统焦点；`session_focus` 显式调用仍生效；CLI/MCP 参数、行为、错误码一致，Core/MCP stdio e2e 与 GUI 实机检查覆盖（GUI 探针检查 active session 保持、OS foreground 仍为 GUI 窗口）。
3. HTTP 无 Token/错 Token 返回 401；正确 Token 成功；Token 不出现在日志/响应中。
4. 权限测试：默认允许读写；`deny` 覆盖 `allow`；`allow` 白名单生效；`default: deny` 生效；任何配置都无法读取密钥值。
5. 输入工具审计 `source=mcp`，`session.input`/`command.run` 经 Core 单一入口生效；本地 PTY/SSH 真实会话验证打开、输入、wait、snapshot、resize、close。
6. MCP Server 崩溃/退出后 Core 与 Session 保持运行，重启后可恢复调用；Core 未运行时返回 `core_unavailable`，MCP Server/`terminal mcp` 绝不 spawn Core。

8. 启动策略测试：GUI/CLI 在 Core 未运行时自动拉起（并发多个 CLI 只产生一个 Core），Core 已运行时直连不重复启动；MCP 模式下 Core 不存在时返回 `core_unavailable` 且无 Core 进程产生。
7. 配置诊断能发现非法 `mcp_server` 配置（如 HTTP 无 Token、非法 bind、未知工具名）。
