---
id: PROGRESS
title: "开发进度"
summary: "当前开发快照、已完成模块、待办与验证命令（唯一进度真相源）"
type: progress
status: current
order: 90
updated: 2026-12-26
---

# 开发进度

> 唯一进度与待办记录。每轮开发/合并结束后更新本页；历史变更见 [CHANGELOG.md](../CHANGELOG.md)。文档入口见 [00-document-matrix.md](00-document-matrix.md)。

## 当前快照（2026-12-26）

- **分支/状态**：`master` 本地（未推送；未经用户明确指示不 push）。已线性合入：Tabby 设置/配置和连接/选择器/快速连接（`566b7ec`）、MCP 共享库收口（`9fde09a`）、多目标插件后端 + 内置 logging/command-bar + SDK Target API（`aa6bc59`）、GUI 编辑器/侧栏残留清理（`b87631c`）、分模块 GUI e2e 脚本（`3a34ea5`）、文档精简与重排（`9729564` 等）。
- **进行中**：Agent 2（`../terminal-wt-2`，`feat/gui-plugin-statusbar`）— GUI Target 插件宿主、内置 command-bar/logging GUI 段、状态栏顺序、顶栏底栏按钮迁移、顶部浮层弹窗、插件设置页与禁用降级；未合并，尚未实机跑 GUI e2e。
- **已验证**：`cargo check --workspace --exclude dotterm-gui`、`cargo test --workspace --exclude dotterm-gui`、`cargo test -p dotterm-gui` 通过；plugin e2e 61 checks、core e2e 252 assertions、MCP e2e 22 tests 通过；设置→配置文件页原始 YAML 编辑区按用户要求暂不处理。

## 已完成功能

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| Core daemon | ✅ | session/PTY/SSH/WSL/Serial/Telnet、重连、持久化恢复/scrollback、插件 Host/Hook、内嵌 MCP HTTP、审计/安全边界 |
| CLI / MCP Server | ✅ | 共用 `crates/core-client`；MCP 16 工具，stdio 由 `dotterm mcp` 提供，HTTP 仅 Core 内嵌；独立 MCP 可执行程序已移除 |
| 外部 SDK | ✅ | `dotterm-sdk` 全量覆盖安全操作/事件、阻塞门面、`PluginClient`、`plugin_runtime`、Target API 重导出 |
| 多目标插件后端 | ✅ | `core`/`gui`/`cli` target；内置 `com.dotterm.builtin.logging`（Core 会话日志写盘/轮转/保留 + GUI 录制段 + CLI `logs`）与 `com.dotterm.builtin.command-bar`（GUI 契约）；禁用/热停用与 `plugin_disabled` |
| GUI 基础界面 | ✅ | Tabby 风格设置页、配置和连接管理、连接选择器/快速连接、SSH 密码/串口波特率浮层、标签/主题/搜索/IME/高 DPI、终端右键菜单、日志录制、底部命令栏 |
| GUI 插件化与状态栏调整 | 🟡 | Agent 2 开发中：GUI Target 宿主、command-bar 纯 GUI 插件、logging GUI 段、状态栏 `[插件更多?]→[命令栏显隐]→[日志录制]→[重连最右]`、弹窗统一顶部浮层、插件设置页展示/禁用降级 |
| 配置/文档/i18n | ✅ | YAML-only + 注释保留、便携数据目录、`zh-CN`/`en-US` 资源嵌入与热切换；文档编号 00–11 连续（UI 设计并入 AGENTS §3，Release 体积文档删除） |
| GUI e2e | 🟡 | `scripts/e2e/run-gui-e2e.ps1 -Module <name|all>` 分模块脚本已合入（smoke/terminal/command-bar/workspace/settings/connections/quick-connect/reconnect/status-bar/plugins[pending]）；待 Agent 2 合并后调坐标/启用 plugins 模块并实机跑全量 |

## 待办（按顺序）

1. 审查并线性合并 Agent 2（`feat/gui-plugin-statusbar`）到 master；跑 GUI 非 GPU/GPU 测试与源码结构测试。
2. 更新 `scripts/e2e/gui-e2e/`（坐标、状态栏新顺序、连接页新增 `conn-default-` 按钮、弹窗浮层、插件禁用降级、`plugins` 模块启用），构建 core/cli/gui 后由主 Agent **实机逐模块**调试；`run-all-e2e.sh` 按需改 `-Module all`。
3. 文档最终整理：按最终 UI/插件状态同步 `AGENTS.md`、`docs/02-architecture.md`、`docs/03-profile-spec.md`、`docs/10-plugin-sdk.md` 等与 `CHANGELOG.md`；保持文档精简，不再新增非必要文档。
4. 最终验证：`cargo check/test --workspace --exclude dotterm-gui`、`cargo test -p dotterm-gui --no-default-features`、`cargo test -p dotterm-gui`、core/MCP/SDK/plugin/compat e2e、GUI 模块 `all`；确认 `git status` 干净且未 push。
5. 已知限制/后续：分屏暂缓；真实中文 IME/读屏人工复核；macOS/Linux 实机；MCP 流式通知/Resources；拦截型 Hook；SSH 高级认证实机项。

## 常用验证命令

```bash
cargo check --workspace --exclude dotterm-gui
cargo test  --workspace --exclude dotterm-gui
cargo test  -p dotterm-gui --no-default-features
cargo test  -p dotterm-gui
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-plugin-e2e.sh
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-core-e2e.sh
SKIP_BUILD=1 BIN_DIR="D:/Workplace/Codes/.cargo-target/debug" bash scripts/e2e/run-mcp-server-e2e.sh
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
```

资源基线脚本见 `scripts/perf/`；WSL 实测脚本见 `scripts/runtime/`；打包布局见 `scripts/packaging/package-windows.sh` 与 [09-naming-and-packaging.md](09-naming-and-packaging.md)。
