# 开发进度

> 本文件是项目唯一的开发进度与待办记录。每轮开发/合并结束后更新本页顶部的「当前快照」与待办勾选；历史变更记录见 [CHANGELOG.md](../CHANGELOG.md)，不要另起进度文件。
> 项目元信息（名字、版本、仓库、许可证等）统一在根 `Cargo.toml` 的 `[workspace.package]` 维护，子 crate 只继承不写死。

## 当前快照

| 项 | 值 |
| --- | --- |
| 更新时间 | 2026-12-26 |
| 分支 / 提交 | `master` 本地（未推送；按用户约束未经明确指示不 push）：已线性合入 `feat/sdk-full-coverage`（`c003f72`）、`feat/embed-mcp-http`（`5bac72f`、`54ccb4f`）、`feat/builtin-editor`（`a419997`、`d62f4b6`、`a4af623`）及测试竞态修复（`9f4cb2d`）；worktree 槽位 `../terminal-wt-1/2/3/4` 保留空闲 |
| 本轮状态 | ① GUI 同进程独立窗口内置 Profile 编辑器（多窗口、独立 IPC、切换文件、builtin 物化、冲突/三路合并/关闭确认、外部编辑器可选，GUI e2e 109 checks）；② `dotterm-sdk` 全量能力覆盖（system/profile/session 全操作、data plane、plugin/hooks、事件强类型、阻塞门面与 `plugin_hooks` 示例）；③ MCP Streamable HTTP 可选内嵌 Core（`mcp_server.http.auto_start` 默认 false，Token/CIDR IP/Host/Origin/可信代理/限额/并发/超时/限速配置化、热启停与状态，docs/08 §4） |
| 测试状态 | 非 GUI 全量测试通过（core 51 passed/7 ignored、core-client 46、mcp-server 35+25、profile 58、plugin 27、SDK 10+23+1、protocol 17+2+4 等）；GUI 76+3+5（非 GPU）/85+4+5（GPU）；core e2e 252 断言、MCP e2e 25、SDK e2e 40、插件 e2e 20、compat matrix 通过、GUI 实机 e2e 109 检查通过；release 体积见 `docs/19-release-size-optimization.md` |
| 开发方式 | 单一事实来源 + 常驻复用 worktree 槽位（`../terminal-wt-1/2/3/4`，共享 target `D:/Workplace/Codes/.cargo-target`，禁止反复新建/删除）；短命分支合并到主分支采用线性合并（rebase/cherry-pick，不产生 merge commit） |

### 验证命令与当前结果

