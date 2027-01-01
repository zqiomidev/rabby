---
id: 12-ui-design
title: "UI 设计规范"
summary: "居中分组卡片、图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）、即时生效无冗余保存按钮、全令牌化零硬编码、表单行/控件/分页/信息密度与控件有效性规范"
type: spec
status: current
order: 12
updated: 2027-01-01
tags: [ui, design, tabby, tokens]
---

# UI 设计规范

## 1. 原则

- **居中分组卡片（用户拍板，选定方案 A，优先于 Tabby 原版）**：设置内容区水平居中；同一语义块的配置收进一张带细边框的圆角分组卡片（分区标题在卡片外上方、行间细分隔线、柔和 `bg.active` 导航选中态），不用高饱和满底、不用无边框浅底、不用独立标题栏卡片（内容区布局方案 B/C）；注意 §2.2 的「方案 B」专指设置侧边栏内嵌圆角面板，与内容区方案 A 并行不冲突。设计稿见 `target/ui-mockups/settings-redesign.html`。
- **全复用控件、禁止私造接口（强制）**：所有控件（含模态对话窗口/弹窗、浮层、表单行、下拉、开关、输入框、按钮、Tab、卡片、导航）必须是共享可复用组件，统一收敛到 `apps/gui/src/gpu_app/widgets/`（及 `crates/ui-kit`）。**禁止在页面里按原生 GPUI 控件私自拼装或新增一套接口，禁止复制粘贴同类控件的不同实现**；新页面需要新形态时先扩展共享组件，再在页面调用。
- **主题相关禁止硬编码、禁止斜体（强制）**：图标、颜色、字号、行高、间距、圆角、阴影等一切主题/视觉属性全部走 `tokens:` / `icons:` / `metrics:` 令牌，不留裸值；**UI 文本禁止使用斜体（italic）**，只用正常字重与字号层次区分信息（高亮规则里的「斜体」开关是终端文本样式数据，不属于 UI 文案斜体）。
- **图标按角色分档（强制）**：对界面中**原本已存在**的图标按角色分档，禁止用 Unicode/Emoji 字符当图标，尺寸来自 `metrics.icon.size.*` 令牌；**不为表单行、分区标题等原本无图标的位置新增图标**（保持与参考图一致，避免装饰性图标堆叠）。
  - **主图标档 `metrics.icon.size.nav = 24`**：关于页 Logo、空状态等一级/独立主图标，≥24×24，统一 `ui_icon_nav(name, &p, color)` 与 `ui_custom_svg`；禁止把该档缩小到 16。
  - **侧栏导航项档 `metrics.icon.size.nav_item = 20`**：设置页左侧 13 项导航图标统一走 `ui_icon_nav_item(name, &p, color)`，全部使用同一套 16-viewBox 线性描边 SVG（禁止实心 512 字形或 Emoji），语义相近页面图标需可区分（例如外观 palette / 高亮 highlighter / 触发器 zap / 会话日志 file-text）。
  - **内联 / 辅助图标档 `metrics.icon.size.inline = 16`**：输入框内嵌图标（密码眼睛、重新生成、清除等 affix）、按钮内图标（含顶栏「选择配置」「设置」胶囊内图标）、行内操作与下拉 chevron，视觉尺寸 16×16；禁止 <16，禁止把 16 档误用到导航项/主图标。
  - **视觉尺寸与命中区解耦**：内联图标视觉 16 时，其可点击命中区保持 ≥32×32（或整个 affix 区 36px 高）；顶栏胶囊按钮高 `metrics.top_bar.pill_height=32`，不因图标缩小而缩小点击区。
- **即时生效、无非必要「应用/保存」按钮（强制）**：设置项变更后立即写回 Core 并热更新，不要求用户点「应用」「保存」；页面不渲染常驻的应用/保存按钮与「已保存」静态提示，保存结果用短时 Toast。仅当某一块配置的多个字段必须联动编辑、需成组校验后一次性生效时（如编辑配置弹窗的多字段表单），才在该区块保留一个主操作按钮。
- **全令牌化、零硬编码（强制）**：颜色走 `crates/theme` 语义 token（`tokens:` / `icons:`），尺寸走 `metrics:` 数值令牌（与颜色并列，同由 `kind: theme` / `global.yaml` 配置文件驱动）；UI 源码禁止裸 `rgb()`/`#RRGGBB`/散写 `px()` 尺寸。改一份配置文件即可整体改变配色与疏密。
- **侧边栏不放「返回工作区」，底部不放用户/账户信息**：不渲染「返回工作区」入口，不渲染登录用户、头像、账号名或账户齿轮；「关于与帮助」已并入「常规」页作为分页 Tab，不再单独占据导航项。
- **Tabby 控件形态参考**：设置页、配置和连接页/弹窗、连接选择器与浮层以 Tabby 截图和源码为准（参考 `D:\Workplace\Codes\tabby-ui-preview\preview\`，页面映射见 Skill `references/tabby-reference.md`）；只取「左文字 + 右控件 + 顶部分页 + anchored 下拉 + 紧凑弹窗头尾」的控件形态，不照搬其小图标/图标尺寸与左对齐平铺密度；图标统一遵循 Rabby 自有线性 SVG 分档规范（§2.3），不照搬 Tabby 图标。
- **按实际功能组织页面，不逐页复刻 Tabby**：Tabby 的分类可作参考，但 Rabby 功能较少时应合并/裁剪页面，不为对齐 Tabby 保留空页、重复页或无效控件；导航以最终功能清单为准（见 `docs/PROGRESS.md` 待办）。
- **清晰、克制、留白**：参考 Apple HIG（清晰、层次、一致性）与 Claude/Anthropic 的安静、高可读界面风格；减少装饰、减少说明文字、避免信息密度过高。
- **Tabby 表单范式**：左侧标题 + 简短说明，右侧控件；同页所有行严格对齐；长页面按语义分 Tab。
- **少即是多（渐进披露）**：页面只放当前任务必需项；少见/高级配置放次级 Tab、折叠、tooltip 或帮助，不把全部信息铺成一屏小字。
- **控件必须有效**：每个可见控件都必须对应真实 Core 配置字段或真实 UI 行为；无效果/暂时不支持的控件直接移除，不渲染假控件。
- **一致优先于个性**：同一类控件全应用复用同一组件与尺寸/间距/状态，不在页面内写死零散样式。

## 2. 布局与视觉令牌

### 2.1 令牌体系（配置文件驱动，零硬编码）

所有颜色与尺寸均为 `kind: theme` / `global.yaml` 配置文件中的令牌，UI 源码只消费令牌，不写死数值：

- **颜色 token（`tokens:` / `icons:`）**：`crates/theme` 现有 30 个语义 token（含分组卡片底色 `bg.card`）+ 可选 `icons:` 图标色板，经 `Palette` 消费。禁止 `rgb()`/`#RRGGBB` 裸色值。
- **尺寸令牌（`metrics:`）**：与颜色 token 并列的一组数值令牌，控制图标、间距、圆角、控件与行高、内容宽度、导航宽度与字号。新增/调整令牌须同步 `crates/theme`（解析/校验/默认值）、`docs/07-theme-design.md`、本规范与项目 Skill。

| metrics 令牌 | 默认值 | 用途 |
| --- | --- | --- |
| `metrics.icon.size.nav` | `24` | 主图标 / Logo / 空状态（下限 24，禁止更小） |
| `metrics.icon.size.nav_item` | `20` | 设置侧栏导航项图标（下限 16；统一 16-viewBox 线性 SVG） |
| `metrics.icon.size.inline` | `16` | 输入框 affix / 按钮内 / 行内图标（下限 16，命中区 ≥32） |
| `metrics.nav.item_height` | `42` | 导航项高度 |
| `metrics.control.height` | `36` | 输入/下拉/按钮高度 |
| `metrics.row.min_height` | `54` | 表单行最小高度 |
| `metrics.content.max_width` | `680` | 居中内容列最大宽度 |
| `metrics.nav.width` | `200` | 设置侧边栏宽度（独立于顶部标签宽度 190，圆角面板四边留白） |
| `metrics.top_bar.pill_height` | `32` | 顶栏右侧胶囊按钮高度（选择配置 / 设置） |
| `metrics.top_bar.pill_picker_width` / `pill_settings_width` | `128` / `96` | 顶栏两个胶囊按钮固定宽度（中英文不溢出，超出截断） |
| `metrics.card.padding_x` / `padding_y` | `20` / `8` | 分组卡片内边距 |
| `metrics.card.gap` | `20` | 分组卡片间距 |
| `metrics.radius.sm` / `md` / `lg` | `6` / `8` / `12` | 输入徽标 / 按钮导航项 / 卡片弹窗圆角 |
| `metrics.space.sm` / `md` / `lg` / `xl` | `8` / `16` / `24` / `32` | 通用间距刻度 |
| `metrics.text.body` / `desc` / `title` | `14` / `13` / `24` | 正文 / 说明 / 页标题字号 |
| `metrics.progress.height` | `6` | 进度条轨道/填充高度（关于页更新下载进度，共享 `progress_bar`） |
| `metrics.sftp.sidebar_width` / `sidebar_min_width` / `sidebar_max_width` | `320` / `240` / `560` | SFTP 文件侧边栏（左/右停靠）默认 / 最小 / 最大拖拽宽度 |

- 圆角仅用 `sm`/`md`/`lg` 三档令牌（胶囊/圆形仅用于开关、状态点、色点与顶栏胶囊按钮，走 `radius.full` 语义），不得各处写死其他值。
- 上表为核心基线摘要；完整 metrics 键集、默认值、校验与消费规则以 [docs/07-theme-design.md](07-theme-design.md) §2.7 与 `crates/theme` 为准。表中数值是**逻辑基准值**，最终像素受 `app.ui_scale`（界面放大模式）与 `app.font.ui_size`（界面字号）缩放，不是绝对窗口 px。

### 2.2 布局

