# Rabby 二进制体积与内存占用 静态分析 + 动态测试报告

- **工作树**：`D:/Workplace/Codes/terminal-wt-5`（分支 `feat/terminal-search`，HEAD `f168736`）
- **工具链**：rustc 1.98.1 / cargo 1.98.1，Windows x64 MSVC；`[profile.release]` = `lto = "fat"`、`codegen-units = 1`（无 `strip`、无 `debug`）
- **分析日期**：2027-01-01
- **产物**：`perf-analysis/`（分析脚本 `pe_analyze.py`、`dynamic_test.py`、`gui_memory.py` 与原始 JSON 结果；均为新增未跟踪文件，可自行取舍）

---

## 1. 二进制体积（静态，release）

| 二进制 | 文件体积 | SizeOfImage（内存映像） | .text | .rdata | .data | .pdata | .rsrc | zip9 压缩 | 依赖 crate 数 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `rabby.exe` (CLI) | 5,610,496 B (5.35 MiB) | 5,623,808 B | 4,234,240 | 1,210,880 | 2,560 | 143,872 | 0 | 2,013,000 B (1.92 MiB) | 107 |
| `rabby-daemon.exe` (Core) | 35,808,256 B (34.15 MiB) | 35,835,904 B | 27,943,424 | 6,585,856 | 209,920 | 998,912 | 0 | 13,089,506 B (12.48 MiB) | 387 |
| `rabby-gui.exe` (GUI) | 27,028,992 B (25.78 MiB) | 27,041,792 B | 21,448,192 | 4,652,544 | 136,704 | 617,984 | 119,808 | 9,381,510 B (8.95 MiB) | 379 |
| **合计** | **68,447,744 B (65.28 MiB)** | — | 53,625,856 | 12,449,280 | 349,184 | 1,760,768 | 119,808 | **24,484,016 B (23.35 MiB)** | — |

要点：
- **代码段主导**：CLI 75.5%、Core 78.0%、GUI 79.4% 的体积在 `.text`；`.data`（可写静态数据）合计仅 349 KB，静态内存压力主要不来自数据段。
- **三二进制均 ASLR + DEP，无 CFG**；GUI 额外导入 Direct3D/DWrite/DXGI/UIAutomation 等 35 个 DLL（GPUI 渲染栈），Core 导入 23 个（含 ws2_32/crypt32/secur32/setupapi），CLI 仅 13 个。
- **debug 对照**：`target/debug/deps/rabby_daemon-*.exe` = 68,207,104 B (65.05 MiB) → release 34.15 MiB（**-47.5%**）。注意 `target/debug/rabby-gui.exe` 仅 5.45 MiB，是 `--no-default-features`（不含 GPUI）构建；含 GPU 的 debug 测试产物 `deps/rabby_gui-*.exe` 为 19~21 MiB，因此不能拿 5.45 MiB 与 release 27 MB 直接比。
- **源码规模**：workspace 33 个包，`apps/ + crates/ + tools/` 共 73,392 行 Rust；Core 依赖 387 crate、GUI 379 crate、CLI 107 crate（CLI 薄壳化效果明显，对比历史记录 11.29 MB → 3.40 MB 之后随功能增长回到 5.35 MiB）。

---

## 2. 静态内存预算（源码常量）

