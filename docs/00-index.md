---
id: docs-index
title: "Rabby 文档索引"
summary: "文档规范、自动索引、阅读顺序、关键决策摘要与当前边界"
type: index
status: current
updated: 2026-12-26
tags: [docs, index]
---

# Rabby 文档索引

## 1. 说明

索引表由脚本自动生成，不要手改表格内容。更新文档头部元信息后运行 `cargo run -p rabby-docs -- --write`，提交前运行 `cargo run -p rabby-docs -- --check`。进度与待办见 [PROGRESS.md](PROGRESS.md)，历史变更见 [CHANGELOG.md](../CHANGELOG.md)，UI 交互硬性原则见 [AGENTS.md](../AGENTS.md) §3。

Rabby 是一个轻量、开源、以配置文件为控制面的本地终端工作台：Core daemon 是唯一事实来源，GUI / CLI / MCP Server 是薄客户端；连接、会话与插件扩展由 Core 统一持有。

## 2. 文档索引

<!-- DOC_INDEX:START -->

| 编号 | 文档 | 摘要 | 状态 | 更新 |
| --- | --- | --- | --- | --- |
| 01 | [产品原则与范围](01-product-principles.md) | Rabby 定位、核心原则、范围边界与明确不做项 | 当前 | 2026-12-30 |
| 02 | [架构与核心契约](02-architecture.md) | Core/GUI/CLI/MCP 进程边界、会话模型、IPC、性能与安全边界 | 当前 | 2026-12-30 |
| 03 | [Profile / 配置规范](03-profile-spec.md) | YAML 配置结构、全局/终端/主题/同步/插件字段、继承、秘密引用与校验 | 当前 | 2026-12-30 |
| 04 | [配置系统](04-config-system.md) | YAML 加载、合并、校验、热更新、保存、乐观锁与配置同步 | 当前 | 2026-12-29 |
| 05 | [终端适配层](05-terminal-adapters.md) | Local PTY、SSH、WSL、Serial、Telnet 适配器契约与测试边界 | 当前 | 2026-12-29 |
| 06 | [MCP Server](06-mcp-server.md) | 对外 MCP Server 的 28 个工具、stdio 与内嵌 HTTP、安全配置与权限审计 | 当前 | 2026-12-29 |
<<<<<<< HEAD
| 07 | [主题与设计令牌](07-theme-design.md) | 主题 Profile、语义 Token、图标与 ANSI 调色板、metrics 尺寸令牌、密度与可访问性 | 当前 | 2026-12-29 |
| 08 | [日志记录与高亮](08-logging.md) | 调试/会话日志格式、轮转保留、正则高亮与原生 logging 架构 | 当前 | 2026-12-30 |
=======
| 07 | [主题与设计令牌](07-theme-design.md) | 主题 Profile、语义 Token、图标与 ANSI 调色板、metrics 尺寸令牌、密度与可访问性 | 当前 | 2026-12-30 |
| 08 | [日志记录与高亮](08-logging.md) | 调试/会话日志格式、轮转保留、正则高亮与原生 logging 架构 | 当前 | 2026-12-29 |
>>>>>>> 48a649c (feat(guard): 新增仓库守护与文档/目录/i18n 校验)
| 09 | [命名与安装布局](09-naming-and-packaging.md) | Rabby 命名规范、安装布局、统一数据目录与打包分发 | 当前 | 2026-12-29 |
| 10 | [SDK、插件与 Hook](10-plugin-sdk.md) | 外部 SDK 覆盖、外部进程与 Core 内嵌 WASM 插件、权限审计与 Hook | 当前 | 2026-12-29 |
| 11 | [国际化（i18n）](11-i18n.md) | 语言资源、locale 解析优先级、热切换与测试约束 | 当前 | 2026-12-30 |
| 12 | [UI 设计规范](12-ui-design.md) | 居中分组卡片、图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）、即时生效无冗余保存按钮、全令牌化零硬编码、表单行/控件/分页/信息密度与控件有效性规范 | 当前 | 2026-12-30 |
| 13 | [Rabby 优化账本（Optimization Ledger）](13-optimization-ledger.md) | 跨任务工程、流程、文档、Skill 与架构优化项的持续记录与决策清单 | 当前 | 2026-12-30 |
| 14 | [配置同步（文件夹与 WebDAV）](14-config-sync.md) | 用户 Profile YAML 的文件夹/WebDAV 双向同步：global.sync 配置、三方清单、冲突、密钥与 Core/GUI 契约 | 当前 | 2026-12-29 |
| 15 | [SFTP 文件侧边栏与 SCP 文件复制](15-sftp.md) | 仅 SSH 会话的 Core SFTP v3 与 SCP v1 后端、RPC/事件/错误码、安全与传输边界，以及 GUI 侧边栏、CLI/MCP 命令 | 当前 | 2026-12-30 |
| 16 | [仓库守护校验（Repo Guard）](16-repo-guard.md) | rabby-guard 仓库级守护：源码行数 ratchet、GUI 样式红线、主题令牌消费、操作目录/CLI/MCP/文档一致性及 pre-commit/CI 接入 | 当前 | 2026-12-30 |
| — | [开发进度](PROGRESS.md) | 当前开发快照、已完成模块、待办与验证命令（唯一进度真相源） | 当前 | 2026-12-29 |

