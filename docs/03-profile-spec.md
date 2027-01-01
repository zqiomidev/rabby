---
id: 03-profile-spec
title: "Profile / 配置规范"
summary: "YAML 配置结构、全局/终端/主题/同步/插件字段、继承、秘密引用与校验"
type: spec
status: current
order: 3
updated: 2027-01-01
---

# Profile / 配置规范

## 1. 目标

Profile 仅支持 YAML 单格式（不支持 TOML，降低双格式维护成本）；§6.3（SSH）等连接字段均已支持。

Profile 是应用唯一配置入口。它描述五类内容：

1. **全局应用配置**：主题、语言、字体、快捷键、底部栏/默认终端与打开会话等 GUI 布局设置。

1. **终端模板**：连接、Shell、环境变量、终端行为。

1. **快速命令**：可参数化命令与发送策略。

1. **触发器**：终端输出自动响应的规则、预设与按终端 Profile 启用关系。

1. **MCP Server 配置**：对外 MCP Server 的传输、认证 Token 引用与工具权限策略。

Profile 不描述运行状态。运行状态属于 Session。

## 2. 文件组织

推荐目录（`<data-root>` 由共享的 `rabby-paths` 解析，见 [09-naming-and-packaging.md](09-naming-and-packaging.md) §4；Windows 默认用户数据目录 `%APPDATA%\rabby`，仅便携版（`.portable` 或 `RABBY_PORTABLE=1`）使用 `<安装根>/data`，可用 `RABBY_DATA_DIR` 覆盖）：

  ```text
  <data-root>/profiles/          # 用户 Profile 目录（GUI “打开 Profile 文件夹”打开这里）
    global.yaml
    quick-commands.yaml
    triggers.yaml
    themes/
      graphite-dark.yaml
      paper-light.yaml
    profiles/
      dev-server.yaml
      wsl-ubuntu.yaml
      serial-board.yaml
  ```

Profile 统一使用 YAML 单格式（不再支持 TOML，降低双格式维护成本）：

  ```text
  profiles/
    dev-server.yaml
    wsl-ubuntu.yaml
    serial-board.yaml
    global.yaml
  ```

规则：

- 一个文件一个 Profile。

- `kind` 决定默认解释方式。

- 文件名不必等于 `id`，但 `id` 必须唯一。

- 目录可递归发现，忽略 `.git`、隐藏临时文件。

- 同一 `id` 冲突时，项目级覆盖用户级，用户级覆盖内置级。

- 用户 Profile 默认目录为 `<data-root>/profiles`；项目级仍为 `.rabby/profiles`；`--profile-dir` 追加额外目录；不读取/不迁移旧版 `~/.config/rabby` 数据。

- **模板格式规范**：内置/生成的用户可见 Profile YAML（内置 Profile、GUI 新建连接/全局模板、示例插件与模板）为最小化纯 YAML、**不带注释**，只保留生效字段；字段 key 保持英文。新建模板必须通过 `rabby_profile::parse/validate_text` 校验。

- **注释保留**：保存/写回路径不得丢弃注释。`profile.save`（Core 原样原子写回）、GUI 布局/主题行级 patch、`profile import`（含 `--id` 重写）、`plugin enable/disable`（`plugins.entries` 行级 patch）与快速命令 YAML helper 均保留原有注释与格式；新增 key 插入在所属块内，不插进后续 section 的头部注释块中间。

## 3. 顶层结构

  ```yaml
  schema_version: 1
  id: dev-server
  kind: terminal
  name: 开发服务器
  description: SSH 到主要开发环境

  extends:
    - base-ssh

  tags:
    - work
    - linux

  favorite: true
  icon: server

  metadata:
    owner: infra
    environment: staging

  connection:
    type: ssh
    host: example.com
    port: 22
    username: deploy
    auth:
      method: password
      password_secret: secret://ssh/dev-server/password

  terminal:
    cwd: ~/projects/app
    env:
      EDITOR: nvim
    scrollback_lines: 10000
    encoding: utf-8

  appearance:
    theme: graphite-dark
    font_family: JetBrains Mono
    font_size: 14
    opacity: 1.0

  quick_commands:
    - id: logs
      name: 查看日志
      command: kubectl logs -f deployment/app
      shortcut: Ctrl+Alt+L
    - id: git-status
      name: Git 状态
      command: git status --short --branch

  runtime:
    restart_on_profile_change: prompt
    reconnect:
      enabled: true
      max_retries: 5
      initial_backoff_ms: 1000
      max_backoff_ms: 30000

  secrets:
    ssh_password: secret://ssh/dev-server/password
    github_token: secret://mcp/github/token
  ```

## 4. 通用字段

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `schema_version` | integer | 是 | 当前为 `1` |
| `id` | string | 是 | 稳定不可变 ID：1–128 位 ASCII 字母/数字/`-`/`_`，以字母或数字开头（不允许 `.`）；保存/创建时文档 `id` 必须与目标 Profile 一致（`profile.semantic.id_invalid`；Core store 拒绝改 id） |
| `kind` | enum | 是 | `global` / `terminal` / `theme` / `quick-commands` / `triggers` |
| `name` | string | 否 | 显示名称，默认使用 `id` |
| `description` | string | 否 | 说明 |
| `extends` | list | 否 | 按顺序继承，后者覆盖前者 |
| `tags` | list | 否 | 分组与搜索 |
| `favorite` | bool | 否 | 默认 false |
| `icon` | string | 否 | 语义图标名（见下表）或 `custom:<name>`；不使用 emoji |
| `icon_color` | string | 否 | 可选徽标颜色 `#RRGGBB` / `#RRGGBBAA`，覆盖主题 `icons` 调色板与内置默认色 |
| `color` | string | 否 | 可选 Profile/标签颜色 `#RRGGBB` / `#RRGGBBAA`（与 `icon_color` 独立） |
| `group` | string | 否 | 所属用户分组 id（对应 `global.yaml` 的 `profiles.groups.<id>`；仅 `kind: terminal` 生效，未分组可省略）；必须引用已定义的普通分组，不能为空/未知/虚拟组（`profile.semantic.group_unknown` / `group_virtual`） |
| `disable_dynamic_title` | bool | 否 | 默认 false；OSC 标题仅作 `terminal.titleChanged` 观察事件，不覆盖显示名（显示名始终按显式别名 > Profile 名称 > Profile id 解析） |
| `behavior_on_session_end` | enum | 否 | 会话结束行为：`auto`（默认）/ `keep` / `reconnect` / `close` |
| `clear_service_messages_on_connect` | bool | 否 | 对齐 Tabby 默认值：SSH 缺省 `true`，Serial/Telnet 缺省 `false`（Local/WSL 不适用，显式配置覆盖默认）。为 `true` 时连接成功且新会话打开后清空终端视口与滚动历史（首次连接及重连成功均生效，重连中旧输出/错误仍可见；session id、标签与会话日志录制保留） |
| `profiles` | map | 否 | 仅 `kind: global` 允许（见 §5）；其他 kind 出现时报 `profile.semantic.profiles_kind` |
| `metadata` | map | 否 | 用户自定义元数据，不参与执行 |

语义图标名（大小写不敏感，`_` 等价 `-`）：`git-bash`、`bash`、`cmd`、`powershell`、`pwsh`（PowerShell 7）、`wsl`、`ubuntu`、`debian`、`ssh`/`server`、`serial`/`uart`、`telnet`、`terminal`/`local`。显式 `icon` 覆盖 GUI 自动识别的 Shell/连接徽标；未知名称产生 warning 诊断（`profile.semantic.icon_unknown`）并回退自动识别。

自定义 SVG 图标：`icon: custom:<name>`，其中 `<name>` 仅允许 1–64 位 `[A-Za-z0-9_-]`。Core 只从**该 Profile 所在目录**的 `icons/<name>.svg` 读取（规范化路径必须仍位于 `icons/` 内、必须是普通文件、≤ 64 KiB、UTF-8，单一根 `<svg>`；禁止 `script`/`foreignObject`/`iframe`/`image`/`object`/`embed`/`style`、`href`/`xlink:`/`javascript:`/`data:`/`url(`、`<!DOCTYPE`/`<!ENTITY` 与 `on*=` 事件属性），校验通过后经 `ProfileDocument.icon_svg` 下发给 GUI；缺失或校验失败时不返回 SVG，GUI 回退默认 Shell 徽标。GUI 不直接读取任意文件。非法 `custom:` 名称报错 `profile.semantic.icon_custom_invalid`。

## 5. `kind: global`

