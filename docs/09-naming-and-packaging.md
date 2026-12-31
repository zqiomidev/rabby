---
id: 09-naming-and-packaging
title: "命名与安装布局"
summary: "Rabby 命名规范、安装布局、统一数据目录与打包分发"
type: guide
status: current
order: 9
updated: 2026-12-31
---

# 命名与安装布局

## 1. 品牌与包名

产品、crate、二进制、默认路径与文档统一为 **Rabby / rabby**；不做旧名兼容、不保留别名。

- 产品名：**Rabby**（CLI 命令 `rabby`）。
- **品牌唯一源**：`crates/brand/src/lib.rs`（包 `rabby-brand`）以静态 Rust 常量定义展示名、slug、环境变量前缀、数据目录名、二进制名、环境变量名、IPC 前缀、keyring 服务名、项目配置目录与仓库地址；业务代码优先引用 `rabby_brand::*`。校验与改名逻辑内置在 `crates/brand` 的 `tool` 模块（`rabby_brand::tool::check` / `rename`），不保留独立 `brand-tool` target；`rabby-brand` 被 CLI/Core/GUI 三个应用目标共用。Cargo 包名、脚本与文档里的字面量由改名工具统一维护。
- 所有 workspace crate 使用 `rabby-` 前缀：
  - Apps：`rabby-core`（包名，`[[bin]]` 输出 `rabby-daemon`）、`rabby-cli`（包名，输出 `rabby`）、`rabby-gui`（MCP 实现为共享库 `crates/mcp-server`，无独立可执行文件）
  - Crates：`rabby-brand`、`rabby-protocol`、`rabby-ipc`、`rabby-profile`、`rabby-profile-store`、`rabby-session`、`rabby-secrets`、`rabby-terminal-model`、`rabby-terminal-input`、`rabby-terminal-render`、`rabby-theme`、`rabby-ui-kit`、`rabby-adapter-pty`、`rabby-adapter-ssh`、`rabby-adapter-serial`、`rabby-adapter-telnet`、`rabby-adapter-wsl`、`rabby-logging`、`rabby-core-client`
- Rust extern crate 名相应为 `rabby_*`（如 `rabby_protocol`、`rabby_ipc`、`rabby_profile`、`rabby_session`、`rabby_core_client`）；不使用依赖别名。
- 根 `Cargo.toml` 的 `[workspace.metadata] brand = "Rabby"` 与 `[workspace.package]` 元信息必须与 `crates/brand/src/lib.rs` 一致（`cargo test -p rabby-brand`）；Cargo 不继承 `package.name`，因此各成员包名分别显式写为 `rabby-*`。`tools/docs`（`rabby-docs`）为仓库维护工具，`tools/brand` 已合并进 `crates/brand`。

## 2. 二进制与安装布局（Windows）

```text
<安装根目录>/
  rabby-gui.exe          # GUI 主程序；桌面/开始菜单快捷方式指向它
  rabby-daemon.exe         # Core daemon；不直接加入 PATH
  bin/
    rabby.exe            # CLI 入口；唯一加入 PATH 的二进制
  LICENSE / README.md      # 发行包附带（仓库存在时）
  uninstall.exe            # 仅安装版：NSIS 卸载程序
```

规则：