| 命令 | 结果 |
| --- | --- |
| `cargo check --workspace --exclude dotterm-gui` | 通过 |
| `cargo test --workspace --exclude dotterm-gui` | 全部通过（0 failed；core 51 passed / 7 ignored，core-client 46、mcp-server 35+25、profile 58、plugin 27、SDK 10+23+1 等） |
| `cargo test -p dotterm-gui --no-default-features` | lib 76 + main 3 + yaml_comments 5 通过（2 ignored） |
| `cargo test -p dotterm-gui`（默认 `gpu`） | lib 85 + main 4 + yaml_comments 5 通过（2 ignored） |
| `cargo check -p dotterm-gui` / `cargo build -p dotterm-gui` | 通过（无 warning） |
| `bash scripts/e2e/run-core-e2e.sh` | 通过：`ALL E2E CHECKS PASSED (252 assertions)`（含内嵌 MCP HTTP 状态断言） |
| `bash scripts/e2e/run-mcp-server-e2e.sh`（`SKIP_BUILD=1`） | 通过：25/25（含内嵌 HTTP 自动启动/鉴权/IP/可信代理/热更新/限额等新增用例） |
| `bash scripts/e2e/run-sdk-e2e.sh` | 通过：40 checks（含 plugin/hooks、session.read、阻塞门面等） |
| `bash scripts/e2e/run-plugin-e2e.sh` | 通过：20 checks（含注释保留断言） |
| `bash scripts/e2e/run-compat-matrix.sh` | 通过（4 golden + 2 lenient + SDK 23 集成） |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -BinDir D:/Workplace/Codes/.cargo-target/debug` | 通过：109 checks（真实窗口/键盘鼠标/IPC/PTY；新增内置独立窗口编辑器打开/聚焦/切换/保存刷新/注释保留/诊断/脏关闭确认/builtin 物化/外部编辑器/打开文件夹；截图 `target/gui-e2e`） |
| 资源基线（`scripts/perf/RESOURCE-BASELINE.md`） | debug/release CPU/内存/多会话/1M 行/Release 体积基线已记录 |
| Release 体积（`docs/19-release-size-optimization.md`） | `cgu=1 + lto=fat`；内嵌 MCP HTTP 后 `dotterm-core.exe` 19,473,920 字节（14,277,632 → +5,196,288 / +36.4%）；内置编辑器后 `dotterm-gui.exe` 17,640,960 字节（基线 17,529,344 → +111,616 / +0.64%） |
| 真实 WSL sshd / telnetd（此前轮次实测） | 通过：private_key/password/keyboard-interactive/known_hosts/转发/重连；telnetd 登录/交互/快照 |

## 未完成事项优先级排序（2026-12-24）

> 排序原则：先修复正确性/安全/数据丢失和阻塞发布的问题，再补用户可见体验，最后做扩展能力。标「进行中」的条目已分配给后台并行分支，尚未合并到 master。

### P0：高优先，先收口

1. **合入并验收两个并行分支（已完成）**
   - `terminal-wt-1`（`feat/gui-status-reconnect`）：会话状态栏、原地重连、日志录制、悬浮底部栏、侧栏默认收起、标签去序号、Profile 去连接状态、终端右键菜单；已按用户设计语言调整为终端顶部会话工具栏 + 只读底部状态栏。
   - `terminal-wt-2`（`feat/perf-ipc-bg`）：输入延迟优化、JSON/可选共享内存数据面、CLI/MCP 后台非聚焦模式；已合入并完成 core/MCP/GUI e2e。
2. **跨平台密钥存储修复（已完成）**
   - 启用 `windows-native` / `apple-native` / `sync-secret-service` 原生后端，`SecretStore` 串行 blocking worker，拒绝 mock/非持久后端，禁止明文回退；补测试与 docs/04 同步。
3. **资源占用基准与发布体积评估（已完成）**
   - 新增 `scripts/perf/run-resources.ps1` 并完成 debug/release 完整基线：`scripts/perf/RESOURCE-BASELINE.md`（Release `dotterm-core` 16.00 MiB、`dotterm-gui` 19.07 MiB、`bin/dotterm.exe` 11.71 MiB；安装目录 46.79 MiB / zip 16.66 MiB；1M 行内存增量约 +15 MiB；20 会话 WorkingSet debug 31.04 / release 23.21 MiB）。并行负载下吞吐绝对值需空闲时复测。

### P1：下一轮核心体验/发布前

4. **主题与图标个性化补全（已完成）**：Profile `icon`/`icon_color`/自定义 SVG 资源校验、主题 `icons` 调色板（`extends` 深合并）、内置语义图标覆盖、`appearance.opacity`/`padding` 接入；docs/09/docs/04 同步。
5. **国际化（i18n）（已完成）**：接入 `rust-i18n`，嵌入 `zh-CN`/`en-US` 资源，`global.app.locale` > 系统 locale > zh-CN，Profile 热切换，GUI/菜单/通知/编辑器文档迁移，稳定错误码与缺失 key 测试；新增 docs/16-i18n.md。
6. **GUI 体验收尾**：GUI scrollback 内容恢复、真实桌面/键鼠 e2e 稳定性、三平台/读屏人工复核（按环境分批）。
   - 已完成：会话状态栏/重连/录制开关/悬浮底部栏/侧栏默认收起/标签去序号/Profile 去连接状态/终端右键菜单（`feat/gui-status-reconnect` 合入 master `ea2a81d`）；会话操作按钮置于每个终端顶部、窗口顶栏下方的会话工具栏右侧，底部状态栏只读；移除居中弹窗式连接提示条；优化播放/暂停图标并放大配置齿轮；i18n 分支同步加固 e2e 焦点重试；scrollback 历史查询/持久化恢复（`session.history`、`include_scrollback`、16 MiB 上限与控制字符剥离，已合入）；底部命令栏改为单面板双区域（轻量 chip 区 + 无框输入区，去发送按钮/键位提示条，Enter 发送/Shift+Enter 换行，内置两条快速命令，添加/编辑共用双字段弹窗，已合入）；tmux 风格底部 dock + 分段状态栏；**移除侧边栏与内置 YAML 编辑器**，Profile 选择器唯一入口（无模板、单击连接、打开文件夹、外部编辑器配置 `app.editor`）、紧凑自动消失 toast、冗余提示清理；自动检测本机 Shell/`~/.ssh/config`/WSL/串口只读 Profile；便携数据目录与全部用户可见 YAML man 风格注释；release 体积优化（`cgu=1 + lto=fat`）。
   - 已完成（2026-12-26）：同进程独立窗口内置 Profile 编辑器（每文件一个窗口、文件切换、Core `profile.read/save/validate/watch` 乐观锁与冲突/三路合并、builtin 物化为用户副本、脏关闭确认、外部编辑器可选；`feat/builtin-editor` 合入，GUI e2e 109 checks）。
   - 剩余：三平台/读屏人工复核（按环境分批）；内置编辑器真实中文 IME 人工复核与并排差异面板（后续可选）。

### P2：功能扩展与工程完善

7. **外部 SDK / 插件 / Hook**：按 `docs/15-plugin-sdk.md` 分阶段实现；2026-12-25 拍板 v1 精选插件能力面（§6.4）：声明式工具栏/动作注册、终端数据只读读取（`session.read`）、批量 `terminal.output` 订阅（默认关闭）、观察型 Hook、声明式数据贡献、权限门控（未声明拒绝、密钥硬禁止、不开放任意 GUI/DOM 与连接适配器扩展）。
   - 已完成：Phase 0（协议兼容性加固：`ClientSource::Sdk/Plugin`、能力协商 `system.negotiate`、未知字段/事件/错误码容错、宽松 IPC 解码与兼容夹具）与 Phase 1（`dotterm-sdk` 外部 SDK、事件订阅、示例与 SDK e2e 14 checks）已线性合入 master。
   - 已完成（2026-12-26）：SDK 对外接口全量补全（`system.*`、`profile.watch`、`session.logging/stats/history/read/snapshotSlice`、数据面、`plugin.*`/`PluginClient`、`hooks`/`HookEvent`、阻塞门面与 `plugin_hooks` 示例；SDK e2e 40 checks，`feat/sdk-full-coverage` 合入 `c003f72`）。
   - 已完成（v1）：Phase 2/3（`crates/plugin` Manifest/诊断/权限/发现/外部进程 Host、`global.yaml` `plugins` 授权、`plugin.hello/list/status/action`、`session.read` 有界只读、`hooks.subscribe` 观察型 Hook、权限强制与审计、CLI 插件命令、GUI 状态栏「更多」插件动作；插件 e2e 20 checks）已线性合入 master；后续增量（`command.before/after` 等事件、多语言 SDK 绑定、插件签名/分发）见 docs/15 已知限制。
   - 调研结论（docs/17）：MCP Server 不应/不能做成 Core 插件，也不应基于 `dotterm-sdk` 重写；MCP 与 SDK 统一复用 `core-client`；CLI/GUI 不适合插件化。
   - 已完成（2026-12-26，用户新拍板）：MCP Streamable HTTP 可选内嵌 Core（`feat/embed-mcp-http` 合入 `5bac72f`/`54ccb4f`；`auto_start` 默认 false，Token/IP-CIDR/Host/Origin/可信代理/限额/并发/超时/限速配置化，热启停与 `core status` 只读状态；stdio 与外部 HTTP 保留；core e2e 252 断言、MCP e2e 25；`dotterm-core.exe` release +5,196,288 字节）。
8. **CLI/MCP 与连接增强**：MCP 流式通知/Resources（后续）、SSH `cwd` 无回显、SOCKS5 认证、GUI OTP 独立挑战、`app_log` 独立日志视图。
   - 本轮已完成：便携数据目录（`crates/paths`、`DOTTERM_DATA_DIR`/`data/`/用户目录回退/旧配置复制迁移）；全部用户可见 YAML man 注释与保存保留；自动检测 Profile（`crates/profile-detect`，Shell/SSH config/WSL/串口，只读+5s TTL+用户覆盖）；release 体积优化（core/cli/mcp/gui 约 14.3/10.5/9.7/17.5 MB）；外部编辑器配置与打开文件夹（`app.editor` > `DOTTERM_EDITOR` > `EDITOR` > 系统默认）；轻量编辑器选型调研（docs/18）；内置独立窗口 Profile 编辑器（GPUI 多窗口、默认打开用户 Profile/global.yaml 与 `profiles` 目录切换、builtin 物化只读保护、冲突/三路合并/脏关闭确认）；MCP Streamable HTTP 可选内嵌 Core 与安全配置（docs/08 §4）。
9. **真实设备/环境矩阵**：Windows ssh-agent/Pageant、Serial 热拔出、Telnet 设备兼容矩阵。

### P3：暂缓/后续

10. 终端分屏（用户已明确暂缓）。
11. 插件市场、多语言 SDK 绑定、远期末端/云同步等扩展能力。

## 各模块进度

状态图例：✅ 完成（有测试）｜🟡 部分完成 / WIP｜⛔ 未开始｜⚠️ 已知问题

| 模块 | 状态 | 说明 |
| --- | --- | --- |
| `docs/00`–`19` | ✅ | 设计文档与调研（docs/15 SDK/插件/Hook 已实现 v1 + SDK 全量覆盖；docs/16 i18n；docs/17 MCP 插件化/SDK 调研；docs/18 编辑器选型 + 内置编辑器落地；docs/19 release 体积含 Core 内嵌 MCP 新基线）；docs/04 含自动检测与 MCP HTTP 安全配置规范 |
| 根 `Cargo.toml` | ✅ | 工作区含 `apps/core`、`apps/cli`、`apps/gui`、`apps/mcp-server` 与 20 个 crates；共享 target 配置；release `cgu=1 + lto=fat` |
| `crates/protocol` | ✅ | `session.focus`/`session.history`/`ClientSource::Sdk/Plugin`/`system.negotiate`/插件与 Hook 消息/`mcp.httpStatus`；`ProfileSummary.auto` additive 字段；兼容性夹具 |
| `crates/ipc` | ✅ | 长度前缀 JSON IPC + 宽松解码（`LenientFrame`）；17+2 测试通过 |
| `crates/profile` | ✅ | YAML-only、BOM 容错、`app.editor` 字段、MCP HTTP 安全配置（auto_start/IP-CIDR/Host/Origin/trusted_proxies/limits）；Auth/known_hosts/ProxyJump/转发/2FA；58 测试通过 |
| `crates/profile-store` | ✅ | YAML-only 发现/校验/热更新/原子保存/冲突/extends；自动检测 Profile 合并（`ProfileScope::Auto`、5s TTL、覆盖/只读）；man 注释模板（含 MCP 安全项）；19 测试通过 |
| `crates/paths` | ✅ | 统一数据根解析（`DOTTERM_DATA_DIR` > 可写 `data/` > 用户目录回退；开发态检测）；12 测试通过 |
| `crates/profile-detect` | ✅ | 本机 Shell / `~/.ssh/config` / WSL / 串口自动检测（只读、安全、超时/缓存）；22 测试通过 |
| `crates/secrets` | ✅ | keyring 原生持久后端 + 串行 blocking worker + 拒绝 mock 内存后端；`secret://` 明文不回显 |
| `crates/terminal-model` / `crates/session` | ✅ | 基线/样式表；`runtime.reconnect`、`runtime.restore` + scrollback；Supervisor 聚焦；39 测试通过 |
| `crates/plugin` / `crates/sdk` | ✅ | 插件 Manifest/权限/Host 与观察型 Hook v1；SDK 全量覆盖（system/profile/session/data plane/plugin/hooks/事件/阻塞门面，10+23+1 测试与 40 checks e2e；另 25 项 mcp_server_fixtures） |
| `crates/adapter-pty` / `serial` / `ssh` / `telnet` / `wsl` | ✅/🟡 | PTY/SSH/WSL 完整；Serial/Telnet 真实设备矩阵待补（COM3/WSL telnetd 已验） |
| `apps/mcp-server` | ✅ | 16 工具、stdio + Streamable HTTP、Bearer Token、访问守卫/限额/限速、权限/硬禁止密钥、`source=mcp`；35 单测 + 25 e2e；内核可被 Core 复用（内嵌 HTTP） |
| `apps/core` | ✅ | 组合根（Local/SSH/WSL/Serial/Telnet/插件/Hook/自动检测/数据目录/MCP HTTP 内嵌管理）；51 passed / 7 ignored；core e2e 252 断言 |
| `apps/cli` | ✅ | 全量命令 + `mcp` 单命令 + `plugin list/validate/enable/disable` + `core status` 的 `mcp_http`；16 单测 |
| `scripts/e2e` / `scripts/runtime` / `packaging` | ✅ | core e2e 252、MCP 25、SDK 40、插件 20、GUI 实机 109、compat matrix；runtime/packaging 适配数据目录与共享 target、release 拆分构建 |
| `apps/gui` | ✅ | 同进程独立窗口内置 Profile 编辑器（多窗口/文件切换/冲突三路合并/脏关闭确认/builtin 物化/外部编辑器可选）；顶部 Profile 选择器；tmux 风格 dock + 分段状态栏；紧凑自动消失 toast；自动检测 Profile 接入；76+3+5（非 GPU）/85+4+5（GPU）测试、GUI e2e 109 checks |

