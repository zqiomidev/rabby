# UI 设计规范

> 范围说明：Profile 仅支持 YAML（不再支持 TOML）。**GUI 不再内置 Profile 编辑器与侧边栏**：Profile 管理与编辑统一由顶部 **Profile 选择器**（打开文件夹 / 右键外部编辑当前 Profile 文件 / 设为默认终端 / 单击连接）与外部编辑器完成；顶栏齿轮打开 Tabby 风格内置「设置」页（右键齿轮仍可用外部编辑器打开 `global.yaml`）。**顶部标签只显示彩色 Shell 图标 + 名称（无数字序号/数量前缀）**；底部为贴边平铺的 tmux 风格命令 dock（方括号快速命令 + 无框输入区），下方紧接分段式状态栏（活动会话块、连接目标、速率以及「重连 / 录制」操作段）。窗口 Top bar 保留标签、新建默认终端 `+`、Profile 选择器、底栏显隐、放大的配置齿轮与窗口控制；打开设置时标签栏出现「设置」标签页（§14）；**不再有侧栏按钮、侧栏、独立终端顶部会话工具栏**。

## 1. 设计目标

UI 只做三件事：

1. 管理会话。

1. 选择/管理 Profile 文件（列表只列真实可连接终端 Profile；编辑交给外部编辑器）。

1. 输入命令。

不做传统菜单、MCP 面板、连接属性对话框、内置 YAML 编辑器或侧边栏。设置统一由顶栏齿轮打开的内置 **Tabby 风格设置页**（§14）管理；所有读写仍经 Core 落盘为 `global.yaml` / YAML Profile，保存后由 Core 热加载并校验。

### 1.1 信息层级与视觉减噪（硬性原则）

**不要用大量小字堆信息；以图标 + 正常字号文字承载交互；非必要信息不显示。**（用户对第一版 GUI 的明确反馈，所有 GUI 迭代必须遵守。）

- **控件最小化（能少一个控件就少一个）**：界面上默认只保留主流程必需控件；次要按钮/图标/开关一律移入右键菜单、下拉/更多菜单、hover 操作、快捷键或二级面板；同一功能只保留一个主入口，禁止重复按钮；每新增一个控件必须说明它是否为当前主任务必需，否则不加。
- **少字、少标签**：禁止在同一区域堆叠大量 10–11px 小字、缩写、技术字段、路径/ID/revision/协议名、成排说明文案；一个区域只保留当前任务必需的信息。
- **图标 + 正常文字**：主要操作使用清晰图标或“图标 + 常规文字按钮/菜单项”，图标需带 tooltip 与可访问名称；避免用小字充当按钮标签。
- **字号下限**：默认 UI 文本 ≥ 13px；次要信息 ≥ 12px 且仅限确实必要；**不得为塞信息把有意义的文字降到 12px 以下**；状态/标签用颜色点、图标、短词表达，不重复长文本。
- **非必要不显示**：完整路径、后端技术细节、快捷键提示、会话/配置元数据、调试字段默认隐藏，放到 hover tooltip、右键菜单或外部编辑器；底部只保留一条 tmux 风格分段状态栏（活动会话块、连接目标、上下行速率，以及右侧「重连 / 录制」操作段），不再保留 Profile/Shell/编码/CWD/延迟等旧状态栏字段，也不在标签中重复连接状态；会话操作（重连、日志录制/暂停）只在底部状态栏右侧段提供，不另设顶部会话工具栏，也不放在窗口顶栏。
- **无侧边栏**：GUI 不渲染 Profile 侧栏，不提供侧栏显隐按钮/拖拽宽度。`global.yaml` 中的 `workspace.sidebar_width` / `workspace.sidebar_collapsed` / `workspace.bottom_bar_hidden` 等旧字段继续解析并原样保留（兼容旧配置与布局持久化），但 `sidebar_*` 不再影响布局（主列始终占满窗口宽度）。Profile 列表/管理统一由顶部选择器承载。
- **无内置编辑器**：GUI 不内置 YAML 编辑器、大纲、诊断面板、补全/Hover、保存冲突对话框或新建草稿流程；Profile 与 `global.yaml` 用外部编辑器打开，保存后由 Core watcher 热加载与校验。纯解析/校验/路径/模板逻辑保留在共享模块与 CLI 中。
- **留白与层级**：清晰的主次层级（标题/主要内容/次要操作），对齐与间距稳定；宁可少显示、留白多一点，也不要密集小字造成视觉噪音。
- **按需展开**：详情、诊断长文本、命令帮助说明等放在可展开/浮层/面板中，默认收起；空状态用大图标 + 一句正常文字 + 主操作即可。
- **验收检查**：100% 缩放下截图应能一眼看到当前焦点和主要操作；任何“需要眯眼才能读”的小字堆叠都视为不合格，需要删除或移入次级界面。
- **提示系统（Toast）**：只使用紧凑自动消失 toast（§10.4）：单行约 34px 高、最大宽度约 340px、超长省略 + 完整文本 tooltip；中性背景 + 细边 + 小状态图标/点（kind 只给小面积颜色，不整圈粗彩边/大阴影）；右下角状态栏上方约 10px；自动消失（成功/信息约 2s、警告约 4s、错误保留到手动关闭/下一条），保留手动关闭；同类重复触发重置计时，旧定时器不得误清新提示。不要用大块多行提示或居中弹窗。
- **文案国际化**：所有用户可见文案来自嵌入的 `zh-CN`/`en-US` 资源（`global.app.locale` > 系统 locale > `zh-CN`，热切换）；禁止在界面代码散落硬编码文案，见 [12-i18n.md](12-i18n.md)。

#### 禁止项（基于第一版截图反馈）

