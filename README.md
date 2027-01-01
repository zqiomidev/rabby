# Rabby

> 轻量级、以 Profile（YAML 配置文件）为唯一控制面的终端工作台。

Rabby 由常驻 **Core daemon** 与薄客户端组成：**GPUI 桌面 GUI**、**CLI**、**MCP Server**。所有连接与会话状态由 Core 持有，GUI/CLI/MCP 都通过本地 IPC 调用 Core；关闭或重启客户端不会中断终端会话。

## 功能概览

- **配置文件驱动**：YAML 单格式，支持继承、Schema/语义校验、热更新、乐观锁保存；设置与连接通过 Tabby 风格设置 UI /「配置和连接」管理，快捷命令归内置插件。
- **多连接类型**：本地 PTY（PowerShell / pwsh / Git Bash 等）、SSH、WSL、串口、Telnet。
- **终端体验**：无边框 Tabby 风格界面、顶部标签、连接选择器/快速连接、底部快捷命令与输入栏、主题、选区复制粘贴、终端搜索、中文 IME、高 DPI 与宽字符对齐。
- **会话能力**：焦点会话同步、断线重连、工作区布局与打开会话恢复（后续继续完善 scrollback 恢复）。
- **Agent 自动化**：CLI 与 MCP Server 共用 `crates/core-client` 操作层；MCP 提供 stdio 与 Streamable HTTP，HTTP 强制 Bearer Token、工具级权限控制，密钥读取硬禁止。
- **安全边界**：Profile 只保存 `secret://` 引用，密钥存储在操作系统密钥库；密钥值不进入日志、错误或 MCP 响应。
- **日志与高亮**：调试/会话日志时间戳与轮转（会话日志由内置 logging 插件驱动），终端输出正则高亮规则。

## 架构

```text
GPU GUI (GPUI)      CLI (rabby)      External Agent / MCP Host
       │                  │                      │
       │                  └──── MCP Server ──────┘
       └──────────────────┬───────────────────────┘
                          ▼
                 本地 IPC（长度前缀 JSON）
                          ▼
                 rabby-daemon（唯一事实来源）
  Profile Registry · Session Supervisor · Terminal Actors · Event Bus · Secrets
                          │
        PTY / ConPTY · SSH · WSL · Serial · Telnet · OS Keychain
```

## 快速开始（Windows 11）

前置：Rust 工具链（遵循根 `Cargo.toml` 的 `rust-version`）、Git Bash；WSL 仅用于本地 SSH/Telnet 联调测试。

```bash
# 构建
cargo build --release -p rabby-cli -p rabby-core -p rabby-gui

# 启动 GUI（Core 未运行时由 GUI/普通 CLI 自动拉起）
target/release/rabby-gui.exe

# CLI 示例（默认人类可读文本；加全局 --json 输出结构化 JSON）
target/release/rabby.exe daemon status
target/release/rabby.exe profile list
target/release/rabby.exe session list
target/release/rabby.exe --json daemon status

# stdio MCP Server（必须显式 --json；不会自动启动 Core；需先由 GUI/CLI 启动 Core）
target/release/rabby.exe mcp --json --profile windows-pwsh
```

CLI 说明：普通命令默认输出面向人类的简洁文本，错误输出到 stderr 并非零退出；显式全局 `--json`（可放在子命令前后）保持结构化 `{result, data}` / `{code, message}` 输出。`profile watch` 与 `session stream` 为机器事件流，始终输出 JSON Lines；`attach` 保持交互式文本。同一用户只允许一个 `rabby-daemon` 实例（`<数据根>/runtime/daemon.lock` + `daemon.json` 端点发现）。

打包（生成安装包 `dist/Rabby-<version>-windows-x64-setup.exe`、便携 ZIP `dist/Rabby-<version>-windows-x64-portable.zip` 与 `dist/SHA256SUMS.txt`；暂存布局位于 `dist/installer/Rabby/` 与 `dist/portable/Rabby/`）：

