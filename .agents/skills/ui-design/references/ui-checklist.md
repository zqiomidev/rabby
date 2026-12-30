# Rabby UI 实现与控件核验清单

## 1. 控件核验表（必须产出）

对负责范围内每个可见控件填表并逐项验证：

| 页面/弹窗 | 控件 id | 控件类型 | 配置字段 / Core 行为 | 预期效果 | 验证方式（单测/源码测试/真机 e2e） | 结果 |
| --- | --- | --- | --- | --- | --- | --- |
| 设置→终端 | `settings-terminal-right-click` | Select | `terminal.right_click` | 改变右键行为并写回 `global.yaml` | `settings.ps1` 选择并检查 `profile show global` + UI 标签 | 通过 |

- 无效果、无法支持、未接线的控件：直接删除控件 + locale key + 关联测试，并在报告列出“已删除控件/页面清单”。
- 不能只写“点击无报错”；必须有可观察效果断言（UI 状态改变、Core `profile.show` 字段变化、热更新/重载后保持、或明确行为输出）。

## 2. 布局/控件/图标/令牌自查

- [ ] **图标按角色分档，不新增图标**：仅调整原本已有图标，走 `metrics.icon.size.*`，统一 `ui_icon_nav`（24 主图标）/ `ui_icon_nav_item`（20 设置侧栏导航项）/ `ui_icon_inline`（16）/ `ui_custom_svg`（24）；Shell/Profile 徽标盒 `badge.height=20`、字形 inline 16、自定义 SVG 24；无 <16 图标，无误用档位（16 不用于导航项/主图标、20/24 不用于输入框内嵌、导航项 12 项为统一 16-viewBox 线性 SVG 且语义可区分）；内联图标命中区 ≥32（顶栏胶囊按钮高 32）（扁平整宽状态栏段/快捷命令芯片/快捷命令行以整段/整行命中为准，详见 docs/12 §2.3）；线性 SVG + 主题色，不用 Unicode/Emoji；未给表单行/分区标题新增图标。
- [ ] **即时生效、无非必要应用/保存按钮**：单字段设置改动即写回 Core 并热更新，无常驻「应用/保存」按钮与「已保存」静态提示（用短时 Toast）；MCP 页监听与认证也即时防抖校验、无保存按钮；仅联动编辑区块/弹窗保留单个主操作按钮。
- [ ] **全复用控件，禁止私造接口**：模态对话框/弹窗、表单行、下拉、开关、输入框、按钮、Tab、卡片全部使用 `apps/gui/src/gpu_app/widgets/`/`ui-kit` 共享组件（含 `Dialog`、`PageShell`、`section_card`、`FormRow`、`segmented_control[_with_ids]`、`readonly_field[_with_slot]`、`anchored_select`/`dropdown_panel`、共享 `elevated_panel` 菜单基底等）；无页面私拼原生 GPUI 弹窗、无页面专属控件接口、无同类控件重复实现；菜单面板复用共享菜单基底/组件，不私拼第二套样式。
- [ ] **零硬编码、禁止斜体**：颜色全走语义 token（`tokens` 颜色 / `icons` 图标色），图标/字号/行高/间距/圆角/阴影全走 `metrics` 数值令牌；代码中搜不到裸 `rgb()`/`#hex`/散写 `px()` 尺寸，UI 文本无斜体（italic；高亮规则数据里的 italic 样式开关除外）；新增令牌已同步 `crates/theme`、`docs/07`、`docs/12`。
- [ ] **居中分组卡片 + 侧栏方案 B**：内容列水平居中；同语义配置收进 `section_card` 圆角卡片，卡片底色/分隔线/间距走令牌，卡片内边距用 `card.padding_x/y`（`list.card_padding` 仅用于内嵌紧凑容器）；导航选中为柔和 `bg.active` 而非满底 accent；设置侧边栏为内嵌圆角面板（外层 `space.sm` 留白/间距、`bg.surface` + 四边 `border.subtle` + `radius.lg`，宽度 `nav.width=200` 与标签 190 解耦）。
- [ ] **侧边栏无「返回工作区」入口，底部无用户/头像/账户卡片**；「关于与帮助」并入「常规」页分页 Tab；导航 12 项固定顺序（`docs/12` §4）、无内部滚动条。
- [ ] 表单行统一：左标题 + 说明（≤2 行）+ 右控件固定列宽；全页左右边距/行高/间距一致。
- [ ] 下拉为贴控件下方、同宽的 anchored dropdown，支持键盘/选中项/点击外部关闭；无“菜单式伪下拉”。
- [ ] **能枚举就用选择控件**：有限枚举项用下拉/分段/开关，不让用户手输；仅自由文本/路径/数字/开放列表用输入框，路径/文件/目录提供浏览/选择按钮；不展示不支持的选项。
- [ ] 页面控件多时已分 Tab；Tab 标题 2–4 字、激活态明显、切换不丢表单草稿。MCP 页为 3 Tab（基本/访问控制/会话绑定），基本页为 MCP 服务 / 监听与认证 / 客户端接入三卡片。
- [ ] 弹窗：固定头尾、内容滚动、保存/取消右对齐；编辑弹窗左侧基础信息列固定、右侧 Tab 内容区对齐；所有弹窗统一共享 `Dialog`（居中或顶部浮层）。
- [ ] 无小字说明墙：说明只保留必要 1–2 行，无重复标题/状态/装饰性小字；正文 ≥13px（紧凑 badge/key_badge 12px 为例外）；交互优先「图标 + 正常字号文字」，纯图标按钮/操作带 tooltip 与可访问名称（docs/12 §5）。
- [ ] 无空分组/占位页/无效按钮/假开关；`配置同步` 页保留；`保险库/Shell/SSH` 已删除；危险操作（删除等）有二次确认。
- [ ] 错误提示在控件下方 13px danger；保存状态/禁用态/加载态/空态明确；操作反馈用短时自动消失 toast（错误保留至手动关闭），无「已保存」常驻文字。
- [ ] 深/浅主题 token 均正常，颜色与尺寸令牌均由配置文件驱动，无硬编码；暗色卡片边框与底色保持可见对比。
- [ ] **连接选择器与浮层（docs/12 §4）**：顶部居中「选择配置或输入地址」为 Tabby 浮层（无全屏暗色遮罩、选中行高亮 + `BACKSPACE` / `ENTER →` 键位徽标、无右键菜单）；支持 `ssh user@host[:port]` 快速连接；SSH 密码框与无波特率串口波特率浮层（110–1500000，默认 115200）为顶部浮层，选中配置新建标签先连接后替换；「设为默认终端」入口在设置→配置和连接页顶部「新标签页的默认配置」下拉。
- [ ] **状态栏与底部命令 dock（docs/12 §4）**：右侧操作段固定顺序 `[插件更多（如有）]→[SFTP 文件（仅 SSH）]→[命令栏显隐]→[日志录制]→[外部插件状态段（如有）]→[修改波特率（仅串口）]→[重新连接（最右）]`，功能总开关关闭时省略段不占位；底部命令 dock 默认隐藏、显隐按会话独立记忆、可拖拽高度并持久化 `workspace.bottom_bar_height`；顶栏不放底栏显隐按钮；SSH 侧边栏按 docs/15。
- [ ] **配置读写与原生能力（docs/12 §4）**：设置/配置页经 Core `profile.*` 读写并保留用户已有 YAML 注释，内置/生成模板无注释；日志录制与底部命令栏为原生功能、不受 `plugins.entries` 控制；插件仅 `external`/`wasm`（无 UI 贡献）；插件对 `sftp.*`/`scp.*` 一律拒绝，SCP v1 仅 CLI/MCP（docs/15）。
- [ ] **保留能力与明确不做（docs/12 §10）**：顶部标签栏、配置选择器（`Ctrl+Shift+P`）、连接自动检测（本机 Shell / `~/.ssh/config` / WSL / 串口）、统一打开文件夹路径控件、终端交互/主题/搜索/选区复制粘贴/IME/高 DPI/性能、紧凑短时 toast、MCP 安全配置表单、SSH SFTP 侧边栏保留；外部编辑器配置与右键编辑 Profile/外部编辑配置文件入口不支持；分屏暂缓。
- [ ] **mockup 仅作视觉参考**：不实现 mockup 中的「搜索设置」、`diff-tag` 评审标签、Emoji/`.note` 说明文字墙、旧导航顺序或单一 24px 图标假设（侧栏导航项统一 20px 线性图标）；以 `docs/12` + `docs/07` + 本 Skill 为准。

