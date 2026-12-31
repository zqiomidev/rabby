---
name: ui-design
description: Rabby GUI 设计规范执行与控件核验流程。用于任何设置页、配置和连接页/弹窗、控件、表单布局、Tab 分页、MCP/插件页面、状态栏或浮层的设计、实现、重构与验证；强制先读 docs/12-ui-design.md 与 docs/07-theme-design.md，按方案 A 居中分组卡片、图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联 16）、即时生效无冗余保存按钮、全复用控件与模态框、禁止私造原生控件接口、颜色/尺寸/图标全令牌化零硬编码、禁止斜体、移除无效控件并逐项核验控件有效性与实际 Review 流程执行。
---

# Rabby UI 设计与控件核验流程

## 概述与真相源

本 Skill 约束 Rabby GPUI 界面（设置页、配置和连接、MCP/插件页、弹窗、浮层、控件、状态栏、底部 dock）的执行流程与核验清单。

- **设计规范细节唯一真相源**：[docs/12-ui-design.md](../../../docs/12-ui-design.md)（原则、布局/令牌、控件、页面与分页、文案密度、控件有效性、Mockup、反例、模块结构、保留能力与不做项）；主题令牌与字体唯一真相源：[docs/07-theme-design.md](../../../docs/07-theme-design.md)。本 Skill 只规定 Agent 如何执行与核验，不重复规范正文；细节一律以 docs/12、docs/07 对应章节为准。
- **本目录是项目 Skill 唯一源**：`.qoder/skills/ui-design`、`.workbuddy/skills/ui-design` 均软链接到 `.agents/skills/ui-design`，修改只改 `.agents` 源。
- 所有 UI 变更必须先读 [docs/12-ui-design.md](../../../docs/12-ui-design.md)（至少 §1–§6、§9–§10）、[docs/07-theme-design.md](../../../docs/07-theme-design.md) 相关令牌章节、本 Skill 的 `references/ui-checklist.md` 与 `references/tabby-reference.md`。

## 必须遵守的规范红线（细节见 docs/12 对应章节）

- **方案 A 居中分组卡片 + 侧栏内嵌圆角面板**：布局、间距、圆角、表单行、卡片与导航选中态见 docs/12 §1–§2。
- **图标按角色分档**：主图标 `metrics.icon.size.nav`（24）、设置侧栏导航项 `metrics.icon.size.nav_item`（20，统一 16-viewBox 线性 SVG）、内联/affix/按钮内/chevron `metrics.icon.size.inline`（16，命中区 ≥32）；Shell/Profile 徽标盒 `badge.height`（20）、字形 `icon.size.inline`（16）、自定义 SVG `ui_custom_svg`（24）；禁止 `<16`、档位误用、Unicode/Emoji 图标、为表单行/分区标题新增图标。见 docs/12 §1、§2.1、§2.3。
- **全复用控件、禁止私造接口**：所有控件（含弹窗/浮层、表单行、下拉、开关、输入框、按钮、Tab、卡片、导航）统一使用 `apps/gui/src/gpu_app/widgets/`（及 `crates/ui-kit`）共享组件与统一 `Dialog`；禁止页面按原生 GPUI 控件私拼弹窗/表单、禁止页面专属控件接口、禁止复制粘贴同类控件实现；新形态先扩展共享组件再调用。见 docs/12 §1、§3.6、§6。
- **零硬编码、禁止斜体**：颜色/图标色走 `tokens:`/`icons:`，尺寸/字号/行高/间距/圆角/阴影走 `metrics:`（均来自 `kind: theme` / `global.yaml`）；源码不得出现裸 `rgb()`/`#hex`/散写 `px()` 尺寸；UI 文本禁止斜体（高亮规则数据里的 italic 样式开关不属于 UI 文案）。新增令牌须同步 `crates/theme`、docs/07、docs/12。见 docs/12 §1、§2.1 与 docs/07 §2.7。
- **即时生效、无非必要「应用/保存」按钮**：单字段设置改动后立即写回 Core 并热更新，不渲染常驻「应用/保存」按钮与「已保存」静态文字，反馈用短时 toast；仅联动编辑区块（如编辑配置弹窗多字段表单）保留唯一主操作按钮。见 docs/12 §1、§3.5。
- **控件必须真实有效**：每个可见控件必须落到真实 Core 配置字段/事件/命令或真实 UI 行为，并逐项验证；无效果且不支持的控件与页面直接删除（含文案、locale、测试与 e2e）。见 docs/12 §6。
- **页面与交互规范**：设置导航 13 项及顺序、各页控件/分页（含 MCP 3 Tab、配置同步页、配置文件页、触发器页）、设置主视图（不占标签位）、连接选择器/快速连接/密码与波特率浮层、状态栏右侧操作段顺序、底部命令 dock、SSH SFTP 侧边栏等全部以 docs/12 §4 为准；主题导入等见 docs/07 §10；配置同步见 docs/14；SFTP/SCP 见 docs/15；保留能力与明确不做见 docs/12 §10。
- **模块结构与文件规模**：`apps/gui/src/gpu_app/` 按职责目录化，单文件 ≤1200 行（源码守护测试约束），不得恢复旧单文件，`main.rs` 仅入口与测试模块声明。见 docs/12 §9。

