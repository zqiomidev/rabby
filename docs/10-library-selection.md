# 开源库选型

> 版本策略：以下是大版本或候选范围，不是承诺。阶段 0 必须生成 `Cargo.lock`，锁定 GPUI、GPUI Kit、Tree-sitter、russh、rmcp 的精确版本与提交。

> **GUI 地基是单点赌注**：GPUI 与 gpui-kit 均 pre-1.0 且强耦合，同时自定义终端 Element 的渲染/IME/宽字符是本项目最难、最不可控的部分。阶段 0 必须优先通过 `11-roadmap-risks.md` §2 的“终端渲染生死线”；若 GPUI 在目标平台阻塞或渲染能力不足，先评估固定提交与最小补丁，仍不达标则按退出条件重新评估 GUI 后端，不得带病推进。CLI、IPC、Profile 等库可替换性高，风险远低于 GUI 地基。

## 1. 总原则

1. 优先官方或生产采用的库。

1. 优先 Apache-2.0 / MIT。

1. 不自行实现协议状态机。

1. 不把 GPUI 类型泄漏到 Core。

1. 对 0.x 库锁 minor，并建立升级测试。

1. 每个关键库都有替代方案与退出条件。

## 2. UI 与编辑器

| 需求 | 首选 | 理由 | 风险 / 替代 |
| --- | --- | --- | --- |
| GPU UI | [GPUI](https://github.com/zed-industries/gpui) | 用户指定；Metal/DX11/wgpu；声明式 + retained | pre-1.0，API 频繁破坏；钉提交 |
| GPUI 组件与 Editor | [GPUI Kit](https://github.com/longbridge/gpui-kit) | 固定匹配 GPUI；Dock、Theme、Editor、Tree-sitter、LSP、AccessKit | 与 GPUI 版本强耦合；阶段 0 验证 |
| 设计系统 | `gpui-base` / 自定义 Token | 复用行为与基础设施，视觉自主 | 需自行组合行为层，集成面更广 |
| 图标 | [Lucide](https://lucide.dev) | 语义图标统一，ISC | 需自行打入资产 |
| 语法高亮 | Tree-sitter + YAML/TOML grammar | 增量解析、折叠、结构化大纲 | grammar ABI 必须匹配 |
| 模糊搜索 | `nucleo-matcher` | 成熟 fuzzy matcher | 小规模可直接排序，但建议复用 |

### GPUI 事实

- Apache-2.0。

- 支持 macOS、Windows、Linux、FreeBSD、WebAssembly；iOS 实验性。

- pre-1.0，不承诺 MSRV，跟踪最新 stable Rust。

- 直接使用 Metal、DirectX 11、wgpu。

- 已用于 Zed 与 Delta。

### GPUI Kit 事实

- Apache-2.0。

- 75+ 组件。

- Dock、虚拟列表、代码编辑器、Tree-sitter、LSP、AccessKit。

- 统一依赖并固定 GPUI 版本。

- 对需要自主视觉的产品，可只使用 `gpui-base` 行为层。

**建议**：GUI 优先依赖 `gpui-kit`，避免同时引入多个不匹配的 GPUI 来源。若其 Editor 不满足 YAML/TOML 需求，再降级到 `gpui-base` 自建 Editor 视图。

## 3. 配置与数据

| 需求 | 库 | 说明 |
| --- | --- | --- |
| 序列化 | `serde` / `serde_json` | 统一 DTO |
| YAML | `serde_yaml` | 首选配置格式 |
| TOML | `toml` | 同等等价格式 |
| Schema 生成 | `schemars` | 从 Rust 类型生成 JSON Schema 2020-12 |
| Schema 校验 | [jsonschema](https://github.com/Stranger6667/jsonschema) | 支持 2020-12，结构化错误 |
| 文件监听 | [notify](https://github.com/notify-rs/notify) | inotify/FSEvents/ReadDirectoryChangesW |
| 原子写 | 标准库 + `tempfile` | 同目录临时文件、fsync、rename |
| 文件锁 | `fs2` 或平台 API | Core 单实例与 Profile 锁 |
| 路径匹配 | `globset` | 搜索与忽略规则 |
| 秘密内存保护 | `secrecy` / `zeroize` | 防止 Debug 泄露与内存残留 |

## 4. 异步、IPC 与 CLI

| 需求 | 库 | 说明 |
| --- | --- | --- |
| 异步运行时 | `tokio` | Core、CLI 与 MCP Server |
| 本地 IPC | [interprocess](https://github.com/kotauskas/interprocess) | Unix Domain Socket / Windows Named Pipe |
| RPC 帧 | 长度前缀 + Serde JSON | 可调试，后续可升级二进制 |
| CLI | `clap` | derive 子命令 |
| 错误 | `anyhow`（应用） / `thiserror`（库） | 分层错误模型 |
| 日志 | `tracing` / `tracing-subscriber` | 结构化、异步友好 |
| 国际化 | [rust-i18n](https://github.com/longbridge/rust-i18n) | YAML/JSON/TOML，运行时 locale |
| 指标 | `metrics` | Core/GUI/MCP Server 指标 |
| 共享操作层 | 自研 `crates/core-client` | CLI 与 MCP Server 共用 canonical operations、参数校验、错误与结果，避免行为漂移 |

## 5. 终端核心

| 需求 | 首选 | 理由 | 风险 |
| --- | --- | --- | --- |
| ANSI parser | [vte](https://docs.rs/vte/latest/vte/) | Alacritty 生态，状态机成熟 | 只解析动作，不构成完整终端 |
| Terminal model | [alacritty_terminal](https://docs.rs/alacritty_terminal/latest/alacritty_terminal/) | Term/Grid/scrollback/alternate screen/selection | 需验证跨线程所有权与 API 稳定性 |
| PTY | [portable-pty](https://docs.rs/portable-pty/latest/portable_pty/) | 跨平台，Windows ConPTY | 同步 I/O，需要 actor 线程 |
| 文本宽度 | `unicode-width` | Cell 宽度 | emoji 与连字需额外测试 |
| Grapheme | `unicode-segmentation` | 输入与选区边界 | 不能替代像素排版 |
| 终端基准 | `vtebench` / Alacritty bench | 回归性能 | 不作为运行依赖 |

### 为什么不用 WezTerm `termwiz` 作为主模型

- 功能丰富，但与 WezTerm 内部模型耦合较深。

- API 演进快，嵌入成本需要额外 spike。

- `alacritty_terminal` 更接近“纯 Term + Grid”，适合 Core 持有、GUI 自定义渲染。

`termwiz` 可作为输入编码、能力探测或未来图形协议的参考，而不是首版地基。

## 6. 连接适配器

| 类型 | 首选 | 理由 | 风险 / 替代 |
| --- | --- | --- | --- |
| SSH | [russh](https://github.com/Eugeny/russh) | 纯 Rust/Tokio，channel、认证、转发、agent | 0.x API；known_hosts/ProxyJump 需胶水 |
| SSH 配置解析 | `ssh2-config` | 纯 Rust，读取 OpenSSH 配置 | 需评估 Include/Match 语义 |
| WSL | `wsl.exe` + PTY | 官方入口，跨版本稳定 | 仅 Windows |
| Serial | [tokio-serial](https://docs.rs/tokio-serial/latest/tokio_serial/) | Tokio 异步，参数完整 | 真机测试依赖硬件 |
| Telnet | [telnet](https://docs.rs/telnet/latest/telnet/) | 连接、协商、子协商、MCCP2 | 同步、维护性待验证 |
| 系统 SSH | `ssh` 子进程 | 阶段 0 快速验证与兼容后备 | 不能作为正式唯一后端 |

### SSH 替代方案

- `ssh2` crate：libssh2 绑定，C 依赖与 OpenSSL 打包复杂。

- `thrussh`：russh 的前身，不建议新项目采用。

- 系统 `ssh`：兼容性好，但错误解析与跨平台一致性差。

## 7. MCP Server

| 需求 | 库 | 说明 |
| --- | --- | --- |
| MCP 协议（Server） | [rmcp](https://github.com/modelcontextprotocol/rust-sdk) | 官方 Rust SDK，启用 server / transport-io / transport-streamable-http-server 等 features |
| HTTP 传输 | `rmcp` 内置 + `tokio`/`reqwest` | Streamable HTTP，默认仅 loopback |
| 认证 | Bearer Token（`secrets` + keyring） | 常量时间比较，Token 不落盘/不打印 |
| 工具参数 Schema | `schemars` | Tool 参数与配置校验 |
| 工具权限 | 自研策略模块（allow/deny/default + 密钥硬禁止） | 与共享操作层、Core 审计协同 |
| OAuth | `reqwest` + PKCE 库 | 后续可扩展，不在当前必达范围 |

风险：

- SDK 协议版本演进快。

- Token/工具权限配置错误导致越权或泄露，必须有权限矩阵测试与默认安全策略（HTTP 强制 Token、密钥读取硬禁止）。

- stdio 子进程清理需要 Windows Job Object。

- 取消通知不保证外部副作用撤销。

- 不假设所有 Server 支持最新特性。

## 8. 安全与系统

| 需求 | 库 | 说明 |
| --- | --- | --- |
| Keychain | [keyring](https://github.com/hwchen/keyring-rs) | Windows Credential Manager / macOS Keychain / Linux Secret Service |
| TLS | `rustls` | HTTP 与未来远程能力 |
| SHA | `sha2` | 指纹与 hash |
| 随机数 | `getrandom` / `rand` | 令牌与 nonce |
| Unix 进程 | `nix` / `libc` | 进程组、信号、父进程死亡 |
| Windows 进程 | `windows` crate | Job Object、命名管道 ACL |

## 9. 测试

| 需求 | 库 |
| --- | --- |
| 单元/集成 | `cargo test` |
| 属性测试 | `proptest` |
| 模糊测试 | `cargo-fuzz` |
| SSH 夹具 | 本地 `sshd` + `russh` server |
| 串口夹具 | 虚拟串口对 |
| GPUI | `gpui::test` / GPUI Kit 集成测试 |
| 基准 | `criterion` / `vtebench` |

## 10. 不建议使用

| 库 / 方案 | 原因 |
| --- | --- |
| `vt100` 老 crate | 功能与维护不如 `vte` + `alacritty_terminal` |
| `thrussh` | 已被 `russh` 取代 |
| `crossterm` 作为终端模型 | 它是终端 I/O 抽象，不是完整 terminal model |
| `egui` / `iced` | 与用户指定的 GPUI 冲突 |
| Tauri / Electron | 与 GPUI 原生方向冲突 |
| 复制 Zed Editor 源码 | Zed 主体 GPL，许可证需先决策 |
| 自行写 YAML/TOML parser | 非差异化且容易出错 |
| 自行写 SSH / ANSI / MCP 协议 | 非差异化且安全风险高 |

## 11. 许可证策略

建议应用主体采用 **Apache-2.0**，与 GPUI、GPUI Kit、alacritty_terminal、vte、russh 兼容。

必须注意：

- Zed 应用主体不是 Apache-2.0；不要直接复制其 Editor/Workspace 代码，除非项目接受 GPL。

- GPUI 内置字体与示例资产有独立许可。

- 字体随应用分发时保留 OFL 与许可文件。

- 通过 `cargo deny` 或等价工具持续检查依赖许可证与安全公告。

## 12. 依赖验证清单（按阶段）

### 阶段 0（生死线，必须先过）

1. **GPUI 自定义终端 Element**：字形渲染、宽字符/emoji/连字、中文 IME、高 DPI cell 取整、选区与透明叠加；`alacritty_terminal` 在 actor 线程中处理 100k 行输出，滚动 ≥ 60fps、单会话内存 ≤ 16 MiB。
2. `gpui-kit` + GPUI 在 Windows/macOS/Linux 编译与最小窗口。
3. GPUI Kit Editor 加载 YAML 并显示高亮、折叠、IME；Tree-sitter grammar ABI 与 runtime 匹配。
4. `portable-pty` 启动 PowerShell、pwsh、Git Bash。
5. `interprocess` 三平台 IPC；`keyring` 三平台真实存取；`notify` 热更新与原子保存冲突测试。

### 阶段 2（远程连接与扩展格式）

6. `russh` 连接本地 sshd：认证、PTY、端口转发，以及 **known_hosts（hashed / revoked / cert-authority）、keyboard-interactive 2FA、ProxyJump**。
7. `portable-pty` + ConPTY 启动 WSL2。
8. `tokio-serial` 虚拟串口读写。
9. `telnet` crate 连接本地 fixture 并处理 NAWS。
10. GPUI Kit Editor 加载 TOML 并显示高亮。

### 阶段 3（MCP Server）

11. `rmcp` Server 的 stdio 与 Streamable HTTP 传输、Bearer Token 认证、工具权限校验与共享操作层一致性测试；Windows Job Object 清理子进程树。
