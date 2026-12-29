---
name: ui-design
description: Rabby GUI 设计系统与控件核验流程。用于任何设置页、配置和连接页/弹窗、控件、表单布局、Tab 分页、MCP/插件页面、状态栏或浮层的设计、实现、重构与验证；强制遵循方案 A 居中分组卡片、图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）、即时生效无冗余保存按钮、全复用控件与模态框、禁止私造原生控件接口、颜色/尺寸/图标全令牌化零硬编码、禁止斜体、移除无效控件并逐项核验控件有效性。
---

# Rabby UI 设计与控件核验

## 概述

本 Skill 约束 Rabby GPUI 界面（设置页、配置和连接、MCP/插件页、弹窗、浮层、控件）的设计与实现。所有 UI 变更必须先遵循 [docs/12-ui-design.md](../../../docs/12-ui-design.md)，做到：**方案 A 居中分组卡片、图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）、即时生效无冗余保存按钮、全复用控件与模态框、禁止私造原生控件接口、颜色/尺寸/图标全令牌化零硬编码、禁止斜体、低信息密度、统一对齐、长页面分 Tab、每个控件真实有效、无占位页/死控件**。

本 Skill 是唯一真相源，项目内 skill 目录（`.workbuddy/skills/ui-design`、`.qoder/skills/ui-design`）均软链接到此处，修改请改本目录。

## 设计语言硬约束（用户拍板，违反即验收不通过）

### 1. 图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）

- **只放大已有图标，不新增图标**：仅对界面中原本已存在的图标调整尺寸；**禁止为表单行、分区标题等原本无图标的位置新增图标**，保持与参考图一致的克制密度。
- **分档令牌**（一律走 `metrics.icon.size.*`，禁止在调用点写死数字或颜色）：
  - **主图标档 `metrics.icon.size.nav = 24`**：关于页 Logo、空状态等一级/独立主图标，≥24×24（统一走 `ui_icon_nav(name, &p, color)` 与 `ui_custom_svg`；禁止缩小到 16）。
  - **侧栏导航项档 `metrics.icon.size.nav_item = 20`**：设置页左侧 12 项导航图标统一走 `ui_icon_nav_item(name, &p, color)`；全部为同一套 16-viewBox 线性描边 SVG（禁止 FontAwesome 实心 512 字形或 Emoji），相近语义页面需可区分（外观 palette / 高亮 highlighter / 会话日志 file-text）。
  - **内联 / 辅助档 `metrics.icon.size.inline = 16`**：输入框内嵌图标（密码眼睛、重新生成、清除等 affix）、按钮内图标（含顶栏「选择配置」「设置」胶囊内图标）、行内操作与下拉 chevron，视觉尺寸 16×16（统一走 `ui_icon_inline(name, &p, color)`）；旧 14/15px 内联图标按此档统一到 16。
  - **Shell/Profile 徽标**：徽标盒 `metrics.badge.height`（20）、徽标内字形 `icon.size.inline`（16）、自定义 SVG `ui_custom_svg`（24）；不得用 `size*0.66` 裸比例或 `<16` 字形。
- **禁止 <16 的图标；禁止把 16 档误用到导航项/主图标、把 20 档误用到输入框内嵌、把 24 档误用到输入框内嵌**；只有纯装饰性状态点（圆点）可用非图标尺寸。
- **视觉尺寸与命中区解耦**：内联图标视觉 16 时，可点击命中区保持 ≥32×32（或 affix 区 36px 高、顶栏胶囊按钮高 32），满足可访问性最小点击目标，不因图标缩小而缩小点击区。
- 图标本身用 `apps/gui/src/gpu_app/icons.rs` 的线性 SVG（alpha mask + `text_color` 主题色），**不允许用 Unicode/Emoji 字符当图标**；配套留白：导航项高 ≥42、操作按钮高 ≥36。

### 1b. 即时生效，无非必要「应用/保存」按钮

- 设置项变更后**立即写回 Core 并热更新**，不要求用户点「应用」「保存」；页面不渲染常驻的应用/保存按钮与「已保存」静态提示，反馈用短时 Toast。
- **例外**：仅当某一块配置的多个字段必须联动编辑、成组校验后一次性生效时（如编辑配置弹窗的多字段表单），才在该区块保留唯一一个主操作按钮；MCP 页监听与认证也已改为即时防抖校验（无保存按钮）。

### 1c. 侧边栏不放「返回工作区」与用户账户

- 不渲染「返回工作区」入口；底部不渲染登录用户、头像、账号名或账户齿轮；「关于与帮助」已并入「常规」页分页 Tab，不单独占导航项。

