//! Profile file discovery, hot reload, atomic save, content hash and revision.
//!
//! Discovery order (docs/04 §3): built-in < user `<data-root>/profiles/`
//! < project `.dotterm/profiles` < explicit extra directories. Later scopes
//! override earlier ones on id collision. The data root is resolved by the
//! shared [`dotterm_paths`] crate (docs/09 §4).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use notify::{RecursiveMode, Watcher};
use dotterm_profile::{
    format_from_path, validate_value, Diagnostic, Format, InheritError, Profile, ProfileKind,
    ProfileNode, ResolvedProfile, SpanMap,
};
use dotterm_protocol::{ProfileDocument, ProfileSummary};
use sha2::{Digest, Sha256};

pub const MAX_PROFILE_FILE_BYTES: u64 = 1024 * 1024;
pub const WATCH_DEBOUNCE_MS: u64 = 200;
/// Legacy user Profile directory (pre data-layout; migration source only).
pub const USER_PROFILES_DIR: &str = ".config/dotterm/profiles";
pub const PROJECT_PROFILES_DIR: &str = ".dotterm/profiles";

pub use dotterm_profile::{
    is_safe_svg, is_valid_custom_icon_name, MAX_CUSTOM_ICON_BYTES,
};
pub use dotterm_profile_detect::{AutoOrigin, AutoProfile};

/// Load `<profile_dir>/icons/<name>.svg` for `icon: custom:<name>`.
///
/// Only regular files directly inside the Profile's own `icons/` directory
/// (after canonicalisation) are accepted; symlinks escaping that directory,
/// oversized files, non-UTF-8 content and unsafe SVG markup return `None` so
/// the GUI falls back to the default shell icon.
fn load_custom_icon(profile_path: &Path, icon: &str) -> Option<String> {
    let name = icon.trim().strip_prefix("custom:")?;
    if !is_valid_custom_icon_name(name) {
        return None;
    }
    let icons_dir = profile_path.parent()?.join("icons");
    let icons_dir = fs::canonicalize(&icons_dir).ok()?;
    let candidate = icons_dir.join(format!("{name}.svg"));
    let meta = fs::symlink_metadata(&candidate).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_CUSTOM_ICON_BYTES {
        return None;
    }
    let canonical = fs::canonicalize(&candidate).ok()?;
    if !canonical.starts_with(&icons_dir) {
        return None;
    }
    let text = fs::read_to_string(&canonical).ok()?;
    is_safe_svg(&text).then_some(text)
}

