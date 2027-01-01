---
id: 15-sftp
title: "SFTP 文件侧边栏与 SCP 文件复制"
summary: "仅 SSH 会话的 Core SFTP v3 与 SCP v1 后端、RPC/事件/错误码、安全与传输边界，以及 GUI 侧边栏、CLI/MCP 命令"
type: spec
status: current
order: 15
updated: 2027-01-01
tags: [sftp, scp, ssh, gui, cli, mcp, transfer]
related: [01-product-principles, 02-architecture, 05-terminal-adapters, 12-ui-design]
---

# SFTP 文件侧边栏与 SCP 文件复制

## 1. 范围与定位

- SFTP 后端完全由 Core 持有，GUI（文件侧边栏）、CLI（`rabby sftp`）、MCP Server（`sftp_*` 工具）均为薄消费方；外部插件对 `sftp.*` / `scp.*` RPC 一律拒绝（`plugin_decision` 返回 `Denied("sftp")`），CLI/MCP 走各自来源与权限目录受控访问。
- SCP v1（`scp -t` / `scp -f`）仅通过 CLI（`rabby scp`）与 MCP Server（`scp_upload` / `scp_download`）提供，**无 GUI 入口**；与 SFTP 共用 `establish_chain`、传输调度、进度事件与生命周期清理。
- 仅对 `ConnectionType::Ssh` 的活跃会话可用；非 SSH 会话状态栏不显示 SFTP 按钮，GUI 不渲染侧边栏，Core 返回 `sftp_unavailable`。
- 按 [01 产品原则](01-product-principles.md) 与 [02 架构](02-architecture.md)：Core 是唯一事实来源，GUI 是薄客户端，不持有 SSH/SFTP 连接、不读取密钥、不直接访问远程文件系统。

## 2. 依赖与连接策略

- `russh` 固定在 `0.67.1`；`russh-sftp` 最新版要求 `russh ^0.65.1`，与其互斥，故不引入新外部依赖，而是在 `crates/adapter-ssh/src/sftp/` 实现最小 **SFTP v3**（draft-ietf-secsh-filexfer-02）客户端子集，跑在 `Channel::request_subsystem(true, "sftp")` 打开的 `ChannelStream<Msg>`（`AsyncRead + AsyncWrite`）上。
- **独立 SSH 连接**：`SftpSession::connect` 复用 `adapter-ssh` 的 `establish_chain`（ProxyJump、proxy command、known_hosts 校验、密码/私钥/passphrase/agent/keyboard-interactive 认证），在 `spec.connect_timeout` 内建立独立 SFTP SSH 连接，不干扰终端 actor 与 reconnect 生命周期，也不共享终端 PTY channel。
- `CoreState::sftp: Arc<SftpManager>` 按 `session_id` 缓存 `Arc<SftpSession>`；会话关闭、重连、连接丢失或 Core 优雅退出时调用 `close_session` / `close_all`，断开 SSH 连接、取消所有在途传输、删除 staging 目录。
- SCP 不缓存会话：每次传输经 `ScpSession::connect` 复用 `establish_chain` 建立一次性 SSH 连接并 `exec` 远端 `scp` 二进制，传输结束即断开；与 SFTP 共用 `SftpManager` 的信号量、取消标志、`Event::SftpTransferProgress` 与 `sftp.cancel` / `sftp.transfers`。

## 3. SFTP v3 客户端能力

`crates/adapter-ssh/src/sftp/` 分 `protocol.rs`（二进制帧编解码、路径安全、权限字符串）、`client.rs`（请求/响应串行化、64 KiB 分块）、`pipeline.rs`（有界 READ 窗口乱序/EOF/错误归并）、`session.rs`（独立 SSH 连接生命周期）：

- `SSH_FXP_INIT/VERSION`（v3）、`OPEN/CLOSE/READ/WRITE`、`OPENDIR/READDIR`、`STAT/LSTAT`、`MKDIR/RMDIR/REMOVE/RENAME`、`REALPATH/READLINK`。
- 目录条目解析 `name/fullPath/is_dir/is_symlink/size/modified/mode/mode_string`；列表按「目录优先 + 名称」排序；符号链接不递归，防止目录循环。
- 远程路径统一 POSIX 规范化（`normalize_remote_path`），拒绝 NUL 与 ASCII 控制字符；`join_remote_path` 拒绝含 `/`、`..`、`.` 的子名。

