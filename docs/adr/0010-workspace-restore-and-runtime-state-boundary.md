---
id: 0010-workspace-restore-and-runtime-state-boundary
title: "Workspace 恢复与运行状态边界"
summary: "Profile 配置与运行状态边界及 Workspace 恢复保守策略"
type: adr
status: accepted
updated: 2026-12-26
related: [02-architecture, 03-profile-spec]
---

# ADR-0010：Workspace 恢复与运行状态边界


## 背景

需要区分“配置（Profile）”与“运行状态（Session/Workspace）”：Core 只管 Session，GUI 管标签排列；重启后哪些内容能恢复必须保守且有明确边界，避免把不确定状态写回配置或伪造恢复。

## 决策

1. Profile 不描述运行状态；运行状态不写回 Profile（P1/P2）。
2. Workspace 布局配置（侧栏宽度/折叠、底部栏高度、`restore_layout`）属于 `global.yaml` 的 `workspace` 段，由 GUI 读写，Core 不解释其语义；不新增 `kind: workspace`。
3. 当前打开标签、焦点、未保存草稿是纯运行时状态，不持久化到 Profile；是否恢复布局由 `workspace.restore_layout` 决定。
4. Core 运行事实持久化默认落在统一数据根的状态目录 `<data-root>/state`（`docs/09` §4；`--state-dir`/`DOTTERM_STATE_DIR` 可覆盖）：`runtime-state.json` 原子写入会话元数据（id、profile_id、connection_type、profile_revision、workspace.active_session_ids）；可选写入 `runtime.restore.include_scrollback` 会话的纯文本 `scrollback`（仅优雅退出捕获，受 `max_scrollback_mb` 限制，硬上限 16 MiB，不写日志）。仍不在未声明/超出数据布局的目录写状态；`--restore-sessions` 保持显式 opt-in。
5. 恢复（`runtime.restore`）保守策略：仅当 Profile 仍可解析且 `runtime.restore.enabled` 为 true 时才重新打开新 Session；`Closed`/缺失/未启用 Profile 跳过；不恢复布局。开启 `include_scrollback` 且存在持久化文本时，Core 将其回注到新 Session 的终端历史；客户端通过 `session.history` 能力获取视口上方历史行并在本地滚动缓冲中恢复显示（可见网格仍来自 `session.snapshot`）。旧 Core 无该能力时 GUI 跳过，不报错。优雅退出先保存关闭前会话集合与 scrollback 并冻结逐事件覆盖。

## 后果

- Core 不会在未声明目录写状态；恢复失败不会影响其它 Profile。
- GUI 与 Core 的状态职责清晰，多客户端共享布局留待后续评估。

## 验证

- `cargo test -p dotterm-core`：`runtime_state_persists_session_metadata_and_updates_on_close`、`graceful_shutdown_preserves_restore_snapshot_in_state_file`、`restore_reopens_only_profiles_with_restore_enabled`、`session_history_and_scrollback_restore_roundtrip`；`cargo test -p dotterm-terminal-model`（`history_snapshot_exports_scrollback_only_and_honors_max_lines`、`scrollback_text_includes_history_and_viewport_and_is_byte_bounded`）；`cargo test -p dotterm-terminal-render`（`seed_history_restores_scrollback_from_core_history_and_preserves_across_snapshot`）；`scripts/runtime/run-windows-lifecycle.sh` 校验状态文件内容。