### 已知问题 / 待办（环境/范围限制）

- **环境受限的实机项**：Windows ssh-agent/Pageant（服务 Disabled、无权限启动；mock agent 单测覆盖）；Serial 热拔出实测；Telnet 真实设备兼容矩阵；三平台（macOS/Linux）实机验证；真实 GPU 桌面帧率复核与读屏软件人工复核。
- **功能增强/暂缓**：终端分屏（暂缓）；GUI 多因子 OTP 独立挑战交互；`app_log` 独立日志视图（匹配引擎已就绪）；SSH `cwd` 仍 `cd --`（无便携无回显方案）；SOCKS5 CONNECT 无认证；MCP 流式通知/Resources。
- **自动检测已知限制**（docs/04 §6.7）：`Include` 仅支持简单 `*`/`?` 通配；`Match` 块忽略；`ProxyJump` 仅映射配置内其他别名；`%u` 等 token 未展开；WSL 发行版名仅 ASCII；`extends` auto id 未纳入 `known_ids`；auto 条目 revision 固定 1、无 `profile.changed` 事件（5 秒 TTL）。
- **编辑器与外部工具（docs/18）**：已恢复同进程独立窗口内置 Profile 编辑器（每文件一窗、文件切换、冲突三方合并/覆盖确认、builtin 物化为用户副本、脏关闭确认；`secret://` 仅引用）；外部编辑仍可选（`global.yaml app.editor` > `DOTTERM_EDITOR` > `EDITOR` > 系统默认）；已知限制：不提供新建草稿流程、冲突无并排差异面板、真实中文 IME 未人工验证。
- **MCP/插件边界（docs/17）**：MCP Server 不改为 Core 插件、也不基于 SDK 重写；stdio 与外部 HTTP 保持独立进程并复用 `core-client`；用户新拍板后 Core 可选内嵌 Streamable HTTP（`auto_start` 默认 false，完整安全配置见 docs/08 §4），Keychain Token 轮换需触发 global.yaml 变更或重启 Core，与外部手动 HTTP 同端口会冲突；插件 v1 不开放 Profile/会话生命周期管理；SDK 已补 `plugin`/`hooks` API；安装版目前不含 `dotterm-mcp-server.exe`。
- **已知构建/数据注意**：共享 target（`.cargo-target`）下多 worktree 并行构建可能互相覆盖/锁等待，合并后已 `cargo clean` 并重建验证；便携 `data/` 布局仅在安装根可写或 `.portable`/`DOTTERM_PORTABLE=1` 时启用，只读安装目录自动回退用户目录；旧 `~/.config/dotterm` 仅复制迁移不删除。
- **GUI 实机 e2e 环境依赖**：Windows 桌面交互会话；脚本会临时将 GUI 置顶、关闭测试窗口并恢复/释放临时 Core；截图输出到 `target/gui-e2e`。测试主机若被中文 IME 占用，脚本会临时对测试窗口解除 IME 绑定（不改系统输入法）。
- **测试环境**：WSL `Ubuntu-24.04` 的 sshd（2222）/ telnetd（2323）为临时启动，WSL 重启后需重新按 `scripts/runtime/wsl-test-env.sh` 启动。

