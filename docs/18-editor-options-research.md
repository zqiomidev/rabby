# 外部/独立编辑器选型调研

> 调研日期：2026-12-25。用户问题：“编辑器能不能外置？或者是一个单独的文件？例如一个轻量级的带语法的编辑器，直接用开源项目的？也支持配置编辑器”。
>
> 说明：另一并行任务负责“外部编辑器命令配置 + 打开 Profile/Global”的最小实现；本文只做方案比较、边界与推荐，不修改 GUI 代码。关联文档：[03-ui-design.md](03-ui-design.md)（GUI 硬性原则）、[06-profile-editor.md](06-profile-editor.md)、[10-library-selection.md](10-library-selection.md)、[14-naming-and-packaging.md](14-naming-and-packaging.md)。
>
> **后续实现状态（2026-12-25）**：最终采用“同进程独立窗口 + 复用 `gpui-base`/`editor_logic`/`editor_support`”的内置编辑器方案（同一 `dotterm-gui` 进程多窗口，不新增 exe/WebView；见 [06-profile-editor.md](06-profile-editor.md) 与 [03-ui-design.md](03-ui-design.md) §7），`app.editor` 外部编辑器作为可选次级入口保留。本文保留调研过程与方案对比。

## 1. 结论摘要

1. **短期推荐方案 A**：配置化外部编辑器（`$DOTTERM_EDITOR`/`$VISUAL`/`$EDITOR` 或 `global.yaml` 配置命令，平台默认回退）+ GUI 入口“用外部编辑器打开 / 打开 Profile 文件夹” + CLI `profile validate` 兜底。成本最低、跨平台、零体积增长，直接满足“外置 + 配置编辑器”。
2. **不建议引入新编辑器技术栈（方案 B 的 WebView/CodeMirror/Monaco/Scintilla/Notepad++/Lite XL）**：会新增 WebView 运行时/C++/JS 依赖或额外分发、跨平台与 IME/高 DPI/主题/i18n 集成成本高，并与现有 `editor_logic` 形成两套编辑器逻辑；Notepad++/Zed 等更适合作为方案 A 的“外部编辑器”选项，而不是内置组件。
3. **如果用户坚持“单独一个轻量编辑器文件/窗口”，中期推荐方案 C（复用现有 GPUI 编辑器）**：优先做成 `dotterm-gui --editor <path|profile>` 独立窗口或独立 `dotterm-editor` 入口，复用 `editor_logic`/`editor_support`/`editor_view`/主题/i18n/Core IPC；不新增 UI 技术栈，需中等重构与安装布局决策。
4. **GUI 内置 Profile 编辑器必须保留**（AGENTS §3 / docs/03 硬性原则）：外置编辑器是额加入口，不能替代内置编辑器；用户可在设置中选择“默认用内置/外部编辑器打开”。

## 2. 现状（代码核对）

- 内置编辑器基于 `gpui-kit::base::input::Editor`（gpui-base），支持 YAML 高亮/行号/折叠/大纲/诊断/补全/Hover/格式化/secret 引用/保存冲突/保存并连接（`docs/06-profile-editor.md`、`docs/03-ui-design.md` §7）。
- 可复用资产：
  - `apps/gui/src/editor_logic.rs`（约 2.4k 行，**纯逻辑、无 GPUI 依赖**）：YAML tokenizer、outline、fold、括号匹配、缩进、补全/Hover 文档、格式化、本地诊断映射/合并、secret 引用清理、三路合并（冲突）、Profile 模板。
  - `apps/gui/src/editor_support.rs`（约 285 行，GPUI 绑定）：高亮 resolver、completion/hover provider（`lsp-types`）、诊断配色/语言配置。
  - `apps/gui/src/gpu_app/editor_view.rs`（约 713 行，`impl GuiApp`）：编辑器头部/大纲/诊断面板/保存按钮/冲突提示渲染；依赖 `GuiApp` 的 `editor_state`、`theme`、`ipc`、主窗口交互状态。
  - `apps/gui/src/profile_parse.rs`（约 310 行）：从 YAML 提取展示元数据（名称/连接/主题/快捷命令等），不替代 Core 校验。
- 保存/校验路径：GUI 经 Core `profile.show`/`profile.save`（乐观锁 `expected_revision`，冲突返回 `revision_conflict`）/`profile.validate`；Core watcher 通过 `profile.changed` 事件驱动 GUI 热更新（`gpu_app.rs` 中有外部变更重载逻辑）。
- 目前没有外部编辑器命令/配置字段；`crates/profile/src/model.rs` 的 `WorkspaceConfig` 使用 `#[serde(deny_unknown_fields)]`，新增配置字段必须同步修改 Profile 模型、Schema/校验、`docs/04-profile-spec.md`（否则会被判为未知字段诊断 error），并有 `global` 默认值。
- GUI 为单窗口 `GuiApp`（`gpu_app.rs` 约 4.6k 行，`lib.rs` 导出 `editor_logic` 等模块；`gpu` feature 包含 `editor_support`/`gpu_app`）。`dotterm-gui` 二进制已经约 20 MB（GPUI/wgpu/resvg 栈）。

