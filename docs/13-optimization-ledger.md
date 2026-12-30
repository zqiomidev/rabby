---
id: 13-optimization-ledger
title: "Rabby 优化账本（Optimization Ledger）"
summary: "跨任务工程、流程、文档、Skill 与架构优化项的持续记录与决策清单"
type: process
status: current
order: 13
updated: 2026-12-30
tags: [process, ledger, improvement]
---

# Rabby 优化账本（Optimization Ledger）

## 1. 当前摘要

> 本文件记录**跨任务的工程/流程/文档/Skill/架构优化项**。每次任务（开发、重构、审查、合并、排障、波次编排）结束后，按项目 Skill `.agents/skills/self-improvement/SKILL.md` 做一次简短复盘，自动新增/更新/关闭本账本条目。
>
> 关系：`docs/PROGRESS.md` 是产品进度与待办唯一真相源；本账本专注「过程、规范、文档一致性、架构与工具链」等改进项，不记录已完成工作流水账。
>
> 状态：`open` / `in-progress` / `done` / `deferred` / `needs-decision`
> 优先级：`P0` 阻塞或规范冲突（立即修） / `P1` 基础设施与验证（近期修） / `P2` 工程优化（排期修） / `P3` 需产品/架构拍板或长期项

- 最后更新：2026-12-30
- 2026-12-30：完成 AGENTS.md §3 收敛与 UI 规范/Skill 真相源分层（AGENTS 仅保留红线摘要与入口，UI 细则归并 docs/12 与 UI Skill 执行清单；同步修复 Skill/文档冲突），见 §4 与 OPT-015。
- 本轮 P0/P1（已处理，见 §4）：AGENTS/docs 文档冲突收敛、优化账本与自我提升 Skill、测试/构建并发规范与脚本、GUI e2e 脚本向 UIA/新 UI 适配、locale 死 key 清理。
- 兼容清理阶段 1–3 已完成并线性整合（见 §4 与 OPT-014）；`docs/PROGRESS.md`、`CHANGELOG.md`、`AGENTS.md` 已同步本轮无注释模板与 `local-default` 删除语义。
- 待处理：P2 12 项 + P3 7 项（见 §2/§3；2026-12-29 新增 OPT-016 自动更新真机验证缺口、OPT-018 配置同步管理面、OPT-019 cargo-parallel 陈旧锁；2026-12-30 新增 OPT-020 外观终端预览字重面能力提示缺失、OPT-021 SFTP 无子系统快速失败与映射证据、OPT-022 `disable_dynamic_title` 字段/开关去留；OPT-017 优雅退出 RPC 去重已随合并完成），其中 OPT-003 部分已由 WT1 `refactor/ui-module-split` 与 2026-12-28 共享控件整合覆盖；2026-12-28 已落地方案 B/下拉交互/统一路径控件/高亮与快速命令布局/缓存行数/虚拟会话组/常规页增强/Windows 打包（见 §4）；2026-12-29 已合并 9 个功能/修复分支并统一 CLI/MCP/优雅退出/SFTP/设置/主题契约（见 §4），其余条目保持待处理。

## 2. 待处理优化项（P2-P3）

