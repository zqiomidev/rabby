---
id: 05-terminal-adapters
title: "终端适配层"
summary: "Local PTY、SSH、WSL、Serial、Telnet 适配器契约与测试边界"
type: spec
status: current
order: 5
updated: 2027-01-01
---

# 终端适配层

## 1. 分层

当前产品支持 Local PTY、SSH、WSL、Serial、Telnet 五类连接适配器，分层契约与 TerminalIo trait 对全部适配器一致。WSL 适配器为 Windows-only 功能（复用系统已有 `wsl.exe`/ConPTY，不要求开发或发布 Linux 版终端）；WSL 环境同时用于本地真实 SSH/Telnet 联调测试。

  ```text
  Session Actor
      │
      ▼
  TerminalIo trait
      ├── LocalPtyAdapter       portable-pty
      ├── WslPtyAdapter         wsl.exe + portable-pty
      ├── SshAdapter            russh
      ├── SerialAdapter         tokio-serial
      └── TelnetAdapter         telnet / Tokio TCP
      │
      ▼
  ByteStream / InputSink / Resize / Close
  ```

所有适配器对上暴露同一契约：

  ```text
  read_bytes() -> bytes
  write_bytes(bytes)
  resize(cols, rows, pixel_width, pixel_height)
  close()
  status()
  ```

Adapter 不负责 UI，也不负责 ANSI 解析。ANSI/VT 解析由 Terminal Actor 统一处理。

## 2. Terminal Model

### 2.1 选型

- `vte`：ANSI 解析器。

- `alacritty_terminal`：Term、Grid、scrollback、alternate screen、selection、event。