- 设置内容列**水平居中**：`max_w(metrics.content.max_width)` + 居中（`justify_center` 或等宽左右留白），不贴导航、不横向拉满窗口。
- `PageShell` 支持可选 `pinned` 固定区：传入固定子项后，页面标题、可选说明与固定子项保持自然高度（`flex_shrink_0`，窗口较矮时不被挤压变形），其余内容进入独立的 `overflow_y_scroll` 垂直滚动区（`flex_1` + `min_h(0)`）；固定区与滚动区均保持 `content.max_width` 居中列宽。目前用于「外观 → 终端」固定预览卡布局。
- 分组卡片：把同一语义块的配置收进一张圆角卡片（`section_card` 共享组件），卡片底色 `bg.card`、边框 `border.subtle`、行间细分隔线 `border.subtle`；卡片标题 `14px semibold`，卡片之间留 `metrics.card.gap`，卡片内边距 `metrics.card.padding_x/y`。不为每一行单独套卡片。
- **设置页侧边栏采用方案 B（内嵌圆角面板，与内容区方案 A 并行）**：`settings-view` 外层以 `metrics.space.sm` 留白（背景 `bg.canvas`），左侧导航与右侧内容间保留 `metrics.space.sm` 间距；`settings-nav` 为独立圆角卡片（`bg.surface` + 四边 `border.subtle` + `radius.lg`），宽度 `metrics.nav.width`（默认 200）与标签宽度 190 解耦，条目无内部滚动条、无底部固定项与底部 spacer；选中态用柔和 `bg.active` + `text.primary`，不用满底 accent；**不渲染「返回工作区」入口，底部不渲染用户/头像/账户卡片**。设置下拉浮层无锚点兜底 x 偏移按「外边距 + 导航宽 + 间距」计算。
- 页面标题 `metrics.text.title`（字重 600），页面说明可选、1 行、`13px muted`。
- 表单行：两列 grid——左说明列 `min 260px` 自适应（标题 `14px medium`，说明 `13px muted`，最多 1–2 行）；右控件列固定宽 `320px`（宽输入 `360–420px`）；行高 `min metrics.row.min_height`，列间距 `metrics.space.lg`。
- 配置列表卡片：方案 A 的卡片外层沿用 `section_card`（内边距 `metrics.card.padding_x/y`，默认 20/8）；列表行高约 `44px`、分组头 `44px`、行内边距 `metrics.list.row_padding_x`（12px）、悬停操作按钮内图标 `16×16`（`metrics.icon.size.inline`，命中区 ≥32，间距 `metrics.list.action_gap`）；`metrics.list.card_padding`（10）仅用于卡片内部嵌套列表/紧凑局部容器的内边距，不替代 `section_card` 的 `card.padding_x`；保持行与操作按钮不拥挤、不贴边。
- 控件列：输入框/多行输入填满列宽；下拉选择框统一宽 `200px`（与配置和连接页弹窗/高级设置一致），开关、按钮、分段控件右对齐；左右边距在所有页面一致。
- 颜色、边框、阴影、悬停、聚焦、错误全部使用主题 token，深/浅色主题均需可读。

### 2.3 图标规范（强制）

- 图标按角色分档，线性 SVG，存放于 `apps/gui/src/gpu_app/icons.rs`，以 alpha mask + 主题色绘制，颜色随 `text_color` / `icons:` 令牌；尺寸与颜色不在调用点写死数字或颜色，统一使用 `ui_icon_nav`（24）/`ui_icon_nav_item`（20）/`ui_icon_inline`（16）/`ui_icon(name, tier, ...)`/`ui_custom_svg`：
  - 主图标：`metrics.icon.size.nav`（默认 **24×24**），如关于页 Logo、空状态 `ui_icon_nav(name, &p, color)` 与自定义 SVG `ui_custom_svg`（24）。
  - 设置侧栏导航项：`metrics.icon.size.nav_item`（默认 **20×20**），如 `ui_icon_nav_item(page.icon(), &p, color)`；13 项均为统一 16-viewBox 线性描边 SVG，禁止 FontAwesome 实心 512 字形。
  - 内联 / 辅助图标：`metrics.icon.size.inline`（默认 **16×16**），如输入框眼睛、重新生成、清除、按钮内、顶栏胶囊按钮（选择配置/设置）内图标、行内操作与下拉 chevron；历史 14/15px 内联图标按此档统一到 16。
  - Shell/Profile 徽标：徽标盒高 `metrics.badge.height`（20），徽标内字形用 `icon.size.inline`（16），自定义 SVG 用 `ui_custom_svg`（24），不再使用 `size*0.66` 之类的裸比例。
- **禁止 <16 的图标，禁止把 16 档用于导航项/主图标、把 20 档用于输入框内嵌、把 24 档用于输入框内嵌**；**禁止 Unicode/Emoji 字符充当图标**。
- 内联图标视觉 16 时命中区 ≥ `32×32`（或 affix 区 36px 高、顶栏胶囊按钮高 32）；导航项高 ≥ `42px`、操作按钮高 ≥ `36px`，确保图标不拥挤不贴边。**扁平整宽控件例外**：状态栏段（整段宽 70–83px、高 26px）、快捷命令芯片（高 28px）、快捷命令行（高 32px）以整段/整行点击区域为准，不受单个图标按钮 32×32 约束；独立图标按钮仍须 ≥32×32。

## 3. 控件规范

### 3.1 下拉选择（Select）
- **优先选择控件**：只要配置值是有限可枚举项（连接类型、认证方式、终端标识、默认连接类型、轮转计划、编码/行尾、主题/配色方案等），一律用下拉/分段/开关等选择控件，**不要让用户手动输入**；仅自由文本、路径、数字或开放列表使用输入框，路径/文件/目录优先配浏览/选择按钮；不支持的选项不要展示。
- 必须使用标准 anchored dropdown：紧贴触发控件下方、与控件同宽、带独立边框/阴影、最大高度滚动、选中项带 check、支持 ↑/↓/Enter/Esc 与点击外部关闭。
- 禁止按点击坐标弹出类似右键菜单的伪下拉（例如当前设置→终端的“右键行为”浮层）；禁止用下拉承载超过约 8 项无搜索的选择（超长项加搜索框）。
- 触发按钮与输入框同高（`metrics.control.height`，默认 36px），显示当前值 + 右侧 chevron，聚焦/展开状态明确；触发按钮与选项/菜单行文本统一显式设置 `metrics.line_height.body`（共享 `anchored_select` / `menu_row` 已内建），避免 `gpui_base::Button` 默认 1.0 行高裁剪 `g/y/p/q` 等字母下伸部分（如语言下拉的 `English`）。重复点击已展开的触发按钮应直接收起面板，不得因背景遮罩关闭后再次触发而“刷新”重开。实现上触发按钮在鼠标按下（mouse-down）即切换、click 激活只响应键盘/触屏，而背景遮罩占满窗口并阻断触发器命中，因此同一次按下只会打开或关闭一次，不会关闭后再被鼠标抬起事件重开；下拉面板内分组标题与选项行使用不收缩（`flex_shrink_0`）内层容器，选项超出 `dropdown.max_height` 滚动时标题保持完整高度，不会被压成细线。
- 打开/选择文件夹类路径统一使用共享基础控件 `OpenFolderField`（`gpu_app/widgets/path_field.rs`）：只读单行路径框（显示不下省略，悬停 tooltip 显示完整路径/默认路径）+ 右侧内联图标按钮（命中区 ≥32、带 tooltip/aria）；尾巴图标按钮保留原稳定 UIA id，路径只读文本暴露 `<id>-path`。动作与既有图标统一语义：**打开文件夹**（在系统文件管理器打开）固定使用 `folder-open` 图标（`OpenFolderField` 默认动作），**选择文件夹**（原生目录选择器）固定使用 `folder` 图标（`.action(OpenFolderAction::Choose)`），**导入文件**固定使用 `upload` 图标（`icons::IMPORT_ICON`，不再使用“分享”等非既有语义图标）；同一控件可通过 `.extra_action(...)` 组合选择 + 打开按钮（各自稳定 UIA id）。会话日志目录（`log-sess-dir-choose` 选择 + `log-sess-dir-open` 打开）、配置同步文件夹（`settings-config-sync-folder` 选择）、同步冲突打开配置文件夹（`settings-sync-open-profiles`）、关于与帮助的日志/配置文件夹、配置文件页、插件页与空状态全部复用该控件，不再各自拼接路径框、文本按钮或散写图标名。

### 3.2 开关（Toggle）
- 仅用于布尔项；左 label/说明、右 toggle；切换后立即生效并写回 `global.yaml`（或明确属于弹窗保存表单）。
- 禁用、只读、加载中状态需可见；不允许“能点但无效果”的开关。

### 3.3 输入框 / 多行输入
- 同页同类型输入统一宽度；数字输入带单位/范围在校验错误或说明中给出；错误红框 + 控件下方 13px danger 文案。
- 多行输入（Env、Shell 参数等）固定最小高度、可滚动，不与单行输入混用高度；路径类可配“浏览/文件夹”按钮。
- secret 字段只展示 `secret://` 引用与状态（已配置/未配置），永不显示明文。

### 3.4 Tabs
- 页面控件超过约 8 个或存在 ≥2 个清晰语义分组时，页面顶部使用 Tabby 风格 TabStrip 分页；同一层最多 2 级（页面 Tab + 弹窗 Tab）。
- Tab 标题 2–4 个汉字，内容区互不重复；Tab 切换不能重置未保存表单输入（配置和连接弹窗、MCP 表单）。
- 当前 Tab 激活态清晰（accent 下划线或 pill），Tab 行高约 38–40px、字号 ≥13px。顶部标签栏标签前显示从 1 开始的序号（弱化文字色）、不再显示配置/Shell 图标；激活标签使用 `bg.active` 背景 + `text.primary` 半粗体文本，并在标签底部增加 `metrics.tab.underline_height` 高的 `tab.selected_indicator` 指示条（亮色深绿、暗色低饱和柔和绿）；未选中标签使用 `bg.canvas` + `text.secondary` 常规字重；不改变字号/布局，确保所有内置/自定义主题（浅色、深色、彩色）下当前标签都清晰可辨（主题测试覆盖 `text.primary` 对 `bg.active` 的对比度及 `bg.active` 与 `bg.canvas` 差异）。