## 待办清单（按模块 / 功能，完成一项勾一项）

> 用法：`[ ]` 未完成，完成后改为 `[x]`。优先级：P0 Core → P1 CLI/MCP 自动化 → P2 工程 → P3 GUI（最后做）。

### P0 Core：Profile / 配置

- [x] `AuthMethod` 序列化命名对齐 docs/04（`private_key` / `keyboard-interactive`，兼容旧名 alias）
- [x] `KnownHostsConfig.policy` 默认值决策与实现（`accept-new`，Schema 不再必填）
- [x] JSON Pointer → 源码行列映射（YAML SpanMap；TOML 映射随 YAML 单格式收敛一并移除）
- [x] **收敛为 YAML 单格式**：已移除 TOML 解析/SpanMap/存储/CLI import-migrate/GUI 编辑器/测试/fixtures 与依赖；`.toml` 忽略或返回 `unsupported_format`；根 `toml` 依赖已删除
- [x] UTF-8 BOM 容错：`profile::parse` 忽略文件头 BOM，诊断 Span 行列与无 BOM 文件一致（Windows 记事本等编辑器保存的 Profile 可正常加载）
- [x] `extends` 跨文件字段来源的诊断归属确认与边界用例补齐（registry 级跨文件归属 + YAML 夹具）

### P0 Core：连接适配器与运行时

- [x] Serial 适配器（`tokio-serial`）+ Core `session.open` + 错误码 + 测试
- [x] Telnet 适配器（受控 Tokio TCP IAC/NAWS/TTYPE/NVT）+ Core `session.open` + 本地假服务器集成测试
- [x] SSH 连接超时覆盖 TCP/握手/认证/PTY/shell 全流程 + post-auth 挂起测试
- [x] `mcp.status` / `mcp.invoke` 接入 Core（内嵌 `crates/mcp` 运行时 + 独立 `apps/mcp-client` 入口）
- [x] 真实 OpenSSH sshd 实测：private_key / 加密私钥 + passphrase / password / root 登录；known_hosts strict / accept-new / 不匹配拒绝
- [x] 真实 sshd 实测 keyboard-interactive（多轮、正确/错误密码）与 known_hosts hashed / `@revoked` / 主机证书 `@cert-authority` 真实夹具（新增 37 项通过）
- [ ] Windows ssh-agent / Pageant 实机认证（服务 Disabled、无权限启动；已用 mock agent 协议单测覆盖）
- [ ] SSH `cwd` 正确设置（避免 `cd` 回显与 history 污染；当前保留 `cd --`）
- [x] 主机证书与 `@cert-authority` 校验（CA 签名、有效期、host/principal、critical options、`@revoked`）
- [x] `ask` 策略交互确认：CLI TTY 提示 y/N → 安全写入 known_hosts → 重试；非交互返回结构化错误且不写文件（真实 TTY 受无控制台环境限制未实测，逻辑有单测）
- [x] keyboard-interactive 多轮挑战响应（单一 secret 应答）+ 真实 sshd 验证
- [ ] GUI 多因子 OTP 独立挑战交互（GUI 阶段）
- [x] ProxyJump、端口转发（Local / Remote / Dynamic SOCKS5 CONNECT）及关闭清理（真实 sshd 验证）
- [x] SSH 传输重连（指数退避、保留历史/seq；真实 WSL sshd 重启验证）
- [ ] Windows Pageant / OpenSSH agent 实机验证
- [x] GUI 与 CLI 同时附加同一 Session 的 Core 集成验证（双 IPC 客户端 subscribe/input/snapshot；GUI 真机另行）
- [x] 断线重连（`runtime.reconnect`；SSH/Serial/Telnet 工厂、退避、历史保留、输入拒绝、Resize 暂存、Close 取消；WSL sshd 12 项验证）
- [x] Core 侧 `runtime.restore` 持久化基础（原子写 `runtime-state.json`，`--state-dir`/`--restore-sessions`，优雅退出保留快照）
- [x] GUI scrollback 内容恢复（`session.history` + `include_scrollback` 持久化/恢复注入，含 16 MiB 上限、控制字符剥离与 GUI 前置合并；已合入 master）
- [x] Windows 子进程生命周期：Job Object `KILL_ON_JOB_CLOSE` + Core 优雅退出 `close_all`（强杀/ Ctrl+Break 生命周期 17 项通过）
- [x] 10 个 SSH 会话长时并发压测与内存稳定（590k–613k 行/s；RSS 稳定，末轮 +2.1 MiB）
- [x] 输出背压 / 有界 channel 压测与调优（ring 256 回退 snapshot；修复空闲 cursor-only delta 风暴）
- [x] Serial 真实串口硬件验证：COM3（USB-SERIAL CH340）接 ESP8266EX（ESP-12E，9600 8N1）经 Core+CLI 打开、发送 `help`、读取 `ESP8266 NONOS UART Shell` 命令列表、snapshot、close，端口释放正常
- [ ] Serial 热拔出/设备异常断开实测（当前仅验证设备未就绪时的 `serial_open_failed` 与正常关闭）
- [ ] Telnet 真实设备兼容矩阵（超时、取消、NAWS、编码）——真实 `inetutils-telnetd` 登录/交互已验证
- [x] WSL 连接适配器（Windows-only，`wsl.exe` + ConPTY + Job Object，发行版预检/参数安全；真实 WSL e2e 15 项通过；非 Windows 明确不可用）