- **只把 `bin` 加入 PATH**，避免 GUI/Core 二进制污染命令行；由安装器按安装作用域写入（当前为 per-user 安装，写入用户 PATH `HKCU\Environment\Path`）。
- 桌面/开始菜单快捷方式指向根目录 `rabby-gui.exe`。
- 运行数据默认使用**用户数据目录**（Windows `%APPDATA%\rabby`，即 Roaming AppData）；只有显式便携模式（安装根存在 `.portable` 标记或 `RABBY_PORTABLE=1`）才使用 `<安装根目录>/data/{profiles,logs,state,plugins}`（便携版 ZIP 带 `.portable` 标记，安装包**不带**）；详见 §4。开发/测试二进制（各 worktree 本地 `target/debug|release`）默认使用用户数据目录，不污染源码或构建目录。
- 打包脚本：`scripts/packaging/package-windows.sh`（默认 release；`--debug` 使用 debug 产物）同时生成标准安装包 `dist/Rabby-<version>-windows-x64-setup.exe` 与便携 ZIP `dist/Rabby-<version>-windows-x64-portable.zip`（附 `dist/SHA256SUMS.txt`）；构建产物不入库（`/dist/` 已在 `.gitignore`）。脚本识别 `CARGO_TARGET_DIR`，未设置时使用当前 worktree 的本地 `target/`（不依赖 `.cargo/config.toml`），详见 §5。
- 开发环境产物：各 worktree 本地 `target/debug/rabby.exe`、`target/debug/rabby-daemon.exe`、`target/debug/rabby-gui.exe`（Cargo 包名 `rabby-cli` 的 `[[bin]]` 名为 `rabby`；MCP 为 `crates/mcp-server` 共享库，无独立可执行文件）；每个 worktree 使用独立 target，依赖下载缓存仍共享默认 `CARGO_HOME`。
- GUI 子系统：Windows 下 `rabby-gui.exe` 使用 `windows_subsystem = "windows"`（测试构建除外），启动时不会弹出黑色控制台窗口；Core daemon 仍由 GUI 以 `CREATE_NO_WINDOW` 后台拉起。

## 3. `bin\rabby.exe` 行为

- 完整 CLI 网关，所有常规命令经共享操作层调用 Core；Core 管理子命令统一为 `rabby daemon <status|metrics|shutdown|mcp status|start|stop|restart>`（原 `core` 子命令已整体移除，无兼容别名）。
- **输出模式**：默认输出简洁、对齐的面向人类文本（状态/列表用对齐文本或简单表、内容直接展示、错误输出可读消息到 stderr 并非零退出）；全局 `--json`（可放在子命令前后）输出结构化 `{result, data}` JSON 与 `{code, message}` 错误。`profile watch` / `session stream` 为机器事件流例外，始终输出 JSON Lines；`attach` 保持交互式文本；`--help`/`--version` 保持 clap 标准行为。
- **每用户唯一 daemon**：同一用户只允许一个 daemon。daemon 启动即持有 `<data-root>/runtime/daemon.lock` 独占锁（与 socket 名无关，第二个 daemon 立即清晰报错并非零退出）；绑定 IPC 后原子写入 `<data-root>/runtime/daemon.json`（socket、pid、protocol_version、version、started_at_ms，无秘密），优雅退出时清理。
- **Core 自动拉起**：普通 CLI 命令按共享 `core-client` 端点探测顺序（显式 `--socket`/`RABBY_SOCKET` → 发现文件中的存活 endpoint → 默认 per-user socket）发现 Core 未运行时自动启动 `rabby-daemon.exe`（detached + 每用户唯一 daemon 锁 + 等 socket 就绪）；已运行则直连。同步 IPC `BlockingConnection` 默认 2s 读超时（事件流与长 RPC 显式关闭/放宽），`system.hello` 探测有界不挂死；CLI 不因慢/挂起 Core 或 WSL 启动探测无限等待。
- **MCP 例外**：`rabby mcp --json`（必须显式 `--json`；不带时只打印面向人类的使用提示并退出非零）作为薄 launcher 启动 `rabby-daemon --mcp-stdio`（同源共享库 stdio 适配器），绝不启动 Core daemon/socket、不参与 daemon 锁/发现文件；Core 不存在返回 `core_unavailable` 并提示用 GUI 或 CLI 启动。
- `rabby gui`：按 `current_exe()` 定位 `rabby-gui(.exe)`（兼容开发 target/debug|release 布局），不依赖当前目录；`RABBY_GUI` 可显式覆盖路径。
- 环境变量/路径解析使用 `RABBY_*`（`RABBY_CORE`、`RABBY_SOCKET`、`RABBY_DATA_DIR`、`RABBY_PORTABLE`、`RABBY_STATE_DIR`、`RABBY_LOG_DIR`、`RABBY_PLUGIN_DIRS`、`RABBY_GUI`）；**无旧名兼容分支**。
- GUI 启动同样通过共享 `core-client` 端点解析/握手探测自动拉起 Core；单次 `system.hello` 探测受 2s 读超时与 10s 总 deadline（取剩余时间上限）约束；拉起/连接失败弹窗报错并退出；GUI 不显示/维护 Core 状态。