### 3.5 按钮与操作
- **默认不渲染「应用/保存」按钮**：设置项即时生效并写回 Core，结果以短时 Toast 提示；不显示常驻「已保存」状态文字。仅当某块配置的多个字段必须联动编辑、成组校验后一次性生效时（如编辑配置弹窗的多字段表单），才在该区块保留唯一主操作按钮（accent 填充，高 `metrics.control.height`），取消为次按钮、操作区右对齐。MCP 页「监听与认证」也已改为防抖校验即时写回，不保留保存按钮。
- **短时 Toast 反馈**：操作结果使用紧凑、自动消失的共享 notice toast，配置保存/同步/错误提示等非复制反馈显示在内容区右下角、状态栏上方（带图标与关闭按钮，信息/成功约 2s、警告约 4s、错误约 8s 自动关闭，也可手动关闭；样式走共享 `toast_surface` 与主题令牌）；终端复制成功后显示「已复制」纯文字 toast 于底部居中（背景透明、无图标/关闭按钮，约 1.6s 自动消失）；不使用常驻状态文字替代反馈，已关闭会话的过期后台响应不得弹出 `not_found` 错误 toast。
- 图标按钮内图标按角色取 `metrics.icon.size.inline`（16×16，按钮内）或 `metrics.icon.size.nav`（24×24，独立操作），命中区 ≥ `32×32`。
- 顶栏右侧应用操作为文字胶囊按钮（共享 `pill_button`）：`选择配置`（`open-profile-picker`，browsers 16px 图标 + 文案，无尾部箭头，tooltip/aria 说明 `Ctrl+Shift+P`）+ `设置`（`open-global`，gear 16px 图标 + 文案）；高度 `metrics.top_bar.pill_height`（32）、宽度 `metrics.top_bar.pill_picker_width/pill_settings_width`（128/96，全令牌化，中英文标签截断不溢出）、圆角 `radius.full`、`bg.surface` + `border.subtle`（active 用 `bg.active` + `text.primary`），两者与窗口控制按钮之间以 `border.subtle` 细竖线分隔；左侧只保留标签 + 溢出 + `+`，所有标签溢出与 `picker_button_rect` 使用同一组宽度令牌；窗口控制区还包含全屏图标按钮（`win-fullscreen`，位于 Windows 最小化/最大化/关闭之前，tooltip/aria「全屏 (F11)」）；`F11`（动作 `view.toggle_fullscreen`，可配置）进入/退出 OS 全屏，全屏时隐藏顶部标签栏、底部命令栏与状态栏，仅保留终端/SFTP 内容区，`Ctrl+L` 或 `F11` 退出全屏并恢复全部栏位。
- 危险操作（删除）需二次确认；确认弹窗与页面风格一致，不在页面塞重复入口。
- 链接/按钮有明确 hover、focus-visible 与 disabled 状态；图标按钮带 tooltip/aria label。

### 3.6 弹窗与浮层
- **模态对话窗口必须可复用**：所有弹窗/模态框（编辑配置、确认、新建分组、添加命令、选择器、密码/波特率浮层等）统一使用共享 `Dialog` 组件（`gpu_app/widgets/dialog.rs`，固定标题栏、内容滚动、底部操作栏、圆角/阴影/遮罩走令牌），**禁止各页面用原生 GPUI `div` 私自拼一套弹窗或新增专属接口**。
- 编辑配置弹窗居中、固定宽度（约 `760–840px`）、固定标题栏与底部保存/取消栏，中间内容可滚动；左侧基础信息列固定宽，右侧 Tab/字段区自适应。
- 选择器、SSH 密码、串口波特率保持顶部居中 Tabby 浮层；弹窗/浮层内不写大段说明。
- 弹窗内下拉框等浮层必须叠加在弹窗之上，不得替换或隐藏弹窗；表单/输入框/下拉/按钮/开关/分段/徽标/面板统一使用 `gpu_app/widgets/` 共享基础控件，不在页面内重复定义同类控件。

## 4. 页面与分页

