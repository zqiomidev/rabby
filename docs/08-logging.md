---
id: 08-logging
title: "日志记录与高亮"
summary: "调试/会话日志格式、轮转保留、正则高亮与原生 logging 架构"
type: spec
status: current
order: 8
updated: 2026-12-30
related: [02-architecture, 03-profile-spec, 10-plugin-sdk]
---

# 日志记录与高亮

## 1. 日志分类

| 类型 | 来源 | 默认 | 说明 |
| --- | --- | --- | --- |
| 调试日志（app log） | Core / CLI / GUI / MCP Server 的 `tracing` | 开启（info） | 故障排查与审计辅助 |
| 会话日志（session log） | 终端会话输出/输入 | 默认关闭 | 保存终端交互历史；由 Core 原生 `rabby_logging::SessionLogSink` 写盘 |
| 审计日志 | Core 操作审计 | 开启 | 记录 `source`/`session_id`/操作摘要，不含载荷与秘密 |

- 调试日志按进程隔离（避免多进程共享轮转文件竞争）：Core daemon 独占共享运维日志（按 `global.logging.app.*` 配置与固定 5 × 1 MiB 轮转写入，目录解析见 §4）；CLI、GUI 与 MCP Server stdio 进程（`rabby-daemon --mcp-stdio`）启动时各自安装全局 `tracing` subscriber，不读取 `global.yaml`，默认级别 `info`（`RUST_LOG` 可覆盖），事件同时输出到 stderr 与各自独立进程文件 `rabby-cli.log` / `rabby-gui.log` / `rabby-mcp.log`（同日志目录、同一固定轮转策略，前缀互不共享）。日志目录不可写或日志文件无法打开时静默降级为仅 stderr，绝不阻塞或中止进程启动；若进程已存在全局 subscriber 则保留现有 subscriber 且不重复初始化。Core 内嵌的 MCP Streamable HTTP 监听器运行在 Core 进程内，其 `tracing` 事件归入 Core 共享运维日志。

安全约束（硬性）：

- 任何日志、错误、RPC/MCP 响应与界面都不得出现秘密明文：keychain 值、SSH 密码/passphrase、MCP Token、`secret://` 解析结果、完整环境变量。
- 会话日志可能包含屏幕输出中的敏感信息，默认关闭；`terminal_input` 默认 false，手动开启录制时也强制 `input=false, output=true`。
- 写入失败不得阻塞终端 Actor/UI（有界队列 + 后台 writer）；日志中的敏感开关与路径诊断遵循 Profile 校验。
- 不提供可信 SHM 日志数据面：现有 SHM 是有损/重同步的终端显示加速，不用于日志写盘。

## 2. 时间戳与格式

