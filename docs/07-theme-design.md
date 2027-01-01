---
id: 07-theme-design
title: "主题与设计令牌"
summary: "主题 Profile、语义 Token、图标与 ANSI 调色板、metrics 尺寸令牌、密度与可访问性"
type: spec
status: current
order: 7
updated: 2026-12-30
---

# 主题与设计令牌

## 1. 原则

主题不是设置窗口中的颜色选择器，而是一份 `kind: theme` Profile。

GUI 只消费**语义 Token**，不直接写死颜色。终端 ANSI 调色板与 UI Token 分开定义，但都属于同一个主题 Profile。

## 2. Token 分组

### 2.1 背景与表面

| Token | 用途 |
| --- | --- |
| `bg.canvas` | 应用最底层背景 |
| `bg.surface` | TabBar、底部 dock、设置页表面 |
| `bg.elevated` | 弹出层、菜单、悬浮层 |
| `bg.card` | 分组卡片底色（方案 A 的 `section_card` 使用，默认等价 `bg.elevated`） |
| `bg.terminal` | 终端默认背景 |
| `bg.selection` | 文本选区 |
| `bg.hover` | 列表 hover |
| `bg.active` | 当前项/激活标签背景（顶部标签选中态配合 `text.primary` 半粗体文本与底部 `tab.selected_indicator` 高亮条，保证所有主题下对比度） |

### 2.2 文本

| Token | 用途 |
| --- | --- |
| `text.primary` | 主文本 |
| `text.secondary` | 次要文本 |
| `text.muted` | 禁用、辅助信息 |
| `text.inverse` | 反色文本 |
| `text.link` | 链接 |

### 2.3 边框与焦点

| Token | 用途 |
| --- | --- |
| `border.subtle` | 分隔线 |
| `border.default` | 控件边框 |
| `border.strong` | 高对比边框 |
| `focus.ring` | 键盘焦点环 |

### 2.4 强调与状态

| Token | 用途 |
| --- | --- |
| `accent.primary` | 主操作、选中态（页面 Tab 下划线、主按钮等） |
| `accent.secondary` | 次强调 |
| `status.success` | 成功、已连接 |
| `status.warning` | 警告、重连中 |
| `status.danger` | 错误、失败 |
| `status.info` | 信息 |
| `tab.selected_indicator` | 顶部选中标签底部指示条（亮色深绿，暗色低饱和柔和绿） |

### 2.5 语法

| Token | 用途 |
| --- | --- |
| `syntax.key` | 配置 key |
| `syntax.string` | 字符串 |
| `syntax.number` | 数字、布尔 |
| `syntax.comment` | 注释 |
| `syntax.punctuation` | 标点 |
| `syntax.invalid` | 非法语法 |
| `syntax.secret` | `secret://` 引用 |

### 2.6 图标调色板（可选）

`kind: theme` 可声明可选 `icons:` 调色板，统一控制 Shell/Profile 徽标颜色；缺失的 key 回退 `crates/theme` 提供的默认色（`IconKey::default_color()`），主题 Profile 可只声明需要覆盖的 key。继承规则与 `tokens`/`ansi` 相同：沿 `extends` 链深合并（子主题覆盖同名 key）。

| Key | 默认回退色 | 用途 |
| --- | --- | --- |
| `shell.git_bash` | `#F05032` | Git Bash 徽标背景 |
| `shell.bash` | `#3F9B42` | Bash 徽标背景 |
| `shell.cmd` | `#2E6BD6` | CMD 徽标背景 |
| `shell.powershell` | `#3F7FD6` | Windows PowerShell 徽标背景 |
| `shell.pwsh` | `#2459A6` | PowerShell 7（pwsh）徽标背景 |
| `shell.local` | `#4B5563` | 通用本地终端徽标背景 |
| `shell.wsl` | `#6C7A89` | WSL 徽标背景 |
| `shell.ubuntu` | `#E95420` | Ubuntu 徽标背景 |
| `shell.debian` | `#A80030` | Debian 徽标背景 |
| `shell.ssh` | `#2F855A` | SSH 徽标背景 |
| `shell.serial` | `#7C5CD6` | 串口徽标背景 |
| `shell.telnet` | `#0E8FB3` | Telnet 徽标背景 |
| `icon.foreground` | `#FFFFFF` | 徽标内字形/自定义图标前景色（默认白色） |

示例：

  ```yaml
  schema_version: 1
  id: my-icons
  kind: theme
  name: My Icons
  mode: dark
  extends: graphite-dark
  icons:
    shell.ssh: "#2F855A"
    shell.ubuntu: "#E95420"
    icon.foreground: "#FFFFFF"
  ```

