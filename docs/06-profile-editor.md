# Profile 编辑器设计

> 范围说明：Profile 仅支持 YAML（唯一格式，不再支持 TOML）。
>
> **当前实现状态（2026-12-25）**：GUI 默认以**同进程独立窗口**提供内置 YAML 编辑器（`apps/gui/src/gpu_app/editor_window.rs`、`editor_view.rs`，复用 `editor_logic.rs` / `editor_support.rs` 与 `gpui-pre` 多窗口），不新增可执行文件/进程，也不使用 WebView 或第三方编辑器框架。入口：顶栏齿轮打开 `global.yaml`、选择器右键“编辑 Profile 文件”、失败卡“编辑 Profile”；同一文件重复打开聚焦已有窗口，窗口内文件菜单切换用户 Profile。配置读写一律经 Core `profile.read` / `profile.save(expected_revision)` / `profile.validate` / `profile.watch`，不直接读写终端模型/PTY，也不直接写用户配置（唯一例外：打开只读 built-in Profile 时按 Core 语义在用户数据目录生成新用户副本）。外部编辑器（`app.editor` / `DOTTERM_EDITOR` / `EDITOR`）保留为可选次级入口。本文档描述当前内置编辑器与历史设计约束；界面规则以 [03-ui-design.md](03-ui-design.md) 与 [04-profile-spec.md](04-profile-spec.md) 为准。

## 1. 定位

Profile 编辑器不是“配置表单”，而是完整的 YAML 源码编辑器：

- 语法高亮。

- 大纲。

- 诊断。

- 补全。

- Hover 文档。

- 格式化。

- 差异与保存冲突。

- 校验结果与连接检查。

底层优先复用 `gpui-kit` Editor，而不是从零实现文本输入、选区、撤销和虚拟滚动。

## 2. 编辑器架构

  ```mermaid
  flowchart LR
      PICKER[选择器右键 / 顶栏齿轮 / 失败卡] --> WIN[EditorWindow（独立 GPUI 窗口）]
      WIN --> IPC[独立 IpcClient，source=gui]
      IPC --> CORE[Core: profile.read/save/validate/watch]
      CORE --> DOC[ProfileDocument]
      DOC --> WIN
      WIN --> EDITOR[gpui-base EditorState]
      EDITOR --> TEXT[Text + Rope]
      TEXT --> TOKEN[editor_logic YAML tokenizer]
      TOKEN --> HIGHLIGHT[Highlight / Fold]
      TEXT --> PARSE[Serde Parse / editor_logic]
      PARSE --> OUTLINE[Outline]
      PARSE --> DIAG[本地诊断 + Core 诊断]
      PARSE --> COMPLETE[Completion Provider]
      PARSE --> HOVER[Hover Provider]
      WIN --> SAVE[Core profile.save]
```

### 2.1 多窗口与进程边界

- 编辑器窗口是 `dotterm-gui` 内的独立顶层 GPUI 窗口（`App::open_window`），与主终端窗口共享同一个事件循环/GPU 设备/主题与字体设置，不启动额外进程。
- 每个编辑器窗口持有独立的 `IpcClient`（无自动拉起 Core，`source` 固定为 `gui`，由适配层决定），连接/重连、请求与事件彼此隔离；打开窗口时发送 `profile.read`、`profile.list`、`profile.watch`，断线重连后自动重同步。
- 一个文件（Profile id）最多一个编辑器窗口：重复打开只聚焦并激活已有窗口；不同文件可在多个窗口并行打开；窗口内文件下拉仅列出 `<data-root>/profiles` 下直接存在的 `.yaml`/`.yml`（`dotterm_paths::profiles_dir()`，不硬编码旧 `~/.config` 路径），内容仍经 Core 读取，不直接读文件。
- 主窗口关闭时：存在未保存（或保存中）的编辑器窗口则激活该窗口并阻止主窗口退出；否则干净编辑器随主窗口一起关闭。编辑器窗口自身的关闭走 `on_window_should_close`：加载中/干净直接关闭，脏缓冲弹出确认，保存中禁止关闭。
- 主题/字体/语言设置在 `global.yaml` 热更新时推送到全部编辑器窗口（`push_editor_appearance`），不重建窗口。

### 2.2 默认打开行为