### P1 CLI / MCP Server（共享操作层）

- [x] `core status` 返回真实 `SystemStatus`（version / uptime / session_count）
- [x] `secret set/delete/status`（stdin/env 读取、不回显明文、JSON 错误）
- [x] `session wait`、`profile watch`、`session stream` + IPC 阻塞事件读取 API
- [x] `scripts/e2e/run-core-e2e.sh` 端到端脚本（Windows 实跑 147 断言通过）
- [x] **共享操作层 `crates/core-client`**：13 canonical operations、参数校验、target、结果 DTO、错误 `{code,message}`、snapshot/wait、权限策略、`ensure_core_running`
- [x] CLI 迁移到共享操作层；连接失败等统一 JSON 结构化错误
- [x] **MCP Server（`apps/mcp-server`，rmcp 3.17 Server）**：stdio + Streamable HTTP、工具迁入 core-client、真实 MCP 握手/调用 e2e
- [x] MCP HTTP Bearer Token 认证（`global.mcp_server.http.auth.token_secret` → `secret://`，默认仅 loopback，常量时间比较，401，不泄露）
- [x] MCP 工具权限配置（`global.mcp_server.permissions`：默认允许读写；allow 白名单/deny/default，deny 优先；**密钥读取硬禁止**）+ Profile schema/诊断支持
- [x] MCP Server 审计 `source=mcp`、真实 MCP 客户端握手互操作测试、独立进程崩溃不影响 Core/Session
- [x] MCP 调用超时/取消语义完善测试（IPC 调用超时 + `session_wait` 协作取消 + e2e/单测）
- [x] CLI 单命令 stdio MCP 入口：`cli mcp --profile <id>` 自动打开 Profile 会话、默认会话可省略 `session_id`、退出默认不关 Session（`--close-on-exit` 可选）；**不启动 Core**（未运行返回 `core_unavailable` 并提示由 GUI/CLI 启动）
- [x] GUI / CLI 处于 Core 未运行状态时自动拉起 Core（CLI `ensure_core_running` + GUI `core_launch`，detached + 单实例锁 + 等 socket 就绪）；MCP Server 与 `mcp` 模式明确禁止拉 Core
- [x] CLI `attach <session|profile>`（行输入转发 + 增量整屏输出；未实现 Windows raw mode）
- [x] **会话焦点模型与 `session.focus`**：Core `SessionSupervisor` 维护聚焦会话（新打开自动聚焦；`Target::Active` 优先聚焦会话；关闭回退到剩余已连接/存在会话、最后关闭清空）；protocol/core-client/CLI（`session focus`、`session list.focused_session_id`）/MCP（`session_focus`、省略 `session_id` 按焦点解析）/GUI（活动标签切换同步 Core 焦点）全链路一致
- [x] **MCP 完整接口文档**：`docs/08 §5.4` 列出 14 个工具参数/结果、焦点解析规则、Profile 编辑（show→save→validate + 乐观锁）、输入输出/关闭回退、错误码与完整调用串示例
- [x] **全链路集成 e2e**：core e2e 192 断言；MCP e2e 20 项（新增焦点/编辑/输入输出/关闭回退链路）；GUI 实机 e2e 50 检查（新增 `scripts/e2e/run-gui-e2e.ps1` 与一键 `scripts/e2e/run-all-e2e.sh`）
- [x] 清理废弃 MCP Client 线：Core 旧运行时已移除（`McpInvoke/McpStatus` 返回 `unsupported_capability`）；`crates/mcp`、`apps/mcp-client` 已删除并从根 workspace 移除；旧 CLI 子命令/测试/文档已清理（protocol 历史 DTO 保留兼容）

### P2 工程与发布

- [x] **通信性能 P0（保持 JSON IPC）**：可见/活跃会话订阅过滤（后台标签不推、切回 snapshot）；snapshot 分片/视口；只发脏行；每客户端有界最新态队列（丢中间帧 + `needs_resync` + snapshot 恢复，不阻塞 Actor）；GUI 后台解码/按帧合并渲染；指标与压测（`scripts/perf/run-ipc-p0.sh`、IPC 字节/帧/编解码、合并率、丢弃/resync、100k 滚动模型 p95、1M 行内存/日志）
- [x] **共享内存数据面（benchmark 门槛后的可选加速）**：已按 P0 实测指标决策**默认不启用、不在本轮实现**（JSON IPC 单 delta ~387B、编解码 ~22µs/帧、100k 行模型帧 p95 <1ms，未观察到传输/JSON 体积瓶颈；真实 GPU 桌面验收若定位到传输瓶颈再按 `docs/02` §5.6 可选 transport 设计启用，保留 JSON IPC 回退）

