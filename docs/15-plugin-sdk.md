# 外部 SDK、插件与 Hook 设计（草案）

> 状态：设计定稿 + 实现中（v0.2，2026-12-25）：Phase 0/1（协议加固与 `dotterm-sdk`）与 Phase 2/3（插件 Manifest/Host 与观察型 Hook）并行实现中；§6.4 为 2026-12-25 拍板的 v1 精选能力面。用于固定兼容性契约与边界，避免后续推翻。
>
> 关联文档：[02-architecture.md](02-architecture.md)、[01-product-principles.md](01-product-principles.md)、[04-profile-spec.md](04-profile-spec.md)、[08-mcp-server.md](08-mcp-server.md)、[09-theme-design.md](09-theme-design.md)。

## 1. 目标与非目标

### 1.1 目标

- 提供稳定的 **外部 SDK**（首选 Rust crate `dotterm-sdk`），让外部程序、脚本化工具与插件通过 Core 操作会话、Profile、命令和事件。
- 支持 **插件（Plugin）**：以声明式 Manifest 描述能力、权限与贡献，插件作为独立进程运行。
- 支持 **Hook / 事件订阅**：Core 在关键生命周期事件发生时向插件推送事件，插件可通过 SDK 调用 Core 响应。
- 从一开始固定**版本协商、协议兼容、事件演进、权限与审计边界**，后续只做增量扩展，避免推翻 API。

### 1.2 非目标（v1 不做）

- 不做进程内动态库插件（不加载任意 Rust/`.dll`/`.so` 到 Core 或 GUI 进程）。
- 不做任意 Lua/JS/Rhai 脚本注入 Core（遵守产品原则 P3：脚本必须隔离在独立进程）。
- 不做插件市场、在线安装商店、云同步。
- 不改变“Core 是唯一事实来源、GUI/CLI/MCP 是薄客户端、配置是 Profile”的架构。
- 不改变秘密边界：keychain 值、SSH 密码/passphrase、MCP Token、`secret://` 解析结果永远不进入 SDK、插件、Hook 载荷、日志或错误。
- SDK 不允许绕过 Core 直接读写 PTY、终端模型、SSH 连接或 Profile 文件。

## 2. 分层架构

```text
External program / Script / MCP Host / GUI
                │
                ▼
        dotterm-sdk (stable facade)
   client / operations / events / plugin / hooks
                │
                ▼
        crates/core-client (shared operation layer)
  参数校验 / target / DTO / 错误码 / 权限 / 超时
                │
                ▼
        Core daemon (唯一事实来源)
  Profile Registry / Session Supervisor / Event Bus / Hook Dispatcher
                │
                ├── IPC server（本地同用户权限）
                └── Plugin Host（可选，外部进程生命周期管理）
```

- **公共 SDK（`dotterm-sdk`）**：唯一对外承诺语义稳定的 API 层，隐藏 wire protocol 细节。
- **共享操作层（`core-client`）**：继续保持 CLI / MCP / SDK / GUI 的统一行为来源；SDK 不重复实现参数校验、等待、快照文本化等逻辑。
- **Core**：继续持有唯一状态；新增 `ClientSource::Sdk` / `ClientSource::Plugin` 审计来源（由 SDK/Plugin Host 固定填写，不可由调用方伪造）。
- **插件**：独立进程，通过 SDK 连接 Core；Core 不在自身进程中执行插件代码。

现有 `crates/protocol` + `crates/ipc`（长度前缀 UTF-8 JSON、本地 named pipe / Unix socket）继续作为控制面传输；不引入二进制协议替换控制面，性能优化继续按 `docs/02 §5.6` 的可选共享内存数据面门槛推进。

## 3. 兼容性契约（核心）

这是本设计最重要的部分：先固定规则，后续只做增量添加。

### 3.1 三层版本相互独立

| 层面 | 标识 | 规则 |
| --- | --- | --- |
| SDK 公共 API | `dotterm-sdk` SemVer（如 `1.4.0`） | 遵循 Cargo SemVer；`1.x` 内只增不删；破坏性变更必须升主版本 |
| Wire Protocol | `protocol_version`（当前 `1`）+ `capabilities: Vec<String>` | 当前主版本内只做**向后兼容增量**；破坏性变更升主版本 |
| 插件 Manifest | `schema_version`（当前 `1`）+ `api_version`（目标 SDK API 主版本） | 新字段必须可选且有默认值；未知字段/未知贡献类型默认忽略并给出诊断 |

