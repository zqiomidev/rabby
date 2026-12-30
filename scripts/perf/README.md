# 性能验收脚本（docs/10 §8）

`scripts/perf/run-perf.sh` 在 Windows Git Bash 上运行可行的性能验收项，并复用既有真实环境脚本；不执行破坏性系统操作，全部使用临时目录与独立 socket。

## 运行

```bash
cargo build -p rabby-core -p rabby-cli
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
| 3 | 本地 Shell 启动 | ≤ 1.5 s | 真实 `rabby-daemon.exe` + `rabby.exe`：`session open local` 连续 10 次取中位数（含 CLI 进程启动与 IPC） |
| 4 | Core 关闭客户端收到事件 | ≤ 3 s | 真实 Core + `cli session stream` 后台客户端；Ctrl+Break 优雅退出后测量客户端进程退出（含 PowerShell helper 启动开销，属保守上界） |
| 5 | 10 个 SSH 会话并发 | Core 内存稳定、吞吐正常 | 复用 `scripts/runtime/run-ssh-stress.sh`（不改动）；`PT_PERF_SSH=1` 时由本脚本调用，或单独运行查看其吞吐/RSS/latency 摘要 |

GUI 渲染帧率（100k 行 ≥ 60fps、p95 ≤ 16ms）和 GUI 重连 1s 不在本脚本内：依赖 GUI 实机环境，按 ADR-01/`docs/PROGRESS.md` 单独验收。

## 实测结果（2026-12-23，Windows 11 x64，rustc 1.98.1，debug 构建，WSL2 Ubuntu-24.04）

命令：`bash scripts/perf/run-perf.sh`

```text
== [1/5] Profile 100 load + hot update (cargo test, ignored perf tests)
  test perf_tests::perf_profile_hot_update ... PERF hot_update_ms=241.9 target_ms=300
  test perf_tests::perf_profile_load_100_profiles ... PERF profile_load_100_ms=35.0 target_ms=500 total_profiles=108
PASS  profile_load_100                               35.0 ms  (target <= 500 ms)
PASS  profile_hot_update                            241.9 ms  (target <= 300 ms)
== [2/5] Local Shell start (10 runs, real rabby-daemon.exe + rabby.exe)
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

见 `docs/adr/11-real-device-test-matrix.md`：Serial 无真实硬件、Telnet 仅本机 `inetutils-telnetd` + fixture、SSH agent/Pageant/真实 TTY/2FA 受限、GUI 帧率需实机；本脚本不覆盖这些项。

---

# 终端输入延迟与可选共享内存数据面基准（2026-12-24 第二轮）

脚本：`bash scripts/perf/run-input-latency.sh`（Windows Git Bash；`RUN_GUI=0` 可跳过真实桌面 GUI 部分，`RUN_GUI_SHM=0` 跳过 SHM GUI 对照，`GUI_ITERATIONS=20` 可调样本数）。

## 1. 测量方法

- **Core + PTY + JSON IPC**（`apps/core/src/perf_tests.rs::perf_input_latency_short_typing_ll`，ignore 测试）：
  真实 in-process CoreState + `serve_client` + 真实本地 ConPTY（`cmd.exe /Q`）+ 真实长度前缀 JSON IPC；GUI 式客户端先 `session.subscribe`/`session.setVisible`，然后向同一会话逐字符发送 `l`、`l`（每次一个 `session.input` 请求），统计：
  - 首键发送 -> 首个包含首字符的 `terminalDelta` 到达（首字可见）
  - 首键发送 -> 光标前进 2 列（全部字符可见）
  - 第二键发送 -> 全部可见
  - `session.input` 请求写入 -> `Response::Ok` 往返
  30 次迭代，报告 p50/p95/p99/max/mean。
- **JSON vs SHM 高吞吐**（`perf_data_plane_json_vs_shm_bulk_output`，Windows）：
  真实 CoreState + PTY + IPC，向可见会话 `type` 一个约 99.6 KB / 1200 行的文件（最后一行唯一标记），分别以 JSON 与 `--data-plane shm` 运行 3 次取中位数，记录完成耗时、delta/帧数、IPC wire bytes、共享内存 payload bytes 与 fallback 次数。