- [x] 命名统一迁移为 **Dotterm**（零兼容、无别名）：workspace/crate 包名 `dotterm-*`、Rust import `dotterm_*`；二进制 `dotterm`/`dotterm-core`/`dotterm-gui`/`dotterm-mcp-server`；socket/目录/环境变量/keyring 服务名全部改为 dotterm（无旧名回退）；`dotterm gui` 子命令；`scripts/packaging/package-windows.sh` 组装 `dist/Dotterm/{dotterm-gui.exe,dotterm-dotterm-core.exe,bin/dotterm.exe}`；文档/脚本/测试同步
- [x] 三平台（Windows / macOS / Linux）CI 编译矩阵（`.github/workflows/ci.yml`：三平台 check/test；Windows 强制 GUI，Linux/macOS best-effort）
- [x] 性能验收测试套件（`scripts/perf/run-perf.sh`：Profile 100 加载 35ms、热更新 242ms、本地 Shell 137ms、Core 关闭客户端感知 1145ms；SSH 压测与 WSL 脚本已就绪）
- [x] 10 项 ADR 落地（`docs/adr/0001`–`0010` + `0011` 真实设备矩阵；覆盖 GPUI 版本/退出条件、Terminal Model、IPC 版本、Profile Schema、SSH known_hosts、Windows 子进程、MCP Server 认证/权限/审计、主题字体、许可证、Workspace 恢复）
- [x] 配置导入、Schema 升级迁移命令与向后兼容策略（`dotterm profile import` / `profile migrate`，YAML-only；向后不兼容旧 TOML）
- [ ] 真实设备与真实服务器测试矩阵；单平台 alpha 后扩展三平台
- [x] **资源占用评估（CPU / 多会话内存 / Release 包体积）（已完成）**：建立并可复现评估脚本与报告。CPU：Core+GUI 空闲、常规输入回显、100k 行高吞吐、多会话（1/5/10/20）下的平均/峰值 CPU（归一化到单核）；内存：Core/GUI 基线、每会话增量内存、scrollback 预算、1M 行稳定性、反复开关会话泄漏；包体积：三平台 release 二进制、打包目录/压缩包，比较 strip/LTO/opt-level 等选项；区分 debug 与 release，记录真机环境与构建参数（当前已有数据仅覆盖部分 Core debug 场景）。
- [x] **跨平台密钥存储加固（已完成）**：`crates/secrets` 使用 `keyring 3.6.3`，当前**仅启用 `windows-native` 特性**：Windows 使用 Credential Manager；macOS/Linux 因未启用原生后端会落到 keyring 的 **mock 内存存储**（进程退出即丢失且不报错），必须修复。按已拍板方案抽取稳定 `SecretStore` 后端抽象，按平台启用 macOS `apple-native`、Linux/BSD `sync-secret-service`（评估 `crypto-rust`/`vendored`/`linux-native`，避免 headless 无持久化问题），在启动/自检时识别 mock 后端并返回 `BackendUnavailable`，禁止静默降级；所有 keyring 调用串行化并放到 blocking worker（Windows Credential Manager 并发乱序、Linux DBus 阻塞注意），继续禁止明文回退，补充各平台真实/CI 集成测试与错误码；保持 `dotterm` service 与 `<namespace>/<id>/<field>` 账户名稳定以兼容既有条目。
- [x] 清理残留编译 warning（非 GUI 与 GUI 均无编译 warning；已移除无效的 manifest key）

### P4 后续规划：外部 SDK / 插件与 Hook / 主题图标个性化（用户拍板待办，后续处理）

- [x] **外部 SDK（`dotterm-sdk`）Phase 0/1（已完成；多语言绑定后续）**：在 `crates/core-client` + `crates/protocol` 之上提供稳定外部 SDK（封装操作、事件订阅、超时/结构化错误、协议版本协商与能力查询）；非 Rust 客户端提供稳定 JSON IPC 协议说明或本地网关/多语言绑定；新增 `ClientSource::Plugin` 审计来源；保持 Core 唯一事实来源，SDK 不直接读写 PTY/终端模型/Profile 文件。
- [x] **插件体系（声明式 Manifest，外部进程优先）（v1 已实现）**：`plugin.yaml` 定义 `id/version/entry/command/permissions/contributions`；插件作为独立进程通过 SDK 调 Core，不做进程内动态库注入；支持 Profile 模板/快速命令/主题图标包/命令动作/状态栏与菜单声明式贡献；沿用 MCP 风格 `allow/deny/default` 权限，秘密读取继续硬禁止，插件崩溃/超时/恶意输出不得影响 Core；补插件安装/启用禁用/日志/诊断与示例。
- [x] **Hook 事件体系（v1 观察型已实现；拦截型后续评审）**：定义可订阅事件（会话生命周期 `session.opened/closed/reconnected/state_changed`、`session.input/output`、`session.snapshot`? 按吞吐筛选、Profile `changed/saved`、`command.run`、workspace/theme 变更等）；支持事件过滤器（session/profile/type）、同步/异步钩子、超时与失败隔离（默认 fail-open 不影响主流程并审计）、顺序/幂等/防抖、取消与插件卸载清理；设计文档见 `docs/15-plugin-sdk.md`（草案）；后续再评估插件市场。
- [x] **主题自定义完善（已完成基础项，可增量扩展）**：保留现有 `kind: theme`（29 语义 Token + 16 ANSI + `extends` 继承 + 热加载）；补充主题级 `icons` 调色板/图标 Token（让 Shell 徽标、状态色、强调色等由主题统一控制）；按需扩展语义 Token 并在 `docs/09`/`docs/04` 同步；校验/对比度/继承深度测试与编辑器 Hover/补全同步。
- [x] **图标自定义完善（已完成基础项，可增量扩展）**：当前内联 SVG 图标集与 `profile_icons.rs` 彩色 Shell 徽标仍是硬编码；后续接入 Profile 显式 `icon`（语义名）与 `icon_color`（或 `appearance.icon/icon_color`）覆盖默认徽标，支持主题 `icons` 调色板；自定义 SVG/图标包从 Profile 目录安全加载（路径/大小/SVG 校验、缓存与回退），并提供内置语义图标名清单/文档与测试。
- [x] **Profile 外观字段补齐（已完成）**：`appearance.opacity`、`appearance.padding` 已在 Schema 但 GUI 尚未接入；补齐终端/界面实际消费、校验、Profile 编辑器 Hover/补全、文档与截图核对；同步 `appearance.theme/font_family/font_size/line_height` 的优先级与继承测试。
- [x] **应用国际化（i18n）（已完成）**：当前只有 `global.app.locale` 预留字段与默认值 `zh-CN`（Schema/Profile 示例/编辑器 Hover），尚无运行时翻译层，GUI/提示/错误消息仍为硬编码中文。规划采用 `rust-i18n`（与 GPUI Kit i18n 对齐，见 docs/10），提供 `zh-CN` / `en-US` 资源文件、稳定 key、Profile `app.locale` 热更新与系统 locale 回退、缺失 key fallback；GUI 文本/通知/菜单/tooltip/编辑器文档先落地，CLI/MCP 保持稳定错误码并明确消息本地化策略；终端用户输出/日志原始内容不翻译；补缺失 key/语言切换测试。

### 低优先级（日志记录与正则高亮均已完成，规范见 `docs/13-logging.md`）