<!-- DOC_INDEX:END -->

架构决策记录见 [adr/00-index.md](adr/00-index.md)；ADR 只增不改（两位编号不重排），现行文档描述当前系统，两者冲突时以现行文档为准并更新/废弃对应 ADR。

## 3. 文档规范

- **命名**：文档目录索引固定为 `00-index.md`（`docs/00-index.md`、`docs/adr/00-index.md`）；内容文档 `NN-kebab-case.md`（两位序号；现行文档可随增删重排并同步引用，ADR 只增不改/不重排）；`PROGRESS.md` 固定名。小写 ASCII、连字符分隔，禁止空格/下划线。
- **元信息**：每个 `docs/**/*.md` 顶部必须有 YAML front matter，脚本据此生成索引与校验；正文不再重复维护“状态/相关文档”清单。
- **正文格式**：H1 必须与 front matter `title` 完全一致；H1 后直接进入 `## 1. ...`（中间不得插入说明块/状态块）；所有 H2 必须按 `## 1.`、`## 2.`… 连续编号，不得跳号/乱序。
- **两个索引文档**：`docs/00-index.md` 与 `docs/adr/00-index.md` 格式一致——固定 `id`（`docs-index` / `adr-index`）、`type: index`、不设 `order`、不列入内容索引表；各自的表格位于标记区块内且列格式相同（`编号 | 文档 | 摘要 | 状态 | 更新`），只能由 `cargo run -p rabby-docs -- --write` 生成。
- **ADR 结构**：正文固定四个二级章节，顺序为 `## 1. 背景`、`## 2. 决策`、`## 3. 后果`、`## 4. 验证`（由 `rabby-docs` 强校验，不得增删/改名）。
- **校验**：`cargo run -p rabby-docs -- --check` 校验命名、front matter、章节结构、`related` 引用、索引新鲜度、Markdown 本地链接，以及 `docs/07` 主题 token/图标/metrics 表与内置主题 YAML 区块一致性；失败非 0 退出（pre-commit、PR 轻量校验与 CI 已接入）。仓库级源码/样式/操作目录/i18n 守护见 [16-repo-guard.md](16-repo-guard.md)（`cargo run -p rabby-guard -- --check`）。
- **摘要**：`summary` 写一句话有效信息（建议 20–80 字、不超过 160 字），索引直接展示；禁止空值/换行。

