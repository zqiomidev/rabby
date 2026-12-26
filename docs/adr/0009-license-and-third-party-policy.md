---
id: 0009-license-and-third-party-policy
title: "应用许可证与第三方代码政策"
summary: "Apache-2.0 许可证与第三方代码/资产政策"
type: adr
status: accepted
updated: 2026-12-26
related: [02-architecture, 09-naming-and-packaging]
---

# ADR-0009：应用许可证与第三方代码政策


## 背景

项目需要选择与 GPUI、alacritty_terminal、vte、russh 等依赖兼容的许可证，同时避免引入 GPL 代码或不明确的第三方资产。

## 决策

1. 应用主体许可证为 **Apache-2.0**（`Cargo.toml` 的 `workspace.package.license`），与 GPUI/GPUI Kit（Apache-2.0）、alacritty_terminal、vte、russh 兼容。
2. 依赖优先 Apache-2.0 / MIT；0.x 库锁定 minor/精确版本并提交 `Cargo.lock`。
3. 禁止直接复制 Zed 应用主体（GPL）的 Editor/Workspace 源码；只通过其 Apache-2.0 许可的独立库（如 GPUI）使用。
4. 字体/资产按各自许可证分发并保留许可证文件（Inter/JetBrains Mono OFL、Lucide ISC）；不打包系统字体；GPUI 内置字体与示例资产单独核对许可。
5. 持续使用 `cargo deny` 或等价工具检查依赖许可证与安全公告；新增依赖需在评审中说明许可证与替代方案。

## 后果

- 新增依赖需要许可证检查步骤；品牌/资产来源需保留许可记录。
- 当前仓库尚未集成自动 `cargo deny` 任务，属工程待办，不影响本决策。

## 验证

- 工作区统一 `license.workspace = true`；人工/工具审查新增依赖。
