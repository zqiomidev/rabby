---
id: 0008-theme-tokens-and-fonts
title: "主题 Token 与字体分发"
summary: "主题 Token 分组、内置主题与字体分发策略"
type: adr
status: accepted
updated: 2026-12-26
related: [07-theme-design]
---

# ADR-0008：主题 Token 与字体分发


## 背景

主题是 Profile（`kind: theme`），需要浅/深色主题运行时切换无需重启；字体涉及授权与跨平台 fallback，不能随意打包系统字体。

## 决策

1. 主题用稳定命名的 token 分组（背景/表面、文本、边框/焦点、强调/状态、语法）与 ANSI 16 色表达；内置 `Graphite Dark` 与 `Paper Light`，用户主题以同结构 Profile 定义。
2. 主题解析在 `crates/theme` 完成，GUI 只做 token → GPUI 颜色/样式的映射；切换主题不重启 Core 或 GUI。
3. 字体：UI 英文首选 Inter、终端首选 JetBrains Mono（均为 SIL OFL），中文使用系统 fallback（PingFang SC / Microsoft YaHei / Noto Sans CJK SC）不随应用分发；图标使用 Lucide（ISC）或其内置几何图标。
4. 字体配置来自 `global.yaml` 的 `app.font`（`ui`/`mono`/`cjk_fallback`/字号/行高/连字）；缺失字体按回退链解析。
5. 若随应用分发 OFL 字体，必须附带许可证文件（见 ADR-0009）。

## 后果

- 主题可完全由用户 Profile 扩展与版本化，GUI 渲染层不硬编码颜色。
- 高 DPI cell 取整、连字与 emoji/CJK fallback 属 GUI 实测范围。

## 验证

- `cargo test -p theme`；GUI 主题加载/切换为阶段 0/1 待验证项。