### 2. 颜色 / 尺寸 / 图标全令牌化，零硬编码

- **颜色**：只用 `crates/theme` 的语义 token（30 个颜色 token，含 `bg.card` + 可选 `icons:` 图标调色板），经 `Palette` 消费；禁止 `rgb(...)`、`#RRGGBB` 等裸色值，禁止 `util.rs` 中 `DragGhost` 之类的硬编码 `rgb(0x3b6fd4)`。
- **尺寸**：间距、圆角、控件高度、行高、图标尺寸、内容宽度、字号一律走 `metrics:` 数值令牌（与颜色 `tokens:` 并列，均来自 `kind: theme` / `global.yaml` 配置文件），**由配置文件驱动、可实时换肤/调整**；禁止在页面里散写 `px()` / `rems()` 常量。进度条统一复用共享 `progress_bar` 与 `metrics.progress.height`（轨道 `bg.active`、填充 `accent.primary`、圆角 `radius.full`，搭配百分比文字）。
- **令牌命名与落点**：颜色 `tokens.<name>`、图标色 `icons.<name>`、尺寸 `metrics.<name>`；新增令牌须同步更新 `crates/theme`（解析/校验/默认值）、`docs/07-theme-design.md`、本 Skill 与 `docs/12-ui-design.md`。
- 判定标准：改一份配置文件即可整体改变配色与疏密，UI 源码搜不到裸色值/裸尺寸数字。

### 3. 方案 A：居中分组卡片布局（已选定）

- 用户已选定**方案 A**（带细边框圆角卡片 + 卡片外分区标题 + 行间细分隔线 + 柔和导航选中态），设计稿见 `target/ui-mockups/settings-redesign.html` 与 `target/ui-mockups/mcp-redesign.html`；内容区不采用无边框浅底/独立表头卡片方案。**设置页侧边栏采用方案 B（内嵌圆角面板）**：`settings-view` 四周留白 `space.sm` + 间距 `space.sm`，`settings-nav` 为 `bg.surface` + 四边 `border.subtle` + `radius.lg` 的独立卡片，宽度 `metrics.nav.width`（默认 200）与标签宽度 190 解耦，无底部固定导航项与底部 spacer、无内部滚动条。
- **设计稿仅作视觉与布局参考**：`settings-redesign.html` 中的侧边栏「搜索设置」、品牌块、旧导航顺序与单一 24px 图标、mockup 中的 `diff-tag` 评审标签、带 Emoji 的 `.note` 说明等**不得**当作产品 UI 实现；产品规范以 `docs/12-ui-design.md`、`docs/07-theme-design.md` 的 tokens/metrics 与本 Skill 为准。
- 设置内容区**水平居中**（`max_w(metrics.content.max_width)` + 居中），不再左对齐贴着导航。
- 把同一语义块的配置**收进一张圆角卡片**（`section_card` 共享组件，卡片底色来自 `bg.card` 令牌、边框/细分隔线来自 `border.subtle`），卡片标题 14px semibold；区块间距、卡片内边距走 `metrics.*`。
- 侧边栏选中态用柔和底色（`bg.active` + `text.primary`），不用高饱和 accent 满底。

### 3b. 全复用控件、禁止私造接口（强制）

- 所有控件——尤其是**模态对话窗口/弹窗**（编辑配置、确认、新建分组、添加命令、选择器、密码/波特率浮层等）——必须是共享可复用组件，统一收敛到 `apps/gui/src/gpu_app/widgets/` / `crates/ui-kit` 的共享 `Dialog`、`progress_bar` 与基础控件集。
- **禁止在页面里按原生 GPUI 控件私自拼装弹窗或表单，禁止新增一套页面专属控件接口，禁止复制粘贴同类控件的不同实现**；需要新形态时先扩展共享组件再调用。
- 主题相关一切属性（图标、颜色、字号、行高、间距、圆角、阴影）全部走 `tokens:` / `icons:` / `metrics:` 令牌，零硬编码；**UI 文本禁止斜体（italic）**。

### 4. 侧边栏底部不放用户/账户信息

- 设置导航侧边栏**底部不渲染登录用户、头像、账号名、齿轮账户入口**；「关于与帮助」已并入「常规」页作为分页 Tab，不附加用户卡片。

## 何时使用

- 新增/修改设置页、配置和连接列表或编辑弹窗、MCP/插件页、选择器/浮层、状态栏、设置导航；
- 修改任意表单行、下拉、开关、输入框、按钮、Tab、弹窗样式或布局；
- 调整图标尺寸、间距、圆角、主题配色或任何令牌；
- 需要核查“某个控件是否真的生效”、清理不支持页面/无效控件；
- 任何涉及 `apps/gui/**` 与 `apps/gui/locales/**` 的 UI 开发。

