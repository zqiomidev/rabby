# 命名与安装布局（Naming & Packaging）

> 状态：**已执行**（2026-12-23）。产品、crate、二进制、默认路径与文档统一为 **Dotterm / dotterm**；**不做旧名兼容、不保留别名**。

## 1. 品牌与包名

- 产品名：**Dotterm**（CLI 命令 `dotterm`）。
- 中文副标题可用“点端 / 端点”，对外主名保持英文 Dotterm。
- 所有 workspace crate 使用 `dotterm-` 前缀：
  - Apps：`dotterm-core`、`dotterm-cli`、`dotterm-gui`、`dotterm-mcp-server`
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
- 运行数据（profiles、state、logs、socket）放在用户目录，不写入安装目录。
- 打包脚本：`scripts/packaging/package-windows.sh`（默认 release；`--debug` 使用 debug 产物）生成 `dist/Dotterm/` 上述布局；构建产物不入库（`/dist/` 已在 `.gitignore`）。
- 开发环境产物：`target/debug/dotterm.exe`、`target/debug/dotterm-core.exe`、`target/debug/dotterm-gui.exe`、`target/debug/dotterm-mcp-server.exe`（Cargo 包名 `dotterm-cli` 的 `[[bin]]` 名为 `dotterm`）。

## 3. `bin\dotterm.exe` 行为

- 完整 CLI 网关，所有常规命令经共享操作层调用 Core。
- **Core 自动拉起**：普通 CLI 命令发现 Core 未运行时自动启动 `dotterm-core.exe`（detached + 单实例锁 + 等 socket 就绪）；已运行则直连。
- **MCP 例外**：`dotterm mcp` 以 stdio MCP 模式运行，绝不启动 Core；Core 不存在返回 `core_unavailable` 并提示用 GUI 或 CLI 启动。
- `dotterm gui`：按 `current_exe()` 定位 `dotterm-gui(.exe)`（兼容开发 target/debug|release 布局），不依赖当前目录；`DOTTERM_GUI` 可显式覆盖路径。
- 环境变量/路径解析使用 `DOTTERM_*`（`DOTTERM_CORE`、`DOTTERM_SOCKET`、`DOTTERM_STATE_DIR`、`DOTTERM_LOG_DIR`、`DOTTERM_GUI`）；**无旧名兼容分支**。
- GUI 启动同样自动拉起 Core；拉起/连接失败弹窗报错并退出；GUI 不显示/维护 Core 状态（见 `docs/03` §1.2）。

## 4. 默认路径 / 密钥服务

- IPC socket / named pipe 基名：`dotterm`。
- 默认用户 Profile 目录：`~/.config/dotterm/profiles`；项目级：`.dotterm/profiles`。
- 默认插件目录（docs/15 §6.4.1）：用户 `~/.config/dotterm/plugins`（一级子目录为插件，含 `plugin.yaml`）；安装/系统 `<core 可执行文件目录>/plugins`（存在时加载）；`dotterm-core --plugin-dir DIR`（可重复）与 `DOTTERM_PLUGIN_DIRS`（平台路径分隔符）追加，优先级：显式目录 → 环境变量 → 用户 → 安装目录（重复 id 取先发现者并报错）。插件启用/授权状态保存在用户 `global.yaml` 的 `plugins.entries`，不写入安装目录。
- 默认日志：Windows `%LOCALAPPDATA%\dotterm\logs`；macOS `~/Library/Logs/dotterm`；Linux `$XDG_STATE_HOME/dotterm/logs`（缺省 `~/.local/state/dotterm/logs`）。
- keyring 服务名：`dotterm`（**不做旧服务名回退**）。

## 5. 迁移清单（已完成，零兼容）

- [x] 根 `Cargo.toml`：workspace.package 元信息、workspace 依赖、成员包名
- [x] 所有 crate/app 包名改为 `dotterm-*`，全部 Rust import 改为 `dotterm_*`（无别名）
- [x] 二进制名：`dotterm`、`dotterm-core`、`dotterm-gui`、`dotterm-mcp-server`；脚本/测试/CI/文档同步
- [x] CLI 新增 `dotterm gui`；打包脚本 `scripts/packaging/package-windows.sh`
- [x] 默认数据/配置/状态/日志/socket/keyring 名称改为 dotterm（无旧名兼容）
- [x] 文档/规范/脚本/e2e 更新并复跑通过
