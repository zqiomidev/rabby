---
id: 09-naming-and-packaging
title: "命名与安装布局"
summary: "Dotterm 命名规范、安装布局、统一数据目录与打包分发"
type: guide
status: current
order: 9
updated: 2026-12-26
---

# 命名与安装布局（Naming & Packaging）

> 状态：**已执行**（2026-12-23）。产品、crate、二进制、默认路径与文档统一为 **Dotterm / dotterm**；**不做旧名兼容、不保留别名**。

## 1. 品牌与包名

- 产品名：**Dotterm**（CLI 命令 `dotterm`）。
- 中文副标题可用“点端 / 端点”，对外主名保持英文 Dotterm。
- 所有 workspace crate 使用 `dotterm-` 前缀：
  - Apps：`dotterm-core`、`dotterm-cli`、`dotterm-gui`（MCP 实现为共享库 `crates/mcp-server`，无独立可执行文件）
  - Crates：`dotterm-protocol`、`dotterm-ipc`、`dotterm-profile`、`dotterm-profile-store`、`dotterm-session`、`dotterm-secrets`、`dotterm-terminal-model`、`dotterm-terminal-input`、`dotterm-terminal-render`、`dotterm-theme`、`dotterm-ui-kit`、`dotterm-adapter-pty`、`dotterm-adapter-ssh`、`dotterm-adapter-serial`、`dotterm-adapter-telnet`、`dotterm-adapter-wsl`、`dotterm-logging`、`dotterm-core-client`
- Rust extern crate 名相应为 `dotterm_*`（如 `dotterm_protocol`、`dotterm_ipc`、`dotterm_profile`、`dotterm_session`、`dotterm_core_client`）；不使用依赖别名。
- `[workspace.metadata] brand = "Dotterm"` 标记品牌；Cargo 不继承 `package.name`，因此各成员包名分别显式写为 `dotterm-*`。`[workspace.package]` 统一维护 version/edition/rust-version/license/authors/repository/homepage/description/keywords（`authors = ["Dotterm Contributors"]`、`repository/homepage = https://github.com/dotterm/dotterm`）。

## 2. 二进制与安装布局（Windows）

```text
<安装根目录>/
  dotterm-gui.exe          # GUI 主程序；桌面快捷方式指向它
  dotterm-core.exe         # Core daemon；不直接加入 PATH
  bin/
    dotterm.exe            # CLI 入口；唯一加入 PATH 的二进制
```

规则：

- **只把 `bin` 加入 PATH**，避免 GUI/Core 二进制污染命令行。
- 桌面/开始菜单快捷方式指向根目录 `dotterm-gui.exe`。
- 运行数据默认采用**便携数据布局**：安装目录可写时放在 `<安装根目录>/data/{profiles,logs,state,plugins}`（“打开 Profile 文件夹”即打开其中 `profiles/`）；安装目录只读（如 Program Files、只读介质）时自动回退用户数据目录（见 §4）。开发/测试二进制（`target/debug|release` 或共享 target）始终使用用户数据目录，不污染源码或构建目录。
- 打包脚本：`scripts/packaging/package-windows.sh`（默认 release；`--debug` 使用 debug 产物）生成 `dist/Dotterm/` 上述布局，并写入 `.portable` 便携标记；构建产物不入库（`/dist/` 已在 `.gitignore`）。脚本识别 `CARGO_TARGET_DIR` 与 `.cargo/config.toml` 的 `target-dir`（共享 target）。
- 开发环境产物：`target/debug/dotterm.exe`、`target/debug/dotterm-core.exe`、`target/debug/dotterm-gui.exe`（Cargo 包名 `dotterm-cli` 的 `[[bin]]` 名为 `dotterm`；MCP 为 `crates/mcp-server` 共享库，无独立可执行文件）；共享 target 时实际位于配置的 `target-dir` 下同名路径。

## 3. `bin\dotterm.exe` 行为

