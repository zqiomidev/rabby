# Dotterm 协作指南（Contributing）

- 先读 [AGENTS.md](AGENTS.md)、[docs/PROGRESS.md](docs/PROGRESS.md) 与 [CHANGELOG.md](CHANGELOG.md)。
- 工作方式：每个任务在独立 worktree/分支完成；不要修改其他并行任务的目录所有权；提交前跑通相关测试与检查并贴出真实结果。
- 文档优先：需求/设计变更先改 `docs/`（并使用 `docs/PROGRESS.md` 维护进度、`CHANGELOG.md` 记录历史变更），再改代码。文档规范见 [docs/00-document-matrix.md](docs/00-document-matrix.md)：新增/修改文档需补头部 YAML front matter，索引由脚本生成（`cargo run -p dotterm-docs -- --write`），提交前运行 `cargo run -p dotterm-docs -- --check`。
- 代码结构：Core 为唯一事实来源；GUI/CLI/MCP Server 只做薄客户端；CLI/MCP Server 共用 `crates/core-client`；Profile 仅支持 YAML。
- 安全：不提交密钥/密码/Token；日志与错误必须脱敏；MCP 不允许读取密钥值。
- GUI：遵循 [AGENTS.md](AGENTS.md) §3（简洁、控件最小化、无小字堆叠、无快捷键串、无重复信息；底部栏可拖拽/隐藏）。
- 验证命令见 AGENTS.md §6。提交信息统一使用 `<type>(<scope>): <中文摘要>`（`type` 如 `feat/fix/docs/refactor/test/chore/perf/merge`，`scope` 可省略；摘要与正文必须中文，代码标识符/标准缩写可保留）；禁止整条英文或中英文混用，同一作者/仓库保持一致语言。
- 提交 PR 前确认：`cargo check --workspace --exclude dotterm-gui`、`cargo test --workspace --exclude dotterm-gui`、`cargo test -p dotterm-gui --no-default-features`、`cargo check -p dotterm-gui`（若改动涉及）通过，且进度文档已更新。
