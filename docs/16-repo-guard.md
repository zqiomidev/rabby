---
id: 16-repo-guard
title: "仓库守护校验（Repo Guard）"
summary: "rabby-guard 仓库级守护：源码行数 ratchet、GUI 样式红线、主题令牌消费、操作目录/CLI/MCP/文档一致性及 pre-commit/CI 接入"
type: guide
status: current
order: 16
updated: 2026-12-31
tags: [guard, tooling, docs, process]
---

# 仓库守护校验（Repo Guard）

## 1. 范围与入口

`tools/guard`（包 `rabby-guard`）把仓库级约定变成可执行的强制检查，与 `tools/docs`（`rabby-docs`）、`tools/i18n`（`rabby-i18n`）同构：

- 只读校验：`cargo run -p rabby-guard -- --check [--root <repo-root>]`（默认 `--check`）。
- 唯一可写操作：`cargo run -p rabby-guard -- --write [--root <repo-root>]` 仅刷新超限文件基线 `tools/guard/line-baseline.txt`，不修改业务代码或文档。
- 输出 `文件:行号`/`crate: 问题`，发现任何错误以非零退出；`pre-commit`、PR 轻量校验与 tag CI 均会运行。

守护范围覆盖四类此前只靠文档/人工 Review 或仅存在于 GUI 源码测试的约束：源码结构与 GUI 样式（§2）、主题令牌消费（§3）、操作目录与文档/CLI/MCP 对齐（§4）、以及 i18n 资源的补强（§5）；`docs/07` 主题表与内置主题 YAML 的校验归属 `rabby-docs`（§3）。

## 2. 源码结构与 GUI 样式

- **全仓 Rust 文件行数 ratchet**：非基线文件上限 1200 行；既有超限文件（如 `apps/core/src/rpc.rs`、`crates/adapter-ssh/src/lib.rs`、`apps/cli/src/main.rs`）冻结在 `tools/guard/line-baseline.txt` 的当前行数，只减不增；新增文件不得超限，超限文件拆分后可 `--write` 收紧基线。
- **GUI 生产源码样式红线**（`apps/gui/src`，排除 `tests/`、`*_tests.rs`、`*_tests/`、`source_tests`，并只扫描首个 `#[cfg(test)]` 之前的生产代码）：
  - 禁止 `.italic(` 文本；
  - 禁止裸色值（`#RRGGBB` 字符串字面量与 `rgb(0x..)` / `rgb(0,..)` 等字面量颜色），既有数据/转换例外按文件计数冻结（如 `highlight_defaults.rs`、`terminal_element.rs`、`theme_import.rs`），计数增长即失败；
  - `gpu_app/` 下禁止非零 `px(<数字>)` 裸尺寸（`px(0.0)` 允许），必须使用 `Palette::metric_rem` / `text_metric` 令牌；
  - 旧单文件（`settings_widgets.rs`、`connections_ui.rs` 等）不得恢复，目录模块入口必须存在；
  - `apps/gui/src/source_tests` 不得使用 `include_str!`，保持运行时源码读取辅助；
  - `apps/gui/src/source_tests` 中重复的 locale key 检查与 1200 行/旧文件守护已移除，分别由 `rabby-i18n` 与 `rabby-guard` 统一强制。

## 3. 主题令牌与文档一致性

- **`rabby-docs --check`（`tools/docs`）校验 `docs/07-theme-design.md`**：
  - 内置主题 Graphite Dark / Paper Light 的 YAML 代码块位于 `<!-- THEME_<ID>_YAML:START/END -->` 标记区块内，内容由 `rabby-docs --write` 从 `crates/theme` 的 `GRAPHITE_DARK_YAML` / `PAPER_LIGHT_YAML` 生成；与常量不一致即失败；
  - `§2.1–§2.5` token 表必须恰好覆盖 `TokenKey::ALL`（30 项）；`§2.6` 图标表必须覆盖 `IconKey::ALL`（13 项）且默认回退色等于 `IconKey::default_color()`；metrics 表必须覆盖 `MetricsKey::ALL`（127 项，默认值与 `MetricsKey::default_value()` 一致），缺失/未知/重复/值漂移均报错；
  - 解析并校验内置主题完整性：Token 30、ANSI 16、Metrics 127 齐全，`icons` 保持空（回退 `IconKey::default_color()`），`ThemeRegistry::with_builtins().resolve(...)` 通过 `validate_required`。
- **`rabby-guard --check`（`tools/guard`）校验 GUI 令牌消费**：`TokenKey` / `IconKey` / `AnsiColor` / `MetricsKey` 每个变体必须被 `apps/gui/src` 引用；当前未消费的 3 个 metrics（`ChipGap`、`TextSmall`、`LineHeightSection`）冻结在 `tools/guard/src/theme.rs` 的 `KNOWN_UNUSED_METRICS`，新增未消费令牌失败（清理见 `docs/13` OPT-004）。

