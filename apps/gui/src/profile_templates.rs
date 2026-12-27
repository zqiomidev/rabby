//! YAML templates for creating new Dotterm configuration files (config files).

pub fn validate_profile_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Built-in connection templates offered by the GUI connection selector.
/// Each entry is `(kind, label, icon)`; selecting one creates a user Profile draft.
pub const CONNECTION_TEMPLATES: &[(&str, &str, &str)] = &[
    ("local", "Local", "›_"),
    ("ssh", "SSH", "↔"),
    ("wsl", "WSL", "▣"),
    ("telnet", "Telnet", "⊕"),
    ("serial", "Serial", "⌁"),
];

/// Localized connection templates for rendering (docs/11-i18n.md).
pub fn connection_templates_localized() -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("local", crate::i18n::t("common.local_terminal"), "›_"),
        ("ssh", "SSH".to_string(), "↔"),
        ("wsl", "WSL".to_string(), "▣"),
        ("telnet", "Telnet".to_string(), "⊕"),
        ("serial", crate::i18n::t("common.serial"), "⌁"),
    ]
}

/// Default YAML template for a brand-new terminal Profile (local shell).
pub fn new_profile_template(id: &str) -> String {
    new_connection_template(id, "local")
}

/// Shared man-style tail for generated terminal Profiles (sections every
/// terminal Profile supports, with commented optional blocks).
const PROFILE_COMMON_TAIL: &str = r#"
# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
  # 终端编码（默认 utf-8）
  encoding: utf-8
  # 其他常用项（均有默认值）：local_echo: false、line_ending: auto、
  # cursor_shape: block（block | beam | underline）、cursor_blink: true、
  # bracketed_paste: true、mouse_reporting: auto（auto | always | never）、
  # bell: visual（visual | audible | none）、copy_on_select: false

# ---------------------------------------------------------------------------
# appearance：本 Profile 的外观覆盖（可选；未写字段继承全局 global.yaml）
# ---------------------------------------------------------------------------
# appearance:
#   theme: graphite-dark        # 引用 kind: theme 的 Profile id
#   font_family: JetBrains Mono
#   font_size: 13
#   line_height: 1.25
#   opacity: 1.0                # 0.5–1.0；文字与选区保持不透明
#   padding: 12                 # 0–64 逻辑像素

# ---------------------------------------------------------------------------
# quick_commands：底部命令栏快速命令（可选；参数值按目标 Shell 语法转义）
# ---------------------------------------------------------------------------
# quick_commands:
#   - id: deploy
#     name: 部署服务
#     command: ./deploy.sh ${environment}
#     parameters:
#       - name: environment
#         description: 目标环境
#         required: true
#         choices: [staging, production]
#     confirm: true             # 仅防误触，不是安全边界
#     target: active            # active | all-splits | ask
#     # shortcut: Ctrl+Alt+D

# ---------------------------------------------------------------------------
# runtime：断线重连 / 会话恢复 / 会话日志（可选；默认关闭）
# ---------------------------------------------------------------------------
# runtime:
#   # 自动传输重连（仅 SSH / Serial / Telnet 生效；本地 PTY 与 WSL 无此概念）
#   reconnect:
#     enabled: false
#     max_retries: 5
#     initial_backoff_ms: 1000
#     max_backoff_ms: 30000
#   # 会话恢复（Core 使用 data/state/runtime-state.json；启动需 --restore-sessions）
#   restore:
#     enabled: false
#     include_scrollback: false  # 仅优雅退出时保存纯文本滚动内容，上限 16 MiB
#     max_scrollback_mb: 16
#   # 会话日志（可能包含敏感输出；默认关闭，开启时不要在输入中暴露密码）
#   logging:
#     output: false
#     format: text              # raw | text | jsonl
"#;