颜色优先级（docs/03 §4）：Profile 显式 `icon_color` > 主题 `icons.shell.*` > `IconKey::default_color()`（theme crate 内置回退表）。自定义 SVG 图标（`icon: custom:<name>`）本身由 Core 从 `<profile_dir>/icons/<name>.svg` 安全加载后经 `ProfileDocument.icon_svg` 下发，GUI 以单色 alpha mask 绘制，前景色取 `icon_color` > `icons.icon.foreground` > `text.secondary`。

### 2.7 尺寸令牌（metrics）

`kind: theme` 可选声明顶层 `metrics:` map（键为点分小写字符串，值为正数，可整数或小数），与颜色 `tokens:` 并列，控制图标、间距、圆角、控件/列表/弹窗/浮层尺寸与字号。GUI 只消费解析后的 `metrics`（通过 `Palette::metric` / `metric_rem` / `text_metric`），源码不写死视觉尺寸；**修改主题配置文件里的 `metrics:` 即可整体换肤并调整界面疏密**，无需改代码。

- **继承与缺省**：`extends` 链上 `metrics` 深合并（子覆盖父）；未声明的 `metrics:` 键回退 `MetricsKey::default_value()`（内置主题或只写颜色/只覆盖部分键的主题 Profile 仍可解析），解析后的 `ResolvedTheme.metrics` 始终包含全部键。`ResolvedTheme` 当前格式序列化固定输出完整 `metrics` 与 `icons` map；反序列化要求字段齐全，缺字段直接报错，不做缺省回退（`ResolvedTheme::validate_required` 对缺失 metric 报 `ThemeError::MissingMetric`）。
- **校验**：未知键报 `ThemeError::UnknownMetric`；值必须是有限正数（非数字、NaN、无穷、`<= 0` 报 `ThemeError::InvalidMetricValue`）；`metrics.icon.size.nav` 低于 `24`、`metrics.icon.size.inline` 低于 `16` 或 `metrics.icon.size.nav_item` 低于 `16` 报 `ThemeError::MetricBelowMinimum`；`metrics.overlay.dim_alpha` 大于 `1` 报 `ThemeError::MetricAboveMaximum`。
- **消费规则**：布局/控件尺寸走 `Palette::metric_rem(key)`（按 `app.ui_scale` 缩放 rem，不受界面字号影响）；字号与行高走 `Palette::text_metric(key)`（按界面字号与缩放共同换算 px）；图标按角色分档：主导航/独立操作主图标用 `metrics.icon.size.nav`（≥24），设置侧边栏导航项用 `metrics.icon.size.nav_item`（默认 20，≥16，线性 16-viewBox SVG），输入框 affix/按钮内/行内操作/下拉 chevron 用 `metrics.icon.size.inline`（≥16，命中区 ≥32，affix 区 36 高）；圆角只用 `radius.sm/md/lg`（胶囊/圆点/顶栏胶囊按钮用 `radius.full` 语义）。