- 顶栏齿轮：打开 `global.yaml` 的内置编辑器窗口（用户 `global.yaml` 不存在时先物化用户副本到 `<data-root>/profiles/global.yaml`）。
- 选择器右键“编辑 Profile 文件”：打开该 Profile 的用户 YAML 编辑器窗口；若 Core 返回 `builtin://`（只读内置 Profile），先在用户数据目录以 `create_new` 创建 `<id>.yaml` 用户副本（不覆盖已有文件、绝不写 built-in 文件），随后重试 `profile.read` 直到 Core watcher 加载用户文件；重试耗尽或 `auto://` 等自动 Profile 时显示只读横幅并禁用保存。
- 窗口内文件下拉：浏览并切换用户 Profile；右键菜单编辑 Profile 的外部编辑器入口在配置了 `app.editor` / `DOTTERM_EDITOR` / `EDITOR` 时可用。
- 新建 Profile 不提供内置草稿编辑器：通过“打开文件夹”后新建/复制 `<id>.yaml`、外部编辑器或 CLI 模板完成，由 Core watcher 自动发现。

## 3. 文档状态

Core 返回 `ProfileDocument`（`id`、`path`、`format`、`content`、`revision`、`icon_svg`）。编辑器窗口保留以下运行态：

  ```text
  EditorWindow
  - profile_id / path
  - revision          # 已读取/保存的 Core revision
  - baseline          # 与 revision 对应的原文（保存/冲突/三路合并基线）
  - dirty             # 当前 buffer != baseline
  - loading / materializing / read_only
  - diagnostics_local[] / diagnostics_core[] / diagnostics[]
  - outline[] / secret_refs[]
  - save_state: Saved | Unsaved | Saving | Conflict | Error(message)
  - overwrite_armed / confirm / notice / file_menu_open / profile_files[]
  ```

GUI 持有可编辑副本，但 Core 的 Registry 是已保存配置的权威来源；任何保存必须携带 `expected_revision` 并等待 Core 确认。

## 4. 语法高亮

### 4.1 语言与文件识别

- 唯一格式为 YAML；Core 只为 `.yaml`/`.yml` 用户 Profile 提供读取/保存，旧 `.toml` 不再加载。

- 编辑器文件下拉只列出 `<data-root>/profiles` 下直接的 `.yaml`/`.yml` 文件（跳过隐藏文件与其他扩展名）；实际内容由 Core `profile.read` 返回。

### 4.2 语法高亮

当前实现由 `editor_logic::tokenize` / `token_runs` 做保守 YAML 词法扫描（键、字符串、数字/布尔、注释、标点、`secret://` 引用与语法错误降级），`editor_support::ProfileHighlighter` 实现 `InputHighlighter` 并提供折叠范围（`editor_logic::fold_ranges`）；`configure_editor_languages` 注册 YAML 缩进规则。要求：

- 正确覆盖 YAML 锚点、多行字符串、注释与错误语法降级。

- 大文件/异常语法不得阻塞输入；高亮在大文件下按范围取 run。

### 4.3 语义 Token

编辑器颜色不直接写死，映射到主题 Token：

| 语法 | Token |
| --- | --- |
| key | `syntax.key` |
| string | `syntax.string` |
| number / bool | `syntax.number` |
| comment | `syntax.comment` |
| punctuation | `syntax.punctuation` |
| invalid | `syntax.invalid` |
| secret reference | `syntax.secret` |

## 5. 大纲

YAML 是配置树，不需要 LSP 符号系统。大纲直接由解析树生成：

  ```text
  root
  ├─ schema_version
  ├─ connection
  │  ├─ type
  │  ├─ host
  │  └─ port
  ├─ terminal
  │  ├─ cwd
  │  └─ env
  ├─ quick_commands
  └─ mcp
  ```

大纲节点字段：

- `label`

- `value_preview`

- `pointer`

- `line`

- `kind: map | list | scalar`

- `children`

交互：

- 点击节点跳转到对应行/列并聚焦编辑器。

- 当前光标所在行的节点高亮；可用头部“大纲”按钮或 `Ctrl+Shift+O` 显示/隐藏面板。

- 编辑器本身支持折叠（`editor_logic::fold_ranges` 提供给 `ProfileHighlighter`）。

- 大纲面板底部列出当前文档的 `secret://` 引用（仅显示 URI 与命名空间，不读取明文），可确认清除。

## 6. 诊断

### 6.1 三类诊断

1. **语法诊断**：YAML parser 错误。

1. **Schema 诊断**：类型、必填、枚举、范围。

1. **语义诊断**：继承、引用、能力冲突。

### 6.2 显示位置

- 编辑器行号旁显示错误/警告图标与对应文本范围装饰。

- Problems 面板按行展示消息、位置（`L行:列`）与诊断 code，点击跳转；面板由头部“诊断”按钮或 `Ctrl+Shift+M` 切换（仅有诊断时展开），窄窗口（<1120px）改为底部 150px 面板；头部显示“诊断 N”计数。

