# 实施路线与风险

## 1. 分阶段策略

不要把“支持所有连接类型”作为第一个里程碑。先证明 GUI 地基与 Core/GUI 分离、Profile 编辑与终端渲染，再按依赖顺序扩展连接类型与后台能力。

各阶段只表示**技术依赖与交付顺序**，不设工期估算：代码由 AI 辅助生成，投入以“验证通过 / 闭环成立”为准，而非人周。

> 当前执行顺序：**Core 核心与适配器 → 共享操作层 + CLI / MCP Server（Agent 自动化）→ 工程与体验 → GUI（最后交付但必须完成，含 Profile 栏、Profile 编辑器与诊断；侧栏/底部栏可拖拽调整；分屏暂缓）**。
> 产品只做 MCP Server（供外部 Agent 驱动终端），不做 MCP Client；WSL 既是连接适配器（Windows-only），也是本地真实 SSH/Telnet 联调测试环境，不要求开发/发布 Linux 版终端。

## 2. 阶段 0：GUI 地基生死线（首要门槛）

### 目标

用最小代码证明最关键、最不可控的技术栈可用。**这一阶段是 go/no-go 决策点**：不过关，不得进入功能开发。

### 必须完成

- GPUI 自定义终端 Element 显示 `alacritty_terminal` 网格。
- 宽字符、组合字符、emoji、连字、中文 IME、高 DPI cell 取整、选区与透明叠加。
- 100k 行输出下的帧率与背压验证。
- `portable-pty` 启动本地 Shell。
- Core IPC + GUI 客户端。
- YAML Profile 解析与校验；Editor 显示 YAML 高亮、行号、诊断。
- 两套主题 Token 切换。
- Windows / macOS / Linux CI 编译矩阵。

### 通过条件

| 项目 | 通过标准 |
| --- | --- |
| **终端渲染（生死线）** | `top`、`vim`、`tmux`、`htop` 显示正常；中文 IME 输入正常；100k 行输出滚动 ≥ 60fps、p95 帧耗时 ≤ 16ms；单会话滚动缓冲内存 ≤ 16 MiB |
| GPUI | 三平台可启动，无 GPU 驱动硬崩溃 |
| Editor | YAML 输入、折叠、IME 正常 |
| Core/GUI | GUI 退出后 Shell 继续运行 |
| Profile | 错误定位到行列 |
| 主题 | 深浅主题切换无需重启 |

### 失败处理（退出条件）

1. `gpui-kit` Editor 不满足需求 → 降级 `gpui-base`，只复用交互原语。
2. `alacritty_terminal` 所有权困难 → 一线程一会话 actor。
3. **GPUI 终端渲染或平台支持阻塞** → 先评估固定提交与最小补丁；若仍无法满足“生死线”通过标准，则暂停功能开发，重新评估 GUI 后端方案并更新 ADR，而不是带病推进。

## 3. 阶段 1：垂直切片（MVP 闭环）

### 目标

打通一个完整用户任务：

```text
编辑 Profile → 保存校验 → 启动本地终端 → 输入命令 → 关闭会话
```

### 范围

- Profile Registry；YAML 解析、继承、Schema、原子保存、热更新、冲突（唯一格式 YAML，不支持 TOML）。
- Profile 侧栏与编辑器（高亮/行号/折叠/大纲/诊断/补全/格式化/保存冲突）、主题 Profile。
- 本地 PTY；会话标签、状态栏、QuickBar（快速命令 + 多行输入框）；侧栏与底部命令栏可拖拽调整大小（尺寸持久化到 `global.yaml`）。
- 分屏暂缓，作为后续增强。

## 4. 阶段 2：远程连接与扩展格式

### 目标

支持 SSH、WSL、串口、Telnet 连接（Profile 统一 YAML，不再扩展 TOML 等价格式）。

### 顺序

1. SSH：密钥、agent、密码、known_hosts（含 hashed / revoked / cert-authority）、keyboard-interactive 2FA、ProxyJump、端口转发、重连。
2. WSL 连接适配器（Windows-only，复用系统已有 `wsl.exe`/ConPTY；同时用 WSL 环境做真实 SSH/Telnet 测试）。
3. Serial（`tokio-serial`）。
4. Telnet（Tokio TCP 受控子集）。
5. Profile 统一 YAML 单格式；移除实验性 TOML 支持。

### 通过条件

- GUI 与 CLI 同时附加同一 Session。
- 断线重连不丢失滚动历史。
- 端口转发可取消且无泄漏。
- Windows 子进程无残留（Job Object）。
- WSL 会话可从 Core/CLI 正常打开、输入、resize、关闭且无残留进程。

## 5. 阶段 3：MCP Server 与体验完善

### 范围

- **MCP Server** 独立进程（`apps/mcp-server`，`rmcp` Server）：stdio / Streamable HTTP；工具与 CLI 共用共享操作层 `core-client`，参数、行为、结果与错误码一致。
- HTTP Bearer Token 认证（`secret://` 引用，默认仅 loopback）；工具级权限（allow / deny / default，默认允许读写工具）；**密钥读取永远硬禁止**。
- 会话永久恢复、Workspace 恢复、多窗口、配置导入与 Schema 迁移、配置导入。
- GUI 可访问性与性能优化；分屏等后续增强。
- MCP Server 审计（`source=mcp`）与取消/超时语义；OAuth 等按后续需求扩展。
- 低优先级（暂不排期）：日志记录/时间戳/轮转（调试日志 + 会话日志）与日志正则高亮规则（见 [13-logging.md](13-logging.md)）。
- 命名与安装布局：产品定名 **Dotterm**（`dotterm-gui.exe` 根目录、`dotterm-core.exe` 根目录、`bin\dotterm.exe` 唯一入 PATH），迁移清单见 [14-naming-and-packaging.md](14-naming-and-packaging.md)，待当前并行分支合并后执行。