```bash
bash scripts/packaging/package-windows.sh
```

安装布局：`rabby-gui.exe`（根目录，桌面/开始菜单快捷方式指向它）、`rabby-daemon.exe`（根目录）、`bin/rabby.exe`（唯一加入 PATH 的 CLI 入口）。Windows 默认运行数据在用户数据目录 `%APPDATA%\rabby`（Roaming AppData；`{profiles,logs,state,plugins}`）；便携版 ZIP 带 `.portable` 标记，数据放在 `<解压目录>/data/`。安装包（NSIS per-user）安装时把 `<安装根>\bin` 加入用户 PATH 并广播生效，卸载时清理文件/快捷方式/PATH 条目但保留用户数据。详见 [docs/09-naming-and-packaging.md](docs/09-naming-and-packaging.md)。

## 配置与文档

默认用户 Profile 目录：`<数据根>/profiles`（安装版与开发态默认 `%APPDATA%\rabby\profiles`，便携版为 `<解压目录>/data/profiles`；可用 `RABBY_DATA_DIR` 覆盖；项目级 `.rabby/profiles`），仅支持 YAML。所有生成的 Profile/全局配置模板均为无注释最小 YAML（仅保留生效字段，字段 key 保持英文）。

- [docs/00-index.md](docs/00-index.md)：文档入口、文档规范与自动索引
- [docs/PROGRESS.md](docs/PROGRESS.md)：当前开发进度、待办与优先级
- [CHANGELOG.md](CHANGELOG.md)：历史变更记录

## 开发与验证

```bash
cargo check --workspace --exclude rabby-gui
cargo test  --workspace --exclude rabby-gui
cargo test  -p rabby-gui --no-default-features
cargo check -p rabby-gui

# 端到端测试（先构建二进制；GUI e2e 需 Windows 桌面交互会话）
cargo build -p rabby-core -p rabby-cli
bash scripts/e2e/run-core-e2e.sh
bash scripts/e2e/run-mcp-server-e2e.sh
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
# 或运行单个模块：-Module settings / connections / quick-connect / status-bar / plugins / all
```

协作规范与代码所有权/并行 worktree 规则见 [AGENTS.md](AGENTS.md) 与 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 项目结构

| 路径 | 说明 |
| --- | --- |
| `apps/core` | Core daemon 组合根：Profile、会话/终端 Actor、事件总线、IPC |
| `apps/gui` | GPUI 桌面客户端（终端、设置 UI、配置和连接、插件界面） |
| `apps/cli` | CLI 薄客户端（默认人类可读文本 / `--json` 结构化 JSON），自动拉起 Core（`mcp`/`secret` 等本地命令除外） |
| `crates/mcp-server` | MCP Server 共享库（34 工具、鉴权/安全守卫；Core 内嵌 HTTP 与 `rabby-daemon --mcp-stdio` 复用；HTTP 依赖为可选 feature） |
| `apps/cli`（`rabby mcp --json`） | 薄 CLI 客户端；`rabby mcp --json` 启动 daemon `--mcp-stdio` 适配模式（不启动 Core daemon；不带 `--json` 只打印用法提示并退出非零） |
| `crates/protocol` / `crates/ipc` | 长度前缀 JSON IPC 协议与本地传输 |
| `crates/core-client` | CLI/MCP/GUI 共享操作层（参数校验、错误码、超时） |
| `crates/profile*` / `crates/theme` / `crates/logging` | Profile、主题与日志 |
| `crates/adapter-*` | PTY / SSH / WSL / Serial / Telnet 适配器 |
| `crates/secrets` | OS Keychain 密钥解析（`secret://`） |
| `crates/session` / `crates/terminal-*` | 会话监督与终端模型/输入/渲染 |
| `scripts/` | e2e、runtime、perf 与打包脚本 |

## 许可证

本项目采用 [Apache License 2.0](LICENSE)。