- **禁止展示快捷键串**（`Ctrl+Shift+P`、`Ctrl+K`、`Enter 发送 · Shift+Enter 换行…` 等）在按钮、占位符、状态栏、空状态或底部速查条中；快捷键只放 tooltip、右键菜单、帮助/命令面板。**例外**：底部命令输入框允许一行静态提示文字“输入命令，回车发送，Shift+Enter 换行”；设置 → 快捷键页按 Tabby 样式展示快捷键 chip（用户明确要求，见 §14）。
- **禁止重复信息与重复入口**：同一 Profile 不同时出现在侧栏和选择器；同一状态（主题名、Core online、连接类型、连接状态、计数）不在多个区域重复（连接状态只在底部状态栏的会话块显示，标签不显示连接状态点/序号）；去掉 `profiles · not settings`、`PROFILES 4`、`LOCAL` 微标签、`git-bash · valid` 二级小字、`0e · 0w`、`global` 徽标、底部右侧快捷键速查、标签数字序号等装饰性/重复文本。选择器不再有 Built-in 模板分组。
- **顶栏精简（Tabby 风格无边框标题栏）**：Windows 下隐藏系统原生标题栏/边框（`TitlebarOptions.appears_transparent`），自绘 Tabby 风格顶栏作为窗口标题栏：左侧紧凑标签（**彩色 Shell 徽标 + 名称**，不显示数字序号/数量前缀；关闭按钮仅 hover 出现）；标签后紧邻 `+`（新建默认终端）与 `browsers` 图标按钮（打开 Profile 选择器）；右侧拖拽空白区后依次为底栏显隐 → 全局配置齿轮（图标 ≥20px，命中区 42px，点击打开设置页，右键用外部编辑器打开 `global.yaml`）→ 自定义最小化/最大化/关闭按钮（命中区使用 `WindowControlArea`，兼容 OS 拖拽/双击最大化/截图贴靠）；**无侧栏按钮、无品牌 logo/名称、无主题按钮、无搜索放大镜、无原生白色标题栏**；不加标语/计数；**不显示 Core 状态/版本**（见 §1.2）；**窗口顶栏不放会话操作按钮**。普通顶部图标按钮点击区 ≥32px、图标 ≥18px。
- **无独立会话顶部工具栏（tmux 风格设计语言）**：终端上方不再增加独立工具栏行；连接身份、重连与日志录制统一收进底部 tmux 风格分段状态栏（见下），终端视口直接贴着标签栏开始。会话操作唯一入口为底部状态栏右侧的「重连」与「录制/暂停」段（等宽字体、图标 + 13px 文字、带 tooltip/可访问名称；断开/失败时重连高亮，录制中显示暂停 + 危险色底）；不在顶部另起工具栏，也不使用居中提示条/弹窗式重连。
- **标签页精简（Tabby 风格）**：每个标签只显示**彩色 Shell 徽标 + 名称**（激活标签背景与终端一致、文字高亮；非激活灰字），不显示数字序号/数量前缀/状态点/连接类型文字/常驻关闭按钮；状态与类型放 tooltip，关闭按钮 hover 显示；中键/`Ctrl+W` 关闭。GUI 启动时自动打开 `workspace.default_profile`；若 `workspace.open_profiles` 有记录则按顺序恢复/重连（已存在的 Core 会话直接附着，不重复打开）。
- **空状态精简**：图标 + 短标题 + 主操作（最多 1–2 个按钮）；不写长说明句，不重复列 Profile 快捷按钮；无 Profile 时主操作为“打开文件夹”。
- **底部命令 dock + tmux 风格状态栏**：顶栏按钮提供显示/隐藏切换；**底部 dock 默认隐藏，显隐状态跟随当前会话**（每个会话各自记住，切换标签时显示/隐藏按该会话状态切换；`global.workspace.bottom_bar_hidden` 不再作为显隐来源）；无会话或当前会话隐藏时不占空间；dock **贴边平铺在主列（全窗口宽度）**、无圆角卡片/阴影/侧边留白，顶部 1px 分隔线 + `bg.surface`。默认高度 108px（范围 96–320px）。**上下两个区域 + 底部状态栏**：上层快速命令区用等宽方括号形式（Profile 的 `quick_commands`，为空时显示 `[ipconfig]`/`[ip addr]` 与 `[hostname]`；末尾 `[+]` 打开添加对话框；右键 chip 打开同一对话框编辑）；下层为**无独立边框、无 `❯` 角标的命令输入区**（多行输入；空态静态提示“输入命令，回车发送，Shift+Enter 换行”；聚焦后显示终端式闪烁光标）。**移除发送按钮、输入框独立边框、键位提示条与目标选择器**（分屏暂缓）；`Enter` 发送、`Shift+Enter` 换行；“添加/编辑快速命令”共用一个双字段对话框（名称 + 命令内容），保存经 Core 写回当前 Profile YAML。
- **tmux 风格分段状态栏（主列最底部，高度 26px）**：等宽字体，分段贴边：左侧活动会话块（状态点 + 会话/Profile 名称 + 状态文字；背景随状态使用 success/warning/danger tint，非纯颜色表达）、连接目标段（`host:port` / shell / Profile id，带 tooltip）、弹性空白、速率段 `↑ x/s ↓ y/s`（`status-stats`，tooltip 含累计字节/控制/带外计数）、右侧紧凑操作段 `[重连]`（固定 64px）与 `[录制/暂停]`（固定 64px，录制中危险色底）；操作段是会话重连与日志录制的唯一入口。**底部 dock 隐藏时状态栏仍保留**，终端自动扩展；不显示 Profile/Shell/编码/CWD/延迟或 Core 状态；`status_bar` 旧配置段不再渲染。顶栏右上图标（底栏/齿轮/窗口控制）统一使用 `text.secondary` 颜色、统一线宽与垂直中心，仅齿轮按约定略大（20px vs 18px）。
- **终端右键菜单**：终端内容区右键弹出紧凑菜单（参考 Profile 选择器菜单样式，点击外部/Esc 关闭、定位避免超出窗口），包含：复制（有选区时）、粘贴、全选、查找（打开终端搜索）、清屏（仅清空本地显示/滚动缓冲，不破坏会话）、重新连接（断开/失败时可重试）。不新增常驻界面按钮；右键不得破坏现有选区复制逻辑。
- **字号与层级**：默认 UI 文字 ≥13px（不再是 10–11px 装饰小字）；按钮/操作项用正常字号；标题/主要操作明显大于次要信息；图标统一尺寸，避免过小按钮。

