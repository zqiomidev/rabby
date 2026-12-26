# Dotterm 资源占用与发布体积基线

> 数据来自真实 Windows 11 桌面环境与真实二进制/进程采样，不伪造、不推算。脚本见
> [`run-resources.ps1`](run-resources.ps1)，原始 JSON 输出在 `target/perf-resources/`
> （构建产物目录，不入库；本次运行日志为 `target/perf-resources/run-debug.log`、
> `run-release.log`）。

## 1. 日期、提交与环境

| 项 | 值 |
| --- | --- |
| 采集日期 | 2026-12-25（UTC 11:06–11:24；本地 19:06–19:24） |
| 分支 / 提交 | `feat/p2-remaining`；debug 基线运行于 `507e894`，release 基线运行于 `b270524`（两者运行时代码相同，仅 `scripts/perf/run-resources.ps1` 的打包/记录修复不同） |
| OS | Windows 11 `Microsoft Windows NT 10.0.26300.0`（x64 / AMD64） |
| CPU | AMD Ryzen 5 5600G with Radeon Graphics，12 逻辑处理器 |
| 内存 | 31.8 GiB |
| Rust / 目标 | rustc 1.98.1 (48a229cea 2026-09-01)，`x86_64-pc-windows-msvc` |
| PowerShell | 5.1.26100.9711（Git Bash 执行打包与 CLI 脚本） |
| 测试 Shell | `cmd.exe /Q`（`profile.scrollback_lines = 10000`） |
| debug 构建参数 | dev profile：未优化 + debuginfo；GPUI 相关 crate `opt-level = 2`（根 `Cargo.toml`） |
| release 构建参数 | 默认 release：`opt-level = 3`、`debug = false`、无 LTO、无 `strip`（根 `Cargo.toml`） |
| 计时口径 | CPU = `Process.TotalProcessorTime` 增量 / 墙钟 × 100（归一化到单逻辑核，>100% 表示多线程）；内存 = `WorkingSet64` / `PrivateMemorySize64` 每 200 ms 采样 + `PeakWorkingSet64` |

采集命令：

```bash
cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-resources.ps1 -Configuration debug
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-resources.ps1 -Configuration release
```

> 备注：本次采集期间主机同时运行 Qoder/WorkBuddy 桌面进程与另一并行 worktree 的
> cargo/rustc（脚本日志可见 `Blocking waiting for file lock on package cache`），
> 因此 CPU%/吞吐的绝对数值受调度争用影响偏慢；内存、体积与内存增量指标不受影响。
> 见 §6 对比结论。

## 2. Release 二进制与安装包体积

release 产物（`target/release`，与 `dist/Dotterm` 中文件一致）：

| 二进制 | Release 字节 | Release MiB | Debug 字节 | Debug MiB | Release 相对 Debug |
| --- | ---: | ---: | ---: | ---: | ---: |
| `dotterm-core.exe` | 16,782,336 | 16.00 | 30,461,440 | 29.05 | ×0.55 |
| `dotterm-gui.exe` | 19,992,064 | 19.07 | 33,518,080 | 31.97 | ×0.60 |
| `bin/dotterm.exe`（CLI） | 12,273,664 | 11.71 | 21,505,024 | 20.51 | ×0.57 |
| 三者合计 | 49,048,064 | 46.78 | 85,484,544 | 81.52 | ×0.57 |

安装布局（`bash scripts/packaging/package-windows.sh`，docs/09 §2）：

| `dist/Dotterm/` 文件 | 字节 | MiB |
| --- | ---: | ---: |
| `dotterm-core.exe` | 16,782,336 | 16.00 |
| `dotterm-gui.exe` | 19,992,064 | 19.07 |
| `bin/dotterm.exe` | 12,273,664 | 11.71 |
| `LICENSE` | 10,847 | 0.01 |
| `README.md` | 5,753 | 0.01 |
| **安装目录合计** | **49,064,664** | **46.79** |
| `Dotterm-windows-x64.zip`（`Compress-Archive -CompressionLevel Optimal`） | 17,464,272 | 16.66 |