`vte` 官方明确说明：parser 只负责状态机与动作分发，本身不足以构成终端模拟器，需要 `Perform` 实现。[来源](https://docs.rs/vte/latest/vte/)

### 2.2 Core 中的位置

  ```text
  adapter bytes
      → vte::Processor / Term
      → Grid + Cursor + Attributes
      → TerminalDelta
      → GUI renderer
  ```

### 2.3 不负责

- 字体光栅化。

- GPU 绘制。

- PTY 创建。

- SSH 握手。

- Shell 启动。

### 2.4 协议模式跟踪

`terminal-model` 从 `alacritty_terminal` 的 `TermMode` 读取实际终端模式（DECSET 2004 括号粘贴、DECCKM 应用光标键），写入 `TerminalDelta` / `TerminalSnapshot` / `TerminalSnapshotSlice` 的 `modes: TerminalModes` 字段；仅有模式变化（无网格脏行）时也发送空行 delta。`TerminalDelta.history_len` 携带该 delta 之后 Core 终端模型保留的滚动历史行数（`history_size()`），供 GUI 滚动条实时显示权威总行数，无需等待完整的 `session.history` 拉取；SDK `TerminalDelta` 同步镜像该字段。GUI 镜像到 `TerminalGrid.modes()`：按键编码使用实际 `application_cursor_keys`，粘贴仅在用户配置 `terminal.bracketed_paste` 与实际 `bracketed_paste` 同时为 true 时用 `ESC[200~`/`ESC[201~` 包裹（不支持的终端不注入转义序列）。协议版本随该breaking变更升级为 2。

## 3. GUI 终端渲染

GPUI 自定义 Element：

1. 从 TerminalDelta 更新本地网格缓存。

1. 将连续相同属性的 cell 合并成 glyph runs。

1. 使用 GPUI 文本系统测量与绘制字形。

1. 使用 quad 绘制背景、光标、选区、下划线。

1. 仅绘制可见行。

1. 滚动时复用字形缓存。

### 3.1 关键难点

- 宽字符、组合字符、emoji。

- 连字字体与 cell 宽度的冲突。

- Windows IME。

- 高 DPI 下 cell 尺寸取整。

- 透明背景与终端颜色叠加。

- 大量输出时的合并与背压。

### 3.2 验收

- 60–120fps 滚动。

- 100k 行输出内存稳定。

- Vim、tmux、top、htop 可用。

- 中文输入法正常。

- 鼠标选择与拖拽不卡顿。

## 4. Local PTY

### 4.1 库

[portable-pty](https://docs.rs/portable-pty/latest/portable_pty/)：

- 跨平台 PTY。

- Windows ConPTY。

- Unix forkpty。

- 支持 serial 作为特殊 tty。

### 4.2 启动节点

1. 解析 Shell preset 为 program + args。

1. 解析 `cwd`：优先级为 `--open-dir`/目录启动覆盖 > `connection.cwd` > `terminal.cwd` > 用户主目录（`HOME` 优先、`USERPROFILE` 回退）；未配置时不再继承 Core/GUI 进程启动目录，`~`/`~/...` 语义保持不变，不存在目录报 `InvalidCwd`。

1. 构建白名单环境变量。

1. 打开 PTY。

1. 设置初始 rows/cols。

1. spawn child。

1. 独立线程读取 master。

1. 输入写入 master。

1. 监听 child exit。

1. 关闭时发送 SIGHUP / 终止进程组。

### 4.3 Windows 特殊处理

- 使用 ConPTY，不使用旧 Win32 console。

- 子进程放入 Job Object。

- GUI 关闭后 Core 仍持有 PTY。

- 处理 `Ctrl+C`、`Ctrl+Break`、关闭确认。

## 5. WSL

### 5.1 实现

Windows 上通过：

  ```text
  wsl.exe --distribution <distro> --user <user> --cd <cwd> --exec <shell> ...
  ```

由 `portable-pty` 通过 ConPTY 直接启动 `wsl.exe`（ConPTY 即 PTY 本身，不存在“先启动 PTY 再放入 ConPTY”的两步）；WSL 进程在 ConPTY 内运行并继承伪终端，Core 持有 ConPTY master 进行读写与 resize。

### 5.2 节点

- 枚举发行版：`wsl.exe --list --quiet`（`WSL_UTF8=1`，正确解码 UTF-16LE/UTF-8；空结果回退 `--list --verbose`，包含 `*` 默认标记与表头过滤）。

- 自动检测（docs/03 §6.7）：每个已安装发行版生成只读 `auto-wsl-<slug>` Profile（`shell.preset: auto`）；过滤 `docker-desktop*` 辅助发行版与非法/提示行；单条命令超时 2.5 秒，失败静默降级；仅 Windows 启用。**WSL 不做启动等待**：Core/GUI 启动路径与 Profile 查询从不同步等待 WSL 列表/连接探测，WSL 自动检测仅在后台刷新（陈旧值先返回）；`runtime.restore` 跳过 WSL 会话并提示需手动重连；用户显式打开/重连 WSL 会话仍正常执行 `ensure_distro_exists` 与 ConPTY 启动。

- 检查发行版存在。

- 解析 Windows 路径到 WSL 路径（通过 `wsl.exe` / `wslpath` 等已有工具，避免自研路径规则）。

- 环境变量不直接继承 Windows 全部环境。

- 非 Windows 平台标记为不可用，不阻止 Profile 保存。

- Profile 字段：`ConnectionConfig::Wsl { distro, username, shell, cwd, env }`；未指定时使用默认发行版/默认用户与默认 Shell，参数通过 `wsl.exe` 已有参数传入（`--distribution` / `--user` / `--cd` / `--exec`）。

- 适配器复用 `portable-pty` + `wsl.exe`，不解析 WSL 内部文件系统；Core 退出时通过 Job Object 清理 `wsl.exe` 及其子进程。

### 5.3 风险

- WSL 版本与默认用户差异。

- 网络与 DNS 行为不同。

- 路径转换规则复杂。

- WSL 进程树清理。

当前保证 Windows 11 + WSL2。

## 6. SSH

### 6.1 库

[russh](https://github.com/Eugeny/russh)：

- Tokio 异步 SSH 2.0 client/server。

- Channel、认证、端口转发、agent、keepalive。

- `AsyncRead` / `AsyncWrite` channel。

- 支持 OpenSSH 证书、Pageant、PPK 等。

### 6.2 连接流程

  ```mermaid
  sequenceDiagram
      participant C as Core
      participant S as SSH Server
      C->>S: TCP Connect
      C->>S: Key Exchange + Host Key
      C->>C: known_hosts 校验
      C->>S: Authentication
      C->>S: session channel + pty request
      C->>S: shell request
      S-->>C: terminal bytes
      C-->>S: input bytes
  ```

### 6.3 认证

- `agent`：ssh-agent / Pageant。

- `private_key`：读取私钥，passphrase 来自 Keychain。

- `password`：来自 Keychain。

- `keyboard-interactive`：GUI 作为客户端响应挑战。

### 6.4 known_hosts

默认策略：

- `strict`：只接受已知主机。

- `accept-new`：首次记录，变更拒绝。

- `ask`：显示指纹，由用户确认。

禁止静默接受密钥变更。

### 6.5 端口转发

- Local：`direct-tcpip`。

- Remote：`tcpip_forward`。

- Dynamic/SOCKS：需要额外实现 SOCKS5 服务端。

- ProxyJump：通过 `channel.into_stream()` 建立下一跳。

### 6.6 必须实测

- OpenSSH 最新版兼容。

- 键盘交互式 2FA。

- known_hosts 通配、hashed、cert-authority、revoked。

- Windows Pageant。

- 加密私钥与 passphrase。

- 断线重连与端口释放。

- 转发取消后无 fd 泄漏。

### 6.7 系统 ssh 后备

阶段 0 可保留一个 `system-ssh` adapter 用于快速打通 GUI 与 Core。但它只能作为早期验证或显式可选后端，不能成为唯一方案，因为：

- 依赖用户安装 OpenSSH。

- stderr 错误解析脆弱。

- 跨平台行为不一致。

正式架构以 `russh` 为主。

### 6.8 SFTP 子系统扩展

- `crates/adapter-ssh/src/sftp/` 是基于 `russh 0.67.1` channel 的最小 SFTP v3 客户端（不升级已钉版本 `russh`，不引入 `russh-sftp`，因其要求 russh ^0.65.1 互斥）；`SftpSession::connect` 复用 §6.2–§6.4 的 `establish_chain` 认证/known_hosts/代理/跳板链，为文件面板建立**独立** SFTP SSH 连接，通过 `Channel::request_subsystem(true, "sftp")` 打开 `ChannelStream<Msg>` 承载 SFTP 帧。
- `TerminalIo` 契约不变；SFTP 不嵌入 Terminal Actor，按 `session_id` 由 Core 的 `SftpManager` 缓存并在会话关闭/重连/退出时清理（详见 [15 SFTP 文件侧边栏](15-sftp.md)）。

## 7. Serial

### 7.1 库

[tokio-serial](https://docs.rs/tokio-serial/latest/tokio_serial/)：

- Tokio 异步串口。

- `SerialPortBuilder`。

- 数据位、校验、停止位、流控。

- 串口枚举与 USB 信息。

### 7.2 节点

1. 枚举可用串口：自动检测（docs/03 §6.7）在 Windows 读取 `HKLM\HARDWARE\DEVICEMAP\SERIALCOMM` 并经 SetupAPI `Ports` 类获取友好名（如 `USB-SERIAL CH340 (COM3)`），Linux 仅枚举 `/dev/ttyUSB*`、`/dev/ttyACM*` 字符设备（不包含 `/dev/ttyS*`），macOS 枚举 `/dev/cu.*`；仅做元数据检查，不打开设备，异常/不可读设备静默跳过。

1. 打开设备。

1. 设置 baud/data/parity/stop/flow。

1. 设置 DTR/RTS（如设备需要）。

1. 启动异步读取。

1. 输入写入。

1. 处理设备拔出。

1. 关闭时释放句柄。

### 7.3 特殊行为

- 串口没有“子进程退出”。

- 本地回显默认关闭。

- 串口适配器字节透明（`0xFF` 等任意字节不被 UTF-8 lossy 替换、不做 adapter 级换行改写）：`read_bytes` 原始转发，`write_bytes` 原样写入；文本模式 `encoding` 仅接受 `utf-8` 校验，终端模型负责显示解码。`output_mode: hex` 由会话流处理中间件按原始字节生成 hexdump，`input_mode: readline-hex` 解码出的任意字节（含 `0xFF`）原样送达设备；独立 HEX 网格视图仍不作为终端模型的一部分。

- 同一串口不能被多个 Session 同时打开。

- 打开设备遇到瞬时占用/拒绝访问（Windows `ERROR_ACCESS_DENIED`、共享冲突等，旧句柄尚未被驱动释放）时，Core 在阻塞线程有界重试（最多 5 次，线性退避 60/120/180/240 ms，总等待 600 ms），最终失败返回 `serial_open_failed` 并记录尝试次数与错误。

- 重连 factory 每次重连都重新解析最新 Profile 的串口参数（baud、帧格式、`slow_send` 等）；若串口传输参数在 Active 会话期间被修改，GUI 在「重新连接」时关闭旧会话并在同标签重开（见 docs/03 §6.8），未变化时保持同一会话断开重连（先关闭旧串口句柄再经 factory 重新打开）并保留历史。

- 换行转换统一由会话流处理中间件执行一次：`connection.input_newlines`（终端→设备）与 `connection.output_newlines`（设备→显示），默认均为 `keep`（字节流原样）；串口适配器不再做第二次转换。`connection.line_ending` 与 `terminal.line_ending` 已删除，不做旧字段兼容；`terminal.local_echo` 已删除，本地回显统一通过 `connection.input_mode: local-echo` 配置。

- Windows COM 端口名称与 USB VID/PID 需要展示。

## 8. Telnet

### 8.1 候选

[telnet crate](https://docs.rs/telnet/latest/telnet/)提供：

- TCP 连接。

- 读写。

- option negotiation。

- subnegotiation。

- MCCP2 可选压缩。

### 8.2 风险

该 crate API 较小且偏同步，维护状态需要阶段 2 复核。必须验证：

- 超时与取消。

- 半关闭。

- 二进制模式。

- NAWS（窗口大小协商）。

- TTYPE。

- 老旧交换机只支持部分选项。

- 非法/恶意协商包不会 panic。

### 8.3 决策

`telnet` crate API 较小且偏同步，不适合 Tokio 异步运行时；当前实现选择 **Tokio TCP + 受控 Telnet 子集状态机**（IAC / WILL / WONT / DO / DONT、NAWS 窗口尺寸、TTYPE、NVT 行结束），实现适配所需子集而非整套 Telnet 栈：

- 超时与取消由 Tokio 负责；半关闭、二进制模式、NAWS、TTYPE 已纳入实现与本地集成测试。

- 非法/恶意协商包不得 panic，缓冲与状态有上限。

- 已用真实 `inetutils-telnetd` 验证登录与交互；老旧交换机等设备兼容矩阵继续按阶段验证。

- NVT 严格行结束：出站非二进制模式下裸 `CR` 与裸 `LF` 均转为 `CRLF`，已有 `CRLF` 不重复；入站 `CR NUL` 转为字面 `CR`、`CR LF` 保留、裸 `LF` 原样透传以兼容非规范服务端；`0xFF` 转义为 `IAC IAC`，其余字节不做 UTF-8 lossy 替换。服务端协商 BINARY（`DO BINARY` / `WILL BINARY`）后对应方向关闭 NVT 转换并仅做 `0xFF` 转义。Profile 不暴露 `negotiation` 字段（docs/03 §6.5），NAWS/TTYPE 由适配器默认执行。

## 9. 输入编码

终端输入编码是应用胶水，不是 VT 解析。需要支持：

- 普通 ASCII。

- Ctrl 组合键。

- 方向键、Home、End、Insert、Delete、PgUp、PgDn。

- F1–F12。

- Alt 组合。

- 括号粘贴（`ESC[200~`/`ESC[201~`，仅在实际 DECSET 2004 开启且 `terminal.bracketed_paste` 启用时包裹，并中和内容中的 `ESC[201~`）。

- 鼠标上报。

- Kitty keyboard protocol / modifyOtherKeys（可延后）。

原则：

- 输入编码器独立测试。

- 不把 GUI 键值直接当字符串发送。

- Windows 与 macOS 修饰键语义分开映射。

## 10. 重连与清理

### 10.1 重连

本节指**传输重连**（Core ↔ SSH/串口/Telnet），与 GUI/CLI ↔ Core 的客户端重连不同，见 `02-architecture.md` §4.1。

- 指数退避（参数来自 `runtime.reconnect`）。

- 最大重试次数。

- 重连成功后请求 terminal resync。

- 保留输出快照，避免用户丢失上下文。

- **手动重连（`session.reconnect`）采用 Tabby 断开重连语义**：即使当前仍为 `Connected`，也会先排空缓冲输出并关闭旧传输（`TerminalIo::close()`），重置 highlight/trigger 流与终端协议模式（对应 Tabby `resetTerminalModes`：关闭鼠标跟踪 1000/1002/1003/1006 与括号粘贴 2004，避免旧连接模式泄漏输入转义序列），随后通过 `ReconnectFactory` 建立新传输并重新应用尺寸；保留同一 session id 与 `seq`。状态迁移为 `Connected → Disconnected → Reconnecting → Connected/Failed`；重连中重复请求合并；失败进入 `Failed` 可再次重试。重连成功且新连接打开后按 Tabby `clearServiceMessagesOnConnect` 默认值处理：SSH 默认 `true`，调用 `Terminal::reset_for_new_connection()` 清空视口与滚动历史（全新登录画面）；Serial/Telnet 默认 `false`，保留旧输出与历史；Profile 显式 `clear_service_messages_on_connect` 覆盖。清屏只发生在成功路径，重连过程中旧错误/进度/输出仍可见；标签、session id、日志录制状态不变。

- **GUI 初次连接失败保留可重连会话**：对 GUI 来源（`ClientSource::Gui`）的 SSH/Serial/Telnet `session.open`，初始传输连接失败时 Core 以 `FailedTransport` 占位与同一 reconnect factory 创建真实 `Failed` 会话（保留 session id/日志录制），在 `Response::Error.details.session` 返回 `SessionInfo` 并上报带 `error_code` 的 `failed` 进度；GUI 将占位标签原地转为 Failed，任意键/状态栏按钮/右键菜单统一走 `session.reconnect`（先清理旧/失败连接再重建）。`ssh_secret_error`/`ssh_auth_failed` 仍优先密码弹窗：提交写入钥匙串后经 `session.reconnect` 重试，认证失败重新提示，取消或其它失败进入 Failed 可重连状态。CLI/MCP/SDK 的 `session.open` 不保留会话，仍只返回错误（`details` 可携带 host key confirmation 字段）。

- 重连进度（SSH/Serial/Telnet）：`SshAdapter::connect_with_progress` 通过回调上报 `connecting/handshake/host_key/auth/auth_attempt/opening` 阶段及已校验 host key fingerprint、认证方式、尝试的私钥路径与序号（不包含密钥/口令）；Core 将其映射为 `session.connectProgress` 事件并补充目标（SSH `user@host:port`、串口 `device @ baud`、Telnet `host:port`）、`connected`、失败原因（`message` 为适配器错误文本，不含秘密）与稳定 `error_code`（`ssh_auth_failed`/`ssh_secret_error`/`ssh_connect_failed`/`serial_open_failed`/`telnet_connect_failed` 等）。本地 PTY/WSL 不产生该进度事件。

- 本地 PTY 与 WSL 无自动传输重连：进程退出进入 `Disconnected`（会话/终端模型/滚动历史保留，CLI/MCP 仍可显式调用 `session.reconnect` 原地重连并保留同一 session id/标签/输出）。**GUI reconnect 入口按连接类型区分（对齐 Tabby：仅 ConnectableTerminalTab 类型提供）**：SSH / Serial / Telnet 显示状态栏「重新连接」段、终端右键菜单「重新连接」、断开/失败时在终端区域以文本流显示「连接已断开 / 连接失败、按任意键重新连接」与重连阶段日志，并支持任意键重连；本地终端（Local：pwsh/cmd/shell 等）与 WSL 不渲染上述任何重连入口/按钮/提示与任意键触发（见 [12 UI 设计规范](12-ui-design.md) §4）。

### 10.2 清理

- 所有适配器必须实现幂等 `close()`。

- Unix：进程组 + SIGHUP。

- Windows：Job Object，须设置 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`，确保 Core 进程异常退出、句柄关闭时 OS 自动终止后代 PTY/SSH 子进程，无残留。

- 取消正在进行的连接尝试。

- 关闭端口转发与监听器。

- 释放串口独占句柄。

## 11. 测试矩阵

| 适配器 | 单元测试 | 集成测试 |
| --- | --- | --- |
| Local PTY | 参数解析、环境白名单 | 启动 shell、输入输出、resize、退出 |
| WSL | preset 解析 | 真实发行版、路径转换、进程清理 |
| SSH | 配置解析、状态机 | 本地 sshd、认证、转发、重连 |
| Serial | 参数校验 | 虚拟串口对、设备拔出 |
| Telnet | 协商状态机 | 本地 Telnet server、旧设备夹具 |
| Terminal Model | ANSI fixture | Vim/tmux/htop 回归 |

## 12. 不做

- 不自行实现 SSH。

- 不自行实现 ANSI parser。

- 不自行实现串口驱动。

- 不在 GUI 进程直接打开 PTY。

- 不把适配器细节泄漏到 Profile Schema 之外。