全局 Profile 控制 GUI、应用默认值以及对外 MCP Server 的传输/认证/工具权限（`mcp_server` 段）；`workspace` 持久化底部命令栏、默认终端与打开会话等运行布局：

  ```yaml
  schema_version: 1
  id: global
  kind: global

  app:
    locale: zh-CN
    theme: graphite-dark
    theme_light: paper-light      # 亮色主题（app.theme_mode 为 light/auto 亮色外观时使用；默认 paper-light）
    theme_mode: auto              # auto（跟随系统）| dark | light；缺省按 auto 处理
    font:
      ui: Inter
      mono: JetBrains Mono
      cjk_fallback:
        - PingFang SC
        - Microsoft YaHei
        - Noto Sans CJK SC
      ui_size: 14                 # 界面字号（8–20，默认 14；仅缩放 UI 文字与行高，不影响控件/图标/间距）
      mono_size: 14               # 终端字号（默认 14）
      line_height: 1.25
      ligatures: true
      font_weight: 400            # 正常字体粗细（100–900，默认 400）
      font_weight_bold: 700       # 粗体字体粗细（100–900，默认 700）
    density: compact
    ui_scale: 1.0                 # 放大模式：1.0 | 1.1 | 1.15 | 1.25 | 1.5（默认 100%；整体缩放界面/控件/操作栏，不影响终端网格与字体）
    reduce_motion: false
    close_behavior: exit          # 关闭主窗口时：exit（默认，直接退出 GUI）| tray（隐藏到系统托盘并保持会话运行）
    exit_daemon_on_gui_close: true  # GUI 真正退出时先优雅关闭 Core daemon（默认 true）；false 仅退出 GUI
    auto_update: false            # 启动后延迟自动检查 GitHub Releases（默认 false；24 小时内最多一次，手动检查可绕过）
    show_fps: false               # 状态栏显示渲染帧率（FPS，默认 false；设置 → 外观 → 界面）
    show_traffic: false           # 状态栏显示上下行速率（默认 false；设置 → 外观 → 界面）

  # 全局终端默认（GUI 消费；terminal Profile 自身仍可覆写自己的 terminal 段）
  terminal:
    scrollback_lines: 10000      # 单个终端缓存行数（1000–100000；默认 10000；新会话生效；实际容量受单会话 12 MiB 字节预算封顶；Profile 显式 terminal.scrollback_lines 可覆盖）
    copy_on_select: false        # 选中文本后自动复制（设置 → 终端 / 剪贴板）
    right_click: menu            # off | menu（默认）| paste | clipboard（设置 → 终端 / 鼠标）
    paste_on_middle_click: false # 中间键粘贴
    warn_on_multiline_paste: true # 多行粘贴前弹出确认对话框（默认 true）
    trim_whitespace_on_paste: true # 粘贴时修剪首尾空白与单个尾部换行（默认 true）
    bracketed_paste: true        # 终端启用 DECSET 2004 时用括号粘贴包裹内容（默认 true）
    scroll_on_input: true        # 输入时滚动到底部
    scroll_on_output: true       # 有输出时滚动到底部（关闭后查看历史保持位置）
    cursor_shape: block          # block | beam | underline（设置 → 外观 / 字体）
    cursor_blink: true           # 光标闪烁（设置 → 外观 / 字体）

  workspace:
    restore_layout: true
    restore_sessions: true     # 启动时恢复上次打开的会话（默认 true；false 仅打开默认终端）
    sftp_sidebar_side: right   # SFTP 文件侧边栏停靠位置：left | right（默认 right；GUI 切换即时写回，重启保持）
    bottom_bar_height: 140     # 输入区全局默认高度（默认 140，范围 96–480；按 Profile 记忆见 quick-commands Profile ui.input_heights）
    bottom_bar_hidden: false
    bottom_bar_visible_sessions: [] # 保留字段（展开状态现按终端 Profile 记忆在 quick-commands Profile ui.expanded_profiles）
    default_profile: windows-pwsh         # 默认终端：启动时自动打开，顶部 + / Ctrl+Shift+T 使用
    open_profiles: [windows-pwsh]         # 当前打开的会话 Profile 列表（标签顺序），重启后重连恢复

  profiles:                   # 配置和连接：分组、默认值、选择器偏好（GUI 乐观写回，保留注释）
    show_recent: 3            # 选择器“最近”显示数量；0 禁用最近分组
    show_builtin: true        # 选择器是否显示内置/自动检测配置
    terminal_identification: wt   # wt（WT_SESSION=0）| cygwin（TERM=cygwin）；仅 Windows 本地会话
    default_quick_connect: ssh    # 快速连接默认类型：ssh | telnet | serial
    blacklist: [hidden-profile]   # 在选择器/最近中隐藏，但保留在配置列表
    groups:
      work:
        name: 工作
        parent: ~             # 可选父分组 id；禁止成环
        icon: server
        color: "#0275d8"
        defaults:             # 分组默认值（按连接类型），祖先 -> 子分组依次合并
          ssh:
            connection:
              username: deploy
    defaults:                 # 全局默认值（按连接类型），先于分组默认值合并
      ssh:
        connection:
          keepalive: { interval_seconds: 30, count: 3 }

  mcp_server:
    enabled: false              # MCP 服务功能总开关（默认 false，默认禁用；显式 true 才启用）
    transports:
      - stdio
      - streamable-http
    http:
      auto_start: false       # 默认 false；true 时 Core 进程内自动监听 Streamable HTTP
      bind: 127.0.0.1:8787
      allow_non_loopback: false
      auth:
        token_secret: secret://mcp/server/token
      access:                 # 默认仅 loopback 对端；deny 优先于 allow
        allow: []             # 空=默认 [127.0.0.1/32, ::1/128]；单 IP 或 CIDR（IPv4/IPv6）
        deny: []
        allowed_hosts: []     # 空=由 bind 推导（bind 主机 + loopback 时 localhost）
        allowed_origins: []   # 空=拒绝所有跨源 Origin；不启用 CORS
        trusted_proxies: []   # 空=不信任 X-Forwarded-For
      limits:
        max_body_bytes: 2097152         # 2 MiB；范围 1024–16777216
        max_concurrent_requests: 32     # 1–1024
        request_timeout_ms: 120000      # 1000–600000
        rate_limit_per_minute: 0        # 0=关闭；0–60000
    permissions:
      default: allow          # allow | deny；默认允许全部读写工具
      tools:
        allow: []             # 非空时仅允许列出的工具
        deny: []              # 永远拒绝，优先级高于 allow
    log_access:
      enabled: false          # 默认关闭；开启后才向 MCP 暴露 log_list/log_read/log_search

  sync:                       # 用户 Profile YAML 的文件夹 / WebDAV 双向同步（docs/14-config-sync.md）
    enabled: false            # 默认 false
    mode: folder              # folder（默认）| webdav
    auto_sync: true           # 默认 true；Profile 变更后由 Core 自动同步
    folder: D:/Sync/Rabby     # mode: folder 启用时必填；不得与用户 Profile 目录相同/嵌套/互为父子
    webdav:
      url: https://dav.example.com/rabby   # 仅 http/https；禁止内嵌用户名/密码、query、fragment
      username: alice         # 可选；非空时必须已保存 keychain 密码
      remote_path: devices/pc1  # 可选相对目录；禁止绝对路径、`.`、`..` 与反斜杠
      password_secret: secret://sync/webdav/password  # 可选；缺省使用该默认引用

  plugins:                    # 外部 / WASM 插件启用与显式授权（默认关闭/默认拒绝）
    wasm:                     # WASM 默认沙箱限制（可选；manifest 显式值优先）
      timeout_ms: 5000        # 单次调用超时 100–60000；默认 5000
      max_memory_bytes: 16777216  # 单插件内存上限 1–64 MiB；默认 16 MiB
      max_fuel: 500000000     # 单次调用 CPU 预算（fuel）1000–10000000000；默认 500000000
    entries:
      com.example.notifier:   # 外部进程插件
        enabled: true
        operations: [session.list, session.read, hooks.subscribe]
        events: [session.opened, session.state_changed]
      # com.example.wasm-hello:            # WASM 插件（Core 内嵌运行，无 UI 贡献）
      #   enabled: true
      # 原 com.rabby.builtin.logging / command-bar 已为 Core/GUI 原生功能；entries 中同名项不会匹配到插件

  keymap:
    preset: default
    bindings:
      - action: profile.open
        keys: Ctrl+Shift+P
      - action: session.new_local
        keys: Ctrl+Shift+T
      - action: terminal.copy
        keys: Alt+C
    disabled_bindings:
      - action: surface.switch_1
        keys: Alt+1

  logging:
    level: info
    terminal_input: false
    timezone: local
    app:
      enabled: true
      # dir: <data-root>/logs
      format: text              # text | jsonl（轮转固定 5 × 1 MiB，不提供 rotation；默认文件 logs/rabby.log）
    sessions:
      feature_enabled: false  # 会话日志功能总开关（默认 false，默认禁用）；false 时不自动录制且隐藏录制入口
      enabled: false          # 持久化“默认开启录制”标志：true 时新会话自动录制（状态栏可实时开关）
      format: text            # raw | text（默认）| jsonl（raw 忽略时间戳/空行跳过/ANSI 剥离）
      timestamps: true        # 仅 text/jsonl 生效
      timestamp_template: "{rfc3339}"   # 内容时间戳模板（docs/08 §2）
      filename_template: "{profile}-{session}"  # 文件名主干模板（docs/08 §2）
      scope: output           # output | input | both（记录范围）
      skip_empty_lines: false # text/jsonl 跳过空行
      strip_ansi: true        # text/jsonl 剥离 ANSI/控制序列（默认 true）；raw 忽略
      group_dirs: false       # 按 Profile 分组创建子目录（默认关闭）
      rotation:
        schedule: daily
        max_size_mb: 50
        max_files: 20
        max_age_days: 30
        compress: false
        max_duration_hours: 0  # 单文件最长时长（0=不限）
        max_lines: 0           # 单文件最大行数（0=不限）
    highlights_enabled: false  # 关键字高亮总开关（默认 false，默认禁用）
    highlights:
      - id: errors
        pattern: '(?i)\b(ERROR|FATAL|panic)\b'
        match_mode: regex       # regex（默认，u 语义）| literal
        case_sensitive: false   # 默认关闭（忽略大小写）
        whole_word: false       # 仅 literal 生效：\b...\b 边界
        scope: terminal_output
        style: { fg: "#FF6B6B", bold: true, underline: true }
        priority: 100
    highlight_groups: {}      # 命名高亮方案（name/enabled/rules 等，见 docs/08 §6）
    highlight_enabled_profiles: []  # 开启终端高亮的 profile id（默认全关；三层启用之一）
    highlight_bindings: {}         # profile id -> 方案 id（default 或缺省=全局默认方案）
    highlight_default_group: default   # 缺省/空/default=内置默认方案；命名方案 id=该方案作为默认方案（见 docs/08 §6）
    highlight_default_name: 常用规则   # 可选：内置默认方案显示名（空回退本地化「默认组」；≤64 字符/无控制字符，见 docs/08 §6）

详细字段/轮转/高亮规则见 [08-logging.md](08-logging.md)。
  ```

`app.locale`：GUI 界面语言（`zh-CN` / `en-US`，`zh`/`zh_CN` 等归一化；缺省时回退系统 locale，再回退 `zh-CN`）。保存或热更新 `global.yaml` 后立即切换，无需重启；详细规则、资源文件与错误码策略见 [11-i18n.md](11-i18n.md)。

`app.theme` / `app.theme_light` / `app.theme_mode`：配色方案。`theme` 为深色（或默认当前）主题 id，`theme_light` 为亮色主题 id（默认 `paper-light`）。`theme_mode` 取值 `auto`（跟随系统外观）、`dark`、`light`；缺省按 `auto` 处理。Profile 的 `appearance.theme` 覆盖仍优先于全局选择。

`app.density`：界面密度 `compact`（默认）| `cozy` | `comfortable`；影响设置页间距、导航项高度与终端默认内边距（`compact` 保持历史 12px 默认）。`app.reduce_motion`：减少动效偏好（设置页“开启动画效果”为其反向）。

`app.close_behavior`：主窗口关闭按钮行为，`exit`（默认）| `tray`。`tray` 在 Windows 上隐藏主窗口到原生系统托盘（任务栏图标隐藏、会话保持运行，可从托盘图标左键显示主窗口或右键菜单「显示主窗口」/「退出 Rabby」）；无托盘能力的平台或托盘初始化失败时回退为直接退出。`exit` 关闭窗口即退出 GUI 进程。托盘图标复用 `rabby-gui.exe` 资源 ID 1，不依赖外部图标文件。设置 → 常规 → 基础 →「关闭窗口时」提供共享下拉控件（仅 Windows 显示），即时写回 `global.yaml` 并热生效。

`app.exit_daemon_on_gui_close`（bool，默认 `true`）：GUI 进程**真正退出**时（`close_behavior: exit` 关闭窗口，或托盘菜单「退出 Rabby」）先通过 Core `system.shutdown` RPC 优雅关闭 Core daemon（停止内嵌 MCP HTTP、关闭会话并收尾日志/状态、持久化恢复快照、广播 `core.shutdown` 事件、释放 IPC socket 后进程退出），等待确认/事件带 2s 上限兜底，不阻塞 GUI 退出；Core 不可用或 RPC 失败时直接退出 GUI。`close_behavior: tray` 的隐藏到托盘不退出 GUI 也不退出 daemon；设为 `false` 时 GUI 退出仅结束自身，Core daemon 与会话继续运行（普通 IPC 断开永远不会触发 daemon 退出）。设置 → 常规 → 基础 →「退出程序时关闭后台服务」提供开关，即时写回 `global.yaml` 并热生效，默认模板包含该字段。

`app.auto_update`（默认 `false`）：为 `true` 时 GUI 启动后延迟 3 秒在后台检查 GitHub Releases（不阻塞 UI/终端），自动检查最多每 24 小时一次；检查时间、结果与 ETag 缓存在 `<data-root>/state/update-state.json`，设置 → 常规 → 关于与帮助的「检查更新」可手动立即检查并绕过本地节流。仅提供比当前版本更新的版本：SemVer 比较支持 `v` 前缀、数字字段与 `alpha`/`beta`/`rc` 预发布；稳定版只提示稳定发布，预发布版可升级到更新的预发布或正式版。开关即时写回 `global.yaml` 并热生效；下载、`SHA256SUMS.txt` 校验与优雅退出安装流程见 [09-naming-and-packaging.md](09-naming-and-packaging.md) §5.6。

`terminal`（`kind: global` 默认段）：GUI 消费的全局终端默认行为（`copy_on_select`、`right_click: off|menu|paste|clipboard`、`paste_on_middle_click`、`warn_on_multiline_paste`、`trim_whitespace_on_paste`、`bracketed_paste`、`scroll_on_input`、`scroll_on_output`），缺省值为 `right_click: menu`、`warn_on_multiline_paste: true`、`trim_whitespace_on_paste: true`、`bracketed_paste: true`、`scroll_on_input: true`、`scroll_on_output: true`。`warn_on_multiline_paste` 为 true 时，归一化后含换行的粘贴先弹出共享确认对话框（显示行数与截断预览，Enter 确认 / Esc 取消，确认前复查会话仍在线）；`trim_whitespace_on_paste` 按 Tabby 规则实现并修正其单尾换行判定：归一化后若仅有一个尾部换行先移除（不触发多行确认），否则在无需确认时去除尾部空白、单行文本同时去除首部空白（进入多行确认的内容保持不变）；`bracketed_paste` 仅在终端实际开启 DECSET 2004 括号粘贴模式时用 `ESC[200~`/`ESC[201~` 包裹，不支持的终端不注入转义序列。终端 Profile 自己的 `terminal` 段语义不变，不读取全局段之外的其他默认项。

