---
id: 08-logging
title: "日志记录与高亮"
summary: "调试/会话日志格式、轮转保留、正则高亮与内置 logging 插件边界"
type: spec
status: current
order: 8
updated: 2026-12-26
related: [02-architecture, 03-profile-spec, 10-plugin-sdk]
---

# 日志记录与高亮规则

> 状态：已实现。关联：[02-architecture.md](02-architecture.md)、[03-profile-spec.md](03-profile-spec.md)、[08-logging.md](08-logging.md)、[10-plugin-sdk.md](10-plugin-sdk.md)。

## 1. 日志分类

| 类型 | 来源 | 默认 | 说明 |
| --- | --- | --- | --- |
| 调试日志（app log） | Core / CLI / GUI / MCP Server 的 `tracing` | 开启（info） | 故障排查与审计辅助 |
| 会话日志（session log） | 终端会话输出/输入 | 默认关闭 | 保存终端交互历史；由内置 logging 插件写盘 |
| 审计日志 | Core 操作审计 | 开启 | 记录 `source`/`session_id`/操作摘要，不含载荷与秘密 |

安全约束（硬性）：

- 任何日志、错误、RPC/MCP 响应与界面都不得出现秘密明文：keychain 值、SSH 密码/passphrase、MCP Token、`secret://` 解析结果、完整环境变量。
- 会话日志可能包含屏幕输出中的敏感信息，默认关闭；`terminal_input` 默认 false，手动开启录制时也强制 `input=false, output=true`。
- 写入失败不得阻塞终端 Actor/UI（有界队列 + 后台 writer）；日志中的敏感开关与路径诊断遵循 Profile 校验。
- 不提供可信 SHM 日志数据面：现有 SHM 是有损/重同步的终端显示加速，不用于日志写盘。

## 2. 时间戳与格式

- 默认 RFC 3339；`timezone: local | utc`。文本前缀 `<timestamp> <LEVEL> <component> <message>`；JSONL 字段 `ts/level/component/session_id/message`。
- 会话日志格式：`raw`（原始输出字节）| `text` | `jsonl`；时间戳按写入块生成，不依赖文件 mtime。
- 文件名时间戳使用文件系统安全格式，与内容时间戳解耦。

## 3. 轮转与保留

- 时间轮转 `hourly | daily | weekly | none`，大小轮转 `max_size_mb`（先触发者生效）；切分不拆断 UTF-8 字符/逻辑行。
- 保留策略 `max_files` 与 `max_age_days`；只清理本应用命名的归档文件。
- 归档命名 `<prefix>.<timestamp>[.<seq>].log`（可选 `.log.gz`）；轮转顺序为关闭旧文件 → 重命名 → 新建活跃文件；忽略损坏的临时文件。
- 默认路径：日志根 `<data-root>/logs`（解析见 docs/09 §4）；调试日志可用 `DOTTERM_LOG_DIR` 或 `global.logging.app.dir` 覆盖；会话日志默认 `<data-root>/logs/sessions/`，文件按 `<profile_id>-<session_id>.<timestamp>.log` 区分；相对 `logging.*.dir` 锚定 `<data-root>`。
- 旧目录 `~/.config/dotterm` 的配置/插件首次启动复制迁移；日志不迁移。

## 4. 配置（`global.logging` 与 `runtime.logging`）

```yaml
logging:
  level: info
  terminal_input: false
  environment: false
  timezone: local
  app:
    enabled: true
    # dir: <data-root>/logs
    format: text              # text | jsonl
    rotation: { schedule: daily, max_size_mb: 20, max_files: 10, max_age_days: 14, compress: false }
  sessions:
    enabled: false            # 新建会话默认是否录制
    # dir: <data-root>/logs/sessions
    format: raw               # raw | text | jsonl
    timestamps: true
    rotation: { schedule: daily, max_size_mb: 50, max_files: 20, max_age_days: 30, compress: false }
  highlights: []              # 见 §6
```

terminal Profile 的 `runtime.logging` 可覆盖 `input/output/format/rotation`；继承/extends 规则同配置系统。`logging.sessions.enabled: true` 是新会话默认录制开关：新建会话自动打开日志并上报 `SessionInfo.recording: true`。实时开关（GUI 状态栏录制段、CLI `session logging --on/--off`、MCP `session_logging`）走 Core `session.logging` / 内置 logging 插件 `plugin.action`，只影响当前会话，不修改配置文件。热更新只影响后续日志/写入，不追溯已写内容。

