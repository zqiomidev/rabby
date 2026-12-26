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

## Dotterm 采用原则

1. **布局与控件形态参考 Tabby**：左文字 + 右控件、简短说明、顶部分页 TabStrip、标准下拉、紧凑弹窗头尾。
2. **只保留 Dotterm 支持的字段**：不为“像 Tabby”渲染端口转发、登录脚本等未接入 Tab；不支持的 Tab/字段/按钮直接删除。
3. **颜色/主题继续使用 Dotterm 现有 `dotterm-theme` token 与 `Palette`**，不照搬 Tabby 色值；深/浅色保持可读。
4. **信息密度低于 Tabby 截图**：Tabby 某些页面也较密；Dotterm 以 `docs/12-ui-design.md` 为准，宁可分 Tab/折叠，不堆小字说明。
5. MCP 页无 Tabby 原版，沿用同一表单行/TabStrip/按钮/间距规范。