## 4. Core RPC、事件与错误码

协议定义在 `crates/protocol/src/lib.rs`，全部为 camelCase `method`、snake_case 字段、无兼容别名。

| 方法 | 结果 | 说明 |
| --- | --- | --- |
| `sftp.open` | `sftpListed` | 懒加载建立连接，返回 `realpath(".")` 主目录及列表 |
| `sftp.close` | `ok` | 关闭会话连接、取消传输、清理 staging |
| `sftp.list` | `sftpListed` | 列目录 |
| `sftp.mkdir` / `sftp.rename` / `sftp.delete` | `ok` | 建目录 / 重命名（`overwrite` 控制覆盖）/ 删除（`recursive` 递归目录） |
| `sftp.upload` / `sftp.download` | `sftpTransfer` | 异步传输，立即返回 `transfer_id`；多选、目录递归、64 KiB 分块 |
| `sftp.stageDownload` | `sftpStaged` | 下载到 `<data-root>/cache/sftp-drag` 并返回真实本地路径（供拖出） |
| `sftp.cancel` / `sftp.transfers` | `ok` / `sftpTransfers` | 取消指定 `transfer_id` / 查询在途传输 |

- 事件：`Event::SftpTransferProgress(SftpTransferInfo)`，含 `session_id/transfer_id/direction/source/target/transferred/total/state/error_code/error_message`，按 150 ms 节流发送，完成/失败/取消立即发送终态；不含任何秘密。
- 稳定错误码：`sftp_unavailable`、`sftp_connect_failed`、`sftp_invalid_path`、`sftp_not_found`、`sftp_permission_denied`、`sftp_conflict`、`sftp_cancelled`、`sftp_io_error`、`sftp_unsupported`、`sftp_protocol_error`、`sftp_connection_lost`、`sftp_limit_exceeded`。
  - `SftpSession::connect` 显式等待 `request_subsystem("sftp")` 的 `CHANNEL_SUCCESS` / `CHANNEL_FAILURE` 回复（`russh` 只负责发送请求，回复通过 `ChannelMsg` 到达）：收到 `Failure`，或通道在回复前立即 `Eof`/`Close`/关闭时，统一映射为 `sftp_unsupported`（不落入 `ssh_session_failed` / `sftp_connection_lost` 或耗尽连接超时）；消息明确说明远程服务器未启用 SFTP 并提示改用 `rabby scp`（CLI）或 `scp_upload`/`scp_download`（MCP），不含任何秘密。失败路径显式断开已建立的 SSH/跳板连接（500 ms 上限）释放服务端资源。
  - 连接链/TCP/握手/认证/打开通道/SFTP 版本握手失败、子系统回复等待超时（5 s）、SFTP 版本握手超时（5 s）与整体连接超时统一映射为 `sftp_connect_failed`（与 `sftp_unsupported` 区分）；SFTP v3 版本过低等协议级不支持仍为 `sftp_unsupported`。
  - 已建立会话后的每个 SFTP 通道请求/有界 READ 窗口均受 5 s 操作超时约束：超时或通道 I/O/协议损坏会立即关闭该客户端流（后续请求立即返回 `sftp_connection_lost`，不再等待通道锁）；`SftpManager` 移除并断开失效缓存会话，避免死连接长期占用锁或资源。
  - **SSH 主链路不阻塞**：Core IPC 连接将 `sftp.*` / `scp.*` 请求从连接读循环中分离执行（同连接内排序敏感的 SFTP 请求串行，`sftp.close`/`sftp.cancel`/`sftp.transfers` 可绕过排队），因此 SFTP 建连、握手卡住或超时不会阻塞同一 GUI 连接上的 `session.input`/`session.resize`/`session.reconnect` 等 SSH 终端请求。`SftpManager` 以每会话 generation 隔离并发 `session.close`/`session.reconnect`：过期的 SFTP 建连结果既不会写回连接缓存，也不会写入 `sftp_unsupported` 负缓存；`close_session` 递增 generation 并取消传输、断开连接、清理 staging。
  - Core `SftpManager` 对返回 `sftp_unsupported` 的会话做负缓存：后续 `sftp.open`/`sftp.list` 等操作立即返回同一稳定码与消息，不再重复连接；会话关闭或重连（`session.close` / `session.reconnect` 触发的 `close_session`）清除缓存，允许重试。