`workspace` 字段说明：

- `restore_sessions`（默认 `true`）：GUI 启动时是否恢复 `open_profiles` 记录的会话。`true` 时按 `open_profiles` 重连（缺失时回退默认终端；Core 已有存活会话则直接附着不重复打开）；`false` 时忽略已保存的 `open_profiles`，Core 无存活会话时仅打开默认终端（Core 已存活会话仍附着）。关闭时仍记录当前打开会话，便于重新开启后立即生效。设置 → 常规 → 基础 →「启动与恢复」提供开关。

- `bottom_bar_height`（默认 140，范围 96–480）：底部命令栏一次性输入区的全局默认高度（终端 Profile 未在 quick-commands Profile `ui.input_heights` 中记录时使用）；双击分隔线可恢复默认尺寸。
- `bottom_bar_hidden`：默认 false；底栏显隐状态按终端 Profile 记忆在 quick-commands Profile `ui.expanded_profiles`，并在切换标签时按 Profile 恢复（`global.yaml` 该字段保留可写）。GUI 无侧栏；旧 `sidebar_width` / `sidebar_collapsed` 已从 `workspace` schema 移除，当前配置出现时按未知字段拒绝。
- `bottom_bar_visible_sessions`：底部命令栏显隐的会话 ID 列表（保留字段；当前 GUI 的展开状态以 quick-commands Profile `ui.expanded_profiles` 按终端 Profile 持久化，并在关闭会话后保留）。`restore_layout: false` 只重置几何尺寸，不清除该列表。
- `sftp_sidebar_side`：SFTP 文件侧边栏停靠位置 `left` | `right`（默认 `right`，缺省/非法值按 `right` 解析）。GUI 在侧边栏「…」菜单切换后经 Core `profile.save` 即时写回 `global.yaml`（保留注释），重启 GUI 后按该字段还原停靠位置；`restore_layout: false` 只重置底栏几何尺寸，不重置该停靠偏好。
- `default_profile`：默认终端 Profile ID；GUI 启动且没有可恢复会话时自动打开它，顶部栏 `+` 与 `Ctrl+Shift+T` 也新建它（未配置/Profile 不存在时回退到检测到的具体本地 Shell，Windows 优先 `auto-shell-powershell`/`auto-shell-cmd`，Unix 优先 `auto-shell-zsh`/`auto-shell-fish`/`local-bash`，再回退首个终端 Profile；不再有 `local-default` 兼容兜底或旧 `open_profiles`/`default_profile` 映射）。「设为默认终端」入口在设置 → 配置和连接页顶部「新标签页的默认配置」下拉中维护。
- `open_profiles`：当前打开的会话 Profile ID 列表（按标签顺序，可重复表示同一 Profile 的多个会话）。GUI 在打开/关闭/同步会话时更新该列表；重启 GUI 时若 Core 仍有这些会话则直接附着，不重复打开；若 Core 已重启（会话不存在）则按此列表重新 `session.open` 重连恢复。`restore_layout: false` 只重置底栏几何尺寸，不丢弃 `default_profile`/`open_profiles`。
- 配置选择器不提供打开配置文件夹入口（也不保留底部操作栏）；用户 Profile 目录入口在设置 → 常规 → 关于与帮助 Tab 与配置文件页的统一打开文件夹路径控件；不再提供选择器右键菜单或齿轮右键外部编辑入口。
- 顶部栏选择器分组与「配置和连接」页一致：`最近`（按 `show_recent`）、`收藏`（如有）、`未分组`、用户自定义分组（显示完整父子路径，如 `父 / 子`，按名称排序）、`从 ~/.ssh/config 导入`、`内置`（静态内置与其余自动检测项）；`~/.ssh/config` 自动 Profile 名称为 Host 别名，目标 `user@host:port` 作为次级描述显示，不重复。
- 打开配置（行内启动或顶部栏选择器）后立即新建会话标签并显示「正在连接 <名称>…」；同一 Profile 已有连接尝试时仅聚焦该标签，不会重复并发发起；成功后在该标签就地替换为真实会话，失败时错误原因、重试与「打开配置」直接显示在该标签内（不再仅依赖 toast）。

`profiles` 段（配置和连接，见 docs/12-ui-design.md）：

- `show_recent`（默认 3，0 禁用）、`show_builtin`（默认 true）、`default_quick_connect`（`ssh`/`telnet`/`serial`，默认 `ssh`）、`terminal_identification`（`wt`/`cygwin`）由顶部栏选择器与快速连接消费；设置页「高级设置」直接写回本段。
- `blacklist`：隐藏的 Profile id；列表页仍显示（眼睛图标切换）以便恢复，顶部栏选择器与最近分组过滤掉它们。
- `groups.<id>`：`name`（必填非空、≤128 字符且不含控制字符，否则 `profile.semantic.group_name_invalid`）、`parent`（可省略；非空时必须引用已存在的普通分组，否则 `profile.semantic.group_parent_unknown`）、`icon`、`color`、`defaults`（可选，按连接类型分桶）；分组 id 同样遵循 1–128 位 ASCII 字母/数字/`-`/`_` 且以字母或数字开头的规则（`profile.semantic.group_id_invalid`），禁止使用保留虚拟组 `__builtin__`/`__sshconfig__`（`profile.semantic.group_virtual`）；禁止父级成环（`profile.semantic.group_cycle` 由 Core 校验，GUI 下拉预过滤）。
- `defaults.<type>`：按 `connection.type`（`local` / `ssh` / `serial` / `telnet` / `wsl`）定义默认字段；Core 在 `resolve` 时按「全局默认值 -> 最外层祖先分组 -> ... -> 当前分组 -> Profile 具体字段」深度合并（map 递归合并，标量与列表由后者覆盖），仅用于 `kind: terminal`，且不会改变 Profile 文件中实际保存的内容。
- 配置文件中的 `group` 指向分组 id；删除分组时 GUI 可选择一并删除或把成员移入未分组，并从 `blacklist` 清理被删 Profile。

`sync` 段（仅 `kind: global` 有效，未发布前无旧字段兼容；同步语义、三方清单、冲突与安全规则见 [14-config-sync.md](14-config-sync.md)）：

- `enabled`（默认 `false`）：是否启用配置同步；启用后 `sync.status` / 自动同步生效，手动 `sync.run` 也要求启用。
- `mode`：`folder`（默认，本地同步文件夹）| `webdav`（WebDAV 服务器）。启用时对应模式的必填项缺失分别报 `profile.semantic.sync_folder_required` / `profile.semantic.sync_webdav_required`。
- `auto_sync`（默认 `true`）：用户 Profile 变更后是否由 Core 自动执行同步（约 300ms 防抖，结束后 1 秒冷却；手动同步不受影响）。
- `folder`：本地同步目录路径（支持 `~`）；空白/含 NUL 报 `profile.semantic.sync_folder_invalid`。同步时要求目录存在且不能与用户 Profile 目录相同、互为父子或嵌套（`sync_folder_invalid`）。
- `webdav.url`：`http://` 或 `https://` 根地址；必须含主机，禁止内嵌 `user:password@`、query、fragment、空白或控制字符（`profile.semantic.sync_webdav_url` / `sync_invalid_config`）。
- `webdav.username`（可选）：非空时 Core 从 keychain 读取密码，密码缺失报 `sync_password_missing`；为空时匿名访问。
- `webdav.remote_path`（可选）：相对子目录，禁止以 `/` 或 `\` 开头、反斜杠、控制字符及 `.`/`..` 段（`profile.semantic.sync_webdav_remote_path`）。
- `webdav.password_secret`（可选）：必须是合法 `secret://<namespace>/<id>/<field>` 引用；明文或非法引用报 `profile.semantic.sync_webdav_password_secret`，诊断不回显字段值。缺省使用 `secret://sync/webdav/password`。
- 非 `kind: global` 文档出现 `sync` 报 `profile.semantic.sync_kind`。
- 同步对象是用户 Profile 目录直属的 `*.yaml` / `*.yml` 文件；含非 `secret://` 明文秘密的 Profile 会阻止整次同步（`sync_plaintext_secret`），错误只含文件名与 YAML 指针，不含值。

`plugins` 段（Profile-first，仅 `kind: global` 有效；docs/10 §6）：

- `wasm`：WASM 插件默认沙箱资源限制（可选；GUI 设置 → 插件页的三个输入框对应此段）。`timeout_ms`（100–60000，默认 5000）、`max_memory_bytes`（1–64 MiB，默认 16 MiB）、`max_fuel`（1000–10000000000，默认 500000000）。插件 `plugin.yaml` 的 `runtime.*` 显式声明对应字段时优先于这里的默认值；未声明时回退到本段，再回退到内置默认。越界报 `profile.semantic.plugin_wasm_limit`。
- `entries.<plugin-id>`：`enabled`、`operations`（授权操作列表，默认空=拒绝）、`events`（授权事件列表，默认空=拒绝）。外部/WASM 插件默认禁用，有效权限 = Manifest 声明 ∩ 此处显式授权。`com.rabby.builtin.logging` / `com.rabby.builtin.command-bar` 等 ID 已不是插件：`entries` 中同名条目只是普通配置项，不匹配任何已发现插件（二者已是 Core/GUI 原生功能）。
- 外部插件允许 `session.list`、`session.snapshot`、`session.read`、`session.input`、`session.logging`、`hooks.subscribe` 操作与 `session.opened`、`session.closed`、`session.state_changed`、`session.reconnected`、`session.focus_changed`、`session.input`、`terminal.output`、`command.run`、`profile.saved`、`profile.changed`、`theme.updated`、`workspace.updated`、`hook.dropped` 事件；未知名称产生 `profile.semantic.plugin_unknown_permission` warning 并在运行期忽略。
- 任何包含 `secret`/`keychain`/`keyring`/`credential`/`password`/`passphrase`/`vault`/`token` 的权限产生 `profile.semantic.plugin_forbidden_permission` error（永远硬禁止，不可通过配置开启）；非法插件 id 产生 `profile.semantic.plugin_id_invalid`；非 global 文档出现 `plugins` 产生 `profile.semantic.plugins_kind`。
- 会话日志录制与底部命令栏是原生功能，不受 `plugins.entries` 控制：`session.logging` 按 `logging.sessions` 与安全规则直接工作（`logging.sessions.feature_enabled: false` 时整体关闭，见 docs/08 §4）；快捷命令由 `kind: quick-commands` Profile 承载（见 §5.1，内置 `id: quick-commands`，经 Core `profile.*` RPC 读写，功能总开关、默认组、多命令组、会话/分组绑定与休眠命令均在该 Profile 中）。
- 编辑方式：手工编辑或 `rabby plugin enable/disable`（本地修改用户 `global.yaml`，保留其他段）；Core 的 Profile watcher 检测到 `global` 变化后实时启停外部进程 / 加载卸载 WASM 模块并重新计算权限。
- 插件目录：`<data-root>/plugins`、安装目录 `<install-root>/plugins`、`--plugin-dir` 与 `RABBY_PLUGIN_DIRS`（详见 docs/09 §4、docs/10 §6.4.2）。每个插件目录含 `plugin.yaml`（`kind: external|wasm`）及对应可执行入口或 `plugin.wasm`。

`keymap` 规则：

