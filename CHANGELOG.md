# Changelog

> Rabby 变更记录。开发进度与待办见 [docs/PROGRESS.md](docs/PROGRESS.md)。

### 2026-12-29（Windows 构建发布、仓库分支保护与规范校验、主题导入完善）

- **CI 与 Release**：修复 Linux/macOS 编译（`rustix 0.38` std 特性统一与 IPC 平台导入）及 Windows `profile-store` 测试临时目录并发碰撞；CI 收敛为仅推送 tag 时运行 Windows，启用 `Swatinem/rust-cache` 缓存，构建 release 并发布 GitHub Release（beta 等 tag 自动预发布，附便携 ZIP、`SHA256SUMS.txt` 与 `rabby-gui.exe`/`rabby-daemon.exe`/`rabby.exe`）；推送内测 tag `v0.1.0-beta.1`。
- **仓库治理与自动校验**：仓库改为 public 并开启 `master` 分支保护（只允许 PR 合并、线性历史、禁 force push/删除、管理员同样受限、必需状态检查 `pr-conventions`）；新增 `CONTRIBUTING.md` 规范、`.github/pull_request_template.md`、`.github/workflows/pr-conventions.yml` 与 `scripts/dev/check-conventions.mjs`（本地和 PR 校验分支命名、提交信息、PR 描述模板、检查项与 CHANGELOG 格式），修正 public 仓库下 `pull_request_target` 限制为 `pull_request`。
- **GUI 主题导入**：`gpui-pre 0.3.12` 原生选择器不支持扩展名过滤，改为选择器提示 + 选择边界/读取前校验 `.yaml`/`.yml`/`.json`（缺失/非法扩展名本地化报错且不落盘）；规范化 `.theme.yaml`/多后缀/大小写/非 ASCII 文件名生成合法主题 id/name；补强 YAML/JSON 语法、schema 字段形状/颜色/继承/未知键校验；新增无头 GUI 测试覆盖导入入口、合法导入经 Core 持久化、非法语法/扩展名与冲突取消/重命名；验证 GUI lib 226 passed/1 ignored、theme_import 15 passed、headless connections theme_import 2 passed、docs 校验通过。

### 2026-12-28（CLI 薄壳化：MCP stdio 委托 daemon、ProfileImport 迁移 Core、可选校验与体积优化）

- **CLI 薄壳化**：`rabby mcp` 改为薄 launcher，启动 `rabby-daemon --mcp-stdio`（隐藏内部模式，仅运行共享库 stdio 适配器，不启动 Core daemon/socket；Core unavailable 仍返回结构化错误）；`crates/mcp-server` 的 HTTP 依赖改为默认开启的 `http` feature（仅 Core 启用），CLI 不再链接 `rmcp`/`axum`/`hyper`/`tower` 等依赖；CLI 仍支持 `plugin validate/enable/disable`、`secret`、`logs`、`gui` 本地命令。
- **ProfileImport 迁移 Core**：新增 `Request::ProfileImport` / `Response::ProfileImport(ProfileImportResult)` 与 `core-client` 阻塞/异步 `profile_import`；Core 新增 `profile_import` 模块负责扩展名检查、YAML 解析/校验、`--id` 注释保留重写、冲突/内置 id 保护与原子写入，CLI `profile import` 仅读取源文件并调用 Core RPC。
- **可选校验与依赖精简**：`rabby-profile` 增加可选 `validation` feature（默认开启，Core/GUI/profile-store 启用；CLI 构建图不包含 `jsonschema`/`fancy-regex`/`url`）；内置 Profile 模板与 `builtin_profile_ids` 移至 `crates/profile`；CLI 移除 `rabby-profile-store`、`rabby-logging`、`serde_yaml` 直接依赖，日志目录改用 `rabby-paths`。
- **体积与验证**：CLI Release 从 `11,293,696` 字节降至 `3,396,608` 字节（**-69.9%**）；core e2e 236 assertions、mcp-server e2e 24 tests、CLI 单测 15、Core `profile_import` 单测 2、非 GUI workspace 测试、GUI 默认 lib 223/1、源码守护 27、gpu-test 无头 272/1 全通过；同步 docs/02、docs/06、docs/09、AGENTS、README。
- **说明**：`rabby-daemon` 与 `rabby-gui` 体积保持不变（daemon 仍包含 Wasmtime/SSH/全部适配器与 MCP HTTP/stdio 共享库）；CLI 改动的真机 GUI e2e 未重跑。

### 2026-12-28（品牌全面改名 Rabby、品牌单一源、Core 输出 rabby-daemon 与界面微调）

- **品牌重构**：全仓从旧名全面切换为 **Rabby / rabby**（不做旧名兼容、别名或数据迁移）：Cargo 包/库/二进制统一 `rabby-*`、CLI `rabby`、Core 包 `rabby-core` 的 `[[bin]]` 输出 `rabby-daemon`、GUI `rabby-gui`；环境变量 `RABBY_*`、数据目录 `%APPDATA%\rabby`、IPC 基名 `rabby`、keyring 服务名 `rabby`、项目配置目录 `.rabby/profiles`、打包产物 `Rabby-<ver>-windows-x64-setup.exe`/`-portable.zip`、PATH 脚本 `rabby-path-env.ps1`、文档/AGENTS/CI/示例/e2e 全量同步；清理旧 `dist/` 残留产物。
- **品牌单一源**：以 `crates/brand/src/lib.rs`（包 `rabby-brand`）静态 Rust 常量作为唯一品牌源（展示名/二进制名/环境变量/目录/服务名/仓库元信息），配套 `tools/brand`（`brand-tool check` 校验品牌常量与根 `Cargo.toml` 元信息一致，`brand-tool rename <Name>` 支持未来全仓统一改名）；路径、IPC、keyring、日志、插件、SDK、Core 启动/探测、CLI、MCP Server、GUI 标题/关于/MCP 客户端配置等运行时品牌值改为引用 `rabby_brand::*`。
- **Core 可执行改名**：用户可见后台进程由 `rabby-core(.exe)` 改为 `rabby-daemon(.exe)`；安装布局、Core 启动/探测、运行时脚本、打包/NSIS、e2e 与文档同步；内部架构名 Core（`apps/core`、`CoreState`、`rabby-core-client`、`RABBY_CORE`）保持。
- **界面微调**：自动检测的本地 Windows PowerShell 名称显示为 `PowerShell`（标签/悬浮提示不再被 `Windows` 前缀截断）；顶栏「选择配置」移除尾部下拉箭头，两胶囊按钮宽度收紧为 `128`/`96`；底部快速命令 chip 间距增大为 `space.sm`（8px），加号按钮改用内联 16px 图标并保留 36px 命中区；同步主题令牌、源码守护与 e2e 坐标。
- **验证**：`brand-tool check`、`rabby-docs --check`（14 文档 + 11 ADR）、非 GUI workspace 测试 749 passed / 11 ignored、GUI 默认 lib 223 passed / 1 ignored、源码守护 27 passed、gpu-test 无头全套 272 passed / 1 ignored 全部通过；真机 GUI e2e 全量 11 模块 / 351 checks 通过（修复 MCP 默认关闭夹具首步启用与下拉辅助重试 `1f23bb5`）；旧 target 成果物清理后后台重建 debug/release 完成（debug 1m20s，release CLI/Core 6m12s + GUI 4m27s）。

### 2026-12-28（设置侧栏方案 B、常规页合并关于/自启动/重置、高亮与快速命令统一、缓存行数与虚拟会话组、Windows 安装包）

- **设置与顶栏 UI**：设置页左侧改为方案 B 圆角卡片面板（宽 `metrics.nav.width=200`，与标签宽度解耦），导航图标统一为 20 档线性 SVG（`ui_icon_nav_item`、`metrics.icon.size.nav_item`）；顶栏右侧改为「选择配置」「设置」胶囊按钮（共享 `widgets/pill.rs`，左侧标签/溢出/`+`）；导航由 13 项收敛为 12 项，「关于与帮助」并入「常规」页作为第二个 Tab（`基础` / `关于与帮助`）。
- **常规页增强与清理**：新增 `workspace.restore_sessions` 启动恢复开关、Windows 开机自启动（HKCU Run，随删除同步清理）、恢复默认设置确认弹窗（重置 `global.yaml` 全局设置与内置快速命令，保留连接配置/用户主题/密钥串）；彻底移除外部编辑器配置（`app.editor`、`RABBY_EDITOR`/`EDITOR` 模板及相关 helper）。
- **交互修复与统一控件**：修复 anchored dropdown 分组头/行被压缩截断、鼠标按下与释放重复触发导致点击立即收起、连接页筛选行与分隔线贴得过近；统一所有「打开文件夹」为共享 `OpenFolderField`（只读路径 input + tooltip + 尾部图标按钮）；连接选择器移除底部「打开配置文件夹」操作栏。
- **日志高亮与快速命令**：高亮规则/组与快速命令组/命令统一为「名称左、说明中、操作右」行布局并支持默认组星标；快速命令支持休眠（`enabled=false` 保留配置但不显示于底栏）；高亮默认组可配置（`logging.highlight_default_group`）；四类功能总开关说明文案收敛；面板统一使用共享 `panel_group_row`/`panel_item_row` 并遵循颜色/尺寸令牌。
- **终端缓存行数与虚拟会话绑定**：新增全局 `terminal.scrollback_lines`（默认 10000，范围 1000–100000，Profile 可显式覆盖）并贯通 GUI/配置/Core/Session/终端模型；会话绑定分组展示内置（`__builtin__`）与 SSH 导入（`__sshconfig__`）虚拟组，默认不启用/默认拒绝 MCP 与日志，由用户手动启用绑定。
- **打包与数据目录**：Windows 默认数据目录改为 Roaming AppData（`%APPDATA%\rabby`），便携仅由 `.portable` 或 `RABBY_PORTABLE=1` 触发；`crates/core-client` 支持安装布局 `<install-root>\bin\rabby.exe` 定位父目录 Core；新增 `scripts/packaging/package-windows.sh`、`windows-installer.nsi`、`rabby-path-env.ps1`，产出 NSIS 安装包与便携 ZIP（含 SHA256SUMS），安装器注册用户 PATH 并支持静默安装/卸载清理且保留用户数据。
- **测试与脚本**：GUI 默认 lib 223 passed / 1 ignored、gpu-test 无头全套 272 passed / 1 ignored、源码守护 27 passed、非 GUI workspace 测试与 docs 校验通过；真机 e2e 脚本适配 12 导航/关于 Tab/选择器无文件夹/移除 `app.editor` 夹具，最新 UI 真机全量待在独占锁下重跑；打包在 `terminal-wt-4/dist` 产出安装包与便携版并完成 44 checks 验证。

### 2026-12-27（兼容清理收尾：插件/协议/主题/文档与三方整合）

- **插件与 Manifest**：`PluginKind` 严格为 `external`/`wasm`（未知值反序列化失败），`kind` 与 `targets` 必填，`api_version` 仅接受字符串；删除贡献别名 `gui.status_bar`/`gui.command_bar` 与旧内置插件 ID 兼容过滤；删除 `run-compat-matrix.sh` 与旧/未来协议夹具，插件 e2e 改为校验用户已有 `global.yaml` 注释经行级 patch 保留且 YAML 合法（48 checks 通过）。
- **协议/IPC/Core/SDK/CLI**：统一 `protocol_version` 单一严格握手并删除 `system.negotiate`/能力门控旧路径；严格事件解码与严格 `ErrorCode` 模型；客户端必须声明可见集；删除旧 MCP Client 请求/响应 DTO；SSH host-key confirmation 改用结构化错误 `details`（删除 `ssh_confirmation=` 文本 trailer）；清理旧线格式冗余字段与兼容措辞；保留 `plugin_api_incompatible` API major 拒绝与 keymap 跨平台键名规范化。
- **主题与行为**：`theme_mode` 缺省统一按 `auto` 处理并删除 `ThemeModePref::Unset` 旧路径；MCP `session_access.groups` 未列出分组默认拒绝（`profiles` 覆盖优先、`allow_temporary` 默认拒绝）；删除 `local-default`/`hidden_compat_profile` 兼容链路并统一解析到检测到的具体本地 Shell（保留 `git-bash`/`local-bash` 平台展示去重）；移除主题旧序列化回退；所有内置/生成的 Profile 与 `global.yaml` 模板改为无注释最小 YAML（保存/写回路径仍保留用户已有注释）；WSL UTF-16LE 平台适配保留并清理兼容措辞。
- **文档/脚本/断言**：同步 `docs/02`/`03`/`06`/`07`/`08`/`10`/`12`、ADR、README 与 `scripts/e2e/README.md` 至当前版本契约；更新 `apps/gui/source_tests` 旧源码断言、mcp-server e2e 定位共享 target 二进制；验证非 GUI 全量测试、GUI lib/源码断言/`yaml_comments`/`connections_ui_tests`、`rabby-docs --check`、core e2e 236 断言、plugin e2e 48 checks 通过；未推送。

### 2026-12-27（CLI/GUI 对齐阶段 1、关于页精简与兼容清理阶段 1）

