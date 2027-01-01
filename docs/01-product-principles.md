---
id: 01-product-principles
title: "产品原则与范围"
summary: "Rabby 定位、核心原则、范围边界与明确不做项"
type: guide
status: current
order: 1
updated: 2026-12-31
---

# 产品原则与范围

## 1. 产品定位

**Rabby — 轻量、开源、以配置文件为控制面的本地终端工作台**。

- 单用户本地运行，无服务端、无数据库、无账号体系；配置是普通 YAML 文件，可 Git 版本化。
- **Core daemon 是唯一事实来源**；GUI / CLI / MCP Server 都是薄客户端。
- 复用成熟库（`alacritty_terminal` + `vte`、`russh`、`portable-pty`、`tokio-serial`、`rmcp`、GPUI），应用只做产品胶水。
- 设置与连接管理采用 **Tabby 风格的全量设置 UI**（GPUI 原生）：顶栏「设置」胶囊打开设置页，含「配置和连接」、外观/终端/MCP 等页面；不再以 YAML 编辑器作为主配置交互；无内置代码编辑器。

## 2. 核心原则

### P1：配置文件驱动（YAML 单格式）

- 用户可持久化配置都落到配置文件（`<data-root>/profiles/*.yaml` 与 `global.yaml`）；仅支持 YAML，不支持 TOML。
- 用户界面统一称「配置 / 配置和连接 / 配置文件」；协议与内部数据结构沿用 `Profile` 命名。
- 保存使用保留注释的行级补丁，不破坏用户手写注释；写入经 Core 乐观锁（revision）。
- 非持久化运行状态（光标/临时选区/未保存草稿等）不强制回写配置。

### P2：Core 是唯一事实来源

- Core 持有 Registry、Session、Terminal Model、事件总线与审计；GUI/CLI/MCP/SDK/插件均经 Core 操作，不直接读写 PTY/终端模型/Profile 文件。
- 客户端断线不中断 SSH/PTY/WSL/串口/Telnet 会话；重连后按事件序号恢复视图。
- MCP 身份是 **MCP Server**（stdio / Streamable HTTP，可选内嵌 Core HTTP），不做 MCP Client。

### P3：声明式配置，不嵌任意业务脚本

- 不向 Core/GUI 注入任意 Lua/JS 脚本或第三方动态库代码。
- 扩展通过**可安装插件体系**提供：`kind: external` 独立进程 + `rabby-sdk` + 声明式贡献；`kind: wasm` 单个 `.wasm` 模块在 Core 内嵌 Wasmtime 沙箱运行（无 UI 贡献）；日志录制与底部命令栏是 Core/GUI 原生功能，不再是插件。
- 插件身份（plugin_id + target）与操作来源 `source` 分离：内置 GUI/CLI 插件以 `gui`/`cli` 来源执行，内置 Core 插件在 Core 内部执行，外部插件进程使用 `plugin` 且由 Core 强制固定。

### P4：复用成熟库

- 终端解析/模型：`alacritty_terminal` + `vte`；PTY：`portable-pty`；SSH：`russh`；串口：`tokio-serial`；MCP：官方 `rmcp`；UI：GPUI（`gpui-pre 0.3.12`）+ `gpui-kit`；配置：Serde + YAML；日志：`tracing` + 自研轮转/高亮。
- 不自研 ANSI/VT 状态机、不引入 WebView/CodeMirror 等新编辑器栈。

### P5：设置与配置 UI 统一在设置页