## 4. 操作目录与 CLI / MCP / 文档对齐

单一事实源为 `crates/profile/src/operations.rs` 的 `OPERATIONS`（canonical operation、MCP tool、读写分类，共 28 项）；`rabby-guard --check` 强制以下四方一致：

- **MCP router**：`crates/mcp-server/src/server.rs` 中 `#[tool(name = "...")]` 集合与 `OPERATIONS` 的 tool 集合完全一致（缺失/多余/重复均报错）；
- **`docs/06-mcp-server.md`**：
  - §5.4.2 工具清单表必须恰好覆盖全部 tool；
  - §5.1 对照表的 canonical / MCP Tool 必须与目录一致、类型列按目录 `OperationKind` 为 `读`/`写`；未列入 §5.1 的操作（`sftp.*` / `scp.*`）必须在 `docs/15-sftp.md` 中以反引号 canonical 名称出现；
  - “共 N 个工具”表述必须等于 `OPERATIONS.len()`；
- **CLI**：`apps/cli/src/main.rs` 的 clap 子命令树（`Commands` 及嵌套 `*Commands` 枚举）必须包含 §5.1 中列出的每条 CLI 命令；`sftp.*` / `scp.*` 操作必须存在 `rabby sftp <action>` / `rabby scp <action>` 子命令；
- **`core-client`**：`BlockingClient` 与 `AsyncClient` 必须都提供与每个 tool 对应的成对方法（`terminal_status` 对应 `system_status`，其余与 tool 同名），保证 CLI/MCP 共用同一操作层；
- **硬禁止**：目录中的 canonical / tool 命中 `HARD_FORBIDDEN_PATTERNS`（secret/keychain/token 等）直接失败。

## 5. i18n 资源校验补强

`tools/i18n`（`rabby-i18n --check`）在既有 YAML 子集/完整性/占位符/未使用 key 校验之外新增：

- `apps/gui/locales/*.yaml` 集合必须与 `apps/gui/src/i18n.rs` 的 `SUPPORTED_LOCALES` 完全一致（重复/缺失/多余均报错），`DEFAULT_LOCALE` 必须等于基准 locale `zh-CN` 且属于 `SUPPORTED_LOCALES`；
- 生产 GUI 源码中的 CJK 字符串字面量必须走 locale（扫描首个 `#[cfg(test)]` 之前的代码，跳过测试目录与注释/字符字面量）；既有遗留硬编码固定在 `tools/i18n/hardcoded-allowlist.txt`（`路径<TAB>字面量`），新增硬编码即失败，迁移完成后移除条目（陈旧条目输出 warning）。

## 6. 开发流程集成

- **pre-commit**（`scripts/git-hooks/pre-commit`）：
  - 暂存 `docs/**/*.md` 时先运行 `rabby-docs --write` 并自动 `git add` 生成文件（含 `docs/07-theme-design.md`）；
  - 每次提交依次运行 `rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check`，失败阻断提交；
  - 启用：`bash scripts/dev/install-git-hooks.sh`。
- **工具二进制缓存**（`scripts/dev/repo-tool.sh`）：
  - 钩子不直接 `cargo run`，而是执行 `.deps/bin/{rabby-docs,rabby-i18n,rabby-guard}`（gitignore）中的预编译二进制；仅当 `tools/<工具>`、`crates/`、`Cargo.toml` 或 `Cargo.lock` 比缓存新（或缓存缺失）时才经 `cargo-parallel.sh build` 在本地 `target/` 重建并刷新缓存，避免每次提交触发构建；
  - 手动预热/刷新：`sh scripts/dev/repo-tool.sh --build-only rabby-docs rabby-i18n rabby-guard`；也可用 `sh scripts/dev/repo-tool.sh rabby-guard --check` 走缓存校验；
  - CI 不使用该缓存，仍在干净环境运行 `cargo run`。
- **PR 轻量工作流**（`.github/workflows/pr-checks.yml`）：仅编译三个工具 crate（不构建 Core/GUI），对每个 PR 运行 `rabby-docs --check`、`rabby-i18n --check`、`rabby-guard --check`；
- **tag CI**（`.github/workflows/ci.yml`）：在 Windows 构建前运行上述三项检查；
- 并行 Agent 验证可使用 `bash scripts/dev/cargo-parallel.sh <cargo 参数...>`：每个 worktree 使用各自本地 `target/`（默认 `$ROOT/target`，无共享锁/跨 worktree 刷新），依赖下载缓存仍共享默认 `CARGO_HOME`。
