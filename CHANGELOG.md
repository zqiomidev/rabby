# Changelog

### 2026-12-29（合并 9 个已完成功能/修复分支并发布 v0.1.0-beta.2）

- **功能合并**：通过集成 PR #22 线性合入 #13–#21 全部 9 个分支：设置页主内容区视图（移除设置标签）、会话日志文件名/时间戳模板与轮转分组、快速命令迁移为 Core 管理的 `kind: quick-commands` Profile、串口换行/波特率重连/滚动条宽度修复、文件夹与 WebDAV 配置同步（docs/14）、关闭 GUI 默认优雅退出 Core daemon、GitHub 自动更新检查/下载校验/优雅安装、SFTP 文件侧边栏与 Core SFTP v3/SCP v1/CLI/MCP 工具（docs/15，MCP 工具 28 项）、每用户唯一 daemon 与人类友好 CLI（`core`→`daemon`、默认人类文本 + 全局 `--json`、`rabby mcp --json`）。
- **冲突统一**：`Request::SystemShutdown` 统一为单一实现（能力声明/插件拒绝/审计/监听释放/CLI `daemon shutdown`），复用 auto-update 离线抑制逻辑并保留双方测试；CLI sftp/scp 适配默认人类文本与全局 `--json`；设置视图存量 `settings_ui.open` 全部改为 `is_open()`；主题 metrics 合并为 127 键；`docs/13` OPT 重编号（016/017 auto-update，018 config-sync，019 serial）；docs/00–15 与脚本/e2e 契约同步。
- **验证**：非 GUI 全量 `cargo check/test --workspace --exclude rabby-gui`、GUI `check` / `--lib`（286 passed/1 ignored）/ `--bin` 源码守护（34 passed）、`rabby-docs --check`、`check-conventions --local`、core e2e 261 断言、mcp-server e2e 25 项全部通过；真机 GUI e2e 本轮未重跑（各分支已独立核验，已知 `settings` 模块偶发 `ui-dropdown-row-2` 抖动）。
- **发布**：`master` 打 annotated tag `v0.1.0-beta.2` 触发 Windows CI（docs 校验、非 GUI 检查/测试、GUI 检查、release 构建、NSIS 打包与 GitHub Release）。