| ID | 优先级 | 分类 | 来源 | 问题与证据 | 建议动作 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| OPT-001 | P2 | 共享组件/Dialog | 回顾 B/C/D | `Dialog` body 有 `max_h` 时滚动不可靠，页面手算高度；`Dialog::top` 与 `top_bar_height()` 疑似重复缩放；缺 trigger-aware backdrop 关闭、右键遮罩关闭、自定义 close id/header actions/error slot、`closable`/busy 保护；默认 `close_on_backdrop=true` 有误关风险 | 在共享层统一提供有界滚动 body/`body_max_height`、统一 top 偏移单位、补齐必要回调/选项并加无头测试；同步 docs/12/Skill | open |
| OPT-002 | P2 | 共享组件/表单 | 回顾 B/C | `FormRow` 默认 py16 偏高，弹窗 720px 内放不下（SSH 高级设置 9 行），页面自造 `modal_toggle_field/modal_field` | 新增共享紧凑弹窗字段行 / `FormRow::dense()` 与令牌，迁移各编辑弹窗 | open |
| OPT-003 | P2 | 共享组件上提 | 回顾 B/C/D/MCP | 仍存在页面内重复形态：`menu_panel/menu_row`（4 处菜单）、`status_segment`、`chip`、`section_header_row`、`list_card`、`row_icon_button`、`empty_state_card`、`code_block`/`inline_error_row`、`icon_segmented_control`、`masked_field`（只读+affix）、`anchored_select` 的 `K: Copy` 约束、`icon_button.close_hover` 只变背景、`badge` 圆点/描边变体、`PageShell` 固定 `page-shell-scroll` id、`section_card` 原始子元素/无底边距/header actions 变体 | WT1 重构分支已按计划上提一部分，合并后核对缺口并补齐/迁移剩余页面；保持通用形态 ≥2 处必须上提 | in-progress |
| OPT-004 | P2 | 令牌/metrics | 回顾 A/B/C/D/MCP | metrics 缺口：`top_bar.height/action_width`、`window_control.width`、`status_bar.height`、`menu.*`、`toast.*`、`control.width_compact/small`、`badge.glyph_size`；现有 109 键有未消费/重复（dialog.title/title heading、badge/key_badge/chip/tooltip font、`radius.full` 未消费）；`icon_button.size_large=42 > TOP_BAR_HEIGHT=38` 矛盾；`BorderWidth` 缺 helper；Shell 徽标字形规则/盒高需明确；状态栏 26/chip 28/快捷行 32 低于 32 命中区的例外需入规范；空态图标从 38/40 缩到 24 需确认；Graphite Dark `border.subtle #1E1E1E` 与 `bg.card #1F1F1F` 对比不足；badge/key_badge 12px 与“默认 ≥13px”需明确例外；`DragGhost::resize` 仍用 `⇔` | 统一补齐/清理 metrics 键与文档；为令牌表建立单一生成源或校验测试；调整暗色 border token 或卡片专用 token；明确命中区/字号/Shell 徽标/空态图标规则并同步 docs/07+docs/12+Skill | open |
| OPT-005 | P2 | UI 行为一致性 | 回顾 B | 高亮规则/高亮组/快速命令组/命令删除直接执行，无二次确认，违背 docs/12 §3.5 | 接入共享确认 `Dialog`，补测试与 e2e | open |
| OPT-006 | P2 | 代码清理/死代码 | 回顾 A/B/C/D | `about.rs UpToDate.latest`、`panel_group_name` 等 dead_code/警告；`settings_widgets` 旧常量/旧包装（WT1 处理中）；`connections.rs` 残留 wrapper/`gpu_app.connections` 空字段（WT1 处理中）；`icons.rs` 旧 `icon()/custom_svg()` 包装；`profile_icons::badge` size 参数；`SettingsField::FontFallback` 状态未渲染（保留或删除需拍板）；日志页外部重载后数值输入实体同步不完整；locale 死 key 审计（除本轮已清 `connections_ui.page_title` 外仍需系统审计；2026-12-30 核对默认终端入口发现 `common.default_terminal`/`common.set_default_terminal` 在 `apps/gui/src` 无引用，待统一审计） | 确认无引用后删除旧兼容/死代码；locale 增加未使用 key 审计；明确备用字体字段去留；补输入实体同步 | open |
| OPT-007 | P2 | 文档/Skill/流程 | 回顾 A/B/C/D/MCP | 文档示例 API 易再次过时；docs/07 §7 旧 density 表已改但仍需后续检查；`profile-store` 主题模板颜色与真实内置主题不一致；mockup 评审标注（diff-tag/note/emoji/搜索设置）易误用。后续需按新 Skill 每次任务后自动登记漂移 | 任务完成复盘时同步检查 docs/Skill/mockup；按 OPT-008/OPT-011 决策推进；将「文档变动先改文档+docs 工具校验」纳入模板 | open |
| OPT-008 | P2 | 测试/验证 | 回顾 A/C/D/B | `main.rs` 源码结构测试与实现强耦合（WT1 迁移/重写中）；`--no-default-features` 不跑 `#[cfg(feature="gpu")]` 模块测试；共享 target 跨 worktree 覆盖（已加并发规范与脚本，仍需观察是否彻底解决）；2026-12-30 实测运行中的 `rabby-daemon.exe`/`rabby-gui.exe` 会锁住共享 target 下同名 exe，`cargo build -p rabby-core` 报 `os error 5（拒绝访问）`，只能 `cargo check` 或等待关闭进程，需明确独立 target/关闭提示流程；e2e 脚本大量静态坐标（本轮改 UIA 过程中持续验证）；`cargo fmt` 是否强制未定；`gpu-test` 依赖真实 Core 测试耗时/易受环境影响；MCP 状态机缺 headless 测试 | 合并 WT1 后确认 `source_tests` 与文件规模守护测试落地；补 MCP headless 交互测试；评估是否统一 rustfmt；持续维护 e2e UIA id；按需要拆分测试层级；补充共享 target 被运行中进程锁定的处理指引 | open |
| OPT-009 | P3 | 架构/主题校验 | 回顾 A | 主题校验双轨：`crates/theme` 严格校验未知 token/metric、下限/alpha，`profile.validate` 只做 schema 类型检查（未知 metrics key/非法值不被 Core 诊断拒绝） | 让 Core `profile.validate` 对 `kind: theme` 委托/复用 `rabby-theme` 校验或共享校验函数，补诊断定位与测试 | needs-decision |
| OPT-010 | P3 | 架构/配置 | 回顾 A | `profile-store` 内置主题模板仅示例部分 token 且颜色与 `crates/theme` 真实内置主题不一致 | 决定模板定位：统一为真实内置主题完整 YAML 或明确标为“精简示例”并避免误导 | needs-decision |
| OPT-011 | P3 | MCP 架构/安全 | 回顾 MCP | Core `manual_override` 在 `enabled 0→1/auto_start=true` 时不清除，GUI 需 `mcp_start_after_save` 补调 start；默认 Token 未持久化但预览/复制可用；掩码预览复制出完整 Token 的语义不一致；`validate_mcp_data` 与 Core 校验双份漂移且部分 code 无 locale；`mcp_issue_field_for_pointer` transports/auto_start 映射需文档化；`mcp_client_access/token_revealed` 重开状态保持是否重置 | 决定 Core override 清理语义、Token 持久化/复制规范、校验单一入口或 code→locale 测试；补文档与 headless 测试 | needs-decision |
| OPT-012 | P3 | 数据一致性 | 调研 CLI/GUI | 原 GUI 快捷命令数据与 CLI `command run` 的 Profile 数据源未统一 | 已迁移为 Core 管理的 `kind: quick-commands` Profile（内置 `id: quick-commands`，经 Core `profile.*` RPC 读写 `profiles/` YAML，GUI 不直接读写文件）；旧本地数据文件路径已删除，不保留兼容/迁移 | done |
| OPT-013 | P3 | CLI/GUI 对齐 | 调研 CLI/GUI | 阶段 1 已派发（`feat/cli-gui-alignment`: attach 重同步/帮助纠偏、daemon mcp、profile create/delete、session stats/history/read/snapshot --format/open-dir）；阶段 2 仍缺：GUI 设置类 CLI 命令全覆盖、插件授权编辑、日志/高亮/快捷键等管理命令、CLI attach raw TTY/full-screen、GUI 是否复用 core-client 的架构决策 | 等阶段 1 合并后按 CLI/GUI 对齐报告评估阶段 2 范围与优先级 | needs-decision |
| OPT-014 | P3 | 兼容清理 | 合规总则 / WT2 审计 | `AGENTS.md` 新总则禁止 `<1.0.0` 兼容；只读审计完成；阶段 1（A01/A02/A04/A06/A07/A08/A31/A35/A36/A37/A38/C02/C05/C06/C11）已合并 `8146423`/`39b382c`；阶段 2/3 与收尾整合完成（插件/协议/IPC/Core/SDK/主题/文档/e2e，删除 `local-default` 兼容链路与全部 Profile 模板注释） | 已按审计分批清理并同步 docs/tests/e2e；后续新增功能继续遵循禁兼容总则 | done |
| OPT-015 | P3 | 文档/Skill 体系 | 回顾全员 | 文档真相源层级、mockup 评审标注、Skill 路径引用与能力清单易漂移；需持续维护“用户最新拍板 > 任务 prompt/mockup > docs/12 > docs/06 架构 > AGENTS/Skill/e2e”优先级。2026-12-30 已收敛 AGENTS→docs/12/Skill 真相源层级，修正 Skill 重复导航顺序/Tabby 图标分档与 docs/01/02/03/15 状态栏顺序/默认终端入口冲突（见 §4），后续仍需持续维护 mockup 与漂移检查 | 每次任务复盘核对冲突并记录；清理 mockup 评审标注或提供干净版本；保持 AGENTS/Skill 入口唯一 | in-progress |
| OPT-016 | P2 | 测试验证/发布 | Issue #12 自动更新任务 | 完整更新安装流程（Windows PowerShell helper、NSIS `/S /D` 覆盖升级、便携 ZIP 替换与回滚、`system.shutdown` 后进程退出时序）仅有单元测试与 PowerShell 语法校验；本轮按要求未跑 GUI 真机 e2e，也未在真机安装包上完成一次端到端升级 | 在独占锁下补真机验证：隔离安装目录静默安装旧版 → 启动 GUI → 触发下载/校验/安装并断言进程退出、版本更新与 GUI 重启；必要时新增 GUI e2e `update` 模块（可用本地夹具/mock Release 服务器） | open |
| OPT-017 | P2 | 流程协作/协议 | Issue #12 自动更新任务 | 并行分支同时实现“关闭 GUI 退出 Core daemon 的优雅退出 RPC”：本分支最小实现 `Request::SystemShutdown`（`system.shutdown`）+ `CoreState::shutdown_notify` + main loop select，与另一分支的 RPC/退出流程可能重名或语义重叠 | 合并时统一为单一协议方法与共享客户端 helper（`update::shutdown_core_gracefully` 可改为复用 `core-client` 方法），删除重复实现并同步 docs/02/09 | done |
| OPT-018 | P3 | 架构/CLI/同步 | 配置同步收尾（WT1） | 配置同步已有 GUI + Core RPC（`sync.status`/`sync.run`/`sync.setPassword`），但 `core-client`/CLI 无 `sync` 子命令、MCP 无同步工具、SDK 仅暴露 `syncStatus` 事件；与“CLI/MCP 共用 core-client”的长期架构存在管理面缺口 | 产品/架构拍板是否增加 CLI `sync status/run`（不含密码读取，密码仅 `secret set` 或明确交互输入）及是否向 SDK 暴露只读状态；再扩展 `core-client` 与测试 | needs-decision |
| OPT-019 | P2 | 流程协作/构建 | WT2 串口/终端修复任务 | `scripts/dev/cargo-parallel.sh` 的锁目录在 owner 进程异常退出后残留（本轮 wt-5 owner pid=187 已无进程，wt-2/wt-4 等待 10+ 分钟），只能人工删除或等 1800s 超时 | 在等锁循环中校验 owner pid 存活/锁 mtime，安全回收陈旧锁并记录日志；保留活跃构建互斥，补脚本自测/文档 | open |
| OPT-020 | P2 | 架构/字体渲染 | 外观→终端预览任务 | 预览按字体要求的字重（如 400/700）渲染，但 GPUI 当前 API 未暴露字体实际提供的字重面；单字重字体（如仅 Regular 的 Cascadia 变体）下正常/粗体粗细细微调整可能映射到同一字面，界面无法提示“该字体未提供对应字重面”（当前仅在 docs/12 说明） | 评估通过字体系统/fontdb 查询可用字重面并在预览摘要/提示中显示能力限制（不伪造字重）；补充纯逻辑或 GPUI 测试 | open |
| OPT-021 | P2 | 测试验证/SSH 适配 | 残余优化 C14（`feat/residual-optimizations`） | WSL 真实无 `Subsystem sftp` sshd 复现：OpenSSH 服务端立即回复 `subsystem request failed`（sshd 日志 `subsystem request for sftp ... failed, subsystem not found`），但 `russh 0.67.1` 的 `Channel::request_subsystem` 仅发送请求不等待确认，`SftpSession::connect` 随后等待 `SSH_FXP_VERSION` 挂起至 `connect_timeout_seconds`（实测 8s），当前返回 `ssh_connect_failed` 与超时消息而非 `sftp_unsupported`；`scripts/runtime/run-sftp-unsupported-e2e.sh` 可复现 | adapter-ssh 快速检测 subsystem 拒绝/短超时并映射稳定 `sftp_unsupported` 与友好消息；合并后默认运行 `scripts/runtime/run-sftp-unsupported-e2e.sh` 断言（docs/15 §8），保持无秘密泄漏与 SSH 会话存活 | open |
| OPT-022 | P3 | 文档/UI 控件 | WT2 `fix/ui-status-local-cwd` | 显示名已恢复「显式别名 > Profile 名 > Profile id」且 OSC 标题仅作 `terminal.titleChanged` 观察事件后，Profile `disable_dynamic_title` 字段与编辑弹窗开关（`ui-modal-disable-dynamic` / `connections_ui.modal.disable_dynamic_title*`）失去可见效果（校验依赖 `crates/profile/src/model.rs`、`apps/gui/src/gpu_app/connections/editor.rs`） | 拍板删除该字段与开关（同步 profile schema/校验/GUI 测试/文档/模板）或赋予其真实语义（如抑制 `terminal.titleChanged` 事件）；本轮仅做回归修复未改动该字段 | needs-decision |