### 1.2 Core 生命周期（GUI 不维护 Core 状态）

- GUI **不显示、不维护 Core 状态**：不展示 Core online/offline、版本号、连接状态点，不提供 Core 重连/重试状态机；不把 Core 状态放进顶栏/状态栏/设置。
- GUI 启动时直接连接 Core；若 Core 未运行则自动拉起（`dotterm-core.exe` 定位规则同 CLI）。已运行则直连。
- **若 Core 拉起失败或连接失败：直接弹出错误对话框（显示异常/失败原因），用户确认后退出 GUI**。不进入半离线界面，不展示降级主界面。
- 会话自身的连接失败（如 SSH/串口连接失败）仍按会话作用域显示：底部状态栏会话块显示断开/失败（状态色 tint + 状态文字），右侧「重连」段提供唯一的重新连接入口，终端区域保留输出与错误详情；不显示居中弹窗式重连提示条；均不属于 Core 状态。

## 2. 整体布局

  ```text
  ┌──────────────────────────────────────────────────────────────────────┐
  │ [shell] dev-server  [shell] wsl-ubuntu  ＋ ◧   [拖拽区]  ▤  ⚙ − □ ×  │
  ├──────────────────────────────────────────────────────────────────────┤
  │ Main Surface                                                         │
  │ Terminal（直接贴标签栏；无侧栏、无顶部会话工具栏）                      │
  │                                                                       │
  │ ┌──────────────────────────────────────────────────────────────────┐ │
  │ │ [ipconfig] [hostname] [+]                                        │ │
  │ │ 输入命令，回车发送，Shift+Enter 换行                               │ │
  │ └──────────────────────────────────────────────────────────────────┘ │
  │ ● ubuntu 已连接  115.159.92.210:22831  ↑1.2K ↓4.8K  重连  录制        │
  └──────────────────────────────────────────────────────────────────────┘
  ```

  窗口顶栏只放窗口/面板级操作与标签；**无侧栏、无内置编辑器标签、无终端顶部会话工具栏**，会话身份与重连/录制收进底部 tmux 风格分段状态栏右侧操作段。底部命令 dock 贴边平铺并占满窗口宽度，下方是紧贴的分段状态栏（dock 隐藏时状态栏仍保留，终端自动扩展）。顶栏为 Tabby 风格自定义标题栏：紧凑标签（彩色 Shell 徽标 + 名称，无数字序号）+ 新建默认终端 `+` + Profile 选择器 + 拖拽空白区 + 底栏显隐 + 放大的配置齿轮（外部编辑 `global.yaml`）+ 自定义窗口按钮；无品牌区、无主题按钮、无搜索放大镜、无原生白色标题栏。

## 3. 尺寸建议

底部命令栏提供拖拽分隔线调整大小，尺寸写入 `global.yaml` 的 `workspace`（如 `bottom_bar_height`），重启后保持；拖动时遵守最小/最大范围。`sidebar_width`/`sidebar_collapsed` 仅保留字段兼容，不再渲染侧栏。

| 区域 | 建议值 |
| --- | --- |
| 窗口最小尺寸 | 960 × 600 |
| 默认窗口 | 1440 × 900 |
| 顶部标签栏（自定义标题栏） | 38px；紧凑标签 190px（彩色 Shell 徽标 + 名称，无数字序号）；标签后 `+`/选择器按钮；右侧空白拖拽区 + 底栏显隐（38px）+ 放大的齿轮（42px，图标 20px）+ 自定义窗口控制（46×38）；不再有次级会话工具栏行、无侧栏按钮 |
| 底部命令 dock | 贴边平铺并占满窗口宽度，无侧边/底部留白、无圆角阴影；顶部 1px 分隔线；上：等宽方括号快速命令区 32px；下：无框多行命令输入区（无角标，空态静态提示“输入命令，回车发送，Shift+Enter 换行”，聚焦显示闪烁光标）；默认隐藏、显隐跟随当前会话；默认高度 108px，可拖拽范围 96–320px，可由顶栏按钮/`Ctrl+L`/`Esc` 切换当前会话 |
| 会话状态栏（tmux 风格） | 窗口最底部 26px，等宽字体分段：活动会话块（状态点+名称+状态）/ 连接目标 / 速率 / 重连 64px / 录制 64px；命令 dock 隐藏时仍保留 |
| Profile 选择器 | 宽 500px（窗口过窄时收缩），顶栏下方居中；搜索框 38px；行高 36px；底部“打开文件夹”操作条 34px；右键菜单宽 190px、行高 30px |
| 提示 Toast | 单行高 34px，最大宽 340px；右下角距状态栏上方 10px；文本 13px 超长省略 + 完整文本 tooltip |
| 主区域内边距 | 0；终端内容自带 12px padding |
| 侧栏 | 无（不渲染；旧 `workspace.sidebar_*` 字段兼容保留） |

这些是逻辑像素。GPUI 按显示缩放处理 DPI。

## 4. 顶部会话标签栏

### 4.1 内容

- Windows 下使用无边框窗口（隐藏原生白色标题栏/边框），顶栏本身就是窗口标题栏（Tabby 风格）；非 Windows 保持平台默认标题栏 + 同一顶栏布局。

- 已打开 Session 标签：**彩色 Shell 徽标 + 名称**，不显示数字序号/数量前缀；激活标签与终端背景一致，关闭按钮仅 hover 出现；状态/连接类型放 tooltip。无内置编辑器标签。