- [x] 日志记录与时间戳/轮转：`crates/logging` 调试日志（tracing rolling writer）与会话/终端日志（默认关闭、敏感 warning、raw/text/jsonl），按时间/大小轮转、max_files/max_age_days、可选压缩、异步非阻塞、跨平台默认路径；Core 已接入
- [x] Profile 日志配置：`global.logging`（app/sessions/rotation）与 `runtime.logging` 覆盖、YAML/TOML 解析、Schema 与 L3 校验、继承深合并
- [x] 日志正则高亮规则：`crates/logging` 强类型 `global.logging.highlights`（regex、scope、style、priority、action），`regex` 线性引擎、编译缓存与失效、pattern 长度/颜色/规则数校验、无效正则精确规则路径+行列诊断且不影响其它规则；优先级降序/同级配置顺序/先匹配优先；`extends` 深合并；单测覆盖
- [x] 高亮渲染：`crates/terminal-render` 行文本→cell span 映射（宽字符/CJK/emoji/组合字符不拆分 cell、不修改终端模型/回放/IPC DTO），GUI `TerminalElement` 对可见行绘制叠加（保留原 ANSI/主题样式、invert 三态、兼容选区/搜索、热更新）；`app_log` 规则已支持匹配但当前无独立日志视图暂未渲染；不做 alert/badge

### P3 GUI（最后交付但必须完成）

- [x] **Core 生命周期（新规则）**：GUI 不显示/不维护 Core 状态（顶栏/状态栏/字段已移除 core online/version/重连 UI）；启动前确保 Core 就绪（未运行则拉起），失败弹原生错误框并退出（运行中断连同样弹窗退出）
- [x] **视觉减噪原则（docs/03 §1.1）**：去掉大量小字堆叠，交互使用图标 + 正常字号文字（GUI 界面文本无 <13px）；非必要信息默认隐藏或放 hover/菜单/展开面板；控件最小化；截图复核由用户最终确认
- [x] **Tabby 极简重构（截图反馈）**：移除品牌/logo 区块、底部状态栏（重复 Profile/状态/Shell）、搜索框、Profile 选择放大镜、主题按钮、目标选择器、`⋯` 常驻按钮、装饰角标；无边框自定义标题栏（38px）+ 编号标签（`序号 | 名称`，hover 关闭）+ 连接选择器 `+` + 侧栏/底栏显隐 + 拖拽区 + 全局配置 + 自定义窗口控制；连接选择器为居中 500px 可搜索分组下拉（最近/收藏/PC/SSH/远程/Built-in，蓝色选中行 + `BACKSPACE`/`ENTER →`、清除最近、内置连接模板）；侧栏单击连接/双击编辑 + hover 连接/编辑/复制；无分组不显示“未分组”
- [x] **图标与编辑器简化（截图反馈）**：统一为内联 SVG 线性图标（≥16px，顶栏/侧栏/连接选择器/底部/空状态/搜索）；编辑器头部仅保留文件名/保存状态 + 文本“大纲”“诊断”切换 + “保存/保存并连接”，移除检查/格式/重载/关闭图标与底部重复摘要条；诊断面板仅在有问题时显示；无警告编译
- [x] **底部栏拖拽崩溃修复**：根因是 GUI IPC worker 在 `tokio::select!` 中直接 `read_frame_async`（非取消安全），发送请求时取消半帧读取导致帧失步（`frame length ... exceeds maximum` 触发的 Core 连接失败退出）；改为 cancel-safe `read` + 缓冲增量解帧，并补拆分帧/超长长度回归单测；多会话连续拖拽压测无崩溃
- [x] **内置连接模板与 Profile 目录修正**：连接选择器提供本地/SSH/WSL/Telnet/串口模板（生成可编辑 YAML 骨架）；`default_user_profiles_dir()` 修正为 `~/.config/dotterm/profiles`
- [x] **去重复与去快捷键堆叠（截图反馈）**：已移除 `profiles · not settings`、`PROFILES 4`、`LOCAL` 微标签、`git-bash · valid` 小字、`0e · 0w`、`global` 徽标、底部快捷键速查、重复主题/Core 文本、空状态重复 Profile 列表；快捷键仅在 tooltip/右键菜单/菜单项
- [x] **底部命令栏可隐藏/折叠**：顶栏按钮切换并持久化 `workspace.bottom_bar_hidden`；隐藏不占位；快速命令行固定存在（有 `quick_commands` 显示 chips，**点击直接发送**；带 `${arg}`/confirm 先填入输入框；无命令仅显示 `+` 添加入口）；占位符仅“输入命令”；“存为快速命令”移入输入框右键菜单/快捷键
- [x] **状态栏移除**：底部状态栏整体移除（不占高度）；连接状态由标签页状态点+tooltip 表达；`global.status_bar` 配置段保留解析但不渲染
- [x] **YAML 单格式 UI 收敛**：GUI 移除 TOML 模板/徽标/高亮/大纲/折叠/补全/Hover/格式化/校验分支与依赖，编辑器仅 YAML
- [x] `core` + `gui` 真机联调：`run-gui-e2e.ps1` 50 检查全部通过——真实隔离 Core + 真实 GUI 窗口 + 真实键盘鼠标：启动自动打开配置的默认终端、终端键入与 Enter 输出（光标紧贴提示符）、命令栏发送与 `↑/↓` 历史、`Esc` 隐藏/`Ctrl+L` 恢复、快速命令 chip 直接发送、底栏位于主列/侧栏全高/显隐与拖拽持久化、编辑器放大字号/大纲并保存 YAML、双标签焦点同步、`+` 新建默认终端与 `browsers` 快速选择器、右键设为默认终端、`Ctrl+W` 关闭与焦点回退/清空、侧栏单击连接、会话记录与 GUI 重启附着/Core 重启重连恢复、自定义关闭按钮退出；截图存 `target/gui-e2e`。剩余非本轮范围项：真实中文输入法组合输入人工复核、scrollback 内容恢复、分屏
- [x] **GUI 实机实测发现并修复的 bug（第 15 轮）**：① 连接选择器 Enter 同时触发输入框与全局 Confirm，导致同一 Profile 打开两个会话（移除输入回调中的重复 Enter 处理）；② IME 过滤把 Windows 上 `key_char=None` 的 `enter/tab/space` 误判为组合输入，导致终端回车无效（改为仅过滤单字符原始键 + 单测）；③ 拖拽调整侧栏/底栏后空闲窗口不再渲染，debounce 保存不落盘（`flush_pending_settings` 增加定时器）；④ Profile 解析不支持 UTF-8 BOM（`profile::parse` 去 BOM + Span 对齐单测）
- [x] **Tabby 交互第二轮（第 16 轮）**：
  - **终端光标/IME/宽字符**：cell 宽度改为与实测 `M` advance 完全一致（不再取整，消除长提示符末尾光标向右漂移）；ASCII 文通过 WM_CHAR → `replace_text_in_range` 输入，IME 组合期间不转发原始按键并放行候选键，避免双发/乱码；CJK/emoji/组合字符按 cell 列拆分绘制保持光标对齐；整行导航 `Ctrl+带方向` 等仍走 keydown。
  - **底部命令栏**：移到主列内（侧栏占满内容高度，底栏不覆盖侧栏并随侧栏展开/收缩）；`↑/↓` 历史（通过 `CommandBar > Input` 高优先级 action 覆盖 Textarea 光标移动）、`Enter` 发送、`Esc` 隐藏底栏并持久化（`Ctrl+L` 重新打开）；键位提示内嵌输入框右下角；默认高度 152px（96–320 可拖拽/双击复位）。
  - **顶栏**：`+` 新建默认终端、旁边 `browsers` 按钮打开快速 Profile 选择器；底栏/侧栏显隐与配置齿轮集中在右侧；标签显示 `序号 | 彩色 Shell 徽标 | 名称`。
  - **彩色 Shell 徽标**：新增 `gpu_app/profile_icons.rs`（Git Bash 红、Bash 绿、CMD/PowerShell 蓝、WSL/Ubuntu 橙/Debian 红、SSH 绿、Serial 紫、Telnet 青），应用于侧栏、标签、选择器与内置模板。
  - **Profile 编辑器**：代码字号 14.5px + 内边距，Outline 252px/缩进 16px/行距 5px/字号 14px，头部 48px、按钮 30px；诊断面板同步放大。
  - **默认终端**：`global.yaml workspace.default_profile`（右键侧栏 Profile →“设为默认终端”），GUI 启动自动打开、`+` / `Ctrl+Shift+T` 新建它；无配置时回退 `local-default` / 首个终端 Profile。
  - **会话记录与重连恢复**：GUI 把当前打开标签的 Profile 列表写入 `workspace.open_profiles`；重启 GUI 时若 Core 仍有会话直接附着不重复打开；Core 重启后按记录重新 `session.open` 恢复；右键菜单关闭后恢复焦点确保快捷键可用；无会话空状态时焦点回退 root 以保留全局快捷键。