## 5. 传输、并发与冲突

- `SftpManager` 信号量限制同时最多 2 个传输、待处理上限 8 个；每个传输由 `TransferControl` 原子取消标志协作取消，取消后清理临时文件并发出 `Cancelled` 终态。
- 上传采用远端临时文件 `<target>.rabby-upload` 写满后 `rename` 原子替换；下载/staging 采用本地临时文件 `.rabby-download` / `.rabby-stage` 写满后替换；失败或取消删除半成品。下载与 staging 的读侧使用有界 8 × 64 KiB 的 pipelined `SSH_FXP_READ` 窗口（`SftpClient::read_window` + `pipeline.rs` 按请求顺序归并乱序/EOF/错误响应），保持偏移、进度、取消与原子替换语义不变。
- `overwrite: false` 且目标已存在时返回 `sftp_conflict`，GUI 弹出共享覆盖确认弹窗，用户确认后以 `overwrite: true` 重试；绝不静默覆盖。
- 本地路径校验拒绝控制字符与非法 Windows 字符；`safe_local_join` 阻止 `..` 逃逸；递归深度限 32、条目限 20000。完成/失败/取消后 Core 与 GUI 通过终态事件+目录刷新保持一致。

## 6. 安全与秘密边界

- 认证/known_hosts/代理/跳板与终端会话共用 `establish_chain`；秘密仅由 Core 的 `SecretResolver` 解析并注入连接层，永不进入日志、错误、IPC 响应、UI tooltip 或 staging 路径/文件名。
- 拖拽 staging 目录 `<data-root>/cache/sftp-drag/s-<path-hash>/` 只放远程文件的本地副本，文件名由远端 basename 与路径哈希构成（清理非法字符），会话结束即删除。
- 路径与文件名中的秘密文本不会被 Core 记录；`Response::Error.message` 仅来自 SFTP 服务器状态或通用提示。

## 7. GUI 侧边栏与拖拽交互

- 状态栏右侧操作段完整顺序为 `[插件更多（有外部插件工具栏动作时）] → [SFTP 文件（仅 SSH）] → [命令栏显隐（快捷命令总开关开启）] → [日志录制（会话日志总开关开启）] → [外部插件状态段（如有）] → [修改波特率（仅串口）] → [重新连接（最右，仅 SSH / 串口 / Telnet；本地终端与 WSL 省略）]`，省略的原生段不占位（详见 docs/12 §4）；SFTP 按钮稳定 id `status-sftp`，激活态 `bg.active`，tooltip/aria 与中英文文案齐全。
- **不支持 SFTP 的会话**：`sftp.open` 返回 `sftp_unsupported` 时，GUI 在会话上标记 unsupported，侧边栏显示本地化提示（`sftp.unsupported`），`status-sftp` 以共享 `StatusSegment` 的只读禁用态渲染（无点击处理、`text.muted`、tooltip 说明不支持并可改用 `rabby scp`）；该会话重连后（收到 `session.reconnect` 响应）清除标记并恢复可用，与 Core 侧负缓存清理联动。GUI 不提供 SCP 入口，不自动回退。
- 右侧 dock 侧边栏（`apps/gui/src/gpu_app/sftp/`）与终端并排、不遮挡终端；宽度走 `metrics.sftp.sidebar_width/min/max`（默认 320 / 240 / 560），可拖拽调宽，按会话记忆；`sync_terminal_size` 扣除侧栏宽度并重发 `session.resize`，开关侧栏不影响终端输入输出。
- 头部：面包屑路径 + 可编辑路径输入（Enter 跳转 / Esc 取消）+ 刷新 + 新建目录 + 上传文件/文件夹（`prompt_for_paths`）+ 关闭；列表：目录优先、名称/大小/修改时间/权限、进入目录/向上、下载/重命名/删除确认、传输队列进度与取消、错误提示。全部复用 `widgets/` 共享控件与 `Dialog`，颜色/尺寸/图标全令牌化。
- **拖入上传**：侧边栏监听 gpui `on_drop::<ExternalPaths>`（由 `FileDropEvent::Entered` 合成），拖入时高亮提示，支持多文件与文件夹递归上传至当前远程目录。
- **拖出下载**：文件/文件夹行 `on_drag` + `external_drag_payload` 提供真实本地 staging 路径（需先由 Core `sftp.stageDownload` 准备；行悬停时预取）。由于 gpui-pre 仅在指针离开窗口时同步解析外部拖拽载荷，远程文件无法在按下瞬间同步下载完成，因此拖出仅对已 staging 完成的行生效；首次悬停后需等待准备完成再拖出，否则提示稍后重试。始终提供可靠的「下载」按钮（`prompt_for_paths` 选择目标目录）作为兜底，文件与目录均支持递归下载。