| metrics 令牌 | 默认值 | 用途 |
| --- | --- | --- |
| `metrics.icon.size.nav` | `24` | 导航 / 一级图标 / 独立操作主图标（强校验下限 24） |
| `metrics.icon.size.inline` | `16` | 输入框 affix / 按钮内 / 行内操作 / 下拉 chevron（强校验下限 16，命中区 ≥32） |
| `metrics.icon.size.nav_item` | `20` | 设置侧边栏导航项图标（强校验下限 16；统一 16×16 线性描边 SVG，顶栏胶囊按钮内图标仍用 inline 16） |
| `metrics.space.xxs` | `2` | 极小间距（标签行内、徽标内元素） |
| `metrics.space.xs` | `4` | 紧凑间距（图标与文字、控件内小间隔） |
| `metrics.space.sm` | `8` | 小间距（按钮内元素、控件组、卡片标题下方） |
| `metrics.space.md` | `16` | 中等间距（表单列内、分组内容） |
| `metrics.space.lg` | `24` | 大间距（表单列间距、区块标题上间距、页面标题下方） |
| `metrics.space.xl` | `32` | 页面边距与居中内容列左右留白 |
| `metrics.radius.sm` | `6` | 输入框/下拉/小徽标圆角 |
| `metrics.radius.md` | `8` | 按钮/列表项/下拉面板圆角 |
| `metrics.radius.lg` | `12` | 卡片/弹窗/顶部浮层圆角 |
| `metrics.radius.full` | `999` | 胶囊/圆形控件（开关、状态点、色点） |
| `metrics.border.width` | `1` | 细边框与分隔线宽度 |
| `metrics.scrollbar.width` | `10` | 终端内容区悬浮垂直滚动条 track/滑块宽度（参照 Tabby 约 10px，距右缘 `metrics.space.md` 悬浮内嵌，圆角胶囊） |
| `metrics.content.max_width` | `680` | 设置/配置页居中内容列最大宽度 |
| `metrics.nav.width` | `200` | 设置导航侧边栏宽度（独立于顶部单个标签宽度 190，与外边距/圆角卡片解耦） |
| `metrics.nav.item_height` | `42` | 导航项高度（含 20 导航图标留白） |
| `metrics.nav.padding_x` | `12` | 导航项水平内边距 |
| `metrics.nav.gap` | `4` | 导航项之间的垂直间距 |
| `metrics.row.min_height` | `54` | 表单行最小高度 |
| `metrics.row.padding_y` | `16` | 表单行上下内边距 |
| `metrics.card.padding_x` | `20` | 分组卡片左右内边距 |
| `metrics.card.padding_y` | `8` | 分组卡片上下内边距 |
| `metrics.card.gap` | `20` | 分组卡片（含标题）之间的间距 |
| `metrics.control.height` | `36` | 输入框/下拉/按钮/分段控件高度 |
| `metrics.control.width` | `320` | 表单行标准控件列宽度 |
| `metrics.control.width_wide` | `400` | 宽输入列宽度（字体/路径/地址） |
| `metrics.control.width_numeric` | `160` | 紧凑数值/枚举列宽度 |
| `metrics.select.width` | `200` | 下拉选择器统一触发宽度 |
| `metrics.input.padding_x` | `12` | 输入框/选择框水平内边距 |
| `metrics.input.padding_y` | `8` | 多行输入框垂直内边距 |
| `metrics.input.gap` | `8` | 输入框内图标/尾部控件与文本间距 |
| `metrics.textarea.min_height` | `120` | 多行输入框最小高度 |
| `metrics.button.padding_x` | `12` | 按钮/分段控件项水平内边距 |
| `metrics.icon_button.size` | `36` | 标准图标按钮命中区（内含 inline 16 图标，affix 区 36 高） |
| `metrics.icon_button.size_small` | `32` | 紧凑图标按钮命中区（列表行内，≥32） |
| `metrics.icon_button.size_large` | `42` | 大图标按钮命中区（导航/顶栏一级操作） |
| `metrics.toggle.width` | `44` | 开关宽度 |
| `metrics.toggle.height` | `26` | 开关高度 |
| `metrics.toggle.knob` | `20` | 开关滑块直径 |
| `metrics.toggle.inset` | `3` | 开关滑块与轨道内边距 |
| `metrics.checkbox.size` | `24` | 复选框方框尺寸 |
| `metrics.checkbox.gap` | `8` | 复选框与标签间距 |
| `metrics.checkbox.row_height` | `32` | 复选框行高度 |
| `metrics.dropdown.row_height` | `36` | 下拉选项单行高度 |
| `metrics.dropdown.row_height_description` | `44` | 下拉选项双行（含说明）高度 |
| `metrics.dropdown.row_padding_x` | `8` | 下拉选项水平内边距 |
| `metrics.dropdown.row_padding_y` | `4` | 下拉选项垂直内边距 |
| `metrics.dropdown.padding` | `4` | 下拉面板内边距 |
| `metrics.dropdown.offset_y` | `4` | 下拉面板与触发控件的垂直偏移 |
| `metrics.dropdown.max_height` | `240` | 下拉面板选项列表最大高度 |
| `metrics.tab.height` | `40` | Tab 行高 |
| `metrics.tab.font_size` | `14` | Tab 标签字号 |
| `metrics.tab.gap` | `20` | Tab 项之间的间距 |
| `metrics.tab.padding_x` | `4` | Tab 项水平内边距 |
| `metrics.tab.underline_height` | `2` | 当前 Tab 下划线高度 |
| `metrics.tab.dot` | `6` | Tab 错误状态点直径 |
| `metrics.badge.height` | `20` | 状态徽标高度 |
| `metrics.badge.padding_x` | `6` | 状态徽标水平内边距 |
| `metrics.badge.font_size` | `12` | 状态徽标字号（紧凑标签） |
| `metrics.key_badge.height` | `26` | 键位徽标高度 |
| `metrics.key_badge.padding_x` | `8` | 键位徽标水平内边距 |
| `metrics.key_badge.gap` | `4` | 键位徽标内图标与文字间距 |
| `metrics.key_badge.font_size` | `12` | 键位徽标字号 |
| `metrics.chip.height` | `28` | 快速命令/标签 chip 高度 |
| `metrics.chip.padding_x` | `10` | chip 水平内边距 |
| `metrics.chip.gap` | `6` | chip 内元素间距 |
| `metrics.chip.font_size` | `13` | chip 字号 |
| `metrics.list.row_height` | `44` | 配置/绑定列表行高度 |
| `metrics.list.group_height` | `44` | 列表分组标题行高度 |
| `metrics.list.row_padding_x` | `12` | 列表行水平内边距 |
| `metrics.list.card_padding` | `10` | 列表卡片内边距 |
| `metrics.list.action_size` | `32` | 列表行悬停操作按钮命中区（≥32） |
| `metrics.list.action_gap` | `4` | 列表行操作按钮间距 |
| `metrics.dialog.width_small` | `420` | 小弹窗宽度（确认/密码/波特率） |
| `metrics.dialog.width_medium` | `640` | 中弹窗宽度（分组/命令表单） |
| `metrics.dialog.width_large` | `800` | 大弹窗宽度（编辑配置） |
| `metrics.dialog.max_height` | `720` | 弹窗最大高度（超出时内容区滚动） |
| `metrics.dialog.padding_x` | `24` | 弹窗头/体/底水平内边距 |
| `metrics.dialog.padding_y` | `20` | 弹窗内容区垂直内边距 |
| `metrics.dialog.header_height` | `56` | 弹窗标题栏高度 |
| `metrics.dialog.footer_height` | `64` | 弹窗底部操作栏高度 |
| `metrics.dialog.gap` | `16` | 弹窗内容区块间距 |
| `metrics.dialog.title_size` | `18` | 弹窗标题字号 |
| `metrics.overlay.width` | `520` | 顶部居中浮层（选择器）宽度 |
| `metrics.overlay.dim_alpha` | `0.48` | 模态弹窗遮罩不透明度（0–1） |
| `metrics.tooltip.padding_x` | `8` | 提示气泡水平内边距 |
| `metrics.tooltip.padding_y` | `4` | 提示气泡垂直内边距 |
| `metrics.tooltip.font_size` | `13` | 提示气泡字号 |
| `metrics.preview.height` | `180` | 终端字体/配色预览区高度 |
| `metrics.sftp.sidebar_width` | `320` | SFTP 文件侧边栏默认宽度（逻辑 px） |
| `metrics.sftp.sidebar_min_width` | `240` | SFTP 文件侧边栏可拖拽最小宽度 |
| `metrics.sftp.sidebar_max_width` | `560` | SFTP 文件侧边栏可拖拽最大宽度 |
| `metrics.preview.padding` | `16` | 预览区内容内边距 |
| `metrics.link_card.height` | `56` | 链接卡片行高度 |
| `metrics.link_card.padding_x` | `12` | 链接卡片水平内边距 |
| `metrics.link_card.gap` | `12` | 链接卡片图标与文字间距 |
| `metrics.empty_state.max_width` | `520` | 空状态说明最大宽度 |
| `metrics.empty_state.padding_x` | `24` | 空状态卡片水平内边距 |
| `metrics.empty_state.padding_y` | `32` | 空状态卡片垂直内边距 |
| `metrics.empty_state.gap` | `10` | 空状态元素间距 |
| `metrics.progress.height` | `6` | 进度条轨道与填充高度（共享 `progress_bar`，关于页更新下载进度） |
| `metrics.text.body` | `14` | 正文/控件/Tab 默认字号 |
| `metrics.text.desc` | `13` | 说明/错误/辅助文字字号 |
| `metrics.text.title` | `24` | 页面标题字号 |
| `metrics.text.section` | `16` | 分区标题字号 |
| `metrics.text.heading` | `18` | 弹窗/空状态标题字号 |
| `metrics.text.small` | `12` | 紧凑徽标/键位字号 |
| `metrics.line_height.body` | `20` | 正文字行高 |
| `metrics.line_height.desc` | `18` | 说明文字行高 |
| `metrics.line_height.title` | `32` | 页面标题行高 |
| `metrics.line_height.section` | `22` | 分区标题行高 |
| `metrics.line_height.heading` | `24` | 弹窗/空状态标题行高 |
| `metrics.line_height.small` | `16` | 紧凑徽标行高 |
| `metrics.top_bar.height` | `38` | 顶栏高度（标签/胶囊所在行） |
| `metrics.top_bar.action_width` | `38` | 顶栏操作按钮方形宽度 |
| `metrics.window_control.width` | `46` | 顶栏窗口控制（最小化/最大化/关闭）按钮宽度 |
| `metrics.status_bar.height` | `26` | 底部状态栏高度 |
| `metrics.menu.width` | `236` | 顶栏/状态栏弹出菜单宽度 |
| `metrics.menu.row_height` | `36` | 菜单项单行高度 |
| `metrics.menu.padding` | `4` | 菜单面板内边距 |
| `metrics.toast.height` | `36` | 临时 toast 提示条高度 |
| `metrics.toast.max_width` | `320` | 临时 toast 提示条最大宽度 |
| `metrics.top_bar.pill_height` | `32` | 顶栏右侧胶囊按钮高度（选择配置 / 设置，命中区 ≥32） |
| `metrics.top_bar.pill_picker_width` | `128` | 顶栏「选择配置」胶囊固定宽度（全令牌化，中英文标签不溢出） |
| `metrics.top_bar.pill_settings_width` | `96` | 顶栏「设置」胶囊固定宽度（中英文标签不溢出） |