## 3. 需产品/架构拍板清单

- OPT-009 主题校验单一入口
- OPT-010 profile-store 主题模板定位
- OPT-011 MCP manual_override / Token 持久化与复制语义 / 校验归属
- OPT-013 CLI/GUI 对齐阶段 2 范围
- OPT-018 配置同步的 CLI / SDK 管理面是否扩展
- OPT-004 中的：状态栏/chip 命中区例外、空态图标档位、badge 12px 例外、暗色卡片边框 token
- OPT-006 中：`SettingsField::FontFallback` 备用字体字段去留
- OPT-022 `disable_dynamic_title` 字段与编辑弹窗开关删除或赋予真实语义

## 4. 已完成记录（本轮 P0/P1 与之前）

| 日期 | 项 | 处理与证据 |
| --- | --- | --- |
| 2026-12-27 | AGENTS.md 文档冲突收敛（P0） | 同步 13 项导航、MCP 3 Tab、移除顶栏 `?` 帮助浮层描述、图标分档规则、`显示配置文件所在文件夹`、Skill 唯一源路径、原生插件/快捷命令按禁兼容总则表述；见 AGENTS.md |
| 2026-12-27 | docs/12、docs/06、docs/07、docs/03 与 Skill 冲突收敛（P0） | docs/12 清理旧 MCP 保存例外/`modal_dialog`/旧 `icon()` 示例/列表卡片 padding/metrics 说明/mockup 说明/斜体澄清/Shell 徽标与命中区例外；docs/06 GUI 描述改复制配置+HTTP/stdio+地址端口拆分；docs/07 §7 density 说明更新；tabby-reference 更新；Skill 示例与测试命令更新 |
| 2026-12-27 | locale 死 key（P0） | 删除未使用 `connections_ui.page_title`（中英文同步） |
| 2026-12-27 | 自我提升 Skill + 优化账本（P0） | 新增 `.agents/skills/self-improvement/SKILL.md` 与软链 `.qoder/.workbuddy`，AGENTS.md 总引用；账本迁入 `docs/13-optimization-ledger.md` 并纳入文档索引；Skill 去前缀（`ui-design` / `self-improvement`）并提交到 git |
| 2026-12-27 | 共享 target 并发规范与脚本（P1） | 新增 `scripts/dev/cargo-parallel.sh`（构建锁 + 跨 worktree 源时间戳刷新 + 共享 target 说明）；清理残留 `rabby-daemon.exe`；更新 AGENTS/Skill 测试命令（区分 `--lib` 默认 feature 与 `--no-default-features`） |
| 2026-12-27 | 兼容清理阶段 1（WT2/P3 部分） | 合并 `8146423`/`39b382c`：删除旧数据目录迁移层、CLI `profile migrate`/`--source`/旧 `data.id`、低风险别名与 SDK 死错误码，`runtime-state.json` 严格反序列化；同步 docs/02、03、06、08、09、10 与 README；验证非 GUI 全量测试、core e2e 236 断言、plugin e2e 42 checks |
| 2026-12-27 | 兼容清理阶段 2/3 与三方整合（P3 OPT-014） | 整合 `chore/compat-cleanup-a23-local-default`（`b6b3266`）与 `chore/compat-cleanup-docs-theme`（`d2ad695`、`f7d6029`）：插件/manifest 严格化、协议/IPC/Core/SDK 严格握手与可见集/结构化错误、主题回退移除、`theme_mode` 默认 auto、MCP 会话组默认拒绝、删除 `local-default`/`hidden_compat_profile`、全部内置/生成 Profile 模板无注释；整合修复 `c68e05c`/`f2a60bb`/`93564a8`/`35cf74d`（GUI 源码断言、plugin e2e 用户注释与 YAML 校验、mcp-server e2e 共享 target 定位、死代码清理）；验证非 GUI 全量测试、GUI lib/源码断言/`yaml_comments`/`connections_ui_tests`、docs 校验、core e2e 236 断言、plugin e2e 48 checks 通过 |
| 2026-12-27 | GUI e2e 脚本适配新 UI（P1） | `lib.ps1` UIA helper/新布局、`settings.ps1`/`mcp.ps1` 按新 13 项导航/3 Tab/即时生效流程重写，相关模块按需修正；`settings` 真机模块已通过 84 checks（`mcp` 模块脚本已迁移，按用户要求暂缓后续真机测试）；真实结果记录在 PROGRESS/CHANGELOG |
| 2026-12-28 | 设置侧栏方案 B、20 档线性图标与顶栏胶囊（P1/P2） | 合并 `f27b22d`/`b2ac0d5`：`settings-nav` 改为圆角面板（宽 200 与标签解耦）、导航图标统一 16-viewBox 线性 SVG 20 档、顶栏右侧「选择配置」「设置」胶囊抽到 `widgets/pill.rs`；同步 AGENTS/docs/07/docs/12/Skill，验证 GUI lib 与源码断言 |
| 2026-12-28 | 下拉交互修复、统一路径控件与选择器清理（P1/P2） | 合并 `6452eaa`/`c85c75f`：`dropdown_panel` 分组头/行 `flex_shrink_0` + 内部非收缩列修复截断；anchored select 改 mouse-down 切换并忽略鼠标 click 重复触发；连接页筛选行补垂直间距；新增共享 `OpenFolderField` 统一 about/logging/plugins/config-file/主面板空态；选择器移除底部打开文件夹栏；同步测试/docs/e2e |
| 2026-12-28 | 高亮与快速命令统一行布局、默认星标与休眠（P2） | 合并 `5c7a0b7`/`ba72b45`/`e10fd82`：新增 `panel_group_row`/`panel_item_row`，高亮组与快速命令组/命令统一行布局与默认星标；快速命令 v2 支持单命令 `enabled=false` 休眠且过滤生效；高亮默认组 `logging.highlight_default_group`；四功能总开关短文案；补充配置与 GUI 测试 |
| 2026-12-28 | 终端缓存行数与内置/SSH 虚拟会话绑定组（P2） | 合并 `33d481f`/`713112d`：`terminal.scrollback_lines` 默认 10000（1000–100000，Profile 显式覆盖）贯通 GUI/Core/Session/终端模型；`__builtin__`/`__sshconfig__` 分组默认不启用/默认拒绝 MCP 与日志，需手动启用绑定；同步测试 docs/03/08 |
| 2026-12-28 | 常规页合并关于/恢复会话/自启动/重置与移除外部编辑器（P2） | 合并 `35d90e6`/`2f67e72`：导航 13→12，「关于与帮助」并入常规 Basic/About Tab；新增 `workspace.restore_sessions`、HKCU Run 开机自启动、恢复默认设置确认与落盘/快速命令重置流程；彻底移除外部编辑器配置与模板；更新 locale/源码断言/docs/AGENTS/e2e |
| 2026-12-28 | Windows 安装包/便携打包与 Roaming 数据目录（P2） | 合并 `e1c1d85`/`a145382`/`4dd9cfa`：默认数据目录改 `%APPDATA%\rabby`，仅 `.portable`/`RABBY_PORTABLE=1` 便携；core-client 支持 `<install-root>\bin` 定位 Core；新增 NSIS 安装脚本、PATH 注册 ps1 与 `package-windows.sh`，产出 setup EXE + portable ZIP + SHA256SUMS；静默安装/卸载/PATH/Roaming 验证 44 checks 通过 |
| 2026-12-28 | 主分支整合修复与验证（P1） | `34eec08`（顶栏胶囊抽取 `widgets/pill.rs` 满足 1200 行守护、下拉 `test_support`、无头/源码断言适配、文案调整）、`8db41ed`（e2e 夹具移除 `app.editor`、12 导航/About Tab/选择器无文件夹适配）；验证 GUI 默认 lib 223 passed/1 ignored、gpu-test 272 passed/1 ignored、源码守护 27 passed、非 GUI workspace 测试与 docs 校验通过；最新 UI 真机全量待独占锁重跑 |
| 2026-12-28 | 全仓品牌改名 Rabby 与品牌单一源（P1） | 全仓工作树切换为 Rabby/rabby（crate/二进制/环境变量/数据目录/keyring/IPC/打包/脚本/文档/CI/示例/e2e），无旧名兼容；新增 `crates/brand/src/lib.rs`（静态品牌常量）与 `tools/brand`（`brand-tool check/rename`），运行时品牌值改为引用常量，业务代码不再散写产品名；Core 二进制改名 `rabby-daemon`（包仍 `rabby-core`）；同步 AGENTS/docs/09；验证 brand-tool、docs、非 GUI workspace、GUI 默认 lib/源码守护/gpu-test 全套通过 |
| 2026-12-28 | PowerShell 名称与顶栏/快速命令栏微调（P2） | `660ced2` + 本次微调：自动检测名 `PowerShell`；顶栏胶囊宽度 128/96 且选择配置去掉尾部箭头；快速命令 chip 间距 `space.sm`、加号图标改内联 16px；同步 docs/03/07/12、源码守护与 e2e 坐标 |
| 2026-12-28 | CLI 薄壳化与 Release 体积优化（P1） | `rabby mcp --json` 改为启动 `rabby-daemon --mcp-stdio`；mcp-server HTTP feature 仅 Core 启用；新增 `profile.import` Core RPC（cli import 改为 Core 校验/写入）；profile `validation` feature 可选、内置模板移至 profile、移除 CLI profile-store/logging/serde_yaml 直接依赖；CLI Release 11,293,696→3,396,608 字节（-69.9%）；core e2e 236 + mcp e2e 24 + workspace/GUI 测试通过 |
| 2026-12-28 | 真机 GUI e2e 全量回归与脚本修复（P1） | `1f23bb5`：MCP 模块按 master 开关关闭的默认夹具先启用再验证 3 Tab；下拉辅助增加打开/关闭重试避免切换竞态；真机 11 模块 / 351 checks 全通过，无头子 Agent 复跑 749/223/272/27 全通过，debug/release 重建完成 |
| 2026-12-29 | CLI/MCP 支持 SFTP 与 SCP v1 文件传输 | 在 `core-client` 成对补齐 `BlockingClient`/`AsyncClient` 的 `sftp_*` 与 `scp_*` 方法；CLI 新增 `rabby sftp`/`rabby scp` 子命令；MCP 新增 12 个工具并把 `OPERATIONS` 目录从 16 扩至 28；`crates/adapter-ssh/src/scp/` 自实现 OpenSSH SCP v1（exec 通道 `scp -t/-f`、控制行/ACK、单引号转义、一次 SSH 连接），与 SFTP 共用 `establish_chain`、传输调度与进度事件；插件对 `sftp.*`/`scp.*` 仍一律拒绝，秘密仅 Core 解析 |
| 2026-12-29 | 终端 scrollback 连续滚动与轻量滚动条（P1/P2） | `TerminalGrid::frame` 修正滚动窗口（原 offset>rows 后固定显示最新历史行导致滑不动）；GUI 本地 scrollback 容量与 `session.history` 请求改按 `terminal.scrollback_lines`（Profile 覆盖优先，移除 1000 硬编码），向上滚动按 `history.seq` 刷新 Core 完整历史；删除「已回滚 N 行 / 回到底部」指示条及 locale/测试；新增令牌化轻量垂直滚动条（点击/拖动跳转）；补充 terminal-render 滚动/边界测试与 GUI 源码守护 |
| 2026-12-29 | 串口默认换行/波特率重连/状态栏位置与终端滚动条（WT2 `fix/serial-terminal-issues`） | `46cd25f` 串口默认 `line_ending` 改 `auto`（自动检测/新建模板/快速连接 + docs/03/05）；`28e87f1` Core 串口瞬时占用有界重试 + 重连 factory 重读最新 Profile，GUI 自动检测只读 Profile 改物化 `serial-<port>`、串口重连刷新 Profile 并在参数变化时原位重开；`a6b2c40` 串口修改波特率入口移至右侧操作区重连左侧；`2be04a6` 新增 `metrics.scrollbar.width=10` 并加宽贴边终端滚动条（同步主题内置 YAML/docs/07/12/源码测试）；`2138b6c` 修复 `TerminalGrid` 空白行重叠误判大滚动导致 `help` 回看滚动历史污染并补回归测试；真实 COM3 短测通过，GUI lib 232 passed/1 ignored、源码断言 30 passed、非 GUI 全量 check/受影响 crate 测试/docs 校验通过 |