- 诊断分两类合并：本地诊断（`editor_logic::local_diagnostics`：YAML 语法错误、重复 `quick_commands[].id` 警告）即时生效；Core 诊断（`profile.validate` / `profile.watch` 的 `ProfileDiagnostics`）在加载、保存与外部磁盘变更后刷新。本地存在语法错误时不合并上一保存版本的 Core 诊断，避免陈旧行号误导；脏缓冲区的 Core 诊断按基线版本引用，保存后重新校验。

- 本地存在语法错误时阻止保存（头部显示错误状态并给出紧凑错误提示）。

### 6.3 校验时机

- 本地语法高亮/大纲/诊断：每次编辑后即时计算（纯内存，不阻塞 IPC）。

- Core 校验：编辑器加载完成、保存成功、冲突合并/重载后调用 `profile.validate`，并监听 Core `ProfileDiagnostics`/`ProfileChanged` 事件；编辑期间不把全文逐键发往 Core。

- 保存时 Core 做完整 Schema/语义校验并以乐观锁原子写盘；能力检查/连接失败仍由会话层（连接打开）处理。

### 6.4 Core 诊断字段映射

- Core 1-based 行列转换为编辑器 0-based；`DiagnosticView` 提供 `location_label`、`is_error` 与 code；内部合并去重按 `(source, code, line, column)` 等稳定字段进行（详见 `editor_logic::merge_diagnostics` 测试）。

## 7. 补全

补全来源（`editor_logic::completion_entries` + `ProfileCompletionProvider`）：

- Profile Schema 字段名（按当前 YAML 路径上下文过滤）。

- 枚举值：`connection.type`、认证 `method`、Shell `preset`、`theme`、`cursor_shape`、`line_ending`、`bell`、`mouse_reporting`、`density`、`transports`、布尔字段等。

- 已知 Profile ID（`extends` 值）、主题 ID（`theme` 值）、当前文档快速命令 ID。

- `quick_commands[].id` 候选来自当前文档已有命令 ID。

- 注释内不补全；按已输入前缀过滤，`Ctrl+Space` 显式触发。

补全由 `ProfileCompletionProvider` 提供，触发/展示由 `gpui-base` 编辑器管理；`KnownIds` 来自 Core `profile.list` 与当前文档解析结果。

## 8. Hover 文档

每个 Schema 字段可以带：

- 说明。

- 默认值。

- 示例。

- 是否必填。

- 废弃标记。

Hover 由 `editor_logic::hover_markdown` 的字段文档注册表提供（字段说明、默认值、示例；支持 i18n `editor.doc.<field>`，中文静态文档为回退），`ProfileHoverProvider` 接入 `gpui-base` LSP hover；不在 Core 中硬编码 UI 文本。

## 9. 格式化

- YAML：保留注释，统一缩进为 2 空格；保守格式化，不重排用户有意义的顺序，块标量内容原样保留（`editor_logic::format_document`）。

- 本地存在语法错误时拒绝格式化并提示（避免破坏文档）。

- 入口：编辑器文件菜单“格式化文档”或 `Ctrl+Shift+F`；格式化后标记未保存并刷新大纲/诊断，不自动保存。

- 不自动重排用户有意义的顺序。

## 10. 保存与冲突

### 10.1 保存

`Ctrl+S`（或头部“保存”）：

1. 编辑器做本地语法检查（语法错误阻止保存并提示）。

1. 调用 Core `profile.save(id, expected_revision, content)`。

1. Core 校验并原子写入原文（保留注释与格式），revision 递增。

1. 返回新 revision；编辑器更新 baseline/保存状态并重新请求 `profile.validate`/`profile.list`。

1. 保存成功后不弹冗余 toast（头部状态点+短词表达“已保存”）；错误/冲突/语法阻止保留必要提示。

### 10.2 冲突

外部磁盘已变化（Core `ProfileChanged` revision 与编辑器持有的 revision 不一致）：

- 干净缓冲区：自动经 `profile.read` 重载最新磁盘内容（不提示、不覆盖，保留注释）。

- 脏缓冲区：不静默覆盖，进入冲突状态并显示横幅：**重新加载**（放弃本地改动载入磁盘版本）、**合并**（以编辑器 baseline、本地缓冲、磁盘版本做三方合并 `three_way_merge`，有冲突行时给警告提示并保持 dirty 供用户继续处理）、**覆盖磁盘**（需二次确认后以最新磁盘 revision 写入本地缓冲区）。

- 保存返回 `revision_conflict` 时同样进入冲突状态。

- 保存进行中若 buffer 又有新编辑，保存完成后按新内容重新计算 dirty 并在关闭/切换确认中再次询问，避免丢失编辑。

