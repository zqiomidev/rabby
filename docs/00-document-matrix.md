---
id: 00-document-matrix
title: "文档矩阵"
summary: "文档规范、自动索引、阅读顺序与关键决策摘要"
type: guide
status: current
order: 0
updated: 2026-12-26
tags: [docs, index]
---

# Dotterm 文档矩阵

> 索引表由脚本自动生成，不要手改表格内容。更新文档头部元信息后运行 `cargo run -p dotterm-docs -- --write`，提交前运行 `cargo run -p dotterm-docs -- --check`。进度与待办见 [PROGRESS.md](PROGRESS.md)，历史变更见 [CHANGELOG.md](../CHANGELOG.md)，UI 交互硬性原则见 [AGENTS.md](../AGENTS.md) §3。

## 1. 一句话定义

Dotterm 是一个轻量、开源、以配置文件为控制面的本地终端工作台：Core daemon 是唯一事实来源，GUI / CLI / MCP Server 是薄客户端；连接、会话与插件扩展由 Core 统一持有。

## 2. 文档索引

<!-- DOC_INDEX:START -->

| 编号 | 文档 | 摘要 | 状态 | 更新 |
| --- | --- | --- | --- | --- |
| 00 | [文档矩阵](00-document-matrix.md) | 文档规范、自动索引、阅读顺序与关键决策摘要 | 当前 | 2026-12-26 |
| 01 | [产品原则与范围](01-product-principles.md) | Dotterm 定位、核心原则、范围边界与明确不做项 | 当前 | 2026-12-26 |
| 02 | [架构与核心契约](02-architecture.md) | Core/GUI/CLI/MCP 进程边界、会话模型、IPC、性能与安全边界 | 当前 | 2026-12-26 |
| 03 | [Profile / 配置规范](03-profile-spec.md) | YAML 配置结构、全局/终端/主题/插件字段、继承、秘密引用与校验 | 当前 | 2026-12-26 |
| 04 | [配置系统](04-config-system.md) | YAML 加载、合并、校验、热更新、保存与乐观锁 | 当前 | 2026-12-26 |
| 05 | [终端适配层](05-terminal-adapters.md) | Local PTY、SSH、WSL、Serial、Telnet 适配器契约与测试边界 | 当前 | 2026-12-26 |
| 06 | [MCP Server](06-mcp-server.md) | 对外 MCP Server 的 16 个工具、stdio 与内嵌 HTTP、安全配置与权限审计 | 当前 | 2026-12-26 |
| 07 | [主题与设计令牌](07-theme-design.md) | 主题 Profile、语义 Token、图标与 ANSI 调色板、密度与可访问性 | 当前 | 2026-12-26 |
| 08 | [日志记录与高亮](08-logging.md) | 调试/会话日志格式、轮转保留、正则高亮与内置 logging 插件边界 | 当前 | 2026-12-26 |
| 09 | [命名与安装布局](09-naming-and-packaging.md) | Dotterm 命名规范、安装布局、统一数据目录与打包分发 | 当前 | 2026-12-26 |
| 10 | [SDK、插件与 Hook](10-plugin-sdk.md) | 外部 SDK 覆盖、多目标内置/外部插件、Target API、权限审计与 Hook | 当前 | 2026-12-26 |
| 11 | [国际化（i18n）](11-i18n.md) | 语言资源、locale 解析优先级、热切换与测试约束 | 当前 | 2026-12-26 |
| — | [开发进度](PROGRESS.md) | 当前开发快照、已完成模块、待办与验证命令（唯一进度真相源） | 当前 | 2026-12-26 |

<!-- DOC_INDEX:END -->

架构决策记录见 [adr/README.md](adr/README.md)；ADR 只增不改（两位编号不重排），现行文档描述当前系统，两者冲突时以现行文档为准并更新/废弃对应 ADR。

## 3. 文档规范

- **命名**：现行文档 `docs/NN-kebab-case.md`（两位序号，可随文档增删重排并同步引用）；ADR `docs/adr/NN-kebab-case.md`（两位递增编号，append-only 不重排；`adr/README.md` 为自动索引）；`PROGRESS.md` 固定名；小写 ASCII、连字符分隔，禁止空格/下划线。
- **ADR 结构**：正文固定四个二级章节，顺序为 `## 背景`、`## 决策`、`## 后果`、`## 验证`（由 `dotterm-docs` 强校验，不得增删/改名）；编号、标题、状态写 front matter，正文不再重复“状态/相关”列表。
- **元信息**：每个 `docs/**/*.md`（`docs/adr/README.md` 除外）顶部必须有 YAML front matter，脚本据此生成索引与校验；正文不再重复维护“状态/相关文档”清单。
- **索引生成**：[00-document-matrix.md](00-document-matrix.md) 与 [adr/README.md](adr/README.md) 的索引表位于标记区块内，只能由 `cargo run -p dotterm-docs -- --write` 生成；`--check` 用于本地/CI 校验（索引过期、字段缺失、链接失效、命名重复均非 0 退出）。
- **摘要**：`summary` 写一句话有效信息（建议 20–80 字、不超过 160 字），索引直接展示；禁止空值/换行。