- 默认 RFC 3339；`timezone: local | utc`。文本前缀 `<timestamp> <LEVEL> <component> <message>`；JSONL 字段 `ts/level/component/session_id/message`。
- 会话日志格式：`raw`（原始输出字节）| `text` | `jsonl`；时间戳按写入块生成，不依赖文件 mtime。
- 内容时间戳模板 `logging.sessions.timestamp_template`（默认 `{rfc3339}`）：支持 `{rfc3339}`（含毫秒与偏移，如 `2026-12-23T21:30:00.123+08:00` / UTC 为 `Z`）、`{date}`（`YYYY-MM-DD`）、`{time}`（`HH:MM:SS`）、`{time_ms}`（`HH:MM:SS.mmm`）、`{offset}`（`+HH:MM` 或 `Z`）、`{epoch}`（Unix 秒）、`{epoch_ms}`（Unix 毫秒）；字面量可自由组合，未知变量、未闭合花括号、控制字符或超长（>128 字符）由 `profile.validate` 报 `profile.semantic.logging_timestamp_template`。`runtime.logging.timestamps` / `runtime.logging.timestamp_template` 可按 Profile 覆盖；`timezone` 始终作用于模板中所有日期/时间/偏移变量。
- **`raw` 语义**：逐字节原样写入终端输出（不含时间戳、不跳过空行、不做换行归一化、不剥离 ANSI）；`timestamps` / `timestamp_template` / `skip_empty_lines` / `strip_ansi` 仅对 `text`/`jsonl` 生效，GUI 在 `raw` 下隐藏这些控件避免无效设置。需要时间戳或清洗输出请选择 `text` 或 `jsonl`。
- **ANSI/控制序列剥离**：`logging.sessions.strip_ansi`（默认 `true`）仅对 `text`/`jsonl` 生效：写入前经 `crates/logging/src/ansi.rs` 纯函数状态机移除 CSI（`ESC [` / C1 `U+009B`）、OSC（BEL/ST 终止）、DCS/SOS/PM/APC（ST 终止）及两字节/中间态 ESC 序列（如字符集 `ESC ( B`），状态跨输出块边界保持；普通文本、换行、制表符与 Unicode 原样保留。`raw` 忽略该开关并逐字节写入。
- 文件名模板 `logging.sessions.filename_template`（默认 `{profile}-{session}`）定义日志文件名主干（不含目录与 `.log` 扩展名），在打开会话日志时渲染：支持 `{profile}`（清洗后的 Profile id）、`{session}`（清洗后的会话 id）、`{group}`（分组目录名，规则见 §3）、`{date}`（`YYYY-MM-DD`）、`{time}`（`HH-MM-SS`）、`{timestamp}`（`YYYY-MM-DDTHH-MM-SS`，均为日志 `timezone` 下的文件系统安全格式）。字面量只允许字母/数字/`-`/`_`/`.`，禁止路径分隔符、`..`、首尾 `.`、控制字符与未知/畸形变量（`profile.semantic.logging_filename_template`）；GUI 内联提示错误。渲染后的名称若与既有活跃文件 `<stem>.log` 冲突，会自动追加 `-2`、`-3`… 后缀，绝不覆盖或续写既有文件；内容文件名时间戳与内容时间戳解耦。

## 3. 轮转与保留与目录分组

- 时间轮转 `hourly | daily | weekly | none`，大小轮转 `max_size_mb`，单文件最长时长 `max_duration_hours`（0=不限，自活跃文件打开起计时），单文件最大行数 `max_lines`（0=不限，按换行符计数、只在行边界轮转，不拆断逻辑行）；任一条件先触发者生效；切分不拆断 UTF-8 字符/逻辑行。
- 保留策略 `max_files` 与 `max_age_days`；只清理本应用命名的归档文件（同前缀）。
- 归档命名 `<stem>.<timestamp>[.<seq>].log`（可选 `.log.gz`），其中 `<stem>` 为文件名模板渲染结果；轮转顺序为关闭旧文件 → 重命名 → 新建活跃文件；忽略损坏的临时文件。会话关闭时活跃文件会被归档为 `<stem>.<timestamp>.log`。
- 按分组存放：`logging.sessions.group_dirs: true` 时在解析后的会话日志目录下再按会话所属 Profile 分组创建子目录（默认 `false` 保持原目录布局，不做旧日志迁移）；默认/无分组归入 `ungrouped/`，内置虚拟分组 `__builtin__` → `builtin/`，`~/.ssh/config` 导入虚拟分组 `__sshconfig__` → `sshconfig/`；用户分组 id 按文件系统安全规则清洗（保留字母数字 `-` `_`，其余替换为 `_`，截断 64 字符，无有效字母数字时回退 `group`）；目录组件不含分隔符/`..`，路径不会逃逸日志根目录。
- 调试日志（app log）始终使用固定策略：按 1 MiB 大小轮转、最多保留 5 个归档、不按时间/年龄清理、不压缩；`global.logging.app.rotation` 已移除，配置中出现按未知字段拒绝。
- 默认路径：日志根 `<data-root>/logs`（解析见 docs/09 §4）；调试日志默认文件名 `rabby.log`（轮转归档 `rabby.<timestamp>.log`，固定 5 × 1 MiB），可用 `RABBY_LOG_DIR` 或 `global.logging.app.dir` 覆盖目录；会话日志默认 `<data-root>/logs/sessions/`，文件名由 `filename_template`（默认 `{profile}-{session}`）决定，归档为 `<stem>.<timestamp>.log`；相对 `logging.*.dir` 锚定 `<data-root>`。
- 不读取/不迁移旧版 `~/.config/rabby` 的配置/插件/日志数据。