## 8. 测试矩阵与限制

- 单测：`rabby-adapter-ssh` SFTP v3 帧编解码/路径安全/mode 字符串/状态映射，以及进程内 russh 服务器模拟的 `subsystem` 拒绝/提前关闭 → `sftp_unsupported`、无回复/无版本握手在连接超时内有界失败 → `sftp_connect_failed`、握手后停止响应 → 操作超时并毒化客户端（后续请求立即 `sftp_connection_lost`）；`rabby-core` SFTP RPC 路由、错误码、`sftp_unsupported` 负缓存与关闭/重连清除、秘密不泄漏、生命周期清理；`rabby-gui` 状态栏条件/顺序、不支持会话的本地化提示与禁用段/重连重置、侧栏状态机、拖拽 API 接线、i18n 与令牌源码守护；CLI/MCP 结构化错误码与 `rabby scp` 提示。本地 WSL 同连接探针（临时脚本，仅本地 sshd）验证：卡住的 `sftp.open` 期间同一 IPC 连接上的 `session.input`、`session.list`、`session.reconnect` 响应保持毫秒级（修复前被串行阻塞约 8 s），`sftp.open` 在 5 s 握手超时后返回 `sftp_connect_failed`。
- 真机 GUI e2e：`connections` 模块在真实 SSH 会话内验证 `status-sftp` 按钮、侧栏打开（刷新/新建目录控件）、经同一会话列出远端主目录与关闭；拖入上传/拖出下载（含 staging 预取时序）尚未纳入真机 e2e 自动化；符号链接不跟随、不递归；不提供文件权限修改与远程终端命令执行。
- **SFTP 不支持场景（真实 WSL 复现与复跑）**：`scripts/runtime/run-sftp-unsupported-e2e.sh` 在 WSL `Ubuntu-24.04` 启动独立临时 sshd（默认端口 2224，配置显式**不含** `Subsystem sftp`，不干扰共享 2222/2223；不修改系统 sshd 配置，退出时按临时 PID 停止并删除目录），以临时 `RABBY_DATA_DIR`/Profile 启动 Core：先正常打开 SSH 终端会话，再调用 `rabby sftp open <session_id>` 并要求无头清理（不启动 GUI）。真实复现（合并前分支，实测）：OpenSSH 服务端在收到子系统请求后立即回复 `subsystem request failed`（sshd 日志 `subsystem request for sftp ... failed, subsystem not found`），但当前 `russh 0.67.1` 的 `Channel::request_subsystem` 仅发送请求不等待确认，客户端随后等待 `SSH_FXP_VERSION` 直至 `connect_timeout_seconds`（测试配置 8s），表现为 `code=ssh_connect_failed`、`message=SSH connection to 127.0.0.1:2224 failed: SFTP connection setup timed out after 8s`、耗时约 8.1s。合并 `sftp_unsupported` 映射后，脚本默认断言稳定错误码 `sftp_unsupported`、错误消息友好（非空、≤512 字符、提及 SFTP/subsystem、无 panic/backtrace/内部调试信息）、错误/CLI stderr/Core 日志不泄漏私钥且 SSH 会话仍存活；复跑：`cargo build -p rabby-core -p rabby-cli && bash scripts/runtime/run-sftp-unsupported-e2e.sh`（`EXPECT_CODE=ssh_connect_failed` 可观察合并前行为；`KEEP_TMP=1` / `KEEP_SSHD=1` 保留现场，结束前确认 2224 端口与临时目录已清理）。

