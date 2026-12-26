# Dotterm

> 轻量级、以 Profile（YAML 配置文件）为唯一控制面的终端工作台。

Dotterm 由常驻 **Core daemon** 与薄客户端组成：**GPUI 桌面 GUI**、**CLI**、**MCP Server**。所有连接与会话状态由 Core 持有，GUI/CLI/MCP 都通过本地 IPC 调用 Core；关闭或重启客户端不会中断终端会话。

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
GPU GUI (GPUI)      CLI (dotterm)      External Agent / MCP Host
       │                  │                      │
       │                  └──── MCP Server ──────┘
       └──────────────────┬───────────────────────┘
                          ▼
                 本地 IPC（长度前缀 JSON）
                          ▼
                 dotterm-core（唯一事实来源）
  Profile Registry · Session Supervisor · Terminal Actors · Event Bus · Secrets
                          │
        PTY / ConPTY · SSH · WSL · Serial · Telnet · OS Keychain
```

## 快速开始（Windows 11）

前置：Rust 工具链（遵循根 `Cargo.toml` 的 `rust-version`）、Git Bash；WSL 仅用于本地 SSH/Telnet 联调测试。

```bash
# 构建
cargo build --release -p dotterm-cli -p dotterm-core -p dotterm-gui

# 启动 GUI（Core 未运行时由 GUI/普通 CLI 自动拉起）
target/release/dotterm-gui.exe

# CLI 示例
target/release/dotterm.exe core status
target/release/dotterm.exe profile list
target/release/dotterm.exe session list

# stdio MCP Server（不会自动启动 Core；需先由 GUI/CLI 启动 Core）
target/release/dotterm.exe mcp --profile local-default
```

打包为安装布局（`dist/Dotterm/`）：

```bash
bash scripts/packaging/package-windows.sh
```

安装布局：`dotterm-gui.exe`（根目录，桌面快捷方式指向它）、`dotterm-core.exe`（根目录）、`bin/dotterm.exe`（唯一加入 PATH 的 CLI 入口）。安装目录可写时运行数据放在 `<安装根>/data/{profiles,logs,state,plugins}`（便携布局，安装包带 `.portable` 标记）；只读安装目录（如 Program Files）自动回退用户数据目录（Windows `%LOCALAPPDATA%\dotterm`）。详见 [docs/14-naming-and-packaging.md](docs/14-naming-and-packaging.md)。

## 配置与文档

默认用户 Profile 目录：`<数据根>/profiles`（便携安装为 `<安装根>/data/profiles`；安装目录不可写时为 `%LOCALAPPDATA%\dotterm\profiles` 等用户数据目录；可用 `DOTTERM_DATA_DIR` 覆盖；项目级 `.dotterm/profiles`），仅支持 YAML。所有生成的 Profile/全局配置模板均带 man 风格中文注释（用途/最小必填/示例/安全提醒/字段默认值）。旧版 `~/.config/dotterm/{profiles,plugins}` 会在首次启动时复制迁移（不覆盖已有文件、不删除旧目录）。

- [docs/00-document-matrix.md](docs/00-document-matrix.md)：设计文档入口与阅读顺序
- [docs/02-architecture.md](docs/02-architecture.md)：架构、进程边界、IPC 与性能
- [docs/03-ui-design.md](docs/03-ui-design.md)：GUI 交互与视觉规范
- [docs/04-profile-spec.md](docs/04-profile-spec.md)：YAML Profile 规范与 `secret://` 引用
- [docs/08-mcp-server.md](docs/08-mcp-server.md)：MCP Server 工具接口、权限与认证
- [docs/09-theme-design.md](docs/09-theme-design.md)：主题 Token 与 ANSI 调色板
- [docs/13-logging.md](docs/13-logging.md)：日志记录与正则高亮
- [docs/15-plugin-sdk.md](docs/15-plugin-sdk.md)：SDK、多目标插件（Core/GUI/CLI）与 Hook
- [docs/PROGRESS.md](docs/PROGRESS.md)：当前开发进度、待办与优先级
- [CHANGELOG.md](CHANGELOG.md)：历史变更记录

## 开发与验证

```bash
cargo check --workspace --exclude dotterm-gui
cargo test  --workspace --exclude dotterm-gui
cargo test  -p dotterm-gui --no-default-features
cargo check -p dotterm-gui

# 端到端测试（先构建二进制；GUI e2e 需 Windows 桌面交互会话）
cargo build -p dotterm-core -p dotterm-cli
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
| `apps/cli` | JSON CLI 薄客户端，自动拉起 Core（`mcp` 模式除外） |
| `crates/mcp-server` | MCP Server 共享库（16 工具、鉴权/安全守卫；Core 内嵌 HTTP 与 `dotterm mcp` stdio 复用） |
| `apps/cli`（`dotterm mcp`） | stdio MCP 入口（嵌入共享库，不启动 Core） |
| `crates/protocol` / `crates/ipc` | 长度前缀 JSON IPC 协议与本地传输 |
| `crates/core-client` | CLI/MCP/GUI 共享操作层（参数校验、错误码、超时） |
| `crates/profile*` / `crates/theme` / `crates/logging` | Profile、主题与日志 |
| `crates/adapter-*` | PTY / SSH / WSL / Serial / Telnet 适配器 |
| `crates/secrets` | OS Keychain 密钥解析（`secret://`） |
| `crates/session` / `crates/terminal-*` | 会话监督与终端模型/输入/渲染 |
| `scripts/` | e2e、runtime、perf 与打包脚本 |

## 许可证

本项目采用 [Apache License 2.0](LICENSE)。