- **无终端空态**：无活跃会话时使用单色极简 Tabby 风格启动器（`bg_terminal` 画布 + `menu_panel`/`menu_row` 居中操作面板，宽 `metrics.control.width`）：顶部仅 24px 单色 `terminal` 图标 + `Rabby` 字样（`text.secondary`/`text.primary`），不使用彩色 tint 图标块或 accent 主按钮；最近连接取 `recent_profiles` 最多 3 条（`history` 单色 16px 图标，点击直接打开会话），操作列依次为「新终端」（`empty-local`，`open_default_terminal`）、「配置和连接」（`empty-connections`，设置→配置和连接）、最近连接、「设置」（`empty-settings`，设置→常规）；无配置时显示「还没有配置」副标题与打开配置文件夹（tooltip 显示路径，`empty-open-folder`）/设置行；打开配置失败时在面板内显示单色告警行 + 错误信息 + 重试（`failed-retry`）/配置和连接（`failed-open-connections`）行。全部文案/颜色/尺寸走 locale 与主题令牌，无彩色强调与裸样式。
- **配置读写边界**：设置页与配置和连接页的全部配置均经 Core `profile.*` RPC 读写 `global.yaml`/Profile，保存与行级 patch 保留用户已有 YAML 注释；内置/生成的最小 Profile 与 `global.yaml` 模板不带注释（详见 [03-profile-spec.md](03-profile-spec.md)、[04-config-system.md](04-config-system.md)）。
- **原生能力边界**：日志录制是 Core 原生功能（`rabby_logging::SessionLogSink` + `session.logging` RPC + CLI `logs`），底部快速命令/输入栏是 GUI 原生功能，快捷命令数据存于 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`，经 Core `profile.*` RPC 读写 `profiles/` YAML）；终端输出触发器数据存于 Core 管理的独立 `kind: triggers` Profile（内置 `id: triggers`，与快速命令完全分离）；二者不受 `plugins.entries` 控制，不保留旧内置插件 ID/旧插件数据的迁移兼容。可安装插件仅保留 `kind: external`（独立进程）与 `kind: wasm`（Core 内嵌 Wasmtime 沙箱、无 UI 贡献）。详见 [08-logging.md](08-logging.md)、[10-plugin-sdk.md](10-plugin-sdk.md)、[03-profile-spec.md](03-profile-spec.md)。
- **设置导航**（13 项，顺序固定）：常规、外观、配置和连接、终端、配置同步、快捷键、插件、配置文件、会话日志、高亮、快速命令、触发器、MCP；「会话日志」前设分组间隔；「关于与帮助」已并入「常规」页作为分页 Tab，不再单独占导航项。
  - `常规` 顶部统一 `TabStrip` 分两页：`基础`（默认，id `settings-general-tab-basic`）与 `关于与帮助`（id `settings-general-tab-about`，完整承载原关于与帮助页内容，不重复嵌套 `PageShell` 标题；切换时释放隐藏输入焦点/下拉状态）。
    - `基础`：卡片「语言与系统」（语言、`settings-general-close-behavior` 关闭窗口时共享下拉（`app.close_behavior`：`exit` 退出程序 / `tray` 最小化到托盘，默认 `exit`，仅 Windows 显示，即时写回）、`settings-general-exit-daemon` 退出程序时关闭后台服务开关（`app.exit_daemon_on_gui_close`，默认 `true`，即时写回 `global.yaml` 并热生效）、Windows Shell 集成开关、`settings-general-autostart` 开机自启动开关；后两项仅 Windows，状态来自真实 HKCU 注册表）、卡片「启动与恢复」（`settings-window-restore-layout` 恢复上次布局、`settings-general-restore-sessions` 启动时恢复上次打开的会话 → `workspace.restore_sessions` 默认 `true`；`false` 时忽略已保存 `open_profiles`、Core 无存活会话时仅打开默认终端，Core 已存活会话仍附着）、卡片「重置」（`settings-general-reset` 恢复默认设置按钮，打开共享 `Dialog` 二次确认；将 `global.yaml` 写回无注释默认全局模板并把 `quick-commands` Profile 重置为内置默认（`clear`/`help`），保留用户创建的连接配置/用户主题与系统钥匙串秘密，经 Core `profile.save`/`profile.create` 写入并刷新 GUI；不自动重启 Core 或关闭现有会话）。
    - 窗口/界面外观项移入「外观 → 界面」；外部编辑器配置项（`app.editor` / `RABBY_EDITOR` / `EDITOR`）已彻底移除，仅保留文件夹打开。
  - `外观` 使用顶部 Tab 分三组：`界面`（`settings-appearance-tab-interface`，默认 Tab：界面字体 `settings-window-ui-font`、界面字号 `settings-window-ui-size`（显示 px 单位；仅调整 UI 文字与行高，不影响控件/图标/间距）、放大模式 `settings-window-ui-scale`（默认 100%；整体缩放控件/图标/间距/栏位/浮层，不影响终端网格与终端字体）、间隔/密度 `settings-window-density`、状态栏帧率开关 `settings-appearance-show-fps`、状态栏上下行速率开关 `settings-appearance-show-traffic`（默认关闭））、`终端`（id `settings-appearance-tab-terminal`：页面标题与 Tab 固定在顶部，预览卡紧接 Tab 下方固定显示（紧凑 6 行始终可见，`PageShell` 固定区不随控件滚动、不被压缩），下方「终端字体」「字体样式」「光标」三张卡片进入独立垂直滚动区，不改变 `content.max_width` 居中内容列宽；卡片内控件含终端字体、字号（显示 px 单位）、连字、正常/粗体字体粗细下拉、行间距、光标形状下拉（方块/竖线/下划线）、光标闪烁开关。预览与终端共用同一字体解析：`terminal_layout::terminal_font_spec`（`effective_terminal_font` + 回退链 + 连字 + 正常/粗体字重 + 行高）+ `TerminalMetrics::measure`（`resolve_mono_family` 的已安装且等宽校验与 Cascadia/Consolas 回退、CJK/emoji `FontFallbacks`，并按实际字体 shaping 计算 cell 宽/行高，不再使用裸字体族或近似宽度）；预览样例明确区分正常字重（`$ ls -la`、文件元信息、当前界面语言 i18n 样例句，zh-CN 中文 / en-US 英文）与粗体字重（用户名、高亮文件名、`> ` 提示符），固定保留中文 + 符号/emoji 回退与 `=>`/`!=` 连字样例行、ANSI 绿/黄/青/品红颜色与光标形状/闪烁；预览顶部摘要显示当前解析后的字体族、字号、正常字重、粗体字重与行高（中英文 locale，tokens 字号/颜色）。字体本身缺少对应字重面时按字体实际能力渲染，不伪造字重；修改字体/字号/行高/连字/字重/光标后经乐观更新立即反映到预览）与 `配色方案`（`settings-appearance-tab-colors`：主题模式、当前配色预览、深色/浅色 Tab、主题卡片与「导入主题」入口，不重复页面标题；配色预览同样使用终端字体解析与实测 cell/行高）；切换外层 Tab 释放隐藏输入焦点并清理下拉/快捷键捕获状态。
  - 字体下拉：终端字体与界面字体枚举系统已安装字体（Windows 读取 HKLM/HKCU `Fonts` 注册表项并缓存，去重排序；常见等宽/界面字体置前，当前配置值保留在首项/系统默认后，非 Windows 或读取失败回退内置精选列表），长列表在下拉面板内可滚动。
  - 主题导入：`配色方案` Tab 页头操作按钮 `settings-theme-import`（原生单文件选择器，支持 `.yaml`/`.yml`/`.json`；Windows 使用精确文件类型筛选 `Theme files (*.yaml;*.yml;*.json)`（不再出现通用文件大类/“所有文件”大列表），其他平台回退共享选择器并在读取前做扩展名/文件名校验与规范化，严格校验/转换规则见 docs/07 §10）；与内置或已有配置冲突时显示共享 `Dialog`（id `theme-import-dialog`，含主题名与预览，按钮 `theme-import-overwrite` / `theme-import-rename` / `theme-import-cancel`），保存经 Core `profile.create`/`profile.save` 并立即热加载到主题列表；失败（含语法/schema 校验失败）以本地化明确错误提示且不写入 Core。
  - Shell 集成：资源管理器目录/目录背景右键「Open Rabby here」调用当前 GUI `--open-dir <目录>`；已有 GUI 窗口时经本地 GUI 握手 socket 在现有窗口新开终端并置前，未运行时启动 GUI 后在目录打开终端；Core 选择默认终端 Profile 时要求其为本地终端（local），若默认是 SSH/WSL/串口/Telnet 等则回退到检测到的本地 PowerShell/CMD，并仅对本次会话覆盖 `cwd` 为所选目录。
  - `配置同步`：真实 Core 同步页（见 [14-config-sync.md](14-config-sync.md)），无占位信息卡。顶部共用 `feature_master_switch`「启用配置同步」（`sync.enabled`，稳定 id `settings-sync-enabled`；启用前校验当前模式必填项，非法就地报错不落盘）；卡片「同步设置」含同步方式下拉（同步文件夹 / WebDAV → `sync.mode`，`settings-sync-mode`）与自动同步开关（`sync.auto_sync`，`settings-sync-auto`）；卡片「同步文件夹」（`mode: folder`）含统一 `OpenFolderField` 路径控件（`settings-config-sync-folder`，目录选择写回 `sync.folder`）；卡片「WebDAV」（`mode: webdav`）含 URL、用户名、远端路径输入框（防抖校验后精确 patch，非法值不落盘且不回显值）；独立卡片「WebDAV 密码」为简洁密码块：同一行掩码只写输入框 +「保存」按钮（`settings-sync-password-save`，输入为空或保存中禁用，经 `sync.setPassword` 写入 OS 钥匙串，保存后清空输入、不进入 YAML/日志/提示），下方单行显示状态点（已保存到系统钥匙串/尚未保存密码）与简短说明；卡片「同步状态」含「立即同步」按钮（`settings-sync-now`，`sync.run`，运行中禁用并显示「正在同步…」）、阶段状态点与文案（未启用/空闲/同步中/同步完成/存在冲突/同步失败）、上次同步 UTC 时间、最近上传/下载/删除本地/删除远端统计、错误码与错误信息；存在冲突时显示「冲突文件」卡片（逐文件提示双方均已保留、提示手动使两侧一致后重新同步，并附统一 `OpenFolderField` 形式的打开配置文件夹控件 `settings-sync-open-profiles`）。全部控件即时生效、无保存配置按钮，写回经 Core `profile.save` 保留注释；卡片/表单行/控件/图标/令牌全部复用共享组件与主题令牌。
  - 删除 `保险库（Vault）`、`Shell`、`SSH` 占位页面（无真实配置项）；对应导航、locale、测试同步清理。
  - `会话日志`：页面顶部统一风格功能总开关卡片（「启用会话日志」，字段 `logging.sessions.feature_enabled`，默认 `false` 默认禁用，稳定 id `settings-logging-enabled`；关闭后隐藏其下 Tab/卡片/会话绑定内容且状态栏录制段不渲染，保留原有 sessions 子配置，重新开启恢复）；开启时顶部 Tab 分页——`录制与轮转`（合并原录制与轮转两页：默认开启会话日志、时间戳、格式下拉（默认 `text`，可选 `raw`/`jsonl`）、时区下拉、记录终端输入；文本/jsonl 格式下显示「跳过空行」与「去掉颜色渲染符号」二选一下拉（去掉/不去掉，`logging.sessions.strip_ansi` 默认去掉，`raw` 下隐藏）；同页包含原轮转与保留设置：目录使用统一打开文件夹路径控件 `OpenFolderField`：只读路径 + 选择文件夹图标按钮 `log-sess-dir-choose` + 打开日志文件夹图标按钮 `log-sess-dir-open`（按配置路径或默认 sessions 目录打开到文件管理器），轮转计划下拉、单文件上限、最多文件数、保留天数、压缩；已移除无效的「记录环境变量」开关及 `logging.environment` 字段）、`会话绑定`（按用户分组/会话设置「默认录制」开关）；通过注释保留 patch 写回 `global.logging`，数字/枚举校验失败就地报错不落盘。
  - `高亮`：页面顶部统一风格功能总开关卡片（「启用高亮」，复用 `logging.highlights_enabled`，默认 `false` 默认禁用，稳定 id `settings-highlights-enabled`；关闭后隐藏其下 Tab 内容且终端高亮不生效、Core 卸载所有会话高亮中间件）；开启时顶部 Tab 分页——`高亮组`（内置「默认」方案缺省含 8 条内置规则：IPv4、版本号、ERROR/WARN/INFO/DEBUG、时间戳、十六进制地址，可直接编辑/删除/恢复；「恢复内置规则」按钮 `settings-highlights-restore-builtin` 只还原内置默认方案与内置规则，不影响用户自建方案与规则；多个命名方案支持新建、行内改名（方案行编辑按钮切换 check/输入框，Enter/完成结束，输入经保存队列防抖持久化；默认组同样支持行内改名）、复制（名称追加本地化「副本」`hl-group-copy-*`）、删除确认（`PendingPanelDelete` + 共享 `Dialog`）与唯一默认星标（写回 `logging.highlight_default_group`）；当前默认的命名方案不可删除；规则编辑为独立创建/销毁的副本，取消不落盘；规则支持 `regex`/`literal`、`case_sensitive` 默认关闭、`whole_word` 仅文本（`\b...\b`）、粗体/下划线/颜色（前景/背景可清除）、作用域与优先级；规则列表与快速命令/触发器共用统一表头与列宽组件（示例/名称/匹配内容/启用/操作；名称固定宽度、内容弹性截断、启用与操作列固定供表头对齐），行内容为「示例 `Aa` 样式预览 + 名称 + `.*` 正则徽标/拒绝警告 + 等宽匹配内容 + 启用开关 + 编辑/删除」，规则顺序即优先级并占用命中区间（不提供上移/下移）；新增/编辑规则弹窗含 `hl-d-case`、`hl-d-whole`（仅文本显示）、`hl-d-fg-clear`/`hl-d-bg-clear` 清除色与 `Aa 192.168.1.1` 实时预览，空/超 512/非法正则/unsafe regex 就地报错并禁用保存）与 `会话绑定`（无顶部搜索框，与其它模块统一使用分组卡片列表；每个 profile 行包含方案下拉框 `hl-bind-session-<id>`（「★ 默认方案」或命名方案，profile 未启用时禁用）与启用开关 `hl-bind-enable-<id>`；默认全部关闭，开关与方案绑定写入 `logging.highlight_enabled_profiles` / `logging.highlight_bindings`，即时生效到已打开会话）；保存写回 `logging.highlights`、`logging.highlight_groups`、`logging.highlight_default_group`、`logging.highlight_default_name`、`logging.highlight_enabled_profiles` 与 `logging.highlight_bindings`。终端高亮只由 Core 流式注入 SGR，GUI 终端渲染不再做二次 paint-time 叠加（日志展示层叠加渲染模块保留）。
  - `快速命令`：页面顶部统一风格功能总开关卡片（「启用快速命令」，写回 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`）的 `enabled` 字段，默认 `false`（默认禁用），稳定 id `settings-quick-commands-enabled`；关闭后隐藏底部命令栏、状态栏「快速命令」按钮与底部预留空间，零残留；已打开终端即时同步，保存的命令组与按 Profile 记忆的展开状态保留，重新开启恢复；`Ctrl+L` 等打开命令栏行为安全无操作）；开启时顶部固定「换行符」设置卡片（`newline` 下拉：自动检测（默认）/ `\r`（串口）/ `\r\n`（Windows）/ `\n`（Unix），自动检测规则：串口 → `\r`、本地 bash/zsh → `\n`、其他本地 shell → `\r\n`、SSH → `\n`、WSL 遵循其 shell、Telnet → `\r\n`；即时写回 Profile），其下顶部 Tab 分页——`命令组`（多命令组新建/行内改名（输入即保存，Enter/完成结束）/复制（名称追加「副本」）/删除确认/默认星标（有且仅有一个★）、默认组可重命名不可删除；组内命令列表与高亮/触发器共用统一表头与列宽组件：名称、命令内容、启用开关、操作（复制/编辑/删除；不提供上移/下移），命令行统一「左侧名称（休眠时淡化并显示「休眠中」徽标）/ 中间命令预览 / 右侧启用开关+复制+编辑+删除」，空状态提示；命令/组 ID 自动生成不展示）与 `会话绑定`（按用户分组/会话绑定命令组，无顶部搜索框，未命中回退默认组）；设置页「添加/编辑命令」与底部命令栏共用同一个快速命令弹窗（名称输入框 + 多行命令输入框 + 「发送时自动换行」复选框（默认勾选）+ 转义提示 `\r \n \t \xNN \sNNN`；取消/确定，名称和内容非空才能保存；编辑保留 `confirm`/`params` 等未编辑字段且不改变休眠状态；从命令栏进入时保存到当前会话所属命令组，保存后返回运行模式）；底部命令栏按当前会话 Profile/配置分组解析命令组（含内置与 SSH 导入 Profile 的手动绑定）并过滤休眠命令、未命中回退默认组；底部按钮行固定高度（左：当前命令组下拉切换，即时刷新并持久化绑定；中：命令按钮，悬停显示完整命令，点击按解析/换行/串口节奏发送；无命令显示空状态；右：+ 添加命令 / 管理（切换为编辑/删除行，完成后返回运行模式）；命令编辑输入区在底栏可见时始终展开，不再提供「发送命令」切换按钮）。
  - `触发器`：页面顶部统一风格功能总开关卡片（「启用触发器」，写回 Core 管理的 `kind: triggers` Profile（内置 `id: triggers`）的 `enabled`，默认 `false`（默认禁用），稳定 id `settings-triggers-enabled`；关闭后隐藏其下 Tab/列表并保留配置，待发送延时全部取消）；开启时顶部 Tab 分页——`规则`（规则列表与高亮/快速命令共用统一表头与列宽组件：名称 / 匹配内容（多行仅首行 + `↵`）/ 发送内容（过长省略）/ 启用开关 / 操作（编辑、删除，不提供上移/下移；行内图标 `icon.size.inline` 16×16 且命中区 ≥32 并带 tooltip）；「添加规则/编辑规则」复用共享 `Dialog`（`DialogWidth::Large`）：名称（留空保存时从匹配内容首行截取）、匹配类型（纯文本/正则分段）、多行匹配内容、匹配起点（行首默认/任意位置分段）、区分大小写/仅匹配完整行/每会话仅一次（默认关）、16 种预设 anchored 下拉（套用只替换匹配内容与正则类型，保留名称与发送内容）、发送前延时（0–60 秒）、多行发送内容、控制键插入（Ctrl+C/Ctrl+D/Ctrl+Z/Ctrl+\\/Ctrl+]/Esc/Tab/Enter/DEL 点击插入到光标处）、可用命名捕获组列表（点击插入 `${name}`，无捕获组提示「该匹配内容没有捕获组」）、未声明变量红色提示、底部测试匹配面板（输入粘贴输出实时命中/捕获组；勾选仅完整行时自动补换行；与运行时共用同一编译与扫描器）；保存校验失败就地报错并禁用/拒绝关闭）与 `会话绑定`（按用户分组/未分组/内置/SSH 导入虚拟分组列出可绑定终端 Profile，无顶部搜索框，每行右侧开关按 profile 单独启用，默认全部关闭；仅开启仍不生效，需总开关 + profile 开关 + 规则开关三层全开）。
  - **五页功能总开关**：会话日志、高亮、快速命令、触发器、MCP 五页顶部共用同一 `feature_master_switch`（`section_card` + `FormRow` + `toggle_switch`，无卡片标题，左标题+一行精简说明、右开关）；五个服务默认均为禁用状态（`false`），首次进入页面只显示总开关卡片，需用户手动开启；关闭时页面除该卡片外不渲染子 Tab/卡片/列表；MCP 关闭时页面只显示总开关且 Core 停止监听；状态栏被关闭的原生段按固定顺序省略不占位（见「状态栏与底部命令 dock」）。
  - **统一会话绑定列表**：会话日志、高亮、快速命令、触发器、MCP 五页对应的 Tab 统一命名为「会话绑定」，共用 `panel_binding_list` 统一样式：顶部仅保留右对齐的控件列名（控件列统一 200px，不显示重复的「分组 / 会话」表头）；每个分组为独立圆角卡片（可点击左侧箭头折叠/展开分组，分组标题行含箭头 + 色点 + 加粗名称 + 右侧控件，子会话行与分组名称左对齐、无树状连接线、悬停底色）；所有可悬停行必须具备稳定元素 ID，确保鼠标移入/移出立即重绘高亮；下拉与开关在统一控件列内右对齐；独立全局开关（如 MCP 允许未分组/临时会话）使用同宽控件列的 `panel_binding_setting_row` 卡片行对齐。五个绑定页均显示用户分组、未分组以及**内置（`__builtin__`）与从 `~/.ssh/config` 导入（`__sshconfig__`）虚拟分组**及其中真实 Profile（不含合成模板行）；这两类虚拟分组默认不启用/不绑定（高亮与快速命令默认关闭/回退且必须显式开启 profile 开关后才生效；高亮未启用时方案下拉禁用；触发器、日志与 MCP 开关默认关闭，不被全局默认录制/临时会话开关自动放行），必须用户手动开启或绑定后写入配置并生效。
  - `快捷键` 页：每行动作展示自定义绑定 chip（可添加、删除；删除写回 `keymap.bindings`）与内置默认 chip（可删除/禁用，写入 `keymap.disabled_bindings` 并隐藏，重新添加捕获同一默认键时恢复默认）；默认表含 `terminal.copy`（`Ctrl+Shift+C`、`Ctrl+Insert`）、`terminal.paste`（`Ctrl+Shift+V`、`Shift+Insert`）与 `terminal.ctrl_c`（`Ctrl+C`，智能复制/中断：终端聚焦且有选区时复制并清除选区、不发送 `0x03`，无选区发送 `0x03`，文本输入框聚焦时保留原生 Ctrl+C）；删除按钮命中区 ≥32px、图标使用 `metrics.icon.size.inline`（16×16），悬停呈 danger 色；写回 `global.yaml` 保留注释。
  - `配置文件` 原始 YAML 编辑页不显示页面说明与「显示默认值」按钮；YAML 编辑框随窗口可用高度自适应拉伸（标题/状态栏固定，编辑框占满剩余高度），加载时隐藏所有 YAML 注释（保留引号/块标量内的 `#`）；底部一行左侧为统一打开文件夹路径控件（`settings-config-open-folder`，显示并打开 global.yaml 所在配置目录），右侧为「保存并应用」。设置左侧导航栏不出现内部滚动条。
