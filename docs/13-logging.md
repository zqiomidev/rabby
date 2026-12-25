# 日志记录与高亮规则（Logging / Log Highlights）

> 状态：设计稿，**低优先级**；其中 §5 正则高亮规则与终端渲染已实现（`crates/logging/src/highlights.rs`、`crates/terminal-render/src/highlights.rs`、GUI `TerminalElement` 绘制叠加），其余日志写入/轮转按既有实现推进。
> 目标：提供两类日志能力：
> 1. 带时间戳、可轮转的日志记录（调试日志 + 会话/终端日志）；
> 2. 通过 Profile 配置正则规则，对终端输出/日志行进行匹配并高亮显示（可扩展告警/标记）。
> 所有配置遵循 P1（一切配置皆 Profile），日志实现遵循 P2（Core 为唯一运行中心）与安全脱敏原则。

## 1. 日志分类

| 类型 | 来源 | 默认 | 用途 |
| --- | --- | --- | --- |
| 调试日志（app log） | Core / CLI / GUI / MCP Server 的 tracing 日志 | 开启（默认 info） | 自身调试、故障排查、审计辅助 |
| 会话日志（session log） | 终端会话输入/输出 | **默认关闭**（Profile 显式开启） | 保存终端交互历史，便于回溯 |
| 审计日志 | Core 输入/命令调用审计（现有） | 开启 | 记录 `source`/`session_id`/调用来源等，不含秘密 |

约束：

- 任何日志都不得写入秘密明文（keychain 值、密码、passphrase、MCP Token、完整环境变量、`secret://` 解析结果）。
- 会话日志可能包含程序输出中的敏感信息，默认关闭并在 Profile/UI 中提示风险。
- `terminal_input` 默认 false；开启输入记录时仍需排除秘密输入（如 SSH 密码提示阶段不记录或脱敏）。
- 日志写入失败不得阻塞终端 Actor/UI（有界队列 + 后台 writer，丢弃/错误计数可观测）。

## 2. 时间戳与格式

- 统一默认使用 RFC 3339（ISO 8601）带时区本地/UTC 可选（`timezone: local | utc`），例如 `2026-12-23T21:30:00.123+08:00`。
- 日志行前缀（调试日志与文本会话日志）：`<timestamp> <LEVEL> <component> <message>`；JSONL 使用字段 `ts`、`level`、`component`、`session_id`、`message`。
- 时间戳在写入每条日志/每个输出块时生成，不依赖文件 mtime。
- 文件名中的时间戳采用文件系统安全格式（如 `2026-12-23T21-30-00`），与内容时间戳格式解耦。

## 3. 轮转（Rotation）

支持按时间与按大小轮转，二者可同时配置（先触发者生效）：

- **时间轮转**：`hourly` / `daily` / `weekly`。
- **大小轮转**：单文件超过 `max_size_mb` 时切分（如 10/20/50 MiB），切分时保证不把一行/一个 UTF-8 字符拆断。
- **保留策略**：`max_files`（保留最近 N 个归档）与 `max_age_days`（按时间清理）；清理时只删除本应用命名的归档文件，不误删目录内其它文件。
- **归档命名**：`<prefix>.<timestamp>[.<seq>].log`；归档如启用压缩使用 `.log.gz`（体积大时可选），不阻塞主流程。
- **活跃文件**：写入当前活跃文件；轮转时关闭旧文件 → 重命名归档 → 新建活跃文件；崩溃恢复时忽略损坏的半写临时文件。
- **并发安全**：同一进程内串行 writer；多进程（Core/GUI/CLI/MCP Server 分别写调试日志）各写独立前缀文件，不共享同一活跃文件。
- **默认路径**（统一数据根见 docs/14 §4）：
  - 所有平台默认日志根：`<data-root>/logs`。`<data-root>` 解析顺序：`DOTTERM_DATA_DIR` → 便携 `<安装根>/data`（安装目录可写或存在 `.portable`）→ 每用户数据目录（Windows `%LOCALAPPDATA%\dotterm`、macOS `~/Library/Application Support/dotterm`、Linux `$XDG_DATA_HOME/dotterm` 或 `~/.local/share/dotterm`）。
  - 可用 `DOTTERM_LOG_DIR` 或 `global.logging.app.dir` 覆盖调试日志目录；相对 `logging.*.dir` 锚定到 `<data-root>`。
  - 会话日志默认在 `<data-root>/logs/sessions/`，按 Profile/session 前缀区分：`<profile_id>-<session_id>.<timestamp>.log`。
  - 旧版用户目录 `~/.config/dotterm` 中的 Profile/插件会在首次启动时复制迁移；历史日志不迁移、保留原处。