| 2026-12-29 | 配置同步（文件夹 / WebDAV）收尾与文档冲突收敛（P1/P2） | `feat/config-sync-folder-webdav`：完成 `crates/config-sync`（三方清单、文件夹/WebDAV、秘密扫描）、Core `SyncManager`（`sync.status`/`sync.run`/`sync.setPassword` + `syncStatus` 事件 + 自动同步冷却 + 状态持久化）、`global.sync` 模型/校验、GUI 配置同步页；修复 `SecretInput` Debug 泄密、WebDAV remote_path 校验、GUI 模式切换死路与 locale key 冲突；新增 docs/14-config-sync 并同步 docs/01/02/03/04/09/10/12/AGENTS，修正 docs/12/01 旧占位表述；验证 config-sync/profile/protocol/core/gui 测试与 docs 校验（提交哈希见分支） |
| 2026-12-29 | 合并 9 个已完成分支、统一 CLI/daemon 与优雅退出契约（P1/P2） | 集成分支合并 `feat/settings-main-view`、`feat/session-logging`、`feat/quick-commands-profile`、`fix/serial-terminal-issues`、`feat/config-sync-folder-webdav`、`feat/exit-daemon-on-gui-close`、`feat/auto-update`、`feat/sftp-file-panel`、`feat/daemon-unique-cli`；统一 `SystemShutdown`（exit-daemon 能力/插件拒绝/审计/监听释放/CLI `daemon shutdown` 人类文本与 `--json` + auto-update 测试/离线抑制）、sftp/scp CLI 默认文本与 `--json`、`settings_ui.is_open`、metrics 127 键、docs/13 重编号与 docs/00-index；验证非 GUI 全量 check/test、GUI check/lib/bin、docs --check、core e2e 261 断言、mcp e2e 25 项通过 |
| 2026-12-29 | 自动更新与检查更新（Issue #12，P1/P2） | 新增 `apps/gui/src/update/`（SemVer 含预发布比较、GitHub Releases 解析/资产选择、ETag/24h 节流缓存、curl 下载+进度/取消、SHA-256 校验、PowerShell 安装 helper + `system.shutdown` 优雅退出）；修复 Core `AppConfig` 缺失 `app.auto_update` 校验字段；新增 `metrics.progress.height` 与共享 `progress_bar`；关于页更新状态/下载/取消/安装/重试控件与中英文 locale；docs/02/03/07/09/12 与 UI Skill 同步；未跑真机 GUI e2e/安装实机升级（见 OPT-016） |
| 2026-12-29 | SSH SFTP 文件侧边栏与依赖选型（P2） | `russh` 钉 0.67.1 与 `russh-sftp` 4.0（要求 ^0.65.1）互斥，选择复用 `adapter-ssh::establish_chain` + 自实现最小 SFTP v3 客户端（零新增依赖）；抽取 `establish_chain` 供终端/SFTP 复用认证与 known_hosts，避免复制认证代码；gpui-pre 外部拖出仅在指针离开窗口时同步解析 payload，采用 Core staging 预取 + 按钮下载兜底并如实记录平台限制；新增 3 个 metrics 令牌与 docs/15；验证非 GUI/GUI 全量测试与 docs 校验通过 |

