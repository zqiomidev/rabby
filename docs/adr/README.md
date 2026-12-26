# 架构决策记录（ADR）

本目录记录架构决策（ADR = Architecture Decision Record）：每篇保持简短，正文固定 `## 背景`、`## 决策`、`## 后果`、`## 验证` 四节，元信息写在 front matter；ADR 追加后不重排编号，与 `docs/` 现行设计文档冲突时以现行文档为准并更新/废弃 ADR。索引表由 `cargo run -p dotterm-docs -- --write` 自动生成，不要手改。

<!-- ADR_INDEX:START -->

| 编号 | 决策 | 摘要 | 状态 | 日期 |
| --- | --- | --- | --- | --- |
| 01 | [GPUI / GPUI Kit 版本与 GUI 后端退出条件](01-gpui-version-and-exit-criteria.md) | 固定 GPUI 与 gpui-kit 版本，明确 GUI 后端退出条件与验证门槛 | 已接受（阶段 0 实机目标待完整验证） | 2026-12-26 |
| 02 | [Terminal Model 与线程所有权](02-terminal-model-and-ownership.md) | 使用 alacritty_terminal + vte，并明确 Terminal Model 线程所有权 | 已接受 | 2026-12-26 |
| 03 | [IPC 协议与版本策略](03-ipc-protocol-and-versioning.md) | 同用户长度前缀 JSON IPC 协议、版本协商与事件流策略 | 已接受 | 2026-12-26 |
| 04 | [Profile Schema 与继承语义](04-profile-schema-and-inheritance.md) | YAML-only Profile Schema、继承合并与结构校验语义 | 已接受 | 2026-12-26 |
| 05 | [SSH known_hosts 与认证策略](05-ssh-known-hosts-and-auth.md) | SSH 主机密钥校验、认证方式、ProxyJump 与转发策略 | 已接受 | 2026-12-26 |
| 06 | [Windows 子进程生命周期](06-windows-child-process-lifecycle.md) | 使用 Job Object 管理 Windows PTY/WSL 子进程生命周期 | 已接受 | 2026-12-26 |
| 07 | [MCP Server 认证、工具权限与审计](07-mcp-server-auth-tool-permissions-audit.md) | MCP Server 认证、工具权限、审计与 Core 内嵌 HTTP 安全配置 | 已接受（Token/权限部分实现中） | 2026-12-26 |
| 08 | [主题 Token 与字体分发](08-theme-tokens-and-fonts.md) | 主题 Token 分组、内置主题与字体分发策略 | 已接受 | 2026-12-26 |
| 09 | [应用许可证与第三方代码政策](09-license-and-third-party-policy.md) | Apache-2.0 许可证与第三方代码/资产政策 | 已接受 | 2026-12-26 |
| 10 | [Workspace 恢复与运行状态边界](10-workspace-restore-and-runtime-state-boundary.md) | Profile 配置与运行状态边界及 Workspace 恢复保守策略 | 已接受 | 2026-12-26 |
| 11 | [真实设备与真实服务器测试矩阵（限制说明）](11-real-device-test-matrix.md) | 真实设备与真实服务器测试矩阵的分档记录与限制说明 | 已接受（持续更新） | 2026-12-26 |

<!-- ADR_INDEX:END -->