- SDK 主版本与 wire protocol 主版本不强制相等；SDK 通过适配器兼容多个受支持的 protocol 主版本。
- `system.hello` 返回：`protocol_version`、`capabilities`（如 `session.focus`、`session.background`、`hooks.subscribe`、`plugins.manifest-v1`）、Core 版本；SDK 在调用新能力前必须先检查 capability。
- 新 SDK 连接旧 Core：缺失 capability 时返回结构化错误 `unsupported_capability`，**不要发送旧 Core 无法解析的新请求/枚举**。
- 旧 SDK 连接新 Core：新 Core 保持旧请求/响应/事件语义；只忽略不认识的新字段，不改变既有字段含义。

### 3.2 明文兼容规则（不可违反）

1. **只增不删**：不删除已有字段、方法、事件、错误码；不修改已有字段类型/单位/枚举语义。
2. **字段默认可选**：新字段必须 `#[serde(default)]` / 可选；客户端与 Core 必须容忍未知字段。
3. **事件向前兼容**：SDK 对未知事件名、未知事件字段不崩溃、不中断连接；转成 `Event::Unknown { name, raw }` 或忽略；事件消费方按 `event` 名称匹配。
4. **枚举扩张**：错误码/枚举值只增不减；SDK 对未知 code 返回 `ErrorCode::Other(String)`，不 panic。
5. **能力门控**：新增操作/事件必须登记 capability；在发送前门控。
6. **弃用策略**：字段/方法标记 deprecated 后至少保留 2 个 SDK minor 版本；在文档与 `system.hello` capabilities 中可查询；不静默移除。
7. **协议编码固定**：长度前缀 `u32 LE` + UTF-8 JSON；统一使用现有命名约定（方法/结果/事件名 camelCase，字段 snake_case；新协议字段不得混用命名风格）。
8. **兼容测试**：CI 必须包含 golden JSON 夹具与至少“上一 minor SDK × 当前 Core”“当前 SDK × 上一 minor Core”的兼容矩阵；任何破坏性修改必须升主版本并在文档说明迁移。

### 3.3 SDK API 稳定性

- 公共类型/参数结构体/结果结构体使用 `#[non_exhaustive]` 或 builder；新增字段不破坏编译。
- 错误统一为 `SdkError { code, message, details?, retryable? }`；`code` 为稳定字符串，未知值保留原文。
- 不把 `crates/protocol` 的内部枚举直接暴露为公共 API；SDK 自己定义稳定 DTO 并做内部映射，协议重构不影响 SDK 用户。
- 不暴露内部锁/线程/连接类型别名；连接生命周期由 `Client` 管理，事件订阅由独立 `Subscription` 管理。
- SDK 所有 API 默认不打印/记录输入输出与秘密；`Debug` 对敏感字段脱敏。

## 4. Rust SDK 公开面（目标形态）

crate：`crates/sdk`，包名 `dotterm-sdk`，依赖 `dotterm-core-client`、`dotterm-protocol`（内部使用），不依赖 `apps/*`、GPUI 或具体适配器。

### 4.1 模块

| 模块 | 内容 |
| --- | --- |
| `client` | `Client`、`ClientOptions`、连接/重连/超时/版本握手、`system()` |
| `ops` | 会话/Profile/命令操作：与 canonical operation 对应 |
| `events` | 事件订阅、过滤器、`Event` 枚举/未知事件 |
| `plugin` | 插件 Manifest、`plugin.hello`、权限声明、贡献声明（后续实现） |
| `hooks` | Hook 事件订阅/过滤/回调（后续实现） |
| `types` / `error` | 稳定 DTO、SessionId/ProfileId、错误码 |

### 4.2 连接与操作示例（目标 API，未实现）

```rust
use dotterm_sdk::{Client, ClientOptions, SessionOpenOptions};

#[tokio::main]
async fn main() -> Result<(), dotterm_sdk::SdkError> {
    let client = Client::connect(ClientOptions::default()).await?;

    // 普通客户端来源固定为 Sdk，不能由调用方伪造
    let session = client
        .sessions()
        .open("dev-server", SessionOpenOptions::default())
        .await?;

    client.sessions().input(&session.id, "echo READY\n").await?;
    let snapshot = client.sessions().snapshot(&session.id).await?;
    println!("{}", snapshot.text);

    // 事件订阅（非阻塞）
    let mut sub = client.events().subscribe().await?;
    while let Some(event) = sub.next().await {
        match event? {
            dotterm_sdk::Event::SessionClosed { session_id, .. } => break,
            dotterm_sdk::Event::Unknown { name, .. } => eprintln!("ignored event {name}"),
            _ => {}
        }
    }
    Ok(())
}
```