- 标签后紧邻：`+`（新建默认终端，tooltip 显示当前默认 Profile 名称）与 `browsers` 图标按钮（打开 Profile 选择器）；右侧空白区可拖拽窗口、双击最大化；右侧依次为底栏显隐、放大的全局配置齿轮（点击打开设置页并显示「设置」标签；右键用外部编辑器打开 `global.yaml`）与自定义最小化/最大化/关闭。终端顶部不再有次级会话工具栏；不再有侧栏显隐按钮。

- 不显示品牌 logo/名称、主题按钮、搜索放大镜、Core 状态、Workspace 名称或布局操作。

### 4.2 交互

- 单击：切换（活动标签 / 打开新会话会同步 Core 聚焦会话，CLI/MCP 的 `target: active` 跟随当前标签）。

- 中键 / `Ctrl+W`：关闭（关闭当前标签时 Core 焦点自动回退到剩余会话）。

- 拖动：排序；顶栏空白区拖动窗口、双击最大化（Windows 由 `WindowControlArea::Drag` 交给 OS）。

- `Ctrl+Shift+T`：新建默认终端（使用 `workspace.default_profile`；未配置则回退 `local-default`/首个终端 Profile）。

- `Ctrl+Shift+P`：打开 Profile 选择器。

- 标签溢出时使用下拉列表，不压缩到不可读；关闭按钮仅在 hover 当前标签时显示。

### 4.3 状态

标签本身不显示数字序号或状态点；当前活动会话的连接状态只在底部 tmux 风格状态栏的会话块显示，断开/失败时右侧「重连」段高亮可用：

| 状态 | 视觉 |
| --- | --- |
| Connected | 绿色状态点 + “已连接” |
| Starting | 琥珀色状态点 + “连接中” |
| Reconnecting | 琥珀色状态点 + “重连中” |
| Disconnected | 底部状态栏会话块红色 tint + “已断开”；右侧重连段高亮 |
| Failed | 底部状态栏会话块红色 tint + “失败”；右侧重连段高亮 |
| Closed | 灰色；会话移除 |

## 5. Profile 选择器（唯一连接/管理入口）

顶部栏 `browsers` 按钮或 `Ctrl+Shift+P` 打开 Tabby 风格下拉（顶栏下方居中，宽 500px，非全屏页）。

### 5.1 内容

- 顶部搜索框“选择配置或输入地址”（蓝色焦点边框，输入即过滤 Profile）。

- 列表分组：最近 / 收藏 / PC（本地与 WSL）/ SSH / 远程（Serial、Telnet）/ 其他。**只列出 Core 发现的可连接真实终端 Profile（`kind: terminal` 等）；不显示 Built-in 模板分组，新建/编辑 Profile 一律通过外部编辑器。**

- 每行：彩色 Shell/连接徽标 + 名称 + 描述（`host:port` / shell preset / id）。

- 选中行整行蓝色高亮（`bg.selection`），右侧显示键盘提示徽标 `BACKSPACE`（空查询时从“最近”移除选中项）与 `ENTER →`（打开）。`↑/↓` 导航，`Enter` 打开，`Esc` 或点击空白关闭。

- “最近”分组末尾提供“清除最近使用的配置”。

- 底部极简操作条：图标 + “打开文件夹”（打开当前用户 Profile 目录，跨平台：Windows 资源管理器 / macOS `open` / Linux `xdg-open`；失败给简短错误 toast）。目录不存在时自动创建。

- 行右键菜单（窄菜单两项）：**编辑 Profile 文件**（用外部编辑器打开该 Profile 的 YAML 文件，路径优先取 Core 返回的 `ProfileDocument.path`）、**设为默认终端**（更新 `workspace.default_profile` 并持久化）。

### 5.2 交互

- **单击行：直接连接**（打开 / 聚焦该 Profile 的 Session）；不再有双击进入内置编辑器。

- **右键行**：编辑 Profile 文件 / 设为默认终端。

- **底部“打开文件夹”**：打开用户 Profile 目录（`~/.config/dotterm/profiles`）。

- 顶部栏齿轮：打开内置设置页（§14；右键仍用外部编辑器打开 `global.yaml`）。选择器负责 Profile 文件管理（“打开文件夹”/“编辑 Profile 文件”），设置页负责全局配置。

- `Ctrl+Shift+P` 打开/关闭选择器；`Esc` 先关闭右键菜单，再关闭选择器。

- 选择器的行不显示连接状态点/校验微标签/收藏星；收藏分组只对 YAML 中 `favorite: true` 的 Profile 生效。

### 5.3 外部编辑器与文件夹打开

- `global.yaml` 的 `app.editor` 可配置外部编辑器命令模板（字符串），例如：

  ```yaml
  app:
    editor: code -g {path}            # 含 {path} 占位
    # editor: notepad                 # 或省略占位，默认在末尾追加文件路径
  ```

- 命令模板按 shell 引号规则切分为 program + args（不经过 shell；Windows 下 `.cmd`/`.bat` 自动包一层 `cmd /C`）；`{path}` 被替换为完整文件路径，未出现时追加为最后一个参数。
- 解析优先级：`app.editor` > 环境变量 `DOTTERM_EDITOR` > `EDITOR` > 系统默认打开方式（Windows `cmd /C start "" <path>`；macOS `open <path>`；Linux `xdg-open <path>`）。
- 打开文件夹：Windows `explorer.exe <dir>`；macOS `open <dir>`；Linux `xdg-open <dir>`。
- 外部进程 detached 启动，标准流为 null；启动失败给出简短错误 toast（不阻塞 UI、不泄露敏感信息）。
- 内置纯逻辑模块 `external_open` 负责命令解析/平台命令构造（单测覆盖）；GUI 只调用 `open_folder` / `open_in_editor`。

### 5.4 原则

选择器不是文件管理器。默认按名称与分组展示，不暴露完整路径（描述只显示 host/shell/id）；路径只在外部编辑器/文件夹中自然出现。

## 6. 主工作区

主工作区只有 Terminal 模式：

- 单会话（水平/垂直分屏**暂缓**，作为后续增强；布局与状态模型预留但不在当前必达范围）。

