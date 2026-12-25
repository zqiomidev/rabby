# 产品原则与范围

## 1. 产品定位

这是一个**轻量级、开源、以文件为核心**的终端工具，不是传统意义上的“终端模拟器”，也不是大而全的终端管理平台：

> **Dotterm — Profile-First Terminal Workspace**
> 以配置文件为唯一控制面，以 Core 进程为唯一运行中心，以 GPUI 为本地 GUI 的极简终端工作台。
> 产品定名 **Dotterm**，CLI 命令 `dotterm`；安装布局与迁移见 `14-naming-and-packaging.md`。

“轻量”在本项目中指**运行时与心智模型轻量**，而非一次性功能齐全：

- 单用户本地运行，无服务端、无数据库、无账号体系；配置即普通文件，可直接用 Git 版本化与手工编辑。
- 复用成熟库，不重造协议、终端状态机与编辑器；应用只做产品胶水。
- 通过分阶段交付控制复杂度：先打通最小闭环，再按需扩展连接类型与后台能力。

差异点不在“再多一种连接”，而在于：

- Profile 不只是连接收藏，而是应用配置、会话模板、主题、快捷键、快速命令与 MCP 的统一载体。

- GUI 不直接持有 SSH/PTY/串口连接；它只是 Core 的一个视图与输入设备。

- 没有传统设置窗口；设置、主题、语言、快捷键都通过 Profile 编辑完成。

- MCP 是本产品对外的 **MCP Server** 能力（供外部 Agent 驱动终端），不是侧边栏或聊天面板，也不是连接外部 MCP Server 的客户端。

## 2. 五条不可破坏的原则

### P1：一切配置皆 Profile

用户可见、可持久化的配置都必须能落到 Profile：

- 主题、语言、字体、密度、快捷键。

- 连接参数、Shell、工作目录、环境变量。

- 快速命令、命令模板、状态栏字段。

- MCP Server 启用、传输（stdio / Streamable HTTP）、认证 Token 引用、工具权限（allow / deny / default）。

- 界面布局尺寸（侧栏宽度、底部命令栏高度等）。

- 会话恢复、滚动历史、日志策略（时间戳/轮转、终端与调试日志、正则高亮规则，见 `13-logging.md`）。

**例外**：当前光标、临时选区、运行中输出、未保存草稿属于运行状态，不应被强行写回 Profile。是否恢复这些状态，由 Profile 中的 `runtime` 策略决定。

### P2：Core 是唯一事实来源

- GUI、CLI、MCP Server 不各自解析 Profile、不各自建立 PTY，统一经共享操作层调用 Core。

- Core 持有 Profile Registry、Session Registry、Terminal Model 与审计；MCP Server 是独立薄客户端进程（不内嵌在 Core），崩溃/重启不影响 Core 与 Session。

- 客户端断线不应中断 SSH、PTY 或 WSL 会话。

- 客户端重连后按事件序号恢复视图。

### P3：配置是声明式的，不嵌业务脚本

MVP 不支持任意 Lua/JS/Rhai 脚本注入 Core。只支持：

- `extends` 继承。

- 受控变量展开。

- 明确的快速命令模板。

- 受控 MCP 配置。

原因是安全边界、可校验性和跨客户端一致性。未来若增加脚本，必须放到独立沙箱进程。

### P4：复用成熟库，不重造协议与编辑器

- ANSI/VT：`vte` / `alacritty_terminal`。

- PTY：`portable-pty`。

- SSH：`russh`。

- 串口：`tokio-serial`。

- MCP：官方 `rmcp`。

- UI/Editor：GPUI + `gpui-kit`。

- 配置：Serde + YAML（唯一格式）+ JSON Schema。

应用只需实现“产品胶水”：Profile 模型、会话编排、UI 布局、终端渲染、输入编码、诊断映射。

### P5：没有设置窗口

GUI 只保留四个可交互区域，外加一条只读状态栏：

1. 顶部会话标签栏 + Profile 选择器（唯一连接/管理入口；无侧栏）。

1. 中间主工作区：终端；Profile 编辑器以同进程独立窗口按需打开（不占主工作区区域、不增终端标签）。

1. 底部贴边命令 dock（快速命令 chips + 命令输入区）与只读状态栏。

最底部会话状态栏只读展示当前活动会话连接状态/重新连接、录制开关与 IO 统计，不提供设置入口。除此之外没有菜单、设置窗口、MCP 面板或连接属性对话框。

## 3. 用户任务

### 首要任务

- 从 Profile 快速打开 SSH、WSL、PowerShell、pwsh、Git Bash、串口、Telnet。

- 同时管理多个会话。

- 编辑 Profile 时看到语法错误、Schema 错误和大纲。

- 使用快速命令减少重复输入。

- 修改主题/语言/快捷键时直接编辑 Profile。

### 次要任务

- 分屏、会话恢复、端口转发、MCP Tool 调用。

- 通过 CLI / MCP Server 批量打开会话、执行命令、读取状态。

### Agent 输入（一等公民）

大模型 Agent 不是通过 GUI 输入框，而是直接经 Core 提供的接口把命令/字节送入终端：

- CLI：`session input` / `command run`，供脚本与 Agent 编排调用。
- MCP：本产品作为 **MCP Server** 对内暴露受控 Tools，外部 Agent 通过 stdio / Streamable HTTP 连接并调用（权限与 Token 认证见 `08-mcp-server.md`）；CLI 与 MCP 共用同一操作层，参数、行为、错误码一致。
- GUI 与 CLI/MCP 共用 Core 的 `session.input` / `command.run` 单一入口，保证行为一致、可校验、可审计；`source` 由适配器固定（`gui`/`cli`/`mcp`）。