### 10.3 保存并连接

`Ctrl+Enter`（或头部“保存并连接”，仅 `kind: terminal` 可编辑 Profile 显示）：

1. 走同一保存流程；保存失败/被阻止时不打开会话。

1. Core 确认保存且 buffer 无更新编辑后，通过主窗口 `open_session_for_profile`（Core `session.open`）打开/聚焦该 Profile 会话，并关闭编辑器（若该窗口因关闭/切换确认触发则按确认动作继续）；主窗口终端保持不被阻塞。

### 10.4 保存状态

编辑器头部用状态点 + 短词表达：`已保存`、`未保存`、`保存中`、`冲突`、`错误`、`只读`、`加载中/生成中`；完整原因放 tooltip/只读横幅。

### 10.5 快捷操作汇总（仅编辑器窗口聚焦）

`Ctrl+S` 保存、`Ctrl+Enter` 保存并连接、`Ctrl+Shift+F` 格式化、`Ctrl+Space` 补全、`Ctrl+Shift+M` 诊断面板、`Ctrl+Shift+O` 大纲、`Esc` 关闭确认/文件菜单。快捷键只出现在 tooltip/菜单/文档，不在界面文本中显示快捷键串。

## 11. 密钥编辑

- 密码/token 字段只接受 `secret://` 引用；编辑器只列出引用并可确认清除（`editor_logic::secret_refs` / `clear_secret_ref`），绝不解析、读取或显示密钥明文。

- 清除引用将对应值置为空字符串（保留缩进与引号语义），标记未保存，由用户保存后生效。

- 秘密写入通过独立 CLI 或受控输入框完成，不把秘密放进编辑器内容；日志/错误/MCP 响应不得包含秘密。

## 12. 编辑器布局

- 独立窗口默认 1180 × 760（最小 720 × 480），原生 OS 标题栏 `Dotterm — <文件名>`。

- 头部 48px：文件名下拉（文件切换/格式化/可选外部编辑器）+ 保存状态 + 右侧“大纲”“诊断 N”“保存/保存并连接”。

- 默认：Editor；点击“大纲”展开左侧 252px 面板（大纲节点点击跳转，底部显示 `secret://` 引用；点击外部/关闭前不自动展开）；Problems 面板默认收起，有诊断时点击“诊断”或 `Ctrl+Shift+M` 展开为右侧 280px（窄窗口 <1120px 改为底部 150px，点击条目跳转）。

- 未保存关闭/切换确认：轻量居中卡片（420 × 176：取消 / 不保存 / 保存），点击遮罩或 `Esc` 取消。

- Toast：紧凑自动消失 toast（右下角，34px 高、最大 340px；错误保留到手动关闭/替换），文案来自 i18n。

- 不保存额外面板宽度到 `global.yaml`（遵守 P1，避免新增 workspace 配置字段）。

## 13. 性能

- Profile 通常很小，但要支持 10k 行异常文件。

- 编辑期使用本地副本；高亮/大纲/诊断/格式化均在本地内存执行，禁止每次按键把全文通过 IPC 发往 Core。

- 保存时才发送完整内容；`profile.read`/`profile.validate` 仅在加载、保存、冲突与外部 watcher 事件时发起。

- 每个编辑器窗口有独立 IPC 连接与事件接收任务，窗口关闭后任务退出；多窗口共享同一进程与 GUI 基础资源，内存随窗口数量线性增长但不增加进程/GPU 初始化开销。

## 14. 验收标准

1. YAML 能正确高亮、折叠、格式化（保留注释、2 空格缩进）。

1. 错误能定位到精确行列（本地语法 + Core 语义/诊断）；本地语法错误阻止保存并隐藏陈旧 Core 诊断。

1. 大纲与配置树一致，secret 引用只列出不解析明文。

1. 补全不越界、不建议非法字段。

1. 保存冲突不会覆盖磁盘内容（重新加载/合并/覆盖确认）；外部磁盘变更经 Core watcher 自动同步，脏缓冲不静默丢失。

1. 打开只读 built-in Profile 只生成用户副本，绝不写内置文件；`auto://` 保持只读提示。

1. Windows 上中文 IME 组合输入正常（独立窗口使用原生标题栏与系统 IME 定位）。

1. 未保存关闭/切换确认可用（取消/不保存/保存），保存中不允许关闭；主窗口有未保存编辑器时不能直接退出。

1. 多窗口（同一文件聚焦已有窗口、不同文件并行）、主题/字体热更新、DPI/多显示器移动正常。

1. 1000 行 Profile 输入延迟低于 16ms（纯本地编辑，无逐键 IPC）。
