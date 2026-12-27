---
id: 07-mcp-server-auth-tool-permissions-audit
title: "MCP Server 认证、工具权限与审计"
summary: "MCP Server 认证、工具权限、审计与 Core 内嵌 HTTP 安全配置"
type: adr
status: accepted
status_note: "Token/权限部分实现中"
updated: 2026-12-27
related: [06-mcp-server]
---

# MCP Server 认证、工具权限与审计

## 1. 背景

产品对外只做 **MCP Server**（供外部 Agent 驱动终端），不做 MCP Client。MCP Server 是独立进程，本质是 Core 的薄客户端；若被未授权访问或工具权限配置错误，可能造成任意命令执行或密钥泄露。

修订（2026-12-25，用户新决策）：允许 Core 在 `global.mcp_server.http.auto_start: true`（默认 false）时**进程内嵌**运行 Streamable HTTP 监听，复用 `crates/mcp-server` 共享库并通过本地 IPC 自连保持 `source=mcp` 与单一操作层；新增 IP/CIDR allow/deny、可信代理、Host/Origin、请求体/并发/超时/限速等 `global.yaml` 可配置安全项，鉴权/权限/审计与脱敏原则不变；stdio 由 `dotterm mcp` 提供（2026-12-26 起独立 MCP 可执行程序已移除，HTTP 仅由 Core 内嵌提供）。当前契约以 `06-mcp-server.md` §4 与 `03-profile-spec.md` §12.1 为准。

## 2. 决策

1. 方向：Core 不内置 MCP Client 运行时，也不提供 MCP Client 协议方法/事件（`mcp.invoke`/`mcp.status` 及其事件已移除）；本产品只做 MCP Server。`crates/mcp-server` 基于 `rmcp` 提供 MCP 工具/传输实现（stdio 由 `dotterm mcp` 复用，Streamable HTTP 由 Core 内嵌复用；状态与控制走 `mcp.httpStatus`/`mcp.httpControl`，返回 `Response::McpHttpStatus`）。
2. 单一操作层：MCP Tool 与 CLI 都薄适配 `crates/core-client` 的 canonical operations（参数、默认值、校验、结果、错误码一致）；`source` 由适配器固定（CLI=`cli`、MCP=`mcp`），不可伪造。
3. 认证：stdio 视为本地宿主信任边界；Streamable HTTP 默认仅绑定 `127.0.0.1`，**必须**配置 `global.mcp_server.http.auth.token_secret`（`secret://`），请求携带 `Authorization: Bearer <token>`，常量时间比较，缺失/错误返回 401 且不泄露细节；非 loopback 必须显式配置并提示风险（首版不做 TLS 终结）。
4. 工具权限：默认允许全部读写工具；优先级 **硬禁止（密钥读取）> deny > allow 白名单 > default(allow/deny)**；`allow` 非空时仅允许列出的 Tool；拒绝返回结构化 `mcp_tool_not_allowed`。任何配置都不能经 MCP 读取 `secret://` 明文、Token 或密钥。
5. 进程边界：MCP Server 不直接读盘、不访问 PTY/文件、不启动 Core；Core 未运行时返回 `core_unavailable`。MCP 退出默认不关闭 Session（`--close-on-exit` 可选）。
6. 审计：`session.input`/`command.run` 经 Core 单一入口并记录 `source=mcp`、目标、字节数与结果；日志不含秘密与 Token。

## 3. 后果

- MCP 与 CLI 行为一致、错误码统一；权限矩阵必须由单元测试覆盖。
- 需要持续维护 HTTP 认证、Body 上限、超时/取消语义与审计脱敏测试。

## 4. 验证

- `cargo test -p dotterm-mcp-server` 与 `scripts/e2e/run-mcp-server-e2e.sh`（真实 rmcp 客户端握手/调用）；Core 能力门控与 `mcp.httpStatus`/`mcp.httpControl` 测试。Token/权限/共享操作层为待完成项。