- 顶栏「设置」胶囊打开内置设置主内容区视图（不占用标签位；Esc/Ctrl+W/点击终端返回），左侧 13 项分类：常规（基础 / 关于与帮助 Tab）、外观、配置和连接、终端、配置同步、快捷键、插件、配置文件、会话日志、高亮、快速命令、触发器、MCP。
- 无传统独立设置窗口/侧边栏/内置代码编辑器；只保留主流程必需控件，次要操作放菜单/tooltip/hover。
- 连接选择器、快速连接、SSH 密码框、串口波特率选择统一为 Tabby 顶部浮层风格；选择器无右键菜单。
- 状态栏右侧操作段固定顺序为 `[插件更多（如有）] → [SFTP 文件（仅 SSH）] → [命令栏显隐] → [日志录制] → [外部插件状态段（如有）] → [修改波特率（仅串口）] → [重新连接（最右）]`（受功能总开关关闭而省略的原生段不占位，详见 docs/12 §4；SSH 会话通过「SFTP 文件」打开右侧文件侧边栏）；日志录制调用 Core 原生 `session.logging`，底部快速命令/输入栏为 GUI 原生功能（快捷命令数据存于 Core 管理的 `kind: quick-commands` Profile，经 `profile.*` RPC 读写 `profiles/` YAML），终端输出触发器由 Core 管理的独立 `kind: triggers` Profile 承载并在会话内自动响应；SFTP 由 Core 统一后端、GUI 仅展示与请求（docs/15）。
- 秘密（Keychain、SSH 密码/passphrase、MCP Token、`secret://` 解析值）永远不进入界面明文、日志、错误、MCP/SDK/插件载荷。

## 3. 用户任务

- 从配置选择器/快速连接快速打开 SSH、本地 Shell、WSL、串口、Telnet 会话；
- 多标签会话管理、焦点同步、断线重连、滚动历史恢复；
- 通过设置 UI 管理连接（新建/编辑/复制/删除、SSH 密码记忆、串口波特率选择）与全局配置；
- 使用底部快速命令/输入栏发送命令，使用快捷键与命令面板；
- 通过 CLI / MCP Server / SDK 批量编排终端；外部 Agent 通过 MCP 工具驱动终端。

## 4. 明确不做

| 不做 | 原因 |
| --- | --- |
| MCP Client / 外部 MCP Server 聚合 / 聊天 UI | 产品只做 MCP Server 供 Agent 驱动终端 |
| 内置代码编辑器 / WebView 编辑器 / 侧边栏 / 外部编辑器配置 | 已按用户决定移除；统一使用设置 UI 与系统默认文件夹打开方式 |
| 任意脚本注入 Core / 第三方动态库插件 | 安全边界与可校验性；外部插件独立进程、WASM 插件沙箱执行（内存/fuel/超时、零 host 导入） |
| 自研 ANSI/VT / 完整终端模拟器 | 非差异化且易错 |
| 多用户远程 Core / 云端托管账号体系 | 单用户本地 daemon 定位，无账号/云端服务；配置同步仅支持用户自选本地同步文件夹或 WebDAV 同步用户 Profile YAML（见 [14-config-sync.md](14-config-sync.md)） |
| 内置 AI 对话 | 超出当前范围，未来单独评估 |
| 插件市场 / 在线商店 | 先稳定插件 Target/SDK 与本地分发 |

## 5. 当前范围与暂缓

- **已交付/本期**：Core + GUI/CLI/MCP Server；YAML 配置与配置同步（文件夹/WebDAV，[14-config-sync.md](14-config-sync.md)）；Tabby 风格设置 UI / 配置和连接；连接选择器 + SSH 快速连接/密码框/串口波特率；PTY/SSH/WSL/Serial/Telnet；MCP 34 工具（含 SFTP/SCP 与可选的会话历史/日志检索，未开启日志访问时 31 个；stdio/HTTP/可选内嵌）；SDK 全量覆盖；Core 内嵌 WASM 插件运行时与原生日志/命令栏；SSH 会话的 SFTP 文件侧边栏与 CLI/MCP 的 SFTP/SCP 文件传输（目录浏览、上传/下载、拖拽、传输管理、SCP v1 复制，见 docs/15）；分模块 GUI e2e。
- **暂缓/后续**：终端分屏；三平台实机矩阵完善；读屏人工复核；MCP 流式通知/Resources；插件市场与多语言绑定；SSH 高级认证实机项（Pageant/agent 等）。
