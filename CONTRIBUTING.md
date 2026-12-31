# Rabby 协作指南（Contributing）

- 先读 [AGENTS.md](AGENTS.md)、[docs/PROGRESS.md](docs/PROGRESS.md) 与 [CHANGELOG.md](CHANGELOG.md)。
- 工作方式：每个任务在独立 worktree/分支完成；不要修改其他并行任务的目录所有权；提交前跑通相关测试与检查并贴出真实结果。功能分支由主智能体统一推送与合并，禁止并行功能分支自行 `git push`。
- **分支保护与合并**：`master` 开启分支保护，只允许通过 Pull Request（Merge Request）合并，禁止直接 push、force push 与删除分支（管理员同样受限）；合并统一采用普通 Merge commit 保留完整提交历史（允许 merge commit；不再要求线性历史）。
- **分支命名（强制）**：`<type>/<kebab-case>`，`type` 仅允许 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf`；描述使用小写英文、数字与连字符，例如 `feat/theme-import-filter`、`fix/ci-windows-cache`。
- **提交信息（强制）**：`<type>(<scope>): <中文摘要>`（`type` 同上，另允许 `merge`；`scope` 可省略且为小写英文模块名；摘要与正文统一使用中文，代码标识符与标准缩写如 GUI/MCP/IPC/SSH 可保留）；禁止整条英文或中英文混用（普通 merge commit 允许，用于保留完整历史）。
- **PR / MR 描述（强制）**：标题必须符合提交信息格式；正文使用 [.github/pull_request_template.md](.github/pull_request_template.md)，必须保留并填写 `## 变更摘要`、`## 改动文件`、`## 验证结果`、`## 已知限制 / 未完成项`、`## 检查清单` 五个章节，并勾选全部检查项。验证结果必须贴真实命令与结果，未实测项明确说明。
- **CHANGELOG 规范**：历史变更唯一入口为 [CHANGELOG.md](CHANGELOG.md)，由主智能体在合并后统一更新，功能分支禁止修改；顶部按日期倒序追加 `### YYYY-MM-DD（中文摘要）`，自 2026-12-29 起顶层条目必须使用 `- **中文主题**：内容` 或 `- **中文主题**（补充）：内容` 格式（更早历史条目保留旧样式），且内容统一中文。`docs/PROGRESS.md` 同样仅由主智能体合并后更新。
- **自动校验**：PR 由 GitHub Actions `PR 规范校验`（`pr-conventions`）校验标题、分支名、提交信息、PR 描述模板与 CHANGELOG 格式；本地可运行 `node scripts/dev/check-conventions.mjs --local` 执行同一套规则（构建 CI 仍只在推送 tag 时运行）。`bash scripts/dev/install-git-hooks.sh` 可启用仓库 Git 钩子：`pre-commit` 在改动文档时自动 `rabby-docs --write` 更新索引并 `--check`，每次提交运行 `cargo run -p rabby-i18n -- --check`（locale 规范/缺失翻译/未使用 key）。
- 文档优先：需求/设计变更先改 `docs/`，再改代码。文档规范见 [docs/00-index.md](docs/00-index.md)：新增/修改文档需补头部 YAML front matter，索引由脚本生成（`cargo run -p rabby-docs -- --write`），提交前运行 `cargo run -p rabby-docs -- --check`（启用上述 Git 钩子后自动执行）。
- 代码结构：Core 为唯一事实来源；GUI/CLI/MCP Server 只做薄客户端；CLI/MCP Server 共用 `crates/core-client`；Profile 仅支持 YAML。
- 安全：不提交密钥/密码/Token；日志与错误必须脱敏；MCP 不允许读取密钥值。
- GUI：先读并遵循 [docs/12-ui-design.md](docs/12-ui-design.md)、[docs/07-theme-design.md](docs/07-theme-design.md) 与项目 Skill [.agents/skills/ui-design/SKILL.md](.agents/skills/ui-design/SKILL.md)（执行清单与强制 Review）；[AGENTS.md](AGENTS.md) §3 为摘要与入口（简洁、控件最小化、无小字堆叠、无重复信息；底部栏可拖拽/隐藏）。
- 构建与缓存：每个 worktree 使用各自本地 `target/`（Cargo 默认，不提交 `.cargo/config.toml`；不要把 target 指回共享目录）；Cargo 依赖下载缓存仍共用默认 `CARGO_HOME`（`~/.cargo`），不重复下载。并行槽位可用 `bash scripts/dev/cargo-parallel.sh <cargo 参数...>`（默认 `$ROOT/target`）；dev profile 对第三方依赖关闭 debuginfo 以压缩 target 体积（见根 `Cargo.toml`）。
- 验证命令见 AGENTS.md §6。提交 PR 前确认：`cargo check --workspace --exclude rabby-gui`、`cargo test --workspace --exclude rabby-gui`、`cargo test -p rabby-gui --no-default-features`、`cargo check -p rabby-gui`（若改动涉及）通过，且进度文档由主智能体按规范处理。
