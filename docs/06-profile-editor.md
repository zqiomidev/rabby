# Profile 编辑器设计

> 范围说明：Profile 仅支持 YAML（唯一格式，不再支持 TOML）。
>
> **当前实现状态（已变更）**：GUI 已移除内置 Profile 编辑器界面（编辑器 surface、YAML 高亮/大纲/诊断/补全/Hover/格式化/保存冲突 UI 均不再内置）。Profile 与 `global.yaml` 改用外部编辑器打开（选择器右键“用外部编辑器打开配置文件”、底部“打开配置文件夹”、顶栏齿轮打开 `global.yaml`；`app.editor` 可配置编辑器命令），保存后由 Core watcher 校验并热加载。
>
> **配置管理 UI（替代内置编辑器）**：设置页「配置和连接」提供结构化配置管理，不再编辑 YAML 源码：
>
> - 列表页（`apps/gui/src/gpu_app/connections.rs` → `render_connections_page`）：顶部标题/筛选（名称、描述、类型、id）与蓝色「+ 新建」；按「未分组/标签分组」「PC / 从 ~/.ssh/config 导入 / WSL / 串口设备」「内置」分组；行内展示图标、名称、连接描述（`user@host:port` / `COM3` / shell / 发行版）、类型徽标（SSH / 串口 / Telnet）与 hover 操作（启动、编辑、复制、删除）。内置与自动检测项只读，仅可启动/复制为自定义配置；删除带轻量确认。
> - 新建/编辑弹窗（`render_connections_modals`，同为 `connections.rs`）：左侧通用字段（标识、名称、标签分组、语义图标预览、颜色），右侧按连接类型映射实际 Profile YAML schema 字段（SSH / 串口 / 本地 Shell / WSL / Telnet）。表单字段与补丁逻辑在纯模块 `apps/gui/src/config_file_edit.rs`，可脱离 GPU 单测。
> - Core 交互：新建 = `profile.create`（模板 `profile_templates::new_connection_template` + 字段补丁）；编辑 = `profile.read` + 保留注释的字段补丁 + `profile.save(expected_revision)`；复制 = `profile.read` → 保留注释替换顶层 `id`（并追加名称副本）→ `profile.create`；删除 = `profile.delete`；保存后 `profile.list` / `profile.validate` 刷新并做轻量诊断提示。GUI 不直接读写 Profile 文件，秘密字段只接受 `secret://` 引用并只显示引用状态。
> - 术语：GUI 面向用户文案统一使用「配置」/「配置文件」/「配置和连接」，不再出现 “Profile” 字样；旧内置编辑器的 `editor:` locale 段与编译/格式化/合并类遗留文案已清理。
>
> 本文档仅保留历史编辑器设计参考；当前界面规则以 [03-ui-design.md](03-ui-design.md) 与 [04-profile-spec.md](04-profile-spec.md) 为准。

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
      DOC[ProfileDocument] --> EDITOR[gpui-kit Editor]
      EDITOR --> TEXT[Text + Rope]
      TEXT --> TS[Tree-sitter YAML]
      TS --> HIGHLIGHT[Highlight]
      TS --> OUTLINE[Outline]
      TEXT --> PARSE[Serde Parse]
      PARSE --> SCHEMA[JSON Schema]
      SCHEMA --> DIAG[Diagnostics]
      DIAG --> DECOR[Editor Decorations]
      SCHEMA --> COMPLETE[Completion Provider]
      DOC --> SAVE[Core profile.save]
  ```

## 3. 文档状态

  ```text
  ProfileDocument
  - id
  - path
  - format: yaml
  - base_revision
  - disk_revision
  - content
  - dirty
  - diagnostics[]
  - outline[]
  - save_state: saved | dirty | saving | conflict | error
  ```

GUI 持有可编辑副本，但 Core 的 Registry 是已保存配置的权威来源。

## 4. 语法高亮

### 4.1 语言识别

- `.yaml` / `.yml` → YAML（唯一支持格式；`.toml` 不再加载，给出不支持提示）。

- 文件内容与扩展名不一致时给出警告。

### 4.2 Tree-sitter

优先使用 `gpui-kit` 的 Tree-sitter 高亮能力，加载：

- `tree-sitter-yaml`

必须验证：

- grammar ABI 与 Tree-sitter runtime 匹配。

- YAML 锚点、多行字符串、注释。

- 大文件与错误语法的降级策略。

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

- 点击跳转。

- 折叠/展开。

- 搜索过滤。

- 当前节点随光标高亮。

## 6. 诊断

### 6.1 三类诊断

1. **语法诊断**：YAML parser 错误。

1. **Schema 诊断**：类型、必填、枚举、范围。

1. **语义诊断**：继承、引用、能力冲突。

### 6.2 显示位置

- 编辑器行号旁显示错误/警告图标。

- 对应文本范围加下划线或背景。

- Problems 面板按严重度排序。

- Problems 面板/编辑器头部显示诊断计数（不占用底部会话状态栏）。

- Hover 显示完整说明与修复建议。

### 6.3 防抖

- 语法高亮：每次编辑后增量解析。

- Schema 校验：150–250ms 防抖。

- 能力检查：显式点击 Check 或连接前执行，不阻塞输入。

## 7. 补全

补全来源：

- JSON Schema 字段。

- 枚举值。

- 主题 ID。

- Profile ID。

- MCP Server ID。

- 快速命令 ID。

- Shell preset。

- Secret namespace。

示例：

  ```yaml
  connection:
    type: ssh
    ho│
  ```

补全为 `host`，并显示文档说明。

### 7.1 上下文感知

- 在 `connection.type` 后只补全连接类型。

- 在 `appearance.theme` 后只补全主题 Profile。

- 在 `quick_commands[].target` 后只补全 `active` / `all-splits` / `ask`。

- 在 `secrets` 下只补全 `secret://` 引用格式。