- **关于与帮助（常规 → 关于与帮助 Tab）**：移除顶栏帮助浮层与独立帮助模块；作为「常规」页的第二个分页 Tab，集中展示应用图标/版本号/检查更新与自动更新开关（`settings-about-auto-update` 写回 `app.auto_update`；`settings-about-check-update` 手动检查并绕过 24 小时节流；发现新版本时在应用卡片内展示更新状态行 `settings-about-update-status`：`settings-about-open-release` 查看更新、`settings-about-download-update` 下载更新；下载中显示 `settings-about-progress` 共享 `progress_bar` 与百分比、`settings-about-cancel-download` 取消；校验中显示校验状态；完成校验后显示 `settings-about-install-update` 安装并重启与 `settings-about-discard-update` 取消并清理；失败时显示可理解错误与 `settings-about-retry-download` / `settings-about-retry-install` 重试；安装中显示退出提示并禁用检查按钮）、诊断日志（启用、日志级别下拉、日志文件位置使用统一打开文件夹路径控件 `settings-about-open-log-folder`；应用日志固定保留 5 × 1 MB 轮转）、GitHub 仓库/报告问题/更新日志链接，以及本地配置卡片中统一路径控件形式的配置文件夹入口（`settings-about-config-folder`，显示并打开配置目录）；保留原有全部 UIA id 与行为。
- **MCP 页**：页面顶部统一风格功能总开关卡片（「启用 MCP 服务」，复用 `mcp_server.enabled`，默认 `false` 默认禁用，稳定 id `settings-mcp-enabled`；关闭后页面只显示该总开关卡片，隐藏顶部 Tab 与全部卡片/状态块，Core 停止监听并保持禁用；开启时联动写回 `enabled: true`、`transports` 同时包含 `stdio` 与 `streamable-http`、`auto_start: true` 并补全有效 64 位 Token）。开启时顶部 Tab 分页（3 个）——`基本`（卡片 1「MCP 服务」：状态块含状态点/状态文字、右侧「当前连接 · N」按钮、端点地址与「启动服务 / 停止 / 重启」按钮及可操作失败提示；卡片 2「监听与认证」：监听地址与监听端口分开输入（默认 127.0.0.1 / 8787）、`allow_non_loopback`、认证 Token 默认 64 位随机值并仅显示首尾各 4 位，眼睛按钮内嵌输入框 affix、重新生成按钮位于输入框外；卡片 3「客户端接入」：共享分段控件在 `HTTP（常驻服务）` 与 `stdio（子进程）` 间切换，分别展示标准 `mcpServers` JSON 配置预览（HTTP 为 `type: http` + `url` + `Authorization: Bearer <token>`，token 遵循显隐状态；stdio 为 `command: rabby` + `args: ["mcp", "--json"]`，无需 Token 或监听）与随分段切换的简短提示及「复制配置」按钮；stdio 默认始终可用，不占 GUI 开关）、`访问控制`（网络访问 allow/deny/hosts/origins/trusted_proxies、工具权限 4 组开关（关闭写 deny）、限额 max_body_bytes/max_concurrent/request_timeout/rate_limit，各保留一行简短说明）、`会话绑定`（统一分组卡片开关表 + 对齐的未分组/临时会话开关卡片行）。服务支持启动/停止/重启与端口占用等失败态提示；「当前连接 · N」打开弹出窗口展示客户端、访问地址、已连接时长、最近活动与请求数（Core 仅记录认证请求的 IP/User-Agent，不落 Token/请求体）。**MCP 页即时生效特例**：全页不渲染常驻保存按钮或「已保存」静态文字；「监听与认证」的监听地址/端口、允许非回环、Token 以及访问控制列表/限额/工具组/会话绑定等单字段均在防抖校验后即时写回 Core，校验失败就地红框/错误文案且不落盘，成功以短时 Toast 提示并按需刷新 HTTP 服务状态；监听地址与端口在表单层拆分输入、合并为 `bind` 后按单字段联动校验（无独立保存按钮）；Token 可为 `secret://` 引用或 64 位高熵 base64 明文，校验失败绝不回显明文。
- **顶部栏布局**：左侧为会话标签 + 溢出按钮 `tab-overflow` + `new-default-tab`（`+`）；右侧为「选择配置」胶囊（`open-profile-picker`）、「设置」胶囊（`open-global`）、细分隔线及 Windows 窗口控制按钮（`win-min`/`win-max`/`win-close`），空余标题区可拖拽窗口。标签前显示 1 开始的弱化序号、不显示配置/Shell 图标；选中标签使用 `bg.active` 背景 + `text.primary` 半粗体文本，底部带 `metrics.tab.underline_height` 高的 `tab.selected_indicator` 指示条；未选中标签使用 `bg.canvas` + `text.secondary` 常规字重；不改字号/布局；标签 tooltip 为 `{name} · {type}`。标签溢出与选择器触发矩形均由同一套动作宽度/间距令牌计算。
- **标签重命名与统一名称**：双击标签或按 `F2` 打开共享 `Dialog`（`tab-rename-dialog`，`DialogWidth::Small` + `InputBoxStyle` 输入框 `tab-rename-input`，聚焦层 `TabRenameDialog`，Esc 关闭/Enter 提交）；输入为会话级显式显示别名（≤128 字符、无控制字符，空值清除别名恢复自动命名），经 Core `session.rename` 写入并广播 `session.renamed`。标签名、重命名弹窗与终端 a11y 均消费 Core 解析的同一 `display_name`（显式别名 > Profile 名 > Profile id；OSC 控制台标题仅作为 `terminal.titleChanged` 观察事件，不覆盖显示名，避免 cmd.exe/powershell.exe 路径替换 Profile 名）；状态栏身份块 `status-identity` 只显示状态点 + 状态文案，不显示会话显示名；`TabRenameDialog` 不持久化到标签位。Profile 改名时 Core 刷新该 Profile 未设别名会话的默认显示名并广播事件，GUI 同步更新标签。
- **底部命令栏显隐持久化**：底部命令栏显隐状态与常驻输入区高度按终端 Profile 记忆，保存在 quick-commands Profile 的 `ui.expanded_profiles`/`ui.input_heights`（统一经 Core `profile.save` 写回，已打开命令栏即时刷新）；输入区始终展开、默认高度 140px、范围 96–480px，按钮行高度固定；输入区中按 Enter 发送 / Shift+Enter 换行 / ↑↓ 翻看每标签页内存最多 50 条历史 / Esc 隐藏整个底栏并恢复终端焦点；发送复用与保存命令相同的换行检测、转义解析与串口节奏。日志录制开关由 Core 持久化到 `runtime-state.json` 并按同一 `session_id` 恢复（见 docs/08）。
- **设置主视图（不占用标签位）**：设置页是主内容区的显式视图状态（`MainView::Terminal | MainView::Settings`），不渲染「设置」标签，不占标签栏宽度/溢出/切换/持久化/恢复逻辑（标签栏始终只包含会话标签）。顶栏「设置」胶囊打开设置视图替换主内容区；`Esc` / `Ctrl+W` / 点击任意终端标签返回原终端画面（会话不重连，布局、滚动位置与输入焦点保持；`Ctrl+W` 在设置视图只返回、不关闭终端标签）。设置视图内弹窗/下拉/焦点层/IME 仍按原层级逻辑处理。
- **顶部栏配置选择器**：按配置页一致的分组展示（最近 / 未分组 / 用户分组父子路径 / 从 ~/.ssh/config 导入 / 内置）；内置分组包含四个只读模板入口（SSH 连接 / Telnet 会话 / 串口连接 / 原始套接字连接，选中后打开新建配置弹窗并预选对应模板，不会用空端点连接）；在设置页（含配置和连接页）打开时保持当前设置页不切换，选择器仅作为浮层叠加，取消后停留在原页面；选中任意配置后立即在标签栏新建会话标签并以「正在连接…」状态发起连接（同一配置连接中仅聚焦已有标签，禁止重复排队）；连接/失败日志与重试/「打开配置」直接显示在该新标签页的统一连接文本流内，成功后就地替换为真实会话。选择器不提供打开配置文件夹入口（也不保留底部操作栏；配置文件夹入口集中在设置→关于与帮助与配置文件页的统一路径控件）。
- **连接选择器与浮层交互**：顶部居中「选择配置或输入地址」选择器为 Tabby 浮层风格，无全屏暗色遮罩、页面保持可见；选中行高亮 + `BACKSPACE` / `ENTER →` 键位徽标（允许该键位徽标与设置→快捷键页展示键位）；选择器不提供右键菜单。输入非空时追加快速连接行，支持 `ssh user@host[:port]` 等快速连接（解析与默认类型见 [03-profile-spec.md](03-profile-spec.md)）；SSH 缺密码时弹出顶部浮层密码框（可勾选记住密码写入系统 keychain，默认不记住；明文在提交/取消/关闭后销毁，不进入日志/错误），选择无波特率串口时弹出顶部浮层波特率选择（110–1500000，默认选中 115200）。「设为默认终端」入口在设置→配置和连接页顶部「新标签页的默认配置」下拉维护（写回 `workspace.default_profile`）。
- **配置和连接页**（真实 Core 数据）：
  - 顶部：`新标签页的默认配置`（即「设为默认终端」入口）下拉（写回 `workspace.default_profile`；未配置时显示实际选用的具体 Shell）、筛选框、`+ 新建` 下拉（新配置 / 新建分组）。顶部卡片中两行之间由 `section_card` 插入细分隔线，筛选/新建行自身使用与 `FormRow` 一致的上下 `row.padding_y`，分隔线与筛选输入框/新建按钮保持间距、不贴边也不遮挡。
  - 列表：未分组 / 用户分组（支持父子分组与折叠、编辑、删除）/ 从 `~/.ssh/config` 导入 / 内置；行内悬停直接显示启动、克隆、隐藏/显示（黑名单）、删除图标（只读项不显示编辑/删除）；隐藏项降低透明度但保留在列表，选择器/最近过滤。`内置` 分组另固定显示四个只读模板行（SSH 连接 / Telnet 会话 / 串口连接 / 原始套接字连接，无附加说明文案、可搜索、复用同一行控件），点击行或启动/克隆按钮都会打开「新建配置」弹窗并预选对应模板，不会直接用空端点连接；Windows 的 `Git Bash` 与 `Bash` 只保留 Git Bash 一项、非 Windows 只保留 Bash 一项。
  - `高级设置` 页：最近配置数量（`profiles.show_recent`）、显示内置配置（`profiles.show_builtin`）、Windows 终端标识（`profiles.terminal_identification`）、默认快速连接类型（`profiles.default_quick_connect`）、按连接类型的全局默认值；分组默认值在分组编辑弹窗中维护。
  - 新建弹窗：模板选择（SSH / Telnet / 串口 / 原始套接字，原始套接字复用 Telnet 连接类型）或复制已有配置；保存时校验命名并生成唯一 id。
  - 分组弹窗：名称、父分组（禁止成环）、图标、颜色、分组默认值（新建分组需保存后再设置）。
  - 编辑弹窗：左侧基础信息（名称/分组/图标/颜色/禁止动态标题/会话结束行为/连接后清空终端）；右侧按类型分 Tab，控件与 Tabby 对齐：
    - SSH：`通用`（连接模式直连/代理命令/跳板机/SOCKS 代理/HTTP 代理及条件字段 + 主机/端口/用户名 + 认证方式 + 钥匙串密码设置/忘记 + 私钥路径列表）、`端口`（本地/远程/动态端口转发与描述）、`高级设置`（X11 转发/Agent 转发/跳过 MoTD/Banner/复用会话/记住当前目录/终端类型/保活间隔/次数/准备超时）、`加密方法`（Ciphers/Key exchange/HMAC/Host key/Compression 多选）、`色彩`（配色方案选择器）、`登录脚本`（Expect/Send + Exact/Regex/Optional 菜单 + 新建项/删除）、`输入`（退格键模式）。
    - Local：`通用`（命令行/argv 切换、以管理员身份运行、cwd + 文件夹选择按钮、环境变量；未输入命令行时保留已有 Shell 预设）、`色彩`。
    - WSL：`通用`（发行版/用户/Shell 预设/程序/参数/cwd/env）、`色彩`。
    - Serial：`通用`（设备/波特率 + 流处理输入模式/输入换行符/输出模式/输出换行符）、`高级设置`（数据位/停止位/校验/流控开关/慢速发送）、`色彩`、`登录脚本`、`输入`。
    - Telnet：`通用`（主机/端口 + 流处理输入模式/输入换行符/输出模式/输出换行符）、`登录脚本`、`输入`。
  - 弹窗/浮层遮罩必须调用 GPUI `occlude()` 阻断鼠标命中，弹出的对话框打开时主界面控件不可被点击穿透（含无暗色遮罩的选择器/下拉浮层）。
  - 密码只通过`secret://`引用与系统钥匙串设置/忘记，明文字段使用掩码输入并在提交/取消/关闭后销毁，不进入日志或错误文案。