## 6. 风险登记

| 风险 | 概率 | 影响 | 缓解 |
| --- | --- | --- | --- |
| GPUI 终端渲染能力不足（生死线） | 中 | 极高 | 阶段 0 首要门槛；不过关则评估补丁或重新评估 GUI 后端 |
| GPUI pre-1.0 API 破坏 | 高 | 高 | 钉版本/提交；隔离 GUI 层；升级测试 |
| GPUI Linux 驱动问题 | 中 | 高 | Vulkan 最低要求；软件渲染降级；CI 实机 |
| GPUI Kit Editor 不满足 YAML | 中 | 高 | 阶段 0 spike；降级 base；必要时换编辑器组件 |
| `alacritty_terminal` 跨线程 | 中 | 中 | actor per session |
| PTY 同步 I/O 阻塞 Tokio | 高 | 中 | 专用线程或 spawn_blocking |
| SSH known_hosts 语义 | 高 | 高 | 严格默认；独立校验层；真实 sshd 测试（含 hashed/revoked/CA） |
| Windows 子进程残留 | 中 | 高 | Job Object（`KILL_ON_JOB_CLOSE`）；退出测试 |
| Telnet crate 维护不足 | 中 | 中 | 阶段 2 验证；准备 Tokio codec 替代 |
| Profile 继承复杂化 | 中 | 中 | MVP 只支持 extends；限制深度；禁止脚本 |
| 秘密泄露 | 低 | 极高 | Keychain；SecretString；日志审计 |
| 终端输出背压 | 中 | 高 | 有界 channel；合并 delta；snapshot 恢复 |
| 范围膨胀 | 高 | 高 | 严格按范围分层与 MVP 验收，阶段 2/3 不回灌 MVP |
| MCP Server Token 泄露/未授权访问 | 中 | 极高 | HTTP 默认仅 loopback、强制 Bearer Token、常量时间比较、日志脱敏、非 loopback 需显式配置 |
| MCP 工具越权/密钥泄露 | 中 | 极高 | 默认允许读写但密钥读取硬禁止；工具级 allow/deny/default；deny 优先；单元测试覆盖权限矩阵 |
| CLI/MCP 行为漂移 | 中 | 中 | 共用 `core-client` 共享操作层 + 契约一致性测试；`source` 由适配器固定 |

## 7. 关键架构决策记录（ADR）清单

实施前必须形成以下 ADR：

1. GPUI / GPUI Kit 版本与来源，以及 GUI 后端退出条件。
2. Terminal Model 与线程所有权。
3. IPC 协议与版本策略。
4. Profile Schema 与继承语义。
5. SSH known_hosts 与认证策略。
6. Windows 子进程生命周期。
7. MCP Server 认证（Token）、工具权限与审计模型。
8. 主题 Token 与字体分发。
9. 应用许可证与第三方代码政策。
10. Workspace 恢复与运行状态边界。

## 8. 性能验收

| 场景 | 目标 | 验收方法 |
| --- | --- | --- |
| 本地 Shell 启动 | ≤ 1.5s | 10 次中位数 |
| 100k 行滚动 | ≥ 60fps，p95 帧耗时 ≤ 16ms | `vtebench` 夹具 + 长输出压测 |
| 滚动缓冲内存 | 单会话 ≤ 16 MiB，不随输出无限增长 | 持续输出 1M 行后采样 RSS |
| 10 个 SSH 会话 | Core 内存稳定，GUI 可操作 | 长时并发压测 |
| Profile 100 个 | 全量加载 ≤ 500ms | 集成测试计时 |
| 热更新 | ≤ 300ms | 外部写文件到 Registry 更新 |
| GUI 重连 | 1s 内恢复可见网格 | 断线重连计时 |
| Core 关闭 | 3s 内客户端收到状态 | 强杀 Core 观察客户端 |
| 终端输入延迟（`ll` 短键入） | 真实 GUI p50 首字可见 ≤ 16ms、全部可见 ≤ 50ms（持续改善目标） | `bash scripts/perf/run-input-latency.sh`：Core/PTY/JSON IPC 逐键 p50/p95/p99 + 真实 GUI SendInput 探针 + JSON vs SHM 对比（当前实测首字 p50 ~1ms、全部 ~21ms；详见 docs/02 §5.6） |

## 9. 发布策略

- 先发布单平台 alpha，再扩展三平台。
- 每个版本附带 Profile Schema 版本。
- Schema 升级提供迁移命令。
- 保持 Profile 向后兼容至少两个 schema 主版本。
- 发布前运行真实设备与真实服务器测试矩阵。

## 10. 最终建议

这个项目最大的技术风险不是 SSH 或串口，而是：

1. **GPUI 生态的版本与编辑器成熟度，以及自定义终端 Element 的渲染能力（生死线）**。
2. Core/GUI 事件流与终端模型的性能边界。
3. Profile 系统能否保持“强大但不变成脚本平台”。

因此应先用阶段 0 验证 GUI 地基，再用阶段 1 垂直切片证明产品闭环，随后按依赖顺序扩展连接类型与后台能力。不要在阶段 0 通过之前投入大量 UI 细节或连接类型。