- 当前活动 pane 有独立焦点。

- 支持鼠标选择、滚动、搜索。

- 不显示传统菜单栏。

- 终端背景使用 `bg.terminal` token。

- 无内置 Profile Editor surface；YAML 编辑在外部编辑器中完成，保存后 Core watcher 触发 ProfileChanged，GUI 热更新 Profile 元数据/主题/快捷命令。

### 6.1 切换

- 使用 `Ctrl+1..9` / `Alt+1..9` 切换已打开会话标签。

- 选择器单击或 `Enter` 打开/聚焦会话；`Ctrl+Shift+T` 新建默认终端。

- `Ctrl+W` 关闭当前会话标签。

## 7. 外部编辑 Profile 文件

  ```yaml
  # ~/.config/dotterm/profiles/dev-server.yaml（用外部编辑器编辑）
  schema_version: 1
  id: dev-server
  kind: terminal
  name: dev-server
  connection:
    type: ssh
    host: example.com
    port: 22
  ```

- GUI 不提供 YAML 高亮/行号/折叠/大纲/诊断/补全/Hover/格式化/保存冲突/secret 引用面板；这些由外部编辑器与 Core 校验负责。
- Core `profile.validate` / Profile watcher 仍做语法、Schema、语义校验；错误会通过 Core 诊断与 CLI 查询体现，不进入内置编辑 UI。
- 纯逻辑（YAML tokenize/outline/diagnostics/format/merge/模板/用户目录路径）保留在 `apps/gui/src/editor_logic.rs` 等模块中供 CLI/测试/外部工具使用；不带 UI 绑定。
- 新建 Profile：在外部编辑器中新建 `<id>.yaml`（或复制现有文件）并保存到 Profile 目录；Core watcher 自动发现并出现在选择器中。
- `global.yaml` 的 `app.editor`、`app.locale`、`app.theme` 等仍由 Core schema 校验；缺失/留空回退默认值，未知字段保持兼容策略由 Core schema 决定。

## 8. 底部命令 dock（平铺上下两个区域）

底部命令区为**贴边平铺的 tmux 风格 dock + 紧贴其下的分段状态栏**：dock 内部分上下两个区域（上层方括号快速命令区 + 下层无框输入区），下方是 26px 等宽分段状态栏。大模型 Agent 不走该输入框，而是由 Core 接口直接输入终端（见 §8.3）。

### 8.1 结构

```text
  ┌──────────────────────────────────────────────────────────────┐
  │ [ipconfig]  [hostname]  [+]                                  │  ← 快速命令区（等宽方括号）
  │ ──────────────────────────────────────────────────────────── │
  │ 输入命令，回车发送，Shift+Enter 换行                           │  ← 输入区（无角标/无框/无发送按钮）
  └──────────────────────────────────────────────────────────────┘
  ● ubuntu 已连接 │ 115.159.92.210:22831      ↑ 1.2K/s ↓ 4.8K/s │ 重连 │ 录制
```

- dock **贴边平铺并占满窗口宽度**：无左右/底部留白、无圆角、无阴影，仅顶部 1px 分隔线；整体为终端式平铺界面，不再做「悬浮圆角卡片」。
- **上层（快速命令区）**：等宽字体的 `[label]` 方括号 chip（hover 才显示淡背景），来自当前 Profile 的 `quick_commands`；Profile 未定义时显示两条内置快速命令（Windows 本地 shell：`[ipconfig]` 与 `[hostname]`；其他 shell：`[ip addr]` 与 `[hostname]`）。末尾 `[+]` 打开添加对话框；右键任意 chip 打开编辑对话框（内置命令编辑保存后会写入当前 Profile）。不显示空状态小字。
- **下层（命令输入区）**：**无 `❯` 角标**；空态显示静态提示文字“输入命令，回车发送，Shift+Enter 换行”；无框多行文本区（占满剩余宽度/高度，随拖拽高度扩展）；聚焦后显示终端式闪烁光标（gpui-base Textarea 500ms 闪烁），失焦隐藏光标；**没有发送按钮、没有独立输入框边框、没有常驻键位提示条**。
- 上下区域之间用一条细横线（`border.subtle`）分隔；dock 顶部 4–5px 仍保留不可见拖拽手柄（hover 反馈）用于调整高度。
- dock 默认高度 108px（范围 96–320px）；**默认隐藏，显隐状态按会话独立保存**（打开/回放会话默认隐藏；顶栏按钮、`Ctrl+L`、`Esc` 只切换当前会话，切换标签时按当前会话状态显示/隐藏）；**隐藏时其下方的 tmux 风格状态栏仍保留**，终端自动扩展。

### 8.2 行为

- **`Enter`：发送到当前 Session；`Shift+Enter`：换行**（不再需要发送按钮；输入框静态提示已说明，其余快捷键串只放 tooltip/菜单/文档，不在界面显示）。
- **单击快速命令 chip：直接发送**（无参数且无需确认的模板通过 `command.run` 立即执行；内置命令通过 `session.input` 发送；含 `${arg}` 或 `confirm: true` 的先填入输入区并聚焦，补齐/确认后按 `Enter` 发送）。
- **添加/编辑快速命令共用对话框**：`[+]` 打开添加（若输入区有草稿则预填内容与名称），右键 chip 打开编辑；对话框只有两个字段：**名称**与**命令内容**，以及“取消/保存”；风格与现有 picker 一致（圆角卡片、`bg.elevated`、13px 以上文字）。保存经 Core `profile.read` → 修改 YAML → `profile.save` 写回当前 Profile；继承/行内写法的不可编辑项在对话框内提示错误。`Esc` 关闭对话框，`Ctrl+Enter` 保存。
- `↑` / `↓`：在输入区浏览已发送命令历史（上一条 / 下一条，保留当前草稿）。
- `Esc`：在命令输入区聚焦且对话框未打开时隐藏当前会话的底部命令 dock（不影响其他会话）；`Ctrl+L` 显示当前会话的 dock 并聚焦输入框。
- `Ctrl+Shift+Enter`：发送到当前分屏中的所有 Session。
- 输入 `${arg}` 时显示参数提示（仅条件显示，正常字号）。
- 输入区内容属于 GUI 草稿，不写回 Profile；右键输入区仍提供“存为快速命令”（打开添加对话框）。
- 底部命令栏边缘提供拖拽手柄（focus/hover 有反馈），拖动调整尺寸并持久化到 `global.yaml` 的 `workspace.bottom_bar_height`；可双击分隔线恢复默认尺寸。