- **CLI/GUI 对齐阶段 1**（`8ac43a3`、`8a629d9`）：新增 `core mcp <status|start|stop|restart>`、`profile create/delete`、`session stats/history/read/open-dir`、`session snapshot --format text|json`；`attach` 与 `session stream` 声明可见会话、追踪 `seq`，遇 `terminal.resync` 或 seq gap 自动重同步并输出结构化重同步标记；修正 CLI 帮助与 `scripts/e2e`；同步 docs/02、docs/06。
- **关于与帮助页精简**（`b9c2850`）：移除日志文件位置的「复制路径」按钮与轮转说明文案，保留只读路径与「打开文件夹」；同步中英文 locale、e2e 与 docs/12。
- **兼容清理阶段 1**（`8146423`、`39b382c`）：按 `<1.0.0` 禁兼容总则删除旧数据目录 `~/.config/rabby` 迁移层与 GUI 测试 marker、`USER_PROFILES_DIR` 死常量、CLI `profile migrate` 与旧 `--source` 伪参数、`session open` 旧 `data.id` 输出（统一 `session_id`）、`core status` 旧 Core 降级、`BackspaceMode`/`SshConfigHost`/`system_status` 旧别名、SDK 死错误码 `PluginTargetUnavailable`；`runtime-state.json` 改为严格反序列化（`deny_unknown_fields` + 必填 `schema_version`）；清理对应注释/测试名；同步 docs/02、03、06、08、09、10 与 README；验证：非 GUI 全量测试通过、core e2e 236 断言通过、plugin e2e 42 checks 通过。

### 2026-12-27（配置和连接 Tabby 对齐、弹窗遮罩防穿透与后端能力补齐）

- **会话绑定/高亮组/快速命令交互与视觉修正**：共享 `panel_binding_list` 的分组卡片头部增加可点击折叠箭头并修复缺少完整行移出后悬停高亮延迟消失的问题（为分组行与子会话行补充稳定元素 ID，悬停移出立即重绘；移除多余「分组 / 会话」表头，仅保留右对齐控件列名）；高亮组移除重复的每组启停开关（保留总开关，特定分组/会话关闭高亮统一走会话绑定），默认组与命名组统一圆点样式与 46px 行高；快速命令默认组改为明确「默认」徽标，非默认组「设为默认组」使用星标按钮替代含义不明的对勾，默认组可重命名不可删除；高亮/快速命令行内图标操作按钮统一放大为 30×30px、15px 图标并补充 tooltip 与无障碍 ID。- **MCP 页面按方案 A 重构并补齐运维能力**：顶部 Tab 收敛为 3 个（基本 / 访问控制 / 会话绑定，原「连接」并入基本）；基本页包含服务状态卡（状态徽标位于启动/停止/重启按钮上方、端点地址、「当前连接 · N」按钮；移除「已监听可接受 HTTP MCP 请求」等冗余小字）、服务选项卡、监听与认证卡（监听地址与监听端口分开输入，Token 默认生成且仅显示首尾各 4 位，眼睛内嵌输入框、重新生成按钮在输入框外）、客户端接入卡（常驻显示标准 `mcpServers` JSON 配置预览与「复制配置」，移除折叠与无意义提示）；访问控制保留简短字段说明并合并网络访问/工具权限/限额；「当前连接」改为弹出窗口列出客户端、访问地址、已连接时长、最近活动与请求数（Core 认证后中间件按 IP+User-Agent 内存跟踪，停止监听即清空，不含 Token/请求体）。新增 Core `mcp.httpControl`（启动/停止/重启，手动状态优先于 auto_start）与协议连接列表字段；端口占用/传输未启用等失败态映射为可操作提示；移除全部页面静态「已保存」提示，统一使用 Toast；日志存储位置移除「恢复默认路径」按钮；快速命令栏所有命令与「清屏/帮助」改为带背景和边框的按钮样式。
- **MCP 页面精简重构与日志/会话绑定整理**：移除会话日志存储位置的「恢复默认路径」按钮与 MCP 底部「恢复」按钮；MCP 顶部 Tab 收敛为 4 个（基本 / 连接 / 访问控制 / 会话绑定），连接页移除监听 IP 下拉改为直接输入 `IP:PORT`（默认 `127.0.0.1:8787`），移除各字段冗余说明小字；认证 Token 默认自动生成 64 位随机值，并将刷新/显示隐藏眼睛图标内嵌到 Token 输入框中；访问控制 Tab 合并网络访问列表、工具权限 4 组开关与限额 4 项；MCP「会话权限」与日志「会话与分组」统一改名为「会话绑定」（与高亮/快速命令一致）；MCP「允许未分组 / 临时会话」改为使用同样 200px 控件列的 `panel_binding_setting_row` 卡片行与上方开关精确对齐。
- **统一会话绑定卡片与快速命令单行展示**：会话日志「会话与分组」、高亮「会话绑定」、快速命令「会话绑定」、MCP「会话权限」四个页面改用共享 `panel_binding_list` 卡片式列表（列标题行 + 每分组独立圆角卡片、分组标题行底色/色点/加粗名称/右侧控件、子会话缩进无树状连接线、统一 200px 控件列；未分组独立卡片），移除旧树线行组件；快速命令命令组列表的名称与命令模板改为单行显示（过长省略、保留编辑/删除按钮）；「关于与帮助」→「打开配置文件夹」右侧图标由下拉箭头改为 external-link 与其余操作行一致。
- **设置页多按钮选择项改为下拉**：会话日志→轮转与保留的「轮转计划」（每小时/每天/每周/不轮转）和关于与帮助→诊断日志的「日志级别」（trace/debug/info/warn/error）由分段按钮改为共享锚定下拉框（`PanelDropdown::LogSchedule`/`LogLevel`），选中后即时写回 `global.yaml logging` 并保留注释；同步更新 UI 规范与静态测试断言。
- **弹窗遮罩阻断点击穿透**（`b8ce560`）：共享 `overlay_backdrop` 与所有旧/新弹窗及浮层遮罩统一添加 GPUI `.occlude()`，配置和连接弹窗、分组/删除确认、选择器、新建菜单、密码/波特率浮层、命令栏/日志/高亮弹窗、设置/配置下拉与溢出菜单打开时不再穿透点击主界面控件；新增无头回归测试验证点击弹窗后方「新建」不会触发主页面操作。
- **内置模板与文案对齐 Tabby**（`3a14df3` 等）：移除莫名其妙的「点击新建 Telnet 配置（主机 + 端口 23）」提示，内置分组与顶部选择器补齐四个只读模板（SSH 连接 / Telnet 会话 / 串口连接 / 原始套接字连接，无附加说明文案；端口/用户名及各流处理默认值与 Tabby 一致，原始套接字 Port 1234）；对齐中英文文案（`数据位数`、`一般`、`一次发送一个字节数据`、`Ask every time`、`重新连接`、非疑问句恢复默认提示及输入模式说明等）。
- **Profile schema 与连接弹窗全部分页控件**：`ConnectionConfig` 扩展 SSH `proxy_command/socks_proxy_host+port/http_proxy_host+port/x11/agent_forward/skip_banner/reuse_session/remember_cwd/scripts/input/algorithms`、Serial `input_mode/input_newlines/output_mode/output_newlines/xoff/xany/scripts/input`、Telnet 流处理字段与登录脚本/输入、Local `run_as_administrator`；校验允许 proxy_command 模式下空 host、代理主机会话成对端口校验。GUI 补齐 SSH 7 Tab（通用含 5 种连接模式条件字段 / 端口 / 高级设置全部开关 / 加密方法 5 组多选 / 色彩主题 / 登录脚本 / 输入退格）、Serial 5 Tab（通用含流处理 4 项 / 高级含 XOFF/Xany/Mark/Space / 色彩 / 登录脚本 / 输入）、Telnet 3 Tab（通用含流处理 / 登录脚本 / 输入）、Local/WSL 色彩 Tab、Local 管理员运行与工作目录系统文件夹选择器；保存/重载/默认值均经 Core 持久化。
- **会话中间件与适配器真实能力**（合入 `7f71467`、`e45c3b5`）：Core 会话 Actor 接入 Tabby 语义中间件（退格键映射、local-echo/readline/readline-hex、输出 hexdump、CR/LF/CRLF/Strip/Implicit 换行转换、按序登录脚本 Exact/Regex/Optional 与转义/启动发送），SSH/Serial/Telnet 打开时从 Profile 注入；`adapter-ssh` 新增 ProxyCommand 子进程管道、SOCKS5 无认证 CONNECT、HTTP CONNECT、X11 转发、Agent 转发与算法偏好映射（russh preferred）；`adapter-serial` 恢复 Windows Mark/Space 校验位与 XOFF/Xany/XON 的 DCB 设置。新增/扩充 session 59 项、adapter-ssh 58 项、adapter-serial 12 项测试。
- **验证**：无头 `connections_ui_tests` 46 项通过（含 3 项新增：遮罩阻断、SSH 代理/高级/加密/色彩/脚本/输入持久化、Serial/Telnet/Local 新控件持久化）；真机 GPU `connections` 模块 33 checks 通过（Local/WSL/SSH/Serial COM3/Telnet 真实会话 + 新分页与代理控件 UIA 验证）；`cargo test --workspace --exclude rabby-gui`、`cargo test -p rabby-gui --no-default-features`、`cargo run -p rabby-docs -- --check` 通过；`docs/03-profile-spec.md` §6.3–§6.8 与 `docs/12-ui-design.md` 同步更新剩余限制（`reuse_session`/`remember_cwd`/`skip_banner`/本地提权当前仅持久化等）。

### 2026-12-27（配置和连接 GUI 测试体系与真机 UIA e2e）

- **gpui-kit 无头集成测试底座**（`ac886e1`、`a3a21f8`、`2a2097f`、`9b0a1bc`、`98dd8bb`）：新增 `gpu-test` feature（启用 `gpui-kit/test-support`，`cargo update -p wgpu --precise 30.0.1` 解决依赖冲突）；新增 `connections_ui_tests` 在无 GPU 窗口的 gpui-kit 测试窗口中渲染真实 `GuiApp` 组件并驱动真实隔离 Core 进程，手动泵送 IPC 事件避免测试调度器跨线程断言；`RABBY_DATA_DIR` 使用每测试临时目录并写入 `.legacy-migration-v1` 标记隔离用户配置；共享控件、导航项、配置连接菜单/行/分组/选择器/认证/默认值行补充 `test_support` 与 `accessibility_id`（UIA AutomationId），输入框包装补充 TextInput 角色；新增 `scripts/e2e/run-gui-headless-connections.sh`（共享 target 锁、仅构建 lib 测试）。
- **配置和连接全控件无头覆盖**（`eae74c2`、`19b76b0`、`d017034`、`fa1f04f`，共 39 项通过 / 0 失败）：页面级 14 项（配置/高级设置 Tab、筛选、默认配置下拉、分组折叠/新建/编辑/父子成环校验、分组默认值保存与还原、空/非空分组删除、新建菜单与选择器搜索/键盘/4 模板/复制、行动作克隆/黑名单/删除确认、只读与内置 Telnet 模板行、高级设置 4 控件与 4 默认值还原、弹窗基础字段与图标/颜色校验）；SSH 13 项（连接模式/跳板机、五种认证、钥匙串密码设置/忘记/清理、私钥列表、端口转发本地/远程/动态增删改与校验、高级设置毫秒换算与校验、Tab 草稿保持、默认值弹窗）；Local/WSL/Serial/Telnet 11 项（设备/波特率/数据位/停止位/校验/流控互斥/慢速发送、Telnet 与原始套接字模板、Local argv 切换/参数/环境变量、WSL Shell 预设/程序/参数/cwd/env、默认值弹窗）；并修复 SSH 保活字段仅清空一项时旧子字段残留 YAML 的问题（启用原忽略测试）。
- **真机 GPU 端到端 `connections` 模块**（`dc6bac0`、`503f059`、`c5da024`，替换过期旧版 `connections.ps1`，17 项通过）：真实 `rabby-gui.exe` + Windows UIA AutomationId 定位，覆盖配置页渲染、Local 编辑保存、SSH（密钥认证）/Serial（COM3 9600）/Telnet/WSL（克隆自动检测配置）通过真实弹窗新建并校验 Core YAML；通过行内启动按钮打开并验证 Local、WSL、SSH（WSL sshd:2222）、串口（ESP8266 `help`）、Telnet（WSL telnetd:2323 登录）五类真实会话输出；模块自动拉起 WSL 测试服务并清理临时 SSH 公钥。同步更新 `scripts/e2e/README.md`。
- **配置和连接界面问题修复**（`45e5bc4`）：修正默认配置下拉内置分组索引错位（首项/末项映射）；分组图标/颜色保存增加校验（兼容旧默认 `far fa-folder`），非空分组删除确认补充「保留」按钮并一并删除后代分组定义；Serial 数据位限制 5–8、停止位校验并归一化 `one`/`two`（接受 `1`/`2` 简写），移除 schema 不支持的 Mark/Space 校验位及文案；Local 切 argv 始终按当前命令行拆分并保留 Windows 路径反斜杠，环境变量“扩展 PATH”改为普通示例文本不再伪链接；WSL Shell 参数回显按引号规则往返（保留含空格参数引号）并补充 WSL 全局默认值设置行与 `provider_wsl` 文案；`advanced.show_recent` 非数字时显示内联校验错误且不落盘；新建选择器复制列表遵循 `profiles.show_builtin` 开关。原始套接字模板按 docs/12 设计继续复用 Telnet 连接类型。同步更新无头测试并新增回归用例，共 43 项通过。

### 2026-12-26（MCP Token 与配置页改造；配置和连接真实逻辑）