- **常规设置页**：删除空分组/空说明块（如终端页仅说明的“渲染”区）；所有控件落入统一 FormRow。
- **终端设置页**：键盘分组提供「输入时滚动」（`scroll_on_input`）与「有输出时滚动」（`scroll_on_output`）开关；关闭「有输出时滚动」后可在查看历史日志时保持当前位置，不被新输出拉到底部。鼠标分组提供右键行为（`right_click`）与中键粘贴（`paste_on_middle_click`）；剪贴板分组提供「选中时复制」（`copy_on_select`）、「多行粘贴前确认」（`warn_on_multiline_paste`，默认 true）、「粘贴时修剪空白」（`trim_whitespace_on_paste`，默认 true）、「括号粘贴」（`bracketed_paste`，默认 true，仅在终端实际开启 DECSET 2004 时注入 `ESC[200~`/`ESC[201~`），全部即时写回 `global.yaml` 保留注释。所有剪贴板粘贴入口（快捷键、右键模式、中键、右键菜单、GPUI 原生 `EntityInputHandler::paste`）统一归一化换行为 `CR`、按 Tabby 规则 trim，并在归一化后含换行且 `warn_on_multiline_paste` 为 true 时弹出共享 `Dialog`（id `paste-confirm-dialog`，显示行数与最多 1000 字符预览，取消/粘贴按钮 id `paste-confirm-cancel`/`paste-confirm-confirm`，Enter 确认 / Esc 取消；根捕获层独占按键并阻止穿透，确认前复查会话仍有效/在线，取消不修改终端，不记录粘贴内容）；IME 与底部快速命令栏不走该确认逻辑。缓存分组提供「单个终端缓存行数」（`terminal.scrollback_lines`，默认 `10000`，范围 `1000–100000`，整数校验、即时写回 `global.yaml` 保留注释；对新打开终端生效，已打开会话保持原容量；稳定 id `settings-terminal-scrollback`）。终端内容区右侧提供悬浮轻量垂直滚动条（参照 Tabby 约 10px 宽，使用 `metrics.scrollbar.width`，距内容区右缘 `metrics.space.md` 悬浮内嵌，圆角胶囊形滑块/轨道，滑块 `border.strong`、轨道 `border.subtle`；仅保留历史时显示，滑块尺寸与位置由 Core 权威历史行数（`TerminalDelta.history_len` / `session.history.total_lines`）实时驱动，反映 `offset / history_len`，支持点击轨道与拖动滑块跳转并在完整历史加载后保持目标偏移，颜色/尺寸全部走主题 tokens）；不渲染「已回滚 N 行 / 回到底部」浮动指示条。终端内检索为圆角悬浮栏（稳定 id `term-search-input`、`term-search-case`（Aa 区分大小写）、`term-search-word`（ab 全字匹配）、`term-search-regex`（.* 正则）、`term-search-status`、`term-search-prev`/`term-search-next`/`term-search-close`，无选区/替换入口），检索 Core 完整保留历史 + 当前可见网格，默认不区分大小写，循环导航并滚动到当前匹配、高亮全部匹配并区分当前匹配（`StatusWarning` / `AccentPrimary`）；栏右侧按 `metrics.space.md + metrics.scrollbar.width + metrics.space.sm` 避让悬浮滚动条，不与其重叠。
- **统一连接/重连文本流（终端风格，无弹窗卡片）**：初始打开（pending 占位）及 SSH / 串口 / Telnet 的 `Starting` / `Reconnecting` / `Disconnected` / `Failed` 状态统一在终端内容区以终端背景 + 终端等宽字体/字号（`terminal_font_spec`）左对齐逐行输出连接日志，不再使用居中卡片或单独重连浮层，与状态栏状态/重连按钮保持同一套状态语义；初始连接显示「正在连接 <name>…」或目标，重连追加「正在重新连接…」及 Core `session.connectProgress` 阶段行（建立连接、SSH 握手、主机密钥指纹、认证方式、私钥/Agent 尝试、打开会话、连接成功/失败原因，失败使用 danger 色），日志保留最近尝试历史并显示当前终端可视行数内的最新记录（容器可滚动），失败/断开后在末尾动态显示「按任意键重新连接」提示；非保留失败占位标签在流末尾显示共享按钮「重试 / 打开配置」。**初次连接失败**也进入同一 Failed 可重连状态（Core 返回保留的 Failed 会话 `details.session`，GUI 原地将占位标签转为 Failed 标签）；`ssh_secret_error` / `ssh_auth_failed` 仍优先密码弹窗，提交后走同一 `reconnect_session`/`session.reconnect` 流程（认证失败在弹窗内重新提示），取消或其它失败进入 Failed 可重连状态。本地终端（Local：pwsh/cmd/shell 等）与 WSL 不显示连接文本流/连接阶段提示/状态栏状态块或重连段/右键重连且不响应任意键重连，初次打开直接显示空白终端画布、不记录连接日志，`reconnect_session` 直接拒绝；若本地终端真正启动失败仍显示最小错误提示。连接文本流仅用于远程 SSH / 串口 / Telnet。连接流/终端获得焦点（含失败后无终端挂载时的 root 焦点）且无输入框/弹窗/菜单/浮层/设置/选择器占用时，任意按键触发与状态栏「重新连接」按钮、终端右键菜单「重新连接」相同的 `reconnect_session` 流程（优先于 Ctrl+C/滚动等终端快捷键；重连中/已请求时吞掉按键并忽略重复触发；不抢其他输入焦点）。**状态栏「重新连接」按钮行为（对齐 Tabby）**：`Connected` / `Disconnected` / `Failed` 均启用（`Connected` 点击同样先断开旧传输再经 factory 重连，不是空操作；hover 提示「断开并重新连接当前会话」），`Reconnecting` 或手动请求待处理时禁用（muted、无点击、提示「正在重新连接…」）；终端右键菜单「重新连接」对可重连类型在 `Connected` 也提供并走同一流程。重连过程中保留旧输出/错误与进度日志，仅重置 Tabby 对应终端协议模式（鼠标跟踪/括号粘贴）；**仅在新连接成功且会话打开后**按 Tabby `clearServiceMessagesOnConnect` 处理：SSH 默认清空终端视口与滚动历史（本地与 Core，呈现全新登录画面），串口/Telnet 默认保留旧输出与历史（Profile 显式 `clear_service_messages_on_connect` 覆盖）；标签、session id、会话日志录制状态保持不变。连接流只使用终端字体解析与共享 token/metrics（终端背景、文本/成功/警告/危险/强调色、间距令牌），不新增图标、裸色值/斜体；数据来自 Core `session.connectProgress` 事件（`SessionConnectProgress`，含失败 `error_code`，不含秘密），GUI 不持有连接/秘密。已关闭会话的过期 `not_found` 响应静默清理过期标签，不弹错误 toast。
- **状态栏与底部命令 dock**：
  - 左侧身份块 `status-identity` 仅对远程会话（SSH / 串口 / Telnet）显示状态点 + 状态文案（已连接/连接中/已断开/失败/已关闭等），不显示会话显示名、类型或路径；其 tooltip 可含显示名与 profile id 便于排障。Local / WSL 本地终端不渲染身份块，也不显示「已连接」等连接状态。
  - 连接目标段 `status-target` 仅对远程会话显示：SSH/Telnet 显示 `host:port`（缺省端口 22/23）；串口只显示波特率数字（如 `115200`，不显示设备名或类型文字）；Local / WSL 本地终端完全不渲染 target 段。
  - 状态栏右侧操作段固定顺序：`[插件更多（有外部插件工具栏动作时）] → [SFTP 文件（仅 SSH，status-sftp）] → [快速命令（快捷命令总开关开启；文案固定「快速命令」，展开时仅用中性 bg.active + text.primary 表示，不切换为「收起」文案）] → [日志录制（会话日志总开关开启）] → [外部插件状态段（按插件声明顺序）] → [修改波特率（仅串口）] → [重新连接（最右，仅 SSH / 串口 / Telnet）]`；受功能总开关关闭或连接类型不支持（本地终端与 WSL 不显示重新连接段）而省略的原生段不占位，剩余段保持顺序与右对齐；非串口会话不渲染修改波特率段。上下行速率仅在 `app.show_traffic` 为 true 时渲染（默认隐藏），FPS 仅在 `app.show_fps` 为 true 时渲染。
  - 状态栏自动隐藏：Local / WSL 没有左侧连接状态/目标；若 `show_traffic`/`show_fps` 关闭、快速命令与日志功能关闭、无插件工具栏「更多」与右槽状态贡献项，则无任何可见段，`status_bar_visible()` 为 false、高度为 0 且不渲染状态栏，终端/SFTP 内容区自动占满；远程会话始终保留连接信息，状态栏保持显示。
  - 底部命令栏（快速命令按钮组 + 常驻命令编辑输入区）的显隐由状态栏「快速命令」开关控制，默认隐藏并按终端 Profile 记忆（quick-commands Profile `ui.expanded_profiles`）；底栏可见时输入区始终展开，不再提供「发送命令」切换按钮；按钮行高度固定，命令多时在按钮区域内滚动/换行；输入区默认 140px、范围 96–480px，高度按 Profile 记忆（`ui.input_heights`），可拖拽命令栏上沿调整并持久化，双击分隔线恢复 140px。快速命令栏的发送/管理模式/已应用 chip 等选中态使用中性 `bg.active` + `border.strong` + `text.primary`，不使用 accent 蓝色边框/文字；快捷命令总开关关闭时隐藏命令栏、状态栏「快速命令」段并移除底部预留空间，零残留但保留配置。
  - 状态栏 SFTP 按钮稳定 id `status-sftp`，激活态 `bg.active`、tooltip/aria 与中英文齐全；全部颜色/尺寸/图标走令牌与共享控件。