- [x] 左侧 Profile 栏拖拽调整宽度（默认 240px，范围 180–480px，可由顶栏按钮完全隐藏/0px；`workspace.sidebar_width`/`sidebar_collapsed` 持久化）
- [x] 底部命令栏拖拽调整高度（范围 96–280px，多行输入框随高度扩展；`workspace.bottom_bar_height` 持久化）；分隔线双击恢复默认
- [ ] 终端分屏：水平/垂直分屏（暂缓，后续增强）
- [x] 终端内搜索
- [x] 会话重连（GUI 状态与重新订阅；基于 CLI/runtime.reconnect 状态）
- [x] 标签拖动排序、中键关闭、标签溢出下拉列表
- [x] Profile 侧栏右键菜单（Connect / Edit / Duplicate / Add to Favorites）、拖拽分组
- [x] 快捷键补齐：`Ctrl+Shift+T`、`Ctrl+L`、`F11` 专注模式（`Ctrl+K` 搜索随搜索框移除；快捷键可由 `global.keymap.bindings` 覆盖）
- [x] 空状态（无会话 / 无 Profile）与连接失败状态（Retry / Edit Profile）
- [x] 命令输入历史 `↑/↓`、`${arg}` 参数补全、"保存为快速命令"
- [x] 主题 Profile 加载与运行时切换无需重启
- [x] 快捷键从 Profile 读取（`global.keymap.bindings` → action/keys 解析、校验与默认键回退）
- [x] Profile 编辑器：YAML 语法高亮、行号、折叠、自动缩进、括号匹配
- [x] Profile 编辑器：配置树 Outline
- [x] Profile 编辑器：实时诊断展示并定位精确行列
- [x] Profile 编辑器：上下文感知补全（字段/枚举/Profile ID/命令）
- [x] Profile 编辑器：Hover 文档
- [x] Profile 编辑器：YAML 格式化（保留注释、2 空格缩进）
- [x] Profile 编辑器：保存冲突 Reload Disk / Overwrite / Merge
- [x] Profile 编辑器：`secret://` 已配置状态与"清除秘密"确认
- [x] Profile 编辑器：保存并连接完整流程
- [x] Profile 编辑器：10k 行大文件性能实测（诊断 ~81.9ms、大纲 ~20.7ms、格式化 ~101.0ms、补全 ~11.2ms；结果记录于测试/文档）
- [x] 中文 IME 终端 preedit 组合输入（终端输入处理器 + 组合态覆盖绘制 + 单测；编辑器/输入框原生 IME 可用）；宽字符/组合字符/emoji/连字已实现
- [x] 高 DPI cell 取整
- [x] 鼠标选择与复制粘贴、选区与透明叠加绘制（选区/搜索高亮几何纯逻辑抽取并单测）
- [x] 100k 行输出滚动 ≥ 60fps、p95 帧耗时 ≤ 16ms、背压（模型/render 层：100k 行滚动 4 帧/秒提交、p50 0.696ms / p95 1.127ms / p99 1.302ms；真实 GPU 桌面帧率待实机复核）
- [x] 滚动缓冲内存 ≤ 16 MiB（1M 行持续输出压测：RSS warm/end 18.8MiB，额外 800k 行增长 0.0MiB；默认 10000 行请求按 12MiB 预算封顶 6144 行，单会话 14.2MiB <16MiB）
- [x] 双线/波浪下划线区分、粗体转亮色等样式细节（双线显式绘制，波浪/单下划线区分，粗体转亮色已有测试）
- [x] 选区/搜索高亮绘制（selection/search span 统一映射为 overlay quad）
- [x] emoji/CJK 字体 fallback 与连字（fallback 链 + ligatures 配置/字体特性开关）
- [x] 可访问性：AccessKit role/name/state、对比度、中文字体 fallback（终端与标签页补充 role/label/state、对比度单测；终端蓝色焦点边框已按用户要求移除；真实读屏软件交互待人工复核）
- [ ] GUI 三平台实机验证