## 4. Profile 配置（`global.logging` 与 `runtime.logging`）

### 4.1 全局默认（`kind: global`）

```yaml
logging:
  level: info                 # 调试日志级别
  terminal_input: false       # 是否记录终端输入（默认 false）
  environment: false          # 是否记录环境变量（默认 false）
  timezone: local             # local | utc

  app:                        # 调试日志
    enabled: true
    dir: ~/.local/state/dotterm/logs   # 可按平台默认省略
    format: text              # text | jsonl
    rotation:
      schedule: daily         # hourly | daily | weekly | none
      max_size_mb: 20
      max_files: 10
      max_age_days: 14
      compress: false

  sessions:                   # 会话/终端日志
    enabled: false            # 默认关闭；也可由 terminal.runtime.logging 开启
    dir: logs/sessions
    format: raw               # raw（原始输出字节流）| text | jsonl
    timestamps: true
    rotation:
      schedule: daily
      max_size_mb: 50
      max_files: 20
      max_age_days: 30
      compress: false

  highlights: []              # 日志/终端高亮规则，见 §5
```

### 4.2 终端 Profile 覆盖（`kind: terminal`）

```yaml
runtime:
  logging:
    input: false
    output: true              # 是否记录该 Profile 会话输出
    format: text              # 可覆盖 global.logging.sessions.format
    rotation:                 # 可覆盖 global.logging.sessions.rotation
      schedule: daily
      max_size_mb: 50
```

规则：

- `global.logging` 提供默认值；terminal Profile 的 `runtime.logging` 覆盖 enabled/input/output/format/rotation（继承与 `extends` 仍适用）。
- 未显式配置时：调试日志开启、会话日志关闭、时间戳开启。
- `global.logging.sessions.enabled: true` 是持久化的“默认开启录制”标志：新建会话自动创建 SessionLogSink 并上报 `SessionInfo.recording: true`。
- GUI 右下角会话状态栏的录制开关（及 CLI `session logging --on/--off`、MCP `session_logging`）通过 Core `session.logging` 对**当前会话**实时开始/停止录制，复用同一 `ResolvedSessionLog` 与安全日志目录（`logs/sessions` 或配置的 `dir`）；实时手动开启强制 `output=true` 且 `input=false`，避免记录交互式键入的密码/秘密；停止/关闭会话时异步 writer 刷新并归档。
- 任何录制内容、错误、RPC 响应、界面都不得出现 keychain 值、SSH 密码/passphrase、`secret://` 解析值、MCP Token 等秘密。手动/默认录制均不写这些秘密值。
- 路径支持 `~` 与变量展开；不可写路径在 Profile 校验/启动时给出明确诊断，不静默失败。
- 配置变更热更新：仅影响新日志文件/后续写入，不追溯改写已写内容。

## 5. 正则高亮规则（Log Highlights）

用于在终端输出（渲染网格/滚动行）以及日志视图中按规则匹配并高亮，后续可扩展告警/标记。

### 5.1 规则模型

```yaml
logging:
  highlights:
    - id: errors
      name: 错误日志
      enabled: true
      pattern: '(?i)\b(ERROR|FATAL|panic|exception|traceback)\b'
      scope: terminal_output      # terminal_output | app_log | both
      style:
        fg: "#FF6B6B"             # hex 颜色（#RGB/#RRGGBB）或主题 token（如 token:status.danger）
        bg: "#3B1F1F"             # 可选
        bold: true
        italic: false
        underline: true
        strikethrough: false
        invert: false
      priority: 100               # 数值越大优先级越高；相同按配置顺序
      action: highlight           # highlight（当前）| alert / badge（后续扩展：告警/计数/状态标记）

    - id: warnings
      enabled: true
      pattern: '(?i)\bWARN(ING)?\b'
      scope: terminal_output
      style: { fg: "#E5C07B", bold: true }
      priority: 50
```

规则语义：