- **SFTP 文件侧边栏**（仅 SSH 会话，左/右停靠，docs/15 §7）：与终端主列并排 dock（左侧停靠时在终端左侧、resizer 在面板右缘、面板右边框；右侧停靠时保持原样；不遮挡终端、不遮挡全宽状态栏），停靠侧持久化于全局配置 `workspace.sftp_sidebar_side`（`left` | `right`，默认 `right`，经 Core `profile.save` 保留注释写回，重启保持），可关闭、可拖拽水平分隔条调宽（走 `metrics.sftp.sidebar_width/min/max`，按会话记忆；开关/切换停靠不重连、不影响终端输入焦点），扣减宽度后重算终端 `cols` 与 `session.resize`。单行紧凑头部：可点击面包屑（深路径折叠 `…`，复用共享 `compact_button`）+ 路径编辑输入（`sftp-edit-path`，Enter 跳转 / Esc 取消，相对路径按当前目录解析）+ 关闭（`sftp-close`），头部按钮采用 32px 小按钮并裁剪在头部行内（不贴近/溢出顶栏），不再保留 `^` 上一级按钮与独立路径显示行/顶部工具栏；底部固定操作栏（`sftp-actions`）放置高频操作上传文件（`sftp-upload-files`）/新建目录（`sftp-mkdir`）/刷新（`sftp-refresh`）、纯图标传输列表开关（`sftp-transfers-toggle`，文字摘要仅 tooltip/aria）与「更多」菜单按钮（`sftp-more`，图标 `bars`），更多菜单（共享 `menu_panel`/`menu_row`，锚定在底部操作栏上方）仅收纳上传文件夹、停靠到左侧/右侧（当前侧带选中态/check）。列表目录优先 + 名称排序，非根目录首行显示 `..` 父目录条目（`sftp-parent-row`，点击进入，无独立向上按钮）；文件行仅图标 + 名称 + 大小/时间次要信息（权限与完整路径放 tooltip），无永久行操作按钮；单击选中、双击目录进入、右键上下文菜单（下载/重命名/删除，共享 `Dialog` 二次确认与递归说明）与覆盖确认。底部传输列表：底部操作栏常驻传输列表开关（`sftp-transfers-toggle`，展示活动数量/总体百分比/失败数量，空闲时显示「传输列表」），点击展开/收起有界高度可滚动面板（`sftp-transfers-panel`，空列表显示「暂无传输记录」`sftp-transfers-empty`），逐项显示文件名/方向/进度条与百分比（共享 `progress_bar_with_id`）/状态/失败原因/取消按钮，记录保留至「清除记录」（`sftp-transfers-clear`，trash 图标，上限 200 条），内部 staging 永不显示；覆盖确认弹窗正文按操作类型本地化显示目标文件名，不回显 Core 英文错误串。拖入上传走 `on_drop::<ExternalPaths>` 并高亮 drop 目标；拖出下载仅在真正拖拽开始时按需调用 Core `sftp.stageDownload`（`on_hover` 不触发任何后台下载/传输），`on_drag` + `external_drag_payload` 仅在本地 staging 文件存在时提供真实路径，并提供右键「下载」选择目录作为可靠兜底。列表加载失败/操作失败有明确错误提示与重试/关闭，绝不永久 loading。SFTP 由 Core 以独立 SFTP SSH 连接与 `sftp.*` RPC/事件承载（GUI 不持有连接或秘密）；CLI（`rabby sftp` / `rabby scp`）与 MCP（`sftp_*` / `scp_*` 工具）均支持传输；SCP v1 仅 CLI/MCP、无 GUI；插件对 `sftp.*` / `scp.*` 一律拒绝（详见 docs/15）。远程服务器不支持 SFTP（`sftp_unsupported`）时该段以共享 `StatusSegment` 只读禁用态显示（muted 颜色、无点击、本地化 tooltip 提示可改用 `rabby scp`），同会话重连后恢复可用。
- **插件页**：顶部仅页面标题 + 统一插件目录路径控件（`OpenFolderField`，id `settings-plugins-folder`：只读路径 + 文件夹图标按钮，显示并打开用户插件目录，作为插件安装入口）；下方依次为「WASM 资源限制」与「已安装的插件」两个栏目。WASM 资源限制用统一 FormRow 提供默认内存上限（MiB）、CPU 配额（Fuel）、执行超时（ms），每项带 1 行简短说明，写入 `global.yaml` `plugins.wasm.*` 并保留注释，非法值就地红框报错；「已安装的插件」栏目标题始终显示，标题下方始终显示容器框（无插件时为空框），有插件时每个插件在框内显示为独立卡片（名称/版本/类型/状态/诊断/启停开关）。删除过时的“日志/命令栏插件”“状态保存在 global.yaml”“本产品不提供 MCP Client”等提示语。