`rust-objcopy --strip-all` 后三个二进制体积与 release 完全相同（16.00 / 19.07 / 11.71 MiB），
说明当前 MSVC release 构建已不带可去除的符号；未单独评估 LTO / `codegen-units` /
`strip = "symbols"` 构建选项（见 §7）。

## 3. CPU 与内存（空闲 / 交互回显 / 大输出）

| 场景 | 指标 | debug | release |
| --- | --- | ---: | ---: |
| Core 启动基线（0 会话） | WorkingSet / Private | 22.21 / 5.66 MiB | 16.24 / 5.17 MiB |
| Core 空闲 30 s | 平均 / 峰值 CPU（1 核=%） | 0.00 / 0.00% | 0.00 / 0.00% |
| | WorkingSet | 22.23 MiB | 16.23 MiB |
| Core + GUI 空闲 60 s（GUI 默认打开 1 个本地会话） | Core 平均 / 峰值 CPU | 0.49 / 14.32% | 0.29 / 22.69% |
| | Core WorkingSet | 25.36 MiB | 18.24 MiB |
| | GUI 平均 / 峰值 CPU | 3.09 / 35.47% | 3.35 / 27.51% |
| | GUI WorkingSet（峰值） | 75.54（79.04）MiB | 69.25（72.79）MiB |
| | GUI Private | 95.44 MiB | 95.51 MiB |
| 常规输入回显（50 条 `echo`） | 墙钟耗时 | 12,693.85 ms | 3,458.50 ms |
| | Core 平均 / 峰值 CPU | 1.58 / 13.08% | 0.89 / 7.11% |
| | Core WorkingSet 前 → 后 | 25.61 → 28.05 MiB | 18.35 → 20.71 MiB |
| 100k 行高吞吐（`type lines-100k.txt`） | 墙钟耗时 / 吞吐 | 21,629.33 ms / 4,623.35 行/s | 13,591.70 ms / 7,357.43 行/s |
| | Core 平均 / 峰值 CPU | 42.20 / 127.42% | 29.16 / 77.85% |
| | Core WorkingSet 增量 | +13.09 MiB（28.05→41.14） | +13.11 MiB（20.71→33.82） |
| 1M 行稳定性 / scrollback 预算 | 墙钟耗时 / 吞吐 | 122,914.68 ms / 8,135.72 行/s | 110,625.41 ms / 9,039.51 行/s |
| | Core 平均 / 峰值 CPU | 67.42 / 156.44% | 33.48 / 106.44% |
| | Core WorkingSet 增量 | +15.05 MiB（27.53→42.58） | +15.06 MiB（19.71→34.77） |
| | 是否 ≤ 16 MiB 预算 | 是（15.05） | 是（15.06） |

说明：100k/1M 场景由 CLI 发送一条命令，让 `cmd.exe` `type` 预生成文件并轮询 `session.wait`
标记，耗时包含 CLI 等待轮询与 ConPTY/cmd 落盘开销；因此绝对吞吐也受主机争用与 `cmd type`
本身影响，内存增量反映 Core 终端模型 + scrollback 预算。

## 4. 多会话内存扩展（空闲本地会话）

以打开前的 Core 基线为参考（debug 基线 WS 25.91 MiB / Private 7.48 MiB；
release 基线 WS 18.50 MiB / Private 7.97 MiB）：

| 会话数 | debug WS / Private（相对基线增量） | debug 每会话增量 | release WS / Private（相对基线增量） | release 每会话增量 |
| ---: | --- | ---: | --- | ---: |
| 1 | 26.12 / 9.83 MiB（+0.21 WS） | 0.21 MiB | 18.63 / 10.15 MiB（+0.13 WS） | 0.13 MiB |
| 5 | 27.15 / 19.38 MiB（+1.24 WS） | 0.25 MiB | 19.88 / 20.67 MiB（+1.38 WS） | 0.28 MiB |
| 10 | 28.32 / 30.59 MiB（+2.41 WS） | 0.24 MiB | 21.00 / 32.01 MiB（+2.50 WS） | 0.25 MiB |
| 20 | 31.04 / 53.51 MiB（+5.13 WS） | 0.26 MiB | 23.21 / 54.27 MiB（+4.71 WS） | 0.24 MiB |
| 全部关闭后 | 27.34 / 8.85 MiB（较基线 +1.43 WS） | — | 19.87 / 7.93 MiB（较基线 +1.37 WS） | — |