Front matter 字段（`tools/docs` 读取并校验）：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `id` | 是 | 唯一 ID；内容文档等于文件名去掉 `.md`（如 `03-profile-spec`、`07-mcp-server-auth-tool-permissions-audit`）；索引文档固定 `docs-index` / `adr-index` |
| `title` | 是 | 文档标题（中文），显示在索引 |
| `summary` | 是 | 一句话摘要（单行、≤160 字），显示在索引 |
| `type` | 是 | 内容文档：`spec` / `guide` / `reference` / `process` / `progress`；ADR：`adr`；索引：`index` |
| `status` | 是 | 现行文档/索引：`current` / `draft` / `deprecated`；ADR：`proposed` / `accepted` / `deprecated` / `superseded` |
| `order` | 内容现行文档必填 | 索引排序序号，唯一；`PROGRESS.md` 固定 `90`；索引与 ADR 不设 |
| `updated` | 是 | 最后更新日期 `YYYY-MM-DD` |
| `status_note` | 否 | 状态补充（如“部分实现中”），索引状态列追加显示 |
| `tags` | 否 | 字符串数组，标签 |
| `related` | 否 | 关联文档 `id` 数组，必须指向存在的文档 |
| `decision_date` | 否 | ADR 决策日期 `YYYY-MM-DD`（当前索引显示 updated） |
| `supersedes` / `superseded_by` | 否 | ADR 替代关系，必须指向存在的文档 id |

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
| 终端模型 | `alacritty_terminal` + `vte`；PTY `portable-pty`；SSH `russh`（含基于 channel 的最小 SFTP v3 客户端，见 docs/15）；串口 `tokio-serial`；Telnet 自研受控子集 |
| MCP | 本产品是 **MCP Server**；28 个工具（含 SFTP/SCP 文件传输）；stdio 与 Streamable HTTP（Bearer Token）；可选内嵌 Core Streamable HTTP（`auto_start` 默认关，完整安全配置）；不做 MCP Client/管理面板；密钥读取硬禁止 |
| 插件体系 | **两类可安装插件**：`kind: external`（独立进程 + `rabby-sdk` + 声明式贡献）与 `kind: wasm`（单个 `.wasm`，Core 内嵌 Wasmtime 沙箱执行，无 UI 贡献、零 host 导入）；不加载 DLL；权限默认拒绝、密钥硬禁止 |
| 原生功能 | 会话日志写盘/轮转/保留（Core 原生 `session.logging` + CLI `logs`）、底部快速命令/输入栏与状态栏录制段/命令栏显隐段（GUI 原生，快捷命令数据存于 Core 管理的 `kind: quick-commands` Profile） |
| 秘密 | OS Keychain + `secret://` 引用；明文不进入 Profile/日志/错误/MCP/SDK/插件 |
| IPC | 本地 named pipe / Unix socket；长度前缀 UTF-8 JSON；共享内存数据面为可选加速（默认关闭，JSON 回退） |
| 外部 SDK | `crates/sdk`（`rabby-sdk`）：异步主 API + 阻塞门面 + 外部插件运行时；`crates/wasm-plugin-sdk`（WASM 插件 ABI SDK）；来源固定不可伪造 |
| 许可证 | Apache-2.0 |

## 6. 当前边界与已知限制

- 分屏暂缓；不做内置 AI 对话/聊天 UI；SFTP 文件侧边栏仅对 SSH 会话开放（见 [15 SFTP 文件侧边栏与 SCP 文件复制](15-sftp.md)）；CLI 提供 `rabby sftp` / `rabby scp`，MCP 提供 `sftp_*` / `scp_*` 工具；SCP v1 仅 CLI/MCP、无 GUI。
- 设置页部分 Tabby 字段因 Rabby 无对应能力被裁剪（不渲染无效控件）。
- 不做第三方动态库插件；外部插件以独立进程运行，WASM 插件以 `.wasm` 模块在 Core 内嵌 Wasmtime 运行且暂不提供 UI 贡献；日志录制与底部命令栏为原生功能。
- 验证与待办状态以 [PROGRESS.md](PROGRESS.md) 为准。