- **MCP 会话权限独立 Tab、分组树与快速命令弹窗统一**（`7426795`）：MCP 页拆为 5 个 Tab（基本/连接/会话权限/工具权限/限额），`session_access.*` 校验错误归入「会话权限」Tab；会话日志、高亮、快速命令和 MCP 会话权限四处分组树统一改进（分组底色带+色点/加粗标题、子会话缩进+纵向引导线和分支连接线、未分组区独立分组行）；高亮「启用高亮」总开关从标题栏移至页签下方卡片 FormRow；设置→快速命令的添加/编辑与底部命令栏复用同一个快速命令弹窗（宽度增大到 580px、字段标签、42px 名称输入框、172px 多行命令模板输入框，保存写入目标 v2 命令组），底部快速命令行 `[+]` 改为 30px 命中区 + 18px 加号图标按钮。
- **合并设置面板 UX 分支**（`d5b48d1`、`22637a2`，线性合入 `fix/settings-panels-ux` 的 `0ae7a64`/`ed7caff`）：简化会话日志/高亮/快速命令配置面板（日志格式/时区下拉、目录只读路径框+文件夹选择/恢复默认、轮转与录制设置；高亮默认组内置常用规则 ERROR/WARN/INFO/DEBUG/IPv4/IPv6/MAC/URL/Timestamp/UUID 可直接编辑，显式 `highlights: []` 可清空；组/规则/命令 ID 自动生成不展示，仅编辑名称+命令模板；日志支持按分组/会话默认录制表；快速命令按分组/会话绑定命令组）；MCP 会话权限新增按配置 Profile 覆盖（`mcp_server.session_access.profiles`），Core/server 解析与 Profile 校验同步。
- **界面 115% 默认缩放、字号解耦与交互修复**（`d3fd697`，合入 wt-1 `c3e96d8`）：修复连接中/失败占位标签未挂载 `terminal_focus` 导致焦点落空、Alt/Ctrl+1..9 等全局快捷键失效的问题（占位标签与空状态回退 `root_focus`）；默认 `app.ui_scale` 提升至 115%（可选 100/110/115/125/150%），并将「界面字号」与「放大模式」解耦——字号只缩放 UI 文字与行高（默认 13px，不影响控件/图标/间距/布局），放大模式驱动控件/图标/间距/栏位/文字整体缩放，终端网格与终端字体不受影响；放大热键删除 `×`、标签关闭、状态栏及搜索浮层等小图标与命中区。配置和连接页与顶部选择器新增内置只读「Telnet 会话」模板入口（点击打开新建配置弹窗并预选 Telnet、主机留空、端口默认 23）；按平台去重 Bash/Git Bash（Windows 保留 Git Bash，非 Windows 保留 Bash，隐藏兼容 id）；快捷键页自定义绑定可删除、内置默认绑定可写入 `keymap.disabled_bindings` 禁用并可重新捕获恢复，同步 Profile schema/校验/模板/文档与测试。
- **配置页保留与标签切换快捷键修复**（`dfa2f32`、`a89be6c`）：合入 `fix/config-page-profile-picker`，顶部配置选择器叠加在设置/配置页上方时不再关闭当前设置页，取消选择后恢复焦点并停留在原页面；修复设置页打开时提前吞掉所有快捷键导致 Alt/Ctrl+1..9 无法切换会话标签的问题，设置页现在响应 `surface.switch_*` 并在切换时清理下拉/快捷键捕获/溢出菜单状态。
- **终端「有输出时滚动」开关**（`9f474e8`）：新增全局配置 `terminal.scroll_on_output`（默认 `true`，YAML 注释保留写回）及设置→终端→键盘开关；开启时终端收到新输出自动滚动到底部，关闭后查看历史日志时保持当前滚动位置不被输出拉到底部；同步 Profile Schema、默认模板、中英文本地化、docs/03、docs/12 与 GUI e2e 坐标/检查。
- **合并设置配置页重构与圆角/光标修复**（`1579efd`、`4de7c25`、`bb7090b`，线性合入 `feat/settings-config-redesign` 与 `fix/gui-unified-rounded-corners`）：MCP 页收敛为 4 Tab（基本/连接/权限/限额），权限页新增会话分组权限与临时会话开关；会话日志、高亮、快速命令页统一 Tab 样式与按分组/会话绑定表格，日志支持按分组/会话默认录制，应用日志固定 5 × 1 MB 轮转；新增「关于与帮助」页（版本/检查更新/自动更新/诊断日志/GitHub/配置文件夹）并移除顶栏帮助浮层；界面圆角统一 `RADIUS_SM/MD/LG` 令牌并补齐弹窗/列表/关于页圆角，光标形状改为下拉、字号补充 px 单位与预览刷新；合并时保留主分支快速命令弹层触发器修复，并修正分支遗留的 MCP 4 Tab 测试断言。
- **配置名称截断与缺失文案修复**（`6f4d799`）：配置和连接页列表名称列上限由 180px 放宽至 320px，避免「USB-SERIAL CH340 (COM3)」等常见名称过早省略；补齐常规页「间隔」描述（`settings.window.density_desc`）与失败会话「打开配置和连接」（`settings.open_connections`）缺失的本地化键，新增静态 locale key 全量存在性测试，杜绝界面直接显示 raw key。
- **下拉单行省略与恢复会话首行刷新**（`279cdba`）：下拉触发框、选项与分组标题统一单行禁止换行并超出省略；`SessionView.shape_generation` 纳入终端 shape cache epoch 并在快照替换网格时递增，修复恢复/切换旧会话时首行 prompt 命中旧空白行缓存而不显示（回车后才出现）的问题。
- **设置页控件统一与细节修复**（`2e16f5c`）：常规/外观/终端页下拉框统一为 200px 紧凑宽度；修复配置和连接页高级设置/弹窗/默认配置下拉重复点击因遮罩先关闭再触发 click 导致无法收起（“刷新”）的问题；配置页默认配置行补充顶部间距，避免贴近页签分隔线；已安装插件容器为空时显示「当前暂无已安装的插件」；配置文件页移除左下角保存状态文字。
- **弹层触发器同类问题全面审计**（`f62b227`）：统一修复所有可再次点击关闭的浮层触发器（顶部帮助、配置选择器、标签溢出菜单、配置和连接“新建”菜单、快速命令添加弹窗）遮罩先关闭后 trigger click 重开的问题；配置和连接页默认配置下拉宽度统一 200px、高级设置页签下补充间距；高亮规则/快速命令列表为空时增加提示文案。

- **隐藏 Local Shell (Auto) 兼容项**（`513677f`）：将仅作 Core 内部兜底的 `local-default` 从顶部选择器、配置和连接页、默认配置下拉与重复模板列表中隐藏；未配置默认终端时改为优先选用检测到的具体本地 Shell（Windows：Windows PowerShell → Command Prompt → PowerShell 7/Bash；Unix：zsh/fish/Bash），旧 `open_profiles`/`default_profile: local-default` 自动映射到具体 Shell；Core Shell 集成同样跳过显式 `local-default`。


- **多高亮组与快速命令组配置页**（`fcf2b27`，线性合入 WT3 `19fdf28`）：新增设置→日志、高亮、快速命令三个配置页（导航现为 12 项）；日志页覆盖级别/时区/终端输入/环境/高亮总开关及 app/session 格式、目录、轮转、保留、压缩（注释保留写回 `global.logging`）；高亮规则支持 `regex`/`literal` 匹配模式，新增 `logging.highlight_groups` 命名组按非内置会话绑定（禁用组可关闭指定会话高亮，默认组兜底）并在终端按会话解析编译缓存；`quick_commands.json` 升级 v2 多命令组（默认组 + 按非内置会话绑定），原生 `QuickCommandsStore` 保留每会话显隐、旧插件/旧版扁平文件只读迁移，底部命令栏按当前会话解析命令组；高亮/命令组绑定多选排除 auto 与 builtin 配置；同步添加组/sessions 校验、日志轮转 page 与 GUI e2e 脚本适配。


- **弹窗下拉与共享基础控件**（`250b503`）：修复配置编辑弹窗内点击下拉框时弹窗消失、只剩下拉层的问题——`render_connections_ui_overlays` 改为按由底到顶顺序返回多层，下拉层始终叠加在分组/编辑/确认弹窗与菜单之上并保持弹窗状态；统一收口 `settings_widgets.rs` 共享基础组件（FormRow、TabStrip、输入框/文本域/只读字段、anchored dropdown、按钮变体、图标按钮、Toggle/Checkbox/分段控件、徽标、卡片/遮罩），删除 `connections_ui.rs` 重复的本地控件实现，设置页/MCP/配置和连接弹窗/选择器/顶栏/底栏/帮助浮层统一迁移；新增源码结构测试锁定弹窗-下拉层叠顺序与共享控件去重。


- **配置文件页调整**：移除页面说明与「显示默认值」按钮；YAML 编辑框随窗口可用高度自适应拉伸；加载/显示时隐藏全部 YAML 注释（引号、块标量与无前置空格的 `#` 值保留）；「显示配置文件」改为「显示配置文件所在文件夹」（打开配置目录）；移除设置侧边栏内部滚动条。
- **配置选择器分组与连接反馈**：顶部栏选择器分组对齐配置和连接页（最近 / 未分组 / 用户分组父子路径 / 从 ~/.ssh/config 导入 / 内置）；自动导入的 SSH 配置名称改为 Host 别名，目标 `user@host:port` 仅作描述，消除重复信息；打开配置时先新建会话标签并在标签内显示「正在连接…」，失败时直接在该标签显示错误、重试与「打开配置」（成功后就地替换为真实会话，同配置连接中仅聚焦既有标签）；保留失败 toast 作为无占位标签时的兜底。
- **设置页布局微调**：配置文件页 YAML 编辑框与默认值对比框高度 480→600px；插件页「已安装的插件」下新增始终显示的容器框（无插件时为空框），每个已装插件在框内独立卡片显示（启停/状态/诊断）。

- **MCP 64 位明文 Bearer Token 后端**（`960e294`）：`mcp_server.http.auth.token_secret` 支持 `secret://<ns>/<id>/<field>` 引用或随机生成的 64 位高熵 base64 明文 Token（≥43 字符、base64 字符集、≥12 种不同字符）；Profile Schema/语义校验、嵌入式 HTTP 与 MCP 认证/安全校验统一使用 `is_valid_mcp_token`；新增嵌入式 HTTP 生成 Token e2e；校验错误不回显 Token 内容。
- **MCP 设置页改造**（`c2515a2`，适配当前 9 项设置导航与 5 Tab 页面）：监听与认证页新增监听 IP 下拉（本机回环/IPv6 回环/检测到的局域网 IPv4/0.0.0.0/自定义；保留当前端口且仍可手输 IP:PORT）、Token 掩码显示 + 眼睛显隐 + 一键生成 64 位 CSPRNG Token +「复制安装提示词」（地址与 Token 仅写入剪贴板，不落日志）；工具权限页改为 4 组工具开关（会话与终端/输入与命令/配置读取/配置写入）替代工具 allow/deny 文本列表，未启用组保存为 deny；保留保存/重置底栏并新增保存成功 toast；补全 eye/eye-off/refresh 图标与本地化文案。
- **配置和连接 UI 与真实逻辑**（线性合入 wt-3 `604a767` + `dd60f2f`）：按 Tabby 复刻配置和连接页（顶栏配置/高级设置 Tabs、配置列表、父子分组、筛选、新建/克隆/隐藏/删除、模板选择器、编辑弹窗基础信息、SSH 通用/端口转发/高级、Local、WSL、Serial、Telnet 字段），并全部接入 Core/Profile/global.yaml 真实持久化与热更新；Profile 根字段 `color/group/disable_dynamic_title/behavior_on_session_end/clear_service_messages_on_connect`、全局 `profiles`（分组、按类型默认值、黑名单、最近数量、显示内置、终端标识、默认快速连接类型）、继承默认值深度合并、SSH `auth.method: auto`/多私钥/`term`、Serial `slow_send`、Core 终端标识环境变量、会话结束 close/reconnect 与动态标题/连接后清屏均生效。按用户批准降级并移除 UI 的项：SSH 代理模式、X11/Agent 转发、Skip MotD/Banner、复用会话/记住目录、加密算法/登录脚本/输入流 Tab、串口/Telnet 流处理行、管理员运行/目录浏览、passphrase UI、多跳板机、校验位 Mark/Space/停止位 1.5/Xany、色彩 Tab；原始套接字模板复用 Telnet。
- **验证**：`cargo check --workspace --exclude rabby-gui`、`cargo test --workspace --exclude rabby-gui`（含 MCP 生成 Token e2e）、`cargo check -p rabby-gui`、`cargo test -p rabby-gui --no-default-features`（110 lib + 9 bin 通过，1 ignored）、`cargo run -p rabby-docs -- --check` 均通过；wt-3 真机 GUI 验证截图见 `target/ui-connections-real2/`、`ui-connections-verify2/`、`ui-connections-verify4/`、`ui-connections-group/`。

### 2026-12-26（Shell 集成、字体粗细、光标形状与闪烁）

- **Shell 集成（Windows 资源管理器）**：设置→常规新增「Shell 集成」开关（仅 Windows 显示），通过 HKCU 注册表安装/移除 `Directory` 与 `Directory\Background` 右键「Open Rabby here」菜单项，命令为 `<gui> --open-dir "%V"`；GUI 启动参数支持 `--open-dir <dir>`，已有 GUI 时经本地 handoff socket 转发到现有窗口并置前，未运行时启动 GUI 后打开目录。Core 新增 `session.openDirectory`：默认终端为本地终端（如 Git Bash/PowerShell/CMD）时直接使用，若为 SSH/WSL/串口/Telnet 等非本地连接则回退到检测到的本地 PowerShell/CMD（再回退 `local-default`），并通过 `PtySpawnSpec::from_profile_with_cwd` 仅对本次会话覆盖 `cwd`。
- **终端字体粗细与光标外观**：`global.yaml` `app.font` 新增 `font_weight`（正常，100–900，默认 400）与 `font_weight_bold`（粗体，100–900，默认 700）；`terminal.cursor_shape`（`block | beam | underline`）与 `terminal.cursor_blink`（默认 true）成为可配置全局默认并接入 Schema/模板/校验。外观→字体页新增正常/粗体字体粗细下拉、光标形状分段控件（方块/竖线/下划线）、光标闪烁开关；预览同步使用粗细；TerminalElement 应用正常/粗体权重、按形状绘制方块/竖线/下划线光标，并新增 530ms 闪烁定时器（输入时重置相位）。
- **测试与文档**：新增 CLI 参数/注册表读写/光标几何/字体粗细与光标解析 patch/Core 本地目录打开回退与 cwd 覆盖测试；更新 `docs/02-architecture.md`、`docs/03-profile-spec.md`、`docs/12-ui-design.md`、`global.yaml` 模板与 `docs/PROGRESS.md`。