- WorkingSet 每会话增量约 0.13–0.28 MiB；Private 随会话数近线性增长（20 会话约
  +46.0 MiB debug / +46.3 MiB release，约 2.3 MiB/会话，含 ConPTY/会话 actor 线程与缓冲区）。
- 关闭全部会话后 WorkingSet 回落到基线 +1.4 MiB 左右，Private 回落到基线附近
  （debug 8.85 vs 7.48 MiB，release 7.93 vs 7.97 MiB），未见随会话数线性残留。

## 5. 反复打开/关闭会话泄漏检查（30 次）

| 配置 | 基线 WS | 结束后 WS | 增长 | 结束 Private | 采样点（迭代 1/5/10/15/20/25/30 WS） |
| --- | ---: | ---: | ---: | ---: | --- |
| debug | 27.41 MiB | 27.15 MiB | -0.26 MiB | 8.81 MiB | 27.23 / 27.34 / 27.13 / 26.94 / 27.22 / 27.12 / 27.15 |
| release | 19.22 MiB | 19.36 MiB | +0.14 MiB | 7.48 MiB | 19.42 / 19.32 / 19.30 / 19.39 / 19.29 / 19.36 / 19.36 |

30 次 open/close 后 WS 波动在 ±0.3 MiB 内，无单调增长趋势。

## 6. 与既有记录的对比结论

既有记录为 `target/perf-resources/smoke.json` / `smoke-gui.json`（2026-12-24 提交 `f6c558d`
附近的 debug 精简 smoke 基线；本次未修改这些文件），以及 2026-12-24 的一次 debug 完整运行
（其 `resources-debug.json` 已被本次采集覆盖；当时数值：基线 22.43 MiB、100k 3,897 ms /
25,658 行/s、1M 39,747 ms、内存增量 15.09 MiB、30 次开关 +0.33 MiB）。

| 指标 | 2026-12-24 smoke（debug） | 本次 debug | 本次 release | 结论 |
| --- | ---: | ---: | ---: | --- |
| Core 启动基线 WS / Private | 22.46 / 5.61 MiB | 22.21 / 5.66 MiB | 16.24 / 5.17 MiB | 一致；release 基线低约 27% |
| Core 空闲 CPU | 0.00% | 0.00% | 0.00% | 一致（空闲无可测占用） |
| Core+GUI 空闲 WS（Core / GUI） | 25.35 / 77.78 MiB（smoke-gui） | 25.36 / 75.54 MiB | 18.24 / 69.25 MiB | 内存一致；release GUI 低约 8% |
| Core+GUI 空闲 CPU（Core / GUI） | 0.50 / 0.50% | 0.49 / 3.09% | 0.29 / 3.35% | Core 一致；GUI 本次偏高，受宿主桌面/调度争用影响 |
| 50 条输入回显 | 929–990 ms | 12,694 ms | 3,459 ms | 明显受主机争用影响（不可比） |
| 100k 行吞吐 | 3,899–4,108 ms（24.3k–25.6k 行/s） | 21,629 ms（4.6k 行/s） | 13,592 ms（7.4k 行/s） | 本次慢约 4–5 倍，主因并行构建/桌面进程争用；同负载下 release 比 debug 快约 1.6× |
| 100k 内存增量 | +12.56~12.59 MiB | +13.09 MiB | +13.11 MiB | 基本一致（+0.5 MiB 内） |
| 1M 内存增量（≤16 MiB） | 15.09 MiB（12-24 完整运行） | 15.05 MiB | 15.06 MiB | 稳定；均低于 16 MiB 预算 |
| 反复 open/close 增长 | +0.16~+0.33 MiB（smoke 仅 2–3 次） | -0.26 MiB（30 次） | +0.14 MiB（30 次） | 一致，无泄漏趋势 |
| 多会话 20（WS / Private） | 仅 smoke 1/5 会话 | 31.04 / 53.51 MiB | 23.21 / 54.27 MiB | 新基线；每会话 WS +0.24~0.26 MiB、Private 约 2.3 MiB |
| Release 二进制 / 安装包 | 无既有记录 | — | 46.78 / 46.79 MiB，zip 16.66 MiB | 新基线，后续版本在此对比 |