Front matter 字段（`tools/docs` 读取并校验）：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `id` | 是 | 唯一 ID，等于文件名去掉 `.md`（如 `03-profile-spec`、`07-mcp-server-auth-tool-permissions-audit`） |
| `title` | 是 | 文档标题（中文），显示在索引 |
| `summary` | 是 | 一句话摘要（单行、≤160 字），显示在索引 |
| `type` | 是 | `spec` / `guide` / `reference` / `process` / `progress` / `adr` |
| `status` | 是 | 现行文档：`current` / `draft` / `deprecated`；ADR：`proposed` / `accepted` / `deprecated` / `superseded` |
| `order` | 现行文档必填 | 索引排序序号，唯一；`PROGRESS.md` 固定 `90` |
| `updated` | 是 | 最后更新日期 `YYYY-MM-DD` |
| `status_note` | 否 | 状态补充（如“部分实现中”），索引状态列追加显示 |
| `tags` | 否 | 字符串数组，标签 |
| `related` | 否 | 关联文档 `id` 数组，必须指向存在的文档 |
| `decision_date` | 否 | ADR 决策日期 `YYYY-MM-DD`（缺省显示 updated） |
| `supersedes` / `superseded_by` | 否 | ADR 替代关系，必须指向存在的 ADR 文档 id |

示例：

```yaml
---
id: 03-profile-spec
title: "Profile / 配置规范"
summary: "YAML 配置结构、全局/终端/主题/插件字段、继承、秘密引用与校验"
type: spec
status: current
order: 3
updated: 2026-12-26
tags: [config, profile]
related: [02-architecture, 04-config-system]
---
```

已精简/删除的文档：旧 UI 设计规范（硬性原则收敛到 [AGENTS.md](../AGENTS.md) §3 与 [01-product-principles.md](01-product-principles.md)）、Release 体积优化（历史数据见 CHANGELOG）、旧调研/编辑器文档（`06-profile-editor`、`10-library-selection`、`11-roadmap-risks`、`12-research-sources`、`17-mcp-plugin-sdk-research`、`18-editor-options-research`）。

## 4. 推荐阅读顺序

1. [01 产品原则](01-product-principles.md) → [02 架构与核心契约](02-architecture.md)
2. [03 配置规范](03-profile-spec.md) → [04 配置系统](04-config-system.md)
3. [05 终端适配层](05-terminal-adapters.md) → [06 MCP Server](06-mcp-server.md) → [08 日志](08-logging.md)
4. [10 SDK、插件与 Hook](10-plugin-sdk.md) → [09 命名与安装布局](09-naming-and-packaging.md) → [11 i18n](11-i18n.md)

## 5. 关键决策摘要

| 领域 | 决策 |
| --- | --- |
| UI | GPUI（gpui-pre 0.3.12）；不引入 WebView/代码编辑器框架；设置与连接管理采用 Tabby 风格原生 GPUI UI；硬性原则见 AGENTS.md §3 |
| 核心形态 | 单用户本地 daemon；GUI / CLI / MCP Server 为薄客户端；CLI 与 MCP 共用 `crates/core-client` |
| 配置 | YAML 单格式；用户界面统一称「配置 / 配置和连接 / 配置文件」；保留注释的行级补丁保存 |
| 终端模型 | `alacritty_terminal` + `vte`；PTY `portable-pty`；SSH `russh`；串口 `tokio-serial`；Telnet 自研受控子集 |
| MCP | 本产品是 **MCP Server**；16 个工具；stdio 与 Streamable HTTP（Bearer Token）；可选内嵌 Core Streamable HTTP（`auto_start` 默认关，完整安全配置）；不做 MCP Client/管理面板；密钥读取硬禁止 |
| 插件体系 | **多目标插件**：Core / GUI / CLI target；官方内置插件随产品静态编译进对应目标（不加载动态库/任意第三方代码）；第三方保持外部进程 + `dotterm-sdk`；插件身份与操作 `source` 分离；权限默认拒绝、密钥硬禁止 |
| 内置插件 | `com.dotterm.builtin.logging`（Core 日志写盘/轮转 + GUI 录制段）；`com.dotterm.builtin.command-bar`（纯 GUI 插件：底部快速命令/输入栏，快捷命令数据归插件） |
| 秘密 | OS Keychain + `secret://` 引用；明文不进入 Profile/日志/错误/MCP/SDK/插件 |
| IPC | 本地 named pipe / Unix socket；长度前缀 UTF-8 JSON；共享内存数据面为可选加速（默认关闭，JSON 回退） |
| 外部 SDK | `crates/sdk`（`dotterm-sdk`）：异步主 API + 阻塞门面；插件运行时与 Target API；来源固定不可伪造 |
| 许可证 | Apache-2.0 |

## 6. 当前边界与已知限制

- 分屏暂缓；不做内置 AI 对话/聊天 UI；不做 SFTP 文件管理器（作为后续适配器评估）。
- 设置页部分 Tabby 字段因 Dotterm 无对应能力被裁剪（不渲染无效控件）。
- 内置插件静态编入目标二进制，不做第三方进程内/动态库插件；第三方插件通过外部进程与声明式贡献接入。
- 验证与待办状态以 [PROGRESS.md](PROGRESS.md) 为准。
