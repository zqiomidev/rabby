//! Built-in Profile templates (validated YAML, no comments).

/// Built-in Profiles available even without any user config files.
///
/// Every built-in is a plain YAML document containing only active
/// configuration (no comments); generated user YAML follows the same rule.
pub const BUILTIN_PROFILES: &[(&str, &str)] = &[
    (
        "global.yaml",
        r##"schema_version: 1
id: global
kind: global
app:
  locale: zh-CN
  theme: graphite-dark
  density: compact
  close_behavior: exit
  exit_daemon_on_gui_close: true
workspace:
  restore_layout: true
  sftp_sidebar_side: right
logging:
  level: info
"##,
    ),
    (
        "windows-pwsh.yaml",
        r##"schema_version: 1
id: windows-pwsh
kind: terminal
name: PowerShell 7
connection:
  type: local
  shell:
    preset: pwsh
    args: ["-NoLogo"]
"##,
    ),
    (
        "git-bash.yaml",
        r##"schema_version: 1
id: git-bash
kind: terminal
name: Git Bash
connection:
  type: local
  shell:
    preset: git-bash
"##,
    ),
    (
        "local-bash.yaml",
        r##"schema_version: 1
id: local-bash
kind: terminal
name: Bash
connection:
  type: local
  shell:
    preset: bash
"##,
    ),
    (
        "graphite-dark.yaml",
        r##"schema_version: 1
id: graphite-dark
kind: theme
name: Graphite Dark
tokens:
  bg.canvas: "#0D0D0D"
  bg.surface: "#121212"
  text.primary: "#D6D6D6"
  accent.primary: "#3794FF"
ansi:
  black: "#3B4252"
  red: "#BF616A"
  green: "#A3BE8C"
"##,
    ),
    (
        "paper-light.yaml",
        r##"schema_version: 1
id: paper-light
kind: theme
name: Paper Light
tokens:
  bg.canvas: "#FAFAFA"
  bg.surface: "#F0F0F0"
  text.primary: "#1A1A1A"
  accent.primary: "#3B6FE0"
ansi:
  black: "#3B4252"
  red: "#BF616A"
  green: "#A3BE8C"
"##,
    ),
    (
        "quick-commands.yaml",
        r##"schema_version: 1
id: quick-commands
kind: quick-commands
name: 快速命令
enabled: false
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: clear
        name: 清屏
        command: clear
        enabled: true
      - id: help
        name: 帮助
        command: help
        enabled: true
        "##,
    ),
    (
        "triggers.yaml",
        r##"schema_version: 1
id: triggers
kind: triggers
name: 触发器
enabled: false
sessions: []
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
"##,
    ),
];

/// Ids of the static built-in Profiles.
pub fn builtin_profile_ids() -> Vec<String> {
    BUILTIN_PROFILES
        .iter()
        .filter_map(|(filename, content)| {
            let format = crate::format_from_path(std::path::Path::new(filename));
            crate::parse::parse(content, format, filename)
                .ok()
                .and_then(|parsed| {
                    parsed
                        .value
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                })
        })
        .collect()
}