/// Built-in Profiles available even without any user config files.
///
/// Every built-in is a self-documenting YAML template: man-style header
/// (purpose / minimal required fields / examples / security notes / docs link)
/// plus field-group comments with defaults, allowed values and caveats. All
/// user-visible generated YAML follows the same convention (docs/03 §2).
pub const BUILTIN_PROFILES: &[(&str, &str)] = &[
    (
        "global.yaml",
        r##"
# ============================================================================
# Dotterm Global Profile — 全局应用配置（kind: global）
# ============================================================================
# 用途：
#   控制 GUI 语言/主题/字体、工作区布局、快捷键、日志与高亮、对外 MCP Server
#   以及插件授权。保存或热更新后立即生效，无需重启。
# 最小必填：
#   schema_version: 1、id: global、kind: global
# 常用示例：
#   - 切换主题：app.theme（引用 kind: theme 的 Profile id，内置 graphite-dark / paper-light）
#   - 新终端默认 Profile：workspace.default_profile
#   - 终端输出高亮：logging.highlights（正则规则，详见 docs/08-logging.md）
# 安全提醒：
#   密码、Token、passphrase 只能写 secret://<namespace>/<id>/<field>，不要写明文；
#   MCP HTTP Token 通过 mcp_server.http.auth.token_secret 引用，密钥值不写入日志。
# 文档：docs/03-profile-spec.md §5、docs/08-logging.md、docs/06-mcp-server.md
# ============================================================================
schema_version: 1
id: global
kind: global

# ---------------------------------------------------------------------------
# app：界面语言、主题与字体
# ---------------------------------------------------------------------------
app:
  # 界面语言：zh-CN | en-US（缺失时回退系统 locale，再回退 zh-CN）
  locale: zh-CN
  # 主题 Profile id（kind: theme）；内置：graphite-dark / paper-light
  theme: graphite-dark
  # 界面密度：compact | cozy | comfortable
  density: compact
  # 放大模式（默认 1.15 = 115%；整体缩放界面/控件/间距/操作栏，不影响终端字体）
  # 可选：1.0 | 1.1 | 1.15 | 1.25 | 1.5
  # ui_scale: 1.15
  # 字体配置（可选；以下为内置默认值）：
  # font:
  #   ui: .SystemUIFont
  #   mono: JetBrains Mono
  #   cjk_fallback: [Microsoft YaHei UI, Microsoft YaHei, PingFang SC]
  #   ui_size: 13              # 8–20（仅缩放 UI 文字与行高，不影响布局/控件）
  #   mono_size: 13
  #   line_height: 1.25
  #   ligatures: true
  #   font_weight: 400         # 正常字体粗细（100–900）
  #   font_weight_bold: 700    # 粗体字体粗细（100–900）

# ---------------------------------------------------------------------------
# terminal：全局终端默认（可选；GUI 消费）
# ---------------------------------------------------------------------------
# terminal:
#   copy_on_select: false
#   right_click: menu
#   paste_on_middle_click: false
#   scroll_on_input: true
#   scroll_on_output: true
#   cursor_shape: block        # block | beam | underline
#   cursor_blink: true

# ---------------------------------------------------------------------------
# workspace：GUI 布局持久化（底部命令栏 / 默认终端 / 打开会话）
# ---------------------------------------------------------------------------
workspace:
  # 启动时是否恢复上次底栏尺寸；false 时保留默认终端与打开会话列表
  restore_layout: true
  # 底部命令栏高度（96–320）与隐藏/折叠状态
  # bottom_bar_height: 152
  # bottom_bar_hidden: false
  # 默认终端 Profile id：启动自动打开，顶部 + 也新建它（缺省回退 local-default）
  # default_profile: local-default
  # 当前打开的会话 Profile 列表（按标签顺序；重启后附着/重连恢复）
  # open_profiles: [local-default]

# ---------------------------------------------------------------------------
# 旧状态栏字段（保留解析，不再渲染；新界面由标签/会话状态表达）
# ---------------------------------------------------------------------------
status_bar:
  fields: [profile, session_state, transport, shell, cwd]

# ---------------------------------------------------------------------------
# logging：调试日志、会话录制与正则高亮（详见 docs/08-logging.md）
# ---------------------------------------------------------------------------
logging:
  # 调试日志级别：trace | debug | info | warn | error
  level: info
  # 是否把终端输入写入会话日志（默认 false；可能记录交互输入的密码，慎重开启）
  # terminal_input: false
  # 是否记录环境变量（默认 false）
  # environment: false
  # 时间戳时区：local | utc
  # timezone: local
  # 调试日志（Core/CLI/GUI/MCP Server 自身日志）；默认开启、每日轮转
  # app:
  #   enabled: true
  #   # 不写时使用 <数据根>/logs；可写绝对路径、~/... 或相对数据根的路径
  #   # dir: logs/app
  #   format: text            # text | jsonl
  #   rotation:
  #     schedule: daily       # hourly | daily | weekly | none
  #     max_size_mb: 20
  #     max_files: 10
  #     max_age_days: 14
  #     compress: false
  # 会话/终端日志：默认关闭；开启可能记录敏感输出，界面/文档会提示风险
  # sessions:
  #   enabled: false
  #   # 不写时使用 <数据根>/logs/sessions
  #   # dir: logs/sessions
  #   format: raw             # raw | text | jsonl
  #   timestamps: true
  #   rotation:
  #     schedule: daily
  #     max_size_mb: 50
  #     max_files: 20
  #     max_age_days: 30
  #     compress: false
  # 正则高亮规则（终端输出 / 日志视图）；非法正则报诊断但不影响其它规则
  # highlights:
  #   - id: errors
  #     pattern: '(?i)\b(ERROR|FATAL|panic)\b'
  #     scope: terminal_output     # terminal_output | app_log | both
  #     style: { fg: '#FF6B6B', bold: true }
  #     priority: 100

# ---------------------------------------------------------------------------
# 快捷键（可选）：覆盖内置默认键位 / 禁用默认键位；动作名见 docs/03 §5 与 keymap.rs
# ---------------------------------------------------------------------------
# keymap:
#   preset: default
#   bindings:
#     - action: profile.open
#       keys: Ctrl+Shift+P
#     - action: terminal.copy
#       keys: Alt+C
#   disabled_bindings:            # 禁用内置默认键位（与 bindings 同结构）
#     - action: surface.switch_1
#       keys: Alt+1

# ---------------------------------------------------------------------------
# 对外 MCP Server（可选；详情见 docs/06-mcp-server.md）
# ---------------------------------------------------------------------------
# mcp_server:
#   enabled: true
#   transports: [stdio]                 # stdio | streamable-http
#   http:
#     auto_start: false                 # 默认 false；true 时由 Core 进程内自动监听（需 enabled + streamable-http + 合法 token）
#     bind: 127.0.0.1:8787              # 默认仅 loopback；非 loopback 需 allow_non_loopback: true + token
#     allow_non_loopback: false         # 显式允许非 loopback 绑定（应置于 TLS/反向代理后）
#     auth:
#       token_secret: secret://mcp/server/token
#     access:                           # 默认仅允许 loopback TCP 对端；deny 优先于 allow
#       allow: []                       # 空=默认 [127.0.0.1/32, ::1/128]；支持单 IP 与 IPv4/IPv6 CIDR
#       deny: []                        # 永远拒绝，优先级高于 allow
#       allowed_hosts: []               # 空=按 bind 推导（bind 主机 + loopback 时的 localhost）
#       allowed_origins: []             # 空=拒绝所有跨源 Origin（无 Origin 的请求不受影响，不启用 CORS）
#       trusted_proxies: []             # 空=忽略 X-Forwarded-For；仅显式列出的代理可信
#     limits:
#       max_body_bytes: 2097152         # 默认 2 MiB；范围 1024–16777216
#       max_concurrent_requests: 32     # 默认 32；范围 1–1024
#       request_timeout_ms: 120000      # 默认 120000；范围 1000–600000
#       rate_limit_per_minute: 0        # 默认 0=关闭每 IP 速率限制；范围 0–60000
#   permissions:
#     default: allow                    # allow | deny
#     tools:
#       allow: []                       # 非空时仅允许列出的工具
#       deny: []                        # 永远拒绝，优先级高于 allow；密钥读取硬禁止

# ---------------------------------------------------------------------------
# 插件启用与显式授权（可选；默认关闭、默认拒绝；详情见 docs/10-plugin-sdk.md）
# ---------------------------------------------------------------------------
# plugins:
#   wasm:
#     timeout_ms: 5000
#     max_memory_bytes: 16777216
#     max_fuel: 500000000
#   entries:
#     com.example.notifier:
#       enabled: true
#       operations: [session.list, session.read, hooks.subscribe]
#       events: [session.opened, session.state_changed]
"##,
    ),
    (
        "local-default.yaml",
        r#"
# ============================================================================
# Dotterm Terminal Profile — 本地 Shell（自动识别，kind: terminal）
# ============================================================================
# 用途：使用系统默认 Shell 打开本地终端；适合作为通用默认 Profile。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 指定 PowerShell 7：preset: pwsh，args: ["-NoLogo"]
#   - 指定 Git Bash：preset: git-bash；Bash：preset: bash
#   - 覆盖工作目录：connection.cwd: ~/projects
# 安全提醒：connection.env 会继承给 Shell 子进程，不要在其中写密码/Token 明文；
#           敏感值请使用 secret:// 引用或系统环境变量。
# 文档：docs/03-profile-spec.md §6.1、§7
# ============================================================================
schema_version: 1
id: local-default
kind: terminal
name: Local Shell (Auto)

# ---------------------------------------------------------------------------
# connection：本地 Shell 连接
# ---------------------------------------------------------------------------
connection:
  type: local
  # Shell 模板：auto（默认，系统默认）| powershell | pwsh | cmd |
  #             bash | zsh | fish | git-bash
  # 也可改用 program + args 显式指定可执行文件与参数。
  shell:
    preset: auto

# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
  # 终端编码（默认 utf-8）
  encoding: utf-8
"#,
    ),
    (
        "windows-pwsh.yaml",
        r#"
# ============================================================================
# Dotterm Terminal Profile — PowerShell 7（kind: terminal）
# ============================================================================
# 用途：使用 pwsh（PowerShell 7）打开本地终端；适合作为 Windows 主力 Shell。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 不加载配置文件：args: ["-NoLogo", "-NoProfile"]
#   - 指定初始目录：connection.cwd: ~/projects
# 安全提醒：环境变量会传给 Shell，不要写密码/Token 明文。
# 文档：docs/03-profile-spec.md §6.1、§7
# ============================================================================
schema_version: 1
id: windows-pwsh
kind: terminal
name: PowerShell 7

# ---------------------------------------------------------------------------
# connection：本地 Shell 选择 PowerShell 7
# ---------------------------------------------------------------------------
connection:
  type: local
  shell:
    # Shell 模板：pwsh（PowerShell 7）
    preset: pwsh
    # 启动参数
    args: ["-NoLogo"]

# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
"#,
    ),
    (
        "git-bash.yaml",
        r#"
# ============================================================================
# Dotterm Terminal Profile — Git Bash（kind: terminal）
# ============================================================================
# 用途：在 Windows 上打开 Git for Windows 自带的 Bash（MSYS2）。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 无登录启动：args: ["--login", "-i"]
#   - 初始目录：connection.cwd: ~/projects
# 安全提醒：不要在此写密码/Token；敏感值使用 secret:// 或系统环境变量。
# 文档：docs/03-profile-spec.md §6.1
# ============================================================================
schema_version: 1
id: git-bash
kind: terminal
name: Git Bash

# ---------------------------------------------------------------------------
# connection：本地 Shell 选择 Git Bash
# ---------------------------------------------------------------------------
connection:
  type: local
  shell:
    # Shell 模板：git-bash（自动定位 Git Bash）
    preset: git-bash

# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
"#,
    ),
    (
        "local-bash.yaml",
        r#"
# ============================================================================
# Dotterm Terminal Profile — Bash（kind: terminal）
# ============================================================================
# 用途：在 POSIX / WSL 主机或已安装 Bash 的 Windows 上打开 Bash。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 登录 Shell：args: ["-l"]
#   - 初始目录：connection.cwd: ~/projects
# 安全提醒：不要在此写密码/Token；敏感值使用 secret:// 或系统环境变量。
# 文档：docs/03-profile-spec.md §6.1
# ============================================================================
schema_version: 1
id: local-bash
kind: terminal
name: Bash

# ---------------------------------------------------------------------------
# connection：本地 Shell 选择 Bash
# ---------------------------------------------------------------------------
connection:
  type: local
  shell:
    # Shell 模板：bash（自动定位 Bash）
    preset: bash

# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
"#,
    ),
    (
        "graphite-dark.yaml",
        r##"
# ============================================================================
# Dotterm Theme Profile — Graphite Dark（kind: theme）
# ============================================================================
# 用途：深色内置主题；可被 global.app.theme 或 Profile appearance.theme 引用。
# 最小必填：schema_version、id、kind: theme、name、tokens、ansi（icons、metrics 可选）
# 常用示例：
#   - 派生主题：extends: [graphite-dark] 后覆盖需要的 token / ansi / icons / metrics
#   - 只覆盖部分字段：tokens、ansi、icons、metrics 沿 extends 链深合并
# 说明：
#   - tokens 为 30 个语义 UI/语法 Token（含 bg.card）；颜色格式 #RGB / #RRGGBB / #RRGGBBAA
#   - ansi 为终端 16 色板（black..bright_white）
#   - 可选 icons 图标调色板：shell.git_bash / shell.ssh / icon.foreground 等
#   - 可选 metrics 数值尺寸/字号令牌：icon.size.nav / icon.size.inline / radius.lg / card.padding_x 等
# 文档：docs/07-theme-design.md §2、docs/03-profile-spec.md §11
# ============================================================================
schema_version: 1
id: graphite-dark
kind: theme
name: Graphite Dark

# ---------------------------------------------------------------------------
# extends（可选）：继承其它主题 Profile，子主题覆盖同名 key
# ---------------------------------------------------------------------------
# extends: []

# ---------------------------------------------------------------------------
# tokens：语义 Token（背景 / 文本 / 边框 / 强调 / 状态 / 语法高亮）
# ---------------------------------------------------------------------------
tokens:
  # 背景与表面
  bg.canvas: "#0D0D0D"
  bg.surface: "#121212"
  # 文本
  text.primary: "#D6D6D6"
  # 强调
  accent.primary: "#3794FF"

# ---------------------------------------------------------------------------
# ansi：终端 16 色板（black / red / green / ... / bright_white）
# ---------------------------------------------------------------------------
ansi:
  black: "#3B4252"
  red: "#BF616A"
  green: "#A3BE8C"

# ---------------------------------------------------------------------------
# icons（可选）：Shell/Profile 徽标调色板；缺失项回退内置默认
# ---------------------------------------------------------------------------
# icons:
#   shell.git_bash: "#E24329"
#   shell.ssh: "#2F855A"
#   icon.foreground: "#E6E8EB"

# ---------------------------------------------------------------------------
# metrics（可选）：数值尺寸/字号令牌（docs/07 §2.7）；缺失项回退默认值
# ---------------------------------------------------------------------------
# metrics:
#   icon.size.nav: 24
#   icon.size.inline: 16
#   radius.lg: 12
#   card.padding_x: 20
"##,
    ),
    (
        "paper-light.yaml",
        r##"
# ============================================================================
# Dotterm Theme Profile — Paper Light（kind: theme）
# ============================================================================
# 用途：浅色内置主题；可被 global.app.theme 或 Profile appearance.theme 引用。
# 最小必填：schema_version、id、kind: theme、name、tokens、ansi（icons、metrics 可选）
# 常用示例：
#   - 派生主题：extends: [paper-light] 后覆盖需要的 token / ansi / icons / metrics
#   - 只覆盖部分字段：tokens、ansi、icons、metrics 沿 extends 链深合并
# 说明：
#   - tokens 为 30 个语义 UI/语法 Token（含 bg.card）；颜色格式 #RGB / #RRGGBB / #RRGGBBAA
#   - ansi 为终端 16 色板（black..bright_white）
#   - 可选 icons 图标调色板：shell.git_bash / shell.ssh / icon.foreground 等
#   - 可选 metrics 数值尺寸/字号令牌：icon.size.nav / icon.size.inline / radius.lg / card.padding_x 等
# 文档：docs/07-theme-design.md §2、docs/03-profile-spec.md §11
# ============================================================================
schema_version: 1
id: paper-light
kind: theme
name: Paper Light

# ---------------------------------------------------------------------------
# extends（可选）：继承其它主题 Profile，子主题覆盖同名 key
# ---------------------------------------------------------------------------
# extends: []

# ---------------------------------------------------------------------------
# tokens：语义 Token（背景 / 文本 / 边框 / 强调 / 状态 / 语法高亮）
# ---------------------------------------------------------------------------
tokens:
  # 背景与表面
  bg.canvas: "#FAFAFA"
  bg.surface: "#F0F0F0"
  # 文本
  text.primary: "#1A1A1A"
  # 强调
  accent.primary: "#3B6FE0"

# ---------------------------------------------------------------------------
# ansi：终端 16 色板（black / red / green / ... / bright_white）
# ---------------------------------------------------------------------------
ansi:
  black: "#3B4252"
  red: "#BF616A"
  green: "#A3BE8C"

# ---------------------------------------------------------------------------
# icons（可选）：Shell/Profile 徽标调色板；缺失项回退内置默认
# ---------------------------------------------------------------------------
# icons:
#   shell.git_bash: "#E24329"
#   shell.ssh: "#2F855A"
#   icon.foreground: "#1A1A1A"

# ---------------------------------------------------------------------------
# metrics（可选）：数值尺寸/字号令牌（docs/07 §2.7）；缺失项回退默认值
# ---------------------------------------------------------------------------
# metrics:
#   icon.size.nav: 24
#   icon.size.inline: 16
#   radius.lg: 12
#   card.padding_x: 20
"##,
    ),
    (
        "mcp-default.yaml",
        r#"
# ============================================================================
# 旧 kind: mcp Profile（已废弃，仅为兼容保留）
# ============================================================================
# 用途：仅用于兼容历史 `kind: mcp` / `mcp.servers` 配置；不再提供新功能。
# 最小必填：schema_version、id、kind: mcp
# 常用示例：新配置请改用 kind: global 的 mcp_server 段（见 docs/06-mcp-server.md）。
# 说明：配置统一在 kind: global 的 mcp_server 段。新配置不要使用本文件。
# 文档：docs/03-profile-spec.md §12
# ============================================================================
schema_version: 1
id: mcp-default
kind: mcp
name: MCP (default)

# ---------------------------------------------------------------------------
# mcp：旧版服务器列表（不再产生新功能）
# ---------------------------------------------------------------------------
mcp:
  # 是否启用旧版 mcp 配置（保留解析）
  enabled: true
  # 外部服务器引用列表（已废弃，后续版本移除）
  servers: []
"#,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProfileScope {
    Builtin = 0,
    User = 1,
    Project = 2,
    Extra = 3,
    /// Dynamically detected read-only Profile (not stored in `entries`).
    Auto = 4,
}

#[derive(Debug, Clone)]
pub struct ProfileEntry {
    pub id: String,
    pub path: PathBuf,
    pub format: Format,
    pub scope: ProfileScope,
    pub content: String,
    pub content_hash: String,
    pub mtime: SystemTime,
    pub revision: u64,
    pub diagnostics: Vec<Diagnostic>,
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct WatchChange {
    pub id: String,
    pub revision: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
    #[error("Profile '{id}' not found")]
    NotFound { id: String },
    #[error("Profile '{id}' already exists")]
    AlreadyExists { id: String },
    #[error("Profile '{id}' is built-in or auto-detected and read-only")]
    BuiltinReadOnly { id: String },
    #[error("revision conflict for '{id}': expected {expected_revision}, current {current_revision}")]
    RevisionConflict {
        id: String,
        expected_revision: u64,
        current_revision: u64,
    },
    #[error("Profile file '{path}' exceeds 1 MiB limit ({size} bytes)")]
    TooLarge { path: PathBuf, size: u64 },
    #[error("cannot resolve Profile: {0}")]
    Resolve(#[from] InheritError),
    #[error("invalid Profile content: {0}")]
    Invalid(String),
}

/// Source of dynamically detected, read-only auto Profiles. Core installs the
/// real detector (`dotterm_profile_detect::detect_all`); tests inject a fake
/// via [`ProfileStore::with_auto_detector`].
pub type AutoProfileDetector =
    Arc<dyn Fn() -> Vec<dotterm_profile_detect::AutoProfile> + Send + Sync>;

/// How long auto-detection results are cached before re-running detectors.
/// Keeps `profile.list`/`profile.read` cheap and bounds blocking from slow WSL
/// or registry probes.
pub const AUTO_CACHE_TTL: Duration = Duration::from_secs(5);

struct AutoCacheState {
    fetched_at: Option<Instant>,
    entries: BTreeMap<String, ProfileEntry>,
}

struct AutoCache {
    detector: AutoProfileDetector,
    ttl: Duration,
    state: Mutex<AutoCacheState>,
}

impl AutoCache {
    fn new(detector: AutoProfileDetector) -> Self {
        Self {
            detector,
            ttl: AUTO_CACHE_TTL,
            state: Mutex::new(AutoCacheState {
                fetched_at: None,
                entries: BTreeMap::new(),
            }),
        }
    }

    fn entries(&self) -> BTreeMap<String, ProfileEntry> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = state
            .fetched_at
            .map(|at| at.elapsed() < self.ttl)
            .unwrap_or(false);
        if !fresh {
            let profiles = (self.detector)();
            let entries = build_auto_entries(profiles);
            tracing::debug!(count = entries.len(), "auto-detected Profiles refreshed");
            state.entries = entries;
            state.fetched_at = Some(Instant::now());
        }
        state.entries.clone()
    }

    fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fetched_at = None;
    }
}

/// Parse and validate detected Profiles into read-only entries. Invalid or
/// duplicate ids are skipped (counts only are logged).
fn build_auto_entries(
    profiles: Vec<dotterm_profile_detect::AutoProfile>,
) -> BTreeMap<String, ProfileEntry> {
    let mut out = BTreeMap::new();
    let mut skipped = 0usize;
    for profile in profiles {
        let id = profile.id.trim().to_string();
        if id.is_empty() || out.contains_key(&id) {
            skipped += 1;
            continue;
        }
        let file = format!("auto://{id}");
        let format = Format::Yaml;
        let Ok(parsed) = dotterm_profile::parse::parse(&profile.content, format, &file) else {
            skipped += 1;
            continue;
        };
        let (_, diagnostics) = validate_value(
            &parsed.value,
            &parsed.spans,
            &file,
            &dotterm_profile::SemanticContext::default(),
        );
        if diagnostics.iter().any(|d| d.severity == "error") {
            skipped += 1;
            continue;
        }
        out.insert(
            id.clone(),
            ProfileEntry {
                id,
                path: PathBuf::from(file),
                format,
                scope: ProfileScope::Auto,
                content_hash: content_hash(&profile.content),
                content: profile.content,
                mtime: SystemTime::UNIX_EPOCH,
                revision: 1,
                diagnostics,
                value: Some(parsed.value),
            },
        );
    }
    if skipped > 0 {
        tracing::warn!(skipped, "ignored invalid or duplicate auto-detected Profiles");
    }
    out
}

fn summary_of(e: &ProfileEntry, auto: bool) -> ProfileSummary {
    let (kind, favorite) = e
        .value
        .as_ref()
        .and_then(|v| dotterm_profile::kind_of(v))
        .map(|k| (format!("{k:?}").to_lowercase(), v_bool(e.value.as_ref(), "favorite")))
        .unwrap_or_else(|| ("unknown".into(), false));
    ProfileSummary {
        id: e.id.clone(),
        name: e
            .value
            .as_ref()
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or(&e.id)
            .to_string(),
        kind,
        favorite,
        diagnostic_error_count: e.diagnostics.iter().filter(|d| d.severity == "error").count(),
        diagnostic_warning_count: e.diagnostics.iter().filter(|d| d.severity == "warning").count(),
        auto,
    }
}

/// Shared Profile Registry backed by disk files.
pub struct ProfileStore {
    dirs: Vec<(PathBuf, ProfileScope)>,
    entries: RwLock<BTreeMap<String, ProfileEntry>>,
    reported_oversized: Mutex<Vec<PathBuf>>,
    auto: Option<AutoCache>,
}

impl ProfileStore {
    /// Create a store with built-in, user, project and optional extra directories.
    pub fn new(extra_dirs: Vec<PathBuf>) -> Self {
        let mut dirs = Vec::new();
        dirs.push((dotterm_paths::profiles_dir(), ProfileScope::User));
        dirs.push((PathBuf::from(PROJECT_PROFILES_DIR), ProfileScope::Project));
        for dir in extra_dirs {
            dirs.push((dir, ProfileScope::Extra));
        }
        let store = Self {
            dirs,
            entries: RwLock::new(BTreeMap::new()),
            reported_oversized: Mutex::new(Vec::new()),
            auto: Some(AutoCache::new(Arc::new(dotterm_profile_detect::detect_all))),
        };
        store.reload().expect("initial profile discovery must not fail");
        store
    }

    /// Create a store restricted to specific directories (used by tests).
    /// Auto-detection is disabled by default; opt in with
    /// [`Self::with_auto_detector`].
    pub fn with_dirs(dirs: Vec<(PathBuf, ProfileScope)>) -> Self {
        let store = Self {
            dirs,
            entries: RwLock::new(BTreeMap::new()),
            reported_oversized: Mutex::new(Vec::new()),
            auto: None,
        };
        store.reload().expect("initial profile discovery must not fail");
        store
    }

    /// Enable dynamic auto-detection with a custom detector (real detectors
    /// are installed by [`Self::new`]; tests inject fake ones).
    pub fn with_auto_detector(mut self, detector: AutoProfileDetector) -> Self {
        self.auto = Some(AutoCache::new(detector));
        self
    }

    /// Drop cached auto-detection results (next lookup re-runs detectors).
    pub fn invalidate_auto_cache(&self) {
        if let Some(auto) = &self.auto {
            auto.invalidate();
        }
    }

    fn auto_entries(&self) -> BTreeMap<String, ProfileEntry> {
        self.auto.as_ref().map(AutoCache::entries).unwrap_or_default()
    }

    /// Directories currently monitored / searched.
    pub fn directories(&self) -> &[(PathBuf, ProfileScope)] {
        &self.dirs
    }

    /// Re-scan all directories and detect added / modified / deleted Profiles.
    ///
    /// Diagnostics are registry-aware: `extends` targets, theme references and
    /// duplicate ids are checked across files, and a merged (`extends`) Profile
    /// gets its diagnostics attributed back to the source file (and its line /
    /// column) that defines each field.
    pub fn reload(&self) -> Result<Vec<WatchChange>, StoreError> {
        struct RawFile {
            display_path: PathBuf,
            path: PathBuf,
            format: Format,
            scope: ProfileScope,
            content: String,
            mtime: SystemTime,
        }
        struct ParsedFile {
            raw: RawFile,
            id: String,
            value: serde_json::Value,
            spans: SpanMap,
        }

        let mut raw_files: Vec<RawFile> = Vec::new();

        // 1. Built-ins (lowest priority).
        for (filename, content) in BUILTIN_PROFILES {
            raw_files.push(RawFile {
                display_path: PathBuf::from(filename),
                path: PathBuf::from(format!("builtin://{filename}")),
                format: format_from_path(Path::new(filename)),
                scope: ProfileScope::Builtin,
                content: (*content).to_string(),
                mtime: SystemTime::UNIX_EPOCH,
            });
        }

        // 2. Disk directories in ascending priority order.
        let mut oversized = self.reported_oversized.lock().unwrap();
        oversized.clear();
        for (dir, scope) in &self.dirs {
            if !dir.exists() {
                continue;
            }
            let mut paths = Vec::new();
            collect_files(dir, &mut paths)?;
            paths.sort();
            for path in paths {
                if !is_allowed_file(&path) {
                    continue;
                }
                let meta = match fs::metadata(&path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if meta.len() > MAX_PROFILE_FILE_BYTES {
                    oversized.push(path.clone());
                    continue;
                }
                let content = match fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "failed to read Profile");
                        continue;
                    }
                };
                let format = format_from_path(&path);
                raw_files.push(RawFile {
                    display_path: path.clone(),
                    path,
                    format,
                    scope: *scope,
                    content,
                    mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
            }
        }
        drop(oversized);

        // Parse every document once; unparseable files are not listed.
        let mut parsed_files: Vec<ParsedFile> = Vec::new();
        for raw in raw_files {
            let file = raw.display_path.to_string_lossy().into_owned();
            if let Ok(parsed) = dotterm_profile::parse::parse(&raw.content, raw.format, &file) {
                let id = parsed
                    .value
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                parsed_files.push(ParsedFile {
                    raw,
                    id,
                    value: parsed.value,
                    spans: parsed.spans,
                });
            }
        }

        // Later files override earlier ones on id collision (scope priority).
        let mut winners: BTreeMap<String, ParsedFile> = BTreeMap::new();
        let mut same_scope_duplicate: BTreeMap<String, String> = BTreeMap::new();
        for parsed in parsed_files {
            if let Some(prev) = winners.get(&parsed.id) {
                if prev.raw.scope == parsed.raw.scope {
                    same_scope_duplicate.insert(
                        parsed.id.clone(),
                        prev.raw.display_path.to_string_lossy().into_owned(),
                    );
                }
            }
            winners.insert(parsed.id.clone(), parsed);
        }

        let known_ids: HashSet<String> = winners.keys().cloned().collect();
        let known_themes: HashSet<String> = winners
            .iter()
            .filter(|(_, p)| dotterm_profile::kind_of(&p.value) == Some(ProfileKind::Theme))
            .map(|(id, _)| id.clone())
            .collect();
        let id_owner: BTreeMap<String, String> = winners
            .iter()
            .map(|(id, p)| (id.clone(), p.raw.display_path.to_string_lossy().into_owned()))
            .collect();
        let spans_by_file: BTreeMap<String, SpanMap> = winners
            .iter()
            .map(|(_, p)| (p.raw.display_path.to_string_lossy().into_owned(), p.spans.clone()))
            .collect();
        let nodes: HashMap<String, ProfileNode> = winners
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    ProfileNode {
                        id: id.clone(),
                        file: p.raw.display_path.to_string_lossy().into_owned(),
                        value: p.value.clone(),
                    },
                )
            })
            .collect();
        let ctx = dotterm_profile::SemanticContext {
            known_ids: Some(&known_ids),
            known_themes: Some(&known_themes),
            id_owner: Some(&id_owner),
        };

        let mut discovered: BTreeMap<String, ProfileEntry> = BTreeMap::new();
        for (id, parsed) in winners {
            let file = parsed.raw.display_path.to_string_lossy().into_owned();
            let (_, mut diagnostics) = validate_value(&parsed.value, &parsed.spans, &file, &ctx);
            if let Some(owner) = same_scope_duplicate.get(&id) {
                if owner != &file {
                    diagnostics.push(dotterm_profile::diagnostic(
                        "error",
                        "profile.semantic.duplicate_id",
                        format!("duplicate Profile id '{id}' (already defined in {owner})"),
                        "l3-semantic",
                        &file,
                        parsed.spans.range_for("/id"),
                        "/id",
                    ));
                }
            }
            let has_extends = parsed
                .value
                .get("extends")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if has_extends {
                match dotterm_profile::resolve(&id, &nodes) {
                    Ok(resolved) => {
                        for diag in dotterm_profile::validate_resolved(&resolved, &spans_by_file, &ctx) {
                            let duplicate = diagnostics.iter().any(|existing| {
                                existing.code == diag.code
                                    && existing.file == diag.file
                                    && existing.pointer == diag.pointer
                                    && existing.message == diag.message
                            });
                            if !duplicate {
                                diagnostics.push(diag);
                            }
                        }
                    }
                    Err(error) => {
                        let (code, message, pointer) = match &error {
                            InheritError::Cycle(_) => (
                                "profile.semantic.extends_cycle",
                                error.to_string(),
                                "/extends",
                            ),
                            InheritError::Missing(parent) => (
                                "profile.semantic.extends_missing",
                                format!("extends target '{parent}' not found"),
                                "/extends",
                            ),
                            InheritError::TooDeep(_) => (
                                "profile.semantic.extends_too_deep",
                                error.to_string(),
                                "/extends",
                            ),
                            InheritError::Model(_) => {
                                ("profile.semantic.deserialize", error.to_string(), "")
                            }
                        };
                        // Per-file L3 may already report missing targets; keep
                        // one diagnostic per code for the same document.
                        if !diagnostics.iter().any(|d| d.code == code) {
                            diagnostics.push(dotterm_profile::diagnostic(
                                "error",
                                code,
                                message,
                                "l3-semantic",
                                &file,
                                parsed.spans.range_for(pointer),
                                pointer,
                            ));
                        }
                    }
                }
            }
            let entry = ProfileEntry {
                id: id.clone(),
                path: parsed.raw.path,
                format: parsed.raw.format,
                scope: parsed.raw.scope,
                content_hash: content_hash(&parsed.raw.content),
                content: parsed.raw.content,
                mtime: parsed.raw.mtime,
                revision: 1,
                diagnostics,
                value: Some(parsed.value),
            };
            discovered.insert(id, entry);
        }

        let mut current = self.entries.write().unwrap();
        let mut changes = Vec::new();
        for (id, new_entry) in &discovered {
            match current.get(id) {
                Some(old) if old.content_hash == new_entry.content_hash
                    && old.path == new_entry.path =>
                {
                    // Content unchanged: keep revision stable.
                    let mut kept = new_entry.clone();
                    kept.revision = old.revision;
                    current.insert(id.clone(), kept);
                }
                Some(old) => {
                    let revision = if old.path == new_entry.path && old.content_hash != new_entry.content_hash {
                        old.revision.saturating_add(1)
                    } else {
                        1
                    };
                    let mut updated = new_entry.clone();
                    updated.revision = revision;
                    current.insert(id.clone(), updated.clone());
                    changes.push(WatchChange { id: id.clone(), revision });
                }
                None => {
                    current.insert(id.clone(), new_entry.clone());
                    changes.push(WatchChange { id: id.clone(), revision: new_entry.revision });
                }
            }
        }
        let removed: Vec<String> = current
            .keys()
            .filter(|id| !discovered.contains_key(*id))
            .cloned()
            .collect();
        for id in removed {
            current.remove(&id);
        }
        Ok(changes)
    }

    /// Start a debounced `notify` watcher on all disk directories.
    /// Dropping the returned handle stops the watcher thread.
    pub fn watch(self: Arc<Self>, tx: mpsc::Sender<Vec<WatchChange>>) -> Result<WatcherHandle, StoreError> {
        let stop = Arc::new(AtomicBool::new(false));
        let (raw_tx, raw_rx) = mpsc::channel::<()>();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            match res {
                Ok(event) => {
                    if event.kind.is_create()
                        || event.kind.is_modify()
                        || event.kind.is_remove()
                    {
                        let _ = raw_tx.send(());
                    }
                }
                Err(e) => tracing::warn!(error = %e, "profile watch error"),
            }
        })?;
        for (dir, _) in &self.dirs {
            if dir.exists() {
                watcher.watch(dir, RecursiveMode::Recursive)?;
            }
        }
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                let Ok(()) = raw_rx.recv_timeout(Duration::from_secs(1)) else {
                    continue;
                };
                // Debounce: drain until quiet for WATCH_DEBOUNCE_MS.
                loop {
                    match raw_rx.recv_timeout(Duration::from_millis(WATCH_DEBOUNCE_MS)) {
                        Ok(()) => continue,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                match self.reload() {
                    Ok(changes) if !changes.is_empty() => {
                        let _ = tx.send(changes);
                    }
                    Ok(_) => {}
                    Err(e) => tracing::error!(error = %e, "profile reload failed"),
                }
            }
        });
        Ok(WatcherHandle {
            _watcher: watcher,
            stop,
            thread: Some(handle),
        })
    }

    /// List all discovered Profiles in id order (disk/built-in first; dynamic
    /// auto-detected Profiles not shadowed by an explicit Profile are merged).
    pub fn list_summaries(&self) -> Vec<ProfileSummary> {
        let auto = self.auto_entries();
        let entries = self.entries.read().unwrap();
        let mut out = Vec::with_capacity(entries.len() + auto.len());
        for e in entries.values() {
            out.push(summary_of(e, false));
        }
        for (id, e) in auto {
            if !entries.contains_key(&id) {
                out.push(summary_of(&e, true));
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Clone the full metadata entry for a Profile (falling back to dynamic
    /// auto-detected Profiles).
    pub fn entry(&self, id: &str) -> Option<ProfileEntry> {
        {
            let entries = self.entries.read().unwrap();
            if let Some(e) = entries.get(id) {
                return Some(e.clone());
            }
        }
        self.auto_entries().get(id).cloned()
    }

    /// Read the raw document of a Profile.
    pub fn read_document(&self, id: &str) -> Result<ProfileDocument, StoreError> {
        let entry = {
            let entries = self.entries.read().unwrap();
            entries.get(id).cloned()
        };
        let e = match entry {
            Some(e) => e,
            None => self
                .auto_entries()
                .remove(id)
                .ok_or_else(|| StoreError::NotFound { id: id.into() })?,
        };
        let icon_svg = e
            .value
            .as_ref()
            .and_then(|v| v.get("icon"))
            .and_then(|v| v.as_str())
            .and_then(|icon| load_custom_icon(&e.path, icon));
        Ok(ProfileDocument {
            id: e.id.clone(),
            path: e.path.to_string_lossy().into_owned(),
            format: e.format.as_str().into(),
            content: e.content.clone(),
            revision: e.revision,
            icon_svg,
        })
    }

    /// Diagnostics for a single Profile.
    pub fn diagnostics(&self, id: &str) -> Result<Vec<Diagnostic>, StoreError> {
        {
            let entries = self.entries.read().unwrap();
            if let Some(e) = entries.get(id) {
                return Ok(e.diagnostics.clone());
            }
        }
        self.auto_entries()
            .remove(id)
            .map(|e| e.diagnostics)
            .ok_or_else(|| StoreError::NotFound { id: id.into() })
    }

    /// All diagnostics across the registry.
    pub fn all_diagnostics(&self) -> Vec<Diagnostic> {
        let auto = self.auto_entries();
        let entries = self.entries.read().unwrap();
        let mut out: Vec<Diagnostic> = entries
            .values()
            .flat_map(|e| e.diagnostics.iter().cloned())
            .collect();
        for (id, e) in auto {
            if !entries.contains_key(&id) {
                out.extend(e.diagnostics.iter().cloned());
            }
        }
        out
    }

    /// Resolve `extends` inheritance and variable expansion for `id`.
    pub fn resolve(&self, id: &str) -> Result<ResolvedProfile, StoreError> {
        let mut nodes: HashMap<String, ProfileNode> = HashMap::new();
        let need_auto;
        {
            let entries = self.entries.read().unwrap();
            for e in entries.values() {
                if let Some(v) = e.value.as_ref() {
                    nodes.insert(
                        e.id.clone(),
                        ProfileNode {
                            id: e.id.clone(),
                            file: e.path.to_string_lossy().into_owned(),
                            value: v.clone(),
                        },
                    );
                }
            }
            need_auto = match entries.get(id) {
                Some(e) => e
                    .value
                    .as_ref()
                    .and_then(|v| v.get("extends"))
                    .and_then(|v| v.as_array())
                    .map(|a| !a.is_empty())
                    .unwrap_or(false),
                None => true,
            };
        }
        if need_auto {
            for (auto_id, e) in self.auto_entries() {
                if nodes.contains_key(&auto_id) {
                    continue;
                }
                if let Some(v) = e.value.as_ref() {
                    nodes.insert(
                        auto_id.clone(),
                        ProfileNode {
                            id: auto_id,
                            file: e.path.to_string_lossy().into_owned(),
                            value: v.clone(),
                        },
                    );
                }
            }
        }
        let mut resolved = dotterm_profile::resolve(id, &nodes)?;
        // Apply global / group default settings from the global Profile for
        // terminal Profiles (concrete Profile fields always win).
        if id != "global" {
            let global_cfg = self.global_profiles_config();
            let conn_kind = resolved
                .value
                .get("connection")
                .and_then(|c| c.get("type"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            if !conn_kind.is_empty()
                && dotterm_profile::apply_profile_defaults(&mut resolved.value, &global_cfg, &conn_kind)
            {
                resolved.profile = dotterm_profile::from_value(resolved.value.clone())
                    .map_err(|e| StoreError::Invalid(format!("invalid defaults for '{id}': {e}")))?;
            }
        }
        dotterm_profile::expand_profile(&mut resolved.profile, &dotterm_profile::std_env).map_err(|e| {
            StoreError::Invalid(format!("variable expansion failed for '{id}': {e}"))
        })?;
        Ok(resolved)
    }

    /// Parse `profiles` settings from the raw `global` Profile (defaults,
    /// groups, blacklist, selector preferences). Missing/invalid section
    /// yields defaults.
    pub fn global_profiles_config(&self) -> dotterm_profile::GlobalProfilesConfig {
        let value = self
            .entries
            .read()
            .unwrap()
            .get("global")
            .and_then(|e| e.value.clone());
        value
            .as_ref()
            .and_then(|v| v.get("profiles"))
            .and_then(|s| {
                serde_json::from_value::<dotterm_profile::GlobalProfilesConfig>(s.clone()).ok()
            })
            .unwrap_or_default()
    }

    /// Atomically save Profile content with optimistic locking on `expected_revision`.
    /// Built-in and auto-detected Profiles are read-only.
    pub fn save(&self, id: &str, expected_revision: u64, content: &str) -> Result<u64, StoreError> {
        let found = {
            let entries = self.entries.read().unwrap();
            entries.get(id).map(|e| {
                let themes = entries
                    .values()
                    .filter(|x| {
                        x.value.as_ref().and_then(|v| dotterm_profile::kind_of(v))
                            == Some(dotterm_profile::ProfileKind::Theme)
                    })
                    .map(|x| x.id.clone())
                    .collect::<std::collections::HashSet<_>>();
                (e.clone(), themes)
            })
        };
        let Some((e, known_themes)) = found else {
            if self.auto_entries().contains_key(id) {
                return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
            }
            return Err(StoreError::NotFound { id: id.to_string() });
        };
        let (path, old_revision, scope, old_hash) =
            (e.path.clone(), e.revision, e.scope, e.content_hash.clone());
        if scope == ProfileScope::Builtin || scope == ProfileScope::Auto {
            return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
        }
        if old_revision != expected_revision {
            return Err(StoreError::RevisionConflict {
                id: id.to_string(),
                expected_revision,
                current_revision: old_revision,
            });
        }
        let hash = content_hash(content);
        if hash == old_hash {
            return Ok(old_revision);
        }
        atomic_write(&path, content)?;
        let meta = fs::metadata(&path)?;
        let format = format_from_path(&path);
        let new_ctx = dotterm_profile::SemanticContext {
            known_themes: Some(&known_themes),
            ..Default::default()
        };
        let (value, diagnostics) = match dotterm_profile::parse::parse(content, format, &path.to_string_lossy()) {
            Ok(parsed) => {
                let (_, diags) = validate_value(&parsed.value, &parsed.spans, &path.to_string_lossy(), &new_ctx);
                (Some(parsed.value), diags)
            }
            Err(diags) => (None, diags),
        };
        let new_revision = old_revision.saturating_add(1);
        let entry = ProfileEntry {
            id: id.to_string(),
            path: path.clone(),
            format,
            scope,
            content: content.to_string(),
            content_hash: hash,
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            revision: new_revision,
            diagnostics,
            value,
        };
        self.entries.write().unwrap().insert(id.to_string(), entry);
        tracing::info!(id = %id, revision = new_revision, scope = ?scope, "Profile saved");
        Ok(new_revision)
    }

    /// Atomically create a brand-new user Profile file. Never overwrites an
    /// existing user Profile; a built-in or auto-detected id may be materialised
    /// as a user override (matching the existing user-overrides-builtin/auto
    /// resolution rules, e.g. writing a user `global.yaml`).
    pub fn create(&self, id: &str, content: &str) -> Result<u64, StoreError> {
        if !is_valid_new_profile_id(id) {
            return Err(StoreError::Invalid(format!(
                "invalid Profile id '{id}': expected ASCII letters/digits plus '-'/'_', starting with a letter or digit"
            )));
        }
        let existing_user = self
            .entries
            .read()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.scope == ProfileScope::User);
        if existing_user {
            return Err(StoreError::AlreadyExists { id: id.to_string() });
        }
        let user_dir = self
            .directories()
            .iter()
            .find(|(_, scope)| *scope == ProfileScope::User)
            .map(|(path, _)| path.clone())
            .ok_or_else(|| StoreError::Invalid("no writable user Profile directory configured".into()))?;
        fs::create_dir_all(&user_dir)?;
        let path = user_dir.join(format!("{id}.yaml"));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        let meta = fs::metadata(&path)?;
        let format = format_from_path(&path);
        let themes = self
            .entries
            .read()
            .unwrap()
            .values()
            .filter(|e| {
                e.value.as_ref().and_then(|v| dotterm_profile::kind_of(v))
                    == Some(dotterm_profile::ProfileKind::Theme)
            })
            .map(|e| e.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let new_ctx = dotterm_profile::SemanticContext {
            known_themes: Some(&themes),
            ..Default::default()
        };
        let (value, diagnostics) = match dotterm_profile::parse::parse(content, format, &path.to_string_lossy()) {
            Ok(parsed) => {
                let (_, diags) = validate_value(
                    &parsed.value,
                    &parsed.spans,
                    &path.to_string_lossy(),
                    &new_ctx,
                );
                (Some(parsed.value), diags)
            }
            Err(diags) => (None, diags),
        };
        let hash = content_hash(content);
        let entry = ProfileEntry {
            id: id.to_string(),
            path: path.clone(),
            format,
            scope: ProfileScope::User,
            content: content.to_string(),
            content_hash: hash,
            mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            revision: 1,
            diagnostics,
            value,
        };
        self.entries.write().unwrap().insert(id.to_string(), entry);
        tracing::info!(id = %id, revision = 1, "Profile created");
        Ok(1)
    }

    /// Delete a user Profile file. Built-in and auto-detected Profiles are
    /// read-only and can never be deleted.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        let found = {
            let entries = self.entries.read().unwrap();
            entries.get(id).cloned()
        };
        let Some(entry) = found else {
            if self.auto_entries().contains_key(id) {
                return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
            }
            return Err(StoreError::NotFound { id: id.to_string() });
        };
        if entry.scope != ProfileScope::User {
            return Err(StoreError::BuiltinReadOnly { id: id.to_string() });
        }
        match fs::remove_file(&entry.path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(StoreError::Io(err)),
        }
        self.entries.write().unwrap().remove(id);
        tracing::info!(id = %id, "Profile deleted");
        Ok(())
    }

    /// Compute the SHA-256 hex content hash of a string.
    pub fn hash_content(content: &str) -> String {
        content_hash(content)
    }
}

fn is_valid_new_profile_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    id.len() <= 128
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Write to a sibling temp file, fsync, then atomically rename into place.
pub fn atomic_write(path: &Path, content: &str) -> Result<(), StoreError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(content.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| io::Error::other(format!("atomic rename failed: {e}")))?;
    Ok(())
}

/// SHA-256 hex digest of file content.
pub fn content_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

/// Guard keeping the notify watcher alive.
pub struct WatcherHandle {
    _watcher: notify::RecommendedWatcher,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// User Profile directory (`<data-root>/profiles`), used by imports and the
/// GUI "open profiles folder" action (docs/09 §4).
pub fn user_profiles_dir() -> Option<PathBuf> {
    Some(dotterm_paths::profiles_dir())
}

/// Ids of built-in Profiles (imported user Profiles must not shadow them).
pub fn builtin_profile_ids() -> Vec<String> {
    BUILTIN_PROFILES
        .iter()
        .filter_map(|(filename, content)| {
            let format = format_from_path(Path::new(filename));
            dotterm_profile::parse::parse(content, format, filename).ok().and_then(|parsed| {
                parsed
                    .value
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
        })
        .collect()
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), StoreError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n == ".git" || n.starts_with('.'))
                .unwrap_or(false)
            {
                continue;
            }
            collect_files(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn is_allowed_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') || name.ends_with('~') || name.ends_with(".tmp") || name.ends_with(".bak") {
        return false;
    }
    if path.components().any(|c| c.as_os_str() == ".git") {
        return false;
    }
    // Only explicit `.yaml` / `.yml` files are Profile documents (YAML-only);
    // `format_from_path` defaults unknown extensions to YAML, so match the
    // extension directly here to avoid loading unrelated files (e.g. `.toml`).
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    matches!(ext.as_str(), "yaml" | "yml")
}

fn v_bool(value: Option<&serde_json::Value>, key: &str) -> bool {
    value.and_then(|v| v.get(key)).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Convenience helper: parse a `Profile` typed model from an entry's value.
pub fn entry_profile(entry: &ProfileEntry) -> Option<Profile> {
    entry.value.as_ref().and_then(|v| dotterm_profile::from_value(v.clone()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "pt-store-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn discovery_priority_ignore_rules_and_size_limit() {
        let base = temp_dir();
        let user = base.join("user");
        let project = base.join("project");
        fs::create_dir_all(user.join(".git")).unwrap();
        fs::create_dir_all(&project).unwrap();

        let base_profile = "schema_version: 1\nid: shared\nkind: terminal\nname: FromUser\n";
        fs::write(user.join("shared.yaml"), base_profile).unwrap();
        fs::write(project.join("shared.yaml"), "schema_version: 1\nid: shared\nkind: terminal\nname: FromProject\n").unwrap();
        fs::write(user.join(".git").join("ignored.yaml"), "schema_version: 1\nid: git-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.tmp"), "schema_version: 1\nid: tmp-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.bak"), "schema_version: 1\nid: bak-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join(".hidden.yaml"), "schema_version: 1\nid: hidden-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("huge.yaml"), format!("schema_version: 1\nid: huge\nkind: terminal\ndescription: {}\n", "x".repeat(1_100_000))).unwrap();

        let store = ProfileStore::with_dirs(vec![
            (user.clone(), ProfileScope::User),
            (project.clone(), ProfileScope::Project),
        ]);
        let doc = store.read_document("shared").unwrap();
        assert!(doc.content.contains("FromProject"));
        assert_eq!(doc.revision, 1);
        assert!(store.read_document("git-ignored").is_err());
        assert!(store.read_document("tmp-ignored").is_err());
        assert!(store.read_document("bak-ignored").is_err());
        assert!(store.read_document("hidden-ignored").is_err());
        assert!(store.read_document("huge").is_err());
        assert!(store.list_summaries().iter().any(|s| s.id == "global"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn atomic_save_and_optimistic_lock_conflict() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.yaml");
        let v1 = "schema_version: 1\nid: demo\nkind: terminal\nname: V1\n";
        fs::write(&path, v1).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("demo").unwrap().revision, 1);

        let v2 = "schema_version: 1\nid: demo\nkind: terminal\nname: V2\n";
        let rev2 = store.save("demo", 1, v2).unwrap();
        assert_eq!(rev2, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), v2);
        assert_eq!(ProfileStore::hash_content(v2), store.entry("demo").unwrap().content_hash);
        assert_eq!(ProfileStore::hash_content(v2).len(), 64);

        // External edit bumps disk content but store still has revision 2 until reload.
        let external = "schema_version: 1\nid: demo\nkind: terminal\nname: External\n";
        fs::write(&path, external).unwrap();
        let changes = store.reload().unwrap();
        assert!(changes.iter().any(|c| c.id == "demo" && c.revision == 3));

        let conflict = store.save("demo", 2, "schema_version: 1\nid: demo\nkind: terminal\nname: Mine\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 2, current_revision: 3, .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), external, "conflict must not overwrite newer disk content");

        // Saving with correct revision succeeds.
        let v4 = "schema_version: 1\nid: demo\nkind: terminal\nname: V4\n";
        assert_eq!(store.save("demo", 3, v4).unwrap(), 4);
        assert_eq!(fs::read_to_string(&path).unwrap(), v4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_write_failure_keeps_original_intact() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("orig.yaml");
        let original = "schema_version: 1\nid: orig\nkind: terminal\n";
        fs::write(&path, original).unwrap();
        // Parent is a regular file: directory creation fails before any replacement.
        let bad_target = path.join("target.yaml");
        assert!(atomic_write(&bad_target, "broken").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_inherits_builtin_and_user_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [local-default]\nname: Custom Local\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["local-default", "child"]);
        assert_eq!(resolved.profile.display_name(), "Custom Local");
        assert!(matches!(
            resolved.profile.connection,
            Some(dotterm_profile::ConnectionConfig::Local { .. })
        ));
        let _ = fs::remove_dir_all(dir);
    }

    const YAML_BASE: &str = r#"schema_version: 1
id: base-yaml
kind: terminal
name: Base YAML
connection:
  type: ssh
  host: example.com
  port: 22
  username: deploy
  auth:
    method: private_key
    private_key: ~/.ssh/id_ed25519
terminal:
  cwd: ~/projects/base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail -f app.log
"#;

    #[test]
    fn yaml_profile_is_discovered_validated_and_saved() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let yaml_path = dir.join("dev-server.yaml");
        fs::write(&yaml_path, YAML_BASE).unwrap();
        // `.yml` is also discovered.
        fs::write(
            dir.join("short.yml"),
            "schema_version: 1\nid: short-yml\nkind: terminal\n",
        )
        .unwrap();
        // Non-profile files (including legacy .toml) must be ignored even if
        // their content looks like a Profile.
        fs::write(
            dir.join("notes.txt"),
            "schema_version: 1\nid: notes\nkind: terminal\n",
        )
        .unwrap();
        fs::write(
            dir.join("legacy.toml"),
            "schema_version = 1\nid = \"toml-ignored\"\nkind = \"terminal\"\n",
        )
        .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let entry = store.entry("base-yaml").expect("yaml profile discovered");
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.scope, ProfileScope::User);
        assert!(entry.diagnostics.is_empty(), "{:?}", entry.diagnostics);
        assert!(store.entry("short-yml").is_some(), ".yml files are Profiles");
        assert!(store.entry("notes").is_none(), ".txt files are not Profiles");
        assert!(store.entry("toml-ignored").is_none(), ".toml files are not Profiles");

        let doc = store.read_document("base-yaml").unwrap();
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.path.ends_with("dev-server.yaml"));
        assert!(store.diagnostics("base-yaml").unwrap().is_empty());

        // Summary reflects kind/name from the typed YAML document.
        let summary = store
            .list_summaries()
            .into_iter()
            .find(|s| s.id == "base-yaml")
            .expect("summary");
        assert_eq!(summary.kind, "terminal");
        assert_eq!(summary.name, "Base YAML");
        assert_eq!(summary.diagnostic_error_count, 0);

        // Resolved typed model keeps YAML values.
        let resolved = store.resolve("base-yaml").unwrap();
        match resolved.profile.connection.unwrap() {
            dotterm_profile::ConnectionConfig::Ssh { host, auth, .. } => {
                assert_eq!(host, "example.com");
                assert_eq!(auth.unwrap().method, dotterm_profile::AuthMethod::PrivateKey);
            }
            other => panic!("unexpected connection: {other:?}"),
        }
        let term = resolved.profile.terminal.unwrap();
        assert_eq!(term.scrollback_lines, 2000);
        assert_eq!(resolved.profile.quick_commands.len(), 1);

        // Atomic save bumps the revision and re-parses.
        let updated = YAML_BASE.replace("Base YAML", "Saved YAML").replace("2000", "4000");
        let rev = store.save("base-yaml", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);
        assert_eq!(store.entry("base-yaml").unwrap().format, Format::Yaml);
        assert_eq!(
            store.entry("base-yaml").unwrap().value.as_ref().unwrap()["terminal"]["scrollback_lines"],
            4000
        );
        assert_eq!(store.resolve("base-yaml").unwrap().profile.display_name(), "Saved YAML");

        // Stale revision is rejected without touching disk.
        let conflict = store.save("base-yaml", 1, "schema_version: 1\nid: base-yaml\nkind: terminal\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 1, current_revision: 2, .. })));
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_diagnostics_point_to_yaml_lines() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("broken.yaml"),
            "schema_version: 1\nid: broken\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 70000\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert!(store.entry("broken").is_some(), "invalid profile is still listed");
        let diags = store.diagnostics("broken").unwrap();
        let port = diags.iter().find(|d| d.pointer == "/connection/port").expect("port diag");
        assert_eq!(port.file, dir.join("broken.yaml").to_string_lossy());
        assert_eq!(port.start_line, 8);
        assert_eq!(port.start_column, 9);
        assert!(port.code == "profile.schema.port_range" || port.code == "profile.schema.invalid_value");

        // Syntax errors in YAML are reported as L1 diagnostics with a range.
        let dir2 = temp_dir();
        fs::create_dir_all(&dir2).unwrap();
        fs::write(dir2.join("syntax.yaml"), "id: bad\nconnection: [\nport: 1\n").unwrap();
        let store2 = ProfileStore::with_dirs(vec![(dir2.clone(), ProfileScope::User)]);
        // Unparseable file has no id -> not listed, but reload succeeds.
        assert!(store2.list_summaries().iter().all(|s| s.id != "bad"));
        let _ = fs::remove_dir_all(dir2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_extends_yaml_profile_across_files() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.yaml"), YAML_BASE).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-yaml]\nname: Child YAML\nterminal:\n  scrollback_lines: 500\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["base-yaml", "child"]);
        let p = resolved.profile;
        assert_eq!(p.display_name(), "Child YAML");
        let term = p.terminal.unwrap();
        assert_eq!(term.cwd.as_deref(), Some("~/projects/base"));
        assert_eq!(term.scrollback_lines, 500);
        assert_eq!(p.quick_commands.len(), 1);
        assert!(matches!(p.connection, Some(dotterm_profile::ConnectionConfig::Ssh { .. })));
        // Field origins point back to the file that defined them.
        assert!(resolved.sources.get("/connection/host").unwrap().ends_with("base.yaml"));
        assert!(resolved
            .sources
            .get("/terminal/scrollback_lines")
            .unwrap()
            .ends_with("child.yaml"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_hot_reload_via_watcher() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]));
        let (tx, rx) = mpsc::channel();
        let _watcher = store.clone().watch(tx).expect("watcher");

        // Create a new YAML Profile on disk after the watcher started.
        let path = dir.join("hot.yaml");
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V1\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| c.iter().any(|x| x.id == "hot"))
            .expect("watcher reports new YAML profile");
        let first = changes.iter().find(|c| c.id == "hot").unwrap().clone();
        assert_eq!(first.revision, 1);

        // Modify it: revision increments and content is re-parsed.
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V2\nterminal:\n  scrollback_lines: 1234\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| {
            c.iter().any(|x| x.id == "hot" && x.revision == 2)
        })
        .expect("watcher reports YAML modification");
        assert!(changes.iter().any(|c| c.id == "hot" && c.revision == 2));
        let entry = store.entry("hot").unwrap();
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.revision, 2);
        assert_eq!(
            entries_name(&entry),
            "Hot V2".to_string(),
            "reloaded content must reflect the edited YAML"
        );
        assert_eq!(store.resolve("hot").unwrap().profile.terminal.unwrap().scrollback_lines, 1234);
        let _ = fs::remove_dir_all(dir);
    }

    fn entries_name(entry: &ProfileEntry) -> String {
        entry.value.as_ref().and_then(|v| v.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }

    #[test]
    fn registry_aware_diagnostics_cover_missing_extends_and_cycles() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ok-child.yaml"),
            "schema_version: 1\nid: ok-child\nkind: terminal\nextends: [local-default]\nname: OK\n",
        )
        .unwrap();
        fs::write(
            dir.join("missing-child.yaml"),
            "schema_version: 1\nid: missing-child\nkind: terminal\nextends: [no-such-base]\n",
        )
        .unwrap();
        fs::write(
            dir.join("a.yaml"),
            "schema_version: 1\nid: a\nkind: terminal\nextends: [b]\n",
        )
        .unwrap();
        fs::write(
            dir.join("b.yaml"),
            "schema_version: 1\nid: b\nkind: terminal\nextends: [a]\n",
        )
        .unwrap();
        // Same-scope duplicate id (two files in one directory).
        fs::write(dir.join("dup1.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: First\n")
            .unwrap();
        fs::write(dir.join("dup2.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: Second\n")
            .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        // Valid built-in extends target resolves without diagnostics.
        assert!(store.diagnostics("ok-child").unwrap().is_empty());
        // Missing target is reported and points at the extends entry.
        let missing = store.diagnostics("missing-child").unwrap();
        assert!(
            missing.iter().any(|d| d.code == "profile.semantic.extends_missing"
                && d.pointer.starts_with("/extends")),
            "missing extends diagnostics: {missing:?}"
        );
        // Cycle is reported on both members.
        for id in ["a", "b"] {
            let diags = store.diagnostics(id).unwrap();
            assert!(
                diags.iter().any(|d| d.code == "profile.semantic.extends_cycle"),
                "{id} cycle diagnostics: {diags:?}"
            );
            // Resolution fails cleanly rather than panicking.
            assert!(store.resolve(id).is_err());
        }
        // Duplicate id within the same scope is flagged; higher-priority winner stays listed.
        let dup_diags = store.diagnostics("dup").unwrap();
        assert!(
            dup_diags.iter().any(|d| d.code == "profile.semantic.duplicate_id"),
            "duplicate diagnostics: {dup_diags:?}"
        );
        assert_eq!(store.resolve("dup").unwrap().profile.display_name(), "Second");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn inherited_semantic_error_is_attributed_to_defining_file_and_line() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        // Base YAML: ssh port 0 on line 8 (schema-valid u16, L3 semantic error).
        let base_path = dir.join("base-bad.yaml");
        fs::write(
            &base_path,
            "schema_version: 1\nid: base-bad\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 0\n",
        )
        .unwrap();
        let child_path = dir.join("child.yaml");
        fs::write(
            &child_path,
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-bad]\nname: Child\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let base_diags = store.diagnostics("base-bad").unwrap();
        assert!(base_diags.iter().any(|d| d.code == "profile.semantic.port_range"));
        let child_diags = store.diagnostics("child").unwrap();
        let inherited = child_diags
            .iter()
            .find(|d| d.code == "profile.semantic.port_range")
            .expect("child validate must surface inherited error");
        assert_eq!(inherited.file, base_path.to_string_lossy());
        assert_eq!(inherited.pointer, "/connection/port");
        assert_eq!(inherited.start_line, 8);
        assert!(inherited.start_column > 1);
        // The child's own file is only the origin for its own fields.
        let resolved = store.resolve("child").unwrap();
        assert_eq!(
            resolved.origin_of("/connection/port"),
            Some(base_path.to_string_lossy().as_ref())
        );
        assert_eq!(
            resolved.origin_of("/name"),
            Some(child_path.to_string_lossy().as_ref())
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_level_yaml_extends_tracks_winning_sources() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("base.yaml"),
            r#"schema_version: 1
id: base-ml
kind: terminal
name: Base
terminal:
  cwd: /base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail base.log
"#,
        )
        .unwrap();
        fs::write(
            dir.join("mid.yaml"),
            r#"schema_version: 1
id: mid-ml
kind: terminal
extends: [base-ml]
name: Mid
terminal:
  cwd: /mid
quick_commands:
  - id: logs
    command: tail mid.log
  - id: deploy
    command: ./deploy-mid.sh
"#,
        )
        .unwrap();
        fs::write(
            dir.join("child.yaml"),
            r#"schema_version: 1
id: child-ml
kind: terminal
extends: [mid-ml]
name: Child
quick_commands:
  - id: logs
    command: tail child.log
"#,
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child-ml").unwrap();
        assert_eq!(resolved.chain, vec!["base-ml", "mid-ml", "child-ml"]);
        let p = &resolved.profile;
        assert_eq!(p.display_name(), "Child");
        let term = p.terminal.as_ref().unwrap();
        assert_eq!(term.cwd.as_deref(), Some("/mid"));
        assert_eq!(term.scrollback_lines, 2000);
        let ids: Vec<&str> = p.quick_commands.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, vec!["logs", "deploy"]);
        assert_eq!(p.quick_commands[0].command, "tail child.log");
        assert_eq!(p.quick_commands[1].command, "./deploy-mid.sh");
        // Sources for winning values (multi-level YAML by-id merge).
        let base_file = dir.join("base.yaml").to_string_lossy().into_owned();
        let mid_file = dir.join("mid.yaml").to_string_lossy().into_owned();
        let child_file = dir.join("child.yaml").to_string_lossy().into_owned();
        assert_eq!(resolved.sources.get("/terminal/cwd").cloned(), Some(mid_file.clone()));
        assert_eq!(
            resolved.sources.get("/terminal/scrollback_lines").cloned(),
            Some(base_file.clone())
        );
        assert_eq!(resolved.sources.get("/name").cloned(), Some(child_file.clone()));
        assert_eq!(
            resolved.sources.get("/quick_commands/0/command").cloned(),
            Some(child_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/command").cloned(),
            Some(mid_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/id").cloned(),
            Some(store.resolve("mid-ml").unwrap().sources["/quick_commands/1/id"].clone())
        );
        assert!(store.diagnostics("child-ml").unwrap().is_empty());
        // Builtin helper exposes the built-in ids for import conflict checks.
        let builtins = builtin_profile_ids();
        assert!(builtins.contains(&"global".to_string()));
        assert!(builtins.contains(&"local-default".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_icons_load_only_safe_svgs_from_profile_icons_dir() {
        let dir = temp_dir();
        let icons = dir.join("icons");
        fs::create_dir_all(&icons).unwrap();
        let safe = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z" fill="none" stroke="black"/></svg>"#;
        fs::write(icons.join("logo.svg"), safe).unwrap();
        fs::write(icons.join("script.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#).unwrap();
        fs::write(icons.join("handler.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" onload = "x()"><path d="M0 0"/></svg>"#).unwrap();
        fs::write(icons.join("external.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///c:/secret.png"/></svg>"#).unwrap();
        fs::write(icons.join("huge.svg"), format!("<svg>{}</svg>", "x".repeat(70 * 1024))).unwrap();
        // A sibling outside `icons/` must never be reachable through the name.
        fs::write(dir.join("outside.svg"), safe).unwrap();

        for (id, icon) in [
            ("custom-ok", "custom:logo"),
            ("custom-missing", "custom:missing"),
            ("custom-traversal", "custom:../outside"),
            ("custom-script", "custom:script"),
            ("custom-handler", "custom:handler"),
            ("custom-external", "custom:external"),
            ("custom-huge", "custom:huge"),
            ("semantic", "ubuntu"),
        ] {
            fs::write(
                dir.join(format!("{id}.yaml")),
                format!("schema_version: 1\nid: {id}\nkind: terminal\nicon: {icon}\n"),
            )
            .unwrap();
        }
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);

        assert_eq!(store.read_document("custom-ok").unwrap().icon_svg.as_deref(), Some(safe));
        for rejected in [
            "custom-missing",
            "custom-traversal",
            "custom-script",
            "custom-handler",
            "custom-external",
            "custom-huge",
            "semantic",
        ] {
            assert!(
                store.read_document(rejected).unwrap().icon_svg.is_none(),
                "expected no icon_svg for {rejected}"
            );
        }

        // Direct safety checks.
        assert!(is_safe_svg(safe));
        assert!(!is_safe_svg("<script>alert(1)</script>"));
        assert!(!is_safe_svg(r#"<svg><a xlink:href="https://evil">x</a></svg>"#));
        assert!(!is_safe_svg(r#"<svg><style>body{}</style></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path style="fill:red"/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><!DOCTYPE svg><path/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path fill="url(#x)"/></svg>"#));
        assert!(!is_safe_svg("<svg><path/></svg><svg></svg>"));
        assert!(is_valid_custom_icon_name("logo-1_a"));
        assert!(!is_valid_custom_icon_name(""));
        assert!(!is_valid_custom_icon_name("../evil"));
        assert!(!is_valid_custom_icon_name("a/b"));
        assert!(!is_valid_custom_icon_name(&"x".repeat(65)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn builtin_templates_are_commented_and_validate() {
        for (filename, content) in BUILTIN_PROFILES {
            assert!(
                content.contains("# ============================================================================"),
                "builtin {filename} must have a man-style header"
            );
            assert!(content.contains("# 用途"), "builtin {filename} missing purpose section");
            assert!(
                content.contains("# 最小必填") || content.contains("# 最小必填："),
                "builtin {filename} missing minimal-required section"
            );
            assert!(content.contains("# 文档："), "builtin {filename} missing docs link");
            let parsed = dotterm_profile::parse::parse(content, Format::Yaml, filename)
                .unwrap_or_else(|e| panic!("builtin {filename} failed to parse: {e:?}"));
            let (_, diagnostics) = validate_value(
                &parsed.value,
                &parsed.spans,
                filename,
                &dotterm_profile::SemanticContext::default(),
            );
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .collect();
            assert!(
                errors.is_empty(),
                "builtin {filename} has validation errors: {errors:?}"
            );
        }
    }

    #[test]
    fn save_preserves_comments_and_formatting_verbatim() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commented.yaml");
        let original = "# ============================================================================\n# man header comment\n# ============================================================================\nschema_version: 1\nid: commented\nkind: terminal\nname: Before # inline comment\n# section comment\nconnection:\n  type: local # connection comment\n  shell:\n    preset: auto\n";
        fs::write(&path, original).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("commented").unwrap().revision, 1);
        let updated = original.replace("name: Before", "name: After");
        let rev = store.save("commented", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
        assert_eq!(store.read_document("commented").unwrap().content, updated);
        // Comments are still there in the stored document.
        let content = store.read_document("commented").unwrap().content;
        for comment in [
            "# man header comment",
            "# section comment",
            "# inline comment",
            "# connection comment",
        ] {
            assert!(content.contains(comment), "missing {comment} in saved content");
        }
        let _ = fs::remove_dir_all(dir);
    }

    fn fake_auto_ssh(id: &str, name: &str) -> dotterm_profile_detect::AutoProfile {
        let content = format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nname: \"{name}\"\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: accept-new\n"
        );
        dotterm_profile_detect::AutoProfile {
            id: id.to_string(),
            name: name.to_string(),
            origin: dotterm_profile_detect::AutoOrigin::SshConfig,
            content,
        }
    }

    fn store_with_auto(
        dir: &Path,
        profiles: Vec<dotterm_profile_detect::AutoProfile>,
    ) -> ProfileStore {
        ProfileStore::with_dirs(vec![(dir.to_path_buf(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || profiles.clone()),
        )
    }

    #[test]
    fn auto_profiles_are_listed_read_resolved_and_read_only() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "dev (dev@example.com)")]);

        let summaries = store.list_summaries();
        let auto = summaries.iter().find(|s| s.id == "auto-ssh-dev").expect("auto profile listed");
        assert!(auto.auto);
        assert_eq!(auto.name, "dev (dev@example.com)");
        assert_eq!(auto.kind, "terminal");
        assert!(summaries.iter().any(|s| s.id == "global" && !s.auto));
        assert!(summaries.iter().any(|s| s.id == "local-default" && !s.auto));

        let entry = store.entry("auto-ssh-dev").unwrap();
        assert_eq!(entry.scope, ProfileScope::Auto);
        assert_eq!(entry.revision, 1);

        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert_eq!(doc.path, "auto://auto-ssh-dev");
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.content.contains("host: example.com"));
        assert!(store.diagnostics("auto-ssh-dev").unwrap().is_empty());

        let resolved = store.resolve("auto-ssh-dev").unwrap();
        assert_eq!(resolved.profile.id, "auto-ssh-dev");
        match resolved.profile.connection {
            Some(dotterm_profile::ConnectionConfig::Ssh { host, username, .. }) => {
                assert_eq!(host, "example.com");
                assert_eq!(username.as_deref(), Some("dev"));
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // Editing an auto-detected Profile is rejected as read-only.
        let err = store.save("auto-ssh-dev", 1, &fake_auto_ssh("auto-ssh-dev", "x").content).unwrap_err();
        assert!(matches!(err, StoreError::BuiltinReadOnly { ref id } if id == "auto-ssh-dev"));
        assert!(err.to_string().contains("read-only"));
        assert!(!builtin_profile_ids().contains(&"auto-ssh-dev".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn explicit_user_profile_with_same_id_overrides_auto_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let user_yaml = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override\nconnection:\n  type: ssh\n  host: user.example.com\n  auth:\n    method: agent\n";
        fs::write(dir.join("auto-ssh-dev.yaml"), user_yaml).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "Auto Name")]);

        let matching: Vec<_> = store.list_summaries().into_iter().filter(|s| s.id == "auto-ssh-dev").collect();
        assert_eq!(matching.len(), 1, "auto entry must be hidden by the user Profile");
        assert!(!matching[0].auto);
        assert_eq!(matching[0].name, "User Override");
        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert!(doc.path.ends_with("auto-ssh-dev.yaml"));
        assert!(doc.content.contains("user.example.com"));
        assert_eq!(store.entry("auto-ssh-dev").unwrap().scope, ProfileScope::User);

        let v2 = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override v2\n";
        assert_eq!(store.save("auto-ssh-dev", 1, v2).unwrap(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_detector_results_are_cached_until_invalidated() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                vec![fake_auto_ssh("auto-ssh-cached", "Cached")]
            }),
        );
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert!(store.read_document("auto-ssh-cached").is_ok());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        store.invalidate_auto_cache();
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_or_duplicate_auto_profiles_are_skipped_silently() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let bad = dotterm_profile_detect::AutoProfile {
            id: "auto-bad".into(),
            name: "Bad".into(),
            origin: dotterm_profile_detect::AutoOrigin::Shell,
            content: "not: [valid yaml".into(),
        };
        let invalid_schema = dotterm_profile_detect::AutoProfile {
            id: "auto-invalid-schema".into(),
            name: "Invalid".into(),
            origin: dotterm_profile_detect::AutoOrigin::Shell,
            content: "schema_version: 1\nid: auto-invalid-schema\nkind: terminal\nconnection:\n  type: ssh\n".into(),
        };
        let store = store_with_auto(
            &dir,
            vec![
                bad,
                invalid_schema,
                fake_auto_ssh("auto-ssh-dup", "First"),
                fake_auto_ssh("auto-ssh-dup", "Second"),
                fake_auto_ssh("auto-ssh-ok", "OK"),
            ],
        );
        let summaries = store.list_summaries();
        assert!(!summaries.iter().any(|s| s.id == "auto-bad"));
        assert!(!summaries.iter().any(|s| s.id == "auto-invalid-schema"));
        let dup: Vec<_> = summaries.iter().filter(|s| s.id == "auto-ssh-dup").collect();
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].name, "First");
        assert!(summaries.iter().any(|s| s.id == "auto-ssh-ok"));
        assert!(store.read_document("auto-bad").is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_profile_resolves_directly_and_unknown_save_is_not_found() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-base", "Base")]);
        let resolved = store.resolve("auto-ssh-base").unwrap();
        assert_eq!(resolved.chain, vec!["auto-ssh-base"]);
        assert_eq!(resolved.profile.display_name(), "Base");
        match resolved.profile.connection {
            Some(dotterm_profile::ConnectionConfig::Ssh { host, .. }) => assert_eq!(host, "example.com"),
            other => panic!("unexpected connection: {other:?}"),
        }
        assert!(matches!(store.save("no-such-id", 0, "x"), Err(StoreError::NotFound { .. })));
        let _ = fs::remove_dir_all(dir);
    }

    fn recv_until(
        rx: &mpsc::Receiver<Vec<WatchChange>>,
        timeout: Duration,
        mut pred: impl FnMut(&[WatchChange]) -> bool,
    ) -> Option<Vec<WatchChange>> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.checked_duration_since(std::time::Instant::now())?;
            match rx.recv_timeout(remaining) {
                Ok(changes) if pred(&changes) => return Some(changes),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }
}