- `preset` 目前仅支持 `default`（未知值报 `profile.semantic.keymap_unknown_preset`）。
- `bindings[].action` 必须是规范动作名：`profile.open`、`session.new_local`、`surface.close`、`surface.switch_1`…`surface.switch_9`、`search.focus`、`command.focus`、`command.send_all`、`view.toggle_fullscreen`（默认 `F11`：进入/退出 OS 全屏并隐藏顶部标签栏、状态栏与底部命令栏）、`view.toggle_focus_mode`、`terminal.search`、`terminal.copy`、`terminal.paste`、`terminal.ctrl_c`、`theme.toggle`、`session.retry`、`ui.cancel`、`picker.next`、`picker.previous`、`picker.confirm`、`command.history_prev`、`command.history_next`、`quick_command.save`（未知动作报 `profile.semantic.keymap_unknown_action`；已移除的编辑器/侧栏动作 `profile.new`、`profile.edit`、`profile.save`、`profile.save_connect`、`profile.validate`、`view.toggle_sidebar` 与 `editor.format` 同样按未知动作拒绝）。
- 终端剪贴板默认键位：`terminal.copy` 为 `Ctrl+Shift+C` / `Ctrl+Insert`（复制并清除选区），`terminal.paste` 为 `Ctrl+Shift+V` / `Shift+Insert`（统一走剪贴板粘贴处理与多行确认），`terminal.ctrl_c` 为 `Ctrl+C`（智能 Ctrl+C：终端聚焦且有选区时复制并清除选区，否则发送中断 `0x03`；文本输入框聚焦时不解析该默认动作）。
- `bindings[].keys` 形如 `Ctrl+Shift+P`、`Ctrl+Enter`、`F11`：修饰键接受 `Ctrl`/`Alt`/`Shift`/`Super` 及等价写法 `Control`/`Option`/`Opt`/`Cmd`/`Command`/`Meta`/`Win`/`Platform`（归一化为 ctrl/alt/shift/super），最后一段为非修饰键；重复/未知修饰键、空键或裸修饰键报 `profile.semantic.keymap_invalid_keys`，同一组合重复绑定报 `profile.semantic.keymap_duplicate_keys`。
- `disabled_bindings[]` 与 `bindings[]` 同结构（`action` + `keys`），用于禁用内置默认键位；`action`/`keys` 校验规则相同（未知动作报 `profile.semantic.keymap_unknown_action`，非法组合报 `profile.semantic.keymap_invalid_keys`，重复禁用的同一组合报 `profile.semantic.keymap_duplicate_keys`，指针为 `/keymap/disabled_bindings/<i>/...`）。
- GUI 读取 `global` Profile 的 `keymap.bindings` 覆盖内置默认键位（后出现的同组合绑定生效），`keymap.disabled_bindings` 抑制对应的内置默认 action+组合（只抑制该动作的该默认键，不影响其它默认键）。解析优先级：自定义 `keymap.bindings` > 启用的内置默认 > 被 `disabled_bindings` 禁用的默认不响应；Profile 选择器打开时方向键/Esc/Enter 仍由选择器优先处理。设置 → 快捷键页直接编辑两段（自定义 chip 删除写回 `keymap.bindings`；内置默认 chip 删除写入 `keymap.disabled_bindings` 并隐藏；添加…重新捕获被禁用的同一默认键时从 `disabled_bindings` 移除以恢复默认；写回保留注释）。

### 5.1 `kind: quick-commands`

底部快速命令/输入栏的快捷命令由 Core 管理的单例 `kind: quick-commands` Profile 承载（内置只读 `id: quick-commands`，`profiles/quick-commands.yaml` 可作为用户覆盖；GUI 仅经 Core `profile.read`/`profile.save`/`profile.create` 与 Profile 事件读写，不直接读写文件）。内置定义含默认组与 `clear`/`help` 两条默认命令：

  ```yaml
  schema_version: 1
  id: quick-commands
  kind: quick-commands
  name: 快速命令
  enabled: true
  newline: auto               # auto | cr | crlf | lf
  default_group: default
  ui:                         # 按终端 Profile 记忆的命令栏偏好
    expanded_profiles: []     # 命令栏展开的 Profile id
    input_heights: {}         # 每个 Profile 的输入区高度（96–480，默认 140）
  groups:
    - id: default
      name: 默认
      sessions: []      # 绑定的非内置会话 Profile id
      groups: []        # 绑定的 profiles.groups.<id> 分组
      commands:
        - id: clear
          name: 清屏
          command: clear
          enabled: true
          auto_newline: true  # 发送时自动追加结束符（默认 true）
        - id: help
          name: 帮助
          command: help
          enabled: true
          auto_newline: true
  ```

字段：`enabled`（功能总开关，默认 `false`，默认禁用；关闭后隐藏底部命令 dock、工具栏按钮与底部预留空间并保留配置）、`newline`（换行符模式：`auto`（默认）/`cr`/`crlf`/`lf`；自动检测规则：串口 → `\r`、本地 bash/zsh → `\n`、其他本地 shell → `\r\n`、SSH → `\n`、WSL 遵循其 shell、Telnet → `\r\n`）、`ui`（按终端 Profile 记忆的展开状态、一次性输入区状态与输入高度，高度限制 96–480）、`default_group`（必填，必须引用 `groups[].id`）、`groups[].id`/`name`/`sessions`/`groups`/`commands`、`commands[].id`/`name`/`command`/`description`/`enabled`（`false` 为休眠：保留配置与设置页可见、不出现在底部 chip）/`auto_newline`（发送时是否自动追加末尾换行，默认 `true`；关闭仅去掉自动追加的结束符，命令内部显式 `\r`/`\n` 仍生效）以及兼容 `QuickCommand` 结构的可选 `parameters`/`confirm`/`target`/`shortcut`（GUI 编辑仅修改名称、命令与自动换行，不覆盖其它字段）。限制：最多 64 个组、每组最多 100 条命令、组/命令 id 1–128 字符且各自唯一、命令文本非空且 ≤8192 字符、组名/命令名 ≤128 字符、说明 ≤512 字符。

发送解析：支持 `\r` 回车、`\n` 换行、`\t` Tab、`\xNN` 十六进制字节、`\sNNN` 延时毫秒与底层 `\cX` 控制键；多行命令逐行发送（不整段粘贴），`\r\n` 合并为一次写入；串口会话相邻行自动加 50ms 间隔（显式 `\sNNN` 覆盖该间隔），SSH/本地不加；一次性“发送命令”输入区复用同一解析与节奏。

校验：非 `kind: quick-commands` Profile 出现 `default_group`/`groups`/`newline`/`ui` 或非 `triggers` 出现 `enabled` 报 `profile.semantic.quick_commands_kind`（`enabled` 由 quick-commands 与 triggers 共用）；缺失 `groups` 报 `profile.semantic.quick_commands_groups_required`；非法/重复 id、空命令、超限、非法 `ui` 高度（`profile.semantic.quick_command_ui_profile` / `quick_command_ui_height`）与 `default_group` 不匹配分别报 `profile.semantic.quick_command_*` / `quick_command_ui_*` / `duplicate_quick_command*` / `quick_commands_*`。按会话 Profile id / 分组绑定，内置与 `~/.ssh/config` 导入分组以虚拟组 `__builtin__`/`__sshconfig__` 保留显示但默认不绑定；未命中回退默认组。不保留旧本地 JSON 数据文件读写路径、旧版 JSON v1/v2 兼容/迁移逻辑，也不读取旧数据。旧版挂在 `QuickCommand.triggers` 上的触发器字段与 GUI 触发编辑已按禁兼容总则删除。

### 5.2 `kind: triggers`

终端输出触发器由独立的 Core 管理单例 `kind: triggers` Profile 承载（内置只读 `id: triggers`，`profiles/triggers.yaml` 可作为用户覆盖；GUI 仅经 Core `profile.read`/`profile.save`/`profile.create` 与 Profile 事件读写，不直接读写文件），与快速命令模块完全分离。内置定义含两条默认禁用、可编辑的示例规则（`Password:` 与文件名发送 `cat`，不含真实密码）：

  ```yaml
  schema_version: 1
  id: triggers
  kind: triggers
  name: 触发器
  enabled: false
  sessions: []              # 启用触发器的终端 Profile id（默认全关）
  rules:
    - id: password-prompt
      name: Password 提示
      enabled: false
      match_type: text
      pattern: "Password:"
      match_start: line-start
      case_sensitive: false
      whole_line: false
      once_per_session: false
      delay_ms: 0
      send: "example-password\\r"
    - id: filename-cat
      name: 文件名发送 cat
      enabled: false
      match_type: regex
      pattern: "(?:文件名|filename)\\s*[:：]?\\s*(?P<file>\\S+)"
      match_start: line-start
      case_sensitive: false
      whole_line: false
      once_per_session: false
      delay_ms: 0
      send: "cat ${file}\\r"
  ```

字段：`enabled`（功能总开关，默认 `false`，默认禁用）、`sessions`（按终端 Profile id 单独开启的白名单，默认空=全部关闭）、`rules[]`（按列表顺序检查）：`id`（1–128 字符且唯一）、`name`（可选显示名，留空由 GUI 从匹配内容首行自动截取，≤128 字符）、`enabled`（单条规则开关，默认 `true`）、`match_type`（`text` 默认 / `regex`）、`pattern`（多行匹配内容，1–2000 字符）、`match_start`（`line-start` 默认，正则自动加 `^` / `anywhere`）、`case_sensitive`（默认 `false`）、`whole_line`（仅匹配完整行，默认 `false`）、`once_per_session`（每会话仅一次，默认 `false`）、`delay_ms`（发送前延时 0–60000 毫秒，默认 0）、`send`（发送模板，≤8192 字符，支持转义 `\r` `\n` `\t` `\xNN` `\sNNN` 延时毫秒 `\cX` 控制键与捕获变量 `${0}`/`${1}`/`${name}`；变量替换发生在转义解析之后，未知变量按空串处理）。限制：最多 128 条规则、最多 512 个会话绑定。

三层启用：总开关 `enabled`、`sessions` 中是否包含会话的终端 Profile id、规则 `enabled`；任一层关闭立即停止匹配并取消尚未发出的延时发送。运行时每个启用会话持有独立 `rabby-trigger` 扫描器，只观察原始输出、不修改输出，维护最近 8 KiB 滚动文本缓冲，剥离 ANSI/控制序列、归一 CR/CRLF 为换行、处理跨块 UTF-8 与跨块转义；正则按全局+多行编译，行首命中二次确认位置，每条规则每数据块最多触发一次并记录已消费偏移；进入备用屏幕（`?1049h`/`?1047h`/`?47h`）暂停匹配、清空缓冲并取消待发送，退出后恢复。发送按转义拆分为文本段/延时段并合并相邻文本一次写入；0 延时也经 Actor 异步调度避免重入；非法/空/超长/无效正则规则仅跳过该规则，扫描器异常自动重建。日志只记录规则名与截断后的命中文本，不记录发送内容。

校验：非 `kind: triggers` Profile 出现 `sessions`/`rules` 报 `profile.semantic.triggers_kind`；规则数/会话数超限、非法/重复 id、名称超长、空/超长 pattern、无效正则、延时超限、发送内容超长分别报 `profile.semantic.triggers_too_many_*` / `trigger_*` / `duplicate_trigger*`。`profiles/triggers.yaml` 作为用户覆盖，不保留旧版 `QuickCommand.triggers`/`raw` 或本地 JSON 兼容路径。

## 6. `kind: terminal`

### 6.1 本地 Shell

PowerShell、pwsh、Git Bash 是 Shell 模板，不是独立连接类型：

  ```yaml
  schema_version: 1
  id: windows-pwsh
  kind: terminal
  name: PowerShell 7

  connection:
    type: local
    shell:
      preset: pwsh
      args: ["-NoLogo"]
    cwd: C:\Work
    env:
      POWERSHELL_TELEMETRY_OPTOUT: "1"
  ```

可用 `preset`：

| preset | 行为 |
| --- | --- |
| `auto` | 使用系统默认 Shell |
| `powershell` | Windows PowerShell |
| `pwsh` | PowerShell 7 |
| `git-bash` | Git Bash |
| `bash` | Bash |
| `zsh` | Zsh |
| `fish` | Fish |
| `cmd` | CMD |

也可直接指定：

  ```yaml
  connection:
    type: local
    shell:
      program: /usr/bin/fish
      args: ["--interactive"]
  ```

未配置 `connection.cwd` / `terminal.cwd` 时，本地 PTY 默认使用用户主目录（`HOME` 优先、`USERPROFILE` 回退），不继承 Core/GUI 进程启动目录；Shell 集成目录启动覆盖（`--open-dir`）优先于显式 `cwd`，`~` / `~/...` 语义保持不变，目录不存在时报错。

### 6.2 WSL

  ```yaml
  schema_version: 1
  id: wsl-ubuntu
  kind: terminal
  name: Ubuntu WSL

  connection:
    type: wsl
    distro: Ubuntu-24.04
    username: dev
    shell:
      preset: zsh
    cwd: ~/projects/app
    env:
      EDITOR: nvim
  ```