## 4. 数据目录布局 / 默认路径

### 4.1 统一数据根（`crates/paths`，`rabby-paths`）

Core / CLI / GUI / MCP Server 共用同一解析模块，禁止在各处硬编码路径：

```text
<data-root>/
  profiles/     # 用户配置 YAML（GUI “打开配置文件夹”打开此目录）
  logs/         # 调试日志与会话日志（sessions/）
  state/        # runtime-state.json（Core 运行状态快照）、sync-status.json（配置同步状态）
  runtime/      # 每用户唯一 daemon 锁（daemon.lock）与端点发现文件（daemon.json，无秘密）
  cache/        # sftp-drag/（SFTP 拖出下载的本地 staging 目录，按会话隔离，会话结束清理）
  plugins/      # 用户插件包（一级子目录为插件，含 plugin.yaml + 可执行入口或 plugin.wasm）
```

`<data-root>` 解析顺序（优先级从高到低）：

1. **`RABBY_DATA_DIR`**：显式覆盖整个数据根（支持 `~` / `~/...`；e2e/测试隔离推荐使用）。
2. **显式便携布局 `<安装根>/data`**：仅在安装根存在 `.portable` 标记文件，或设置了 `RABBY_PORTABLE=1` 时启用（对可写的开发构建目录同样生效）；要求安装根可写（创建/删除探针文件成功），只读位置自动回退用户目录。`RABBY_PORTABLE=0` 强制使用用户目录（优先于标记与 `1`）。**默认不自动使用安装目录**：安装版（无标记、无环境变量）即使安装根可写也使用用户数据目录。
3. **每用户数据目录**（默认，安装版与开发/测试二进制一致）：
   - Windows：`%APPDATA%\rabby`（Roaming AppData，标准路径 `C:\Users\<user>\AppData\Roaming\rabby`；若 `APPDATA` 不在当前 `USERPROFILE`/`HOME` 下，例如隔离测试 HOME，则用 `<home>\AppData\Roaming\rabby`，保证测试不触碰真实用户目录）；
   - macOS：`~/Library/Application Support/rabby`；
   - Linux/BSD：`$XDG_DATA_HOME/rabby`，缺省 `~/.local/share/rabby`；
   - 无法确定 home 时回退临时目录下 `rabby`。

**安装根**：`rabby-gui.exe` / `rabby-daemon.exe` 所在目录；若可执行文件位于 `<安装根>/bin/`（`bin/rabby.exe`）则取其父目录。**开发态检测**：可执行文件位于 `debug`/`release` 目录，或其祖先（≤5 层）包含 `CACHEDIR.TAG` 或仓库 `target/` 时按开发态识别（自定义 `CARGO_TARGET_DIR` 等仓库外 target 通过 `CACHEDIR.TAG` 识别）；开发态默认同样使用用户数据目录，不污染源码或构建目录。

**可写判定**：便携判定会在安装根创建并删除临时探针文件；创建失败（Program Files/只读介质/权限受限）即回退用户数据目录。首次运行自动创建 `profiles/`、`logs/`、`state/`、`runtime/`、`plugins/` 子目录。

**环境变量**：

