# Dotterm 文档矩阵

> 最后整理：2026-12-26。进度与待办唯一入口见 [PROGRESS.md](PROGRESS.md)，历史变更见 [CHANGELOG.md](../CHANGELOG.md)。

## 1. 一句话定义

Dotterm 是一个轻量、开源、以配置文件为控制面的本地终端工作台：Core daemon 是唯一事实来源，GUI / CLI / MCP Server 是薄客户端；连接、会话与插件扩展由 Core 统一持有。

## 2. 文档清单

| 编号 | 文档 | 内容 | 状态 |
| --- | --- | --- | --- |
| 00 | 文档矩阵 | 本文：文档入口与关键决策摘要 | 当前 |
| 01 | [产品原则与范围](01-product-principles.md) | 定位、五条原则、边界与不做项 | 当前 |
| 02 | [架构与核心契约](02-architecture.md) | Core/GUI/CLI/MCP/插件边界、IPC、数据面与性能 | 当前 |
| 03 | [UI 设计规范](03-ui-design.md) | Tabby 风格设置/连接/选择器/状态栏与交互规范 | 当前 |
| 04 | [Profile / 配置规范](04-profile-spec.md) | YAML 配置、字段、继承、秘密引用、MCP HTTP 安全配置 | 当前 |
| 05 | [配置系统](05-config-system.md) | 加载、合并、校验、热更新与保存 | 当前 |
| 06 | [终端适配层](06-terminal-adapters.md) | PTY、VT、SSH、WSL、串口、Telnet | 当前 |
| 07 | [MCP Server](07-mcp-server.md) | 工具目录、stdio/HTTP、内嵌 Streamable HTTP、安全配置、权限与审计 | 当前 |
| 08 | [主题与设计令牌](08-theme-design.md) | 颜色、字体、间距、ANSI 与可访问性 | 当前 |
| 09 | [日志记录与高亮](09-logging.md) | 日志格式/轮转/保留、高亮规则、内置 logging 插件边界 | 当前 |
| 10 | [命名与安装布局](10-naming-and-packaging.md) | Dotterm 命名、安装目录、数据目录与分发 | 当前 |
| 11 | [SDK、插件与 Hook](11-plugin-sdk.md) | 外部 SDK、多目标内置/外部插件、权限、Hook 与兼容性 | 当前 |
| 12 | [国际化（i18n）](12-i18n.md) | 语言资源、解析优先级、热切换与测试 | 当前 |
| 13 | [Release 体积优化](13-release-size-optimization.md) | release profile、体积基线与裁剪实测 | 当前 |
| — | [PROGRESS.md](PROGRESS.md) | 开发进度、待办与验证记录 | 唯一真相源 |
| — | [CHANGELOG.md](../CHANGELOG.md) | 历史变更记录 | 唯一历史入口 |
| — | [adr/](adr/0000-README.md) | 架构决策记录 | 历史决策 |

> 文档编号已按连续序号重排（`06–13` 由旧的 07/08/09/13/14/15/16/19 顺延）。已删除的旧调研/编辑器文档（历史编号，不再占用序号）：`06-profile-editor`、`10-library-selection`、`11-roadmap-risks`、`12-research-sources`、`17-mcp-plugin-sdk-research`（结论已并入 02/07/11）、`18-editor-options-research`。

## 3. 推荐阅读顺序

1. [01 产品原则](01-product-principles.md) → [03 UI 设计规范](03-ui-design.md)
2. [02 架构与核心契约](02-architecture.md) → [04 配置规范](04-profile-spec.md) → [05 配置系统](05-config-system.md)
3. [06 终端适配层](06-terminal-adapters.md) → [07 MCP Server](07-mcp-server.md) → [09 日志](09-logging.md)
4. [11 SDK、插件与 Hook](11-plugin-sdk.md) → [10 命名与安装布局](10-naming-and-packaging.md) → [12 i18n](12-i18n.md) → [13 Release 体积优化](13-release-size-optimization.md)

## 4. 关键决策摘要

| 领域 | 决策 |
| --- | --- |
| UI | GPUI（gpui-pre 0.3.12）；不引入 WebView/代码编辑器框架；设置与连接管理采用 Tabby 风格原生 GPUI UI |
| 核心形态 | 单用户本地 daemon；GUI / CLI / MCP Server 为薄客户端；CLI 与 MCP 共用 `crates/core-client` |
| 配置 | YAML 单格式；用户界面统一称「配置 / 配置和连接 / 配置文件」；保留注释的行级补丁保存 |
| 终端模型 | `alacritty_terminal` + `vte`；PTY `portable-pty`；SSH `russh`；串口 `tokio-serial`；Telnet 自研受控子集 |
| MCP | 本产品是 **MCP Server**；16 个工具；stdio 与 Streamable HTTP（Bearer Token）；可选内嵌 Core Streamable HTTP（`auto_start` 默认关，完整安全配置）；不做 MCP Client/管理面板；密钥读取硬禁止 |
| 插件体系 | **多目标插件**：Core / GUI / CLI target；官方内置插件随产品静态编译进对应目标（不加载动态库/任意第三方代码）；第三方保持外部进程 + `dotterm-sdk`；插件身份与操作 `source` 分离（内置 GUI 插件→`gui`，内置 CLI→`cli`，外部插件→`plugin`，Core 内置内部审计）；权限默认拒绝、密钥硬禁止 |
| 内置插件 | `com.dotterm.builtin.logging`（Core 日志写盘/轮转 + GUI 录制段）；`com.dotterm.builtin.command-bar`（纯 GUI 插件：底部快速命令/输入栏，快捷命令数据归插件） |
| 秘密 | OS Keychain + `secret://` 引用；明文不进入 Profile/日志/错误/MCP/SDK/插件 |
| IPC | 本地 named pipe / Unix socket；长度前缀 UTF-8 JSON；共享内存数据面为可选加速（默认关闭，JSON 回退） |
| 外部 SDK | `crates/sdk`（`dotterm-sdk`）：异步主 API + 阻塞门面；插件运行时与 Target API；来源固定不可伪造 |
| 许可证 | Apache-2.0 |

## 5. 当前边界与已知限制

- 分屏暂缓；不做内置 AI 对话/聊天 UI；不做 SFTP 文件管理器（作为后续适配器评估）。
- 设置页部分 Tabby 字段因 Dotterm 无对应能力被裁剪（不渲染无效控件）；详见 `03-ui-design.md`。
- 内置插件静态编入目标二进制，不做第三方进程内/动态库插件；第三方插件通过外部进程与声明式贡献接入。
- 验证与待办状态以 [PROGRESS.md](PROGRESS.md) 为准。