| 常量 | 值 | 位置 | 含义 |
| --- | --- | --- | --- |
| `TerminalGrid::MAX_HISTORY_BYTES` | 12 MiB | `crates/terminal-render/src/lib.rs:727` | GUI 每会话 scrollback 估算字节预算 |
| `MAX_RESTORED_SCROLLBACK_BYTES` | 16 MiB | `crates/session/src/actor.rs:1610` | Core 恢复会话时 scrollback 上限 |
| `DEFAULT_SCROLLBACK_LINES` / `MAX_` | 10,000 / 100,000 | `crates/profile/src/model.rs:31,35` | 默认/最大缓存行数 |
| `MAX_STYLE_ENTRIES` / `MAX_STYLE_ID` | 16,384 / 1<<20 | `crates/terminal-render/src/lib.rs:139,144` | 稀疏样式表上限 |
| `MAX_PENDING_BYTES` | 8 MiB | `apps/gui/src/frame_pipeline.rs:89` | GUI 待处理 delta 字节预算 |
| `MAX_PENDING_DELTAS_PER_SESSION` / `TOTAL` | 256 / 1024 | `apps/gui/src/frame_pipeline.rs:84,86` | delta 队列条数上限 |
| `MAX_TIMING_SAMPLES` | 4,096 | `apps/gui/src/frame_pipeline.rs:79` | 帧耗时采样上限 |
| `HIGHLIGHT_BUDGET_MS` | 8 ms | `crates/session/src/highlight/mod.rs:34` | 单次高亮处理预算 |
| `MAX_MCP_MAX_BODY_BYTES` | 16 MiB | `apps/gui/src/settings_config/mcp.rs:177` | MCP HTTP 请求体上限 |

内存边界设计较完整（有界队列 + 字节预算 + 样式表上限 + 高亮降级直通），但 Core 侧按会话线性累积（见 §3 动态放大）。

---

## 3. 动态测试（release，隔离 `RABBY_DATA_DIR` + 独占 socket）

### 3.1 启动与响应延迟

| 指标 | 结果 | 说明 |
| --- | ---: | --- |
| CLI 冷启动 `--help` | 中位 39.3 ms（5 次 38.8–44.3） | 进程创建 + clap 解析 |
| CLI 冷启动 `secret --help` | 中位 41.7 ms | client-only 命令，不启动 Core |
| Core daemon 就绪（启动→首个 status 成功） | 192.3 ms | 含首个 IPC 往返 |
| CLI `daemon status`（在线往返） | 中位 53.7 ms（50.5–69.9） | 含每次进程冷启动 |
| Core 优雅 `daemon shutdown` | 55.5 ms，exit code 0 | 正常退出 |

### 3.2 Core daemon 内存曲线（WorkingSet / Private MiB）

| 阶段 | WS | Private | 峰值 WS | 备注 |
| --- | ---: | ---: | ---: | --- |
| 启动后空闲（0 会话） | 21.97 | 8.04 | 21.97 | 基线进程映像 |
| 打开 1 个本地会话（空闲） | 23.63 | 10.48 | 23.63 | 每会话基线约 +2.4 MiB |
| 该会话输出 1,041,929 B 后 | 39.14 | 26.14 | 39.14 | **Private +15.66 MiB（~15x 输出放大）** |
| 打开 5 个会话（含上述历史） | 40.09 | 35.17 | 40.09 | 其余 4 个新会话各约 +2.2 MiB |
| 关闭全部会话后 | 25.18 | 9.99 | 40.15 | Private 从 35.17 回落到 9.99，释放正常 |

发现：约 1 MB 终端输出在 Core 侧带来约 **15.7 MiB** 私有内存增长（scrollback 行网格 + 样式/单元格表示 + highlight/IPC 缓冲），是内存侧最值得关注的放大点；关闭会话后能回落至接近初始基线（残留约 2 MiB runtime 缓存），未见明显泄漏。

### 3.3 GUI 内存与窗口首帧（release，用户批准后短时启动采样、未做交互）