完整 YAML 示例（仅列常用键；未写出的键使用默认值）：

  ```yaml
  schema_version: 1
  id: my-density
  kind: theme
  name: My Density
  mode: dark
  extends: graphite-dark
  metrics:
    control.height: 38
    row.min_height: 58
    card.padding_x: 24
    radius.lg: 14
    text.body: 14
  ```

`Palette` 提供 `metric(key) -> f32`（逻辑 px 基准）、`metric_rem(key) -> Rems`（按 rem 缩放）、`text_metric(key) -> Pixels`（按文字缩放）三个访问方法。

## 3. 内置主题：Graphite Dark

<!-- THEME_GRAPHITE_DARK_YAML:START -->

  ```yaml
  schema_version: 1
  id: graphite-dark
  kind: theme
  name: Graphite Dark
  mode: dark

  tokens:
    # Soft neutral graphite chrome (docs/07 §3).
    bg.canvas: "#16181C"
    bg.surface: "#1B1E23"
    bg.elevated: "#22262D"
    bg.card: "#22262D"
    bg.terminal: "#131518"
    bg.selection: "#2B4A73"
    bg.hover: "#2A2E35"
    bg.active: "#2F343D"

    text.primary: "#E1E4E8"
    text.secondary: "#AAB1BC"
    text.muted: "#7B838F"
    text.inverse: "#FFFFFF"
    text.link: "#6EA8F7"

    border.subtle: "#262A31"
    border.default: "#353B45"
    border.strong: "#4A5361"
    focus.ring: "#5B8FE6"

    accent.primary: "#5B8FE6"
    accent.secondary: "#B48BC4"
    status.success: "#5FA97A"
    status.warning: "#D0A157"
    status.danger: "#E06C75"
    status.info: "#6EA8F7"
    tab.selected_indicator: "#528F70"

    syntax.key: "#6EA8F7"
    syntax.string: "#8FBF8A"
    syntax.number: "#D2A374"
    syntax.comment: "#7B838F"
    syntax.punctuation: "#C4C9D1"
    syntax.invalid: "#E06C75"
    syntax.secret: "#D2A374"

  ansi:
    black: "#15161E"
    red: "#F7768E"
    green: "#9ECE6A"
    yellow: "#E0AF68"
    blue: "#7AA2F7"
    magenta: "#BB9AF7"
    cyan: "#7DCFFF"
    white: "#A9B1D6"
    bright_black: "#414868"
    bright_red: "#FF9E64"
    bright_green: "#B9F27C"
    bright_yellow: "#FFDA8A"
    bright_blue: "#8AB4F8"
    bright_magenta: "#C7A9FF"
    bright_cyan: "#9ABDFF"
    bright_white: "#C0CAF5"

  metrics:
    icon.size.nav: 24
    icon.size.inline: 16
    icon.size.nav_item: 20
    space.xxs: 2
    space.xs: 4
    space.sm: 8
    space.md: 16
    space.lg: 24
    space.xl: 32
    radius.sm: 6
    radius.md: 8
    radius.lg: 12
    radius.full: 999
    border.width: 1
    scrollbar.width: 10
    content.max_width: 680
    nav.width: 200
    nav.item_height: 42
    nav.padding_x: 12
    nav.gap: 4
    row.min_height: 54
    row.padding_y: 16
    card.padding_x: 20
    card.padding_y: 8
    card.gap: 20
    control.height: 36
    control.width: 320
    control.width_wide: 400
    control.width_numeric: 160
    select.width: 200
    input.padding_x: 12
    input.padding_y: 8
    input.gap: 8
    textarea.min_height: 120
    button.padding_x: 12
    icon_button.size: 36
    icon_button.size_small: 32
    icon_button.size_large: 42
    toggle.width: 44
    toggle.height: 26
    toggle.knob: 20
    toggle.inset: 3
    checkbox.size: 24
    checkbox.gap: 8
    checkbox.row_height: 32
    dropdown.row_height: 36
    dropdown.row_height_description: 44
    dropdown.row_padding_x: 8
    dropdown.row_padding_y: 4
    dropdown.padding: 4
    dropdown.offset_y: 4
    dropdown.max_height: 240
    tab.height: 40
    tab.font_size: 14
    tab.gap: 20
    tab.padding_x: 4
    tab.underline_height: 2
    tab.dot: 6
    badge.height: 20
    badge.padding_x: 6
    badge.font_size: 12
    key_badge.height: 26
    key_badge.padding_x: 8
    key_badge.gap: 4
    key_badge.font_size: 12
    chip.height: 28
    chip.padding_x: 10
    chip.gap: 6
    chip.font_size: 13
    list.row_height: 44
    list.group_height: 44
    list.row_padding_x: 12
    list.card_padding: 10
    list.action_size: 32
    list.action_gap: 4
    dialog.width_small: 420
    dialog.width_medium: 640
    dialog.width_large: 800
    dialog.max_height: 720
    dialog.padding_x: 24
    dialog.padding_y: 20
    dialog.header_height: 56
    dialog.footer_height: 64
    dialog.gap: 16
    dialog.title_size: 18
    overlay.width: 520
    overlay.dim_alpha: 0.48
    tooltip.padding_x: 8
    tooltip.padding_y: 4
    tooltip.font_size: 13
    preview.height: 180
    sftp.sidebar_width: 320
    sftp.sidebar_min_width: 240
    sftp.sidebar_max_width: 560
    preview.padding: 16
    link_card.height: 56
    link_card.padding_x: 12
    link_card.gap: 12
    empty_state.max_width: 520
    empty_state.padding_x: 24
    empty_state.padding_y: 32
    empty_state.gap: 10
    text.body: 14
    text.desc: 13
    text.title: 24
    text.section: 16
    text.heading: 18
    text.small: 12
    line_height.body: 20
    line_height.desc: 18
    line_height.title: 32
    line_height.section: 22
    line_height.heading: 24
    line_height.small: 16
    top_bar.height: 38
    top_bar.action_width: 38
    top_bar.pill_height: 32
    top_bar.pill_picker_width: 128
    top_bar.pill_settings_width: 96
    window_control.width: 46
    status_bar.height: 26
    menu.width: 236
    menu.row_height: 36
    menu.padding: 4
    toast.height: 36
    toast.max_width: 320
    progress.height: 6
  ```
