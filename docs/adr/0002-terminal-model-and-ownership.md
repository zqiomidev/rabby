---
id: 0002-terminal-model-and-ownership
title: "Terminal Model 与线程所有权"
summary: "使用 alacritty_terminal + vte，并明确 Terminal Model 线程所有权"
type: adr
status: accepted
updated: 2026-12-26
related: [02-architecture, 05-terminal-adapters]
---

# ADR-0002：Terminal Model 与线程所有权


## 背景

终端输出解析与网格状态是高频、可变、带滚动历史的复杂状态；同时多个客户端（GUI/CLI/MCP）可附着同一 Session。需要明确解析器选型、状态归属与并发模型，避免全局锁与跨线程所有权问题。

## 决策

1. 解析与模型使用 `vte` + `alacritty_terminal`（`Term`、Grid、scrollback、alternate screen、selection）；不自行实现 ANSI parser，不使用 `termwiz` 作为主模型。
2. 每个 Session 由一个 Terminal Actor 独占拥有终端模型与适配器：输入、resize、关闭、snapshot 都经 Actor 串行处理；若 `alacritty_terminal` 类型不能安全跨线程共享，采用一线程一会话 + `tokio::sync::mpsc`，不使用全局大锁。
3. 适配器只暴露原始字节（`TerminalIo`），不解析 ANSI；ANSI/VT 解析只在 Actor 内完成。
4. Actor 输出带单调递增 `seq` 的 `TerminalDelta`（16–32ms 合并）与携带同一 `seq` 的 `TerminalSnapshot`；环形缓冲有界，溢出时要求客户端重新 snapshot 恢复。
5. 滚动历史有界（`terminal.scrollback_lines` 等），持续输出下内存稳定。

## 后果

- 慢客户端只拖慢自己的事件消费（有界 channel / lag 丢弃旧 delta），不阻塞 Actor 与其它客户端。
- snapshot 与 delta 通过同一串行队列衔接，保证不丢、不重、不撕裂。
- 适配器实现简单、可跨平台单测；终端语义的 fixture 测试集中在 `terminal-model`/`session`。

## 验证

- `cargo test -p session -p terminal-model` 覆盖网格、滚动、宽字符/样式、delta seq 单调与背压。
- 10 会话并发输出压力测试（`scripts/runtime/run-ssh-stress.sh`）验证吞吐、有界 ring 与 RSS 稳定。