结论：

1. **内存与预算指标稳定**：Core/GUI 基线、100k/1M 内存增量（~13.1 / ~15.1 MiB，
   均 ≤16 MiB scrollback 预算）、多会话扩展与 30 次开关无泄漏均与既有记录一致；
   release 基线内存整体低于 debug。
2. **CPU/吞吐绝对值需在主机空闲时复测**：本次采集主机存在并行 cargo/rustc 与桌面
   应用，100k/1M 与输入回显墙钟耗时显著高于 2026-12-24 记录（CPU 平均占比反而更低，
   说明瓶颈在外部调度/ConPTY），不能据此判定 Core 性能回退；同一次采集内 release
   仍稳定快于 debug（回显 3.7×、100k 1.6×、1M 1.1×），内存特征一致。
3. **Release 体积基线首次落地**：release 三二进制合计 46.78 MiB，安装目录 46.79 MiB
   （含 LICENSE/README），zip 16.66 MiB；`rust-objcopy --strip-all` 无额外收益，说明
   MSVC release 已无可去除符号，后续优化空间主要在 LTO / `codegen-units` / 裁剪特性。

## 7. 方法、限制与注意事项

- **主机争用**：采集期间存在 Qoder、WorkBuddy、explorer 及另一并行 worktree 的
  cargo/rustc 进程（脚本日志有 package cache 等待）；吞吐/CPU 绝对值仅作本次样本，
  建议在主机空闲时复用同一命令复测。
- **平台范围**：仅 Windows 11 x64；macOS/Linux 未实测（CI 仅编译/测试）。
- **GUI 指标范围**：GUI 空闲采样为真实窗口 + 默认本地会话（启动后 60 s 采样，200 ms
  间隔）；未测 GPU 帧率、渲染帧耗时或交互输入延迟（见 `scripts/perf/README.md` 的输入
  延迟基准）。
- **多会话场景**：每个会话是空闲 `cmd.exe /Q`，不代表 20 个高吞吐会话的峰值内存；
  Private 增量（~2.3 MiB/会话）明显高于 WorkingSet 增量（~0.25 MiB/会话，存在系统
  工作集修剪），报告同时列出两者。
- **打开/关闭**：使用 CLI 顺序 open/close（每次间隔 120–150 ms），结束后等待 600 ms
  再采样；30 次迭代只覆盖短时残留，非长时间稳定性测试。
- **release 选项**：未单独构建/测量 LTO、`codegen-units=1`、`strip=true`、`panic=abort`
  等组合；`strip` 一节仅用 `rust-objcopy --strip-all` 对现有 release 产物做无重建对照。
- **打包依赖**：安装包测量使用 `scripts/packaging/package-windows.sh` 生成的
  `dist/Dotterm/` + PowerShell `Compress-Archive -CompressionLevel Optimal`；不涉及
  MSI/NSIS 安装器与代码签名。
- **脚本记录修复**：本次采集期间修复了 `run-resources.ps1` 在 Windows PowerShell 5.1
  下打包步骤被原生 stderr 中断的问题；`release_size.binaries` 字段在两次完整运行之后
  补充进脚本，故完整运行的 JSON 中二进制字节数取自运行日志及一次快速验证运行
  （`verify-release.json`，已按命令复测后删除临时文件），报告数值与产物一致。
- **原始数据**：`target/perf-resources/resources-debug.json`、
  `resources-release.json`、`run-debug.log`、`run-release.log`（均位于构建目录，不入库）。