## 9. SCP v1 客户端（CLI / MCP，无 GUI）

- Canonical operations：`scp.upload`（`scp_upload` / `rabby scp upload`）与 `scp.download`（`scp_download` / `rabby scp download`）；读写分类见 `crates/profile/src/operations.rs`（两项均为 `Write`）。
- 生态无可用的 `russh`-兼容 SCP 库（`scp` crate 全部 yanked 且非 SSH SCP；`remotefs-ssh` 同时依赖 `russh ^0.65` 与 `ssh2`/`libssh2-sys`），故在 `crates/adapter-ssh/src/scp/` 自实现 OpenSSH 传统 SCP v1 客户端：`protocol.rs`（控制行编解码、ACK、POSIX 单引号转义、路径/名称安全）、`client.rs`（`Channel::wait` 分流 stdout/stderr/exit status、64 KiB 分块、进度与取消）、`session.rs`（复用 `establish_chain` 的一次性 SSH 连接）。
- 远端命令 `scp -[r][p]t <quoted-target>`（上传）/ `scp -[r][p]f <quoted-path>...`（下载）；控制行 `C<mode:04o> <size> <name>` / `D<mode:04o> 0 <name>` / `T<mtime> 0 <atime> 0` / `E`，ACK `0/1/2`；上传先发头等 ACK 再发 `size` 字节 + `\0` 等终态 ACK；下载先发初始 `\0` 再循环读控制行/数据并回 ACK。
- 安全：远端路径禁止前导 `-`（选项注入）、控制字符，单引号转义；远端条目名禁止 `/`、`\`、`..`、控制字符；控制行长限 8 KiB、目录深度限 32、条目限 20000；stderr 限 16 KiB 并作为错误详情（不含秘密）。上传 `preserve_times` 时按 `-p` 发送 `T` 行并保留本地 mtime/atime/mode；下载写 `.rabby-scp` 临时文件后原子替换。
- 稳定错误码：`scp_invalid_path`、`scp_not_found`、`scp_protocol_error`、`scp_remote_error`、`scp_connection_lost`、`scp_cancelled`、`scp_io_error`、`scp_limit_exceeded`，以及透传 `ssh_*`。依赖远端存在 `scp` 二进制，不提供覆盖冲突检测（沿用 SCP 覆盖语义）、符号链接不跟随。

## 10. CLI 与 MCP 暴露

- 共享操作层 `crates/core-client` 提供 `BlockingClient` / `AsyncClient` 成对的 `sftp_*` 与 `scp_*` 方法，参数结构统一定义于 `params.rs`（`snake_case`、`deny_unknown_fields`、`validate`），结果 DTO 在 `dto.rs`。
- CLI（`apps/cli/src/main.rs`，统一输出 pretty JSON）：
  - `rabby sftp open|close|list|mkdir|rename|delete|upload|download|transfers|cancel <session_id> ...`（`--local-path` / `--remote-path` 可重复，`--overwrite`、`--recursive`）。
  - `rabby scp upload|download <session_id> <remote|local-target> --local-path/--remote-path ... [-r] [-p]`。
  - SFTP 相关失败统一返回 `{code, message}`（默认文本模式 stderr，`--json` 输出结构化对象）；`sftp_unsupported` 的 message 明确提示可尝试 `rabby scp`，不自动回退；MCP 对应返回 `sftp_unsupported` 并提示 `scp_upload`/`scp_download`。
- MCP Server（`crates/mcp-server/src/server.rs`）：`sftp_open`、`sftp_close`、`sftp_list`、`sftp_mkdir`、`sftp_rename`、`sftp_delete`、`sftp_upload`、`sftp_download`、`sftp_transfers`、`sftp_cancel`、`scp_upload`、`scp_download` 共 12 个工具，合计 28 个 canonical operations（`crates/profile/src/operations.rs`）。权限策略 `global.mcp_server.permissions` 与 `session_access` 对所有工具生效；`sftp_open`/`sftp_close`/`sftp_transfers` 可省略 `session_id` 走默认会话。