| 变量 | 作用 |
| --- | --- |
| `RABBY_DATA_DIR` | 覆盖整个数据根（`profiles/logs/state/runtime/plugins` 全部随之移动） |
| `RABBY_PORTABLE` | `1` 请求便携模式（`<安装根>/data`）；`0` 强制用户数据目录（优先于 `.portable` 标记） |
| `RABBY_STATE_DIR` / `--state-dir` | 仅覆盖状态目录（默认 `<data-root>/state`） |
| `RABBY_CORE` | 显式指定 GUI 自动拉起的 Core 可执行文件路径（优先于默认安装/开发布局定位） |
| `RABBY_LOG_DIR` | 仅覆盖调试/应用日志目录（优先于 `logging.app.dir` 与默认） |
| `RABBY_SOCKET` | 显式覆盖 IPC socket / 命名管道名（测试/开发/高级覆盖，按原值使用，优先于发现文件与默认 socket）；默认仍为 per-user socket（Windows 命名管道 `rabby-<token>`；Unix `$XDG_RUNTIME_DIR`/`TMPDIR`/`/tmp` 下 `rabby-<token>.sock`）。同一用户唯一 daemon 由 `<data-root>/runtime/daemon.lock` 保证，与 socket 名无关 |
| `RABBY_PLUGIN_DIRS` / `rabby-daemon --plugin-dir` | 追加插件目录 |
| `--profile-dir` | 追加 Profile 搜索目录 |

**旧数据**：仅使用 `<data-root>`，不读取、不迁移旧版 `~/.config/rabby` 数据。

### 4.2 各数据路径

- IPC socket / named pipe 基名：`rabby`（仍位于 OS 运行目录/命名管道命名空间，不在数据根内）。每条用户/数据根的唯一 daemon 锁与端点发现文件位于 `<data-root>/runtime/`；client 解析顺序为显式覆盖 → 发现文件（握手验证）→ 默认 socket。
- 默认用户 Profile 目录：`<data-root>/profiles`（便携 `<安装根>/data/profiles`）；项目级：`.rabby/profiles`；`--profile-dir` 追加。发现顺序：内置 < 用户 < 项目 < 显式额外目录。
- 默认插件目录（docs/10 §6.4.1）：用户 `<data-root>/plugins`；安装/系统 `<install-root>/plugins`（存在时加载）；`rabby-daemon --plugin-dir DIR`（可重复）与 `RABBY_PLUGIN_DIRS`（平台路径分隔符）追加，优先级：显式目录 → 环境变量 → 用户 → 安装目录（重复 id 取先发现者并报错）。插件启用/授权状态保存在用户 `global.yaml` 的 `plugins.entries`。
- 默认日志：`<data-root>/logs`，调试/应用日志默认文件名为 `rabby.log`（轮转归档 `rabby.<timestamp>.log`）；会话日志默认 `<data-root>/logs/sessions`；Profile 中相对 `logging.*.dir` 锚定到 `<data-root>`（绝对路径/`~`/变量展开规则不变，见 docs/08 §3）。
- 默认状态目录：`<data-root>/state`（`runtime-state.json` 与配置同步状态 `sync-status.json`；`--state-dir` / `RABBY_STATE_DIR` 可覆盖；`--restore-sessions` 仍为显式开启的恢复动作）。`runtime-state.json` 当前 schema_version 为 `2`：每个会话保存 `id`、`profile_id`、`connection_type`、`profile_revision`、`state`、`recording`、可选 `alias` 与可选 `scrollback`；恢复时复用持久化 `session_id`（详见 docs/02 §5.7、docs/03 §10）。
- SFTP 拖出 staging 目录：`<data-root>/cache/sftp-drag/s-<path-hash>`（Core 写盘、按会话隔离、随会话关闭/重连删除；文件名仅含清理后的远端 basename 与路径哈希，不含密钥/秘密，详见 docs/15 §6）。
- keyring 服务名：`rabby`（**不做旧服务名回退**）。
- GUI 打开配置文件夹与读写插件数据统一使用共享目录解析（`rabby_paths::profiles_dir()` / `rabby_paths::plugin_data_dir(id)` → `<data-root>/plugins/<plugin_id>`），保证与 Core 监听目录一致。