## 4. 配置（`global.logging` 与 `runtime.logging`）

```yaml
logging:
  level: info
  terminal_input: false
  timezone: local
  app:
    enabled: true
    # dir: <data-root>/logs   # 默认文件 rabby.log
    format: text              # text | jsonl（轮转固定 5 × 1 MiB，不可配置）
  sessions:
    feature_enabled: true     # 会话日志功能总开关（默认 true）；false 时不录制且关闭显式开启
    enabled: false            # 新建会话默认是否录制
    # dir: <data-root>/logs/sessions
    format: raw               # raw | text | jsonl
    timestamps: true          # 仅 text/jsonl 生效
    timestamp_template: "{rfc3339}"   # 时间戳模板，见 §2
    filename_template: "{profile}-{session}"  # 文件名模板，见 §2
    scope: output             # output（默认）| input | both；input/both 会记录键盘输入
    skip_empty_lines: false   # 仅 text/jsonl 生效
    strip_ansi: true          # text/jsonl 剥离 ANSI/控制序列（默认 true）；raw 忽略
    group_dirs: false         # 按 Profile 分组创建子目录，见 §3
    rotation: { schedule: daily, max_size_mb: 50, max_files: 20, max_age_days: 30, compress: false, max_duration_hours: 0, max_lines: 0 }
  highlights_enabled: true    # 终端高亮总开关（默认 true）
  highlights: []              # 默认组规则，见 §6
  highlight_groups: {}        # 命名高亮组（按会话/配置分组绑定；内置与 ~/.ssh/config 导入虚拟分组 __builtin__/__sshconfig__ 可显示但默认不启用），见 §6
  highlight_default_group: default  # 默认高亮组：缺省/空/default=隐式默认组 logging.highlights；命名组 id=该组作为默认组
  highlight_default_name: ""        # 可选：隐式默认组显示名；空回退本地化「默认组」（≤64 字符/无控制字符）
```

`logging.app` 仅包含 `enabled`/`dir`/`format`（固定轮转，不提供 `rotation` 配置），且仅控制 Core daemon 共享运维日志；CLI/GUI/MCP 独立进程日志固定使用默认策略与各自文件前缀，不读取本段配置；`logging.sessions.rotation` 与 `runtime.logging.rotation` 为当前会话日志轮转配置（含 `max_duration_hours`、`max_lines`）。terminal Profile 的 `runtime.logging` 可覆盖 `input/output/format/timestamps/timestamp_template/rotation`；继承/extends 规则同配置系统。`logging.sessions.scope`（`output` 默认 / `input` / `both`）决定记录流；全局 `logging.terminal_input: true` 会额外强制包含输入流（安全告警在 `profile.validate` 对 `terminal_input` 或 scope 含输入均报 `profile.semantic.logging_terminal_input`）；实时录制开关强制 `input=false, output=true`。`logging.sessions.skip_empty_lines` 仅对 `text/jsonl` 跳过空白行。`filename_template`/`timestamp_template`/`group_dirs`/`strip_ansi` 与 `highlight_default_name` 均参与 `profile.validate` L3 校验与 GUI 设置页即时写回；`logging.environment`（记录环境变量）已移除（配置中出现按未知字段拒绝）。`logging.sessions.feature_enabled`（默认 `true`）是会话日志功能总开关：为 `false` 时不自动录制（覆盖 `enabled`、`group_defaults`/`profile_defaults` 与 `runtime.logging`），显式 `session.logging` 开启返回稳定错误码 `logging_disabled`（关闭录制与查询始终允许），热更新关闭时 Core 停止当前活动录制；GUI 隐藏会话日志页子配置与状态栏录制段，但保留 `sessions` 子配置。`logging.sessions.enabled: true` 仅在功能开关开启时作为新会话默认录制标志：新建会话自动打开日志并上报 `SessionInfo.recording: true`。实时开关（GUI 状态栏原生录制段、CLI `session logging --on/--off`、MCP `session_logging`）统一走 Core 原生 `session.logging` RPC，只影响当前会话，不修改配置文件。热更新只影响后续日志/写入，不追溯已写内容。**会话级录制状态持久化（ISSUE-003）**：Core 在 `runtime-state.json` 的 `PersistedSession.recording` 中按不可变 `session_id` 记录当前会话录制开关（切换时即持久化，优雅退出时再次捕获）；`--restore-sessions` 恢复会话时复用旧 `session_id` 并按持久化值恢复录制状态（开启则重新挂接 sink，关闭则停止默认自动录制），不按显示名/Profile 名作键。热更新只影响后续日志/写入，不追溯已写内容。