- **窗口首帧可见时间**（`gui_startup_timing.py`，8 轮，隔离 data dir + 独占 socket，轮询首个可见 >300×200 顶层窗口）：**575.0–687.8 ms，中位 620.6 ms，均值 622.2 ms**（首轮 687.8 ms，热启动 7 轮中位 608.5 ms）。`Popen` 本身仅 13–18 ms。这才是「窗口出来」的体感耗时，远快于之前 `gui_memory.py` 的 `launch_plus_init_ms=3399.5`——后者包含脚本里 `time.sleep(2.0)` 的人为采样等待，不是启动耗时，特此更正。
- 启动后内存（窗口可见 + 1.5 s）：WS 69.39–80.6 MiB、Private 135.1–142.48 MiB；此前 `gui_memory.py` 12 次采样中 Private 峰值 140.08 MiB、Direct3D 资源释放后稳定约 98.8 MiB（差异来自不同采样时点）。
- 对照：主仓库正在运行的 debug GUI（非本轮启动，只读采样）WS 112.38 MiB / Private 136.98 MiB / 56 线程 / 598 句柄；debug daemon WS 91.2 MiB / Private 96.54 MiB（带活动会话）。
- 窗口首帧 <0.7 s 的原因：exe 79% 为 `.text`，Windows 按需分页 + 文件缓存使实际换入内存远小于 25.78 MiB；真正耗时是 Core 拉起、Direct3D 11.1 设备与字体初始化，release 优化下合计 0.6 s 量级。
- 注意 GUI 启动会按 `app.exit_daemon_on_gui_close` 拉起 Core，因此 GUI 的私有内存需与 daemon 合并看（GUI ~99 + Core ~8–22 MiB 空闲）。

### 3.3.1 从启动到「默认会话可用」的完整时间线（8 轮中位数）

`startup_timeline.py` 用只读 IPC 探针（named pipe 直连 `systemHello`/`sessionList`/`sessionStats`）+ Win32 窗口可见性，测出 T0=Popen 到可用 shell 的完整链路：

| 阶段 | 中位耗时 | 累计 | 占比 | 对应代码 |
| --- | ---: | ---: | ---: | --- |
| Popen → Core ready（握手成功） | 141.7 ms | 141.7 ms | 15% | `gpu_app.rs:1145` `ensure_core_ready`（同步阻塞在开窗前） |
| Core ready → 窗口首帧可见 | 519.9 ms | 661.6 ms | 56% | `gpu_app.rs:1170` `application().run` + GPUI/Direct3D/字体 + `GuiApp::new_in` |
| 窗口可见 → 默认会话创建 | 218.0 ms | 879.6 ms | 24% | `profiles.rs:178` `maybe_restore_startup_sessions`（等 settings/profiles/sessions 三个 loaded 后发 `session.open`） |
| 会话创建 → shell 吐出提示符 | 42.1 ms | 921.7 ms | 5% | `crates/adapter-pty` ConPTY + `cmd.exe`/shell |

8 轮 `shell_prompt_ms` 范围 854.8–1026.4 ms，中位 921.7 ms。即 GUI 窗口 0.66 s 出现，但真正能敲命令约 0.92 s，多出的 ~260 ms 在默认会话链路。各阶段优化空间见 §4。

### 3.4 既有 perf 基线（tests profile，未优化构建）

`cargo test -p rabby-core --bin rabby-daemon perf_profile -- --ignored`：
- `profile_load_100_profiles` = **95.6 ms**（目标 ≤ 500 ms，PASS）
- `profile_hot_update` = **284.9 ms**（目标 ≤ 300 ms，PASS，余量仅 5%）

说明：直接运行 `scripts/perf/run-perf.sh` 在第 1 步失败，因该脚本写死 `-p rabby-daemon`，而 WT5 分支 Core 包名仍为 `rabby-core`（master 已更名），属分支差异而非性能回归。

---

## 4. 瓶颈定位与优化建议