## 3. 方案对比

### 方案 A：系统外部编辑器 / 可配置命令（推荐短期）

**形态**

- `global.yaml` 增加可配置命令（示例命名，以另一实现的最终字段为准）：如 `workspace.external_editor` / `editor.command`，支持 argv 数组（更安全）或命令模板字符串；占位符 `{file}`、`{line}`、`{column}`（可选）。
- 解析优先级建议：`global` 显式配置 > 环境变量 `DOTTERM_EDITOR` > `$VISUAL` > `$EDITOR` > 平台默认（Windows：`notepad.exe` 或明确提示配置；macOS：`open -e`/`open -t`；Linux：`xdg-open`/`$EDITOR`）。GUI 需展示“当前编辑器”与命令校验错误。
- GUI 入口（极简，避免增加控件堆叠）：Profile 侧栏右键菜单/编辑器头部更多菜单中的“用外部编辑器打开”“打开 Profile 文件夹”；Global Profile 同样可外部打开；“打开文件夹”使用系统文件管理器或配置编辑器的目录参数。
- 打开方式：**打开磁盘上的 YAML 文件路径**（而不是临时副本），这样外部保存后 Core watcher 能触发 `profile.changed`；对尚未落盘的新建草稿/内置模板，先走内置保存或提示先保存到用户 Profile 目录；`global.yaml` 可能尚不存在，首建时从内置 global 生成（已有 CLI `plugin enable` 逻辑可参考）。
- CLI 对等（可选，与另一实现对齐）：`dotterm profile edit <id>`（本地启动同一解析逻辑的外部编辑器）与 `dotterm profile validate <id>`；开启外部编辑器后提示“保存后运行 validate 或查看 GUI 诊断”。

**优点**

- 实现成本低、可立即交付；跨平台依赖用户已有工具（VS Code、Zed、Notepad++、Neovim、Helix、Sublime 等）；不在 Dotterm 内新增 WebView/C++/JS 运行时，不增加二进制体积与渲染/IME/DPI 负担。
- 生态成熟：用户在外部编辑器里自带 Git diff、LSP、YAML Schema（可引导 `yaml-language-server` + `# yaml-language-server: $schema=...`）、多标签/分屏/快捷键；Zed/VSCode 等对 YAML 语法与缩进体验优于自研轻量编辑器。
- 安全边界简单：Dotterm 只负责启动进程与传文件路径；Profile 磁盘上仅含 `secret://` 引用（无明文密钥）；无需把 keychain/Token 交给编辑器。
- CLI/MCP 现有能力可闭环：`profile.validate` / `profile.save` 乐观锁 / Core watcher 热更新 / 诊断已有。

**缺点与风险**

- **诊断体验不如内置**：外部编辑器保存前看不到 Core 的 Schema/语义诊断（核心校验在 Core；当前没有独立 LSP 服务）；需保存后通过 GUI 诊断面板或 `dotterm profile validate` 查看；可后续提供 `dotterm lsp` 子命令（复用 `dotterm-profile` 诊断）作为增强，但非本轮必须。
- **保存冲突与并发**：外部编辑器直接写盘，绕过 `profile.save` 的 `expected_revision`；若同时 GUI 内置编辑器有未保存修改，需由 Core `profile.changed` 版本/revision 变化触发的三路合并/冲突提示（`editor_logic::three_way_merge` 已具备）来处理；外部直接写坏 YAML 时 Core 保留错误诊断与旧有效内容，需在 UI 清晰提示。
- **命令配置的安全/健壮性**：不要通过 shell 解释用户字符串（使用 argv 拆分/占位符替换，避免命令注入与 Windows 引号转义问题）；可执行不存在、参数缺失、路径含空格/中文要有可读错误；不记录完整命令行到日志（可能含路径以外的敏感参数）；配置来自用户自己的 global.yaml，风险与 `$EDITOR` 同属本地信任边界。
- **`global.yaml` 手改风险**：外部修改后若 YAML 非法，Core 报诊断，`profile list` 等可能受影响；应保持“保存前可校验”的提示与“恢复/打开内置编辑器”的退路。
- 不能替代内置编辑器（验收/硬性原则）。

### 方案 B：单独打包/进程的轻量开源编辑器（不推荐本轮引入）

