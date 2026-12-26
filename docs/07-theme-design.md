---
id: 07-theme-design
title: "主题与设计令牌"
summary: "主题 Profile、语义 Token、图标与 ANSI 调色板、密度与可访问性"
type: spec
status: current
order: 7
updated: 2026-12-26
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
| `bg.terminal` | 终端默认背景 |
| `bg.selection` | 文本选区 |
| `bg.hover` | 列表 hover |
| `bg.active` | 当前项背景 |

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
| `accent.primary` | 主操作、选中态 |
| `accent.secondary` | 次强调 |
| `status.success` | 成功、已连接 |
| `status.warning` | 警告、重连中 |
| `status.danger` | 错误、失败 |
| `status.info` | 信息 |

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

`kind: theme` 可声明可选 `icons:` 调色板，统一控制 Shell/Profile 徽标颜色；缺失的 key 回退 GUI 内置默认色，旧主题无需补写。继承规则与 `tokens`/`ansi` 相同：沿 `extends` 链深合并（子主题覆盖同名 key）。

| Key | 用途 |
| --- | --- |
| `shell.git_bash` | Git Bash 徽标背景 |
| `shell.bash` | Bash 徽标背景 |
| `shell.cmd` | CMD 徽标背景 |
| `shell.powershell` | Windows PowerShell 徽标背景 |
| `shell.pwsh` | PowerShell 7（pwsh）徽标背景 |
| `shell.local` | 通用本地终端徽标背景 |
| `shell.wsl` | WSL 徽标背景 |
| `shell.ubuntu` | Ubuntu 徽标背景 |
| `shell.debian` | Debian 徽标背景 |
| `shell.ssh` | SSH 徽标背景 |
| `shell.serial` | 串口徽标背景 |
| `shell.telnet` | Telnet 徽标背景 |
| `icon.foreground` | 徽标内字形/自定义图标前景色（默认白色） |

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

颜色优先级（docs/03 §4）：Profile 显式 `icon_color` > 主题 `icons.shell.*` > 内置默认色。自定义 SVG 图标（`icon: custom:<name>`）本身由 Core 从 `<profile_dir>/icons/<name>.svg` 安全加载后经 `ProfileDocument.icon_svg` 下发，GUI 以单色 alpha mask 绘制，前景色取 `icon_color` > `icons.icon.foreground` > `text.secondary`。

## 3. 内置主题：Graphite Dark

  ```yaml
  schema_version: 1
  id: graphite-dark
  kind: theme
  name: Graphite Dark
  mode: dark

  tokens:
    bg.canvas: "#0D0D0D"
    bg.surface: "#121212"
    bg.elevated: "#1F1F1F"
    bg.terminal: "#171717"
    bg.selection: "#0954A0"
    bg.hover: "#242424"
    bg.active: "#2D2D2D"

    text.primary: "#D6D6D6"
    text.secondary: "#A0A0A0"
    text.muted: "#6E6E6E"
    text.inverse: "#FFFFFF"
    text.link: "#3794FF"

    border.subtle: "#1E1E1E"
    border.default: "#2E2E2E"
    border.strong: "#454545"
    focus.ring: "#3794FF"

    accent.primary: "#3794FF"
    accent.secondary: "#C586C0"
    status.success: "#3FB950"
    status.warning: "#D29922"
    status.danger: "#F85149"
    status.info: "#3794FF"

    syntax.key: "#3794FF"
    syntax.string: "#98C379"
    syntax.number: "#D19A66"
    syntax.comment: "#6A737D"
    syntax.punctuation: "#D6D6D6"
    syntax.invalid: "#F85149"
    syntax.secret: "#D19A66"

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
  ```

## 4. 内置主题：Paper Light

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
  ```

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
      ui_size: 13
      mono_size: 13
      line_height: 1.25
      ligatures: true
  ```

### 5.3 授权

- Inter：SIL Open Font License。

- JetBrains Mono：SIL Open Font License。

- Lucide：ISC License。

- 系统字体不随应用分发，按平台回退。

## 6. 间距与圆角

  ```yaml
  layout:
    space:
      1: 4
      2: 8
      3: 12
      4: 16
      6: 24
      8: 32
    radius:
      sm: 4
      md: 6
      lg: 8
      full: 999
    border_width: 1
  ```

  > 圆角统一遵循 `docs/12-ui-design.md` §2：输入/小徽标 `4`、按钮/列表项 `6`、卡片/弹窗/浮层 `8`；界面各处不得写死其他圆角值。

## 7. 密度

  ```yaml
  app:
    density: compact
  ```

| 密度 | 列表行高 | 控件高度 | 字号 |
| --- | --- | --- | --- |
| compact | 28px | 28px | 12–13px |
| cozy | 34px | 32px | 13–14px |
| comfortable | 40px | 36px | 14–15px |

终端字符密度不受 UI density 影响，由 `font_size` 与 cell padding 决定。

> 视觉减噪约束：默认 UI 文字 ≥ 13px；12px 仅用于确实必要的次要信息，不得用大量小字堆叠；交互优先用图标 + 正常文字；非必要元数据默认隐藏。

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

- `tokens` 与 `ansi` 都支持深度合并。

- 未知 Token 报错，避免拼写错误静默失效。

- GUI 启动时验证所有必需 Token。

- 主题切换通过修改 Global Profile 的 `app.theme`，不通过设置窗口。

## 11. 与 GPUI Kit 的映射

`gpui-kit` 提供 Theme / ThemeColor 与语义变量。应用层建立映射：

  ```text
  profile token → app ThemeRegistry → gpui-kit ThemeColor → GPUI style
  ```

终端渲染器不依赖 `gpui-kit` 的主题组件，直接消费同一份 resolved token，保证终端与 UI 一致。
