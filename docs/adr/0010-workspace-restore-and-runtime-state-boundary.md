# ADR-0010：Workspace 恢复与运行状态边界

- 状态：已接受
- 相关：`docs/02-architecture.md` §6/§7、`docs/04-profile-spec.md` §10、`crates/session/src/persistence.rs`

## 背景

需要区分“配置（Profile）”与“运行状态（Session/Workspace）”：Core 只管 Session，GUI 管标签排列；重启后哪些内容能恢复必须保守且有明确边界，避免把不确定状态写回配置或伪造恢复。

## 决策

1. Profile 不描述运行状态；运行状态不写回 Profile（P1/P2）。
2. Workspace 布局配置（侧栏宽度/折叠、底部栏高度、`restore_layout`）属于 `global.yaml` 的 `workspace` 段，由 GUI 读写，Core 不解释其语义；不新增 `kind: workspace`。
3. 当前打开标签、焦点、未保存草稿是纯运行时状态，不持久化到 Profile；是否恢复布局由 `workspace.restore_layout` 决定。
4. Core 运行事实持久化仅在显式配置 `--state-dir`/`DOTTERM_STATE_DIR` 时启用：`runtime-state.json` 原子写入会话元数据（id、profile_id、connection_type、profile_revision、workspace.active_session_ids）。
5. 恢复（`runtime.restore` 基础）保守策略：仅当 Profile 仍可解析且 `runtime.restore.enabled` 为 true 时才重新打开新 Session；`Closed`/缺失/未启用 Profile 跳过；不恢复布局与 scrollback（`include_scrollback` 等属阶段 3 永久恢复扩展）。优雅退出先保存关闭前会话集合并冻结逐事件覆盖。

## 后果

- Core 不会在未声明目录写状态；恢复失败不会影响其它 Profile。
- GUI 与 Core 的状态职责清晰，多客户端共享布局留待后续评估。

## 验证

- `cargo test -p dotterm-core`：`runtime_state_persists_session_metadata_and_updates_on_close`、`graceful_shutdown_preserves_restore_snapshot_in_state_file`、`restore_reopens_only_profiles_with_restore_enabled`；`scripts/runtime/run-windows-lifecycle.sh` 校验状态文件内容。