| 选项 | 许可/形态 | 集成与体积 | 评价 |
| --- | --- | --- | --- |
| **CodeMirror 6** + WebView（WebView2/WKWebView/WebKitGTK） | MIT；模块化 JS/TS | JS 资源约数百 KB 级（核心+yaml+主题，未压缩/压缩因组合而异）；需 WebView 运行时与宿主窗口；GPUI 无内嵌 WebView，需引入 `wry`/`tao` 独立窗口或原生子窗口，主题/IME/DPI/焦点/无障碍/单实例均需打通；JS↔Rust IPC、CSP、资源离线加载、i18n 同步 | 功能与体验不错、跨平台 Web 生态成熟；但引入第二套 UI 栈、第二套编辑状态与安全面（WebView 导航/CSP/JS 注入），对“只编辑 YAML Profile”偏重；不建议作为本轮内置。 |
| **Monaco Editor** + WebView | MIT；VS Code 编辑器内核 | 数 MB 级 JS + worker，内存/启动开销明显高于 CodeMirror；需同样 WebView 集成 | 功能最强（LSP/诊断/补全）但体积与资源开销不适合“轻量 Dotterm”；不推荐。 |
| **Scintilla**（原生控件） | 宽松许可（Scintilla License）；C++ Win32 控件（GTK 版另有） | Windows 需 HWND 子窗口嵌入/消息循环/IME/DPI/主题适配；macOS/Linux 无统一原生控件；需 C++ 构建或预编译二进制分发 | 仅 Windows 可行；违背跨平台与精简构建；YAML 诊断/补全仍需自研；不推荐。 |
| **Notepad++** | GPLv3；Windows 原生 | 不是可嵌入库；只能作为外部程序（=方案 A 选项） | 不作为内置；可推荐给 Windows 用户外部使用，但 GPL 不影响仅调用外部程序。 |
| **Lite XL** | MIT；C + SDL2 + Lua；单文件 ~MB 级 | 独立应用、不可嵌入；需额外分发与更新；无 Dotterm 诊断/保存协议/secret 引用提示 | 可作为方案 A 的外部编辑器推荐项；不值得内置。 |
| **Zed / VSCode / Neovim / Helix** | 各自许可（Zed GPLv3、VSCode 产物许可、Neovim/Helix 宽松/Apache 等，若仅作为外部程序调用则不涉及再分发） | 外部程序，非嵌入 | 方案 A 的最佳实际选择；不建议嵌入。 |

共同结论：方案 B 会带来**新运行时/新语言栈/新安全面 + 双编辑器逻辑漂移 + 分发包变大**；而现有 `editor_logic` 已覆盖 YAML 高亮/大纲/补全/Hover/诊断/格式化/冲突合并，重新引入 JS 编辑器无法复用这些资产。若必须“开源轻量编辑器”，更合适的是把它作为外部程序（方案 A），而不是内置组件。

### 方案 C：把现有 GPUI YAML 编辑器抽成独立窗口/可执行（推荐中期可选）

**形态**

- 变体 C1：`dotterm-gui --editor <profile-id|path>`（或 `dotterm editor <profile>`）在独立窗口/进程中只显示现有 Profile 编辑器（头部/大纲/诊断/保存），复用同一 exe（**不增加二进制体积**）；需处理单实例/多窗口（GPUI 支持多窗口，但需从 `GuiApp` 单窗口状态中解耦编辑器视图与状态）。
- 变体 C2：新增 `dotterm-editor.exe` 独立 bin（或 workspace crate `dotterm-profile-editor` 供 GUI 与独立 bin 共用）：包含 `editor_logic` + `editor_support` + 编辑器视图 + 主题/i18n + 与 Core IPC（`profile.show/save/validate`、`profile.changed`）。因为 GPUI/wgpu/theme 仍在依赖图里，独立可执行预计与 GUI 同量级（**约 15–20 MB 量级**，需实际构建测量；共享同一 target 不共享运行时文件）；安装布局需要多一个入口或统一通过 `dotterm-gui --editor` 复用。
- 数据/保存：继续经 Core（不直接写 Profile 文件，保持“Core 唯一事实来源”与乐观锁/诊断/secret 边界）；离线只读打开任意非 Profile YAML 可作为后续扩展（需明确不走 Profile 校验/secret 逻辑）。

**实现成本评估**

- `editor_logic.rs` 已经是无 GPUI 的纯逻辑，可直接复用；`profile_parse.rs` 仅依赖 protocol/ui-kit/serde_yaml。
- 主要成本在 `editor_view.rs` / `editor_support.rs` 与 `GuiApp` 耦合：`impl GuiApp` 中约 713 行视图依赖 `GuiApp` 的 editor 状态、theme、IPC 客户端、保存/连接动作、i18n 与窗口上下文。需要抽出一个 `ProfileEditorState`/`ProfileEditorView`（或轻量 `EditorApp` 根实体），由主 GUI 与独立窗口共用；同时处理 `profile.changed` 重载、冲突合并、大纲/诊断面板、快捷键（Ctrl+S/Ctrl+Enter/Ctrl+Shift+F）、主题热更新。
- 还要新增 bin/CLI 参数、发现 Core 的连接/拉起策略（编辑器模式是否允许自动拉起 Core？应与普通 GUI 一致或沿用 `ClientOptions`；不能绕过 Core 直读写 Profile）、安装布局与测试（至少单元测试 + `--no-default-features` + 构建；实机 e2e 由桌面独占 Agent 后续补）。
- 不引入 WebView/C++/JS 新栈；体积仅增量在“独立 bin”变体，C1 无增量。