<!-- THEME_GRAPHITE_DARK_YAML:END -->

## 4. 内置主题：Paper Light

<!-- THEME_PAPER_LIGHT_YAML:START -->

  ```yaml
  schema_version: 1
  id: paper-light
  kind: theme
  name: Paper Light
  mode: light

  tokens:
    bg.canvas: "#F4F3EF"
    bg.surface: "#FBFAF7"
    bg.elevated: "#FFFFFF"
    bg.card: "#FFFFFF"
    bg.terminal: "#FCFBF8"
    bg.selection: "#D6E4FF"
    bg.hover: "#F0EFEA"
    bg.active: "#E6ECF7"

    text.primary: "#20242A"
    text.secondary: "#59616D"
    text.muted: "#89919C"
    text.inverse: "#FFFFFF"
    text.link: "#2F66C7"

    border.subtle: "#E4E2DC"
    border.default: "#C9C7C0"
    border.strong: "#9C9A93"
    focus.ring: "#2F66C7"

    accent.primary: "#2F66C7"
    accent.secondary: "#7651B5"
    status.success: "#2F7D4F"
    status.warning: "#9A6700"
    status.danger: "#C0344C"
    status.info: "#0969A8"
    tab.selected_indicator: "#2F7D4F"

    syntax.key: "#2F66C7"
    syntax.string: "#2F7D4F"
    syntax.number: "#A15C18"
    syntax.comment: "#8A8F98"
    syntax.punctuation: "#59616D"
    syntax.invalid: "#C0344C"
    syntax.secret: "#9A6700"

  ansi:
    black: "#20242A"
    red: "#C0344C"
    green: "#2F7D4F"
    yellow: "#9A6700"
    blue: "#2F66C7"
    magenta: "#7651B5"
    cyan: "#0969A8"
    white: "#59616D"
    bright_black: "#89919C"
    bright_red: "#E05A6F"
    bright_green: "#3A9A63"
    bright_yellow: "#C58A1B"
    bright_blue: "#4D82DC"
    bright_magenta: "#946FCB"
    bright_cyan: "#2A8AB8"
    bright_white: "#F4F3EF"

  metrics:
    icon.size.nav: 24
    icon.size.inline: 16
    icon.size.nav_item: 20
    space.xxs: 2
    space.xs: 4
    space.sm: 8
    space.md: 16
    space.lg: 24
    space.xl: 32
    radius.sm: 6
    radius.md: 8
    radius.lg: 12
    radius.full: 999
    border.width: 1
    scrollbar.width: 10
    content.max_width: 680
    nav.width: 200
    nav.item_height: 42
    nav.padding_x: 12
    nav.gap: 4
    row.min_height: 54
    row.padding_y: 16
    card.padding_x: 20
    card.padding_y: 8
    card.gap: 20
    control.height: 36
    control.width: 320
    control.width_wide: 400
    control.width_numeric: 160
    select.width: 200
    input.padding_x: 12
    input.padding_y: 8
    input.gap: 8
    textarea.min_height: 120
    button.padding_x: 12
    icon_button.size: 36
    icon_button.size_small: 32
    icon_button.size_large: 42
    toggle.width: 44
    toggle.height: 26
    toggle.knob: 20
    toggle.inset: 3
    checkbox.size: 24
    checkbox.gap: 8
    checkbox.row_height: 32
    dropdown.row_height: 36
    dropdown.row_height_description: 44
    dropdown.row_padding_x: 8
    dropdown.row_padding_y: 4
    dropdown.padding: 4
    dropdown.offset_y: 4
    dropdown.max_height: 240
    tab.height: 40
    tab.font_size: 14
    tab.gap: 20
    tab.padding_x: 4
    tab.underline_height: 2
    tab.dot: 6
    badge.height: 20
    badge.padding_x: 6
    badge.font_size: 12
    key_badge.height: 26
    key_badge.padding_x: 8
    key_badge.gap: 4
    key_badge.font_size: 12
    chip.height: 28
    chip.padding_x: 10
    chip.gap: 6
    chip.font_size: 13
    list.row_height: 44
    list.group_height: 44
    list.row_padding_x: 12
    list.card_padding: 10
    list.action_size: 32
    list.action_gap: 4
    dialog.width_small: 420
    dialog.width_medium: 640
    dialog.width_large: 800
    dialog.max_height: 720
    dialog.padding_x: 24
    dialog.padding_y: 20
    dialog.header_height: 56
    dialog.footer_height: 64
    dialog.gap: 16
    dialog.title_size: 18
    overlay.width: 520
    overlay.dim_alpha: 0.48
    tooltip.padding_x: 8
    tooltip.padding_y: 4
    tooltip.font_size: 13
    preview.height: 180
    sftp.sidebar_width: 320
    sftp.sidebar_min_width: 240
    sftp.sidebar_max_width: 560
    preview.padding: 16
    link_card.height: 56
    link_card.padding_x: 12
    link_card.gap: 12
    empty_state.max_width: 520
    empty_state.padding_x: 24
    empty_state.padding_y: 32
    empty_state.gap: 10
    text.body: 14
    text.desc: 13
    text.title: 24
    text.section: 16
    text.heading: 18
    text.small: 12
    line_height.body: 20
    line_height.desc: 18
    line_height.title: 32
    line_height.section: 22
    line_height.heading: 24
    line_height.small: 16
    top_bar.height: 38
    top_bar.action_width: 38
    top_bar.pill_height: 32
    top_bar.pill_picker_width: 128
    top_bar.pill_settings_width: 96
    window_control.width: 46
    status_bar.height: 26
    menu.width: 236
    menu.row_height: 36
    menu.padding: 4
    toast.height: 36
    toast.max_width: 320
    progress.height: 6
  ```