## 4. 明确不做

| 不做 | 原因 |
| --- | --- |
| 传统设置对话框 | 与“一切配置皆 Profile”冲突 |
| MCP 管理 UI / 聊天 UI | MCP Server 只提供工具与权限控制，不做管理面板或聊天界面 |
| 外部 MCP Server 聚合（MCP Client） | 当前产品只做 MCP Server 供 Agent 驱动终端，不连接第三方 MCP Server |
| 任意脚本配置 | 安全与校验成本过高 |
| 自研 ANSI/VT 解析器 | 非差异化，且极易出错 |
| 自研完整代码编辑器 | 非差异化，GPUI 生态已有可用组件 |
| 多用户远程 Core | 首版只做单用户本地 daemon |
| 内置 AI Agent / 模型对话 | 超出终端工作台范围 |
| SFTP 文件管理器 | 可作为后续适配器，但不进入 MVP |
| 插件市场 | 先保证 Profile 与 Core 契约稳定 |

## 5. 范围分层

为保持“轻量”定位，MVP 只交付最小可用闭环；其余能力按依赖顺序分阶段加入，不进入首版必达清单。

### 当前必达范围（Core 优先，GUI 最后交付但必须完成）

- Core daemon + GUI / CLI / MCP Server 客户端（共用 IPC；CLI 与 MCP Server 共用共享操作层 `core-client`）。
- **YAML 单格式** Profile：继承、Schema 校验、热更新、乐观锁保存（不再支持 TOML）。
- 顶部 Profile 选择器与内置独立窗口 Profile 编辑器（YAML 语法高亮、行号、折叠、大纲、诊断、补全、Hover、格式化、保存冲突、`secret://` 引用与未保存确认；编辑窗口按需打开，不占终端主区域）；底部命令栏支持拖拽调整大小；侧栏保持移除。
- 连接类型：本地 PTY、SSH、WSL、Serial、Telnet；PowerShell、pwsh、Git Bash 作为本地 Shell 模板（WSL 同时用于本地测试环境，不需要开发 Linux 版终端）。
- 会话标签、关闭、重连；**分屏暂缓**（后续再做）。
- 底部命令栏（上：快速命令 chips；下：整块多行命令输入框）+ 目标选择器、状态栏。
- 语义主题 Token 与至少两套内置主题。
- **MCP Server**：stdio / Streamable HTTP；HTTP Bearer Token 认证；工具级权限（allow/deny/default），默认允许全部读写工具，**密钥读取永远硬禁止**；与 CLI 参数/行为/错误一致。
- Agent 输入接口：`session.input` / `command.run`（GUI/CLI/MCP 统一入口）。

### 后续增强

- SSH 高级能力：端口转发、ProxyJump、主机证书、agent/2FA 实测与增强。
- 会话永久恢复、Workspace 恢复、多窗口与工作区模板、配置导入。
- GUI 分屏；可访问性与性能优化。
- 串口高级设备兼容矩阵、配置云同步等。

## 6. 成功指标

| 指标 | 目标 | 验收方法 |
| --- | --- | --- |
| 冷启动到可用终端 | 本地 ≤ 1.5s；SSH 取决于网络 | 从双击图标到首个可输入终端计时，取 10 次中位数 |
| 终端输出吞吐 | 100k 行输出滚动 ≥ 60fps，帧耗时 p95 ≤ 16ms | 固定 ANSI 夹具（`vtebench`）+ 长输出压测 |
| 滚动缓冲内存 | 单会话硬上限 16 MiB（约 10k 行，可配置），不随输出无限增长 | 持续输出 1M 行后采样 RSS，验证稳定 |
| Profile 校验 | 典型文件（≤ 200 行）50ms 内返回语法与 Schema 诊断 | 单元测试计时 |
| 配置热更新 | 文件保存后 300ms 内生效或明确报错 | 集成测试：外部写文件到 Registry 更新 |
| GUI 崩溃 | Core 会话继续运行，重启 GUI 可恢复输出 | 强杀 GUI 进程后重连 |
| Core 崩溃 | 客户端 3s 内收到明确状态，不伪装在线 | 强杀 Core 进程后观察客户端 |
| 子进程清理 | Windows 上 Core/GUI 退出后无残留 PTY/SSH 子进程 | Job Object 枚举进程验证 |
| MCP Server | stdio/Streamable HTTP 可握手与调用；HTTP Token 认证 401/200；工具权限 allow/deny/default 生效；密钥读取永远被拒；工具与 CLI 参数/结果/错误一致 | 真实 MCP 客户端 + 权限矩阵集成测试 |

## 7. 交互命名

统一使用以下术语，避免文档与代码漂移：

- **Profile**：一份可编辑配置文档。

- **Profile Registry**：Core 中所有 Profile 的索引与合并结果。

- **Session**：由 Profile 创建的一次运行实例。

- **Workspace**：GUI 当前的标签、分屏与布局。

- **Quick Command**：Profile 中声明的可参数化命令。

- **MCP Server**：本产品对外暴露的 MCP 服务入口，供外部 Agent 通过 Tools 驱动终端。
- **MCP Tool**：MCP Server 暴露的受控操作，与 CLI 共用同一 canonical operation 与参数语义。
- **MCP Token**：Streamable HTTP 传输使用的 Bearer Token（`secret://` 引用），与密钥值一样不得泄露。

- **Diagnostic**：语法、Schema 或语义错误。