## 何时使用

- 新增/修改设置页、配置和连接列表或编辑弹窗、MCP/插件页、选择器/浮层、状态栏、底部 dock、设置导航；
- 修改任意表单行、下拉、开关、输入框、按钮、Tab、弹窗样式或布局；
- 调整图标尺寸、间距、圆角、主题配色或任何令牌；
- 需要核查“某个控件是否真的生效”、清理不支持页面/无效控件；
- 任何涉及 `apps/gui/**` 与 `apps/gui/locales/**` 的 UI 开发。

## 强制工作流

1. **先读规范与上下文**：读 `docs/12-ui-design.md`（含 §1–§6、§9–§10）、`docs/07-theme-design.md` 相关章节、本 Skill 的 `references/ui-checklist.md` 与 `references/tabby-reference.md`；涉及具体页面时读对应源码、locale 与相关专题（docs/14/15/06）。
2. **确认范围与控件清单**：列出本次涉及的页面/弹窗/控件；为每个控件标注：id、配置字段或 UI 行为、当前状态（有效/无效果/不支持）、计划（实现/修复/删除）。
3. **先统一组件与令牌，再改页面**：优先使用/扩展共享组件（`PageShell`、`section_card`、`FormRow`、`TabStrip`、`SelectDropdown`/`anchored_select`、`Toggle`、`Input`/`textarea_box`/`readonly_field`（含 `readonly_field_with_slot`）、`segmented_control`/`segmented_control_with_ids`、`button`/`icon_button`/`pill_button`、`badge`/`key_badge`、`OpenFolderField`、共享 `Dialog`、`elevated_panel`/`dropdown_panel` 菜单基底等）与令牌（`Palette`、`metrics`）；不要在各页面复制粘贴不同宽度、间距、字号或自绘画法，不写死颜色/尺寸/图标大小，不按原生控件私造弹窗或专属接口，不用斜体。
4. **按 docs/12 规范实现布局与控件**：
   - 布局/卡片/表单行/控件列/图标分档/令牌/弹窗/文案密度严格对照 docs/12 §1–§5：内容列居中、语义分块进 `section_card`、表单行左标题+简短说明右固定控件、全页对齐；图标走令牌分档且命中区达标；下拉为 anchored dropdown；有限枚举优先选择控件；长页面按语义分 Tab；弹窗固定头尾、内容可滚动。
   - 页面与控件编号、ID、分页结构、状态栏/底栏/浮层交互以 docs/12 §4 为准；不得从 Tabby 复制 Rabby 不支持的 Tab/字段/控件。
