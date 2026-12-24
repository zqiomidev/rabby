# 性能验收脚本（docs/11 §8）

`scripts/perf/run-perf.sh` 在 Windows Git Bash 上运行可行的性能验收项，并复用既有真实环境脚本；不执行破坏性系统操作，全部使用临时目录与独立 socket。

## 运行

```bash
cargo build -p dotterm-core -p dotterm-cli
bash scripts/perf/run-perf.sh
# 可选：同时运行真实 10 会话 SSH 压测（需要 WSL sshd 环境，见 scripts/runtime/wsl-env.sh --ssh-env）
PT_PERF_SSH=1 bash scripts/perf/run-perf.sh
```

- 设置 `KEEP_TMP=1` 保留临时 profile/log。
- 非 Windows 平台只运行第 1 部分的两个 Registry 计时测试，其余标记 SKIP。
- 每个指标超过目标时脚本以非零退出码失败；未实际运行的项明确打印 SKIP，不伪造结果。

## 场景与目标

| # | 场景 | 目标 | 实现/方法 |
| --- | --- | --- | --- |
| 1 | Profile 100 个全量加载 | ≤ 500 ms | `apps/core/src/perf_tests.rs::perf_profile_load_100_profiles`（进程内 `ProfileStore::with_dirs` 计时，含内置 Profile） |
| 2 | Profile 热更新 | ≤ 300 ms | `perf_profile_hot_update`（100 个 Profile 目录 + 真实 `notify` watcher，外部写文件 → Registry 事件 revision 2） |
| 3 | 本地 Shell 启动 | ≤ 1.5 s | 真实 `dotterm-core.exe` + `dotterm.exe`：`session open local` 连续 10 次取中位数（含 CLI 进程启动与 IPC） |
| 4 | Core 关闭客户端收到事件 | ≤ 3 s | 真实 Core + `cli session stream` 后台客户端；Ctrl+Break 优雅退出后测量客户端进程退出（含 PowerShell helper 启动开销，属保守上界） |
| 5 | 10 个 SSH 会话并发 | Core 内存稳定、吞吐正常 | 复用 `scripts/runtime/run-ssh-stress.sh`（不改动）；`PT_PERF_SSH=1` 时由本脚本调用，或单独运行查看其吞吐/RSS/latency 摘要 |

GUI 渲染帧率（100k 行 ≥ 60fps、p95 ≤ 16ms）和 GUI 重连 1s 不在本脚本内：依赖 GUI 实机环境，按 ADR-0001/`docs/PROGRESS.md` 单独验收。

## 实测结果（2026-12-23，Windows 11 x64，rustc 1.98.1，debug 构建，WSL2 Ubuntu-24.04）

命令：`bash scripts/perf/run-perf.sh`

```text
== [1/5] Profile 100 load + hot update (cargo test, ignored perf tests)
  test perf_tests::perf_profile_hot_update ... PERF hot_update_ms=241.9 target_ms=300
  test perf_tests::perf_profile_load_100_profiles ... PERF profile_load_100_ms=35.0 target_ms=500 total_profiles=108
PASS  profile_load_100                               35.0 ms  (target <= 500 ms)
PASS  profile_hot_update                            241.9 ms  (target <= 300 ms)
== [2/5] Local Shell start (10 runs, real dotterm-core.exe + dotterm.exe)
  runs_ms=[129 131 134 135 136 138 139 140 140 151] median=137.0 max=151
PASS  local_shell_start_median_10                   137.0 ms  (target <= 1500 ms)
== [3/5] Core shutdown -> client notified (CLI session stream)
  client_notified_ms=1145 (includes PowerShell Ctrl+Break helper startup)
PASS  core_shutdown_client_notified                  1145 ms  (target <= 3000 ms)
  core log: Core shutdown signal received / Core shutdown complete
== [4/5] 10 SSH sessions: delegated to scripts/runtime/run-ssh-stress.sh
  SKIP  set PT_PERF_SSH=1 to run the real 10-session SSH stress (needs WSL sshd env)
== Summary: PASS=4 FAIL=0
PERF ACCEPTANCE PASSED
```

说明：

- 多次运行的数据有波动（另一次本地 Shell 中位数 148.5 ms、热更新 248.6 ms、Profile 加载 38.3 ms、Core 关闭 1667 ms），均满足目标。
- 热更新 241.9 ms 中约 200 ms 是 `profile-store` 的 `WATCH_DEBOUNCE_MS` 去抖窗口（外部文件事件合并），剩余为通知投递 + 100 Profile 重载；距离 300 ms 目标余量有限，后续如需更高余量应优化去抖/增量重载。
- Core 关闭计时从触发 Ctrl+Break 开始（包含 PowerShell helper 启动），实际 Core 收到信号后 150 ms 内广播 `core.shutdown`、关闭会话并退出。
- 10 SSH 会话压测：单独运行 `bash scripts/runtime/run-ssh-stress.sh`（真实 WSL OpenSSH sshd，10 会话并发 `yes` 输出 + 背压验证，脚本自行输出 `open_total_ms`、`lines_per_s`、`throughput`、`deltas`、`RSS`、`latency_ms` 与背压结果）。本次在 Windows 上实跑该脚本通过（11.37s）：

```text
STRESS open: sessions=10 open_total_ms=1264.1 rss_start=17.9MiB rss_after_open=27.2MiB
STRESS round 0: wall=0.55s lines_per_s=544825 throughput=16.11MiB/s deltas=26 fast_lag=0 rss=224.6MiB
STRESS round 1: wall=0.67s lines_per_s=449241 throughput=13.28MiB/s deltas=46 fast_lag=0 rss=226.0MiB
STRESS backpressure: bp_lines=360 bp_wall=8.41s fast_deltas=353 ring_replay=256 needs_snapshot=true snapshot_recovered=true slow_lag=0
STRESS memory: rss_rounds=[224.6, 226.0]MiB growth_last_round=1.4MiB
SSH STRESS CHECKS PASSED
```

  本次改动未修改 `scripts/runtime/run-ssh-stress.sh`、SSH 适配器或 `crates/session`。

## 真实设备/环境限制

见 `docs/adr/0011-real-device-test-matrix.md`：Serial 无真实硬件、Telnet 仅本机 `inetutils-telnetd` + fixture、SSH agent/Pageant/真实 TTY/2FA 受限、GUI 帧率需实机；本脚本不覆盖这些项。
