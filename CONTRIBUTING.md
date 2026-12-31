# Rabby 协作指南（Contributing）

- 先读 [AGENTS.md](AGENTS.md)、[docs/PROGRESS.md](docs/PROGRESS.md) 与 [CHANGELOG.md](CHANGELOG.md)。
- 工作方式：每个任务在独立 worktree/分支完成；不要修改其他并行任务的目录所有权；按小阶段及时提交并简短汇报进度，禁止长时间憋大改动不提交。功能分支由主智能体统一合并，禁止并行功能分支自行 `git push`。
- **主分支与合并**：仓库 PR 功能已关闭；`master` 仅仓库 owner 可推送（仅 owner 为协作者；禁止 force push 与删除分支）。功能分支完成后由主智能体直接合并/更新 `master`，保留完整提交历史（允许普通 Merge commit / fast-forward，不再要求线性历史、不走 PR/PR 检查）；**完成后不要删除分支**，保留以便追溯。
- **分支命名（强制）**：`<type>/<kebab-case>`，`type` 仅允许 `feat` / `fix` / `docs` / `refactor` / `test` / `chore` / `perf`；描述使用小写英文、数字与连字符，例如 `feat/theme-import-filter`、`fix/ci-windows-cache`。
- **提交信息（强制）**：`<type>(<scope>): <中文摘要>`（`type` 同上，另允许 `merge`；`scope` 可省略且为小写英文模块名；摘要与正文统一使用中文，代码标识符与标准缩写如 GUI/MCP/IPC/SSH 可保留）；禁止整条英文或中英文混用（普通 merge commit 允许，用于保留完整历史）。
- **冲突/变基纪律**：解决冲突并提交即可，禁止在 rebase/合并后追加全量测试、多包 `cargo check`/`cargo test` 串联或 e2e；统一编译/集成验证只在所有分支合并后做一次。
- **CHANGELOG 规范**：历史变更唯一入口为 [CHANGELOG.md](CHANGELOG.md)，由主智能体在合并后统一更新，功能分支禁止修改；顶部按日期倒序追加 `### YYYY-MM-DD（中文摘要）`，自 2026-12-29 起顶层条目必须使用 `- **中文主题**：内容` 或 `- **中文主题**（补充）：内容` 格式（更早历史条目保留旧样式），且内容统一中文。`docs/PROGRESS.md` 同样仅由主智能体合并后更新。
- **本地校验**：可运行 `node scripts/dev/check-conventions.mjs --local`（提交信息/分支名/CHANGELOG 规则）；无需填写 PR 模板（PR 流程已关闭）。`bash scripts/dev/install-git-hooks.sh` 可启用仓库 Git 钩子：`pre-commit` 在改动文档时自动 `rabby-docs --write` 更新索引并 `--check`，并运行 `rabby-docs`/`rabby-i18n`/`rabby-guard` 轻量校验。
- 文档优先：需求/设计变更先改 `docs/`，再改代码。文档规范见 [docs/00-index.md](docs/00-index.md)：新增/修改文档需补头部 YAML front matter，索引由脚本生成（`cargo run -p rabby-docs -- --write`），提交前运行 `cargo run -p rabby-docs -- --check`（启用上述 Git 钩子后自动执行）。
- 代码结构：Core 为唯一事实来源；GUI/CLI/MCP Server 只做薄客户端；CLI/MCP Server 共用 `crates/core-client`；Profile 仅支持 YAML。
- 安全：不提交密钥/密码/Token；日志与错误必须脱敏；MCP 不允许读取密钥值。
- GUI：先读并遵循 [docs/12-ui-design.md](docs/12-ui-design.md)、[docs/07-theme-design.md](docs/07-theme-design.md) 与项目 Skill [.agents/skills/ui-design/SKILL.md](.agents/skills/ui-design/SKILL.md)（执行清单与强制 Review）；[AGENTS.md](AGENTS.md) §3 为摘要与入口（简洁、控件最小化、无小字堆叠、无重复信息；底部栏可拖拽/隐藏）。
- 构建与缓存：每个 worktree 使用各自本地 `target/`（Cargo 默认，不提交 `.cargo/config.toml`；不要把 target 指回共享目录）；Cargo 依赖下载缓存仍共用默认 `CARGO_HOME`（`~/.cargo`，当前共享到 `D:\.cache\cargo`），不重复下载。并行槽位可用 `bash scripts/dev/cargo-parallel.sh <cargo 参数...>`（默认 `$ROOT/target`）；dev profile 对第三方依赖关闭 debuginfo 以压缩 target 体积（见根 `Cargo.toml`）。
- 环境红线：严禁运行 `rustup-init`/`curl https://sh.rustup.rs` 重装 Rust toolchain 或修改 `CARGO_HOME`/`RUSTUP_HOME`；工具链不可用时检查联接与 `D:\.cache` 并汇报。
- 测试策略见 AGENTS.md §5：开发期只做必要定向验证，禁止反复全量测试/多包测试/reboot 式复验；统一集成测试由主智能体在所有分支合并后执行一次并按规范更新进度文档。
