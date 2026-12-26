---
name: dotterm-ui-design
description: Dotterm GUI 设计系统与控件核验流程。用于任何设置页、配置和连接页/弹窗、控件、表单布局、Tab 分页、MCP/插件页面、状态栏或浮层的设计、实现、重构与验证；强制遵循 Tabby 风格、统一表单布局、移除无效控件并逐项核验控件有效性。
---

# Dotterm UI 设计与控件核验

## 概述

本 Skill 约束 Dotterm GPUI 界面（设置页、配置和连接、MCP/插件页、弹窗、浮层、控件）的设计与实现。所有 UI 变更必须先遵循 [docs/12-ui-design.md](../../../docs/12-ui-design.md)，做到：**Tabby 风格、低信息密度、统一对齐、长页面分 Tab、每个控件真实有效、无占位页/死控件**。

## 何时使用

- 新增/修改设置页、配置和连接列表或编辑弹窗、MCP/插件页、选择器/浮层、状态栏、设置导航；
- 修改任意表单行、下拉、开关、输入框、按钮、Tab、弹窗样式或布局；
- 需要核查“某个控件是否真的生效”、清理不支持页面/无效控件；
- 任何涉及 `apps/gui/**` 与 `apps/gui/locales/**` 的 UI 开发。

## 强制工作流

1. **先读规范与上下文**：读 `docs/12-ui-design.md`、本 Skill 的 `references/ui-checklist.md` 与 `references/tabby-reference.md`；涉及具体页面时读对应源码与 locale。
2. **确认范围与控件清单**：列出本次涉及的页面/弹窗/控件；为每个控件标注：id、配置字段或 UI 行为、当前状态（有效/无效果/不支持）、计划（实现/修复/删除）。
3. **先统一组件，再改页面**：优先使用/扩展共享组件（FormRow、TabStrip、SelectDropdown、Toggle、Input、Dialog、PageShell）；不要在各页面复制粘贴不同宽度、间距、字号或自绘画法。
4. **按 Tabby 范式布局**：
   - 表单行：左侧标题 + 1–2 行简短说明，右侧固定宽度控件；全页对齐一致。
   - 下拉必须是 anchored dropdown（贴控件下方、同宽、支持键盘/选中项/点击外部关闭），禁止按点击坐标弹出类似右键菜单的伪下拉。
   - 控件超过约 8 个或 ≥2 个语义分组时页面顶部用 Tabby 风格 TabStrip 分页；同一层最多两级（页面 Tab + 弹窗 Tab）。
   - 弹窗固定头尾、内容可滚动；保存/取消固定右对齐。
5. **控制信息密度**：label 简短；description 只在“不写会误解”时出现，最多 1–2 行；禁止大段小字说明墙、重复状态、把路径/技术细节全铺在界面；正文 ≥13px；用户可见文案不用 “Profile”。
6. **逐个控件落实有效性**：
   - 控件必须落到真实 Core 配置字段/事件/命令或真实 UI 行为；无效果且无法支持的直接删除（含文案、locale、测试、e2e 断言）。
   - 保留的每个控件都要有验证：操作 → UI 变化 → Core 持久化/热更新 → 重新进入/重启后保持；或纯 UI 行为的明确断言。
   - 不能以“窗口没崩”作为通过标准；在 `apps/gui` 单测/源码结构测试与 `scripts/e2e/gui-e2e` 真机模块中补断言。
7. **按需 Mockup**：除非用户明确要求先看 UI 示意图/截图，否则**不要生成 mockup 或等待确认**，直接实现并测试；用户明确要求时才用 `assets/settings-mockup-template.html` 生成 HTML 示意（或 ASCII/表格），确认后再写代码。
8. **验证与报告**：运行相关 `cargo test -p dotterm-gui`、`cargo test -p dotterm-gui --no-default-features`（注意共享 target 覆盖问题，见 checklist）、以及相关真机 GUI e2e；报告中贴出真实结果与控件核验表。

## 本项目的既定清理决策

- 导航保留（9 项，顺序固定）：常规（原应用+窗口）、外观（顶部 Tab：字体 / 配色方案）、配置和连接、终端、**配置同步（保留，后续再设计同步能力，仅信息卡）**、快捷键、MCP、插件、配置文件。
- 删除占位页：`保险库（Vault）`、`Shell`、`SSH`（仅说明/跳转，无真实配置项）；原 `应用`/`窗口` 合并为 `常规`，原 `配色方案` 并入 `外观` Tab；同步清理导航、locale、测试与 e2e。
- 顶部栏齿轮左侧提供 `?` 帮助按钮，打开贴按钮的 anchored 浮层（版本、GitHub 仓库、报告问题、打开配置文件夹），不新开设置页、无暗色遮罩；再次点击/外部点击/`Esc` 关闭（`Esc` 优先）；「打开配置文件夹」仅在帮助浮层保留。
- MCP 页拆分为顶部 Tab：`基本 / 监听与认证 / 访问控制 / 限额 / 工具权限`。
- 配置和连接弹窗按 Tabby `editProfileModal` 分 Tab，只保留 Dotterm 支持的字段：
  - SSH：通用 / 认证 / 安全；Local：通用 / Shell；WSL：通用 / 环境；Serial：通用 / 串口参数；Telnet：通用 / 连接。
- 删除空分组/空说明块（如终端页“渲染”说明块）和任何无效控件。
- `配置文件` 原始 YAML 编辑页暂保留但需统一视觉。

## 真机验证与协作约束

- **多个 Agent/窗口禁止同时驱动真实 GUI**：运行任何 `run-gui-e2e.ps1` 前必须获得独占锁 `D:/Workplace/Codes/.dotterm-gui-e2e.lock`（原子创建目录，等待重试，结束删除）；细节见 `references/ui-checklist.md`。
- 共享 target 下先 `cargo test -p dotterm-gui --no-default-features` 会覆盖 `dotterm-gui.exe` 为非 GPU 桩；跑 GUI e2e 前必须重新 `cargo build -p dotterm-gui`（默认 GPU）。
- 不修改 `.cargo/config.toml`、不 push；提交格式 `<type>(<scope>): <中文摘要>`。
- 文档/进度/CHANGELOG 由主 Agent 统一更新（除非任务明确要求）；新增文档需遵守 `docs/00-index.md` 规范并运行 `cargo run -p dotterm-docs -- --write/--check`。

## 资源

- `references/ui-checklist.md`：布局/控件/文案/验证/真机锁与常见坑清单。
- `references/tabby-reference.md`：Tabby 参考截图/源码位置与页面映射。
- `assets/settings-mockup-template.html`：仅在用户明确要求 mockup 时使用的自包含 HTML 模板。
- 规范正文：`docs/12-ui-design.md`。
