---
id: 08-logging
title: "日志记录与高亮"
summary: "调试/会话日志格式、轮转保留、正则高亮与原生 logging 架构"
type: spec
status: current
order: 8
updated: 2026-12-31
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
- 触发器命中的运维调试日志只记录会话 id、规则名与截断后的命中文本（单行、最多 80 个字符，控制字符转义），**绝不记录发送内容**（发送模板可能含口令/控制序列）；触发器规则本身以明文保存在 Core 管理的 `kind: triggers` Profile，需要自动填设备口令等敏感场景不应在触发器中写真实密码。
- 不提供可信 SHM 日志数据面：现有 SHM 是有损/重同步的终端显示加速，不用于日志写盘。

## 2. 时间戳与格式

- 默认 RFC 3339；`timezone: local | utc`。`text` 格式为 `<timestamp> <message>`（只加配置的时间戳，不附带 `INFO`/流名等前缀）；JSONL 字段 `ts/level/component/session_id/message`。
- 会话日志格式：`text`（默认）| `raw`（原始输出字节）| `jsonl`；时间戳按写入块生成，不依赖文件 mtime。
- 内容时间戳模板 `logging.sessions.timestamp_template`（默认 `{rfc3339}`）：支持 `{rfc3339}`（含毫秒与偏移，如 `2026-12-23T21:30:00.123+08:00` / UTC 为 `Z`）、`{date}`（`YYYY-MM-DD`）、`{time}`（`HH:MM:SS`）、`{time_ms}`（`HH:MM:SS.mmm`）、`{offset}`（`+HH:MM` 或 `Z`）、`{epoch}`（Unix 秒）、`{epoch_ms}`（Unix 毫秒）；字面量可自由组合，未知变量、未闭合花括号、控制字符或超长（>128 字符）由 `profile.validate` 报 `profile.semantic.logging_timestamp_template`。`runtime.logging.timestamps` / `runtime.logging.timestamp_template` 可按 Profile 覆盖；`timezone` 始终作用于模板中所有日期/时间/偏移变量。
- **`raw` 语义**：逐字节原样写入终端输出（不含时间戳、不跳过空行、不做换行归一化、不剥离 ANSI）；`timestamps` / `timestamp_template` / `skip_empty_lines` / `strip_ansi` 仅对 `text`/`jsonl` 生效，GUI 在 `raw` 下隐藏这些控件避免无效设置（`strip_ansi` 在 GUI 为二选一「去掉 / 不去掉」）。需要时间戳或清洗输出请选择 `text` 或 `jsonl`。
- **ANSI/控制序列剥离**：`logging.sessions.strip_ansi`（默认 `true`）仅对 `text`/`jsonl` 生效：写入前经 `crates/logging/src/ansi.rs` 纯函数状态机移除 CSI（`ESC [` / C1 `U+009B`）、OSC（BEL/ST 终止）、DCS/SOS/PM/APC（ST 终止）及两字节/中间态 ESC 序列（如字符集 `ESC ( B`），状态跨输出块边界保持；同时按终端行编辑语义应用退格（`0x08` 删除当前行前一字符）并忽略其余非制表 C0 控制字符/`0x7f`；普通文本、换行、制表符与 Unicode 原样保留。`raw` 忽略该开关并逐字节写入。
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
    feature_enabled: false    # 会话日志功能总开关（默认 false，默认禁用）；false 时不录制且关闭显式开启
    enabled: false            # 新建会话默认是否录制
    # dir: <data-root>/logs/sessions
    format: text              # raw | text（默认）| jsonl
    timestamps: true          # 仅 text/jsonl 生效
    timestamp_template: "{rfc3339}"   # 时间戳模板，见 §2
    filename_template: "{profile}-{session}"  # 文件名模板，见 §2
    scope: output             # output（默认）| input | both；input/both 会记录键盘输入
    skip_empty_lines: false   # 仅 text/jsonl 生效
    strip_ansi: true          # text/jsonl 剥离 ANSI/控制序列（默认 true）；raw 忽略
    group_dirs: false         # 按 Profile 分组创建子目录，见 §3
    rotation: { schedule: daily, max_size_mb: 50, max_files: 20, max_age_days: 30, compress: false, max_duration_hours: 0, max_lines: 0 }
  highlights_enabled: false   # 关键字高亮总开关（默认 false，默认禁用；对终端输出与日志高亮均生效）
  highlights: []              # 内置「默认」方案的规则；缺省时使用 8 条内置规则，显式 [] 可清空，见 §6
  highlight_groups: {}        # 命名高亮方案（按 profile 绑定；规则/enabled 语义见 §6）
  highlight_enabled_profiles: []  # 按 profile 开启终端高亮的 profile id 列表（默认全关，含内置/SSH 导入）
  highlight_bindings: {}      # profile id -> 方案 id（"default" 或 highlight_groups 键；缺省跟随全局默认方案）
  highlight_default_group: default  # 默认方案：缺省/空/default=内置默认方案 logging.highlights；命名方案 id=该方案作为默认方案
  highlight_default_name: ""        # 可选：内置默认方案显示名；空回退本地化「默认组」（≤64 字符/无控制字符）