5. **控制信息密度**：label 简短；description 只在“不写会误解”时出现，最多 1–2 行；禁止大段小字说明墙、重复状态、把路径/技术细节全铺在界面；正文 ≥13px（紧凑 badge/key_badge 12px 例外）；用户可见文案不用 “Profile”；图标 + 正常字号文字交互，纯图标控件带 tooltip/可访问名称。
6. **逐个控件落实有效性**：
   - 控件必须落到真实 Core 配置字段/事件/命令或真实 UI 行为；无效果且无法支持的直接删除（含文案、locale、测试、e2e 断言）。
   - 保留的每个控件都要有验证：操作 → UI 变化 → Core 持久化/热更新 → 重新进入/重启后保持；或纯 UI 行为的明确断言。
   - 不能以“窗口没崩”作为通过标准；在 `apps/gui` 单测/源码结构测试与 `scripts/e2e/gui-e2e` 真机模块中补断言。
7. **按需 Mockup**：除非用户明确要求先看 UI 示意图/截图，否则**不要生成 mockup 或等待确认**，直接实现并测试；用户明确要求时才用 `assets/settings-mockup-template.html` 生成 HTML 示意（或 ASCII/表格），确认后再写代码。现有 mockup 仅作视觉与布局参考，不得把评审标注/搜索框/旧导航顺序等草图内容当规格（docs/12 §7）。
8. **改动后强制 Review（每次修改完毕、提交前必做）**：逐项对照 `references/ui-checklist.md` §2 与 §2b 审查并修复，结论（已修复项、保留项及理由、grep/测试证据）必须写入自测报告；发现即改，不得只在口头声明。重点类别：
   - **不规范实现**：裸色值/裸尺寸/斜体、图标档位误用（`<16`、主图标 <24、侧栏导航项 <16、16 档用于导航或 20/24 档用于输入框内嵌、命中区 <32）、Emoji 图标、内容区非方案 A 布局或侧边栏非内嵌圆角面板、常驻「应用/保存」按钮或「已保存」静态文字、为表单行/标题新增图标；
   - **绕过共享基础控件**：是否全部使用共享 `FormRow`、`section_card`、`PageShell`、`TabStrip`、`SelectDropdown`、`Toggle`、`Input`、`button`/`icon_button`、统一 `Dialog` 等，有无原生 GPUI 私自拼装弹窗/表单、页面专属接口或同类重复实现；
   - **可提炼基础控件**：本次是否出现新的通用形态；同一形态在 ≥2 处出现时必须提炼/上提到 `apps/gui/src/gpu_app/widgets/`（或 `crates/ui-kit`）后复用，禁止复制粘贴；已废弃的旧包装、旧尺寸常量与死代码应删除；
   - **文件规模与职责目录**：新增/修改代码放入对应职责目录，单文件 ≤1200 行，未恢复旧单文件。
9. **验证与报告**：运行 `cargo test -p rabby-gui --lib`（默认 feature，覆盖 `gpu_app` 模块单测/结构测试）、`cargo test -p rabby-gui --no-default-features`（仅非 GPU 逻辑/源码测试；注意会覆盖本 worktree `target/debug/rabby-gui.exe` 为非 GPU 桩）、必要时 `cargo test -p rabby-gui --lib --features gpu-test connections_ui_tests -- --test-threads=1` 与相关真机 GUI e2e（持独占锁）；并行槽位建议用 `scripts/dev/cargo-parallel.sh`；报告中贴出真实结果、Review 结论与控件核验表。任务结束后按 `self-improvement` Skill 更新 `docs/13-optimization-ledger.md`。

## 本项目的既定清理决策

