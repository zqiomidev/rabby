# Changelog

### 2027-01-02（五服务默认禁用、终端交互优化、滚动条悬浮、页面精简与 Tabby 重连返工）

- **功能默认值**：会话日志、高亮、快速命令、触发器、MCP 五个服务总开关默认全部改为禁用（`false`）；统一 Core/GUI 解析、内置 `quick-commands`/`triggers` Profile、`McpServerSettings` 默认、`crates/logging`/`crates/profile`/`crates/mcp-server` 测试、GUI 源码守护、e2e 共享夹具（显式开启日志/高亮供其它模块使用）与 docs/03、06、08、10、12。
- **界面与交互**：界面与终端默认字号统一为 14px；选中标签改为 `bg.active` + 半粗体 + 底部绿色高亮条；移除会话日志/MCP/配置同步页顶部多余说明文字；WebDAV 密码重构为独立「WebDAV 密码」卡片（同一行掩码输入 +「保存」按钮，下方单行状态与简短说明，输入为空/保存中禁用）；快速命令历史回填与模板填充后光标移到命令末尾；复制成功提示改为底部居中透明纯文字「已复制」约 1.6s 自动消失，其余配置/同步/警告/错误通知保持右下角卡片（错误约 8s 自动消失且可手动关闭）；GUI 对会话级 `not_found` 静默清理过期会话标签，不再弹出残留错误 toast。
- **终端滚动条**：滚动条改为距内容区右缘 `metrics.space.md` 的悬浮圆角胶囊样式（参照 Tabby）；协议 `TerminalDelta` 新增 `history_len`（Core `history_size()` 权威历史行数），GUI 每帧用 Core 总行数驱动滑块尺寸/位置，不再等待懒加载完整历史才刷新；完整历史替换本地滚动历史后保留当前偏移或滚动条拖动目标。
- **终端全缓冲区检索**：合并 `feat/terminal-search`（`f168736`/`e83e390`）：检索完整 scrollback + 当前网格、大小写/全字/正则三开关、全部匹配与当前匹配高亮、计数/无结果/非法正则、循环跳转并避让悬浮滚动条；去掉 VS Code 选区查找/替换入口。清屏新增 Core `session.clear`/`Terminal::clear_screen` 同步清空视口与滚动历史，修复清屏后回车恢复旧内容的问题。
- **SSH/SFTP 与断开重连**：合并 `fix/ssh-sftp-hang-reconnect`（`c223ced`/`d31a158`/`63fab61`）：SFTP 5s 通道操作/握手超时与毒化、Core IPC SFTP 并发派发、`SftpManager` generation 清理；Tabby 风格「会话已关闭 / 按任意键重新连接」与可见重连进度（`session.connectProgress`，仅 SSH/串口/Telnet；本地终端与 WSL 不显示状态栏/右键菜单/浮层且不响应任意键）。合并 `fix/reconnect-tabby-parity` 返工（`a35510b`/`d855c14`/`86811e0`/`8565bf9`/`c8063b0`）：Connected 点击重连也先关闭旧传输再重建；状态栏/右键/任意键统一走 `reconnect_session`；初次连接失败 GUI 来源保留真实 Failed 会话并进入「连接失败 / 按任意键重新连接」/状态栏/右键统一流程（密码缺失/错误仍走密码弹窗并重试同一 Failed 会话）；重连进度含失败 `error_code`；仅新连接成功后按 `clearServiceMessagesOnConnect` 清屏（SSH 默认清空视口与滚动历史，串口/Telnet 保留，标签/session id/录制状态保留）。
- **侧边栏分组分析**：设置导航 13 项维持现有两段（常规设置 8 + 功能模块 5）不再细分；矮窗口/放大模式下的高度溢出风险记录为 OPT-025 待拍板。
- **验证**：`cargo check --tests -p rabby-core -p rabby-session -p rabby-terminal-model -p rabby-protocol -p rabby-sdk -p rabby-gui` 通过；`rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check` 通过；未运行全量单元测试、GUI E2E 与真机验证（测试由用户手动执行）。

### 2026-12-31（合并 PR #26~#31 性能/界面/E2E 批次并完成集成复跑）