- **真实 GUI 窗口**（`scripts/perf/run-gui-input-latency.ps1`）：
  隔离 Core（`--data-plane json` 或 `shm`）+ 真实 `rabby-gui.exe` 窗口；通过 `SendInput`（`TapChar`/`kVK`）真实注入 `l`、`l` 两键；GUI 由 opt-in 探针（`RABBY_GUI_PROBE_REPORT`）写入 JSONL：`input`（GUI 收到输入）、`input_sent`、`delta_recv`、`delta_applied`、`paint`（GPUI 元素 prepaint+paint 完成及可见帧文本）。每次迭代前用 `Ctrl+C` 清行并读取探针确认提示符就绪；每次发送前 `GetForegroundWindow` 校验并重新聚焦 GUI；记录发送时 `GetSystemTimePreciseAsFileTime` 微秒时钟（跨进程噪声约 ±2ms）。`paint` 为 GPUI 提交绘制完成时间，**不包含 GPU present/DWM 合成延迟**（真机视觉延迟会更高且随刷新率变化）。脚本同时做后台模式 GUI 检查：`--background session open` + `session input` + `session wait` 前后校验 Core `focused_session_id` 不变、最近一次绘制帧的 active session 不变、OS 前台窗口仍为 GUI。
- 所有数字来自 Windows 11 x64 debug 二进制（`target/debug`）；dev profile 对 GPUI 渲染热路径设置了 `opt-level=2`（见根 `Cargo.toml`），release 构建会进一步降低 glyph 绘制耗时。

## 2. 实测结果（2026-12-24，Windows 11，rustc 1.98.1，debug + 渲染热路径 opt-level=2）

命令：`bash scripts/perf/run-input-latency.sh`（GUI 20 次；Core 30 次；SHM 3 次中位数）

优化前基线（同一机器/同一 debug 构建，探针与 Core 基准首轮采集；Actor 固定 20ms tick、无 shaping 缓存、固定 8ms 帧合并）：

```text
Core+PTY+JSON IPC：首键→首字可见 p50 ~31.8ms（p95 32.4ms）；首键→全部可见 p50 ~31.8ms（p95 32.4ms）；input RPC p50 0.31ms
GUI 探针内部：input→首字绘制 p50 50.90ms；input→全部绘制 p50 80.75ms；TerminalElement prepaint+paint p50 9.20ms（p95 12.73ms）
GUI 脚本时钟：首键→首字可见 p50 61.15ms；首键→全部可见 p50 92.98ms
```

优化后（最终复测）：

```text
PERF input_latency: iterations=30 first_key_to_first_visible_ms[p50=0.43 p95=14.99 p99=15.00 max=15.00 mean=5.62] first_key_to_all_visible_ms[p50=14.91 p95=30.80 p99=30.83 max=30.83 mean=17.40] second_key_to_all_visible_ms[p50=14.70 p95=30.59 p99=30.62 max=30.62 mean=17.16] input_rpc_ms[p50=0.23 p95=0.36 p99=0.51 max=0.51 mean=0.27]
PERF data_plane_bulk: input_bytes=99616 json_elapsed_ms=70.0 shm_elapsed_ms=80.1 json_deltas=31 shm_delta_frames=35 json_ipc_frames=33 json_ipc_bytes=100394 shm_ipc_frames=37 shm_ipc_bytes=3383 shm_payload_bytes=111408
PERF gui_input_latency (JSON, valid=20 skipped=0): first_key_to_first_visible_ms p50=1.13 p95=6.94 p99=22.24 max=22.24; first_key_to_all_visible_ms p50=21.46 p95=27.83 p99=41.11 max=41.11; gui_input_to_first_paint_ms p50=3.42 p95=6.12; gui_input_to_all_paint_ms p50=23.23 p95=28.47; paint_prepaint_paint_ms p50=0.92 p95=1.03; second_key_to_delta_applied_ms p50=13.97
PERF gui_input_latency (SHM, valid=20 skipped=0):  first_key_to_first_visible_ms p50=1.41 p95=3.73 p99=12.62 max=12.62; first_key_to_all_visible_ms p50=20.54 p95=28.65 p99=36.77 max=36.77; gui_input_to_first_paint_ms p50=3.52 p95=5.39; gui_input_to_all_paint_ms p50=22.77 p95=28.72; paint_prepaint_paint_ms p50=0.97 p95=1.11; second_key_to_delta_applied_ms p50=14.25
```