<!-- THEME_PAPER_LIGHT_YAML:END -->

## 5. 字体

### 5.1 推荐组合

| 用途 | 首选 | 回退 |
| --- | --- | --- |
| UI 英文 | Inter | system-ui |
| UI 中文 | PingFang SC / Microsoft YaHei / Noto Sans CJK SC | sans-serif |
| 终端 | JetBrains Mono | Cascadia Code, SFMono-Regular, Consolas, monospace |
| 图标 | Lucide | 内置几何图标 |

### 5.2 字体配置

  ```yaml
  app:
    font:
      ui: Inter
      mono: JetBrains Mono
      cjk_fallback:
        - PingFang SC
        - Microsoft YaHei
        - Noto Sans CJK SC
      ui_size: 14
      mono_size: 14
      line_height: 1.25
      ligatures: true
  ```

### 5.3 授权

- Inter：SIL Open Font License。

- JetBrains Mono：SIL Open Font License。

- Lucide：ISC License。

- 系统字体不随应用分发，按平台回退。

## 6. 间距与圆角

间距、圆角与边框宽度统一由 §2.7 的 `metrics:` 令牌驱动（`space.*`、`radius.*`、`border.width`、`card.*`、`row.*`）：

  ```yaml
  metrics:
    space.xxs: 2
    space.xs: 4
    space.sm: 8
    space.md: 16
    space.lg: 24
    space.xl: 32
    radius.sm: 6
    radius.md: 8
    radius.lg: 12
    radius.full: 999
    border.width: 1
  ```

  > 圆角统一遵循 `docs/12-ui-design.md` §2：输入/下拉/小徽标 `radius.sm`（默认 6）、按钮/列表项/下拉面板 `radius.md`（默认 8）、卡片/弹窗/顶部浮层 `radius.lg`（默认 12）；界面各处不得写死其他圆角值。`layout:` 不是配置字段，尺寸统一由 `metrics:` 表达。

