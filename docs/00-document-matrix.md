# Profile-First Terminal：文档矩阵

> 版本：0.1（设计草案）
> 日期：2026-12-23
> 目标：用一套可评审、可实现、可验证的设计，约束后续 Rust 工程实现。

## 1. 一句话定义

一个以 **Profile（配置文件）为唯一控制面** 的轻量级、开源终端工具：GUI、CLI 是独立客户端，连接与运行状态由常驻 Core 进程持有；所有可持久化配置都落到普通文件，可直接手工编辑与 Git 版本化。以最小可用闭环为 MVP，按依赖顺序分阶段扩展。

## 2. 文档矩阵

| 编号 | 文档 | 核心问题 | 主要读者 | 状态 |
| --- | --- | --- | --- | --- |
| 00 | 文档矩阵 | 先看什么、每篇负责什么 | 全员 | 已定稿 |
| 01 | 产品原则与范围 | 做什么、不做什么、MVP 边界 | 产品、设计、研发 | 已定稿 |
| 02 | 架构与核心契约 | Core/GUI/CLI/MCP 如何分离、IPC 与事件模型 | 架构、后端、客户端 | 已定稿 |
| 03 | UI 设计规范 | 四个区域、交互状态、键盘与布局 | 设计、GUI | 已定稿 |
| 04 | Profile 规范 | YAML 字段、继承、连接类型、秘密引用 | 全栈、用户 | 已定稿 |
| 05 | 配置系统 | 加载、合并、校验、热更新、回滚 | Core、CLI | 已定稿 |
| 06 | Profile 编辑器 | 语法高亮、大纲、诊断、补全、保存 | GUI、编辑器 | 已定稿 |
| 07 | 终端适配层 | PTY、VT、SSH、WSL、串口、Telnet 的关键节点 | 后端、测试 | 已定稿 |
| 08 | MCP Server | 本产品作为 MCP Server 对外提供 Agent 工具、认证、权限与审计 | 后端、安全 | 已定稿 |
| 09 | 主题与设计令牌 | 颜色、字体、间距、ANSI、可访问性 | 设计、GUI | 已定稿 |
| 10 | 开源库选型 | 用什么库、为什么、风险与替代方案 | 架构、研发 | 已定稿 |
| 11 | 实施路线与风险 | 先验证什么、如何分阶段落地 | 项目负责人 | 已定稿 |
| 12 | 调研来源 | 一手资料与事实依据 | 评审者 | 已定稿 |
| 13 | 日志记录与高亮 | 时间戳/轮转、日志分类、正则高亮规则 | 后端、GUI、测试 | 设计稿（低优先级） |
| 14 | 命名与安装布局 | Dotterm 品牌、crate/二进制命名、安装目录与 PATH | 全员 | 已拍板 |
| 15 | 外部 SDK、插件与 Hook | 稳定 SDK 契约、插件 Manifest/权限、Hook 事件与兼容性 | 架构、后端、插件作者 | 已实现 Phase 0/1（SDK）与 Phase 2/3 v1（插件/Hook） |
| 16 | 国际化（i18n） | locale 资源、解析优先级、热切换、错误码与翻译边界 | GUI、测试 | 已实现 |
| 17 | MCP Server / CLI 插件化与 SDK 统一调研 | MCP 能否作为内置插件、是否用 SDK 重写、CLI 是否插件化 | 架构、后端、安全 | 调研完成（2026-12-25，不改协议） |
| 18 | 外部/独立编辑器选型调研 | 外置编辑器、轻量开源编辑器与独立窗口方案比较 | 架构、GUI、产品 | 调研完成（2026-12-25） |
| 19 | Release 二进制体积裁剪实测 | release profile 组合、feature 统一与最终发布体积 | 构建、发布、架构 | 已实测并落地配置（2026-12-25） |

## 3. 推荐阅读顺序

### 产品与设计

1. 01 产品原则

1. 03 UI 设计规范

1. 09 主题与设计令牌

### 架构与研发

1. 02 架构与核心契约

1. 04 Profile 规范

1. 05 配置系统

1. 07 终端适配层

1. 08 MCP Server

1. 10 开源库选型

1. 11 实施路线与风险

## 4. 关键决策摘要

| 领域 | 决策 |
| --- | --- |
| UI 基座 | GPUI；优先评估 `gpui-kit` 以固定匹配的 GPUI 版本并复用 Editor/Dock/主题 |
| 核心形态 | 单用户本地 daemon；GUI、CLI、MCP Server 均为薄客户端；CLI 与 MCP Server 共用共享操作层 |
| 配置 | YAML 单格式（不再支持 TOML），Schema 与语义校验统一 |
| 终端模型 | `alacritty_terminal` + `vte`；不自行实现 ANSI/VT 状态机 |
| 本地进程 | `portable-pty`，Windows 使用 ConPTY；WSL 连接复用 `wsl.exe` |
| SSH | `russh`；保留系统 `ssh` 作为早期兼容后端的可选验证路径 |
| 串口 | `tokio-serial` |
| Telnet | Tokio TCP + 受控 Telnet 子集（IAC/NAWS/TTYPE/NVT） |
| MCP | 官方 `rmcp`；本产品作为 **MCP Server** 向外部 Agent 提供受控终端工具；HTTP 需 Bearer Token；工具级 allow/deny 权限；密钥读取硬禁止；不做 MCP Client 与管理面板 |
| 秘密 | OS Keychain；Profile 只保存 `secret://` 引用 |
| IPC | `interprocess` 本地 socket；长度前缀 + UTF-8 JSON 起步，保留二进制协议演进空间 |
| 主题 | 语义 Token + ANSI 调色板；主题本身是 Profile |
| 外部 SDK | `crates/sdk`（`dotterm-sdk`）：基于 `core-client` 的稳定异步 Rust SDK；固定来源 `sdk`/`plugin`；能力门控版本协商；插件 Host 与 Hook 为 Phase 2/3（docs/15） |
| 许可证 | 首选 Apache-2.0/MIT；避免在未决策前复制 Zed GPL 代码 |

## 5. 尚未钉死的实现细节

以下内容必须在阶段 0 用真实代码验证，再写入正式 ADR。**第一优先是 GUI 地基生死线**——它不成立，其余设计全部落空：

1. **GUI 地基生死线（阶段 0 首要门槛）**：GPUI 自定义终端 Element 的字形渲染、宽字符/emoji/连字、中文 IME、高 DPI cell 取整、选区与透明叠加；100k 行输出的帧率与背压。此项不通过，不得进入功能开发，须先评估 GPUI 固定提交与最小补丁，仍阻塞则重新评估 GUI 后端。
2. `gpui-kit` 与目标 GPUI 版本的精确组合、Windows 构建链、Linux Vulkan/Wayland 行为。
3. `gpui-kit` Editor 对 YAML 的 Tree-sitter grammar、折叠、IME、撤销和诊断 API 实际可用性。
4. `russh` 的 known_hosts（hashed/revoked/cert-authority）、ProxyJump、keyboard-interactive 2FA、Windows agent 行为。
5. MCP Server 的 Streamable HTTP 认证（Token）、工具权限校验与 Agent 侧互操作（rmcp/外部 MCP Host）。
6. Core 终端模型跨线程所有权、输出背压、滚动缓冲区内存预算。
7. JSON Pointer → YAML 源码行列映射，以及 `extends` 合并后字段来源跨文件的诊断归属。
8. WSL 适配器在 Windows 11 + WSL2 下的路径/环境/进程树清理行为。

这些是“待验证”，不是“已证明不可行”。