操作面遵循“单一操作目录”原则，与 CLI/MCP 一致的语义至少包括：

- `system.status` / `system.metrics`（受权限控制）
- `profile.list/show/validate/save`（不提供 secret 解析）
- `session.open/list/close/focus/reconnect`
- `session.input/resize/snapshot/wait/subscribe`
- `command.run`
- 后台非聚焦语义：会话操作默认接受显式 `session_id`；`background: true`（或等价 builder 选项）不改变 Core focused session、GUI 标签与焦点。

### 4.3 错误与并发

- 错误结构：`{ code, message, details?, retryable? }`；同一 code 语义与 CLI/MCP 一致（见 `docs/08 §5.4.5`）。
- 每个客户端单连接复用；所有请求带超时并可取消；`Subscription` 是有界队列，溢出返回 `Lagged`/`Dropped` 语义并允许重新订阅/取快照，不阻塞 Core。
- SDK 不做自动重试写操作（避免重复输入）；只对显式幂等读取/重连提供可选重试策略。

## 5. 协议增量（Design Draft）

以下为后续实现时的目标增量，全部登记在 protocol capabilities 中，不改变现有请求语义。

| 能力 | 请求/事件 | 说明 |
| --- | --- | --- |
| `sdk.source` | `ClientSource` 增加 `Sdk` / `Plugin` | 来源由 SDK/Plugin Host 固定写入，审计不可伪造 |
| `session.background` | `SessionOpen`/`SessionInput`/`CommandRun` 等增加可选 `background: bool`（默认 false） | 与 CLI/MCP 后台模式共用 core-client 语义，不切换焦点/GUI |
| `plugins.manifest-v1` | `PluginHello` / `PluginStatus` / `PluginList`（内部管理用） | 插件身份、manifest 摘要、权限与状态；不在 Core 内加载插件代码 |
| `hooks.subscribe` | `HooksSubscribe` / `HooksUnsubscribe` + `Event::Hook` | 只读观察型 Hook；按事件名/会话/Profile 过滤 |
| `session.reconnect` | `SessionReconnect` | 与 GUI 重连按钮、CLI/MCP 共用 Core 操作 |

事件信封目标字段：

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

- `name` 使用点分命名空间、只增不改语义；`data` 按事件 schema 演进。
- 已知事件可在 SDK 中强类型化，未知事件保留原始 JSON/名称。

## 6. 插件模型（外部进程）

### 6.1 包布局与 Manifest

插件是独立目录/压缩包，由用户或后续 Plugin Host 管理：

```text
my-plugin/
  plugin.yaml
  bin/dotterm-my-plugin(.exe)
  themes/                 # 可选：主题/图标资产
  README.md
```

`plugin.yaml` 示例（草案）：

```yaml
schema_version: 1
id: com.example.notifier
name: Desktop Notifier
version: 1.2.0
api_version: "1"            # 目标 dotterm-sdk API 主版本
description: 会话断开时发送系统通知

runtime:
  type: executable
  command: ["bin/dotterm-my-plugin.exe"]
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

规则：

- `schema_version` 与 `api_version` 必填；新字段必须可选默认；未知 contribution 类型应被忽略并记录诊断，而不是让整个插件加载失败。
- 插件权限最小化：未声明的 operation/event 一律拒绝；`secret` 相关能力永远不出现在权限模型。
- 插件只能通过 SDK 调 Core；插件尝试绕过 SDK 直连 Core 的 socket 仍按本地同用户信任边界处理（同用户进程可连 IPC），但审计来源与权限由 Core 校验；插件不得解析/读取 Profile 文件或 keychain 作为替代路径。

### 6.2 生命周期

1. 安装：插件目录被 Core/CLI 发现并校验 Manifest（版本、权限、二进制存在性）；
2. 启用：在用户配置（全局 Profile 的插件启用/权限覆盖，具体字段后续定义）中启用；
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

参考 Tabby：Tabby 插件是进程内 Angular/Node 扩展，通过 `ToolbarButtonProvider` 注册工具栏按钮、`TerminalMiddleware` 拦截/修改终端输出，并可提供连接类型、设置页组件、主题与快捷键等；能力很强但直接依赖内部实现、权限无边界。Dotterm 不照搬“全部暴露”，只提供**精选能力 + 声明式扩展点 + 权限门控**；插件始终是外部进程，只通过 SDK 调 Core。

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
- **可观测**：Core 记录 Hook 订阅数、投递成功/丢弃/失败计数（不含事件载荷/秘密），CLI `core metrics` 或日志可查。

### 7.3 目标 API 示例（后续）

```rust
use dotterm_sdk::{hook, HookEvent, HookFilter};