- **UI 模块结构与文件规模**：GUI 代码按职责目录化（`gpu_app/widgets/`、`controller/`、`chrome/`、`connections/`、`settings/`、`settings_view/`、`config_panels/`、`quick_connect/`、`connections_ui_tests/`、`sftp/`，以及 `settings_config/`、`config_file_edit/`、`source_tests/`）；单文件 ≤1200 行由源码守护测试约束；`main.rs` 只保留入口与测试模块声明；禁止恢复旧单文件 `settings_widgets.rs`/`connections_ui.rs` 等（详见 docs/12 §9）。
- **设置导航**：固定 13 项、顺序与各页内容一律以 docs/12 §4 为准（「关于与帮助」并入「常规」页 Tab，不单独占导航项），不在本 Skill 维护第二份页面清单。
- **删除占位页**：`保险库（Vault）`、`Shell`、`SSH`（仅说明/跳转，无真实配置项）；同步清理导航、locale、测试与 e2e。配置同步页与配置文件 YAML 编辑页按 docs/12 §4 保留为真实页面。
- **侧边栏不放「返回工作区」与用户账户**：不渲染「返回工作区」入口，底部不渲染登录用户、头像、账号名或账户齿轮。
- **删除空分组/空说明块**（如终端页“渲染”说明块）和任何无效控件；**不再支持外部编辑器配置与右键编辑 Profile/外部编辑配置文件入口**；**分屏暂缓**（docs/12 §10）。
- **原生能力边界**：日志录制与底部命令栏为原生功能，不受 `plugins.entries` 控制；插件仅 `kind: external` 与 `kind: wasm`（无 UI 贡献）；SFTP/SCP 边界见 docs/15（docs/12 §4）。

## 真机验证与协作约束

- **多个 Agent/窗口禁止同时驱动真实 GUI**：运行任何 `run-gui-e2e.ps1` 前必须获得独占锁 `D:/Workplace/Codes/.rabby-gui-e2e.lock`（原子创建目录，等待重试，结束删除）；细节见 `references/ui-checklist.md`。
- 本 worktree 先 `cargo test -p rabby-gui --no-default-features` 会覆盖 `target/debug/rabby-gui.exe` 为非 GPU 桩；跑 GUI e2e 前必须重新 `cargo build -p rabby-gui`（默认 GPU）。每个 worktree 使用各自本地 `target/`；并行槽位运行 cargo 用 `bash scripts/dev/cargo-parallel.sh <args>`（默认本地 `$ROOT/target`，无共享锁）；结束前清理残留 `rabby-daemon.exe`/`rabby-gui.exe` 进程。
- 不修改 `.cargo/config.toml`、不 push；提交格式 `<type>(<scope>): <中文摘要>`。任务结束后按 `.agents/skills/self-improvement/SKILL.md` 复盘并更新 `docs/13-optimization-ledger.md`。
- 文档/进度/CHANGELOG 由主 Agent 统一更新（除非任务明确要求）；新增/修改文档需遵守 `docs/00-index.md` 规范并运行 `cargo run -p rabby-docs -- --write/--check`。

## 资源

- `references/ui-checklist.md`：控件核验表、布局/控件/图标/令牌/页面交互/验证/真机锁与常见坑清单。
- `references/tabby-reference.md`：Tabby 参考截图/源码位置与页面映射，以及 Rabby 相对 Tabby 的偏离说明。
- `assets/settings-mockup-template.html`：仅在用户明确要求 mockup 时使用的自包含 HTML 模板（已内置居中卡片、分档 SVG 图标、即时生效无保存按钮与全令牌）。
- 规范正文：[docs/12-ui-design.md](../../../docs/12-ui-design.md)；主题令牌：[docs/07-theme-design.md](../../../docs/07-theme-design.md)；配置同步：[docs/14-config-sync.md](../../../docs/14-config-sync.md)；SFTP/SCP：[docs/15-sftp.md](../../../docs/15-sftp.md)；已选定方案 A 的设计稿：`target/ui-mockups/settings-redesign.html`、`target/ui-mockups/mcp-redesign.html`（仅视觉参考，评审标注/搜索框/旧导航顺序不实现）。
- 姊妹 Skill `.agents/skills/self-improvement/SKILL.md`：任务复盘与 `docs/13-optimization-ledger.md` 优化账本（每次任务结束必做）。