| 2026-12-29 | 每用户唯一 daemon、端点发现与 CLI 人类文本/`--json`（P1） | `<data-root>/runtime/daemon.lock` + `daemon.json` 原子发布/陈旧清理；GUI/CLI/MCP/SDK 共用 `core-client` 端点解析（显式覆盖→发现握手→默认 socket）；CLI `core`→`daemon`、默认人类文本/全局 `--json`/错误 stderr；`rabby mcp` 需显式 `--json`；e2e 使用 `RABBY_TEST_ISOLATED=1` 与 `--json` 同步更新；docs/02/06/09/10/12/13/AGENTS/README 同步 |
| 2026-12-30 | 仓库守护工具链（A–D：rabby-guard / 主题文档校验 / 操作目录对齐 / i18n 补强） | 新增 `tools/guard`（`rabby-guard --check`）：全仓 Rust 1200 行 ratchet（`tools/guard/line-baseline.txt` 冻结 19 个既有超限文件）、GUI 生产源码禁止斜体/裸色值/非零 `px()`、旧单文件与 `include_str!` 守护、GUI 未消费 theme token 冻结 3 项（`KNOWN_UNUSED_METRICS`）、操作目录（`crates/profile` OPERATIONS）与 MCP router / CLI 子命令 / `core-client` 成对方法 / docs/06 §5 表与 docs/15 对齐；`tools/docs` 校验 docs/07 token/图标/metrics 表默认值、内置主题 YAML（`--write` 重新生成标记区块，同步修复 docs/07 缺失 9 个 metrics 行与漂移的内置 YAML）；`tools/i18n` 增加 SUPPORTED_LOCALES/DEFAULT_LOCALE 一致性与生产源码 CJK 硬编码扫描（`tools/i18n/hardcoded-allowlist.txt` 固定 49 条遗留）；`apps/gui/src/source_tests/locale_and_guards.rs` 重复守护迁出删除；pre-commit、tag CI、新增 `.github/workflows/pr-checks.yml` 接入三项检查；见 docs/16-repo-guard.md。验证：`rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check` 与三工具单测通过；未跑 E2E。 |
| 2026-12-30 | AGENTS.md 收敛与 UI 规范/Skill 真相源分层（P1） | 将 AGENTS.md §3 长 UI 细则迁入 docs/12 §1/§4/§5/§10（连接选择器/浮层、状态栏与底部命令 dock、原生能力边界、配置注释边界、保留能力与不做项），AGENTS §3 改为红线摘要与入口；UI Skill 改为执行流程/清单并引用 docs/12，修正 Skill 导航顺序、Tabby 图标分档；修复 docs/01/02/03/15 状态栏顺序与默认终端入口冲突；更新 docs/00-index、CONTRIBUTING；验证 docs --write/--check 与 check-conventions --local 通过（提交见分支） |
| 2026-12-30 | 残余优化 C2/C12/C14（日志一致性/i18n/WSL 无 SFTP 复现） | C2：CLI/GUI/MCP stdio 安装独立进程日志（`rabby-cli.log`/`rabby-gui.log`/`rabby-mcp.log` + stderr 降级，不与 Core 轮转竞争），更新 docs/08 与无头隔离测试；C12：zh-CN「密钥链」统一为「系统钥匙串」，补全用户名占位符/登录脚本/串口校验标记空格中文翻译与无头断言，docs/12 同步术语；C14：新增 `scripts/runtime/run-sftp-unsupported-e2e.sh`（WSL 2224 独立无 subsystem sshd，记录当前 8.1s 超时 `ssh_connect_failed`，合并后断言 `sftp_unsupported`）与 docs/15 记录；验证 check、logging/cli/gui lib 测试、docs/i18n/conventions 通过（提交 `a9bf3d3`/`6074828`/`f22784a`） |
| 2026-12-30 | pre-commit 工具二进制缓存（`scripts/dev/repo-tool.sh`） | 修复 pre-commit 直接 `cargo run` 与并行 worktree 争用共享 Cargo target 锁导致提交阻塞/超时中止的问题：工具经 `.deps/bin`（gitignore）预编译二进制执行，`tools`/`crates`/`Cargo.toml`/`Cargo.lock` 变更时自动经 `cargo-parallel.sh build` 重建并刷新缓存；pre-commit 三项检查改走缓存；`AGENTS.md`、`docs/11-i18n.md` §6、`docs/16-repo-guard.md` §6 同步说明。验证：`rabby-docs`/`rabby-i18n`/`rabby-guard` 缓存执行均通过且耗时约 1–2s/项；未跑 E2E。 |
| 2026-12-30 | 终端换行统一、剪贴板完善与括号粘贴接线（WT2 `feat/terminal-input-clipboard`） | 删除 `connection.line_ending`/`terminal.line_ending`/`terminal.local_echo` 并同步模板/检测/表单/文档/测试；串口适配器字节透明（0xFF/hex 安全、无 lossy/二次换行），Telnet 严格 NVT（裸 CR/LF→CRLF、0xFF 转义）与缺省默认 local-echo/crlf；GUI 剪贴板全部入口统一 CR 归一化/Tabby trim/多行确认共享 Dialog（`terminal.warn_on_multiline_paste` 默认 true，根捕获层独占 Esc/Enter）/括号粘贴仅按实际 DECSET 2004；新增 `terminal.ctrl_c`、`Ctrl+Insert`/`Shift+Insert` 默认键位；协议 `TerminalModes` + `PROTOCOL_VERSION=2`；验证 GUI lib 292 passed/1 ignored、GUI no-default 213 passed/1 ignored、受影响 crate 单测与 docs/i18n/conventions 通过（按用户约束未跑真机 GUI/e2e） |