## 5. 文案与信息密度

- label 简短明确（一般 ≤8 个汉字）；description 只在“不写会误解”时出现，最多 1–2 行/约 60 字；自明开关不加说明。
- 禁止大段解释性小字、重复状态、把路径/ID/技术字段全部铺在界面上；必要细节放 tooltip、展开区、帮助或配置文件。
- 页面不堆叠重复标题、徽标、计数与装饰小字；默认正文 ≥13px，不要用 10–12px 小字墙承载信息；紧凑徽标/键位徽标可使用 `metrics.badge.font_size`/`key_badge.font_size`（12px）作为明确例外，不得把 12px 用于普通说明或表单文案。
- 交互优先「图标 + 正常字号文字」；纯图标按钮/图标操作必须带 tooltip 与可访问名称（aria label），图标不可单独承担不可推断的语义。
- 术语统一：界面称「配置 / 配置和连接 / 配置文件」；不出现用户可见的 “Profile”。

## 6. 控件有效性（强制）

- 每个渲染出的控件必须有唯一 id、明确配置字段/行为与 Core 调用路径；必须验证：操作 → UI 状态变化 → Core `profile.show`/状态 API 落盘或热生效 → 重新进入页面/重启后保持。
- 暂时不支持的字段/页面/开关不得渲染；发现无效果控件必须修复接线，无法支持则删除控件与关联文案/测试。
- 每次 UI 变更需更新控件核验清单与对应单测/源码结构测试/真机 GUI e2e；不能只用“进程未崩溃”作为通过标准。
- 所有控件验证使用真实 GUI 时需串行执行（避免多窗口抢焦点）；评测脚本应有明确效果断言与失败诊断。

**改动后强制 Review（每次修改完毕、提交前必做）**：每轮 UI 改动完成后必须按项目 Skill [`.agents/skills/ui-design/SKILL.md`](../.agents/skills/ui-design/SKILL.md) 与 [`references/ui-checklist.md`](../.agents/skills/ui-design/references/ui-checklist.md) §2b 逐项审查，并把结论（已修复项、保留项及理由、grep/测试验证证据）写入自测报告，发现即改，不得只在口头声明；顺带发现的所有权范围外问题记录到报告，不越界修改。

## 7. Mockup 与评审流程（按需）

- **默认不生成 UI 示意图/截图供确认**：除非用户明确要求先看示意图/截图，否则直接按本规范实现并跑测试，不停在 mockup 等待确认。
- 用户明确要求先看示意时：优先生成自包含 HTML 示意图（使用 Rabby 主题 token，包含导航/页面标题/Tab/表单行/状态），保存到 `target/ui-mockups/<feature>.html` 并附截图；小改动可用 ASCII 线框或表格；用户确认后再实现。
- 现有参考稿：`target/ui-mockups/settings-redesign.html`（方案 A 卡片/行形态）与 `target/ui-mockups/mcp-redesign.html`（MCP 页结构）。它们**仅作视觉与布局参考，不是产品规格**：其中侧边栏「搜索设置」、`diff-tag` 评审标签、带 Emoji 的 `.note` 说明、导航顺序/示例图标尺寸等评审标注或旧草图内容不实现；产品实现以本规范、`docs/07` 的 tokens/metrics 令牌与项目 Skill 为准。
- 实现后自查真实 GUI 截图与规范一致；若与规范有偏差需修正或在报告中说明。

## 8. 反例清单

- ❌ 按鼠标位置弹出类似右键菜单的“下拉”；❌ 一页平铺 10+ 控件与多层小节标题；❌ 各处不同控件宽度/行高/字号；❌ 说明文字墙与重复状态；❌ 只有说明没有配置项的占位页/空分组；❌ 不能生效的开关/按钮/输入框；❌ 为了像 Tabby 复制未支持的 Tab 或字段；❌ 只用“窗口没崩”代替控件效果断言。

## 9. 模块结构与文件规模

GUI 代码按职责目录化，**单文件 ≤ 1200 行**（由 `rabby-guard --check` 仓库级守护与源码测试强制，禁止恢复旧单文件；全仓 Rust 文件 1200 行 ratchet 见 [16-repo-guard.md](16-repo-guard.md)）。

- `apps/gui/src/main.rs`：仅入口 `main()` 与 `#[cfg(test)] mod source_tests;`，不放业务逻辑或大段源码断言。
- `apps/gui/src/source_tests/`：源码文本断言与守护测试（按主题拆分子模块，每个 ≤1200 行；采用目录聚合读取，适应模块继续拆分）。
- `apps/gui/src/gpu_app.rs`：模块根、状态结构/`GuiApp` 字段、构造器、`Default`、`run()`。
- `apps/gui/src/gpu_app/`：
  - `widgets/`：共享控件层（`layout`/`controls`/`dropdown`/`dialog`/`cards`/`status`；替代旧 `settings_widgets.rs`）；
  - `controller/`：行为控制器（`input`/`sessions`/`ipc_events`/`profiles`/`picker`/`quick_dialog`/`quick_profile`/`triggers_profile`/`terminal`/`theme`）；
  - `chrome/`：渲染支持（`render`）；另有 `topbar`/`bottom`/`main_panel`/`status_bar`/`term_menu`/`picker`/`plugin_actions`/`connection_dialogs`/`about`/`icons`/`profile_icons`/`util`；
  - `connections/`：配置和连接页/编辑弹窗/分组/选择器/确认（`model`/`page`/`editor*`/`group`/`confirms`/`picker`/`overlays`/`test_support`）；
  - `settings/`：设置状态、选项、输入同步、Core 持久化、下拉/通用 setter、MCP、配置同步与热键动作；
  - `settings_view/`：设置页渲染（按页面分组 + `mcp`/`mcp_overlay`/`overlay`/`preview`）；
  - `config_panels/`：日志/高亮/快速命令/触发器面板（`core`/`dropdown`/`logging`/`highlights`/`commands`/`triggers`/`trigger_dialog`/`dialogs`/`model`）；
  - `quick_connect/`：快速连接纯逻辑（`model`/`parse`/`yaml`/`ids`/`metadata`/`tests`）；
  - `connections_ui_tests/`：无头集成测试（`pages/`、`ssh/`、`types/` 目录化）。
- `apps/gui/src/triggers.rs`：触发器 Profile 纯逻辑模型/存储与编辑器辅助（名称推导、列表预览、预设套用、变量校验、共享测试匹配、控制键列表）；`apps/gui/src/settings_config/`、`apps/gui/src/config_file_edit/`：设置 YAML 与配置表单纯逻辑目录。
- 约束：保持模块名与公开 API 不变时可用 `foo/mod.rs` + `pub(super) use` 保持调用路径；拆分不得改变行为/UI/文案；新增功能按职责放入对应目录，不得把代码堆回 `gpu_app.rs`/`main.rs` 或新造大单文件；旧模块文件（`settings_widgets.rs`、`connections.rs`、`connections_ui.rs`、顶层 `settings.rs`/`settings_view.rs`/`config_panels.rs` 等）不得恢复。

## 10. 保留能力与明确不做

- **保留能力**：顶部标签栏；Profile/配置选择器（快捷键 `Ctrl+Shift+P`）；连接自动检测（本机 Shell / `~/.ssh/config` / WSL / 串口）；统一打开文件夹路径控件（只读路径 + tooltip + 图标按钮，见 §3.1/§3.3）；终端交互/主题/搜索/选区复制粘贴/IME/高 DPI/性能（终端渲染与输入约束见 [05-terminal-adapters.md](05-terminal-adapters.md)）；紧凑短时 toast；MCP 安全配置表单；SSH 会话的 SFTP 文件侧边栏（docs/15）。
- **明确不做 / 已移除**：不再支持外部编辑器配置与右键编辑 Profile/外部编辑配置文件入口；分屏暂缓；不提供传统独立设置窗口/设置标签；设置侧边栏不显示「返回工作区」、底部无用户/账户卡片；已删除保险库（Vault）/Shell/SSH 占位页与无效控件（详见 §1、§4 与 [01-product-principles.md](01-product-principles.md)）。