## 5. Core 原生日志架构落点

会话录制是 **Core 原生内置功能**（不是插件）：核心写盘/格式化/轮转/保留由 `crates/logging` 的 `rabby_logging::SessionLogSink` 实现，Core（`apps/core/src/rpc.rs`）直接持有 `session_log_opener` / `session_logging`，不再经过任何 `CoreExtensions` / `SessionLogProvider` 插件间接层。

- **配置与采集**：Core 合并 `global.logging` + `runtime.logging` 解析 `ResolvedSessionLog`，Terminal Actor 负责输出采集/缓冲、安全边界与生命周期；`SessionLogSink` 经 `Box<dyn SessionLogTarget>` 注入 Actor。
- **无插件开关/无 `plugin_disabled`**：不再存在 `com.rabby.builtin.logging` 插件、manifest、动作（`toggle-recording`/`recording-status`）或 `plugins.entries` 禁用语义；`session.logging` 直接按配置与安全规则工作。`plugins.entries` 中的 `com.rabby.builtin.logging` 只是普通配置条目，不匹配任何已发现插件（不产生插件，也不影响原生录制）。
- **GUI / CLI**：GUI 状态栏原生录制段点击直接调用 Core `session.logging` RPC（`IpcClient::session_logging`，连接固定 `source=gui`）；CLI `rabby logs` 为原生内置命令，只读列出会话日志文件元数据（文件名/大小/修改时间），支持 `--dir`/`--limit`，默认 `<data-root>/logs/sessions`；不读取 `global.logging.sessions.dir`、不读取也不输出日志内容。
- **高亮**：`crates/logging/src/highlights.rs` 定义规则模型/校验/编译与行匹配（`HighlightRuleSet`/`HighlightRuleCache`）；`crates/terminal-render/src/highlights.rs` 负责逻辑行到显示列 cell 的映射与样式叠加；GUI `TerminalElement` 仅对可见行应用，不修改终端模型或 IPC snapshot/delta。
- 外部插件若声明 `session.logging` 权限，需 Manifest 声明 + `global.yaml` 授权，操作审计 `source=plugin`；`secret`/keychain 类权限仍硬禁止。插件连接的 `source=plugin` 由 Core 强制，不可伪造。

## 6. 正则高亮规则

```yaml
logging:
  highlights:
    - id: errors
      pattern: '(?i)\b(ERROR|FATAL|panic)\b'
      scope: terminal_output      # terminal_output | app_log | both
      style: { fg: "#FF6B6B", bg: "#3B1F1F", bold: true, underline: true }
      priority: 100
      action: highlight           # 当前仅 highlight；alert/badge 预留
```

语义：