- 完整 CLI 网关，所有常规命令经共享操作层调用 Core。
- **Core 自动拉起**：普通 CLI 命令发现 Core 未运行时自动启动 `dotterm-core.exe`（detached + 单实例锁 + 等 socket 就绪）；已运行则直连。
- **MCP 例外**：`dotterm mcp` 以 stdio MCP 模式运行，绝不启动 Core；Core 不存在返回 `core_unavailable` 并提示用 GUI 或 CLI 启动。
- `dotterm gui`：按 `current_exe()` 定位 `dotterm-gui(.exe)`（兼容开发 target/debug|release 布局），不依赖当前目录；`DOTTERM_GUI` 可显式覆盖路径。
- 环境变量/路径解析使用 `DOTTERM_*`（`DOTTERM_CORE`、`DOTTERM_SOCKET`、`DOTTERM_DATA_DIR`、`DOTTERM_PORTABLE`、`DOTTERM_STATE_DIR`、`DOTTERM_LOG_DIR`、`DOTTERM_PLUGIN_DIRS`、`DOTTERM_GUI`）；**无旧名兼容分支**。
- GUI 启动同样自动拉起 Core；拉起/连接失败弹窗报错并退出；GUI 不显示/维护 Core 状态。

## 4. 数据目录布局 / 默认路径

### 4.1 统一数据根（`crates/paths`，`dotterm-paths`）

Core / CLI / GUI / MCP Server 共用同一解析模块，禁止在各处硬编码路径：

```text
<data-root>/
  profiles/     # 用户配置 YAML（GUI “打开配置文件夹”打开此目录）
  logs/         # 调试日志与会话日志（sessions/）
  state/        # runtime-state.json（Core 运行状态快照）
  plugins/      # 用户外部插件（一级子目录为插件，含 plugin.yaml）与内置插件私有数据（plugins/<plugin_id>/）
```

`<data-root>` 解析顺序（优先级从高到低）：

1. **`DOTTERM_DATA_DIR`**：显式覆盖整个数据根（支持 `~` / `~/...`；e2e/测试隔离推荐使用）。
2. **便携布局 `<安装根>/data`**：进程是安装版（非 `target/debug|release` 等开发构建）且安装根可写，或安装根存在 `.portable` 标记 / 设置了 `DOTTERM_PORTABLE=1`（显式请求也会对可写的开发构建目录生效；安装根不可写时一律回退用户目录）。`DOTTERM_PORTABLE=0` 强制使用用户目录（优先于标记）。
3. **每用户数据目录**（回退，也是开发/测试二进制默认）：
   - Windows：`%LOCALAPPDATA%\dotterm`（若 `LOCALAPPDATA` 不在当前 `USERPROFILE`/`HOME` 下，例如隔离测试 HOME，则用 `<home>\AppData\Local\dotterm`，保证测试不触碰真实用户目录）；
   - macOS：`~/Library/Application Support/dotterm`；
   - Linux/BSD：`$XDG_DATA_HOME/dotterm`，缺省 `~/.local/share/dotterm`；
   - 无法确定 home 时回退临时目录下 `dotterm`。

**安装根**：`dotterm-gui.exe` / `dotterm-core.exe` 所在目录；若可执行文件位于 `<安装根>/bin/`（`bin/dotterm.exe`）则取其父目录。**开发态检测**：可执行文件位于 `debug`/`release` 目录，或其祖先（≤5 层）包含 `CACHEDIR.TAG`、`.cargo-target*` 或仓库 `target/` 时一律按开发态处理，使用用户数据目录（共享 target 位于仓库外也通过 `CACHEDIR.TAG` 识别）。

**可写判定**：便携判定会在安装根创建并删除临时探针文件；创建失败（Program Files/只读介质/权限受限）即回退用户数据目录。首次运行自动创建 `profiles/`、`logs/`、`state/`、`plugins/` 子目录。

**环境变量**：