### 2026-12-26（插件页清理、WASM 默认资源限制配置）

- **插件页 UI 清理与安装入口**：设置→插件页移除日志/命令栏原生说明、空态占位卡片、插件贡献/目标行（旧内置说明与 `global.yaml` 文案不再出现），顶部保留标题 +「插件目录」按钮；无插件时主体为空；有插件时仅显示名称/版本/类型/描述/诊断与启停开关。Core `plugin.list` 每次重新扫描插件目录，用户把插件目录（`plugin.yaml` + 可执行入口或 `plugin.wasm`）放入 `<data-root>/plugins/` 后重新进入插件页即可发现并启用。
- **WASM 默认沙箱资源限制**：`global.yaml` 新增 `plugins.wasm.timeout_ms`（100–60000，默认 5000）、`max_memory_bytes`（1–64 MiB，默认 16 MiB）、`max_fuel`（CPU 预算，1000–10000000000，默认 500000000）；Profile schema/语义校验（`profile.semantic.plugin_wasm_limit`）与内置模板同步。插件 `plugin.yaml` 显式声明的限制仍优先，省略字段回退全局默认再回退内置默认；Core 每次 WASM 动作调用按当前配置解析限制。
- **插件页控件**：新增「WASM 资源限制」表单（默认内存上限 MiB、默认 CPU 配额 Fuel、默认执行超时 ms），输入通过注释保留 patch 写入 `plugins.wasm.*` 并走 Core 保存队列；非法输入就地红框报错不落盘。
- **文案清理**：移除所有 UI 文案中的 `global.yaml`/YAML 技术描述（配置同步/配置文件页、保存失败提示、密度说明）；MCP 页说明移除“本产品不提供 MCP Client”及其英文对应；旧 `mcp-default.yaml` 注释中的 MCP Client 表述同步清理。
- **测试与文档**：profile/plugin/core/GUI 非 GPU 测试与 `rabby-docs -- --check` 通过；更新 `docs/03-profile-spec.md`、`docs/10-plugin-sdk.md`、`docs/12-ui-design.md`、`docs/PROGRESS.md` 与 `global.yaml` 模板注释。

### 2026-12-26（Core 内嵌 WASM 插件、内置功能原生化；`feat/wasm-plugin-core`）

- **移除内置插件体系，原生实现 logging 与 command-bar**：删除 `crates/builtin-plugins`、`kind: builtin`、`CorePlugin`/`GuiPlugin`/`CliPlugin` Target API 与 `kind: builtin` 分支；`com.rabby.builtin.logging` 改为 Core 原生（`rabby_logging::SessionLogSink` 直接由 `apps/core/src/rpc.rs` 持有，`session.logging` RPC + GUI 状态栏原生录制段 + CLI `logs` 原生命令，不再有 `plugin_disabled`/插件开关）；`com.rabby.builtin.command-bar` 改为 GUI 原生（`QuickCommandsStore`，快捷命令数据迁至 `<data-root>/state/quick_commands.json`，首次加载只读迁移旧插件私有数据文件，每会话显隐保留，提交仍走 `session.input source=gui`）；旧 `plugins.entries.com.rabby.builtin.*` 静默忽略；GUI 状态栏顺序保持 `[插件更多?]→[命令栏显隐]→[日志录制]→[外部插件段]→[重连最右]`。
- **Core 内嵌 WASM 插件运行时**：新增 `wasmtime = "=32.0.1"`（裁剪 `cranelift`/`runtime`/`std`，仅 Core 依赖，GUI/CLI 无 WASM 运行时），`apps/core/src/wasm_plugins.rs` 以单 `.wasm` 模块（`wasm32-wasip1` core WASM，零 host 导入）在独立 `Store` 执行；`ResourceLimiter` 内存上限（默认 16 MiB）、fuel + `tokio::time::timeout` 超时、trap/panic/OOM 隔离，错误状态与重载；错误码 `plugin_wasm_load_failed`/`plugin_wasm_trap`/`plugin_wasm_limit`/`plugin_timeout`。
- **Manifest / ABI / 示例 / CLI**：`crates/plugin` 新增 `kind: wasm` 与 `runtime.file/timeout_ms/max_memory_bytes/max_fuel/sha256` 校验、大小/魔数/摘要发现校验、UI 贡献诊断并忽略（`plugin.manifest.wasm_ui_contribution`）、WASM Core-only target；`crates/wasm-plugin-sdk`（`rabby-wasm-plugin-sdk`，`no_std` JSON ABI `rabby_alloc/dealloc/invoke` 与 `export_rabby_plugin!`）；`examples/plugins/wasm-hello/`（greet/echo，含 `build.sh`/`build.ps1`）；CLI 新增 `plugin status` 与 `plugin action`（`--arg KEY=VALUE`）；`plugins.entries.<id>.enabled` 默认 false 热生效，`plugin.list/status` 返回 `kind: wasm`、诊断、审计摘要。
- **测试与文档**：`cargo test --workspace --exclude rabby-gui` 全通过（含 Core WASM trap/非法模块隔离、原生 logging、manifest/discovery WASM 校验）；`run-plugin-e2e.sh` 42 checks、`run-wasm-plugin-e2e.sh` 27 checks（真实加载 `plugin.wasm` 调用 `greet`/`echo`）通过；更新 docs/00/01/02/03/08/09/10/11、PROGRESS、AGENTS 与 GUI e2e 脚本/夹具，docs `--write/--check` 通过；并行 UI Agent 持有 GUI e2e 独占锁，本分支未跑真机 GUI e2e，待合并后由主 Agent 执行。

### 2026-12-26（Tabby 设置与连接、多目标内置插件、文档规范、GUI e2e 分模块）

- **Tabby 风格设置与连接体验**（`566b7ec` 等；后续清理 `b87631c`）：GPUI 原生设置页（应用/外观/配置和连接/终端/配色/同步/快捷键/MCP/插件/Shell/SSH/保险库/窗口/配置文件）；配置和连接管理页 + 新建/编辑/复制/删除弹窗、Core `profile.create/delete`（`ffdef12`、`32afcf3`）、内置只读项可复制覆盖；选择器/快速连接（`ssh user@host[:port]`、`telnet`、串口）/SSH 密码浮层（可记住写 keychain）/串口波特率（默认 115200）统一顶部居中 Tabby 浮层；界面统一称「配置/配置和连接/配置文件」；移除内置 Profile 编辑器、侧边栏、选择器右键菜单、齿轮右键外部编辑与失败卡片编辑入口；「设为默认终端」迁至设置→配置和连接。
- **多目标内置插件体系与日志写盘下沉**（后端 `aa6bc59`，GUI `af6273b`）：Manifest `kind: builtin|external` + `targets: core/gui/cli`；`CorePlugin`/`GuiPlugin`/`CliPlugin` Target API 与注册表；SDK `plugin_runtime`、`PluginClient::session_logging`、`PluginActionResult.data`；内置 `com.rabby.builtin.logging`（Core 会话日志写盘/轮转/保留 + GUI 录制段 + CLI `logs`）与 `com.rabby.builtin.command-bar`（纯 GUI 插件，快捷命令数据归 `<data-root>/plugins/.../quick_commands.json`，提交经 `session.input` 保持 `source=gui`）；GUI `GuiPluginHost` 同步启用状态与热降级；状态栏右侧顺序统一 `[插件更多?]→[命令栏显隐]→[日志录制]→[重连最右]`，顶栏移除底栏按钮；设置→插件页展示/启停内置与外部插件；`plugins.entries.<id>.enabled: false` 禁用并返回 `plugin_disabled`。验证：plugin e2e 61 checks、core e2e 252 assertions、MCP e2e 22、SDK/compat 测试通过。
- **MCP 共享库收口**（`9fde09a`）：`apps/mcp-server` 迁为 `crates/mcp-server` 共享库并删除独立 `rabby-mcp-server.exe`；stdio 由 `rabby mcp` 提供，Streamable HTTP 仅由 Core 内嵌（`mcp_server.http.auto_start` 默认 false，完整安全配置）；外部插件/文档同步。
- **文档规范与自动索引**：文档精简为 00–11（删除 UI 设计/Release 体积文档）；`docs/` 与 `docs/adr/` 统一两位编号、front matter 元信息、H1==title、连续编号 H2、ADR 固定四节；两个索引统一为 `00-index.md`（`docs-index`/`adr-index`）并自动生成；新增 Cargo 工具 `tools/docs`（`rabby-docs`，`cargo run -p rabby-docs -- --write/--check`）接入 CI；ADR `README` 改名 `00-index.md`，`ADR-01`–`ADR-11` 标题/结构统一。
- **GUI e2e 分模块与实机调试**（`3a34ea5` + `4fe577c`）：`run-gui-e2e.ps1 -Module <name|all>` 共享 `lib.ps1` + 10 模块（smoke/terminal/command-bar/workspace/settings/connections/quick-connect/reconnect/status-bar/plugins）；启用 `plugins` 模块验证内置插件展示/禁用降级/恢复/审计与 `source=gui`；`run-all-e2e.sh` Windows GUI 改跑 `-Module all`；真机全模块通过（10 modules / 235 checks）。注意共享 target 中 `--no-default-features` 测试会覆盖 `rabby-gui.exe` 为非 GPU 桩，跑 GUI e2e 前先 `cargo build -p rabby-gui`（默认 GPU）。

### 2026-12-26（SDK 全量接口、内置独立窗口编辑器、MCP HTTP 内嵌 Core）

- **SDK 对外接口全量补全**（`c003f72`，`feat/sdk-full-coverage`）：`rabby-sdk` 补齐 `system.*`、`profile.watch`、`session.logging/stats/history/read/snapshotSlice`、数据面（`terminalDeltaShm`/resync）、`plugin.list/status/action`、`PluginClient`（固定 `source=plugin` 的 `plugin.hello`/`hooks.subscribe`/受限操作）、`hooks`/`HookEvent`、全部协议事件强类型及阻塞客户端门面（`BlockingClient`/`BlockingPluginClient` 等）；新增 `plugin_hooks` 示例；幂等读/重连可选重试、写操作不重试、`Cancellation` 取消等待；继续硬禁止 secret/keychain/MCP Token 读取；SDK e2e 扩至 40 checks，docs/10 §4.4 覆盖矩阵与 docs/02、docs/17 同步。
- **同进程独立窗口内置 Profile 编辑器**（`a419997`、`d62f4b6`、`a4af623`，`feat/builtin-editor`）：复用 gpui-pre 多窗口能力在 `rabby-gui` 单进程内打开独立顶层编辑窗口（每文件一窗、重复打开聚焦、窗口内切换 `<data-root>/profiles` YAML）；复用 `editor_logic`/`editor_support` 保留 YAML 高亮、行号、折叠、大纲、诊断（本地+Core）、补全、Hover、格式化、保存冲突/三路合并/覆盖确认、`secret://` 仅引用；每窗口独立 `IpcClient`（`source=gui`）经 Core `profile.read/save(expected_revision)/validate/watch`，保存保留注释；顶栏齿轮打开 `global.yaml`，选择器右键编辑 Profile；`builtin://` Profile 物化为用户副本不写只读文件；脏关闭/切换与主窗口退出提供取消/不保存/保存确认；外部编辑器与打开文件夹入口保留并去重；未引入 WebView/新编辑器框架/新 exe；GUI 实机 e2e 扩至 109 checks，docs/01/02/03/04/06/18 同步。
- **MCP Streamable HTTP 可选内嵌 Core + 安全配置**（`5bac72f`、`54ccb4f`，`feat/embed-mcp-http`）：Core 复用 `rabby-mcp-server` 库在进程内提供 `/mcp`（工具调用经本机 IPC 自连，固定 `source=mcp`，与 CLI/外部 MCP 语义一致；stdio 与外部 HTTP 保持）；`global.yaml` `mcp_server.http` 新增 `auto_start`（默认 false）、`allow_non_loopback`、`access.allow/deny`（IP/CIDR，默认仅 loopback、deny 优先）、`allowed_hosts`/`allowed_origins`（防 DNS rebinding/跨源）、`trusted_proxies`（默认不信任 XFF）、`limits.max_body_bytes`/`max_concurrent_requests`/`request_timeout_ms`/`rate_limit_per_minute`，全部可选且经 Profile 诊断校验；Token 仍取 keychain `secret://`、常量时间校验、401 统一且不落日志/错误/状态；支持 global.yaml 热启停/重绑与 `--no-mcp-autostart`/`RABBY_NO_MCP_AUTOSTART`；`core status` 输出只读 `mcp_http` 状态；`rabby-daemon.exe` release 14,277,632 → **19,473,920** 字节（+5,196,288 / +36.4%，引入 rmcp/axum/hyper/tower/schemars 栈）；core e2e 252 断言、MCP e2e 25，docs/02/04/07/17/13 与 ADR-07 同步。
- **测试稳定**（`9f4cb2d`）：修复 `session_history_and_scrollback_restore_roundtrip` 既有竞态——恢复会话的新 banner 可能早于 scrollback 注入到达并被旧行挤出视口；改为等待连接就绪/scrollback 注入后由测试触发服务端新输出，连续 3 次 core 测试通过。
- **验证**：非 GUI workspace check/test 全部通过（core 51 passed/7 ignored、core-client 46、mcp-server 35+25、profile 58、plugin 27、SDK 10+23+1 等）；GUI 76+3+5（非 GPU）/85+4+5（GPU）；core e2e 252 断言、MCP e2e 25、SDK e2e 40、插件 e2e 20、compat matrix、GUI 实机 e2e 109 checks 通过；GUI release 17,640,960 字节（+111,616 / +0.64%），同一进程打开编辑器窗口内存增量约 +1.1~4.1 MiB（进程数保持 1）；本地合并未推送（按用户要求仅本地保留）。

