mod appearance;
mod fonts;
mod keymap;
mod logging;
mod mcp;
mod sync;
mod theme_import;
mod wasm;
mod yaml_patch;

pub(super) const GLOBAL: &str = r#"# header doc
schema_version: 1
id: global
kind: global
# keep this comment
app:
  locale: zh-CN
  theme: graphite-dark # theme comment
  font:
    ui: Inter
    mono: Cascadia Code
    cjk_fallback:
      - Microsoft YaHei
    ui_size: 14
    mono_size: 15
    line_height: 1.4
    ligatures: true
workspace:
  restore_layout: true
keymap:
  preset: default
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+O
    - action: terminal.copy
      keys: Alt+C
# logging comment
logging:
  level: info
"#;

