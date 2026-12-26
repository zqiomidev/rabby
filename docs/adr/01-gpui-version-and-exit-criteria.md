---
id: 01-gpui-version-and-exit-criteria
title: "GPUI / GPUI Kit 版本与 GUI 后端退出条件"
summary: "固定 GPUI 与 gpui-kit 版本，明确 GUI 后端退出条件与验证门槛"
type: adr
status: accepted
status_note: "阶段 0 实机目标待完整验证"
updated: 2026-12-26
related: [02-architecture]
---

# GPUI / GPUI Kit 版本与 GUI 后端退出条件

## 1. 背景

GPUI 与 gpui-kit 均为 pre-1.0 且强耦合，终端渲染（宽字符、IME、连字、高 DPI、100k 行帧率）是项目最大技术风险。GUI 只是 Core 的一个客户端，Core/CLI/Profile/适配器不得依赖 GPUI 类型。

## 2. 决策

1. 固定版本：`gpui = gpui-pre "=0.3.12"`、`gpui-pre-platform "=0.3.12"`、`gpui-kit "=0.10.0"`（`apps/gui/Cargo.toml`），并通过 `Cargo.lock` 锁定；升级需单独验证。
2. GPU 依赖隔离在 `apps/gui` 的 `gpu` feature 后（默认启用）；`cargo check --workspace --exclude dotterm-gui` 是 Core/CLI/适配器的强制门禁，GUI 构建独立检查。
3. 优先使用 `gpui-kit`（统一 GPUI 版本）；若其 Editor 不满足 YAML/TOML 需求，降级到 `gpui-base` 行为层自建 Editor。
4. 退出条件：若阶段 0 “终端渲染生死线”无法通过（或 GPUI 在目标平台阻塞/崩溃），先在固定提交上评估最小补丁；仍不达标则暂停功能开发、重新评估 GUI 后端并更新本 ADR，不带病推进。

## 3. 后果

- GUI 升级成本被隔离；Core 与适配器可独立编译测试（含三平台 CI）。
- 固定旧版 `gpui-pre` 可能缺少上游修复，需在阶段 0 实测中记录已知问题。

## 4. 验证

- 三平台 `cargo check --workspace --exclude dotterm-gui` / `cargo test --workspace --exclude dotterm-gui` 通过；Windows 上 `cargo check -p dotterm-gui` 纳入 CI（Linux/macOS 为 best-effort，见 `.github/workflows/ci.yml` 注释）。
- 真实机器 GUI 帧率/IME/宽字符验收仍为阶段 0 待办（见 `docs/PROGRESS.md`）。