let filter = HookFilter::builder()
    .events(["session.state_changed", "session.closed"])
    .profile_id("dev-server")
    .build();

let mut hooks = client.hooks().subscribe(filter).await?;
while let Some(event) = hooks.next().await {
    let event: HookEvent = event?;
    if event.name == "session.state_changed" {
        // 通过 SDK 调 Core，遵守插件权限
        let _ = client.sessions().list().await?;
    }
}
```

节点侧（Core/Plugin Host）流程：

```text
事件产生 → Event Bus → Hook Dispatcher
  → 按订阅过滤（插件、事件、session/profile）
  → 有界队列/合并 → 插件 SDK 连接推送 hookEvent
  → 插件异步处理；失败/超时只审计告警，不阻塞来源操作
```

## 8. 安全、权限与审计

1. **秘密硬禁止**：任何 SDK/Plugin/Hook 接口都不提供 secret 解析、keychain 读取、MCP Token 读取；`profile_show` 只返回 `secret://` 引用；错误与日志脱敏。
2. **来源固定与审计**：`Sdk`/`Plugin` 来源由传输/握手固定；Core 审计记录来源、plugin_id、操作、目标 session/profile 与结果摘要；Hook 载荷不写审计详情。
3. **最小权限**：插件 operation/event allowlist；未声明默认拒绝；HTTP/stdio MCP 权限模型保持独立不变。
4. **进程隔离**：插件外部进程，崩溃、死循环、慢响应都不拖垮 Core/GUI；Plugin Host 负责超时终止/退避重启。
5. **本地信任边界**：首版为单用户本地 daemon，OS 本地 socket 仅同用户可连；插件权限是产品级能力控制与审计边界，不是内核沙箱；未来若需要强隔离再引入 OS 沙箱/签名分发。
6. **输出数据敏感性**：终端输出/输入 Hook 可能携带用户命令与数据，必须显式授权、默认关闭、可见提示；不自动上传任何数据。

## 9. 实现阶段与验收

### Phase 0：协议兼容性加固（实现 SDK 前）

- `system.hello` 能力列表与版本协商测试；
- 未知字段/未知事件/未知错误码容错；SDK 侧统一错误映射；
- `ClientSource::Sdk` / `ClientSource::Plugin` 审计来源；
- 兼容性测试夹具与新旧版本矩阵脚本。

### Phase 1：外部 SDK（`dotterm-sdk`）

- 封装连接、system、profile、session、command 操作与事件订阅；
- 阻塞/异步客户端可选特征（Rust 主 API 保持稳定）；
- 文档示例、错误码表与集成测试（与 Core/CLI/MCP 行为一致性对照）；
- 至少一个示例外部程序（非插件）验证可直接调用 Core。

### Phase 2：插件 Manifest 与 Host

- `plugin.yaml` 解析/校验/诊断、插件目录发现、启用/权限模型；
- Plugin Host 启动/停止/重启、`plugin.hello`、审计与状态；
- 数据类贡献（Profile/快速命令/主题图标包）优先，UI 扩展保持声明式。

### Phase 3：Hook 事件体系

- 观察型 Hook 订阅（session/profile/command 基础事件）；过滤、有界队列、丢弃通知、防循环；
- 高频输入输出 Hook 的显式授权、合并/背压；
- 后续再评估拦截型 Hook（`before_*`）单独协议与安全评审。

### 验收标准

- 新旧 SDK/Core 组合兼容矩阵全部通过；
- SDK/CLI/MCP 同一操作结果与错误码一致；
- 插件崩溃/超时/Hook 慢消费不影响终端输入输出与 Core 存活；
- 破坏性变更零发生（仅主版本允许）；所有公开 API 变更记录在文档；
- 秘密扫描测试：SDK/插件/Hook/日志/错误响应不出现秘密值。

## 10. 待定问题

- 插件分发/签名与自动更新策略（后续单独 ADR，不阻塞 SDK v1）。
- 拦截型 Hook 能修改哪些操作结果/输入（需要单独安全评审，不进入 v1）。
- 多语言 SDK（C ABI / Node / Python / 本地 HTTP 网关）的优先级；建议先稳定 Rust SDK 与 JSON IPC 文档，再按需求追加绑定。
- 插件权限覆盖是在 `global.yaml` 新增 `plugins` 段还是独立插件状态文件（需遵守 Profile-first 原则后定稿）。