## 7. 密度

UI 间距、行高、控件高度、圆角与字号由主题 `metrics:` 令牌统一控制（见 §2.7 与 `docs/12-ui-design.md` §2.1/§2.2），不使用固定的界面密度表。需要调整界面疏密时，修改 `metrics:` 令牌或 `app.ui_scale`（整体放大模式）即可。

`app.density`（`compact` / `cozy` / `comfortable`）当前仅作为终端内边距的缺省回退：当 Profile `appearance.padding` 未设置时分别使用 `12 / 16 / 20` px，不改变 UI 控件密度。

终端字符密度不受 UI 字号/缩放影响，由终端 `font_size` 与 cell padding 决定。

> 视觉减噪约束：默认 UI 文字 ≥ 13px；12px 仅用于确实必要的次要信息（如紧凑 badge/key_badge），不得用大量小字堆叠；交互优先用图标 + 正常文字；非必要元数据默认隐藏。

## 8. 终端颜色规则

- 程序通过 SGR 指定颜色时，使用 ANSI/TrueColor，不被主题覆盖。

- 默认 foreground/background 使用 `text.primary` / `bg.terminal`。

- 选区颜色必须叠加在 ANSI 背景之上，保持可读。

- cursor 使用 `accent.primary`，并增加对比边框。