| 变量 | 作用 |
| --- | --- |
| `DOTTERM_DATA_DIR` | 覆盖整个数据根（`profiles/logs/state/plugins` 全部随之移动） |
| `DOTTERM_PORTABLE` | `1` 请求便携模式；`0` 强制用户数据目录 |
| `DOTTERM_STATE_DIR` / `--state-dir` | 仅覆盖状态目录（默认 `<data-root>/state`） |
| `DOTTERM_LOG_DIR` | 仅覆盖调试/应用日志目录（优先于 `logging.app.dir` 与默认） |
| `DOTTERM_SOCKET` | IPC socket / 命名管道名（不落盘在数据目录：Windows 为命名管道；Unix 为 `$XDG_RUNTIME_DIR`/`TMPDIR`/`/tmp` 下的 `dotterm-<token>.sock`） |
| `DOTTERM_PLUGIN_DIRS` / `dotterm-core --plugin-dir` | 追加插件目录 |
| `--profile-dir` | 追加 Profile 搜索目录 |

**旧数据迁移**：首次启动（Core 启动，或 CLI 本地命令 `profile import` / `plugin enable|disable`）检查 `<data-root>/.legacy-migration-v1`。若标记不存在且旧目录 `~/.config/dotterm/{profiles,plugins}` 存在，将其中的 YAML、`icons/` 与插件文件**复制**到新数据根；**不覆盖已存在的目标文件、不移动/不删除旧目录**，完成后写标记，之后不再重复。日志不迁移（旧日志保留原处）。用户确认新目录可用后可自行删除 `~/.config/dotterm`。

### 4.2 各数据路径

- IPC socket / named pipe 基名：`dotterm`（仍位于 OS 运行目录/命名管道命名空间，不在数据根内）。
- 默认用户 Profile 目录：`<data-root>/profiles`（便携 `<安装根>/data/profiles`）；项目级：`.dotterm/profiles`；`--profile-dir` 追加。发现顺序：内置 < 用户 < 项目 < 显式额外目录。
- 默认插件目录（docs/10 §6.4.1）：用户 `<data-root>/plugins`；安装/系统 `<install-root>/plugins`（存在时加载）；`dotterm-core --plugin-dir DIR`（可重复）与 `DOTTERM_PLUGIN_DIRS`（平台路径分隔符）追加，优先级：显式目录 → 环境变量 → 用户 → 安装目录（重复 id 取先发现者并报错）。插件启用/授权状态保存在用户 `global.yaml` 的 `plugins.entries`。
- 默认日志：`<data-root>/logs`；会话日志默认 `<data-root>/logs/sessions`；Profile 中相对 `logging.*.dir` 锚定到 `<data-root>`（绝对路径/`~`/变量展开规则不变，见 docs/08 §3）。
- 默认状态目录：`<data-root>/state`（`runtime-state.json`；`--state-dir` / `DOTTERM_STATE_DIR` 可覆盖；`--restore-sessions` 仍为显式开启的恢复动作）。
- keyring 服务名：`dotterm`（**不做旧服务名回退**）。
- GUI 打开配置文件夹与读写插件数据统一使用共享目录解析（`dotterm_paths::profiles_dir()` / `dotterm_paths::plugin_data_dir(id)` → `<data-root>/plugins/<plugin_id>`），保证与 Core 监听目录一致。

## 5. 迁移清单（已完成，零兼容）

- [x] 根 `Cargo.toml`：workspace.package 元信息、workspace 依赖、成员包名
- [x] 所有 crate/app 包名改为 `dotterm-*`，全部 Rust import 改为 `dotterm_*`（无别名）
- [x] 二进制名：`dotterm`、`dotterm-core`、`dotterm-gui`（MCP 实现为 `crates/mcp-server` 共享库，不再有独立 `dotterm-mcp-server` 可执行程序）；脚本/测试/CI/文档同步
- [x] CLI 新增 `dotterm gui`；打包脚本 `scripts/packaging/package-windows.sh`
- [x] 默认数据/配置/状态/日志/socket/keyring 名称改为 dotterm（无旧名兼容）
- [x] 文档/规范/脚本/e2e 更新并复跑通过