### 2026-12-25（便携数据目录、YAML 注释、GUI 精简、自动检测与 release 体积优化）

- **便携数据目录**（`c2d6224`）：新增 `crates/paths`（`rabby-paths`），统一解析 `<data-root>/{profiles,logs,state,plugins}`；优先级 `RABBY_DATA_DIR` > 可写安装目录 `data/`（支持 `.portable`/`RABBY_PORTABLE`，安装根为 GUI exe 目录或 `bin/rabby.exe` 的父级）> 用户数据目录回退（Windows `%LOCALAPPDATA%\rabby`、macOS Application Support、Linux XDG）；开发态/共享 target 自动使用用户目录；旧 `~/.config/rabby/{profiles,plugins}` 复制迁移不删原文件；Core/CLI/GUI/Logging/ProfileStore/Plugin 接入；e2e/runtime/packaging 脚本适配共享 target 与数据根；新增 4 项 core e2e 数据目录断言。
- **全部用户可见 YAML 加 man 风格注释**：local/ssh/wsl/telnet/serial 连接模板、`global.yaml`、内置主题、示例插件均加入中文头部说明/最小必填/字段注释/安全提醒；修复 `profile import --id`、`profile migrate`、`plugin enable/disable`、GUI global workspace/theme patch 以保留已有注释；补 `save`/patch/模板校验/防漂移测试（`apps/gui/tests/yaml_comments.rs` 等）。
- **GUI 精简与提示改造**（`5189a5d`）：按用户决定删除侧边栏与内置 YAML 编辑器（保留纯模板/解析逻辑）；顶部 Profile 选择器成为唯一入口，移除 Built-in 模板分组、仅显示可连接 Profile、单击即连接；底部新增“打开文件夹”，右键可外部编辑 Profile；顶栏齿轮用外部编辑器打开 `global.yaml`；外部编辑器配置优先级 `global.yaml app.editor` > `RABBY_EDITOR` > `EDITOR` > 系统默认打开方式（支持 `{path}` 占位/引号参数/`.cmd/.bat`）；toast 改为紧凑单行（34px、最大宽 340、省略+tooltip、信息/成功 2s、警告 4s、错误保留手动关闭，generation 防旧定时器误清）；删除“已回到终端底部”、复制/粘贴成功、专注模式等冗余提示；GUI 实机 e2e 扩至 75 checks（含 toast 自动消失、无模板选择器、外部编辑器/热加载、打开文件夹）。
- **Tabby 式内置自动检测**（`8d82be2`、`91ff1a1`）：新增 `crates/profile-detect`，动态发现本机 Shell（Windows PowerShell/cmd 等）、`~/.ssh/config` 主机（多别名/HostName/User/Port/IdentityFile/ProxyJump/Include，跳过通配 Host，不读取私钥内容）、WSL 发行版（UTF-16LE 解析，过滤 docker-desktop）、串口（Windows SERIALCOMM+SetupAPI 友好名、Linux ttyUSB/ttyACM、macOS cu.*）；自动 Profile 只读不写盘（`ProfileSummary.auto: true`、`profile.read` 合成 YAML、`profile.save` 返回 `builtin_read_only`、用户同 id 覆盖自动项）、5 秒 TTL 缓存、检测失败静默降级；实测检测到 WSL Ubuntu-24.04、COM1、cmd/powershell 及临时 `.ssh/config` 主机；新增 22 项检测单测与 core auto list/read/open/save 测试。
- **Release 体积优化**（`a7a21f6`、`9fb22a2`）：`[profile.release]` 启用 `codegen-units = 1` + `lto = "fat"`（实测 `strip` 在 MSVC 无 exe 收益、`opt-level=s/z` 体积大但未做性能基准、`panic=abort` 破坏 secrets `catch_unwind` 不采纳）；打包脚本拆分为 core/cli 与 gui 两次 release 构建避免 GUI feature 统一污染；合并后 master 实测 `cargo build --release --workspace`：core **14,726,656**、cli **11,082,752**、mcp-server **10,192,384**、gui **15,784,960** 字节（拆分打包可进一步消除 core/cli/mcp 的 feature 统一开销）。
- **调研文档**：`docs/17-mcp-plugin-sdk-research.md`（结论：MCP Server 不应/不能做成 Core 插件、也不应基于 SDK 重写，二者统一复用 `core-client`；CLI/GUI 不适合插件化；建议固化 MCP 来源与权限，后续补 SDK plugin/hooks API）；`docs/18-editor-options-research.md`（短期采用配置化外部编辑器；不引入 WebView/CodeMirror 等新编辑器栈；中期可选复用 GPUI 做 `rabby-gui --editor <profile>`）。
- **验证**：非 GUI workspace 测试全部通过（core 47 passed/7 ignored、plugin 27、profile-detect 22、paths 12、profile-store 19、SDK 17 等）；GUI 76+3+5（非 GPU）/85+4+5（GPU）；core e2e 248 断言、MCP e2e 21、SDK e2e 14、插件 e2e 20、GUI 实机 e2e 75 checks 通过；本地提交未推送（按用户要求仅本地保留）。

### 2026-12-25（底部命令栏重构、scrollback 恢复、资源基线与 SDK Phase 0/1）

- **底部命令栏重构**（`464408b`）：单个悬浮卡片内分上下两个区域——上方轻量快速命令 chip 区（无逐个边框；Profile 未定义时显示内置 `ipconfig`/`ip addr` 与 `hostname`），下方 `❯` + 无框多行输入区；移除发送按钮、输入框独立边框与常驻键位提示条；`Enter` 发送、`Shift+Enter` 换行。新增“添加/编辑快速命令”共用双字段对话框（名称 + 命令内容），`+` 打开添加、右键 chip 打开编辑，保存经 Core `profile.read`→修改 YAML→`profile.save` 写回当前 Profile；修复 `profile_meta` 刷新时误用侧栏选中 Profile 导致快速命令 chips 丢失/回退内置项的问题；新增 `update_quick_command_yaml` 与单测；GUI 实机 e2e 增加增改弹窗与内置/编辑发送检查（67 checks 通过）。
- **线性合入 scrollback 恢复与资源基线**（`feat/p2-remaining`，cherry-pick 到 master `153974b..a0ba4b1`）：新增 `session.history` / `TerminalHistory`、滚动内容持久化与恢复注入（硬上限 16 MiB、控制字符剥离、CRLF 归一化、UTF-8 边界截断、IPC 帧 8 MiB 截断、GUI 历史前置合并）；修复 secrets 并发测试对线程调度的依赖；新增完整 debug/release 资源与 Release 体积基线报告 `scripts/perf/RESOURCE-BASELINE.md`（Release 安装目录约 46.79 MiB、zip 16.66 MiB；1M 行内存增量约 +15 MiB；多会话 20 约 23–31 MiB）。
- **线性合入外部 SDK Phase 0/1**（`feat/p2-sdk`，cherry-pick 到 master `a79add1..0286f65`）：协议新增 `ClientSource::Sdk/Plugin`、能力常量、`system.negotiate` 能力门控协商、未知字段/事件/错误码容错与兼容性夹具；IPC 宽松解码；`crates/core-client` 握手/事件流；新增 `crates/sdk`（`rabby-sdk`：Client/ops/events/error、默认不自动启动 Core、写操作不重试、敏感 DTO Debug 脱敏、示例与集成测试）及 `run-sdk-e2e.sh`（14 checks）/`run-compat-matrix.sh`。
- **插件精选能力面拍板**（`docs/10-plugin-sdk.md` §6.4）：确定 v1 开放声明式工具栏/动作注册、终端数据只读、批量 `terminal.output` 订阅、观察型 Hook、声明式数据贡献与权限门控，不开放任意 GUI/DOM、密钥读取、连接适配器扩展与拦截型 Hook。
- **tmux 风格界面重构**（`c034d5f`）：移除独立的终端顶部会话工具栏，终端直接贴着顶部标签栏；会话身份/状态、连接目标、速率以及「重连」「录制」统一收进底部 26px 等宽分段状态栏（活动会话块使用状态色 tint，重连/录制操作段为唯一操作入口）。底部命令栏改为贴边平铺 dock（无圆角/阴影/侧边留白，默认高度从 152 收到 108px，可拖拽 96–320px），快速命令改为等宽 `[chip]` 方括号形式、`[+]` 添加入口、等宽输入提示；同步 docs/03、GUI 单测与 GUI 实机 e2e。
- **界面细节优化**：状态栏「重连/录制」操作段收紧为 64px（保留图标+文字）；底部输入框移除 `❯` 角标，空态改为静态提示“输入命令，回车发送，Shift+Enter 换行”，聚焦时使用终端式闪烁光标；底部 dock 改为**默认隐藏且显隐状态跟随当前会话**（切换标签按各自状态显示/隐藏，不再依赖 `workspace.bottom_bar_hidden`）；顶栏右上图标（底栏/侧栏/齿轮/窗口控制）统一颜色、线宽、垂直居中与间距；简化右下角 toast 文案（如只读 global 提示改为“设置未保存：缺少 global.yaml”）；新增 `Alt+1..9`（顶部数字键）切换标签（保留 `Ctrl+1..9`）；GUI 实机 e2e 扩展至 71 checks。
- **线性合入插件与 Hook v1**（`feat/p2-plugin`，cherry-pick `a593988..277ba17` + 合并修复 `6da5107`）：新增 `crates/plugin`（`plugin.yaml` Manifest/诊断、权限模型、目录发现、外部进程 Host 与崩溃/超时隔离）、`global.yaml` `plugins` 授权规范；新增 `plugin.hello/list/status/action`、`session.read`（默认 50 行/8 KiB、硬上限 200 行/64 KiB）、`hooks.subscribe/unsubscribe` + `hookEvent` 观察型 Hook（有界队列、`hook.dropped`、`terminal.output` 50ms 合并、防循环、指标）；Core 对 `ClientSource::Plugin` 按授权逐请求校验并审计、密钥能力硬禁止；CLI `plugin list/validate/enable/disable`；GUI 在存在贡献时于底部状态栏显示单个「更多」分段并弹出插件动作（适配 tmux 风格，无独立工具栏），无贡献不新增控件；`scripts/e2e/run-plugin-e2e.sh` 19 checks 通过。
- **验证**：非 GUI workspace 测试（含 plugin 26 项、core 46 passed/7 ignored、SDK 17 项等）全部通过；GUI 69+3（非 GPU）/78+4（GPU）通过；core e2e 244 断言、MCP e2e 21、SDK e2e 14、插件 e2e 19 checks、GUI 实机 e2e 71 checks 通过；本地提交未推送（按用户要求仅本地保留）。

### 2026-12-24（合并性能优化、跨平台密钥、主题图标与国际化）

- 合入性能/后台模式分支（`1373192`，源自 `cae1bb1`）：Session Actor 空闲首块立即 flush + 突发自适应合并、GUI shaped-row 缓存与 dev 热路径 opt-level=2、帧前缘合并、去除输入多余重绘；真实输入延迟大幅下降（GUI input→首字绘制 p50 约 3.4ms、全部绘制 p50 约 23ms，具体基准见 scripts/perf/README）。实现可选 Windows 共享内存数据面（默认 JSON IPC，`--data-plane shm` / `RABBY_DATA_PLANE=shm` 启用，ring 满/异常自动回退 snapshot+JSON）。CLI 全局 `--background` 与 MCP `background`/`--background` 后台非聚焦模式实现，不改变 Core 焦点/GUI 标签/系统焦点。
- 合入跨平台密钥存储修复（`38f9271`）：启用 keyring 原生持久后端（Windows Credential Manager / macOS Keychain / Linux Secret Service），抽取 `SecretStore`/串行 blocking worker，自检拒绝 mock 内存后端并返回 `BackendUnavailable`，禁止明文回退；补充密钥脱敏与串行化测试。
- 合入主题/图标个性化（`f221e59`）：Profile `icon`/`icon_color` 覆盖、主题 `icons` 调色板与 `extends` 合并、内置语义图标/自定义 SVG 资源校验；`appearance.opacity`/`padding` 接入终端背景与内边距；同步 docs/07、docs/03。
- 合入国际化（`a3f764d`）：接入 `rust-i18n`，嵌入 `zh-CN`/`en-US` 资源，按 `global.app.locale` > 系统 locale > zh-CN 解析并支持 Profile 热切换；GUI/菜单/通知/编辑器文档迁移，错误码保持稳定；新增 docs/11-i18n.md；GUI e2e 增加焦点重试/诊断加固。
- 新增资源占用基准脚本初版 `scripts/perf/run-resources.ps1`（CPU/内存/多会话/Release 体积），已通过精简 smoke（Core 基线与输入/10 万行/开关会话采样），完整 release 基线与报告待补。

### 2026-12-24（合并 GUI 状态栏/重连分支并调整操作区布局）

- 合入 `feat/gui-status-reconnect`（`2f81e12` → master `ea2a81d`）：右下角会话状态栏、原地重连、日志录制开关、悬浮命令栏卡片、侧栏默认收起、标签去序号、Profile 去连接状态点、终端右键菜单、CLI/MCP `session reconnect` / `session logging`（共 16 个 MCP 工具）及对应测试文档。
- 按用户设计语言调整：会话操作按钮（“重新连接”、日志录制/暂停）从底部状态栏移到**每个终端顶部、窗口顶栏下方的会话工具栏右侧**（Tabby 风格次级栏，仅占主列宽度；不放在窗口全局顶栏）；底部状态栏改为只读（仅连接状态与上下行/累计/控制统计）；录制/暂停图标改为更精致的播放三角/暂停双竖线与状态色；配置齿轮按钮放大（命中区 42px、图标 21px）；移除终端居中弹窗式连接提示条/重连按钮，会话工具栏作为唯一重连入口；同步更新 GUI e2e 几何/操作步骤。