## 5. 安装包与便携版

`scripts/packaging/package-windows.sh` 一次构建两种可分发形态，版本号取自根 `Cargo.toml` 的 `[workspace.package].version`，不硬编码：

| 产物 | 路径 | 说明 |
| --- | --- | --- |
| 标准安装包（EXE） | `dist/Rabby-<version>-windows-x64-setup.exe` | NSIS 3 + Modern UI 2 安装器，per-user 安装，无需管理员 |
| 便携版 ZIP | `dist/Rabby-<version>-windows-x64-portable.zip` | 解压即用，顶层目录 `Rabby/`，带 `.portable` 标记 |
| 校验清单 | `dist/SHA256SUMS.txt` | 上述产物 SHA-256 |

中间暂存目录（均被 `/dist/` 忽略）：`dist/installer/Rabby/`（安装包输入，**无** `.portable`）、`dist/portable/Rabby/`（便携 ZIP 输入，含 `.portable`）。

### 5.1 构建前提与命令

- Rust 工具链（`cargo`）；release 构建继续分别编译 `rabby-cli`+`rabby-core` 与 `rabby-gui`，避免 GUI 专属 feature 统一进 Core/CLI。
- NSIS 3（`makensis`）：脚本按 `$MAKENSIS` → `PATH` → `%LOCALAPPDATA%\tauri\NSIS-*`（Tauri 随附）→ 标准安装目录顺序检测；缺失时明确报错并提示 `winget install --id NSIS.NSIS -e` 或设置 `MAKENSIS`，不会静默生成假安装器。仅构建便携 ZIP 可用 `--portable-only`。
- 生成便携 ZIP 优先用 `zip`；无 `zip` 时用 PowerShell（`System.IO.Compression.ZipFile`）。安装/卸载时更新 PATH 由安装器内置的 `scripts/packaging/rabby-path-env.ps1`（Windows PowerShell 5.1+）完成。
- 应用图标：`apps/gui/assets/rabby.svg` 为唯一矢量源（方案 C：深色圆角终端块 + 白色提示符 + 蓝色光标），`apps/gui/assets/icons/rabby-<16|20|24|32|40|48|64|128|256|512>.png` 为多尺寸位图，`apps/gui/assets/rabby.ico` 为包含 16/20/24/32/40/48/64/128/256 九个尺寸的多分辨率 Windows 图标；`apps/gui/build.rs` 在 Windows 下通过 `embed-resource` 将其以资源 ID 1 嵌入 `rabby-gui.exe`（供 GPUI 窗口/任务栏、Alt-Tab 与系统托盘使用），NSIS 安装器通过 `ICON_PATH` 复用同一 `.ico` 作为安装/卸载程序与界面图标，快捷方式指向 `rabby-gui.exe` 并沿用其嵌入图标。系统托盘图标运行时通过 `LoadImageW` 从当前 exe 资源 ID 1 读取，不依赖外部 `.ico` 路径。

```bash
# 默认：release 构建 + 安装包 + 便携 ZIP + SHA256SUMS
bash scripts/packaging/package-windows.sh

# 常用参数
bash scripts/packaging/package-windows.sh --debug          # debug 产物
bash scripts/packaging/package-windows.sh --skip-build     # 复用已构建二进制
bash scripts/packaging/package-windows.sh --portable-only  # 仅便携 ZIP（不要求 NSIS）

# 可选：经 cargo-parallel.sh 包装（默认当前 worktree 本地 target/，无共享锁）
RABBY_USE_CARGO_PARALLEL=1 bash scripts/packaging/package-windows.sh
```

### 5.2 安装包行为（per-user NSIS）