## 2b. 改动后强制 Review（每次修改完毕必做）

每次完成页面/控件/弹窗/令牌改动后、提交前逐项审查（结论写入报告）：

- [ ] **有无不规范实现**：裸 `rgb()`/`#hex`/散写 `px()`/`rems()` 尺寸、斜体（italic）、图标档位误用（<16 图标、主图标档 <24、侧栏导航项档 <16、16 档用于导航项、20/24 档用于输入框内嵌、内联图标命中区 <32）、Emoji/字符图标、内容区非方案 A（未居中/无分组卡片/满底 accent 选中）或侧边栏非内嵌圆角面板、常驻「应用/保存」按钮或「已保存」静态文字、为表单行/标题新增图标。
- [ ] **有无绕过共享基础控件**：页面/弹窗/浮层是否全部使用 `FormRow`、`section_card`、`PageShell`、`TabStrip`、`SelectDropdown`/anchored dropdown、`Toggle`、`Input`、`button`/`icon_button`、统一 `Dialog`（含 `segmented_control_with_ids`、`readonly_field_with_slot`）等共享组件；有无原生 GPUI `div` 私自拼装弹窗/表单、页面专属控件接口、复制粘贴同类控件。
- [ ] **能否提炼基础控件**：本次是否出现新的通用模式；同一形态在 ≥2 处出现必须收敛到 `apps/gui/src/gpu_app/widgets/`（或 `crates/ui-kit`）再复用；已迁移完成的旧兼容包装/旧常量/旧尺寸常量应删除，不留死代码。
- [ ] **模块结构与文件规模**：新增/修改代码放入对应职责目录（`gpu_app/widgets|controller|chrome|connections|settings|settings_view|config_panels|quick_connect|sftp` 等）；单文件 ≤1200 行（`source_tests` 守护测试约束），未恢复旧单文件 `settings_widgets.rs`/`connections_ui.rs` 等，`main.rs` 只保留入口与测试模块声明。
- [ ] **本次改动是否顺带发现并修复了邻近的不规范/重复实现**（按文件所有权范围内）；超出所有权的记录到报告，不越界修改。
- [ ] **文档冲突检查**：实现与 `docs/12`/`docs/07`/`docs/06`/`AGENTS.md`/Skill/mockup/locale 是否有冲突或过时描述；按优先级「用户最新拍板 > 任务 prompt/mockup > docs/12 > 架构文档 > AGENTS/Skill/e2e」确认真相源并同步。
- [ ] Review 结论（已修复项、保留项及理由、grep/测试证据）写入自测报告；发现即改，不得只声明不改。
- [ ] **任务结束后**按 `.agents/skills/self-improvement/SKILL.md` 复盘并更新 `docs/13-optimization-ledger.md`（跨任务优化项/文档冲突/可提炼 Skill/提示词改进），重复流程沉淀为 Skill。