### 2026-12-24（仓库文档：README 与 Apache-2.0 LICENSE）

- 新增根目录 `README.md`：项目定位、功能概览、架构、Windows 快速开始、配置/文档入口、验证命令、项目结构与许可证说明。
- 新增根目录 `LICENSE`：标准 Apache License 2.0 全文，与根 `Cargo.toml` 的 `license = "Apache-2.0"` 及打包脚本保持一致。

### 2026-12-24（仓库发布：GitHub 初始提测与提交信息规范）

- 统一提交信息约束：`<type>(<scope>): <中文摘要>`，摘要/正文统一中文，禁止整条英文或中英文混用；已写入 `AGENTS.md` §5 与 `CONTRIBUTING.md`。
- 首次 GitHub 提测采用干净的单初始提交（压缩此前 135 个本地开发/合并/WIP 提交与中英混杂历史），不破坏本地并行开发分支；后续提交严格遵循固定格式。

### 2026-12-24（文档结构整理：CHANGELOG 拆分、PROGRESS 重命名、优先级与密钥方案）

- 新增根目录 `CHANGELOG.md`，将原 `docs/DEV-PROGRESS.md` 的「变更记录」完整迁移；`docs/DEV-PROGRESS.md` 重命名为 `docs/PROGRESS.md`，同步更新 `AGENTS.md`、`CONTRIBUTING.md`、Copilot 指令、ADR 与 perf 文档引用。
- `docs/PROGRESS.md` 新增「未完成事项优先级排序（P0–P3）」：明确先收口进行中的 GUI/性能分支、跨平台密钥存储修复、资源占用评估，再推进主题图标与国际化等。
- 密钥存储方案拍板并写入 `docs/03-profile-spec.md` §14：统一 `keyring` 跨平台原生后端（Windows Credential Manager / macOS Keychain / Linux Secret Service），拒绝 mock 静默降级、串行化 blocking worker、继续禁止明文回退。

### 2026-12-24（待办登记：资源占用、跨平台密钥存储、国际化）
- 登记资源占用评估待办：CPU（空闲/输入/高吞吐/多会话）、内存（Core/GUI、多终端、scrollback/泄漏）、release 包体积与打包策略，要求真实基准脚本与区分 debug/release。
- 登记密钥存储跨平台加固：当前仅启用 `keyring` 的 `windows-native`；计划补齐 macOS `apple-native`、Linux/BSD Secret Service 等后端，串行化 blocking worker、保持服务/账户命名兼容、无明文回退。
- 登记国际化现状与方案：`global.app.locale` 目前仅预留（默认 zh-CN），无运行时翻译；后续基于 `rust-i18n`/GPUI Kit 补齐 zh-CN/en-US 资源、稳定错误码与 Profile 热更新。

### 2026-12-24（待办登记：外部 SDK / 插件 Hook、主题与图标个性化）

- 用户拍板将外部 SDK + 插件/Hook 事件体系列为后续待办（本轮不实现）：新增 P4 规划条目，覆盖 `rabby-sdk`、外部进程插件 Manifest/权限/审计、Hook 事件订阅与失败隔离。
- 将主题与图标继续完善列入待办并排入下一轮 GUI 补全：Profile `icon`/`icon_color`、主题 `icons` 调色板、自定义 SVG/图标包、`appearance.opacity/padding` 接入及文档/测试同步。
- 当前并行进行中（未合并）：`terminal-wt-1` GUI 状态栏/重连/日志开关/右键菜单/标签与 Profile 状态点清理；`terminal-wt-2` 输入延迟基准优化/IPC 共享内存评估/CLI-MCP 后台非聚焦模式。

### 2026-12-24（第 16 轮：Tabby 交互精修 + 终端光标/IME + 彩色 Shell 图标 + 默认终端/会话恢复）

- **终端光标/IME/宽字符修复**：`terminal_layout::cell_metrics` 不再对 cell 宽度取整（保留实测 advance），修复长提示符文本与光标列因每字符 0.2px 误差累积导致的漂移；`on_terminal_key_down` 将普通可打印字符交回 `TranslateMessage → WM_CHAR → replace_text_in_range`，IME 组合态不消费按键，避免原始拼音与提交文本双发；`terminal-render::cell_clusters` + `TerminalElement` 对 CJK/emoji/组合字符按 cell 列单独定位；GUI 测试脚本对测试窗口禁用 IME 并通过真实键盘注入验证。
- **底栏与布局**：根布局改为 `topbar + [sidebar(全高) | right(main + bottom)]`，底部命令栏只在主列内、不覆盖侧栏；默认高度 152px（96–320）；键位提示移入输入框内部右下角；`↑/↓` 历史与 `Esc` 关闭通过 `CommandBar > Input` 上下文 action 覆盖 Textarea 默认按键（修复 action 优先于 key listener 导致历史键无效），`Ctrl+L` 重新打开；`resolve_shortcut` 仍保留 Profile 自定义覆盖；命令历史不再限制多行草稿。
- **顶栏与默认终端**：`+` 改为新建默认终端（读取 `workspace.default_profile`，回退 `local-default`/首个终端），旁边新增 `browsers` 按钮打开快速 Profile 选择器；底栏/侧栏显隐与齿轮集中在右侧；Profile 右键菜单新增“设为默认终端”并持久化；空状态与 `Ctrl+Shift+T` 使用默认终端；右键菜单关闭后恢复终端焦点，无会话时 `focus_terminal` 回退 root 焦点。
- **彩色 Shell 徽标与编辑器**：新增 `profile_icons.rs` 彩色徽标（按 connection type / shell preset/program / id / 名称识别 Git Bash、Bash、CMD、PowerShell/7、WSL/Ubuntu/Debian、SSH、Serial、Telnet），替换侧栏/选择器/标签单色图标；编辑器字号 14.5px、内边距、Outline 252px/16px 缩进/14px 字号与 48px 头部/30px 按钮。
- **会话记录与重连恢复**：`WorkspaceLayout` 新增 `default_profile` 与 `open_profiles`（解析/补丁/Profile schema/文档/单测）；GUI 在打开/关闭/同步会话时写入 `open_profiles`；启动时若 Core 已有会话则直接附着、否则按列表重新打开（空列表回退默认终端）；实机 e2e 验证 GUI 重启附着 2 个会话不重复、Core 重启后重连恢复 2 个会话。
- **验证**：`cargo test --workspace --exclude rabby-gui` 全过；`cargo test -p rabby-gui --no-default-features` 58+3、`cargo test -p rabby-gui` 59+4；GUI 实机 e2e 50 检查通过（含历史/提示/Esc、默认终端菜单、会话记录与 GUI/Core 重启恢复）；截图核对光标紧贴提示符、彩色图标、编辑器与底栏布局。

### 2026-12-24（第 15 轮：会话焦点接口 + MCP 完整接口文档 + 全链路集成 e2e（含 GUI 实机））

- **会话焦点（`session.focus`）全链路**：`protocol` 新增 `SessionFocus` 请求/响应；`session` Supervisor 维护运行时聚焦会话（打开自动聚焦、`Target::Active` 优先聚焦、关闭回退/清空）；Core 暴露 `session.focus` 能力；`core-client` 新增 `SessionFocusParams/Result`、`session_list.focused_session_id` 与 `session.focus` canonical operation（14 个）；CLI 新增 `session focus`；MCP 新增 `session_focus` 工具，`session_open` 自动聚焦，省略 `session_id` 按“显式 > 本地默认 > Core 焦点”解析；GUI 在活动标签切换/关闭时发送焦点，CLI/MCP 的 `active` 跟随当前标签。
- **MCP 接口文档补全**：`docs/06 §5.4` 完整记录 14 工具参数/结果、焦点规则、Profile 编辑流程（`profile_show`→`profile_save` 乐观锁→`profile_validate`）、打开/输入/输出/关闭回退调用串与错误码；`docs/02` 同步焦点语义；`AGENTS.md` 增加 GUI e2e 命令。
- **集成 e2e 扩展**：core e2e 增加 CLI 焦点查询/切换/`target=active` 路由/关闭回退/清空断言（192 assertions）；MCP e2e 新增 `stdio_e2e_focus_sessions_edit_profile_and_io_chain`（20/20 通过）；新增 `scripts/e2e/run-gui-e2e.ps1`（Windows 真实窗口 + 键盘鼠标注入 + Core/PTY 验证 + 截图，第 15 轮 33 检查，第 16 轮扩展为 50 检查）与 `scripts/e2e/run-all-e2e.sh` 一键执行三套 e2e。
- **GUI 实机测试发现并修复的真实 bug**：
  1. 连接选择器 Enter 被输入框回调与全局 `Confirm` 各处理一次，导致同一 Profile 打开两个会话 → 移除重复处理并补源码回归断言。
  2. 终端 IME 过滤使用 `is_ime_in_progress()`，在 Windows 上把 `key_char=None` 的 `enter/tab/space` 误判为组合输入直接丢弃（回车执行失效）→ 新增 `is_uncommitted_ime_letter` 仅过滤单字符未提交按键 + 单测。
  3. 拖拽调整侧栏/底部栏后窗口空闲不再渲染，布局 debounce 保存不落盘 → `flush_pending_settings` 增加后台定时器。
  4. Profile YAML 文件带 UTF-8 BOM 时被忽略（Windows 常见）→ `profile::parse` 去除 BOM 并保持 Span 行列对齐 + 单测。
- **实机截图人工复核**：连接选择器、终端输出、命令栏、快速命令 chip、底栏/侧栏隐藏与拖拽尺寸、双标签、编辑器编辑/保存、侧栏单击连接、空状态、自定义关闭按钮均正常；修复后终端回车/空格/大小写输入正常，无蓝色焦点边框。

### 2026-12-24（第 14 轮：性能 P0 合并 + 图标/编辑器简化 + 底部栏拖拽崩溃修复）

- **合并 `feat/perf-p0-gui`**（`546febf`，worktree-1，12 commits）：通信性能 P0（可见/活跃会话过滤、snapshot 分片、有界最新态队列 + `needs_resync`、GUI 帧合并/耗时、IPC 指标脚本 `scripts/perf/run-ipc-p0.sh`）、共享内存按指标决策默认不启用；快捷键从 Profile 读取；10k 编辑器性能；双线/波浪下划线；选区/搜索高亮几何；IME preedit；AccessKit/焦点环/对比度/连字；MCP IPC 超时与取消；workspace.restore_layout。合并冲突已解决（tabby 顶栏 + a11y Role/aria、日志高亮 + 帧合并/IME、高亮/键位配置并存）。
- **底部栏拖拽崩溃修复**（`da30ad5`）：根因 `apps/gui/src/ipc_client.rs` 的 `serve_connected` 在 `tokio::select!` 中直接 await 非取消安全的 `read_frame_async`，发送 resize/snapshot 请求时取消半帧读取导致 IPC 帧失步，Core 响应长度乱码触发“Core 连接失败并退出”。改为 cancel-safe `AsyncReadExt::read` + 缓冲增量解帧（`decode_buffered_frame`），新增拆分帧/超长帧回归单测；6 会话多次连续拖拽底部栏存活且无 IPC 错误。
- **图标重做**：新增 `apps/gui/src/gpu_app/icons.rs` 内联 SVG 线性图标（16–18px，随主题着色），替换顶栏/标签关闭/侧栏连接类型与 hover 操作/连接选择器/底部发送与添加/空状态/终端搜索栏的 Unicode emoji/小符号；移除无用 `icon_button` 与 `type_glyph`。
- **编辑器简化**：头部只保留文件名/保存状态 + 文本“大纲”“诊断”切换 + “保存/保存并连接”，移除检查/格式/重载/关闭图标按钮与底部摘要条；诊断面板仅在存在问题时显示；`show_problems` 空态不占右侧空间。
- **红框问题修复（终端首行提示符顶部裁切）**：根因 `line_height_ratio=1.25`（16px）小于字体实际 ascent+descent（约 17.2px），GPUI `line.paint` 的行裁剪框切掉首行字形顶部；`TerminalMetrics` 改为按字体实测 extent 取 `max(配置行高, ceil(ascent+descent))`（`cell_metrics_with_font_extent`，含单测），实机 Git Bash 提示符完整显示；焦点环由 2px 收细为 1px。
- **再次修复（UI 明显问题）**（`9a7728d`）：
  - 移除终端蓝色焦点边框（用户明确不需要“选中内容区边框”）；终端保持无边框的 Tabby 风格。
  - 终端字体选择修正：`JetBrains Mono` 未安装时 GPUI 会回退到比例 UI 字体，导致字符间距/光标位置错乱（蓝色光标远离提示符）；新增 `resolve_mono_family` 按安装可用性 + `M/i/0` 等宽校验依次选择 `Cascadia Code` / `Cascadia Mono` / `Consolas` 等等宽字体，再测 cell 宽/行高；实机 Git Bash 提示符紧凑且光标紧贴 `$` 后。
  - 侧栏 hover 图标按钮补充 tooltip 提示文字（连接/编辑/复制）；顶栏图标按钮 tooltip 继续有效（悬停显示“连接 / 新建”等）。
- 验证：`cargo test -p rabby-gui` 57+3 通过（2 ignored）、`cargo test --workspace --exclude rabby-gui` 全部通过、`cargo build` 全部二进制通过；实机截图核对新图标/Tabby 顶栏/简化编辑器/连接选择器；底部栏拖拽压力验证通过。

### 2026-12-24（第 13 轮：Tabby 风格无边框标题栏与连接选择器 1:1 复刻）