- **性能优化（PR #26~#28）**：IPC 单缓冲帧编解码、有界事件队列与溢出 delta 合并 `TerminalResync`；会话 Delta 广播与历史 ring 共享 `Arc` 减少深拷贝；i18n/主题调色板、全局配置解析/命令快照缓存与设置输入懒加载（PERF-07/08/10/11/15）；触发器/中间件/日志热路径、SFTP 8×64 KiB 有界 READ 窗口流水线、WebDAV 4 并发批量读与清单 hex 查表、滚动增量行签名检测与搜索/CJK 缓存、`system.metrics` 编解码分位/队列深度/SHM 回退分解及无头热路径回归脚本（PERF-14/16/17）；终端 Frame `Rc` 共享与脏行重建、高亮规则/行缓存、可见变化通知门控、GUI scrollback 12 MiB 估算字节预算、主题字体度量缓存、稀疏 StyleTable 与 `FrameCoalescer` 条数/字节上限（PERF-03/04/05/06/08/12）。
- **顶底栏与本地默认目录（PR #29）**：标签显示名恢复为「显式别名 > Profile 名 > Profile id」，OSC 标题仅保留为 `terminal.titleChanged` 观察事件；顶栏选中态恢复纯颜色令牌（`bg.active` + `text.primary`）；状态栏本地终端仅显示状态、SSH/Telnet 显示 `host:port`、串口仅显示波特率；本地终端未配置 cwd 时默认用户主目录（保留显式 cwd、`--open-dir` 与 `~` 语义）。
- **启动/关闭链路与客户端复用（PR #30）**：Core 启动不等待 WSL/自动检测，ProfileStore 自动检测改后台/陈旧值刷新；`core-client` 读超时有界探测与握手 deadline；嵌入式 MCP HTTP 停止 2s 超时兜底；会话恢复/关闭 4 路有界并发；MCP 配置/会话组按 `profile.revision` 缓存；`session.wait` 事件驱动唤醒；`AsyncClient` 共享连接多路复用（PERF-01/02/09/13，Core 单连接顺序处理为已知限制）。
- **回归修复与 E2E 适配（PR #31 与本轮）**：修复保存 global 后会话日志目录配置丢失、profile 拆分测试模块 `super` 导入、协议版本断言改用 `PROTOCOL_VERSION`、SDK e2e 过时 `system.negotiate` 断言、GUI E2E 共享 UIA 辅助被覆盖与终端挂载等待/设置页状态同步；本轮修复有界事件队列溢出后 `TerminalResync` 在队列空闲时未补发（`serve_connected` 定时重试并补充无新事件刷新回归测试，`6ed04e1`）。
- **历史与流程**：取消线性历史强制，统一使用保留完整历史的普通 Merge commit（`4e6e27f`）；修复测试夹具缩进与源码守护断言（`d477792`）；PR #26~#31 合并内容在本地基线 `4521887`（树内容等价远端 `07b6cc5`）完成集成复跑。
- **验证**：非 GUI 全量 `cargo test --workspace --exclude rabby-gui` 938 passed / 11 ignored；`cargo test -p rabby-gui --lib` 318 passed / 1 ignored；`cargo test -p rabby-gui --bin rabby-gui` 35 passed；真机 GUI E2E 模块 `terminal`/`status-bar`/`settings`/`mcp`/`reconnect` 全通过（5 模块 / 236 checks）；`run-core-e2e.sh` 261 断言、`run-mcp-server-e2e.sh` 25 tests、`run-sdk-e2e.sh` 39 checks 全通过；`rabby-docs`/`rabby-i18n`/`rabby-guard --check` 与 `check-conventions.mjs --local` 通过。其余 GUI 模块（smoke/command-bar/workspace/connections/quick-connect/plugins）、真机性能基线与自动更新安装升级未在本轮重跑。

### 2026-12-29（合并 9 个已完成功能/修复分支并发布 v0.1.0-beta.2）

- **功能合并**：通过集成 PR #22 线性合入 #13–#21 全部 9 个分支：设置页主内容区视图（移除设置标签）、会话日志文件名/时间戳模板与轮转分组、快速命令迁移为 Core 管理的 `kind: quick-commands` Profile、串口换行/波特率重连/滚动条宽度修复、文件夹与 WebDAV 配置同步（docs/14）、关闭 GUI 默认优雅退出 Core daemon、GitHub 自动更新检查/下载校验/优雅安装、SFTP 文件侧边栏与 Core SFTP v3/SCP v1/CLI/MCP 工具（docs/15，MCP 工具 28 项）、每用户唯一 daemon 与人类友好 CLI（`core`→`daemon`、默认人类文本 + 全局 `--json`、`rabby mcp --json`）。
- **冲突统一**：`Request::SystemShutdown` 统一为单一实现（能力声明/插件拒绝/审计/监听释放/CLI `daemon shutdown`），复用 auto-update 离线抑制逻辑并保留双方测试；CLI sftp/scp 适配默认人类文本与全局 `--json`；设置视图存量 `settings_ui.open` 全部改为 `is_open()`；主题 metrics 合并为 127 键；`docs/13` OPT 重编号（016/017 auto-update，018 config-sync，019 serial）；docs/00–15 与脚本/e2e 契约同步。
- **验证**：非 GUI 全量 `cargo check/test --workspace --exclude rabby-gui`、GUI `check` / `--lib`（286 passed/1 ignored）/ `--bin` 源码守护（34 passed）、`rabby-docs --check`、`check-conventions --local`、core e2e 261 断言、mcp-server e2e 25 项全部通过；真机 GUI e2e 本轮未重跑（各分支已独立核验，已知 `settings` 模块偶发 `ui-dropdown-row-2` 抖动）。
- **发布**：`master` 打 annotated tag `v0.1.0-beta.2` 触发 Windows CI（docs 校验、非 GUI 检查/测试、GUI 检查、release 构建、NSIS 打包与 GitHub Release）。