## 5. 内置 logging 插件与架构落点

会话日志写盘已下沉到内置 Core 插件 **`com.dotterm.builtin.logging`**（`crates/builtin-plugins`，静态编译，默认启用）：

- **Core 保留**：配置解析（`global.logging` + `runtime.logging`）、输出采集/缓冲（Terminal Actor）、安全边界、生命周期与 `LogSink` 扩展点（`CoreExtensions::register_log_sink` / `SessionLogProvider` / `SessionLogTarget` trait）。
- **插件拥有**：会话日志写盘、格式化、轮转、保留；复用 `dotterm_logging::SessionLogSink` 实现，经 `SessionLogTarget` 注入 Actor。GUI 状态栏录制段由同一插件的 GUI target 贡献（`slot: right, order: 40, kind: toggle, toggle: recording`）驱动；不经外部进程/动态库。
- **禁用行为**：`global.yaml` 的 `plugins.entries."com.dotterm.builtin.logging".enabled: false`（或 CLI `plugin disable`）后，`session.logging` 与 logging 插件动作返回稳定错误码 `plugin_disabled`；已活跃 sink 热停用、`SessionInfo.recording=false`，新建会话正常但默认不录制；重新启用恢复可用（不自动恢复禁用前的旧录制）。CLI 本地只读命令 `dotterm logs` 在禁用时同样返回 `plugin_disabled`。
- **CLI `logs`**：只读列出会话日志文件元数据（文件名/大小/修改时间），支持 `--dir`/`--limit`，默认 `<data-root>/logs/sessions`；不读取 `global.logging.sessions.dir`、不读取也不输出日志内容。
- **高亮**：`crates/logging/src/highlights.rs` 定义规则模型/校验/编译与行匹配（`HighlightRuleSet`/`HighlightRuleCache`）；`crates/terminal-render/src/highlights.rs` 负责逻辑行到显示列 cell 的映射与样式叠加；GUI `TerminalElement` 仅对可见行应用，不修改终端模型或 IPC snapshot/delta。
- 外部插件若声明 `session.logging` 权限，需 Manifest 声明 + `global.yaml` 授权，操作审计 `source=plugin`；内置插件权限固定为 Manifest 声明，`secret`/keychain 类权限仍硬禁止。内置 GUI/CLI 插件的操作来源分别为 `gui`/`cli`，不因插件身份改变。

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
- `pattern` 使用 Rust `regex`（线性时间），≤512 字符，空/无效/超长在 `profile.validate` 产生 `profile.semantic.logging_highlight_*` 诊断并禁用该规则，不影响其它规则；零宽匹配渲染忽略。
- 匹配按渲染逻辑行（去尾部空白）；子串按显示列宽映射回 cell span，正确处理 CJK/emoji/组合字符。多规则按 `priority` 降序、同级配置顺序，先匹配优先，不重复叠加；未指定样式属性保留原 ANSI/主题样式；三态属性 `true` 强制开启、`false` 强制关闭、省略保留。
- `action` 仅 `highlight` 生效；`alert`/`badge` 产生 warning 并忽略；未知值为 error。规则数 >50 产生性能 warning。
- 扩展预留：告警/计数徽标、按 Profile/会话作用域覆盖；规则只影响显示，不支持执行脚本/外发内容。

## 7. 验收要点

1. 调试/会话日志时间戳与 `timezone` 正确；轮转（时间/大小）、保留清理与归档命名正确，不截断字符/行。
2. 慢磁盘不阻塞终端；日志/错误无秘密明文；会话日志默认关闭，录制开关状态在状态栏与 `SessionInfo.recording` 一致。
3. 禁用 logging 插件返回 `plugin_disabled`、活跃 sink 热停用且不崩溃；重新启用可用；CLI `logs` 只返回元数据。
4. 高亮：优先级/多规则/宽字符映射正确，无效正则在 `profile.validate` 报诊断，仅可见行处理无明显性能回退。
5. 配置热更新仅影响后续日志与显示；跨平台数据目录解析正确。