- **无边框自定义标题栏**（`0c12b09`）：Windows 下 `TitlebarOptions.appears_transparent = true` 隐藏原生白色标题栏/边框；顶栏本身作为窗口标题栏（38px），Tabby 风格编号标签 `序号 | 名称`（激活标签与终端同背景、关闭按钮 hover 出现、无状态点/类型徽标），标签后依次为连接选择器 `+`、侧栏显隐、底栏显隐，右侧 `WindowControlArea::Drag` 拖拽区（OS 拖动/双击最大化）、全局配置齿轮、自定义最小化/最大化/关闭按钮（`WindowControlArea` 命中区由 OS 处理）。
- **连接选择器下拉**（`apps/gui/src/gpu_app/picker.rs`）：居中 500px 下拉 + 顶部搜索框“选择配置或输入地址”（蓝色焦点边框、实时过滤），分组 最近/收藏/PC/SSH/远程/Built-in；选中行整行 `bg.selection` 蓝色高亮 + 右侧 `BACKSPACE`/`ENTER →` 提示徽标；空查询时 Backspace 移除最近项；“清除最近使用的配置”；Built-in 展示本地/SSH/WSL/Telnet/串口模板；`↑/↓/Enter/Esc` 键盘操作。
- **Tabby 中性暗色主题**：`graphite-dark` 调整为中性灰（`bg.canvas #0D0D0D`、`bg.surface #121212`、`bg.elevated #1F1F1F`、`bg.terminal #171717`、`bg.selection #0954A0`、`bg.hover #242424`、`bg.active #2D2D2D`、`text.primary #D6D6D6`、`accent #3794FF` 等），同步 `docs/07-theme-design.md`、`docs/03` 示例与 `profile-store` 内置主题及 theme 测试；ANSI 调色板保持不变。
- 同步 GUI 规范（后续并入 AGENTS.md §3）。
- 验证：`cargo test -p rabby-theme`、`cargo test -p rabby-ui-kit`、`cargo test -p rabby-profile-store`、`cargo test -p rabby-gui`（49+3）、`cargo check/build -p rabby-gui` 通过；实机启动并截图核对：无白色标题栏/原生边框、编号标签、自定义窗口按钮、搜索分组下拉与高亮样式均与 Tabby 参考图一致（截图含本地会话 + 打开连接选择器）。

### 2026-12-24（第 12 轮：GUI Tabby 极简重构 + 日志正则高亮合并）

- **GUI Tabby 极简重构**（`fcaabeb`）：
  - 顶栏去掉 `›_ Rabby` 品牌区、主题切换、搜索/Profile 选择放大镜、`+` 独立按钮；只保留标签页 + 右侧四按钮：连接选择器（`+`，下拉选择 Profile 或新建连接模板）、全局配置（打开 global Profile）、侧栏显隐、底部栏显隐。
  - 移除整个底部状态栏（不再重复 Profile/状态/Shell/CWD/延迟），布局不再预留 28px；连接状态由标签页状态点 + tooltip 表达。
  - 侧栏去掉标题/搜索框/小图标/常驻收藏星/“未分组”标题；行高 34px，hover 浮出连接/编辑/复制操作（不占名字宽度）；单击连接（延迟 230ms 以兼容双击）、双击编辑；侧栏隐藏改为宽度 0（`ui-kit` `effective_sidebar_width`）。
  - 底部命令栏：快速命令行固定存在（无命令仅 `+` 添加）；**点击 chip 直接发送**（无参数/确认模板经 `command.run`；含 `${arg}`/`confirm` 先填入输入框）；去掉目标选择器、`⋯` 常驻按钮、装饰 `›` 与小角标；发送按钮 34px；输入框右键菜单/`Ctrl+Shift+S` 保存快速命令；通知浮层避开底部栏。
  - 连接选择器新增大号紧凑下拉（非全屏搜索）：分组 Profile 列表 + 内置连接模板（本地/SSH/WSL/Telnet/串口，生成可编辑 YAML 骨架）；修正 `default_user_profiles_dir()` 为 `~/.config/rabby/profiles`。
  - 标签页只保留状态点 + 名称 + 关闭（类型仅 tooltip）；编辑器/界面文本统一 ≥13px、图标按钮 ≥30–34px；移除 `Ctrl+K` 搜索快捷键与主题按钮快捷键。
  - 实测：`cargo test -p rabby-gui` 49+3 通过、`cargo test -p rabby-ui-kit` 通过、`cargo check --workspace --exclude rabby-gui` 通过、`cargo build -p rabby-gui` 通过；实机启动 GUI 并截图验证空状态与本地会话（`session open local-default`）界面，确认无状态栏/无品牌区/顶栏四按钮/底部快速命令行与输入区正常。
- **日志正则高亮合并**（`8eeaf4a`，`feat/log-highlight`：`fe5dd76`、`92343ab`、`76cc64a`、`7579c8b`）：
  - `crates/logging`：强类型 `global.logging.highlights`（id/name/enabled/pattern/scope/style/priority/action）+ regex 校验/诊断/缓存；`crates/profile` 共享模型与精确规则路径诊断；`extends` 深合并；大量规则提示。
  - `crates/terminal-render`：`highlights.rs` 行文本 → cell span（priority/顺序/先匹配优先、scope、宽字符/CJK/emoji 不拆 cell），不修改终端模型/回放/IPC。
  - GUI：`TerminalElement` 可见行绘制叠加（保留原 ANSI/主题样式、invert 三态、兼容选区/搜索、配置热更新失效缓存）；`app_log` 匹配能力已备但暂无独立日志视图；未做 alert/badge。
  - 合并后验证：`cargo test --workspace --exclude rabby-gui` 全部通过（logging 41、profile 44、terminal-render 32 等）；`cargo test -p rabby-gui` 49+3 通过；`cargo check -p rabby-gui` 通过。

### 2026-12-23（第 11 轮：常驻并行 worktree 槽位）

- 创建并固定两个复用 worktree：`../terminal-wt-1`（`feat/perf-p0-gui`，性能 P0 + GUI 收尾）与 `../terminal-wt-2`（`feat/log-highlight`，日志高亮）；规则写入 `AGENTS.md`（`521e15e`）：后续任务只在槽位内切分支，不再反复 `git worktree add/remove`，保留目录与 `target/` 缓存。

### 2026-12-23（第 10 轮：Rabby 零兼容全量改名 + 安装布局）

- 全仓统一为 Rabby：workspace `name = "rabby"`；所有 crate/app 包名加 `rabby-` 前缀；全部 Rust import 改为 `rabby_*`（无依赖别名）；二进制改为 `rabby`（CLI）、`rabby-daemon`（Core 包 `rabby-core`）、`rabby-gui`、`rabby-mcp-server`；脚本/测试/CI/文档同步。
- 默认名称/路径/keyring 服务名/环境变量全部改为 rabby（`RABBY_*`、`.config/rabby/profiles`、`.rabby/profiles`、`%LOCALAPPDATA%\rabby\logs`、socket 基名 `rabby`、keyring `rabby`），**不做任何旧名兼容或回退**。
- CLI 新增 `rabby gui`（按 current_exe 定位 `rabby-gui`，不依赖 CWD，`RABBY_GUI` 覆盖，纯逻辑单测）；新增打包脚本 `scripts/packaging/package-windows.sh` 生成 `dist/Rabby/{rabby-gui.exe,rabby-rabby-daemon.exe,bin/rabby.exe}`。
- 已更新 `docs/09`（已完成、零兼容说明）、`AGENTS.md`、`docs/08`、`docs/adr`、`docs/03/05`、`docs/ui-prototype.html`；更新 `Cargo.lock`。
- 验证：非 GUI 全量测试、GUI 47+2 测试、`cargo build --workspace`（除 GUI 单独 build）、core e2e 157 断言、MCP e2e 19 项通过；打包脚本 debug 验证 `dist/Rabby/` 布局。

### 2026-12-23（第 9 轮：YAML 单格式清理与旧 MCP Client 删除合并）

- `feat/yaml-cleanup-wt` 合并（`fb8222b`）：
  - `45e5d41` profile/profile-store：移除 `Format::Toml`、TOML 解析/SpanMap/语法诊断/测试/fixtures；仅发现 `.yaml`/`.yml`；CLI `profile import/migrate` 仅 YAML，`.toml` 返回 `unsupported_format`；mcp-server 配置仅 YAML。
  - `2c5de82` 删除 `crates/mcp`、`apps/mcp-client` 并从根 Cargo.toml members/default-members/workspace 依赖移除；protocol 旧 MCP DTO 保留兼容（Core 返回 `unsupported_capability`）。
  - `9956a0a` e2e 更新为 YAML-only（`.toml` 忽略/拒绝断言）。
  - 额外移除 GUI 已不再使用的根 `toml` 依赖（`1cff61b`）。
- 合并后验证：`cargo check/test --workspace --exclude gui` 全过；`run-core-e2e.sh` 157 断言、`run-mcp-server-e2e.sh` 19 项；GUI 47+2 测试与 `cargo check -p rabby-gui` 通过。
- 剩余性能 MCP 测试项：MCP 超时/取消语义完善测试未补；其余待 GUI 实机复测/性能 P0。

### 2026-12-23（第 8 轮：仓库规范 + GUI 整改合并 + GUI Core 生命周期落地）

- 新增仓库规范 `AGENTS.md`、`CONTRIBUTING.md`、`.github/copilot-instructions.md`、`.editorconfig`。
- `feat/gui-polish-wt` 合并（`9fa202b`）：视觉去噪（去小字/重复/快捷键文字/装饰徽标）、控件精简、底部命令栏可隐藏并持久化、状态栏精简、Profile 编辑器图标化与排版精简、GUI YAML-only（移除 TOML 依赖与分支）；47+2 测试通过，`cargo check/build -p gui` 通过。
- GUI Core 生命周期规则落地（`a315103`）：移除顶栏 Core 状态点/离线重试界面/状态栏 Core 版本/`core_version` 字段；启动前 `core_launch::ensure_core_ready` 同步确保 Core 就绪（未运行则拉起，10s 超时），失败/运行中断连弹原生 MessageBoxW 错误框并退出 GUI；窗口标题/品牌显示改为 Rabby。`cargo check/build -p gui`、47+2 测试通过。
- GUI 待办已勾选大部分实现项；10k 行性能、终端 IME preedit、快捷键读取 Profile、100k 行压测等保留待验。

### 2026-12-23（仓库规范 + GUI Core 生命周期新规则）

- 新增仓库根 `AGENTS.md`、`CONTRIBUTING.md`、`.github/copilot-instructions.md`、`.editorconfig`：记录项目定位、架构/分层、GUI 极简硬性原则、MCP Server 身份、Core 启动边界、测试命令与环境、开发/提交规范。
- 新规则：GUI 不显示/不维护 Core 状态（顶栏/状态栏/状态字段移除 Core online/version/重连 UI）；启动直接连接 Core，Core 未运行则自动拉起；**拉起/连接失败直接弹出错误对话框并退出 GUI**。已同步 docs/02、docs/04、docs/PROGRESS 待办；待 GUI 整改分支合并后实现。

### 2026-12-23（第 7 轮：CLI/MCP/共享操作层合并 + GUI 初版合并 + 清理进行中）

- `feat/mcp-cli-complete-wt` 合并（`a73ac0c`）：
  - `cb4528b` profile：`global.mcp_server` 模型/Schema/语义诊断、`extends` 跨文件诊断归属；
  - `6266f18` core-client：共享操作层 13 操作、权限策略、`ensure_core_running`；
  - `a9da86a` mcp-server：Bearer Token（keychain、常量时间比较、401）、工具权限与密钥硬禁止、`--profile`/`--close-on-exit`、绝不启动 Core；
  - `c7e8824` cli：迁移 core-client、JSON 错误、移除旧 MCP Client 子命令、新增 `mcp`/`attach`/`profile import`/`profile migrate`、自动拉起 Core；
  - `0920c4a` e2e：147 断言 + MCP Server 19 项通过（含 keychain HTTP 认证）。
- `feat/gui-complete-wt` 合并（`a9bca01`）：GUI 完整功能初版（Core 自动启动、Tabby 风格界面、Editor、终端选区/搜索/主题等）；用户反馈视觉问题后已派 `feat/gui-polish-wt` 整改（进行中）。
- 正在后台：GUI 视觉整改（`feat/gui-polish-wt`）、YAML 单格式清理与旧 MCP Client 删除（`feat/yaml-cleanup-wt`）。
- 下一步：两路合并 → Rabby 命名与安装布局统一迁移 → 剩余性能/功能收尾。

### 2026-12-23（通信性能架构口径调整：先 P0 优化，共享内存按 benchmark 门槛可选）

- 修正前一条过度前置共享内存的口径：当前默认全部流量走 JSON IPC；先做 P0 低风险优化（可见/活跃会话订阅过滤、只发脏行/可见视口/snapshot 分块、有界最新态队列+resync、GUI 后台解码+按帧合并渲染、指标与压测）。
- 共享内存数据面调整为 **benchmark 门槛后的可选加速**（默认不启用），仍不做二进制 IPC，启用时保留 JSON IPC 回退与现有 DTO；已更新 `docs/02-architecture.md` §5.6 与待办。

### 2026-12-23（GUI 第一版反馈 + 统一 YAML 单格式）

- 用户截图反馈 GUI 第一版问题：小字过多/信息重复/快捷键遍屏/TOML 双格式冗余/底部栏不能隐藏/空状态与状态栏啰嗦。已记录 GUI 禁止项到 AGENTS.md，并更新 `docs/PROGRESS.md` GUI 待办。
- 格式决策：**Profile 统一 YAML 单格式，移除 TOML**；已同步 `docs/00/01/03/04/05/09`（及旧 06/11）。待当前 CLI/MCP 分支合并后统一清理代码与测试中的 TOML 支持。
- 待办：按反馈对 GUI 做专门整改（去小字/去重复/去快捷键提示/图标化/底部栏可隐藏/精简空状态与状态栏/YAML 单格式）。