- 默认安装目录 `%LOCALAPPDATA%\Programs\Rabby`（`/D=<目录>` 可覆盖，且必须位于命令行最后）；`RequestExecutionLevel user`，不弹 UAC；与环境变量作用域一致，仅写当前用户配置。
- 安装文件布局见 §2：根 `rabby-gui.exe`、`rabby-daemon.exe`、`bin\rabby.exe`、`uninstall.exe`、`LICENSE`/`README.md`（存在时）；**不安装 `.portable`**，因此安装版默认数据目录是 `%APPDATA%\rabby`（Roaming AppData）。
- 创建桌面快捷方式 `Rabby.lnk` 与开始菜单 `Rabby\Rabby.lnk`（均指向 `<安装根>\rabby-gui.exe`）以及 `Rabby\Uninstall Rabby.lnk`。
- PATH 注册：把 `<安装根>\bin` 追加到**用户 PATH**（`HKCU\Environment\Path`）：
  - 保留既有条目、顺序与注册表值类型（`REG_EXPAND_SZ` / `REG_SZ`）；已有同一路径（忽略大小写、首尾空白、引号与末尾斜杠）时不重复追加（幂等）；支持含空格/括号的路径；
  - 写入后调用 `SendMessageTimeout(HWND_BROADCAST, WM_SETTINGCHANGE, "Environment")` 广播，新开终端可直接运行 `rabby`；
  - 卸载时精确移除该条目并再次广播，不影响其余 PATH；若移除后 PATH 为空则删除该值。
- 注册 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby`（Apps & Features / 应用和功能）：显示名 Rabby、版本、发布者 `Rabby Contributors`、`DisplayIcon`、`InstallLocation`、`UninstallString`、`QuietUninstallString`、`EstimatedSize`、`NoModify`/`NoRepair`。
- 卸载（`uninstall.exe` 或 Apps & Features）移除安装文件、`bin`、快捷方式、卸载注册表项与本次添加的 PATH 条目；**不删除用户数据目录 `%APPDATA%\rabby`**（也不递归删除安装根下可能存在的其他文件）。
- 静默参数（NSIS 标准）：安装 `setup.exe /S /D=<绝对安装目录>`（`/D` 放最后且不要加引号）；卸载 `uninstall.exe /S`。静默模式同样执行快捷方式创建、PATH 注册与卸载清理。
- 重复安装覆盖升级现有文件并刷新注册表/快捷方式/PATH（PATH 幂等不重复）。直接手动运行安装包时不强制关闭正在运行的 Rabby 进程，覆盖/删除可能失败，建议先退出应用；GUI 应用内更新会先优雅关闭 GUI 与 Core（`system.shutdown`）再静默安装（见 §5.6）。

### 5.3 便携版行为

- ZIP 解压后得到 `Rabby/`，包含 `rabby-gui.exe`、`rabby-daemon.exe`、`bin/rabby.exe`、`.portable`、`LICENSE`/`README.md`；不创建快捷方式、不写注册表、不修改 PATH。
- 带 `.portable` 标记时，只要安装（解压）目录可写，默认数据目录为 `<解压目录>\data\{profiles,logs,state,plugins}`；目录只读时自动回退 `%APPDATA%\rabby`。`RABBY_DATA_DIR` 仍最高优先；`RABBY_PORTABLE=0` 可强制改用 `%APPDATA%\rabby`。
- CLI 从 `Rabby\bin\rabby.exe` 运行时可通过 `current_exe()` 定位上级目录的 `rabby-daemon.exe`（需要时手动把 `<解压目录>\bin` 加入 PATH 或直接运行该 exe）。

### 5.4 验证方法

```powershell
# 校验产物（PowerShell）
Get-FileHash dist\Rabby-*-windows-x64-*.* -Algorithm SHA256
Get-Content dist\SHA256SUMS.txt