```

`logging.app` 仅包含 `enabled`/`dir`/`format`（固定轮转，不提供 `rotation` 配置），且仅控制 Core daemon 共享运维日志；CLI/GUI/MCP 独立进程日志固定使用默认策略与各自文件前缀，不读取本段配置；`logging.sessions.rotation` 与 `runtime.logging.rotation` 为当前会话日志轮转配置（含 `max_duration_hours`、`max_lines`）。terminal Profile 的 `runtime.logging` 可覆盖 `input/output/format/timestamps/timestamp_template/rotation`；继承/extends 规则同配置系统。`logging.sessions.scope`（`output` 默认 / `input` / `both`）决定记录流；全局 `logging.terminal_input: true` 会额外强制包含输入流（安全告警在 `profile.validate` 对 `terminal_input` 或 scope 含输入均报 `profile.semantic.logging_terminal_input`）；实时录制开关强制 `input=false, output=true`。`logging.sessions.skip_empty_lines` 仅对 `text/jsonl` 跳过空白行。`filename_template`/`timestamp_template`/`group_dirs`/`strip_ansi` 与 `highlight_default_name` 均参与 `profile.validate` L3 校验与 GUI 设置页即时写回；`logging.environment`（记录环境变量）已移除（配置中出现按未知字段拒绝）。`logging.sessions.feature_enabled`（默认 `true`）是会话日志功能总开关：为 `false` 时不自动录制（覆盖 `enabled`、`group_defaults`/`profile_defaults` 与 `runtime.logging`），显式 `session.logging` 开启返回稳定错误码 `logging_disabled`（关闭录制与查询始终允许），热更新关闭时 Core 停止当前活动录制；GUI 隐藏会话日志页子配置与状态栏录制段，但保留 `sessions` 子配置。`logging.sessions.enabled: true` 仅在功能开关开启时作为新会话默认录制标志：新建会话自动打开日志并上报 `SessionInfo.recording: true`。实时开关（GUI 状态栏原生录制段、CLI `session logging --on/--off`、MCP `session_logging`）统一走 Core 原生 `session.logging` RPC，只影响当前会话，不修改配置文件。热更新只影响后续日志/写入，不追溯已写内容。**会话级录制状态持久化（ISSUE-003）**：Core 在 `runtime-state.json` 的 `PersistedSession.recording` 中按不可变 `session_id` 记录当前会话录制开关（切换时即持久化，优雅退出时再次捕获）；`--restore-sessions` 恢复会话时复用旧 `session_id` 并按持久化值恢复录制状态（开启则重新挂接 sink，关闭则停止默认自动录制），不按显示名/Profile 名作键。热更新只影响后续日志/写入，不追溯已写内容。

## 5. Core 原生日志架构落点

会话录制是 **Core 原生内置功能**（不是插件）：核心写盘/格式化/轮转/保留由 `crates/logging` 的 `rabby_logging::SessionLogSink` 实现，Core（`apps/core/src/rpc.rs`）直接持有 `session_log_opener` / `session_logging`，不再经过任何 `CoreExtensions` / `SessionLogProvider` 插件间接层。

- **配置与采集**：Core 合并 `global.logging` + `runtime.logging` 解析 `ResolvedSessionLog`，Terminal Actor 负责输出采集/缓冲、安全边界与生命周期；`SessionLogSink` 经 `Box<dyn SessionLogTarget>` 注入 Actor。
- **无插件开关/无 `plugin_disabled`**：不再存在 `com.rabby.builtin.logging` 插件、manifest、动作（`toggle-recording`/`recording-status`）或 `plugins.entries` 禁用语义；`session.logging` 直接按配置与安全规则工作。`plugins.entries` 中的 `com.rabby.builtin.logging` 只是普通配置条目，不匹配任何已发现插件（不产生插件，也不影响原生录制）。
- **GUI / CLI**：GUI 状态栏原生录制段点击直接调用 Core `session.logging` RPC（`IpcClient::session_logging`，连接固定 `source=gui`）；CLI `rabby logs` 为原生内置命令，只读列出会话日志文件元数据（文件名/大小/修改时间），支持 `--dir`/`--limit`，默认 `<data-root>/logs/sessions`；不读取 `global.logging.sessions.dir`、不读取也不输出日志内容。
- **高亮**：`crates/logging/src/highlights.rs` 定义规则模型/校验/编译与匹配（`HighlightRuleSet`/`HighlightRuleCache`，含 anyMatch 预筛、unsafe regex 拒绝、大小写/全字匹配与长段安全策略）；`crates/session/src/highlight/` 实现终端输出流的关键字高亮管线（`TerminalHighlighter`：ANSI 分词、完整 SGR 状态跟踪与精确恢复、carry/兜底刷新、全屏暂停、8ms 降级、热替换/卸载），挂在 `SessionMiddleware` 末端；`apps/core/src/highlights.rs` 按全局配置编译有效规则并在会话打开/配置热更新/重连时挂载、热替换或卸载（先冲刷 carry 再移除）；`crates/terminal-render/src/highlights.rs` 保留为日志展示层叠加渲染（逻辑行到显示列 cell 映射，不修改终端模型或 IPC snapshot/delta），GUI 终端渲染直接显示注入后的 SGR cell，不再对终端输出做二次 paint-time 叠加。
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

- 默认 `enabled: true`、`scope: both`、`priority: 0`、`action: highlight`、`case_sensitive: false`、`whole_word: false`；`name` 可选（GUI 留空时取自匹配内容前 30 字符）；`id` 非空且唯一（重复后续禁用）。
- `match_mode` 默认 `regex`（Rust `regex` 线性时间引擎，`u` Unicode 语义）或 `literal`（按字面量子串匹配，特殊字符自动转义）；`case_sensitive: false` 时按忽略大小写编译（默认）；`whole_word: true` 仅对 `literal` 生效，按 `\b...\b` 边界匹配。`pattern` ≤512 字符；空/超长/非法正则/unsafe regex（嵌套量词等灾难性回溯形态，如 `(a+)+`、`(\w+)*`、`(?:a+){2,}`、`(a|aa)+`）在 `profile.validate` 产生 `profile.semantic.logging_highlight_*`（含 `logging_highlight_unsafe`）诊断并禁用该规则，不影响其它规则；编译时同样拒绝 unsafe regex；零宽匹配忽略。列表顺序即优先级（`priority` 降序、同级配置顺序），靠前规则先占用命中区间，后续重叠匹配不再生效；GUI 列表按配置顺序展示（不提供上移/下移操作）。
- 内置「默认」方案 `logging.highlights` 缺省时含 8 条内置规则：IPv4 地址、版本号、ERROR/WARN/INFO/DEBUG 日志级别、时间戳、十六进制地址（`0x...`）；显式 `highlights: []` 可清空。规则与用户规则完全一致，可编辑/删除/恢复；「恢复内置规则」只还原内置默认方案及其 8 条规则，不影响用户自建方案与规则。不存在独立的隐藏内置层。
- 命名高亮方案位于 `logging.highlight_groups.<id>`（`name`/`enabled`/`sessions`/`groups`/`rules`）；`name` 留空回退 id，`enabled: false` 可为绑定会话关闭高亮；同名/无效规则同样产生组作用域诊断。`highlight_default_group` 指向默认方案（缺省/空/`"default"`=内置默认方案；命名方案 id=该方案作为默认方案；不存在时回退内置默认方案）；有且仅有一个默认星标；当前默认的命名方案不可删除。
- 默认方案显示名可由 `logging.highlight_default_name` 配置：空/缺省回退 GUI 本地化「默认组 / Default group」；非空须非空白、≤64 字符且无控制字符（`profile.semantic.logging_highlight_default_name`）。
- **终端高亮三层启用**（issue #32 功能三）：① `logging.highlights_enabled` 模块总开关（默认 `false`，默认禁用）；② `logging.highlight_enabled_profiles` 按 profile 显式开启（默认全关，含内置/SSH 导入 profile）；③ 每个 profile 通过 `logging.highlight_bindings` 选择方案（缺省/`"default"` 跟随全局默认方案）且解析后的方案至少有一条启用且可生效（非空样式）的规则。仅三层同时满足才为该会话挂载中间件；任意一层关闭即先冲刷 carry 尾部再从会话中间件链移除，零残留。配置/方案/规则/绑定变更热替换编译规则并保留流状态；会话重连为新 stream 重置高亮状态并清理旧残留；会话重载/配置同步同样热更新。
- **终端输出流管线**：中间件挂在 `SessionMiddleware` 末端，只观察/改写显示输出流；UTF-8 按完整码点解码（跨块多字节字符/emoji/生僻字不切坏）；ANSI 分词器把输出拆为文本段与控制序列，控制序列原样透传并喂给 SGR/全屏状态机，仅文本段参与匹配。无命中且无暂存时原样转发原始字节（不重编码）；命中注入顺序为「高亮 SGR（真彩色前景 38;2、背景 48;2、粗体 1、下划线 4 等）→ 命中文本 → `ESC[0m` → 精确恢复原 SGR 状态」。SGR 状态机完整跟踪粗体/暗淡/斜体/下划线/双下划线/样式下划线/闪烁/快速闪烁/上划线/上下标/反显/隐藏/删除线及前景/背景/下划线色（16/256/真彩色与冒号子参数）。规则样式沿用 `truecolor` 颜色；`token:` 颜色在 Core 流式注入中无法解析时跳过颜色属性（其余属性仍生效）。
- **性能与安全保护**：所有规则合并为 anyMatch 预筛（无可能命中时跳过逐条扫描）；正则模式最长 512 字符；unsafe regex 保存与编译双重拒绝；含用户正则的规则集遇到 >2048 字符文本段直接原样透传；纯字面量规则集长段使用滑动窗口（2048 字符核心 + 512 字符上下文）；单次处理超过 8ms 预算时降级为 2 秒透传（仅维护 SGR/全屏状态机）。输出块末尾不完整转义/未结束文本运行暂存到 carry（上限 8KB，按字素边界切割；不完整 UTF-8 拼接完整后再匹配），行结束 `\n`/`\r` 与控制字符立即冲刷；默认文本暂存 16ms、未完成转义 50ms 兜底刷新（到期限通过正常匹配冲刷，不吞输出）。检测 `?1049h`/`?47h`/`?1047h` 及其 `l` 序列，全屏程序运行期间暂停匹配并原样透传，退出后恢复。单条规则非法只跳过该规则；处理异常重置流状态并原样转发暂存+原始数据。
- **日志展示层高亮**：`resolve_highlight_rules_for` 仍服务于日志/展示层规则解析（沿用旧的 `highlight_disabled_sessions`/`highlight_disabled_groups` 与按组绑定语义）；GUI 终端渲染不再对终端输出做 paint-time 二次叠加，避免与流式注入重复并确保全屏暂停语义。
- 匹配按文本段/逻辑行；多规则先匹配优先、不重复叠加（终端流式注入每条规则可同时叠加 fg/bg/粗体/下划线/斜体/删除线/反显；展示层叠加保留三态属性语义：未指定保留原样式、`true` 强制开启、`false` 强制关闭）。宽字符/组合字符映射不切坏 cell。
- `action` 仅 `highlight` 生效；`alert`/`badge` 产生 warning 并忽略；未知值为 error。规则数 >50 产生性能 warning。
- 扩展预留：告警/计数徽标；规则只影响显示，不支持执行脚本/外发内容。

## 7. 验收要点

1. 调试/会话日志时间戳与 `timezone` 正确（含 `timestamp_template` 变量与 `raw` 忽略时间戳的语义）；轮转（时间/大小/时长/行数）、保留清理与归档命名正确，不截断字符/行；`filename_template` 与 `group_dirs` 按规则落盘且不覆盖既有文件/不逃逸目录。
2. 慢磁盘不阻塞终端；日志/错误无秘密明文；会话日志默认关闭，录制开关状态在状态栏与 `SessionInfo.recording` 一致。
3. 原生日志不受插件开关影响（不存在 `plugin_disabled` 语义）；关闭默认录制或实时停用后不新建/续写日志且不崩溃；CLI `logs` 只返回元数据。
4. 高亮：优先级/多规则/宽字符映射正确；规则大小写/全字匹配/unsafe regex 拒绝与 `profile.validate` 诊断正确；终端高亮三层启用默认全关、按 profile 绑定方案+开关、热替换保留流状态、关闭/删除先冲刷 carry 再移除零残留；SGR 注入顺序与全属性精确恢复、carry 边界/16ms/50ms 兜底、全屏暂停恢复、长段策略与 8ms 降级符合 issue #32 功能三；日志展示层高亮不回归。
5. 配置热更新仅影响后续日志与显示；跨平台数据目录解析正确。
6. 调试日志进程隔离：Core 共享运维日志与 CLI/GUI/MCP 独立进程日志（`rabby-cli.log`/`rabby-gui.log`/`rabby-mcp.log`）前缀互不复用；日志目录不可写时客户端降级为仅 stderr 不失败，已有全局 subscriber 时重复初始化不 panic、不创建额外文件。