### 8.3 Agent 输入模型

大模型 Agent 不经过 GUI 命令输入框，而是通过 CLI 或 MCP 调用统一 Core 接口把命令送入终端：

- **CLI**：`terminal session input <session_id> --data ...` 或 `terminal command run <profile> --id <quick_command> --arg k=v`，直接调用 Core RPC。
- **MCP**：本产品作为 **MCP Server** 对外暴露受控 Tools（`session_input`、`command_run`、`session_snapshot`、`session_wait` 等），外部 Agent 经 stdio / Streamable HTTP 连接调用；与 CLI 共用 `core-client` 共享操作层，参数名、行为、结果与错误码一致（详见 `07-mcp-server.md`）。
- **Core 统一入口**：`session.input`（原始字节）与 `command.run`（模板展开 + Shell 转义），带 `session_id`、`target`、审计日志与权限校验；GUI、CLI、MCP 共用同一套 RPC，保证行为一致。

这样 GUI 保持极简，Agent 能自动化驱动终端，且所有输入都经 Core 单一入口，可校验、可审计、可回放。

## 9. tmux 风格分段状态栏（无独立会话顶部工具栏）

- **不再有终端顶部会话工具栏**：终端内容直接贴着窗口标签栏；连接身份、重连与日志录制全部在底部 26px 分段状态栏中，减少一行 chrome 和重复入口。
- **状态栏结构**（等宽字体、分段贴边、高度 26px）：固定在主列最底部（dock 下方，占满窗口宽度）；**底部 dock 隐藏时仍保留**，终端自动扩展：
  - **活动会话块**（左侧，状态色 tint 背景）：状态点 + 会话/Profile 名称（过长省略）+ 状态文字 `连接中`/`已连接`/`已断开`/`重连中`/`失败`；状态既由颜色也由文字表达；tooltip 显示完整名称与 Profile id。
  - **连接目标段**：`host:port`（SSH/Telnet 等），无 host 时回退 shell 程序或 Profile id；带 tooltip。
  - **速率段**：`↑ x/s  ↓ y/s`（来自 Core `session.stats`，约 1s 采样）；tooltip 展示累计输入/输出字节、控制事件与带外应答计数（纯 I/O 计数，不含内容/秘密）。
  - **「重连」操作段**（固定 64px，紧凑）：刷新图标 + 13px 文字，带 tooltip/可访问名称；断开/失败时高亮可用，点击调用 Core `session.reconnect`，保留同一 session id、标签、已有输出与滚动历史（覆盖 Local/SSH/WSL/Serial/Telnet），重连期间/失败错误不泄露秘密。
  - **「录制/暂停」操作段**（固定 64px，紧凑）：未录制时播放三角 + “录制”；录制中暂停双竖线 + “暂停” + 危险色 tint 背景；把当前会话输出写入安全会话日志目录（复用 `dotterm-logging` SessionLogSink；默认不记录输入）；持久化“默认开启录制”标志复用 `global.logging.sessions.enabled: true`（新会话自动录制）。
- 不显示 Profile/Shell/编码/CWD/延迟等旧状态栏字段；不显示 Core 状态/版本/MCP 管理状态（见 §1.2）；文字默认 ≥13px；除输入框静态提示外不在界面文字中写快捷键串；操作段是重连/录制的唯一入口。
- `global.status_bar` 配置段保留解析但不再渲染。

## 10. 空状态与提示

### 10.1 无会话

主区域显示：图标 + 短标题“未打开会话” + 两个主操作：打开连接（Profile 选择器）、新建终端（默认 Profile）。

### 10.2 无 Profile

主区域显示：图标 + 短标题“还没有 Profile” + 主操作“打开文件夹”（打开用户 Profile 目录，用外部编辑器新建 YAML）。

### 10.3 连接失败

终端区域保留错误输出，底部状态栏会话块显示断开/失败，右侧「重连」段是唯一的重新连接入口；不显示居中弹窗式提示条。失败卡片提供：

- `重试`（重新打开该 Profile）
- `编辑 Profile`（用外部编辑器打开该 Profile 文件）

不弹出阻塞式错误对话框。

### 10.4 Toast 提示系统

- 全局单槽、紧凑自动消失 toast：单行高 34px、最大宽度约 340px（文本区约 268px 超长省略，完整文本放在 tooltip）；中性背景 `bg.elevated` + 1px 细边（`border.default`）+ 小状态图标/点（info 蓝点、success 绿勾、warning 橙警告、error 红警告；文字保持主色，**不整圈粗彩边、不加大阴影**）。
- 位置：右下角，底部状态栏上方 10px（无会话/无状态栏时距窗口底部 10px）；`notice-toast` 带 `notice-close` 手动关闭按钮。
- 自动消失：成功/信息 2000ms，警告 4000ms，错误保留到手动关闭或下一条提示替换。
- 每次展示递增 `notice_seq` 作为 generation id；定时器回调只清理自身 id 对应的提示，旧定时器不会误清更新的提示；同一文本重复触发会重新计时（新 id）。
- 不弹出冗余提示：已回到终端底部、复制/粘贴成功、专注模式开关、编辑器保存/格式化/合并等编辑器内提示全部移除（内置编辑器已删除）。保留必要提示：Core 离线/关闭/启动失败、设置保存冲突/缺少 global.yaml、连接/重连/录制失败、权限/插件失败、外部打开失败等。

