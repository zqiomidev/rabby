---
id: 04-profile-schema-and-inheritance
title: "Profile Schema 与继承语义"
summary: "YAML-only Profile Schema、继承合并与结构校验语义"
type: adr
status: accepted
updated: 2026-12-26
related: [03-profile-spec, 04-config-system]
---

# Profile Schema 与继承语义

## 1. 背景

一切配置皆 Profile（P1），配置必须声明式、可校验、可继承、可热更新且不能变成脚本平台。Profile 不描述运行状态；秘密不得明文落盘。

## 2. 决策

1. 格式：MVP 仅启用 YAML；TOML 作为阶段 2 等价格式，共用同一 Rust 类型与 Schema。
2. 单一事实来源：Rust 模型（`crates/profile`）通过 `schemars` 生成 JSON Schema 2020-12，并用 `jsonschema` 做 L2 校验；L3 语义校验（SSH 字段组合、WSL 平台提示、快速命令参数、`secret://` 格式等）定位到 JSON Pointer/行列。
3. 分级校验 L1 语法 → L2 Schema → L3 语义 → L4 能力（可执行文件/串口/SSH 算法/MCP 可启动）。L4 只做连接前检查，不阻止保存 Profile。
4. 继承：`extends` 按顺序深度合并，先检测环并拓扑排序；Map 递归合并、List 默认替换、`quick_commands` 与 `mcp.servers` 按 `id` 合并；记录字段来源供诊断。
5. 保存：乐观锁（`expected_revision`）+ 同目录临时文件原子替换；文件监听驱动热更新并在失败时保留旧 revision。
6. 变量展开：`${env:NAME}`、受控 `${HOME}` 等；`secret://` 只在 Core 解析（OS keychain），Profile 与日志不出现明文。

## 3. 后果

- 统一 Schema 与诊断可被 GUI 编辑器、CLI、MCP Server 复用。
- L4 不阻塞保存，WSL Profile 在非 Windows 上仍可保存但标记不可用诊断。
- 继承需限制深度并拒绝脚本化语义。

## 4. 验证

- `cargo test -p profile -p profile-store`（解析、校验、继承、原子保存、热更新、冲突）；CLI/核心 Profile RPC 测试。