## 8. Hover 文档

每个 Schema 字段可以带：

- 说明。

- 默认值。

- 示例。

- 是否必填。

- 废弃标记。

Hover 由 Schema 扩展字段或独立的文档注册表提供，不在 Core 中硬编码 UI 文本。

## 9. 格式化

- YAML：保留注释，统一缩进为 2 空格。

- 格式化前显示预览或允许撤销。

- 不自动重排用户有意义的顺序。

MVP 可使用成熟 formatter crate；若生态不足，限制为保守格式化，不自行编写完整 parser。

## 10. 保存与冲突

### 10.1 保存

`Ctrl+S`：

1. GUI 做本地语法检查。

1. 调用 `profile.save(expected_revision)`。

1. Core 校验并原子写入。

1. 返回新 revision。

1. GUI 更新保存状态。

### 10.2 冲突

如果磁盘已变化：

- 不静默覆盖。

- 显示三方差异。

- 操作：`Reload Disk` / `Overwrite` / `Merge`。

- `Overwrite` 需要二次确认。

### 10.3 保存并连接

`Ctrl+Enter`：

1. 保存。

1. 运行能力检查。

1. 创建 Session。

1. 切换到 Terminal 模式。

## 11. 密钥编辑

- 密码/token 字段只接受 `secret://` 引用。

- 显示“已配置”状态，不显示真实值。

- 提供“清除秘密”操作，但必须确认。

- 秘密写入通过独立 CLI 或受控输入框完成，不把秘密放进编辑器内容。

## 12. 编辑器布局

- 默认：Outline 240px + Editor + Problems 280px。

- 窄窗口：Outline 可隐藏，Problems 改为底部面板。

- 专注模式：只保留 Editor 与底部状态。

- 所有面板宽度在 `global.yaml` 的 `workspace` 段配置（遵循 P1，不引入独立 Workspace Profile），详见 `02-architecture.md` §7。

## 13. 性能

- Profile 通常很小，但要支持 10k 行异常文件。

- 高亮与大纲在后台线程执行。

- GUI 只接收增量结果。

- 禁止每次按键把全文通过 IPC 发往 Core。

- 保存时才发送完整内容；编辑期间使用本地副本。

## 14. 验收标准

1. YAML 能正确高亮、折叠、格式化。

1. 错误能定位到精确行列。

1. 大纲与配置树一致。

1. 补全不越界、不建议非法字段。

1. 保存冲突不会覆盖磁盘内容。

1. 编辑器不会泄露秘密值。

1. Windows 上中文 IME 组合输入正常。

1. 1000 行 Profile 输入延迟低于 16ms。