**评价**

- 满足“单独窗口编辑 Profile + 复用现有体验/诊断/主题/中文/secret 引用/保存冲突”，与 Dotterm 薄 GUI、Core 事实来源一致；但属于中等重构，不建议与方案 A 同时在本轮强行完成。
- 若用户想要“一个很轻的编辑器文件”且不愿依赖已安装的 VSCode/Zed，C2 是比 WebView/Scintilla 更一致的方向，但需要接受 GPUI 栈带来的约 15–20 MB 体积与单独维护窗口入口；若坚持要更小体积，可考虑把“编辑器模式”作为 `dotterm-gui --editor`（C1）而不是新二进制。

## 4. 推荐路线

1. **立即（本轮，另一 Agent 实现）**：方案 A 最小闭环——`global.yaml` 可配置编辑器命令（含平台/环境变量回退与校验错误），GUI 提供“用外部编辑器打开 Profile”“用外部编辑器打开 Global”“打开 Profile 文件夹”（放右键/更多菜单，符合简洁原则，不新增常驻控件/小字）；保存后依赖 Core watcher/`profile.changed` 刷新，配合 `profile.validate` 诊断；**保留**内置编辑器，可在设置中选默认打开方式。
2. **短期增强（可选）**：`dotterm profile edit [id]` CLI 对等入口（本地打开外部编辑器，不启动 Core 或复用普通 CLI 自动拉起语义需明确）；GUI 显示“编辑器命令无效/未找到”的结构化错误；`global.yaml` 字段加入 docs/04 与 Schema，`WorkspaceConfig` 的 `deny_unknown_fields` 同步更新并添加校验/归一化/测试。
3. **中期可选（方案 C1）**：如果用户需要独立轻量编辑器窗口，做 `dotterm-gui --editor <profile|path>` 单 exe 复用窗口（先重构出可复用 `ProfileEditorView`），不新增技术栈；C2 独立 exe 仅在明确有“单独文件分发”需求时再评估并实测体积/打包。
4. **不推荐/不做**：将 WebView + CodeMirror/Monaco 作为内置编辑器、嵌入 Scintilla/Notepad++、把内置编辑器从 GUI 移除（违反 AGENTS §3/验收）；不建议自研 LSP 服务作为本轮前置（可在有外部编辑器需求后以 `dotterm lsp` 子命令增量提供，复用 `dotterm-profile` 诊断与 `editor_logic` 文档数据）。

## 5. 外部编辑器体验与安全清单（供实现参考）

- 配置：优先 argv 数组（如 `["code", "--goto", "{file}:{line}"]`），字符串形式按明确规则分词，禁止 shell 展开；占位符缺失时追加路径参数；Windows 避免 `cmd /C` 拼接用户路径。
- 选择外部编辑器推荐（按平台/场景）：Windows：VS Code (`code -g {file}:{line}`)、Notepad++ (`notepad++ -n{line} {file}`)、Zed、`notepad.exe` 回退；macOS：VS Code/Zed/`open -t`；Linux：VSCode/Zed/`$EDITOR`（nvim/helix/micro）。文档可列常用命令。
- 打开目标：用户 Profile 目录下的 `*.yaml` 与用户 `global.yaml`；不要打开内置只读 global 源文件（用户全局不存在时按现有逻辑生成用户副本），不要打开 keychain/secret 数据。
- 错误处理：命令不存在/非零退出/超时（编辑器通常常驻，GUI 不要等待退出阻塞 UI；用 detached spawn 或短等待提示）；日志只记录编辑器标识/错误类别，不记录可能敏感的完整参数；错误用现有错误码风格（如 `editor_not_found`/`editor_failed`）并 i18n。
- 诊断闭环：外部保存后 Core watcher 更新 → GUI 诊断刷新；CLI `profile validate <id>` 输出结构化诊断；若文件 YAML 非法，Core 保留旧 revision/有效状态并提示，GUI 提供“用内置编辑器打开”修复路径。
- 与内置编辑器互斥/合并：同一 Profile 在外部编辑器保存时若内置编辑器有 dirty 状态，用 revision 检测并提示冲突/三路合并（`editor_logic::three_way_merge`）；不要静默覆盖用户修改。
