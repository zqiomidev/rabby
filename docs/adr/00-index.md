---
id: adr-index
title: "架构决策记录（ADR）索引"
summary: "Dotterm 架构决策记录索引、ADR 写作规范与状态约定"
type: index
status: current
updated: 2026-12-26
tags: [docs, adr, index]
---

# 架构决策记录（ADR）索引

## 1. 说明

索引表由脚本自动生成，不要手改表格内容。更新 ADR 头部元信息后运行 `cargo run -p dotterm-docs -- --write`，提交前运行 `cargo run -p dotterm-docs -- --check`。文档总入口见 [../00-index.md](../00-index.md)。

ADR（Architecture Decision Record，架构决策记录）记录关键决策的背景、决策内容、后果与验证方式；ADR 只增不改、编号不重排，与 `docs/` 现行设计文档冲突时以现行文档为准并更新/废弃对应 ADR。

## 2. 决策索引

<!-- ADR_INDEX:START -->

| 编号 | 文档 | 摘要 | 状态 | 更新 |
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

## 3. ADR 规范

- **命名**：`docs/adr/NN-kebab-case.md`（两位递增编号，append-only 不重排）；`id` 等于文件名去掉 `.md`；本目录索引固定为 `00-index.md`（`id: adr-index`，不列入下表）。
- **元信息**：`id/title/summary/type: adr/status/updated` 必填；可选 `status_note`、`decision_date`、`tags`、`related`、`supersedes`、`superseded_by`。状态取值：`proposed` / `accepted` / `deprecated` / `superseded`。
- **正文结构**：固定四个二级章节，顺序为 `## 1. 背景`、`## 2. 决策`、`## 3. 后果`、`## 4. 验证`（工具强校验，不得增删/改名）；正文不再重复“状态/相关文档”列表；H1 与 front matter `title` 完全一致，H1 后直接进入 `## 1. 背景`。
- **生成与校验**：新增或修改 ADR 后运行 `cargo run -p dotterm-docs -- --write` 更新本页索引；提交前运行 `--check`。