## 3. 构建与真机验证

```bash
# 1) 编译与单测
cargo check -p rabby-gui --all-targets
cargo test -p rabby-gui --lib            # 默认 feature：覆盖 gpu_app 模块单测/结构测试
cargo test -p rabby-gui --no-default-features  # 仅非 GPU 逻辑/源码测试（不跑 gpu_app 模块测试）
cargo test -p rabby-gui
# 无头集成（真实 Core，耗时约分钟级，串行）：
cargo test -p rabby-gui --lib --features gpu-test connections_ui_tests -- --test-threads=1

# 2) 重要：共享 target 下 --no-default-features 会覆盖 rabby-gui.exe 为非 GPU 桩
#    跑真实 GUI 前必须重新构建默认 GPU 版本
cargo build -p rabby-core -p rabby-cli -p rabby-gui

# 3) 并行槽位推荐（共享构建锁 + 刷新当前 worktree 源时间戳，避免共享 target 串用）
bash scripts/dev/cargo-parallel.sh test -p rabby-gui --lib
```

### 真机 GUI e2e 串行锁（多个 Agent 共用同一桌面时强制）

运行任何 `scripts/e2e/run-gui-e2e.ps1` 前：

```bash
LOCK="D:/Workplace/Codes/.rabby-gui-e2e.lock"
# 原子 mkdir 抢锁；已存在则等待重试（最多 20 分钟，每次 10s），不要删除别人的锁
if ! mkdir "$LOCK" 2>/dev/null; then
  echo "GUI e2e lock busy: $(cat "$LOCK/owner" 2>/dev/null)"; exit 1
fi
echo "pid=$$ branch=$(git rev-parse --abbrev-ref HEAD)" > "$LOCK/owner"
trap 'rm -rf "$LOCK"' EXIT
# ... 运行 e2e 命令 ...
```