WSL 仅 Windows 可用。Core 通过 `wsl.exe` 启动 PTY，并解析发行版与用户。

### 6.3 SSH

SSH 会话的 SFTP 文件侧边栏（docs/15）完全复用本节的连接参数与秘密引用（含 `auth`、`known_hosts`、代理、跳板），**不新增任何 Profile 字段**；Core 用同一 `SshSpawnSpec` 建立独立 SFTP 连接，GUI 侧栏宽度等非持久化状态仅存内存。

  ```yaml
  schema_version: 1
  id: dev-server
  kind: terminal
  name: 开发服务器

  connection:
    type: ssh
    host: example.com
    port: 22
    username: deploy
    auth:
      method: auto            # auto: 依次优先 private_keys、password_secret，否则 agent
      private_keys:           # Tabby 风格有序私钥列表，依次尝试
        - ~/.ssh/id_ed25519
        - ~/.ssh/id_ed25519_work
      password_secret: secret://ssh/dev-server/password
      passphrase_secret: secret://ssh/dev-server/passphrase
    known_hosts:
      policy: accept-new
      path: ~/.ssh/known_hosts
    jump_hosts:
      - id: bastion
    keepalive:
      interval_seconds: 30
      count: 3
    forwards:
      local:
        - bind: 127.0.0.1:8080
          destination: 127.0.0.1:3000
          description: web
      remote: []
    term: xterm-256color    # 请求的终端类型；省略使用默认终端
    connect_timeout_seconds: 15
    # 可选高级连接能力（Tabby 对应字段；缺省保持原行为）
    proxy_command: ssh -W %h:%p bastion   # 设置后 host 可为空
    socks_proxy_host: 127.0.0.1           # 与 socks_proxy_port 成对
    socks_proxy_port: 1080
    http_proxy_host: 127.0.0.1            # 与 http_proxy_port 成对
    http_proxy_port: 8080
    x11: false
    agent_forward: false
    skip_banner: false
    reuse_session: true
    remember_cwd: false
    scripts:
      - expect: "login:"
        send: "deploy\n"                  # 发送时做 Tabby 转义展开
        is_regex: false
        optional: false
    input:
      backspace: backspace                # backspace / ctrl-h / ctrl-? / delete
    algorithms:                           # 省略或空列表使用适配器默认顺序
      ciphers: [chacha20-poly1305@openssh.com, aes256-ctr]
      kex: [curve25519-sha256]
      hmac: [hmac-sha2-256-etm@openssh.com]
      host_keys: [ssh-ed25519]
      compression: [none]
  ```

`auth.method`：`auto`（默认自动选择：已配置私钥优先，其次密码引用，否则 agent）/ `agent` / `private_key` / `password` / `keyboard-interactive`。私钥仅通过 `private_keys` 列表配置并依次尝试（单值 `private_key` 字段已移除，出现时按未知字段拒绝）；加密私钥口令只通过 `passphrase_secret` 引用（`password_secret` 仅用于 `password`/`keyboard-interactive` 认证，不作为私钥口令回退），绝不写明文。`forwards.local/remote/dynamic` 支持可选 `description`，IPv6 绑定/目标使用 `[addr]:port` 形式。

`proxy_command`（子进程 stdin/stdout 传输，设置后允许 `host` 为空）、`socks_proxy_host/port`（SOCKS5 无认证 CONNECT）与 `http_proxy_host/port`（HTTP CONNECT）互斥生效，优先按配置选择传输；代理主机需与端口成对且端口 1–65535。`scripts`/`input` 由 Core 会话中间件在会话启动/输出/输入路径执行（见 §6.8 与 docs/05）；`x11`/`agent_forward` 通过请求 X11/Agent 通道并转发到本机实现；`ciphers/kex/hmac/host_keys/compression` 映射为 SSH 客户端算法偏好顺序。

安全要求：

- 密码只通过 `secret://` 引用。

- 私钥 passphrase 不落 Profile。

- `known_hosts.policy` 不允许 `insecure`。

- 主机密钥变更必须明确确认，不能自动接受。

### 6.4 Serial

  ```yaml
  schema_version: 1
  id: serial-board
  kind: terminal
  name: STM32 开发板

  connection:
    type: serial
    device: /dev/ttyUSB0
    baud_rate: 115200
    data_bits: 8
    parity: none
    stop_bits: one
    flow_control: none
    encoding: utf-8
    slow_send: false        # 慢速逐字节发送（部分设备需要）
    # 流处理与高级选项（Tabby 对应字段；缺省不改变字节流）
    input_mode: normal      # normal / local-echo / readline / readline-hex
    input_newlines: keep    # keep / strip / cr / lf / crlf / implicit_cr / implicit_lf（终端→设备，流处理中间件执行一次）
    output_mode: normal     # normal / hex
    output_newlines: keep   # 同上（设备→显示，流处理中间件执行一次）
    xoff: false             # XOFF 软件流控（Windows 通过 DCB fInX 生效）
    xany: false             # Xany（DCB fTXContinueOnXoff）
    scripts: []             # 登录脚本（同 SSH）
    input:
      backspace: backspace

  terminal:
    scrollback_lines: 20000
  ```

Windows 示例设备：`COM3`。校验位支持 `none/even/odd/mark/space`（Mark/Space 仅 Windows，经 DCB 设置；其他平台报 `serial_config_error`）；流控 `flow_control` 为 `none/hardware/software`，GUI 的 XON 开关映射到 `software`，XOFF/Xany 独立保存并通过 Windows DCB 应用。串口发送/接收均字节透明（不做 UTF-8 lossy 转换、不做 adapter 级换行改写，`0xFF` 等二进制字节原样保留）；换行统一只由流处理中间件的 `input_newlines` / `output_newlines` 转换一次（默认 `keep`）。`connection.line_ending` 与 `terminal.line_ending` / `terminal.local_echo` 已删除（旧字段不再兼容）；本地回显统一通过 `connection.input_mode: local-echo` 配置。

### 6.5 Telnet

  ```yaml
  schema_version: 1
  id: core-switch
  kind: terminal
  name: 交换机

  connection:
    type: telnet
    host: 10.0.0.2
    port: 23
    connect_timeout_seconds: 10
    encoding: utf-8
    input_mode: readline       # normal / local-echo / readline / readline-hex（省略默认 local-echo）
    input_newlines: null
    output_mode: normal        # normal / hex
    output_newlines: crlf      # 省略默认 crlf
    scripts: []
    input:
      backspace: backspace
  ```

Telnet 适配器自动执行受控协议子集（IAC/WILL/WONT/DO/DONT、NAWS 窗口尺寸、TTYPE、BINARY、NVT 行结束），Profile 不提供 `negotiation` 字段（`binary`/`terminal_type`/`naws` 由适配器默认启用或按服务端协商）。NVT 出站严格转换裸 `CR`/裸 `LF` 为 `CRLF`、已有 `CRLF` 不重复，入站 `CR NUL` 为字面 `CR`、`CR LF` 保留；非二进制模式下 `0xFF` 转义为 `IAC IAC`，其余字节原样保留。`encoding` 仅校验 `utf-8`。

### 6.6 内置连接模板（GUI 连接选择器）

顶部栏连接选择器提供“新建连接”内置模板，选中后生成可编辑的用户 Profile 草稿（保存后写入 `<data-root>/profiles/<id>.yaml`；模板为无注释最小 YAML，仅保留生效字段，字段 key 保持英文）：

| 模板 | `connection.type` | 初始字段 |
| --- | --- | --- |
| 本地终端 | `local` | `shell.preset: auto` |
| SSH | `ssh` | `host`、`port: 22`、`auth.method: agent`、`known_hosts.policy: accept-new` |
| WSL | `wsl` | `distro`、`shell.preset: auto`（Windows） |
| Telnet | `telnet` | `host`、`port: 23`、`input_mode: readline`、`output_newlines: crlf` |
| 原始套接字 | `telnet` | `host`、`port: 1234`、`input_mode: local-echo`、`output_newlines: crlf` |
| 串口 | `serial` | `device`（如 `COM3`）、`baud_rate: 115200`、8N1、无流控、`encoding: utf-8`；流处理默认 `input_mode: normal` / `input_newlines: keep` / `output_mode: normal` / `output_newlines: keep` |

内置连接类型仅作为可复制骨架；具体取值由用户编辑（密钥仍通过 `secret://` 引用）。

### 6.7 自动检测的内置 Profile（只读）

Core 在 Profile Registry 中动态检测本机可直接连接的目标，与静态内置（`windows-pwsh`、`git-bash`、`local-bash`、`global`、主题）并存；`local-default` 已删除，不再是内置 Profile 或默认终端 ID。`git-bash` 与 `local-bash` 在 Windows 解析到同一 Git Bash、在 Unix 解析到同一 `bash`，GUI 按平台只展示对应的一项（Windows 展示 `git-bash`、非 Windows 展示 `local-bash`），二者作为当前平台 Shell 检测项保留。Windows 上 PowerShell 7 由自动检测 `auto-shell-pwsh`（仅 `pwsh.exe` 实际存在时出现）展示，静态内置 `windows-pwsh` 仍可按 id 解析（默认值/既有配置）但不在 GUI 列表显示，避免与自动检测项重复；启动命令各自独立：`auto-shell-powershell` → `powershell.exe -NoLogo`（Windows PowerShell）、`auto-shell-pwsh` → `pwsh.exe -NoLogo`（PowerShell 7）、`auto-shell-cmd` → `cmd.exe`。

GUI 配置和连接页「内置」分组与顶部配置选择器都固定提供四个合成的只读模板入口（SSH 连接 / Telnet 会话 / 串口连接 / 原始套接字连接；均不是 Core Profile、不写盘、不参与 host 校验）：点击打开「新建配置」弹窗并预选对应模板（Host/设备为空，SSH Port 默认 22、用户名 root，Telnet Port 默认 23、input_mode readline，原始套接字 Port 默认 1234、input_mode local-echo，Telnet 默认 output_newlines crlf），保存/连接由用户补全端点后执行；`+ 新建` 中的模板列表与 `ssh`/`telnet host[:port]` 快速连接保持可用。

- **只读、不写盘**：检测结果只存在于 Core 内存中，不写入用户 Profile 目录，也不触发 `profile.changed`。`profile.list` 统一返回它们（`ProfileSummary.auto: true`）；`profile.read` 返回合成 YAML（`path: auto://<id>`、`format: yaml`、`revision: 1`、`icon_svg` 省略）；`profile.validate` 无诊断；`session.open` 可直接打开（与普通 Profile 相同的解析/校验/会话流程）。
- **编辑语义**：对 `auto-*` id 调用 `profile.save`（以及依赖保存的编辑操作）返回 `builtin_read_only` 错误。GUI 对只读串口自动检测 Profile 执行「修改波特率」时不直接保存，而是将其物化为可写 `serial-<port>` 用户 Profile（已有同设备同波特率用户 Profile 时直接复用），再在原标签重开会话。用户在用户/项目/额外目录中显式定义同 id 的 Profile（或通过 `profile import --id` 写入）后，磁盘 Profile 优先，同 id 的自动检测项自动隐藏，不产生冲突；`builtin_profile_ids()`（import 冲突保护）不包含自动检测 id。
- **刷新与性能**：快速检测（本机 Shell / `~/.ssh/config` / 串口）在启动时同步生成初始快照；`profile.list`/`profile.read`/`resolve` 等访问采用**陈旧值先返回 + 后台刷新**（短 TTL 默认 5 秒），检测器运行时不持缓存锁、不阻塞调用方。**WSL 检测独立延后到后台**：启动与 Profile 查询从不等待 `wsl.exe`（WSL 子进程每个命令仍有 2.5 秒超时；失败/超时/无权限/无工具/解析错误静默降级）；WSL Profile 在后台探测完成后才合并进列表，慢/挂起 WSL 不会延迟 Core 启动或 `profile.list`。启动恢复（`runtime.restore`）跳过 WSL 会话，需用户手动重连。检测日志只记录数量/类型等安全摘要，不打印配置内容或设备数据。

