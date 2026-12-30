# Tabby 参考资源与页面映射

参考根目录：`D:\Workplace\Codes\tabby-ui-preview\preview\`

- 先读 `README.md`（截图→页面/交互/源码映射）。
- 截图：`ScreenShot_2026-12-26_*.png`（设置各页、配置和连接列表、选择器、SSH/串口弹窗、密码/波特率浮层）。
- 源码摘录：`tabby-source/`（`tabby-settings`、`tabby-core`、`tabby-ssh`、`tabby-serial`、`tabby-local`、`tabby-telnet`、`tabby-terminal`、`tabby-plugin-manager` 以及主题/图标/中文 locale）。

## 关键参考文件

| 主题 | Tabby 源码/截图 |
| --- | --- |
| 设置导航/分类 | `tabby-settings/src/settingsTab.*`、`tabby-settings/src/components/*SettingsTab.*` |
| 配置和连接列表 | `tabby-settings/src/components/profilesSettingsTab.component.*`、`tabby-core/src/components/profileTree.component.*` |
| 编辑配置弹窗 + Tabs | `tabby-settings/src/components/editProfileModal.component.{pug,ts}` |
| SSH 配置字段/Tab | `tabby-ssh/src/components/sshProfileSettings.component.{pug,ts}`、`sshSettingsTab.component.*` |
| 串口配置/波特率 | `tabby-serial/src/components/serialProfileSettings.component.*`、`tabby-serial/src/profiles.ts` |
| 选择器 | `tabby-core/src/components/selectorModal.component.{pug,ts,scss}` |
| 密码浮层 | `tabby-core/src/components/promptModal.component.*` |
| 主题/字体/色调 | `tabby-core/src/theme.scss`、`tabby-settings/src/theme.scss`、`tabby-terminal/src/themes/*` |

## Rabby 采用原则

0. **用户拍板的偏离（优先于 Tabby 原版）**：已选定**方案 A**——相对 Tabby 截图，Rabby 改为**图标按角色分档（主图标 24 / 侧栏导航项 20 / 内联/输入框 affix 16 且命中区 ≥32，不为表单行/标题新增图标；图标统一 Rabby 线性 SVG 规范，不照搬 Tabby 图标，详见 docs/12 §2.3）、内容水平居中、同语义配置收进带细边框圆角分组卡片、单字段即时生效不渲染常驻「应用/保存」按钮、全复用控件与模态框禁止私造接口、颜色/尺寸/图标/字号全令牌化零硬编码且禁止斜体、侧边栏无「返回工作区」且底部无用户信息**。参考 Tabby 只取「左文字 + 右控件 + 顶部分页 + anchored 下拉 + 紧凑弹窗头尾」的控件形态。设计稿见 `target/ui-mockups/settings-redesign.html`。
1. **布局与控件形态参考 Tabby**：左文字 + 右控件、简短说明、顶部分页 TabStrip、标准下拉、紧凑弹窗头尾。
2. **只保留 Rabby 真实支持的字段**：当前已实现并有测试覆盖的 SSH Tab 包括 通用 / 端口（端口转发）/ 高级设置 / 加密方法 / 色彩 / 登录脚本 / 输入；Local、WSL（通用/色彩），Serial（流处理/高级设置/色彩/登录脚本/输入），Telnet（通用/登录脚本/输入）均按 Rabby 真实字段呈现。不为“像 Tabby”渲染未实现的字段/按钮；不支持的 Tab/字段/按钮直接删除（以 `docs/12-ui-design.md` §4 与实现为准）。
3. **颜色/主题继续使用 Rabby 现有 `rabby-theme` token 与 `Palette`**，不照搬 Tabby 色值；深/浅色保持可读。
4. **信息密度低于 Tabby 截图**：Tabby 某些页面也较密；Rabby 以 `docs/12-ui-design.md` 为准，宁可分 Tab/折叠，不堆小字说明。
5. MCP 页无 Tabby 原版，沿用同一表单行/TabStrip/按钮/间距规范。