# 静默安装到隔离目录（示例路径，/D 必须最后且不加引号）
Start-Process -FilePath .\dist\Rabby-0.1.0-windows-x64-setup.exe -ArgumentList '/S /D=C:\Users\<user>\AppData\Local\Temp\Rabby Test (x64)' -Wait
# 检查布局、快捷方式、注册表、用户 PATH
reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby"
[Environment]::GetEnvironmentVariable('Path', 'User')
# 静默卸载并确认文件/快捷方式/PATH 条目已清理、%APPDATA%\rabby 保留
& "$env:LOCALAPPDATA\Programs\Rabby\uninstall.exe" /S
```

便携验证：解压 ZIP 到临时目录，确认存在 `Rabby\.portable`，运行 `Rabby\bin\rabby.exe`（或 GUI）后检查数据创建在 `Rabby\data\` 而非 `%APPDATA%\rabby`；清理临时目录与残留进程。

### 5.5 CI 与 Release 触发

- `.github/workflows/ci.yml` 仅在推送 tag 时运行，普通分支 push 与 pull request 不触发；当前只覆盖 Windows x64（`windows-latest`）。
- Windows 流水线顺序：docs 校验 → 非 GUI workspace check/test → GUI check → 构建 release 二进制 → 打包 NSIS 一键安装包与便携 ZIP → 发布 GitHub Release。
- 使用 `Swatinem/rust-cache@v2` 缓存 Cargo registry 与 target 产物（`shared-key: rabby-windows`、`cache-all-crates`、`cache-targets`、`cache-on-failure`），避免后续 tag 构建重复编译。
- Release 资产包含 `Rabby-<version>-windows-x64-setup.exe`（NSIS 一键安装包，per-user 安装且注册 PATH/快捷方式）、`Rabby-<version>-windows-x64-portable.zip`（便携版）与 `SHA256SUMS.txt`；tag 含 `alpha`/`beta`/`rc`/`pre` 时自动标记为预发布（内测）。
- 发布节奏：先推送内测 tag（如 `v0.1.0-beta.1`）验证 CI 与预发布包，稳定后再将仓库可见性调整为 public。
- 主干保护与协作规范：`master` 分支保护只允许 PR 合并（禁止直接 push/force push/删除，管理员同样受限；合并统一采用普通 Merge commit 保留完整历史，不要求线性历史）；分支命名、提交信息、CHANGELOG 与 PR 描述规范见根目录 `CONTRIBUTING.md` 与 `.github/pull_request_template.md`，PR 由 `pr-conventions` workflow 校验。

### 5.6 应用内自动更新

设置 → 常规 → 关于与帮助提供检查更新、下载进度/取消、校验、安装并重启的完整流程（`apps/gui/src/update/` + `apps/gui/src/gpu_app/about.rs`，仅 Windows x64 安装/便携布局支持安装）：

- **检查**：GUI 直连 GitHub Releases API（仓库来自 `Cargo.toml` 的 `repository` 元数据，`GET https://api.github.com/repos/<owner>/<repo>/releases?per_page=30`，User-Agent 为 `rabby_brand::USER_AGENT`，不发送 Token）。请求通过系统 `curl` 执行，支持 `If-None-Match` ETag 条件请求；仅考虑非 draft 发布，按 SemVer 2.0 比较（支持 `v`/`V` 前缀、数字字段按数值比较、`alpha`/`beta`/`rc` 预发布优先级、构建元数据忽略），仅提示严格高于当前版本且符合发布通道的版本（稳定版安装只提示稳定版；预发布安装可提示更新的预发布或正式版）。无可用更新时返回「已是最新版本」。
- **节流与缓存**：`app.auto_update: true` 时 GUI 启动后延迟 3 秒在后台线程自动检查；最近检查时间、ETag、最近可更新 release 与脱敏错误记录在 `<data-root>/state/update-state.json`（原子写）。自动检查间隔 24 小时，未到期时直接使用缓存结果；手动「检查更新」忽略节流并立即请求。启动清理 `<data-root>/state/updates/` 中的陈旧 `.part`、旧安装包与 helper 脚本。
- **资产选择与下载**：按当前布局选择安装包：安装版优先 `Rabby-<version>-windows-x64-setup.exe`（NSIS 安装包），便携版（安装根存在 `.portable` 标记）优先 `Rabby-<version>-windows-x64-portable.zip`；名称匹配先精确后按 `Rabby-` 前缀 + `-windows-x64-setup.exe`/`-windows-x64-portable.zip` 后缀，并校验仅接受 `https://github.com/` 资产 URL 与安全文件名。下载前先取同 Release 的 `SHA256SUMS.txt` 并解析目标资产哈希（缺失条目/文件直接拒绝安装），再下载资产到 `<data-root>/state/updates/<文件名>.part`（后台线程、进度条/百分比、可取消、失败可重试），完成后流式 SHA-256 校验；校验失败必须删除文件并拒绝安装，不留下半成品。
- **经典安装流程**：用户确认「安装并重启」后再次校验已下载文件 SHA-256，写入并启动独立 PowerShell helper（`-WindowStyle Hidden`，纯 ASCII 脚本，位于 updates 缓存目录）。helper 等待最多 30 秒直到 `rabby-gui.exe` 与 `rabby-daemon.exe` 全部退出；GUI 在启动 helper 后通过 `system.shutdown` RPC 请求 Core 优雅关闭（冻结并持久化 runtime-state/可选滚动历史、停止插件与 MCP HTTP、关闭全部会话），收到响应后退出 GUI；helper 对安装版执行静默安装 `setup.exe /S`（安装版传入当前安装根 `/D=<install_root>`；开发构建不传 `/D`，安装后用卸载注册表 `InstallLocation` 或默认 `%LOCALAPPDATA%\Programs\Rabby` 定位），便携版解压 ZIP 到临时目录并逐文件替换安装根（跳过 `data/`，替换前备份 `rabby-gui.exe`/`rabby-daemon.exe`/`bin\rabby.exe` 以便失败回滚）；安装完成写入 `<data-root>/state/update-result.json`、删除已用安装包并重新启动安装后的 `rabby-gui.exe`。若 GUI 侧在退出前失败（重复校验失败、helper 启动失败或 Core 关闭被拒绝），写入 abort 标记使 helper 不执行安装并回到界面提示。失败时 helper 也写入失败结果（含原因）并尝试重启旧 GUI；下次启动清理并显示可理解的失败提示，日志记录在 `<data-root>/state/update-install.log`；成功安装的版本再次检查会进入「已是最新版本」，不会重复提示/循环。
- **限制/约束**：依赖 Windows 自带 `curl.exe` 与 PowerShell 5.1+；`system.shutdown` 仅允许非插件连接调用（插件连接返回 `permission_denied`），属于本分支新增的最小优雅退出路径；自动更新不引入自定义镜像/代理配置 UI，不向日志、错误或持久化状态写入任何凭据。

## 6. 迁移清单（已完成，零兼容）

- [x] 根 `Cargo.toml`：workspace.package 元信息、workspace 依赖、成员包名
- [x] 所有 crate/app 包名改为 `rabby-*`，全部 Rust import 改为 `rabby_*`（无别名）
- [x] 二进制名：`rabby`、`rabby-daemon`、`rabby-gui`（Cargo 包分别为 `rabby-cli`、`rabby-core`、`rabby-gui`；MCP 实现为 `crates/mcp-server` 共享库，不再有独立 `rabby-mcp-server` 可执行程序）；脚本/测试/CI/文档同步
- [x] CLI 新增 `rabby gui`；打包脚本 `scripts/packaging/package-windows.sh`
- [x] 默认数据/配置/状态/日志/socket/keyring 名称改为 rabby（无旧名兼容）
- [x] 文档/规范/脚本/e2e 更新并复跑通过