检测来源与生成规则：

| 来源 | Profile id | 名称 / 关键字段 | 说明 |
| --- | --- | --- | --- |
| 本机 Shell | `auto-shell-powershell`、`auto-shell-pwsh`、`auto-shell-cmd`（Windows）；`auto-shell-zsh`、`auto-shell-fish`（Unix） | `Windows PowerShell` / `PowerShell 7` / `Command Prompt` / `Zsh` / `Fish`；`connection.type: local` + 对应 `shell.preset`（`powershell`/`pwsh`/`cmd`/`zsh`/`fish`） | 仅当对应可执行文件存在时生成（`pwsh.exe` 检查 Program Files\PowerShell\7 与 PATH）；不重复生成 Bash（静态内置 `local-bash`/`git-bash` 已覆盖，GUI 按平台只显示其一）；Windows 静态内置 `windows-pwsh` 不在列表显示（由 `auto-shell-pwsh` 代表）；各 Shell 可执行文件/参数/标题/Profile id 均唯一 |
| `~/.ssh/config` | `auto-ssh-<slug>`（按别名小写 slug；冲突追加 `-2`…） | 名称固定取 Host 别名（目标 `user@host:port` 由 GUI 作为次级描述显示，不重复）；`connection.type: ssh`、`host`、`port`（仅显式指定时）、`username`、`auth`、`known_hosts.policy: accept-new`、可选 `jump_hosts` | 仅可连接的 `Host` 别名；见下方规则 |
| WSL | `auto-wsl-<slug>` | `WSL · <distro>`；`connection.type: wsl`、`distro`、`shell.preset: auto` | 仅 Windows；通过 `wsl.exe --list --quiet` 枚举，UTF-16LE 正确解码，空结果回退 `--list --verbose`；过滤 `docker-desktop*` 后端辅助发行版与提示/非法行 |
| 串口 | `auto-serial-<slug>` | 友好名（如 `USB-SERIAL CH340 (COM3)`）或设备名；`connection.type: serial`、`device`、`baud_rate: 115200`、8N1、`flow_control: none`、`encoding: utf-8` | Windows 枚举 `COM*`（`HKLM\HARDWARE\DEVICEMAP\SERIALCOMM` + SetupAPI `Ports` 友好名）；Linux 仅 `/dev/ttyUSB*`、`/dev/ttyACM*`（不列 `/dev/ttyS*`）；macOS `/dev/cu.*`；忽略不可读/异常设备 |

`~/.ssh/config` 解析细节（Windows 使用 `%USERPROFILE%\.ssh\config`，Unix 使用 `$HOME/.ssh/config`）：

- 支持 `Host`（一行多个别名，每个别名生成一个 Profile）、`HostName`、`User`、`Port`、`IdentityFile`（可多次出现）、`ProxyJump`；关键字大小写不敏感，支持 `Key value` / `Key=value`、单/双引号、行首与空白后的 `#` 注释，未知/畸形行忽略。
- 含 `*`、`?`、`!`、`[`、`]` 的通配 `Host` 不会生成 Profile；匹配别名的通配块（如 `Host *`）作为未显式指定字段的回退默认值（优先级：具体 Host 块 > 匹配的通配块 > 全局段）；`Match` 条件块忽略到下一个 `Host`。
- `IdentityFile` 只做路径存在性检查（`metadata`，**绝不打开/读取私钥内容或 passphrase**）：首个存在的文件生成 `auth.method: private_key` 与 `private_keys: [<解析后的本地绝对路径>]`（`~`/`%d` 展开为本地主目录）；否则回退 `auth.method: agent`。`known_hosts.policy` 固定 `accept-new`。
- `ProxyJump`：按逗号拆分的目标若（去除 `user@` / `:port` 后）匹配配置中另一个可连接别名，则映射为该自动 Profile 的 `jump_hosts: [{id: auto-ssh-<slug>}]`；自引用/环会被丢弃，无法映射的目标忽略。schema 仅支持 Profile id 引用，因此不会为未声明的堡垒机动态合成 Profile。
- `Include`（可选）：支持递归包含，相对路径按 `~/.ssh` 解析，文件名末尾支持简单 `*`/`?` 通配；深度上限 8、最多 64 个文件、忽略循环包含与不可读/超大（>512 KiB）文件。`Include` 位于 `Host` 块内时延续当前块上下文。
- 文件不存在或无具体 `Host` 时无结果；解析过程不输出配置内容。

环境覆盖（测试/定制）：`RABBY_SSH_CONFIG` 指定 ssh config 路径；`RABBY_AUTO_DETECT=0|false|off` 关闭全部自动检测；`RABBY_WSL_LIST_VERBOSE=1` 跳过 `--list --quiet` 仅走 verbose 回退。

### 6.8 GUI「配置和连接」编辑范围

设置 → 配置和连接（Tabby 风格列表/弹窗）真实读写 Core 与 `global.yaml`，覆盖 Tabby 对应字段并逐控件接入真实行为：

- 通用：名称、分组、图标、颜色、禁止动态标题、会话结束行为、连接后清空终端；分组弹窗（名称/父分组/图标/颜色/分组默认值）；新建模板选择器与内置模板行（SSH/Telnet/串口/原始套接字；原始套接字复用 Telnet 配置类型）；复制已有配置、隐藏/显示（黑名单）、删除、设为默认新标签页配置；列表筛选。弹窗与浮层遮罩使用 GPUI `occlude()` 阻断点击穿透，点击主页面控件不会穿透激活。
- SSH：`通用`（连接模式直连/代理命令/跳板机/SOCKS 代理/HTTP 代理及条件字段、主机/端口、用户名、认证方式 Auto/密码/私钥/Agent/keyboard-interactive、系统钥匙串密码设置/忘记与 `secret://` 引用、私钥路径列表）、`端口`（local/remote/dynamic 转发与描述）、`高级设置`（X11 转发、Agent 转发、跳过 MoTD/Banner、复用会话、记住当前目录、终端类型、保活间隔/次数、准备超时）、`加密方法`（Ciphers/KEX/HMAC/Host key/Compression 多选）、`色彩`（配色方案下拉 → `appearance.theme`，终端按配置渲染主题）、`登录脚本`（Expect/Send 列表、Exact/Regex/Optional 菜单、新建项/删除）、`输入`（退格键模式 pass-through/ctrl-h/ctrl-?/DELETE CSI 3~）。
- 串口：`通用`（设备、波特率、流处理输入模式/输入换行符/输出模式/输出换行符）、`高级设置`（数据位、停止位 one/two、校验 none/even/odd/Mark/Space（Windows）、RTS/CTS、XON、XOFF、Xany、慢速发送）、`色彩`、`登录脚本`、`输入`。状态栏「修改波特率」保存后原位重开串口会话；通过配置编辑器修改串口参数后点击状态栏「重新连接」时，GUI 先刷新 Profile 并比较串口传输参数：有变化则关闭旧会话并在同标签重开，未变化则原地重连并保留终端历史（`clear_service_messages_on_connect` 显式设为 `true` 时在重连成功后清空视口与滚动历史；串口默认 `false` 保留旧输出）。
- Telnet：`通用`（主机、端口、流处理输入模式/输入换行符/输出模式/输出换行符，默认 local-echo + crlf）、`登录脚本`、`输入`。
- 本地终端：`通用`（命令行/argv 切换、以管理员身份运行（持久化）、工作目录+系统文件夹选择器、环境变量列表）、`色彩`；WSL：`通用`（发行版、用户名、Shell 预设/程序/参数、工作目录、环境变量）、`色彩`。
- 流处理中间件与登录脚本由 Core 会话层执行：输入退格映射、local-echo/readline/readline-hex（hex token 解码）、输出 hexdump、CR/LF/CRLF/Strip/Implicit 换行转换、按序登录脚本（Expect/Send 转义、Exact/Regex、Optional、空 Expect 启动发送）。换行转换只在中间件执行一次（Serial 默认 `keep`，Telnet 省略时默认 `input_mode: local-echo` + `output_newlines: crlf`）；适配器不做重复换行或 UTF-8 lossy 转换。SSH 代理命令/SOCKS5/HTTP CONNECT、X11/Agent 转发与算法偏好由 `rabby-adapter-ssh` 执行。
- 仍保留的限制：停止位 1.5 不暴露（底层 `serialport` 仅支持 1/2）；多跳板机在 GUI 仅编辑首个 `jump_hosts` 项；私钥 passphrase 界面暂未单独暴露（`passphrase_secret` 字段可经 YAML 维护）；`reuse_session`/`remember_cwd`/`skip_banner` 当前仅持久化（SSH 会话复用/远端 cwd 上报/横幅过滤尚待配套 Shell 集成）；本地「以管理员身份运行」当前仅持久化（Windows ConPTY 提权辅助进程未实现）；SOCKS5 仅无认证；X11 依赖本机 `DISPLAY`/`XAUTHORITY`。

## 7. `terminal` 公共配置
| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `cwd` | 用户主目录 | 初始工作目录 |
| `env` | `{}` | 显式环境变量 |
| `scrollback_lines` | 10000 | 滚动历史行数（1000–100000，缺省继承全局 `terminal.scrollback_lines`；Profile 显式覆盖优先于全局；Core 终端模型与 GUI 本地滚动缓冲各自按单会话 12 MiB 内存/估算字节预算封顶（`MAX_SCROLLBACK_BYTES` / `TerminalGrid::MAX_HISTORY_BYTES`，超限先淘汰最旧行），行数上限同时生效；修改后对新打开会话生效，已打开会话保持原容量） |
| `encoding` | utf-8 | 显示编码（串口/Telnet 仅校验 `utf-8`，传输字节保持透明） |
| `cursor_shape` | block | block（方块）/ beam（竖线）/ underline（下划线）；`kind: global` 的 `terminal` 段作为全局默认由 GUI 消费，Profile 自身段仍可覆写 |
| `cursor_blink` | true | 光标闪烁；`kind: global` 的 `terminal` 段作为全局默认由 GUI 消费，Profile 自身段仍可覆写 |
| `bracketed_paste` | true | 括号粘贴：仅当终端实际开启 DECSET 2004 时用 `ESC[200~`/`ESC[201~` 包裹粘贴文本；不支持的终端不注入转义序列（`kind: global` 段由 GUI 消费） |
| `warn_on_multiline_paste` | true | 多行粘贴前确认（归一化后含换行时弹共享确认对话框，显示行数与截断预览；`kind: global` 段由 GUI 消费） |
| `trim_whitespace_on_paste` | true | 粘贴时修剪空白（无确认时移除首尾空白与单个尾部换行；`kind: global` 段由 GUI 消费） |
| `mouse_reporting` | auto | auto / always / never |
| `bell` | visual | visual / audible / none |
| `copy_on_select` | false | 选择即复制（`kind: global` 的 `terminal` 段由 GUI 消费） |
| `right_click` | menu | 终端右键行为：`off` / `menu` / `paste` / `clipboard`（无选区粘贴，否则复制）；`kind: global` 段由 GUI 消费 |
| `paste_on_middle_click` | false | 中间键点击粘贴；`kind: global` 段由 GUI 消费 |
| `scroll_on_input` | true | 用户输入时自动滚动到底部；`kind: global` 段由 GUI 消费 |
| `scroll_on_output` | true | 有新输出时自动滚动到底部；关闭后在查看历史日志时保持当前位置（`kind: global` 段由 GUI 消费） |

控制面快捷键/剪贴板说明：GUI 所有剪贴板粘贴入口（快捷键、右键模式、中键、右键菜单、GPUI 原生 `EntityInputHandler::paste`）统一归一化换行为 `CR`（Windows `CRLF → CR`，所有平台 `LF → CR`，保留裸 `CR`），IME 与底部快速命令栏不走剪贴板确认逻辑；`Ctrl+C` 智能复制/中断、`Ctrl+Insert` 复制、`Shift+Insert` 粘贴均为可配置快捷键动作。

## 8. `appearance`

Profile 可以覆盖全局外观：

  ```yaml
  appearance:
    theme: graphite-dark
    font_family: JetBrains Mono
    font_size: 14
    line_height: 1.2
    opacity: 1.0
    padding: 12
  ```