/// YAML skeleton for a new Profile of the given connection type.
///
/// Generated files use man-style comments (purpose, minimal required fields,
/// common examples, security notes, field defaults/choices and doc links) so a
/// fresh Profile is self-documenting; all active fields remain minimal and
/// validate cleanly with `dotterm_profile::validate_text`.
pub fn new_connection_template(id: &str, kind: &str) -> String {
    let head = match kind {
        "ssh" => format!(
            r#"# ============================================================================
# Dotterm Profile — SSH 远程连接（kind: terminal / connection.type: ssh）
# ============================================================================
# 用途：通过 SSH 连接远程主机，支持 agent / 私钥 / 密码 / keyboard-interactive 认证。
# 最小必填：schema_version、id、kind: terminal、connection.type: ssh、connection.host
# 常用示例：
#   - 私钥登录：auth.method: private_key + private_keys: [~/.ssh/id_ed25519]
#   - 密码登录：auth.method: password + password_secret: secret://ssh/{id}/password
#   - 加固主机校验：known_hosts.policy: strict
# 安全提醒：
#   - 密码、私钥口令只能写 secret://<namespace>/<id>/<field>，不要写明文；
#   - 私钥 passphrase 不保存在 Profile 中（仅用 passphrase_secret 引用）；
#   - known_hosts.policy 不允许 insecure；主机密钥变更必须确认。
# 文档：docs/03-profile-spec.md §6.3、docs/05-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: SSH

# ---------------------------------------------------------------------------
# connection：SSH 目标、认证与主机密钥校验
# ---------------------------------------------------------------------------
connection:
  type: ssh
  host: example.com
  # 目标端口（默认 22；范围 1–65535）
  port: 22
  # 登录用户名；省略时由 SSH 客户端决定
  username: user
  # 认证方式：agent（默认示例）| private_key | password | keyboard-interactive
  # 注意：password / keyboard-interactive 使用 password_secret: secret://...
  auth:
    method: agent
    # private_keys:
    #   - ~/.ssh/id_ed25519
    # passphrase_secret: secret://ssh/{id}/passphrase
    # password_secret: secret://ssh/{id}/password
  # 主机密钥策略：strict | accept-new（默认，首次记录、变更拒绝）| ask
  known_hosts:
    policy: accept-new
    # path: ~/.ssh/known_hosts
  # 连接超时（秒，可选）
  # connect_timeout_seconds: 15
  # 保活（可选；默认 interval_seconds: 30、count: 3）
  # keepalive:
  #   interval_seconds: 30
  #   count: 3
  # 跳板机（ProxyJump；引用另一个 SSH Profile，可选）
  # jump_hosts:
  #   - id: bastion
  # 端口转发（可选）：local / remote / dynamic(SOCKS5)
  # forwards:
  #   local:
  #     - bind: 127.0.0.1:8080
  #       destination: 127.0.0.1:3000
  # 远端初始工作目录（可选）与显式环境变量（不要写秘密）
  # cwd: ~
  # env:
  #   TERM: xterm-256color
"#
        ),
        "wsl" => format!(
            r#"# ============================================================================
# Dotterm Profile — WSL 发行版终端（kind: terminal / connection.type: wsl）
# ============================================================================
# 用途：在 Windows 上通过 wsl.exe + ConPTY 打开指定 WSL 发行版终端。
# 最小必填：schema_version、id、kind: terminal、connection.type: wsl
# 常用示例：
#   - 指定发行版：distro: Ubuntu-24.04
#   - 指定用户与 Shell：username: dev + shell.preset: zsh
# 注意：WSL 连接仅 Windows 可用；不参与自动传输重连（可手动重连）。
# 安全提醒：env 会传入 WSL 进程，不要在 Profile 中写密码或 Token 明文。
# 文档：docs/03-profile-spec.md §6.2、docs/05-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: WSL

# ---------------------------------------------------------------------------
# connection：WSL 发行版、用户与 Shell
# ---------------------------------------------------------------------------
connection:
  type: wsl
  # 发行版名称（如 Ubuntu / Ubuntu-24.04；省略时使用默认发行版）
  distro: Ubuntu
  # 登录用户（可选；省略时使用发行版默认用户）
  # username: dev
  shell:
    preset: auto
    # args: []
  # 初始工作目录（可选；默认用户主目录）
  # cwd: ~/projects
  # env:
  #   EDITOR: nvim
"#
        ),
        "telnet" => format!(
            r#"# ============================================================================
# Dotterm Profile — Telnet 连接（kind: terminal / connection.type: telnet）
# ============================================================================
# 用途：连接交换机、串口服务器、开发板等提供 Telnet 的 TCP 服务。
# 最小必填：schema_version、id、kind: terminal、connection.type: telnet、connection.host
# 常用示例：
#   - 本地测试服务：host: 127.0.0.1、port: 2323
#   - 缩短连接等待：connect_timeout_seconds: 5
# 安全提醒：Telnet 为明文协议，仅用于受信本地网络；不要在 Profile 中保存登录密码。
# 文档：docs/03-profile-spec.md §6.5、docs/05-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: Telnet

# ---------------------------------------------------------------------------
# connection：Telnet 目标地址与编码
# ---------------------------------------------------------------------------
connection:
  type: telnet
  host: 127.0.0.1
  # 目标端口（默认 23）
  port: 23
  # 连接超时（秒，可选）
  # connect_timeout_seconds: 10
  # 终端编码（默认 utf-8）
  # encoding: utf-8
"#
        ),
        "serial" => format!(
            r#"# ============================================================================
# Dotterm Profile — 串口连接（kind: terminal / connection.type: serial）
# ============================================================================
# 用途：连接串口设备 / USB 转串口（CH340、FTDI 等）或开发板 Console。
# 最小必填：schema_version、id、kind: terminal、connection.type: serial、
#           connection.device、connection.baud_rate
# 常用示例：
#   - Windows：device: COM3；Linux：device: /dev/ttyUSB0
#   - 常见参数：115200 8N1、无流控；按设备手册调整
# 注意：串口默认 local_echo: false；如设备不回显可在 terminal.local_echo 开启。
# 安全提醒：不要在此写设备口令；串口日志可能包含敏感输出，录制前确认。
# 文档：docs/03-profile-spec.md §6.4、docs/05-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: Serial

# ---------------------------------------------------------------------------
# connection：串口设备与帧格式
# ---------------------------------------------------------------------------
connection:
  type: serial
  # 设备路径（Windows 如 COM3；Linux 如 /dev/ttyUSB0）
  device: COM3
  # 波特率（必填；常用 9600 / 115200）
  baud_rate: 115200
  # 数据位（5–8，默认 8）
  data_bits: 8
  # 校验位：none | odd | even（默认 none）
  parity: none
  # 停止位：one | two（默认 one）
  stop_bits: one
  # 流控：none | software | hardware（默认 none）
  flow_control: none
  # 终端编码（默认 utf-8）
  encoding: utf-8
  # 行结束符：none | lf | crlf | cr（默认 crlf）
  line_ending: crlf
"#
        ),
        _ => format!(
            r#"# ============================================================================
# Dotterm Profile — 本地 Shell（kind: terminal / connection.type: local）
# ============================================================================
# 用途：在本机打开交互式 Shell（PowerShell / pwsh / cmd / Git Bash / bash / zsh / fish）。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 指定 Shell 模板：connection.shell.preset: pwsh（或 git-bash / cmd / bash ...）
#   - 显式可执行文件：connection.shell.program + args
#   - 主题覆盖：appearance.theme: paper-light
# 安全提醒：connection.env 会传给 Shell 子进程，不要在其中写密码/Token 明文；
#           敏感值请使用 secret:// 引用或系统环境变量。
# 文档：docs/03-profile-spec.md §6.1、§7、§8、§9、§10
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: New Config

# ---------------------------------------------------------------------------
# connection：本地连接与 Shell 选择
# ---------------------------------------------------------------------------
connection:
  type: local
  # Shell 模板：auto（默认，系统默认 Shell）| powershell | pwsh | cmd |
  #             bash | zsh | fish | git-bash
  # 也可改用 program + args 显式指定可执行文件与启动参数。
  shell:
    preset: auto
    # args: ["-NoLogo"]
  # 初始工作目录（可选；默认用户主目录）
  # cwd: ~/projects
  # 显式环境变量（可选）；不要在此写密码/Token 等秘密
  # env:
  #   EDITOR: nvim
"#
        ),
    };
    format!("{head}{PROFILE_COMMON_TAIL}")
}
