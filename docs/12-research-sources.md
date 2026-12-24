# 调研来源与事实依据

> 调研日期：2026-12-23。以下以官方仓库、官方文档与 docs.rs 为主；第三方文章仅用于发现线索，不作为唯一决策依据。

## 1. GPUI 与 GUI

| 来源 | 关键事实 |
| --- | --- |
| [zed-industries/gpui](https://github.com/zed-industries/gpui) | Apache-2.0；GPU 加速；macOS/Windows/Linux/FreeBSD/WASM；pre-1.0；不承诺 MSRV |
| [GPUI 官方文档](https://gpui.rs/docs/) | Entity、Context、Element、异步、测试、平台后端 |
| [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) | 固定 GPUI 版本；75+ 组件；Dock、Editor、Tree-sitter、LSP、AccessKit；Apache-2.0 |
| [GPUI Kit 文档](https://gpui-kit.com/zh-CN/docs) | gpui-base / gpui-component / gpui-shell 分层 |
| [GPUI Kit i18n](https://gpui-kit.com/versions/v0.11.0/zh-CN/docs/i18n) | 与 rust-i18n 集成，运行时语言切换 |
| [Zed Remote Development](https://zed.dev/docs/remote-development) | 本地 UI + headless server；SSH/WSL；终端与任务运行在服务端 |

## 2. 终端模型与 PTY

| 来源 | 关键事实 |
| --- | --- |
| [vte docs.rs](https://docs.rs/vte/latest/vte/) | ANSI parser 状态机；需要 Perform 实现；支持 UTF-8 输入 |
| [alacritty_terminal docs.rs](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/) | Term、Grid、event、selection、vi_mode、tty |
| [portable-pty docs.rs](https://docs.rs/portable-pty/latest/portable_pty/) | 跨平台 PTY；Windows ConPTY；serial 特殊 tty |
| [WezTerm mux](https://github.com/wezterm/wezterm/tree/main/mux) | Terminal multiplexer 的会话与窗口抽象参考 |
| [Zed terminal crate](https://github.com/zed-industries/zed/tree/main/crates/terminal) | 终端模型与 UI 分层参考；许可证需单独注意 |

## 3. SSH

| 来源 | 关键事实 |
| --- | --- |
| [Eugeny/russh](https://github.com/Eugeny/russh) | Tokio SSH 2.0；认证、channel、端口转发、agent、keepalive、证书、Pageant |
| [russh docs.rs](https://docs.rs/russh/latest/russh/) | client/server API |
| [ssh2 crate](https://github.com/alexcouch/ssh2-rs) | libssh2 绑定，C 依赖 |
| [OpenSSH config](https://man.openbsd.org/ssh_config) | Host、Include、Match、ProxyJump 等语义参考 |

## 4. 串口与 Telnet

| 来源 | 关键事实 |
| --- | --- |
| [tokio-serial docs.rs](https://docs.rs/tokio-serial/latest/tokio_serial/) | Tokio 异步串口；参数、枚举、流控 |
| [telnet docs.rs](https://docs.rs/telnet/latest/telnet/) | TCP、协商、子协商、MCCP2 |

## 5. MCP

| 来源 | 关键事实 |
| --- | --- |
| [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk) | 官方 rmcp；客户端/服务端；Tools/Resources/Prompts；stdio/HTTP；OAuth；任务 |
| [MCP 规范](https://modelcontextprotocol.io/specification) | 协议、传输、生命周期与安全边界 |
| [rmcp crates.io](https://crates.io/crates/rmcp) | 发布版本与特性 |

## 6. 配置、IPC 与系统

| 来源 | 关键事实 |
| --- | --- |
| [Serde](https://serde.rs/) | Rust 序列化框架 |
| [serde_yaml](https://docs.rs/serde_yaml/latest/serde_yaml/) | YAML 解析与序列化 |
| [toml](https://docs.rs/toml/latest/toml/) | TOML 解析与序列化 |
| [schemars](https://github.com/GREsau/schemars) | 从 Rust 类型生成 JSON Schema |
| [Stranger6667/jsonschema](https://github.com/Stranger6667/jsonschema) | JSON Schema 2020-12 校验 |
| [notify](https://github.com/notify-rs/notify) | 跨平台文件系统监听 |
| [interprocess](https://github.com/kotauskas/interprocess) | Unix Domain Socket / Windows Named Pipe 统一抽象 |
| [keyring](https://github.com/hwchen/keyring-rs) | OS Keychain 统一 API |
| [clap](https://github.com/clap-rs/clap) | CLI 参数解析 |
| [rust-i18n](https://github.com/longbridge/rust-i18n) | YAML/JSON/TOML 本地化 |
| [Tokio](https://tokio.rs/) | 异步运行时 |

## 7. 文本与编辑器

| 来源 | 关键事实 |
| --- | --- |
| [Tree-sitter](https://tree-sitter.github.io/tree-sitter/) | 增量解析、语法高亮、折叠 |
| [tree-sitter-yaml](https://github.com/tree-sitter-grammars/tree-sitter-yaml) | YAML grammar |
| [tree-sitter-toml](https://github.com/tree-sitter-grammars/tree-sitter-toml) | TOML grammar |
| [ropey](https://github.com/cessen/ropey) | UTF-8 Rope 文本存储 |

## 8. 架构模式参考

| 模式 | 参考 | 本项目用法 |
| --- | --- | --- |
| 本地 UI + 远端 headless server | Zed Remote | Core 与 GUI 分离 |
| Terminal multiplexer | WezTerm mux | Session/Tab/Pane 模型 |
| 语言服务器 daemon | LSP 生态 | 客户端薄、协议稳定、能力协商 |
| 本地 socket | interprocess | Core IPC |
| Profile 配置中心 | Alacritty / WezTerm / Windows Terminal | 配置可导出、可编辑、可版本化 |

## 9. 事实与推断的区分

### 已核实事实

- GPUI 是 pre-1.0，API 可能破坏。

- `vte` 不是完整终端，需要 Perform。

- `portable-pty` 支持 ConPTY。

- `russh` 支持 channel、认证与转发。

- `rmcp` 是官方 Rust SDK，支持客户端与多种传输。

- `interprocess` 统一 Unix socket 与 Windows named pipe。

### 本项目推断

- Core daemon + GUI/CLI/MCP 薄客户端适合此产品。

- 一线程一会话可降低 Terminal Model 跨线程复杂度。

- Profile 继承与 Schema 能满足“一切配置皆 Profile”。

- GPUI Kit Editor 可能适合 Profile 编辑，但必须阶段 0 验证。

- `telnet` crate 可能不足，需要替代预案。

### 仍需实测

- **（生死线）GPUI 自定义终端 Element 的渲染、宽字符/emoji/连字、中文 IME、高 DPI cell 取整与透明叠加**——阶段 0 首要门槛，不过关则重新评估 GUI 后端。
- GPUI Kit 与精确 GPUI 版本的组合。

- Windows ConPTY、Job Object、WSL 组合行为。

- russh 的 known_hosts / ProxyJump / 2FA。

- Telnet 老旧设备兼容。

- 100k 行终端输出的内存与帧率。