## 强制工作流

1. **先读规范与上下文**：读 `docs/12-ui-design.md`、本 Skill 的 `references/ui-checklist.md` 与 `references/tabby-reference.md`；涉及具体页面时读对应源码与 locale。
2. **确认范围与控件清单**：列出本次涉及的页面/弹窗/控件；为每个控件标注：id、配置字段或 UI 行为、当前状态（有效/无效果/不支持）、计划（实现/修复/删除）。
3. **先统一组件与令牌，再改页面**：优先使用/扩展共享组件（`PageShell`、`section_card`、`FormRow`、`TabStrip`、`SelectDropdown`/`anchored_select`、`Toggle`、`Input`/`textarea_box`/`readonly_field`（含 `readonly_field_with_slot`）、`segmented_control`/`segmented_control_with_ids`、`button`/`icon_button`/`pill_button`、`badge`/`key_badge`、共享 `Dialog`、`elevated_panel`/`dropdown_panel` 菜单基底等）与令牌（`Palette`、`metrics`）；不要在各页面复制粘贴不同宽度、间距、字号或自绘画法，不写死颜色/尺寸/图标大小，不按原生控件私造弹窗或专属接口，不用斜体。
4. **按居中分组卡片范式布局**：
   - 内容列水平居中，按语义把相关配置收进圆角 `section_card`；表单行：左侧标题 + 1–2 行简短说明，右侧固定宽度控件；全页对齐一致。
   - 图标按角色分档且走尺寸令牌（主图标 24 / 侧栏导航项 20 / 内联 16，命中区 ≥32）；导航项/按钮/行高与留白匹配图标尺寸，不过小也不过大；顶栏右侧使用共享 `pill_button` 胶囊（选择配置/设置），宽度/高度走 `top_bar.pill_*` 令牌、中英文不溢出。
   - 单字段设置即时生效、不渲染「应用/保存」按钮；仅联动编辑区块保留单个主操作按钮。
   - 下拉必须是 anchored dropdown（贴控件下方、同宽、支持键盘/选中项/点击外部关闭），禁止按点击坐标弹出类似右键菜单的伪下拉。
   - 控件超过约 8 个或 ≥2 个语义分组时页面顶部用 Tabby 风格 TabStrip 分页；同一层最多两级（页面 Tab + 弹窗 Tab）。
   - 弹窗固定头尾、内容可滚动；保存/取消固定右对齐。
5. **控制信息密度**：label 简短；description 只在“不写会误解”时出现，最多 1–2 行；禁止大段小字说明墙、重复状态、把路径/技术细节全铺在界面；正文 ≥13px；用户可见文案不用 “Profile”。
6. **逐个控件落实有效性**：
   - 控件必须落到真实 Core 配置字段/事件/命令或真实 UI 行为；无效果且无法支持的直接删除（含文案、locale、测试、e2e 断言）。
   - 保留的每个控件都要有验证：操作 → UI 变化 → Core 持久化/热更新 → 重新进入/重启后保持；或纯 UI 行为的明确断言。
   - 不能以“窗口没崩”作为通过标准；在 `apps/gui` 单测/源码结构测试与 `scripts/e2e/gui-e2e` 真机模块中补断言。
7. **按需 Mockup**：除非用户明确要求先看 UI 示意图/截图，否则**不要生成 mockup 或等待确认**，直接实现并测试；用户明确要求时才用 `assets/settings-mockup-template.html` 生成 HTML 示意（或 ASCII/表格），确认后再写代码。
8. **改动后强制 Review（每次修改完毕必做）**：每轮改动完成后、提交前必须逐项审查并修复：
   - **不规范实现**：是否残留裸色值/裸尺寸、斜体、图标档位误用（<16 图标、主图标档 <24、侧栏导航项档 <16、16 档用于导航或 20/24 档用于输入框内嵌、命中区 <32）、内容区非方案 A 布局、侧边栏非内嵌圆角面板、常驻「应用/保存」按钮、按原生 GPUI 私自拼装的弹窗/表单、页面专属控件接口或同类控件重复实现；
   - **绕过共享基础控件**：所有页面/弹窗/浮层是否都使用共享 `FormRow`、`section_card`、`PageShell`、`TabStrip`、`SelectDropdown`（anchored dropdown）、`Toggle`、`Input`、`button`/`icon_button`、统一 `Dialog`（含 `segmented_control_with_ids`、`readonly_field_with_slot`）等，有无页面私自拼装；
   - **可提炼基础控件**：本次是否出现新的通用形态；同一形态在 ≥2 处出现时必须提炼/上提到 `apps/gui/src/gpu_app/widgets/`（或 `crates/ui-kit`）后复用，禁止复制粘贴；已完成迁移的旧兼容包装/旧常量应删除；
   - Review 结论（已修复项、保留项及理由、grep/测试证据）必须写入自测报告，发现即改，不得只在口头声明。