- 默认值：`enabled: true`、`scope: both`、`priority: 0`、`action: highlight`；`name` 可选。
- `pattern`：使用 Rust `regex`（线性时间，禁止回溯型正则引擎），长度上限 512 字符；编译失败在 Profile `profile.validate` 中产生明确诊断（含行列/规则 id），该规则禁用但不影响其它规则。空 pattern 同样报错；零宽匹配在渲染时忽略。
- `scope`：`terminal_output`（终端输出行高亮）、`app_log`（调试日志/日志视图）、`both`；首版优先支持 `terminal_output`。当前 GUI 无独立日志视图，`app_log` 规则已可按文本行匹配（`HighlightRuleSet::compile(..., AppLog)`），待日志视图接入时直接复用。
- 匹配单位：按终端渲染后的逻辑行/日志行文本匹配（终端行去除尾部空白后匹配）；匹配到子串后按显示列宽映射回 cell span，正确处理宽字符/CJK/emoji/组合字符（不得打断宽字符 cell 或造成错位；仅命中组合字符时归属其基字符所在 cell）。
- 样式叠加：在原 ANSI/主题样式之上覆盖规则指定的 fg/bg/属性；未指定（`null`/省略）的属性保留原样式；`bold`/`italic`/`underline`/`strikethrough`/`invert` 为三态：`true` 强制开启、`false` 强制关闭、省略保留原样式。`invert: true` 在已有反显上保持/强制反显（OR），`invert: false` 清除既有反显；已确定且有单测覆盖。
- 多规则冲突：按 `priority` 降序、同级按配置顺序，先匹配优先；同一字符/列不重复叠加，后规则仅覆盖未命中列，冲突区间可被拆分为多段 span。`action: highlight` 只改变显示，不修改底层终端模型/回放内容。
- `action`：`alert`/`badge` 为预留值，当前产生 warning 诊断且不生效（规则被忽略）；未知值产生 error 诊断。`id` 必须非空且在规则集中唯一（重复 id 的后续规则禁用）。
- 校验诊断：无效正则为 `profile.semantic.logging_highlight_regex`；超长为 `..._pattern_too_long`；空 pattern 为 `..._pattern`；颜色错误为 `..._color`；scope 为 `..._scope`；id 为 `..._id`；action 为 `..._action`；非整数 priority 为 `..._priority`（规则字段由 L2 schema 校验类型/未知字段）；规则数 >50 时在 `highlights` 上给出 `..._too_many` 性能 warning。诊断指向 `/logging/highlights/<i>/<field>` 并包含规则 id。
- 性能：规则预编译并按规则集指纹缓存（`HighlightRuleCache`，配置热更新后指纹变化自动重编译/失效）；在 render 帧中仅对可见行匹配，不阻塞终端 Actor；大量规则（>50）给出性能提示/诊断。
- 扩展（后续）：`action: alert`（命中后状态栏/标签提示或系统通知）、`action: badge`（会话计数徽标）、规则按 Profile/会话作用域覆盖；首版不强制实现。
- 安全：正则与样式仅影响显示；不把日志/终端内容外发；不支持在规则中执行脚本/命令。

## 6. 架构落点（建议，具体实现时细化）

- 日志 writer/轮转：Core 与各客户端共用的独立小 crate（如 `crates/logging`），基于 `tracing` + 自定义 rolling writer；会话日志由 Core Session Actor/日志 sink 写入（异步、有界队列）。
- 配置解析/校验：`crates/profile` 扩展 `logging`/`runtime.logging`/`logging.highlights` 模型与语义诊断（无效正则/路径/轮转参数）。
- 高亮匹配：已实现为两部分——`crates/logging/src/highlights.rs` 定义强类型规则模型、校验与 `regex` 编译/行匹配（`HighlightRuleSet`/`HighlightRuleCache`，Profile 与渲染器共用同一模型）；`crates/terminal-render/src/highlights.rs` 负责逻辑行文本到显示列 cell 的映射与 ANSI/主题样式叠加（纯逻辑，不依赖 GPU/GUI）。GUI 在 `TerminalElement` 绘制可见行时应用；CLI attach/日志视图可按需复用并可选映射 ANSI 颜色。
- 不把日志高亮耦合进 Core 的终端模型；不影响 `session.snapshot` / delta 数据内容（高亮是展示层叠加）。

## 7. 验收标准（低优先级，后续排期时执行）

1. **时间戳**：调试日志与会话日志每条/每块含正确时间戳；`timezone` 可切换；文件名时间戳不与内容混淆。
2. **轮转**：时间轮转（模拟时钟/小周期）与大小轮转（小 max_size）均生成归档并新建活跃文件；`max_files`/`max_age_days` 正确清理；归档压缩不损坏内容；写入不跨行/字符截断。
3. **非阻塞与安全**：慢磁盘/队列满不阻塞终端输出；日志/错误中不出现秘密明文；会话日志默认关闭，开启有提示；状态栏录制开关与持久化 `logging.sessions.enabled` 默认真实写入日志且不记录输入秘密。
4. **高亮规则**：有效正则按样式高亮，优先级/多规则顺序正确；无效正则在 `profile.validate` 报告诊断且不崩溃；宽字符/CJK/emoji 映射无错位；仅可见行处理下无明显性能回退。
5. **配置**：YAML 解析与继承覆盖；热更新只影响后续日志/显示；跨平台默认路径正确。