- 只在持有锁期间启动 GUI/Core；失败退出也会自动释放；
- 结束前确认没有遗留 `rabby-gui`/e2e 临时 Core 进程；
- 锁路径位于仓库外共享目录，不进 git。

### 常用模块

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module settings -BinDir D:/Workplace/Codes/.cargo-target/debug
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module connections -BinDir D:/Workplace/Codes/.cargo-target/debug
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module plugins -BinDir D:/Workplace/Codes/.cargo-target/debug
```

- 脚本与模块应记录失败诊断（坐标/焦点/目标 id 不匹配），不得用 `try/catch` 吞掉失败或写“假通过”。
- 模块需覆盖本次改动的控件；删除页面/控件后同步移除对应断言；改动共享 `lib.ps1`/`run-gui-e2e.ps1` 前确认所有权以减少冲突。

## 4. 常见坑

1. 坐标硬编码：窗口大小/DPI/新增控件会改变位置；尽量用 id/派生坐标或操作后状态断言，失败时输出截图与诊断。
2. 点击未生效：外部窗口抢焦点或渲染未完成；使用现有 `Ensure-Foreground`/效果轮询重试辅助，并写诊断，不要静默忽略。
3. 表单未真正保存：检查 `patch_*` 函数是否包含该字段、`profile.show` 是否能回读、保存后界面是否重读刷新。
4. 下拉/浮层遮挡：布局与点击截图检查，不覆盖字段/按钮；弹窗切换 Tab 保留未保存输入。
5. 共享 target 覆盖：`--no-default-features` 测试后忘记重编 GPU，会导致 GUI 启动即退出 0；跑 e2e 前确认 `rabby-gui.exe` 为默认 feature 构建；并行槽位用 `scripts/dev/cargo-parallel.sh` 或独立 `CARGO_TARGET_DIR`，确认测试产物来自当前 worktree；结束前清理残留 `rabby-daemon.exe`/`rabby-gui.exe`。
6. 不要修改其他 Agent 所有的文件/区域；locale 只改自己的 key 段；发现冲突在报告中说明。
7. e2e 优先使用 `accessibility_id`/UIA 按 id 定位，减少 `lib.ps1` 静态坐标对布局（`content.max_width=680`、`nav.width=200`、12 项导航、3 Tab MCP、顶栏右侧选择配置/设置胶囊）的依赖；不再保留已删除的帮助浮层/颜色搜索/旧 5 Tab/旧保存按钮坐标。
8. 任务结束按 `self-improvement` Skill 复盘：文档冲突、Skill 缺口、架构/共享组件、提示词/所有权、测试/构建摩擦记入 `docs/13-optimization-ledger.md`。