9. **验证与报告**：运行 `cargo test -p rabby-gui --lib`（默认 feature，覆盖 `gpu_app` 模块单测/结构测试）、`cargo test -p rabby-gui --no-default-features`（仅非 GPU 逻辑/源码测试；注意共享 target 覆盖 exe 桩问题）、必要时 `cargo test -p rabby-gui --lib --features gpu-test connections_ui_tests -- --test-threads=1` 与相关真机 GUI e2e（持独占锁）；并行槽位建议用 `scripts/dev/cargo-parallel.sh`；报告中贴出真实结果、Review 结论与控件核验表。任务结束后按 `self-improvement` Skill 更新 `docs/13-optimization-ledger.md`。

## 本项目的既定清理决策

- **UI 模块结构与文件规模**：GUI 代码按职责目录化（`gpu_app/widgets/`、`controller/`、`chrome/`、`connections/`、`settings/`、`settings_view/`、`config_panels/`、`quick_connect/`、`connections_ui_tests/`，以及 `settings_config/`、`config_file_edit/`、`source_tests/`）；单文件 ≤1200 行由源码守护测试约束；`main.rs` 只保留入口与测试模块声明；禁止恢复旧单文件 `settings_widgets.rs`/`connections_ui.rs` 等（详见 `docs/12-ui-design.md` §9）。
- 导航保留 12 项：常规、外观、配置和连接、终端、配置同步、快捷键、MCP、插件、配置文件、会话日志、高亮、快速命令（「关于与帮助」并入「常规」页 Tab；详见 `docs/12-ui-design.md` §4）。
- 删除占位页：`保险库（Vault）`、`Shell`、`SSH`（仅说明/跳转，无真实配置项）；同步清理导航、locale、测试与 e2e。
- 侧边栏不显示「返回工作区」入口，底部不显示用户/账户/头像卡片。
- 删除空分组/空说明块（如终端页“渲染”说明块）和任何无效控件。
- `配置文件` 原始 YAML 编辑页暂保留但需统一视觉。

## 真机验证与协作约束

- **多个 Agent/窗口禁止同时驱动真实 GUI**：运行任何 `run-gui-e2e.ps1` 前必须获得独占锁 `D:/Workplace/Codes/.rabby-gui-e2e.lock`（原子创建目录，等待重试，结束删除）；细节见 `references/ui-checklist.md`。
- 共享 target 下先 `cargo test -p rabby-gui --no-default-features` 会覆盖 `rabby-gui.exe` 为非 GPU 桩；跑 GUI e2e 前必须重新 `cargo build -p rabby-gui`（默认 GPU）。并行槽位运行 cargo 用 `bash scripts/dev/cargo-parallel.sh <args>`（共享锁 + 刷新源时间戳）；结束前清理残留 `rabby-daemon.exe`/`rabby-gui.exe` 进程。
- 不修改 `.cargo/config.toml`、不 push；提交格式 `<type>(<scope>): <中文摘要>`。任务结束后按 `.agents/skills/self-improvement/SKILL.md` 复盘并更新 `docs/13-optimization-ledger.md`。
- 文档/进度/CHANGELOG 由主 Agent 统一更新（除非任务明确要求）；新增文档需遵守 `docs/00-index.md` 规范并运行 `cargo run -p rabby-docs -- --write/--check`。

## 资源

- `references/ui-checklist.md`：布局/控件/图标/令牌/文案/验证/真机锁与常见坑清单。
- `references/tabby-reference.md`：Tabby 参考截图/源码位置与页面映射，以及 Rabby 相对 Tabby 的偏离说明。
- `assets/settings-mockup-template.html`：仅在用户明确要求 mockup 时使用的自包含 HTML 模板（已内置居中卡片、分档 SVG 图标、即时生效无保存按钮与全令牌）。
- 规范正文：`docs/12-ui-design.md`；主题令牌：`docs/07-theme-design.md`；已选定方案 A 的设计稿：`target/ui-mockups/settings-redesign.html`、`target/ui-mockups/mcp-redesign.html`（仅视觉参考，评审标注/搜索框/旧导航顺序不实现）。
- 姊妹 Skill `.agents/skills/self-improvement/SKILL.md`：任务复盘与 `docs/13-optimization-ledger.md` 优化账本（每次任务结束必做）。
