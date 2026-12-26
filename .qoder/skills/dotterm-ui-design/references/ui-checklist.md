# Dotterm UI 实现与控件核验清单

## 1. 控件核验表（必须产出）

对负责范围内每个可见控件填表并逐项验证：

| 页面/弹窗 | 控件 id | 控件类型 | 配置字段 / Core 行为 | 预期效果 | 验证方式（单测/源码测试/真机 e2e） | 结果 |
| --- | --- | --- | --- | --- | --- | --- |
| 设置→终端 | `settings-terminal-right-click` | Select | `terminal.right_click` | 改变右键行为并写回 `global.yaml` | `settings.ps1` 选择并检查 `profile show global` + UI 标签 | 通过 |

- 无效果、无法支持、未接线的控件：直接删除控件 + locale key + 关联测试，并在报告列出“已删除控件/页面清单”。
- 不能只写“点击无报错”；必须有可观察效果断言（UI 状态改变、Core `profile.show` 字段变化、热更新/重载后保持、或明确行为输出）。

## 2. 布局/控件自查

- [ ] 表单行统一：左标题 + 说明（≤2 行）+ 右控件固定列宽；全页左右边距/行高/间距一致。
- [ ] 下拉为贴控件下方、同宽的 anchored dropdown，支持键盘/选中项/点击外部关闭；无“菜单式伪下拉”。
- [ ] **能枚举就用选择控件**：有限枚举项用下拉/分段/开关，不让用户手输；仅自由文本/路径/数字/开放列表用输入框，路径/文件/目录提供浏览/选择按钮；不展示不支持的选项。
- [ ] 页面控件多时已分 Tab；Tab 标题 2–4 字、激活态明显、切换不丢表单草稿。
- [ ] 弹窗：固定头尾、内容滚动、保存/取消右对齐；编辑弹窗左侧基础信息列固定、右侧 Tab 内容区对齐。
- [ ] 无小字说明墙：说明只保留必要 1–2 行，无重复标题/状态/装饰性小字；正文 ≥13px。
- [ ] 无空分组/占位页/无效按钮/假开关；`配置同步` 页保留（仅信息卡）；`保险库/Shell/SSH` 已删除；原应用/窗口已并入常规、配色方案已并入外观 Tab；打开配置文件夹仅在顶部帮助浮层保留。
- [ ] 错误提示在控件下方 13px danger；保存状态/禁用态/加载态/空态明确。
- [ ] 深/浅主题 token 均正常，无硬编码颜色。

## 3. 构建与真机验证

```bash
# 1) 编译与单测
cargo check -p dotterm-gui --all-targets
cargo test -p dotterm-gui --no-default-features
cargo test -p dotterm-gui

# 2) 重要：共享 target 下 --no-default-features 会覆盖 dotterm-gui.exe 为非 GPU 桩
#    跑真实 GUI 前必须重新构建默认 GPU 版本
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
```

### 真机 GUI e2e 串行锁（多个 Agent 共用同一桌面时强制）

运行任何 `scripts/e2e/run-gui-e2e.ps1` 前：

```bash
LOCK="D:/Workplace/Codes/.dotterm-gui-e2e.lock"
# 原子 mkdir 抢锁；已存在则等待重试（最多 20 分钟，每次 10s），不要删除别人的锁
if ! mkdir "$LOCK" 2>/dev/null; then
  echo "GUI e2e lock busy: $(cat "$LOCK/owner" 2>/dev/null)"; exit 1
fi
echo "pid=$$ branch=$(git rev-parse --abbrev-ref HEAD)" > "$LOCK/owner"
trap 'rm -rf "$LOCK"' EXIT
# ... 运行 e2e 命令 ...
```

- 只在持有锁期间启动 GUI/Core；失败退出也会自动释放；
- 结束前确认没有遗留 `dotterm-gui`/e2e 临时 Core 进程；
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
5. 共享 target 覆盖：`--no-default-features` 测试后忘记重编 GPU，会导致 GUI 启动即退出 0；跑 e2e 前确认 `dotterm-gui.exe` 为默认 feature 构建。
6. 不要修改其他 Agent 所有的文件/区域；locale 只改自己的 key 段；发现冲突在报告中说明。