规则：

- `theme` 引用一个 `kind: theme` Profile。

- 未指定字段继承全局 Profile。

- 不透明度必须 0.5–1.0（`profile.semantic.opacity_range`），避免不可读；GUI 将其应用于终端背景表面（文字、选区、光标保持不透明），值低于 1.0 时终端背景与窗口底色叠加，不改变实际终端文本颜色。

- `padding` 为终端内边距逻辑像素，范围 0–64（`profile.semantic.padding_range`），默认 12；GUI 将其应用于终端内容区并按可用尺寸重新计算行列（`session.resize`）。

- 未指定字段继承全局 Profile；主题的图标颜色由主题 `icons` 调色板控制（docs/07 §2.6）。

- 字体回退由主题/全局字体配置提供。

## 9. `quick_commands`

  ```yaml
  quick_commands:
    - id: deploy
      name: 部署服务
      command: |
        make build &&
        ./deploy.sh ${environment}
      parameters:
        - name: environment
          description: 目标环境
          required: true
          choices: [staging, production]
      confirm: true
      target: active
  ```

字段：

| 字段 | 说明 |
| --- | --- |
| `id` | 稳定 ID |
| `name` | 显示名称 |
| `command` | 命令模板，支持 `${name}` 与 `\r \n \t \xNN \sNNN \cX` 转义 |
| `auto_newline` | 发送时自动追加按设置检测的换行符（默认 `true`；仅 `kind: quick-commands` Profile 组内命令生效） |
| `parameters` | 参数定义与校验 |
| `confirm` | 执行前是否确认 |
| `target` | `active` / `all-splits` / `ask` |
| `shortcut` | 可选快捷键 |

安全：

- 快速命令的落点是**把展开后的字节写入目标 Session 的输入流**，交由远端交互式 Shell 解释；因此不存在“交给 `sh -c` 拼接”这一步，真正的风险是参数值注入。
- 先按 `parameters` 校验参数类型与 `choices`，再按**目标 Shell 语法**对每个 `${name}` 参数值做正确转义（POSIX sh/bash/zsh 与 PowerShell 的转义规则不同，须按 Session 的 Shell 类型选择），最后拼入命令模板发送。
- 禁止把未转义的用户输入直接拼进命令模板；`choices` 与 `required` 是防止误注入的第一道约束。
- `confirm: true` 仅用于**防误触**（执行前让用户确认目标会话与展开结果），不构成安全边界，不能替代权限控制或参数转义。

## 10. `runtime`

  ```yaml
  runtime:
    restart_on_profile_change: prompt
    reconnect:
      enabled: true
      max_retries: 5
      initial_backoff_ms: 1000
      max_backoff_ms: 30000
    restore:
      enabled: true
      include_scrollback: true
      max_scrollback_mb: 16
    logging:
      input: false
      output: true
      format: text
      timestamps: true
      timestamp_template: "{rfc3339}"
      rotation:
        schedule: daily
        max_size_mb: 50
  ```

`runtime.logging` 覆盖 `global.logging.sessions` 的开关/格式/时间戳/轮转；会话日志默认格式为 `text`（`raw`/`jsonl` 可选），默认会话日志关闭，开启前提示可能记录敏感输出。`global.logging.sessions.feature_enabled` 是会话日志功能总开关（默认 `true`）：为 `false` 时不自动录制（覆盖 `enabled`、分组/会话默认与 `runtime.logging`），显式 `session.logging` 开启返回 `logging_disabled`，热更新关闭时停止当前录制，GUI 隐藏会话日志配置内容与状态栏录制入口但保留会话日志子配置。`global.logging.sessions.enabled: true` 是持久化的“默认开启录制”标志：功能开启时新建会话自动开始录制；GUI 右下角状态栏的录制开关可对当前会话实时开始/停止（写入同一安全会话日志目录，权限/秘密永不出现在日志中），不会改变默认标志。`logging.sessions` 还支持 `filename_template`/`timestamp_template`/`scope`/`skip_empty_lines`/`strip_ansi`/`group_dirs` 与轮转字段 `max_duration_hours`/`max_lines`（模板变量、`raw` 语义与分组目录规则见 [08-logging.md](08-logging.md) §2–§4）。`logging.environment` 已移除，配置中出现按未知字段（`deny_unknown_fields`）拒绝。

`restart_on_profile_change`：`none` / `new-sessions-only` / `restart` / `prompt`。

`runtime.reconnect` **仅适用于有独立传输层的适配器**（SSH、串口、Telnet）的自动传输重连，遵循 `02-architecture.md` §4.1 的区分；本地 PTY 与 WSL 无自动传输重连概念。手动重连（GUI 状态栏/右键菜单“重新连接”、CLI `session reconnect`、MCP `session_reconnect`）对所有连接类型（Local/SSH/WSL/Serial/Telnet）均可使用：保留同一 session id、标签、终端模型与滚动历史，重建连接；失败进入 `Failed` 并可再次重试。

`runtime.restore`：Core 默认使用数据根下的 `<data-root>/state/runtime-state.json`（`--state-dir` / `RABBY_STATE_DIR` 可覆盖；见 docs/09 §4；当前 schema_version 2）。`enabled: true` 允许 Core 在 `--restore-sessions` 启动时重新打开该 Profile 的会话，并**复用持久化的旧 `session_id`**（旧进程已不存在；使按 ID 持久化的日志录制/别名/UI 状态可延续；若 ID 已存在则跳过并记录失败）。恢复按有界并发（最多 4 个）执行；**WSL 会话不自动恢复**（启动不调用 `wsl.exe`/不等待发行版，计入跳过并记录需手动重连；用户手动重连时仍按正常 `session.open`/`session.reconnect` 流程工作）。`PersistedSession` 同时保存 `recording`（会话级日志录制开关）与 `alias`（`session.rename` 的显式别名）：恢复时按持久化 `session_id` 恢复别名与录制状态（不按显示名/Profile 名；`recording` 开启经 `session.logging` 重新挂接 sink，关闭则停止默认自动录制）。`include_scrollback: true` 额外在优雅退出时把该会话的滚动内容以纯文本持久化（保存在 `runtime-state.json`，不写日志），恢复时回注到会话终端历史，最大字节数受 `max_scrollback_mb` 约束（0 视为默认 16 MiB，硬上限 16 MiB）；崩溃退出不保存 scrollback。`include_scrollback` 默认 `false`。GUI 重启后通过 `session.history` 恢复本地滚动缓冲显示；底部命令栏展开状态由 quick-commands Profile `ui.expanded_profiles` 按终端 Profile 恢复。

## 11. `kind: theme`

主题是 Profile，详见 [07-theme-design.md](07-theme-design.md)。

- `tokens:` / `ansi:`：语义颜色 Token 与终端 16 色板；`extends` 链上深合并（docs/07 §2、§10）。
- `icons:`（可选）：Shell/Profile 徽标调色板，键如 `shell.git_bash`、`shell.bash`、`shell.cmd`、`shell.ssh`、`icon.foreground`；缺失键回退 `IconKey::default_color()` 默认色（docs/07 §2.6），主题 Profile 可只声明需要覆盖的键。
- `metrics:`（可选）：GUI 数值尺寸/字号令牌，键为点分小写字符串（如 `icon.size.nav`、`icon.size.inline`、`radius.lg`、`card.padding_x`），值为正数（整数或小数）；`extends` 链上深合并，未声明键回退默认值，解析后的 `ResolvedTheme.metrics` 始终包含全部键；未知键/非法值（非数字、`<= 0`、图标档位低于下限等）由主题解析拒绝（docs/07 §2.7）。`ResolvedTheme` 当前格式序列化固定包含完整 `metrics` 与 `icons` map，反序列化缺字段直接报错、不做回退。
- `extends:` 沿继承链对 `tokens`、`ansi`、`icons`、`metrics` 四类 map 都执行深合并（子主题覆盖同名键）。
- `mode:`（可选）：`dark` 或 `light`，声明主题明暗归属；省略时 `extends` 继承父主题模式，否则按背景色亮度推断（`bg.canvas`/`bg.terminal`），GUI 主题导入会规范化写回该字段。
- **主题导入**：GUI「外观 → 配色方案」可导入 `kind: theme` YAML（严格校验 `schema_version: 1`、上述字段与主题解析规则）或常见终端配色 JSON/YAML（Windows Terminal color scheme / Tabby `colors` 映射），转换为合法 `kind: theme` Profile 后经 Core `profile.create` / `profile.save` 保存；冲突时支持覆盖/重命名/取消（见 docs/07 §10、docs/12 §4）。

  ```yaml
  schema_version: 1
  id: graphite-dark
  kind: theme
  name: Graphite Dark

  tokens:
    bg.canvas: "#101114"
    bg.surface: "#17191d"
    bg.elevated: "#1e2126"
    bg.card: "#1F1F1F"
    text.primary: "#E6E8EB"
    text.secondary: "#A8ADB5"
    accent.primary: "#3794FF"

  ansi:
    black: "#3B4252"
    red: "#BF616A"
    green: "#A3BE8C"
    yellow: "#EBCB8B"
    blue: "#81A1C1"
    magenta: "#B48EAD"
    cyan: "#88C0D0"
    white: "#E5E9F0"
    bright_black: "#4C566A"
    bright_red: "#D08770"
    bright_green: "#A3BE8C"
    bright_yellow: "#EBCB8B"
    bright_blue: "#81A1C1"
    bright_magenta: "#B48EAD"
    bright_cyan: "#8FBCBB"
    bright_white: "#ECEFF4"

  # 可选：徽标调色板（docs/07 §2.6）
  icons:
    shell.ssh: "#2F855A"
    icon.foreground: "#FFFFFF"

  # 可选：数值尺寸/字号令牌（docs/07 §2.7）
  metrics:
    icon.size.nav: 24
    icon.size.inline: 16
    radius.lg: 12
  ```

## 12. MCP Server 配置

本产品是 **MCP Server**（供外部 Agent 调用本终端，见 `06-mcp-server.md`），不做 MCP Client；配置统一放在 `kind: global` 的 `mcp_server` 段（见 §5）。`mcp_server.enabled` 默认 `false`（MCP 服务默认禁用），需在 GUI 设置 → MCP 手动开启或显式写入 `enabled: true`；旧 `kind: mcp` Profile 与 `mcp.servers` 已从 schema 移除：`kind` 仅接受 `global`/`terminal`/`theme`，出现旧结构按无效 kind/未知字段报错拒绝：

  ```yaml
  schema_version: 1
  id: global
  kind: global

  mcp_server:
    enabled: true
    transports: [stdio, streamable-http]
    http:
      auto_start: true
      bind: 127.0.0.1:8787
      auth:
        token_secret: secret://mcp/server/token
      access:
        allow: [127.0.0.1/32, ::1/128]
        deny: [192.168.1.50/32]
        allowed_hosts: [127.0.0.1, localhost]
        allowed_origins: ["http://localhost:3000"]
        trusted_proxies: []
      limits:
        max_body_bytes: 2097152
        max_concurrent_requests: 32
        request_timeout_ms: 120000
        rate_limit_per_minute: 0
    permissions:
      default: allow
      tools:
        allow: [session_open, session_input, session_snapshot, session_wait, command_run]
        deny: [profile_save]
    session_access:          # 会话/分组级 MCP 控制开关；未列出分组默认拒绝、临时会话默认拒绝
      groups:
        prod: false
      profiles:
        prod-ssh: true
      allow_temporary: false
    log_access:
      enabled: false
  ```

规则：

- `kind: mcp` 与 `mcp.servers` 已移除且当前不支持；配置文件出现时校验报错，不产生任何 MCP Client 行为。

- MCP Server 默认允许全部读写工具；通过 `permissions.tools.allow`（非空白名单）/`deny` 与 `default` 进一步限制，`deny` 优先。

- `session_access.profiles.<profile_id>` 显式覆盖单会话是否允许 MCP 控制（优先）；否则按 `session_access.groups.<group_id>`（仅显式 `true` 的分组允许，未列出分组默认拒绝）；未分组/临时会话由 `session_access.allow_temporary` 控制（默认拒绝）。内置与 `~/.ssh/config` 导入 Profile 归入保留虚拟分组 `__builtin__`/`__sshconfig__`：在会话绑定页显示但默认拒绝，只有用户显式开启对应虚拟分组或 Profile 后才允许（`allow_temporary` 不自动放行这两类）。

