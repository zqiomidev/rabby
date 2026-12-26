---
id: 03-ipc-protocol-and-versioning
title: "IPC 协议与版本策略"
summary: "同用户长度前缀 JSON IPC 协议、版本协商与事件流策略"
type: adr
status: accepted
updated: 2026-12-26
related: [02-architecture]
---

# IPC 协议与版本策略

## 1. 背景

Core 是本机单实例守护进程，GUI、CLI、MCP Server 均通过本地 IPC 访问它。协议需要可调试、可演进、支持多客户端与事件流，并在 Core 重启/断线后让客户端明确恢复。

## 2. 决策

1. 传输：`interprocess` 本地 socket（Unix domain socket 权限 `0600` / Windows 命名管道 owner-only DACL）；Core 用文件锁保证单实例。
2. 帧格式：`u32 little-endian` 长度前缀 + UTF-8 JSON（`protocol::Message`），单帧上限 8 MiB；终端输出走 snapshot/delta 分块，不塞入巨型单帧。
3. 版本协商：`system.hello` 交换 `protocol_version` 与 `capabilities`；新增字段/variant 保持向后兼容（如旧 `Request::McpInvoke/McpStatus` 仍可反序列化，Core 返回 `unsupported_capability`），破坏性变更必须提升版本并在握手时拒绝不匹配客户端。
4. 事件：`profile.changed/diagnostics`、`session.created/stateChanged`、`terminal.delta`、`core.shutdown` 等经广播总线送达所有已连接客户端；每客户端有独立有序出站队列。
5. 重连语义：客户端按 `last_seq + 1` 请求增量或 snapshot；Core 广播 `core.shutdown` 后限时关闭会话再退出。客户端重连（GUI/CLI ↔ Core）与传输重连（Core ↔ SSH/Serial/Telnet）严格区分，本地 PTY/WSL 不重连。

## 3. 后果

- 协议可读、易脚本化（CLI 直接输出 JSON），升级以追加为主。
- JSON 文本带宽高于二进制；大输出场景依赖 delta 合并与 snapshot 回退，必要时可后续引入 CBOR/Postcard 并保留版本协商。

## 4. 验证

- `crates/protocol` 序列化往返与旧 payload 兼容测试；`apps/core` 双 IPC 客户端集成测试；`scripts/e2e/run-core-e2e.sh`。