- 链接使用 `text.link`。

## 9. 可访问性

- 正文对比度 ≥ 4.5:1。

- 大字文本 ≥ 3:1。

- 控件边界 ≥ 3:1。

- 状态不得只靠颜色区分。

- 焦点环在深浅主题下都可见。

- 支持 `reduce_motion`。

- 支持高对比主题作为后续内置主题。

## 10. 主题解析

- 主题可以继承另一个主题。

- `tokens`、`ansi`、`icons` 与 `metrics` 都支持深度合并（`metrics` 子覆盖父，缺失键回退默认值）。

- 未知 Token / ANSI / 图标键 / metrics 键报错，避免拼写错误静默失效；metrics 非法值（非数字、NaN/无穷、`<= 0`）与越界值（`icon.size.nav < 24`、`icon.size.inline < 16`、`icon.size.nav_item < 16`、`overlay.dim_alpha > 1`）报明确错误。

- GUI 启动时验证所有必需 Token 与 metrics 范围（`ResolvedTheme::validate_required`）。

- 主题切换通过修改 Global Profile 的 `app.theme`，不通过设置窗口；修改配置文件中的 `tokens:` / `icons:` / `metrics:` 即可换肤与调整疏密。
- **主题导入**：GUI「外观 → 配色方案」的「导入主题」按钮通过原生文件选择器选取 `.yaml` / `.yml` / `.json`（仅普通文件、UTF-8、≤ 1 MiB）。Windows 使用原生文件对话框精确筛选主题格式（`Theme files (*.yaml;*.yml;*.json)`，不再出现通用文件类型大列表或“所有文件”）；其他平台因 `gpui-pre 0.3.12` 的 `PathPromptOptions` 不支持按扩展名过滤，由选择器提示文本标注可接受扩展名并在选择后校验（缺失扩展名单独报错，其他扩展名给出明确提示），未通过校验的文件不读取、不落盘。
  - 文件名规范化：扩展名大小写不敏感；主题 id/name 由 `file_stem` 推导时移除 `.yaml`/`.yml`/`.json`/`.theme` 等已知后缀链（如 `Ocean Breeze.theme.yaml` → name `Ocean Breeze`、id `ocean-breeze`），分隔符规范为空格；非 ASCII 或纯标点文件名保留合法显示名（无可用名称时回退 `Imported Theme`），id 仅由 ASCII 字母/数字/`-`/`_` 组成（无法生成时回退 `theme`，冲突时以数字后缀重命名）。
  - Rabby 主题 YAML：要求 `schema_version: 1`（整数）、`kind: theme`、合法 `id`（字母/数字/`-`/`_`，≤128）与 `name`，可选 `mode`（`dark`/`light`，缺省按 `extends` 或背景亮度推断）、`extends`、`tokens`/`ansi`/`icons`/`metrics`；YAML/JSON 语法解析失败、schema 字段类型或分区形态错误（非映射/非十六进制字符串）、未知字段、未知 token/图标键/metrics、非法颜色/尺寸、缺失必需 token/ANSI/metrics、继承循环或父主题缺失均在落盘前拒绝并返回明确错误。
  - 常见终端配色 JSON/YAML：识别 Windows Terminal color scheme（含单元素 `schemes` 列表）与 Tabby 风格 `colors` 映射（`background`/`foreground`/`cursorColor`/`selectionBackground`/`black`..`brightWhite` 等），映射到语义 `tokens` 与 ANSI 16 色并规范化输出 `kind: theme` YAML；无法识别或颜色非法时给出明确错误且不落盘。
  - 保存与冲突：生成的 Profile 经 Core `profile.create`/`profile.save` 保存（不直接写用户文件），成功后通过 Profile 事件与 `profile.read` 热加载到 `ThemeRegistry` 与主题卡片并立即生效；与内置或已有用户配置冲突时弹出确认对话框（展示主题名称与预览），支持覆盖（用户主题用最新 revision `profile.save`，内置主题以用户覆盖方式 `profile.create`）、重命名（生成唯一 id/name 后缀）或取消。

## 11. 与 GPUI Kit 的映射

`gpui-kit` 提供 Theme / ThemeColor 与语义变量。应用层建立映射：

  ```text
  profile token → app ThemeRegistry → gpui-kit ThemeColor → GPUI style
  ```

终端渲染器不依赖 `gpui-kit` 的主题组件，直接消费同一份 resolved token，保证终端与 UI 一致。