- `log_access.enabled` 默认 `false`：关闭时 `log_list`/`log_read`/`log_search` 从 MCP `tools/list` 隐藏且调用返回 `mcp_log_access_disabled`；开启后仍受权限策略与 Core `session.logs.*` 约束（详见 docs/06）。

- **密钥读取类能力永远硬禁止**：无论权限如何配置，MCP 都不能读取 keychain/`secret://` 明文、密码、passphrase、HTTP Token；`profile_show` 只返回含 `secret://` 引用的原文。

- Streamable HTTP 传输必须配置 `http.auth.token_secret`；未配置时 HTTP 不可用（拒绝启动），stdin/stdout 为本地受信传输。

- `http.bind` 默认只允许 loopback；绑定非 loopback 必须同时配置 `http.allow_non_loopback: true` 与合法 `token_secret`，否则诊断报错（`profile.semantic.mcp_bind_non_loopback`）且运行期拒绝监听；开启后仍输出风险 warning，要求置于 TLS/反向代理之后。

### 12.1 `mcp_server.http` 字段表（全部可选，缺省使用默认值）

| 字段 | 类型 | 默认值 | 校验与诊断 | 热更新行为 | 安全语义 |
| --- | --- | --- | --- | --- | --- |
| `http.auto_start` | bool | `false` | 为 true 时必须 `mcp_server.enabled: true`、`transports` 含 `streamable-http`、`token_secret` 为合法 Token（引用或明文），否则 error：`mcp_autostart_requires_enabled` / `mcp_autostart_requires_http_transport` / `mcp_autostart_requires_token` | global 变化后即时启动/停止监听，无需重启；`--no-mcp-autostart`/`RABBY_NO_MCP_AUTOSTART` 可临时禁用 | 仅 embedded Core 行为；外部 `mcp-server` 进程不受影响 |
| `http.bind` | string | `127.0.0.1:8787` | `IP:PORT`，端口 1–65535，否则 `mcp_bind_invalid`；非 loopback 见下 | 改变触发停旧监听 + 重绑新端口 | 默认只绑定 loopback |
| `http.allow_non_loopback` | bool | `false` | 非 loopback bind 需与合法 token 同时满足，否则 `mcp_bind_non_loopback`（error）；满足时为 warning（TLS/反向代理提示） | 改变触发重新校验/启停 | 显式风险确认 |
| `http.auth.token_secret` | 字符串 | 无 | 合法 `secret://<ns>/<id>/<field>` 引用或随机生成的 64 位高熵 base64 Token（≥43 字符、≥12 种字符），否则 `mcp_token_secret`；HTTP 传输必须存在，否则 `mcp_http_token_required`（auto_start 另报 `mcp_autostart_requires_token`） | 改变触发重新解析 Token（`secret://` 读 keychain，明文直接用）并重建监听 | Bearer Token；常量时间比较；不写日志/错误/响应/状态；运行期 `secret://` 解析失败 `mcp_http_token_unavailable` 跳过监听且不崩溃 |
| `http.access.allow` | list | 空=默认 loopback `[127.0.0.1/32, ::1/128]` | 每项单 IP 或 IPv4/IPv6 CIDR，否则 `mcp_access_rule_invalid`（带行列 pointer） | 改变触发重建监听并刷新规则 | 仅允许列表内 TCP 对端；IPv4-mapped IPv6 归一化匹配 |
| `http.access.deny` | list | 空 | 同上 | 同上 | 永远优先于 allow |
| `http.access.allowed_hosts` | list | 空=按 bind 推导（bind IP + loopback 时 `localhost`） | 条目为 `host` / `host:port` / `[v6]` / `[v6]:port`，否则 `mcp_access_rule_invalid` | 同上 | 校验 `Host` 头防 DNS rebinding；带端口条目要求端口一致，不带端口匹配任意端口 |
| `http.access.allowed_origins` | list | 空 | 仅 `http://`/`https://host[:port]`，拒绝路径/query/userinfo/`null`，否则 `mcp_access_rule_invalid` | 同上 | 有 `Origin` 头时必须命中；空列表拒绝所有跨源；无 `Origin` 请求不受影响；不启用/不反射 CORS |
| `http.access.trusted_proxies` | list | 空 | IP/CIDR，否则 `mcp_access_rule_invalid` | 同上 | 仅当真实 TCP peer 命中时才解析 `X-Forwarded-For`，从右到左跳过可信代理取第一个不可信跳；默认忽略该头 |
| `http.limits.max_body_bytes` | int | `2097152`（2 MiB） | 1024–16777216，否则 `mcp_limit_invalid` | 同上 | 请求体上限（axum body limit + rmcp 上限），超出 413 |
| `http.limits.max_concurrent_requests` | int | `32` | 1–1024，否则 `mcp_limit_invalid` | 同上 | 在途请求并发上限，超出 503（`overloaded`） |
| `http.limits.request_timeout_ms` | int | `120000` | 1000–600000，否则 `mcp_limit_invalid` | 同上 | 单请求处理超时 408（`request_timeout`） |
| `http.limits.rate_limit_per_minute` | int | `0`（关闭） | 0–60000，否则 `mcp_limit_invalid` | 同上 | 按有效客户端 IP 令牌桶限速（burst=每分钟上限），超出 429（`rate_limited`） |

- 数值越界/非法构造在 Profile 校验期报 error，运行期同样拒绝监听并把状态记为 `failed`（安全停止，不会回退成不安全的默认值，也不会崩溃 Core）。缺失字段使用上表安全默认值。
- 访问拒绝统一返回 403（`{"code":"forbidden","message":"request is not allowed"}`），缺少/非法 `Host` 返回 400，不泄露策略细节；鉴权失败统一 401；响应不含 `Set-Cookie`，`Cache-Control: no-store`。
- 秘密值不写入 Profile 文本，只写引用。

## 13. 继承与合并

  ```yaml
  extends:
    - base-ssh
    - team-defaults
  ```

合并规则：

- 标量：后者覆盖前者。

- Map：深度合并。

- List：默认替换；`quick_commands` 可按 `id` 合并。

- `connection` 是 discriminated union，必须整体合法。

- 循环继承直接报错。

- 继承链最大深度 16。

`global.yaml` 的 `profiles.defaults.<type>` 与 `profiles.groups.<id>.defaults.<type>` 是 Profile 解析期默认值：先应用全局默认值，再按分组祖先链（外层 -> 当前分组）依次深度合并，最后合并 Profile 自身字段（Profile 具体字段始终胜出；`connection`、`terminal` 等嵌套 map 递归合并，标量/列表由后者替换）。默认值仅作用于 `kind: terminal` 且按 `connection.type` 分桶。

优先级：

  ```text
  内置默认 < 全局 profiles.defaults < 分组祖先默认值 < 用户 Profile < 项目 Profile < CLI 临时覆盖
  ```

CLI 临时覆盖不写回文件。

## 14. 秘密引用

  ```text
  secret://<namespace>/<id>/<field>
  ```

示例：

  ```yaml
  secrets:
    ssh_password: secret://ssh/dev-server/password
  ```

要求：

- 密钥库服务名固定为应用 ID（`rabby`）；账户名使用 `<namespace>/<id>/<field>`，与 `secret://` 引用一一对应（跨平台保持一致）。

- 平台后端（已拍板方案，已实现）：统一使用 Rust `keyring` 3.6.x，并在 `crates/secrets` 中启用各平台原生后端——Windows Credential Manager（`windows-native`）、macOS/iOS Keychain（`apple-native`）、Linux/BSD D-Bus Secret Service（`sync-secret-service` + `crypto-rust` 纯 Rust 会话加密 + `vendored` 静态构建 libdbus，避免依赖系统 libdbus 头文件；不把内核易失的 `linux-native` keyutils 作为唯一持久化后端）。禁止落到 keyring mock 内存后端：`crates/secrets` 显式选择平台 credential builder（缺少特性会编译失败），并在启动/首次访问自检时校验 `CredentialPersistence::UntilDelete`，否则返回 `BackendUnavailable`（CLI 错误码 `secret_backend_unavailable`），绝不静默“保存成功”。

- 实现抽象：`crate::SecretStore` 为稳定后端 trait（`SecretBackend` 标识 `windows-credential-manager` / `apple-keychain` / `secret-service` / `memory-mock` / `unsupported`）；默认 `KeyringStore` 包装原生 keyring；`SerializedSecretStore` 把所有键链调用投递到单一专用阻塞线程 `rabby-keychain` 串行执行（FIFO），`SecretResolver` 保持既有同步公开 API（`resolve`/`set`/`delete`/`is_configured`）并额外提供 `backend()`/`self_check()`；异步调用方（如 `adapter-ssh`）通过 `spawn_blocking` 调用。

- 所有 keyring 读写必须串行化并放在 blocking worker/专用线程（Windows Credential Manager 并发访问不保证顺序，Linux Secret Service 为同步 DBus 调用，不能阻塞 Tokio 运行时）；值的生命周期尽量短，继续使用 `SecretString`/`zeroize` 脱敏。

- Profile 保存与日志中永远不出现秘密明文；`secret://` 解析值绝不出现在错误、MCP 响应、日志或 SDK/插件事件中。

- GUI 只显示“已配置 / 未配置”，不读取秘密值。配置同步的 WebDAV 密码默认引用为 `secret://sync/webdav/password`，仅通过 Core RPC `sync.setPassword` 写入系统钥匙串并供 Core 在内存中做 Basic Auth；不写入 `global.yaml`、同步文件、状态文件、日志或 IPC 响应。

- CLI 的 `secret set/delete/status` 负责密钥库读写（明文从 stdin/env 读取，不回显，拒绝从 argv 读取）；MCP Server **不得**暴露任何秘密读取能力（包括 `secret://` 解析结果、SSH 密码/passphrase、HTTP Token），且该限制为硬编码，不可被权限配置覆盖。

- Linux 无 Secret Service 时明确报错，不回退明文文件。

## 15. 变量展开

支持：

  ```text
  ${HOME}
  ${USER}
  ${env:NAME}
  ${secret://namespace/id/field}
  ```

规则：

- 只展开明确允许的上下文。

- 未定义变量默认报错，避免静默连错环境。

- 展开后的值不进入诊断与日志。

- 命令参数与 Shell 转义分开处理。

## 16. 校验层级

### L1 语法

- YAML 是否可解析。

- 保留精确行列与字节范围。

### L2 Schema

- 类型、必填、枚举、数值范围、未知字段。

- JSON Schema 2020-12。

### L3 语义

- `id` 唯一。

- `extends` 无环。

- SSH 字段组合合法。

- WSL 仅在 Windows 启用。

- 主题引用存在。

- 快速命令参数与模板匹配。

- 触发器规则 id 唯一、pattern/send 长度与正则/delay 合法，`sessions` 仅引用合法 Profile id。

- MCP Tool 权限不与 deny 冲突。

- Secret 引用格式正确。

### L4 能力

- Shell 可执行文件存在。

- 串口设备存在。

- SSH 算法与服务器兼容。

- MCP Server 可启动。

L4 是连接前检查，不应阻止用户保存 Profile。

## 17. 格式支持策略（YAML only）

Profile 仅支持 YAML 单格式，**不再支持 TOML**：

- 原因：Profile 存在深层嵌套（连接联合类型、`quick_commands` 数组、`permissions`、`logging.rotation` 等），YAML 更简洁自然；TOML 的 `[[...]]`/嵌套表冗余且易错；维护两套解析/诊断/存储/工具与测试会持续增加复杂度。
- `.toml` 文件不被 Profile 发现/加载；不提供旧 `.toml` 迁移或转换路径。

## 18. 导入策略（第三方终端）

- 支持从 Alacritty、WezTerm、Windows Terminal 导入颜色、字体、Shell 启动命令。

- 不承诺无损导入所有配置。

- 导入结果生成普通 Profile，用户可继续编辑。

- 每次导入生成导入报告与未识别字段清单。