## 11. 键盘优先

| 快捷键 | 行为 |
| --- | --- |
| `Ctrl+Shift+P` | 打开/关闭 Profile 选择器 |
| `Ctrl+Shift+T` | 新建默认终端 |
| `Ctrl+W` | 关闭当前会话标签（选择器打开时先关闭选择器） |
| `Ctrl+1..9` / `Alt+1..9` | 切换会话标签（顶部数字键） |
| `Ctrl+L` | 聚焦命令输入框（必要时重新显示底栏） |
| `↑` / `↓`（命令输入聚焦） | 上一条 / 下一条发送历史 |
| `Esc`（命令输入聚焦） | 关闭底部命令栏 |
| `Ctrl+Shift+Enter` | 发送到所有分屏 |
| `Ctrl+Shift+S` | 保存当前命令为快速命令 |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | 复制 / 粘贴终端选区 |
| `Ctrl+F` | 打开终端搜索 |
| `F11` | 专注模式 |

选择器内：`↑/↓` 导航、`Enter` 连接、`Backspace`（空查询）移除最近项、`Esc` 关闭（先关右键菜单再关选择器）。所有快捷键本身也可在 Profile 的 `keymap.bindings` 中覆盖；旧编辑器/侧边栏相关动作（`profile.new`、`profile.edit`、`profile.save`、`profile.save_connect`、`profile.validate`、`view.toggle_sidebar`）保留在 Profile schema 动作名中兼容旧配置，但 GUI 已不再绑定/响应（`editor.format` 已随内置编辑器一并移除；内置快捷键 `Ctrl+E`/`Ctrl+S`/`Ctrl+Enter`/`Ctrl+B`/`Ctrl+N` 已移除）。GUI 除底部命令输入框的静态提示外不显示快捷键串（仅 tooltip/右键菜单）；**设置 → 快捷键页按 Tabby 样式展示快捷键 chip 与「添加…」录入**（§14）。

## 12. 可访问性

- 正文对比度 ≥ 4.5:1。

- 焦点环必须可见，不能只靠颜色。

- 状态点同时有文字或图标语义。

- 支持键盘完成所有核心操作。

- 支持 GPUI / AccessKit 的 role、name、state。

- 中文字体fallback必须覆盖简体中文。

## 13. 明确避免

- 设置齿轮打开带完整 YAML 能力的旧内置编辑器（设置页仅提供 Tabby 风格配置表单与 `global.yaml` 原始文本简化页，见 §14）。

- 内置 Profile 编辑器、YAML 诊断/大纲面板、新建草稿编辑器流程。

- Profile 侧边栏、侧栏显隐按钮/拖拽宽度、侧栏 Context 菜单。

- Profile 选择器中的 Built-in 模板分组。

- MCP 侧边栏。

- 连接属性模态窗口。

- 多层菜单。

- 在配置文件/界面中直接显示密码/token。

- 用颜色作为唯一状态信号。

- 用 10–11px 装饰小字堆叠信息；在按钮/状态栏/菜单中写快捷键串。

- 标签显示数字序号/数量前缀；状态栏保留 Profile/Shell/编码/CWD/延迟或重复状态；另起独立顶部会话工具栏或窗口顶栏重复放置重连/录制等操作按钮（统一收进底部 tmux 风格状态栏右侧操作段）。

- 大块多行提示/粗彩边/大阴影 Toast；复制/粘贴成功、回到终端底部、专注模式等冗余提示。

- 终端区域嵌入聊天框。

## 14. 设置界面（Tabby 风格全量设置页）

### 14.1 外壳与交互

- 顶栏齿轮点击打开/关闭内置「设置」页；打开期间标签栏在已打开终端标签后显示一个「设置」标签（蓝色激活背景；左键切回设置、hover 关闭按钮或 `Ctrl+W`/`Esc` 返回终端，点击任意终端标签也会返回终端）。齿轮右键仍用外部编辑器打开 `global.yaml`。
- 设置页占用主区域，隐藏底部命令 dock 与状态栏；关闭后恢复终端快捷键、IME 与焦点（焦点回到活动终端或根焦点）。
- 左侧分类导航固定顺序（Tabby 截图顺序与图标）：
  1. 应用（window-maximize）
  2. 外观（font）
  3. 配置和连接（window-restore）— 暂为占位，合并后接入连接管理页（`gpu_app/connections.rs`）
  4. 终端（terminal）
  5. 配色方案（palette）
  6. 配置同步（cloud）
  7. 快捷键（keyboard）
  8. MCP（list）
  9. 插件（puzzle）
  10. Shell（bars）
  11. SSH（globe）
  12. 保险库（key）
  13. 窗口（window）
  14. 配置文件（code）
- 选中项为蓝色胶囊（`accent.primary` 背景 + `text.inverse` 文字）；内容区沿用 Dotterm 深色主题 token，`page_title` 24px / 表单标题 14px / 说明与控制 13px（遵循 §1.1 字号下限）。表单行左侧标题 + 说明、右侧控件（toggle / 输入框 / 分段按钮 / 下拉），卡片式链接与主题列表参考 Tabby 截图。
- 界面术语不使用 “Profile”，统一「配置」/「配置和连接」/「配置文件」。

### 14.2 字段映射（配置字段 → 控件）

所有读写均经 Core：`profile.read("global")` / `profile.save("global", revision, content)`；保存用行级/路径级补丁保留 YAML 注释与其他段。若 `global` 为内置只读（`builtin_read_only`），先将目标文档经 `profile.create("global", content)` 物化为用户 `global.yaml`，随后继续使用新 revision 串行保存；保存冲突/失败/离线均给出提示并重新读取最新配置。保存成功后调用 `profile.validate("global")` 展示 Core 诊断。保存队列与工作区布局保存共用，避免并发 revision 冲突。