### 2026-12-23（GUI 视觉减噪原则记录）

- 用户反馈第一版 GUI 大量小字堆叠、重点不清：明确原则写入 `docs/07-theme-design.md` §7 与 `AGENTS.md` §3——去掉大量小字，用图标 + 正常字号文字交互，非必要信息不显示；GUI 分支合并后按此原则统一整改。

### 2026-12-23（真实串口 COM3 / ESP8266EX 验证）

- 环境：COM3 `USB-SERIAL CH340`，ESP8266EX（ESP-12E），9600 8N1。
- Windows `rabby-daemon.exe` + `rabby.exe` 打开 `serial-com3` Profile（`connection.type: serial`）→ `Connected`；发送 `help\r\n` → 快照读取到 `ESP8266 NONOS UART Shell commands:`（help/info/free/uptime/echo/led/gpio/wifi/reboot）；`session close` 成功，关闭后 COM3 可被重新打开，端口释放正常。
- 期间验证了设备被占用/未就绪时返回 `serial_open_failed` 错误路径。

### 2026-12-23（第 6 轮进行中：日志记录与轮转合并）

- `feat/logging-wt` 完成并合并（`9eaacdc`）：
  - `b842832`：新增 `crates/logging`（`RollingWriter` 按时间/大小轮转、保留/压缩、`AsyncLogWriter` 有界队列非阻塞、RFC3339 时间戳、raw/text/jsonl、tracing 格式化）。
  - `dcdf371`：`profile` 增加 `global.logging` 与 `runtime.logging`（schema、YAML/TOML、继承深合并、L3 校验与敏感 warning）。
  - `1070e08`：Session Actor 会话日志 sink（默认关闭、输出/可选输入、关闭 flush 归档、不阻塞）与 Core 调试日志/会话日志接线（`RABBY_LOG_DIR` 可覆盖）。
  - 测试：logging 34+2、profile 38、session 32、core 25 全过；Windows 实跑验证调试日志与 1MiB 会话日志轮转/归档/保留生效。
  - 未做：`logging.highlights` 正则高亮（按要求等 GUI 之后再做）。

### 2026-12-23（第 6 轮进行中：WSL 适配器与工程项合并）

- `feat/wsl-eng-wt` 完成并合并（`e790b17`）：
  - `6cf36a6` / `afda8cc`：新增 `crates/adapter-wsl`（`wsl.exe` + ConPTY + Job Object、参数安全与预检/blocking 线程池），Core `session.open` 接入 WSL；真实 WSL e2e 15 项通过；
  - `b29f133`：移除 Core 旧 MCP Client 运行时（`apps/core/src/mcp.rs`、CoreState.mcp、mcp 依赖），旧 `McpInvoke/McpStatus` 返回 `unsupported_capability`；
  - `060c408`：`.github/workflows/ci.yml` 三平台矩阵、`docs/adr/` 10 篇 ADR + 设备矩阵、`scripts/perf` 性能验收（实测：Profile 35ms、热更新 242ms、本地 Shell 137ms、Core 关闭 1.1s）。
- 合并后 `cargo test -p adapter-wsl -p rabby-core` 与 WSL e2e 通过；全量 `scripts/e2e/run-core-e2e.sh` 中的旧 MCP Client 断言待 CLI/MCP 分支合并后更新。
- 仍在后台：CLI/MCP/共享操作层、GUI、日志。

### 2026-12-23（命名与安装布局拍板）

- 产品定名 **Rabby**；新增 `docs/09-naming-and-packaging.md`：workspace/crate 前缀 `rabby-*`；Windows 安装布局 `rabby-gui.exe`（根目录）、`rabby-rabby-daemon.exe`（根目录）、`bin\rabby.exe`（唯一入 PATH，完整 CLI；普通命令自动拉起 Core，`rabby mcp` 不拉 Core；`rabby gui` 启动 GUI）；keyring 服务名需兼容迁移；待当前并行分支合并后统一执行改名。

### 2026-12-23（第 5 轮：SSH 收尾 + Core 运行时加固 + MCP Server 基础）

- `feat/mcp-server-wt` 已合并（`68f48ac`）：`apps/mcp-server`（rmcp Server，stdio/HTTP，13 工具，19 单测 + 6 e2e）；待补 Token/权限/共享操作层。
- `feat/ssh-complete-wt` 已合并（`5c4233c`）：
  - `d8886b5` profile：SSH `jump_hosts`/`keepalive`/`forwards`/`passphrase_secret` 模型与校验；
  - `38b6222` adapter-ssh：ProxyJump、Local/Remote/Dynamic 转发、`@cert-authority` 主机证书、多轮 keyboard-interactive、传输重连；
  - `eb1a382` core：SSH `session.open` 解析跳板 Profile 并透传 `ask` 确认详情；
  - `f80c0ee` cli：`session open` known_hosts `ask` TTY 提示并安全写入 known_hosts。
  - 真实 WSL sshd 37 项验证通过；未完成项：Windows agent 实机（环境受限）、真实 TTY 交互（环境受限）、cwd 回显、多因子 OTP（GUI 阶段）。
- `feat/core-runtime-wt` 已合并（`087316d`）：
  - `41faf93` session/Core：`runtime.reconnect` 传输重连与重连工厂；
  - `c73b3b7` adapter-pty/Core：Windows Job Object `KILL_ON_JOB_CLOSE` + 优雅退出；
  - `1722d5b` core/session：`runtime.restore` 持久化基础；
  - `eefa092` core：双 IPC 客户端同一 Session 集成测试 + Windows 生命周期脚本；
  - `72f0856` session：修复空闲 cursor-only delta；
  - `ff66cf9` runtime 脚本：真实 WSL SSH 重连验收（12 项）与 10 会话并发压测（590k–613k 行/s，内存稳定）。
- 合并后 `master` 复跑 `cargo check/test --workspace --exclude gui` 全部通过，`run-core-e2e.sh` 124 断言、`run-mcp-server-e2e.sh` 通过。
- 新增待办（用户创意）：`terminal mcp --profile <id>` 单命令 stdio MCP 入口、CLI/MCP 共用 Core 自动拉起、`terminal attach` 流式无 GUI 交互（已写入 docs/06 与 docs/02）。

### 2026-12-23（第 5 轮进行中：MCP Server 基础落地并合并）

- `feat/mcp-server-wt` 完成并合并（`68f48ac`）：
  - 新增 `apps/mcp-server`（rmcp 3.17 Server，stdio + Streamable HTTP，仅 loopback；工具：`terminal_status`、`profile_list/show/validate/save`、`session_open/list/close/input/resize/snapshot/wait`、`command_run`；输入固定 `source=mcp`，结构化错误映射；不直接读盘，经 IPC 调用 Core）；
  - 测试：19 单测 + 6 e2e 通过；`scripts/e2e/run-mcp-server-e2e.sh` 通过（含真实 rmcp client/原始 JSON-RPC、Core+PTY 端到端、HTTP 传输、非 loopback 拒绝）。
  - 待补：HTTP Bearer Token 认证、`global.mcp_server.permissions` 工具权限与 Profile schema/诊断、`core-client` 共享操作层与 CLI 对齐、清理旧 MCP Client 线。
- 仍在进行：SSH 收尾（`feat/ssh-complete-wt`）、Core 运行时加固（`feat/core-runtime-wt`）。

### 2026-12-23（需求对齐：MCP Server / CLI-MCP 共享操作层 / GUI 与 WSL 范围）

- 文档纠偏：`docs/06-mcp-client.md` → `docs/06-mcp-server.md`，重写为 MCP Server 规范（stdio/Streamable HTTP、Bearer Token 认证、工具级 allow/deny/default 权限、密钥读取硬禁止、与 CLI 共享 canonical operations）。
- `docs/02-architecture.md`：引入 `crates/core-client` 共享操作层；MCP Server 独立进程；移除旧 MCP Client/RPC/事件设计。
- `docs/00/01/03/05/09/10`：同步新范围——GUI 必做（Profile 栏、Profile 编辑器/诊断、侧栏与底部栏可拖拽调整；分屏暂缓）；WSL 连接适配器必做（Windows-only，复用 `wsl.exe`，WSL 同时作测试环境）；TOML/SSH/Telnet 等按当前实现对齐；MCP 配置移至 `global.mcp_server`，旧 `kind: mcp` 废弃。
- 并行进行中：SSH 收尾（`feat/ssh-complete-wt`）、Core 运行时加固（`feat/core-runtime-wt`）、MCP Server（`feat/mcp-server-wt`）。

### 2026-12-23（真实 WSL sshd 与 telnetd 联调验证）

- WSL `Ubuntu-24.04`：`wsl -u root` 免密可用；安装 `openssh-server` 9.6p1 与 `inetutils-telnetd` 2.5。sshd 使用独立配置监听 `0.0.0.0:2222`（PermitRootLogin yes、PasswordAuthentication/ PubkeyAuthentication yes），telnetd 经 inetutils-inetd 监听 `2323`；测试用户 `pttest`，配置测试公钥。
- Windows 侧 `rabby-daemon.exe` + `rabby.exe` 实测通过：
  - SSH private_key（pttest，strict known_hosts）；
  - SSH root 登录 + accept-new 自动写入 known_hosts；
  - SSH 加密私钥 + passphrase（`secret://` keyring）；
  - SSH password（`secret://` keyring）；
  - known_hosts 不匹配拒绝，返回 `ssh_host_key_mismatch`；
  - Telnet 真实 telnetd 登录提示、用户名/密码、交互命令输出、snapshot/wait/close。
- 未实测：agent、keyboard-interactive 2FA、known_hosts hashed/revoked/cert-authority 真实夹具。

### 2026-12-23（第 4 轮：Core 优先 + CLI/MCP 自动化 + 扩展适配器与格式）

- 并行 worktree `feat/core-adapters-wt`（`terminal-wt-core`）：
  - `da943f3` feat(adapter-serial)：基于 `tokio-serial` 5.5.0 的串口适配器；
  - `73a2811` feat(adapter-telnet)：受控 Tokio TCP Telnet 适配器（IAC/NAWS/TTYPE/NVT）；
  - `d70fd1a` fix(adapter-ssh)：连接超时覆盖认证与 session/PTY 全流程 + post-auth 挂起测试；
  - `58cd88e` feat(core)：`session.open` 接入 Serial/Telnet 并映射错误码（WSL 仍 unsupported）。
- 并行 worktree `feat/cli-mcp-wt`（`terminal-wt-gui`，本轮做 CLI/MCP 不做 GUI）：
  - `a376b2f` fix(profile)：`AuthMethod` 规范名/alias、`KnownHosts` 默认策略、TOML SpanMap；
  - `1e04217` fix(profile-store)：TOML 发现/保存/热更新/跨格式继承与严格扩展名过滤；
  - `f23be95` feat(protocol,ipc)：MCP DTO/Response 与阻塞事件读取 API；
  - `3a02202` feat(mcp)：`rmcp` 3.17 运行时、mock server、`apps/mcp-client`；
  - `ae6ee39` feat(core,cli)：`mcp.status`/`mcp.invoke` 接入、CLI 自动化增强、`scripts/e2e`。
- 合并：`36d19fc`、`f12aa44`（仅 `Cargo.lock` 与 `apps/core/Cargo.toml` 冲突，手工保留双方依赖并重新生成锁文件）；`30d375b` 修复 GUI 对新增 MCP Response 变体的匹配回归。
- 在 `master` 复跑全量测试与 e2e（124 断言）通过；两个 worktree 与临时分支已删除。

### 2026-12-23（第 3 轮：并发实现并合并）

- 并行 worktree `feat/core-ssh-wt`（worktree `terminal-wt-core`）：
  - `3a7a4ea` fix(session)：Flush/Snapshot 等状态类命令处理前非阻塞排空适配器已就绪输出，修复宽字符/样式测试偶发为空（50 次连跑全过）；
  - `be17dcc` feat(adapter-ssh)：基于 `russh` 实现 SSH 适配器、`known_hosts` 独立校验模块与 in-process server 集成测试；
  - `6df3877` feat(core)：`session.open` 接入 SSH 并映射 SSH 错误码。
- 并行 worktree `feat/gui-render-wt`（worktree `terminal-wt-gui`）：
  - `d70ad90` fix(gui)：补齐 GPUI trait 导入、滚动容器 id、焦点与返回类型，修复全部 25 个 gpu 编译错误；
  - `5b7635f` feat(render)：`terminal-render` 消费样式表并解析颜色/属性，GUI 经 `terminal_style` 在 `TerminalElement` 中渲染。
- 合并：`ae7b8f4`、`b103a07`；无冲突。`master` 上复跑全量验证通过；两个 worktree 与临时分支已删除。

### 2026-12-23（第 2 轮：并发实现 WIP + 合并收敛）

- 基线 `f3d4518`：13 个 crate + 3 个 app 的 MVP 垂直切片首版落地；底部栏改为上下结构（上 chips、下整块多行命令输入框）；移除大输入框相关旧文案。
- 并行 worktree `feat/core-session-ssh`（`1873f79`）：
  - `session` 改用 `terminal-model`，删除重复的 `grid.rs`；
  - `protocol` 追加样式表类型与字段（向后兼容）；
  - 新建 `crates/adapter-ssh` 占位（未实现）；
  - 遗留：1 个 session 测试失败。
- 并行 worktree `feat/gui-ipc-shell`（`d910cb4`）：
  - 真实 IPC 客户端接入 `apps/gui`；
  - 重写 `gpu_app.rs` 并新增 keymap/profile_parse/quickbar_logic；
  - 遗留：gpu feature 下 25 个编译错误。
- 合并：`aa88ec1`、`41c2774`，并修复合并引入的 `styles` 字段缺失构造（`aca6523`）；两个 worktree 与临时分支已删除，仅保留 `master`。
- 暂停开发，以本文件作为下次继续的入口。