- 后台模式检查在两次 GUI 运行中均通过：`focus=s-1 unchanged; GUI active tab=s-1 unchanged; OS foreground=GUI`。
- SHM GUI 运行 Core metrics：`shm_frames_sent=85 shm_bytes_sent=49935 shm_fallbacks=0`，同期 IPC `frames_sent=171 bytes_sent=40783`（JSON GUI 运行 `ipc_frames=170 ipc_bytes=87773`，即小数据量交互下 IPC 字节约减半）；耗时与 JSON 持平（差异在噪声内）。
- 注意：`ll` 逐键的 p95 存在 ConPTY/cmd 回显批处理导致的双峰（约 15/30ms），`first_key_to_first_visible` p50 已接近 0（首块输出立即 flush）；GUI 全部可见 p50 ~21ms 中包含 GPUI Windows vsync 刷新等待（约 0–16.7ms）和两次按键的绘制调度。

## 3. 共享内存数据面启用与回退

- 默认关闭：Core 不加参数时能力列表不含 `session.dataplane.shm`，全部终端输出走 JSON IPC。
- 启用：`rabby-daemon --data-plane shm`（或 `RABBY_DATA_PLANE=shm|1`）；GUI 自动对可见会话 `DataPlaneAttach`，收到 `terminalDeltaShm` 小通知后从共享内存 ring 读取 UTF-8 JSON delta。CLI/MCP/旧客户端不 opt-in，继续 JSON IPC。
- 回退：Attach 被拒/映射失败/ring 满（不覆盖未读槽）/负载超过 64 KiB 单槽/读取 gap 时，Core 移除该会话 writer 并发 `terminalResync`（客户端请求 snapshot 恢复），后续 delta 自动回 JSON IPC；GUI 侧 `DataPlaneAttach` 失败静默回退且不影响渲染/输入。`rabby daemon metrics` 提供 `shm_frames_sent`/`shm_bytes_sent`/`shm_fallbacks`。
- 结论：SHM 可将高吞吐输出的 IPC 字节从 ~100KB 降至 ~3.4KB（约 97%），但当前实测端到端耗时与 JSON 持平（瓶颈在 PTY/Actor/GPUI/GPU 光栅化与 vsync），因此保持默认 JSON IPC，SHM 作为多窗口/高吞吐/流式历史场景的可选加速（见 `docs/02` §5.6）。

---

# 无头热路径回归（槽位 6，2026-12-30）

脚本：`bash scripts/perf/run-hotpath-regression.sh`（可选 `RUN_GUI=1` 纳入 GUI `--no-default-features` 单测）。

覆盖性能优化后的确定性等价/操作计数/边界单测，全部为无头断言、不依赖墙钟计时、不启动真实 GUI 或长驻 daemon，可在并行 worktree 本地重复运行：

| 模块 | 断言内容 |
| --- | --- |
| `rabby-session` triggers | 字面量小写 needle 预编译、`Cow` 无 ANSI 零拷贝、每候选行一次 `strip_ansi` 操作计数、触发语义与边界缓冲不变 |
| `rabby-session` middleware | `RegexSet` 批量匹配与 `MatchWindow` 跨 chunk 顺序/可选脚本等价、readline 64 KiB 有界 |
| `rabby-logging` session | `decode_chunk` 快速路径/跨 chunk UTF-8/非法字节等价、JSONL 手写转义与 `serde_json` 等价 |
| `rabby-adapter-ssh` sftp | READ 窗口乱序/EOF/错误/重复/越界 id 归并 |
| `rabby-config-sync` | WebDAV 有界并发读顺序与首个错误确定性、清单 hex 查表等价 |
| `rabby-terminal-render` | 增量行签名哈希滚动检测、搜索行缓冲复用与高亮等价 |
| `rabby-core` metrics | 滚动分位、队列深度/峰值、SHM 回退按原因分解 |

`system.metrics` 在保留原有 19 个累计计数/纳秒字段的基础上新增 `encode_p{50,95,99}_us`、`decode_p{50,95,99}_us`、`outbox_delta_queue_{depth,max}`、`shm_fallback_{too_large,full}`，可由 `rabby daemon metrics` / `system.metrics` 在压测前后取差观察。

**漂移说明**：上述既有实测基线（2026-12-23/24）测量于 `lto="fat"`、`terminal.scrollback_lines` 全局化、配置同步与热路径优化之前，仅作量级参考；本轮改动**未要求真机重跑**上述基线，真机 GUI/资源验收仍由主侧在统一集成阶段按独占锁串行执行。