- **应用**
  - 应用信息：Dotterm 图标/名称/版本（`CARGO_PKG_VERSION`）；链接卡片：GitHub 源码、问题反馈（真实 `https://github.com/dotterm/dotterm` 与 `/issues`）、打开配置文件夹（系统文件管理器）。不伪造“检查更新/分析/自动更新/调试/Shell 集成”。
  - 语言：`app.locale`（自动=null / 中文（简体）=zh-CN / English=en-US，热切换）。
  - 辅助功能：开启动画效果 = `!app.reduce_motion`。最低对比度裁剪。
- **外观**
  - 字体/字号：`app.font.mono`、`app.font.mono_size`（6–48，超界阻止保存并提示）。
  - 启用连字：`app.font.ligatures`；终端预览实时使用当前字体族、字号、行高、连字与主题配色。
  - 备用字体：`app.font.cjk_fallback`（逗号分隔列表）；行间距：`app.font.line_height`（0.8–2.5）。
  - 裁剪：字重、光标形状/闪烁、最低对比度、自定义 CSS。
- **终端（全局 `terminal` 默认段，GUI 实际消费）**
  - 渲染：说明当前使用内置渲染与固定回滚策略（不提供 xterm 前端 / Sixel / 亮色粗体）。
  - 键盘：输入时滚动 = `terminal.scroll_on_input`（默认 true；控制输入时自动滚到底部）。
  - 鼠标：右键点击 = `terminal.right_click`（off / menu / paste / clipboard，默认 menu）；按下鼠标滚轮（中间键）粘贴 = `terminal.paste_on_middle_click`（默认 false）。
  - 剪贴板：选中时复制 = `terminal.copy_on_select`（默认 false，鼠标松开选区非空时静默复制）。
- **配色方案**
  - 切换配色方案：`app.theme_mode`（自动 auto / 始终深色 dark / 始终亮色 light；缺省 Unset 保持旧行为，直接使用 `app.theme`）。
  - 主题选择：夜间模式标签写入 `app.theme`；亮色主题标签写入 `app.theme_light`（默认 `paper-light`）。主题列表来自 `ThemeRegistry`（内置 + Core `profile.list` 的 `kind: theme`），支持搜索、16 色色块与终端预览；选中当前主题以强调色描边。
  - 裁剪：256 色板 / 协调色板 / 编辑方案。
  - 生效主题：`theme_mode=auto` 时按系统外观在深色/亮色主题间切换（跟随 GPUI `WindowAppearance`）；Profile `appearance.theme` 覆盖仍然优先。
- **快捷键**
  - 搜索 + `keymap.rs` 支持的动作列表；已配置绑定来自 `keymap.bindings`（每个动作可多个 chip，带 × 删除）；内置默认键以只读 chip + tooltip 展示。
  - 「添加…」进入按键捕获：按修饰键+主键生成 `Ctrl+Shift+P` 形式组合（忽略裸修饰键），`Esc` 取消；重复组合本地提示；写回 `keymap.bindings` 并保留 `keymap.preset` 与其他段/注释。
- **MCP**
  - 完整表单编辑 `global.yaml` 的 `mcp_server` 段：`enabled`、`transports`（stdio / streamable-http 两个开关）、`http.auto_start`、`http.bind`、`http.allow_non_loopback`、`http.auth.token_secret`（仅显示/编辑 `secret://` 引用，绝不显示明文）、`http.access.{allow,deny,allowed_hosts,allowed_origins,trusted_proxies}`、`http.limits.{max_body_bytes,max_concurrent_requests,request_timeout_ms,rate_limit_per_minute}`、`permissions.default`、`permissions.tools.{allow,deny}`。
  - 表单编辑先缓冲，点击「保存」时本地校验（secret 引用格式、bind 地址、范围/条目、非回环需显式允许+token、auto_start 前置条件）；校验失败展示字段错误且不发送；通过后按注释保留补丁写入 `global.yaml`（Core 自动重载嵌入式 HTTP 监听），显示保存状态与相关 Core 诊断。
- **窗口**
  - 间隔：`app.density`（compact/cozy/comfortable；设置页间距、导航项高度与终端默认内边距）。
  - 界面字体：`app.font.ui`；界面字号：`app.font.ui_size`（8–32，根字号与设置页基础字号）。
  - 恢复上次布局：`workspace.restore_layout`。
  - 裁剪：毛玻璃/不透明度/窗口框架/托盘/停靠/标签页位置与宽度/全屏显示标签栏/隐藏索引/标签配置图标等 Dotterm 固定布局项。
- **配置和连接（占位）**：清晰的 `render_connections_page` 入口与占位卡片（打开配置文件夹），由连接管理任务合并后替换。
- **配置同步 / 插件 / 保险库 / Shell / SSH**
  - 配置同步：只读说明不启用云同步（本地单用户 `global.yaml`），提供打开配置文件夹。
  - 插件：只读展示 `plugin.list`（名称/版本/状态/说明）与插件目录入口；授权通过 `global.yaml plugins.entries`/CLI，不提供无效启停开关。
  - 保险库：说明使用系统密钥库与 `secret://` 引用，界面不读取/显示密钥明文。
  - Shell / SSH：说明通过各配置文件的 `connection` 段配置，提供「打开配置和连接」「打开配置文件夹」入口，不渲染无作用的全局开关。
- **配置文件**：`global.yaml` 原始文本简化编辑（等宽多行文本框）+「保存并应用」（语法非映射时禁用并显示“语法错误”，保存后展示 Core 诊断）/「显示默认值」（只读默认模板）/「显示配置文件」（外部编辑器打开）。继续用注释保留保存在当前内容上直接替换。

### 14.3 新增/扩展的全局配置字段

详见 [04-profile-spec.md](04-profile-spec.md) §5：`app.theme_light`、`app.theme_mode`、`terminal.right_click`、`terminal.paste_on_middle_click`、`terminal.scroll_on_input`（均为可选且有向后兼容默认值）。`app.theme`（夜间/当前主题）、`app.density`、`app.reduce_motion`、`app.font.*`、`terminal.copy_on_select` 沿用既有字段。