1. **daemon 体积（34.15 MiB）与 GUI 体积（25.78 MiB）主要来自静态链接的重型依赖**：Wasmtime 32 + Cranelift codegen（WASM 插件沙箱）、`aws-lc-rs`/`russh`（SSH）、`rmcp`/`axum`/`hyper`（内嵌 MCP HTTP）、GPUI/`resvg`/`image`（GUI）。若 WASM 插件非必需，将 wasmtime 设为可选 feature 或独立组件，预计 daemon 可减 10+ MiB；评估 `opt-level = "z"` 与 `strip = "symbols"`（MSVC 下符号在 PDB，`.pdata` 异常表合计 1.76 MiB，strip 收益有限）。
2. **Core 输出内存放大（1 MB → +15.7 MiB）**：核查 Core terminal model 的每行/每格内存布局与 scrollback 保留策略；当前 `DEFAULT_SCROLLBACK_LINES = 10,000` 且 GUI/Core 各有 12/16 MiB 字节预算，长输出会话会快速逼近上限。建议以字节预算为主约束并评估单元格共享（Rc/tendril）覆盖度。
3. **`profile_hot_update` 284.9 ms 贴近 300 ms 门槛**：核查 notify 事件→Profile 全量重建索引路径，避免单文件变更触发整套 100+ Profile 重解析；该指标在优化构建下会更宽松，但仍有优化空间。
4. **GUI 启动到可用会话（§3.3.1）按占比排序的优化角度**：
   - **56% GUI 初始化 520 ms**：`ensure_core_ready` 同步阻塞在开窗前（Core 142 ms 被串行进去），可让窗口与 Core 并行启动、IPC 后台连接（需保留失败弹窗退出语义）；GPUI 首帧含 Direct3D 设备 + 字体系统初始化，日志有 `JetBrains Mono`/`__rabby_missing_font__` 加载失败告警，可精简字体探测/默认字体回退、延后非首屏视图构建。
   - **24% 默认会话创建 218 ms**：`maybe_restore_startup_sessions` 要等 `settings_loaded && profiles_loaded && sessions_synced` 三个条件齐备才发 `session.open`，且默认会话确定（`resolve_default_profile`）后不必等另两者；可把「默认会话 open」与 settings/session.list 同步并行下发，把 218 ms 压到接近单次 IPC + PTY 时间。
   - **5% shell 42 ms**：ConPTY + shell 进程创建，已很小；shell 启动速度主要取决于用户所选 shell（cmd.exe vs PowerShell），产品侧空间有限。
   - **体感层**：窗口先出（0.66 s）但会话未就绪（0.92 s）期间已有 placeholder tab（`pending_open`），可保留连接中文本流反馈，让 260 ms 间隙可接受。

---

## 5. 复现命令

```bash
cd /d/Workplace/Codes/terminal-wt-5
cargo build --release -p rabby-cli -p rabby-core -p rabby-gui
python perf-analysis/pe_analyze.py target/release/rabby.exe target/release/rabby-daemon.exe target/release/rabby-gui.exe
python perf-analysis/dynamic_test.py target/release
python perf-analysis/gui_memory.py target/release          # 会短暂弹出 GUI 窗口
python perf-analysis/gui_startup_timing.py target/release 8  # 8 轮窗口首帧耗时
python perf-analysis/startup_timeline.py target/release 8    # 8 轮启动到可用会话时间线
cargo test -p rabby-core --bin rabby-daemon perf_profile -- --ignored --nocapture --test-threads=1

---

## 6. 已实施的两项低风险优化（未提交）

| 优化 | 改动 | 效果 |
| --- | --- | --- |
| `profile_hot_update` 留出余量 | `crates/profile-store/src/lib.rs` `WATCH_DEBOUNCE_MS` 200→150（docs/04 同步，仍在规范 150–300ms 内） | 284.9 ms（贴线，曾达 303.3 ms 超 300）→ 233.7–243.2 ms，余量约 60 ms |
| 缺失字体治理 | `apps/gui/src/terminal_element.rs` `resolve_mono_family` 改用 `all_font_names()` 先过滤已安装字体，移除 `__rabby_missing_font__` sentinel | 首帧两条 `failed to load font`（JetBrains Mono / sentinel）WARN → 0 条，等宽回退逻辑不变 |

验证：`rabby-profile-store` 23 passed、`rabby-gui --lib` 338 passed（另 2 项 mcp/highlight 失败经 stash 基线确认为 WT5 落后 master 的既有失败）、`rabby-docs --check` 通过、release GUI 启动告警实测 0 条。
```