- 默认 `enabled: true`、`scope: both`、`priority: 0`、`action: highlight`；`name` 可选；`id` 非空且唯一（重复后续禁用）。
- `match_mode` 默认 `regex`（Rust `regex` 线性时间引擎）或 `literal`（按字面量子串匹配，特殊字符自动转义）；`pattern` ≤512 字符，空/无效/超长在 `profile.validate` 产生 `profile.semantic.logging_highlight_*` 诊断并禁用该规则，不影响其它规则；零宽匹配渲染忽略。
- 命名高亮组位于 `logging.highlight_groups.<id>`（`name`/`enabled`/`sessions`/`groups`/`rules`）：按会话 Profile id 或配置分组匹配组，组内规则覆盖默认规则；配置文件中的 `enabled: false` 可为绑定会话关闭高亮（GUI 不提供每组开关，统一在「会话绑定」中选择「关闭高亮」）；未命中任何组时使用默认组规则；会话绑定页显示用户分组/未分组以及内置（`__builtin__`）与 `~/.ssh/config` 导入（`__sshconfig__`）虚拟分组，后两者及其中会话默认保持默认回退、不自动绑定，需用户手动选择绑定后写入 `groups`/`sessions`。`highlights_enabled: false` 全局关闭。同名/无效组规则同样由 `profile.validate` 产生组作用域诊断。
- 默认组显示名可由 `logging.highlight_default_name` 配置：空/缺省回退 GUI 本地化「默认组 / Default group」标签；非空时须非空白、≤64 字符且不含控制字符（`profile.semantic.logging_highlight_default_name`），仅影响显示名称，不改变默认组规则、绑定或 ID。GUI 默认组行提供编辑/重命名入口（复用组对话框，不提供删除）。
- 默认组可配置（`logging.highlight_default_group`）：缺省/空/`"default"` 表示使用隐式默认组 `logging.highlights`；值为命名组 id 时，未绑定会话（含内置会话）使用该命名组的规则（尊重该组 `enabled: false`，此时关闭高亮）；显式会话/配置分组绑定仍优先于默认组；指向不存在的命名组时回退 `logging.highlights`。GUI 高亮组行通过星标设置默认组（隐式默认组写回 `"default"`，命名为该组 id）；当前默认的命名组不可删除，需先将其他组设为默认。
- 默认组 `logging.highlights` 缺省时带有常用默认规则（时间戳、IPv4/IPv6、MAC 地址、日志级别 ERROR/WARN/INFO/DEBUG、URL、UUID）；这些规则与用户规则完全一致，可在「高亮组 → 默认组」中直接编辑/删除，显式写入 `highlights: []` 可清空默认组。不存在独立的“内置高亮组/内置模板”概念。
- 匹配按渲染逻辑行（去尾部空白）；子串按显示列宽映射回 cell span，正确处理 CJK/emoji/组合字符。多规则按 `priority` 降序、同级配置顺序，先匹配优先，不重复叠加；未指定样式属性保留原 ANSI/主题样式；三态属性 `true` 强制开启、`false` 强制关闭、省略保留。
- `action` 仅 `highlight` 生效；`alert`/`badge` 产生 warning 并忽略；未知值为 error。规则数 >50 产生性能 warning。
- 扩展预留：告警/计数徽标；规则只影响显示，不支持执行脚本/外发内容。

## 7. 验收要点

1. 调试/会话日志时间戳与 `timezone` 正确（含 `timestamp_template` 变量与 `raw` 忽略时间戳的语义）；轮转（时间/大小/时长/行数）、保留清理与归档命名正确，不截断字符/行；`filename_template` 与 `group_dirs` 按规则落盘且不覆盖既有文件/不逃逸目录。
2. 慢磁盘不阻塞终端；日志/错误无秘密明文；会话日志默认关闭，录制开关状态在状态栏与 `SessionInfo.recording` 一致。
3. 原生日志不受插件开关影响（不存在 `plugin_disabled` 语义）；关闭默认录制或实时停用后不新建/续写日志且不崩溃；CLI `logs` 只返回元数据。
4. 高亮：优先级/多规则/宽字符映射正确，无效正则在 `profile.validate` 报诊断，仅可见行处理无明显性能回退。
5. 配置热更新仅影响后续日志与显示；跨平台数据目录解析正确。
6. 调试日志进程隔离：Core 共享运维日志与 CLI/GUI/MCP 独立进程日志（`rabby-cli.log`/`rabby-gui.log`/`rabby-mcp.log`）前缀互不复用；日志目录不可写时客户端降级为仅 stderr 不失败，已有全局 subscriber 时重复初始化不 panic、不创建额外文件。