| 2026-12-30 | 日志/i18n/UI 控件缺陷与运维日志命名（logging-i18n-settings） | 默认运维日志改 `rabby.log`（Core/日志默认与 e2e 临时日志同步）；locale Core 术语/键改「后台服务」/`daemon_*` 且 `grep -in core apps/gui/locales` 无结果，`status_bar`/`term_menu` 硬编码中文改 locale；新增 `logging.sessions.strip_ansi`（纯函数跨块状态机 + GUI/Profile 校验/测试/文档）并移除无效 `logging.environment`、修正 docs/03 `logging.app.rotation` 漂移；新增 `logging.highlight_default_name` 及默认组重命名（复用组对话框、不提供删除）；修复下拉/菜单/状态段行高裁剪 descender、顶栏激活标签语义令牌对比度（含主题对比度测试）、统一 `OpenFolderField` 打开/选择/导入图标与日志目录打开+选择、主题导入精确文件筛选（Windows `GetOpenFileNameW` filter）；同步 docs/03/07/08/09/12 与测试；未跑真机 e2e/daemon（遵守无头验证约束） |
| 2026-12-30 | 渲染/高亮/刷新/内存性能优化（PERF-03/04/05/06/08/12，分支 `perf/render-highlight-memory`） | 移除 `DrawSpan.glyph_keys` 死字段，`Frame.lines`/`DrawLine.spans` 改 Rc 共享并仅重建脏行；高亮规则按 `(profile_id, group)` 缓存、高亮行按行版本/内容+epoch 缓存且 shaped 命中先于高亮；光标闪烁/统计轮询/合并 delta/IPC 事件按可见变化门控 notify；GUI scrollback 增加 12 MiB 估算字节预算对齐 Core、`fit_history_frame` 改增量计长、历史替换前释放旧缓冲；预览复用 `(TerminalFontSpec, scale)` 字体度量缓存；`StyleTable` 改稀疏存储并加 16K 上限保护已引用 id、`FrameCoalescer.pending` 加条数/字节硬上限保留最新后缀与丢弃计数。验证：terminal-render 43 passed、core `fit_history_frame` 2 passed、GUI lib 311 passed/1 ignored、新增/更新源码守护通过、guard/docs/i18n --check 通过 |
| 2026-12-30 | 热路径吞吐与观测优化（槽位 6 `perf/throughput-triggers-observability`） | 触发器 `on_output` 编译期缓存小写 needle、每候选行一次 `strip_ansi`（`Cow` 无转义零拷贝）；中间件 `RegexSet` 批量登录脚本匹配与 `MatchWindow` 零拷贝、readline 64 KiB 有界；日志 `decode_chunk` 快速路径与 JSONL 手写转义；SFTP 有界 8×64 KiB READ 窗口流水线（`sftp/pipeline.rs` 乱序/EOF/错误归并）；WebDAV 有界并发批量读（4 并发、顺序与首个错误确定性）+ manifest hex 查表；滚动检测增量行签名哈希缓存（`terminal-render/src/scroll.rs`）、搜索行缓冲复用、CJK cluster 形状缓存；`system.metrics` 新增编码/解码滚动分位、队列深度/峰值与 SHM 回退原因分解；新增 `scripts/perf/run-hotpath-regression.sh` 无头回归并更新 README 漂移说明；同步 docs/02/13；仅做定向单测与 `rabby-docs/i18n/guard --check`，未跑真机 GUI/e2e |
| 2026-12-30 | 顶底栏回归修复与本地默认工作目录（WT2 `fix/ui-status-local-cwd`） | 恢复显示名解析为「显式别名 > Profile 名 > Profile id」，OSC 标题仅保留 `terminal.titleChanged` 观察事件、不覆盖显示名/标签名；顶栏选中标签恢复纯颜色令牌（`bg.active` + `text.primary`，移除 SEMIBOLD 与底部指示条）、标签 tooltip 恢复 `{name} · {type}`；状态栏身份块只保留状态点 + 状态文案，本地终端不渲染 `status-target`、串口仅显示波特率、SSH/Telnet 显示 `host:port`、WSL 显示发行版；`adapter-pty` 未配置 cwd 默认用户主目录（`HOME` 优先 / `USERPROFILE` 回退）并保留显式 cwd/`--open-dir` 覆盖/`~` 语义；同步 docs/02/03/05/07/10/12 与中英文 locale；见 OPT-022；定向单测与 GUI 源码守护通过（未跑 E2E/真机 GUI） |

## 5. 新增条目模板

```markdown
| OPT-XXX | P2/P3 | 分类 | 来源（任务/Agent/评审） | 问题现象 + 文件:行号/证据 | 建议动作/验收 | open |
```

复盘时同步更新 §1 摘要计数与最后更新日期；关闭条目移入 §4 或标 `done` 并写证据/提交哈希。
