# Release 二进制体积裁剪实测

> 日期：2026-12-25（2026-12-26 注：独立 `dotterm-mcp-server.exe` 已移除，MCP 改成 `crates/mcp-server` 共享库由 Core 内嵌 HTTP 与 `dotterm mcp` 复用；下方含 `dotterm-mcp-server.exe` 的旧实测矩阵仅作历史参考）。
>
> 关联文档：[10-naming-and-packaging.md](10-naming-and-packaging.md)；既有资源基线见 `scripts/perf/RESOURCE-BASELINE.md`（§2/§7 当时未测 LTO/cgu/strip 组合）。

## 1. 结论摘要

- **最终保留并提交**：
  - `[profile.release] codegen-units = 1` + `lto = "fat"`（根 `Cargo.toml`）。
  - `scripts/packaging/package-windows.sh` 在 release 下**分两次构建**：先 `dotterm-cli + dotterm-core`，再 `dotterm-gui`，避免 GUI 的 `gpui-pre` 通过 Cargo feature 统一把 `serde_json` 的 `preserve_order`/`raw_value` 等特性带入 core/CLI。
- **实测收益**（最终配置；非 GUI 三二进制为同一 target 从当前 master 干净重建基线，GUI 对比现有共享构建；基线差异见 §2）：
  - `dotterm-core.exe`：17,794,048 → **14,277,632** 字节（**-19.8%**）
  - `bin/dotterm.exe`：12,369,920 → **10,514,944** 字节（**-15.0%**）
  - ~~`dotterm-mcp-server.exe`~~（已移除）：12,382,720 → 9,746,432 字节（**-21.3%**，历史参考）
  - `dotterm-gui.exe`：现有共享构建 20,511,232 → **17,529,344** 字节（**-14.5%**；基线未干净重建，见 §2 说明）
  - 安装布局三二进制（core + cli + gui）合计：51,608,064 → **42,321,920** 字节（**-18.0%**，基线取共享 target 现有三二进制）。
  - `dotterm-core.exe` 内嵌 MCP Streamable HTTP 后新基线（2026-12-25，分支 `feat/embed-mcp-http`）：**14,277,632 → 19,473,920** 字节（**+5,196,288 / +36.4%**）；原因是 Core 复用 `dotterm-mcp-server` 库而引入 `rmcp` + `axum`/`hyper`/`tower`/`schemars` HTTP 栈（`scripts/e2e` 实测可选内嵌功能，默认 `auto_start: false` 不监听）。测量命令：`CARGO_TARGET_DIR=<isolated> cargo build --release -p dotterm-core`（同一 `codegen-units=1` + `lto="fat"` 配置；基线取本文件 §1 的 master 8275b9a 干净重建值）。
- **不保留**：
  - `strip = "symbols"`：MSVC 下对 exe 体积无可见收益（约 0–1 KB，PDB 与 COFF 符号独立），不保留（非 Windows 发布包如需可单独开启）。
  - `lto = "thin"`：在 `opt-level = 3` 下反而比仅 `codegen-units = 1` 更大（thin 注入额外内联体积），不推荐。
  - `opt-level = "s"` / `"z"`：体积收益巨大（三二进制合计再降 ~25–30 个百分点），但会作用于 GUI/终端热路径且本轮未做 GUI/吞吐/输入延迟基准，**不建议默认启用**；保留为后续性能门槛通过后的可选项。
  - `panic = "abort"`：体积收益巨大（再降 ~30%），但 `crates/secrets/src/lib.rs::guarded` 依赖 `catch_unwind` 隔离 keychain 后端 panic；启用后此类 panic 会直接终止 Core/MCP 进程，且 tokio/GUI 的 panic 隔离也失效；profile 的 `panic` 不能按 package 覆盖，故**不采纳**。
- **构建耗时**：非 GUI 全量干净构建基线 262 s → `codegen-units = 1` 279 s → `fat + cgu = 1` 412 s（+57%）；含 GUI 的 `--workspace` 全量重建（最终配置）9m59s。包体积与发布频率权衡下可接受；若更看重构建速度可回退到仅 `codegen-units = 1`（仍保留约 -13%～-21% 收益）。

## 2. 基线与环境

- 环境：Windows 11 26200 x64，rustc 1.98.1 (48a229cea 2026-09-01)，`x86_64-pc-windows-msvc`，12 逻辑处理器，31.8 GiB 内存。
- 工具可用性：本机未安装 `cargo-bloat`、`twiggy`、`llvm-objdump`/`objdump`/`strings`（未联网安装）。分析手段：
  - `cargo tree`（依赖/feature/重复版本）；
  - PowerShell 解析 PE section 表（`.text`/`.rdata`/`.data`/`.pdata`/`.reloc`）；
  - Rust sysroot 自带 `rust-objcopy --strip-all` 做无重建 strip 对照；
  - 通过 `--config 'profile.release.<key>=...'` 在不改源码情况下做矩阵实验。
- 实验 target：为不覆盖/不干扰其他并行 Agent 正在使用的共享 target（`D:/Workplace/Codes/.cargo-target`），实验使用独立 `CARGO_TARGET_DIR=D:/Workplace/Codes/.cargo-target-wt3-size`（结束后已删除）；`.cargo/config.toml` 未改动。
- **基线差异说明**：
  - 共享 target/release 原有产物：`dotterm-core.exe` 18,020,864；`dotterm.exe` 13,075,968；`dotterm-mcp-server.exe` 13,041,152；`dotterm-gui.exe` 20,511,232（由 `D:\Workplace\Codes\terminal` 下的构建产生，core/cli/mcp 时间 20:11，早于最新提交且与当前 master 干净重建结果不一致，原因无法追溯）。
  - 本报告体积对比以**同一 target、同一命令、当前 master 干净重建**为基线（下表 `baseline`）；共享旧产物仅用于安装包总量的参考对照。
  - 共享 `target/release` 体积基线：2,314,398,250 字节（约 2.16 GiB，`release/deps` 约 2.0 GB、`build` 约 118 MB）；`target` 总约 4.8 GB。体积由依赖 rlib/build 缓存主导，profile 改动主要改变最终二进制与 PDB，不改变量级。

## 3. 实验矩阵（非 GUI 三二进制，独立 target 全量重建）

说明：除 `strip only` 外，矩阵各行的 `--config` 均显式带 `strip="symbols"`（后证明其收益≈0）；时间包含因 profile 变化触发的依赖全量重编（12 核并行，存在其他 Agent 负载波动）。百分比相对干净 `baseline`。

| 配置 | 构建耗时 | `dotterm-core.exe` | `dotterm.exe` | `dotterm-mcp-server.exe` | 三者合计 | 相对基线 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **baseline**（默认 release：opt3, cgu16, lto off, strip none） | 262 s | 17,794,048 | 12,369,920 | 12,382,720 | 42,546,688 | — |
| `strip="symbols"` only（空 target 首次构建） | ~225 s | 17,796,608 | 12,369,920 | 12,383,744 | 42,550,272 | +0.01% |
| `codegen-units=1` + strip | 279 s | 14,898,176 | 10,754,560 | 9,835,008 | 35,487,744 | **-16.59%** |
| `lto="thin"` + cgu16 + strip | 274 s | 17,848,320 | 12,491,264 | 12,682,752 | 43,022,336 | +1.12% |
| `lto="thin"` + cgu1 + strip | 320 s | 15,077,888 | 11,092,480 | 10,188,800 | 36,359,168 | -14.54% |
| `lto="fat"` + cgu1 + strip | 412 s | 14,278,144 | 10,514,944 | 9,747,456 | 34,540,544 | **-18.82%** |
| `thin` + cgu1 + strip + `opt-level="s"` | 276 s | 10,462,208 | 8,051,200 | 6,339,072 | 24,852,480 | -41.59% |
| `thin` + cgu1 + strip + `opt-level="z"` | 198 s | 9,669,120 | 7,408,640 | 5,983,744 | 23,061,504 | -45.80% |
| `thin` + cgu1 + strip + `panic="abort"` | 367 s | 10,517,504 | 7,741,952 | 6,744,064 | 25,003,520 | -41.23% |

PDB（不随安装包分发）随 cgu1/fat 明显缩小：baseline core PDB 7,761,920 → cgu1 4,354,048 → fat+cgu1 2,887,680；cli 6,180,864 → 3,280,896 → 2,297,856。`strip` 对 exe 的影响为 0 级（矩阵 `fat+cgu1+strip` 与最终无 strip 同包集构建对比：core 14,278,144 vs 14,277,632、cli 10,514,944 vs 10,514,944、mcp 9,747,456 vs 9,746,432，差异为链接/路径级噪声）；`rust-objcopy --strip-all` 对现有 release exe 也无变化。

## 4. 关键发现

### 4.1 `codegen-units = 1` 是最大安全收益点

- 单 codegen unit 让 crate 内 LLVM 做更充分的跨 CGU 优化与去重，`.text`/`.rdata`/`.pdata` 均显著下降（例：core `.text` 12.95 MB → 11.02 MB），构建只慢约 17 s（262 s → 279 s）。
- 与 `lto="thin"` 叠加反而比单独 cgu1 大（`thin+cgu1` = 36,359,168 vs `cgu1 only` = 35,487,744）：`opt-level=3` 下 LTO 带来额外内联/代码膨胀；`thin+cgu16` 也比 baseline 更大（+1.12%），因此**不选 thin**。
- `lto="fat"` + cgu1 进一步减少 ~0.95 MB（-2.9% 于三者合计），core 减 620 KB、cli 减 240 KB、mcp 减 88 KB；代价是构建 412 s（较 baseline +150 s，+57%）。它不劣化运行时（LTO 通常更快），且是 release 专用配置，最终采纳。

### 4.2 `opt-level = "s"` / `"z"` 不默认启用

- 体积收益非常显著（`s` 使三二进制合计 -41.6%，`z` -45.8%，且 `z` 编译还更快），但 `[profile.release]` 的 `opt-level` 会同时作用于 `dotterm-gui` 与 GPUI/wgpu 依赖及终端解析/渲染热路径。
- 本轮未做 GUI 帧率/输入延迟与 Core 高吞吐基准（桌面被另一 Agent 独占，且 GUI 实机 e2e 不在本任务范围）；在没有实测性能数据前启用会违反“不要用明显拖慢输入/渲染且未评估的选项”。建议若未来需要更极端体积，先做：
  1. 使用 `[profile.release] opt-level = "s"` + 对 GUI 热路径（`gpui-pre*`、`gpui-kit`、`wgpu*`、`naga`、`dotterm-gui`、`dotterm-terminal-render` 等）做 package 覆盖保 `opt-level = 3`（注意 Cargo 的 `package` 覆盖**不能**指定 `panic`/`lto`/`rpath`），或只为非 GUI crate 设定；
  2. 通过 `scripts/perf/run-perf.sh`（本地 Shell 启动/关闭）、`scripts/perf/run-input-latency.sh`、真实 GUI 渲染/100k 行吞吐基准对比后再拍板。
- 数据已保留在 §3；若用户接受性能代价，`opt-level="s"`/`"z"` 是后续最大的体积杠杆。

### 4.3 `panic = "abort"` 不采纳（功能安全性）

- 收益：在 `thin+cgu1` 基础上再减约 30%（core 15.08→10.52 MB，cli 11.09→7.74 MB，mcp 10.19→6.74 MB）。
- 风险/阻塞点：
  - `crates/secrets/src/lib.rs::guarded()` 明确用 `std::panic::catch_unwind` 捕获 keychain 后端 panic，转为 `SecretsError::Keychain`，避免一次异常杀死序列化 worker/进程；`panic="abort"` 会让这类 panic 直接终止 Core（丢失全部会话与 GUI 连接）或导致 MCP HTTP 鉴权进程崩溃。
  - tokio task / GUI 线程的 panic 隔离也全部失效（任何一处 panic = 全进程退出）。
  - Cargo 的 `package` 覆盖不支持 `panic`（只能对整个 profile 生效），无法只给 CLI/MCP 启用而把 Core/GUI 留下 unwind。
  - 因此除非产品明确接受“任何 panic 即 daemon abort”的策略并移除/改写 `guarded()`，否则不启用；如需极端体积可作为后续安全评审项。

### 4.4 `strip = "symbols"` 结论

- MSVC 产物的可执行文件本身无 COFF 符号表（调试信息在独立 `.pdb`），`rust-objcopy --strip-all` 后字节数完全一致；`strip="symbols"` 仅使 PDB 略小（~0.1–0.3 MB，且 PDB 不随包分发）、exe 差异在 ±2 KB 噪声内。
- 未保留在最终配置中；若未来发布 Linux/macOS 二进制，建议在打包流程单独评估 `strip="symbols"`（Unix ELF/Mach-O 收益通常明显），同时保留独立的 debug symbols 包以便回溯。

### 4.5 依赖 feature 与重复依赖审查

- **Cargo workspace feature 统一（重要发现）**：`cargo build --release --workspace` 或 `cargo build --release -p dotterm-cli -p dotterm-core -p dotterm-gui` 会把 GUI 依赖树里的特性统一到共享依赖上。`gpui-pre` 启用了 `serde_json` 的 `preserve_order` + `raw_value`（以及 `indexmap`），`gpui` 等还带来额外 `windows-sys`/`chrono` feature；因此同一配置下：
  - `-p core -p cli -p mcp`（不含 GUI）构建：14,277,632 / 10,514,944 / 9,746,432；
  - `--workspace`（含 GUI）构建：14,420,480 / 10,974,208 / 10,191,872（core +143 KB、cli +459 KB、mcp +445 KB）。
  - 处理：`scripts/packaging/package-windows.sh` 的 release 分支改为先构建 `dotterm-cli + dotterm-core`，再单独构建 `dotterm-gui`；GUI 单独构建体积 17,529,344（与合建 17,529,856 基本一致），且不影响 core/cli 的 `profile.changed`/IPC 行为。代价是少数共享依赖（serde_json/indexmap 等）需编两套 feature，但发布包体积更小。
  - 说明：`dotterm-mcp-server.exe` 当前不进入安装包（docs/10 仅三二进制；`dotterm mcp` 由 CLI 内嵌 mcp-server 库提供）；若未来随包分发，也应按非 GUI 集合构建以免被 feature 统一放大。
- **`tokio` `full`**：tokio 1.55 的 `full = fs, io-util, io-std, macros, net, process, rt, rt-multi-thread, signal, sync, time`（不含 parking_lot）。全仓检索 `tokio::fs` 无使用；`fs` 是唯一未被业务代码及其他依赖请求的 feature（其余 `net/process/signal/io-util/macros/rt-multi-thread/sync/time` 均被实际使用或被 rmcp 等请求）。移除 `fs` 预期只减少少量 tokio 适配代码（远小于 cgu/LTO 量级），且 workspace 依赖被所有 crate 共享、单独拆需调整多个 Cargo.toml；本轮未改，记录为可忽略的小项。
- **`rmcp`**：normal 依赖已使用最小 feature（`base64`、`macros`、`server`、`transport-io`、`transport-streamable-http-server`）；`client`/`reqwest`/`tower` 等仅在 dev-dependencies（不进入发布二进制）。
- **`axum`**：已 `default-features = false` + `http1` + `tokio`，无额外收窄空间。
- **`clap`**：default features 含 `color`/`suggestions`；关闭可省少量代码但会改变错误提示（建议/颜色），收益很小，未改。
- **`keyring`**：`sync-secret-service`/`vendored` 等 feature 由 target 条件编译门控，Windows 仅生效 `windows-native`；保留多平台声明不增加 Windows 体积。
- **`gpui`/`gpui-kit`/`rust-i18n`**：`gpui-kit` 已 `default-features = false`；GPUI 0.3.12 的 `resvg/usvg/tiny-skia` 等由上游固定特性（`runtime_shaders`、`wayland/x11` 在 Windows 下不生效）决定；`rust-i18n` 仅 GUI 使用且嵌入 locale 约 28 KB，可忽略。
- **重复依赖**：`cargo tree -e normal -d` 显示 477 个唯一版本，重复项包括 `base64` 0.21/0.22/0.23、`windows-sys` 0.52/0.59/0.60/0.61/0.101、`bitflags` 1/2、`sha2`/`digest`/`thiserror` 等，多由上游锁定版本带入；升级/替换会触及 AGENTS 禁止随意升级的钉版本依赖，收益为几十 KB 级，不做。
- **UPX/壳压缩**：未采用；会引入杀毒误报、启动解压开销与签名/分发问题，不建议。

## 5. 最终配置与打包改动

- 根 `Cargo.toml`：

```toml
[profile.release]
codegen-units = 1
lto = "fat"
```

- `scripts/packaging/package-windows.sh`（仅 release 分支）：
  - `cargo build --release -p dotterm-cli -p dotterm-core`
  - `cargo build --release -p dotterm-gui`
  - 避免 feature 统一（见 §4.5）；`--debug` 分支保持原命令。
- 未提交任何 `target/` 产物；实验用 target 已清理。

## 6. 验证结果（最终产物）

配置提交后，在独立 target 重新构建最终配置并测试（`--workspace` 全量构建 9m59s，含 GPUI 依赖编译与 fat LTO；随后按打包拆分命令重建非 GUI 子集 3m52s、GUI 单独 5m32s 得到最终分构建产物，字节数见 §1）：

- 体积：core 14,277,632 / cli 10,514,944 / mcp 9,746,432 / gui 17,529,344 字节。
- `--help`：`dotterm-core --help`、`dotterm --help`、`dotterm-mcp-server --help` 退出码均为 0（`dotterm-mcp-server --version` 输出 `dotterm-mcp-server 0.1.0`）。
  - 已知既有缺口（非本次引入，基线产物同样如此）：`dotterm-core` 与 `dotterm` 的 clap 命令未启用 `version`，`--version` 返回 `unexpected argument '--version'`；版本请用 `dotterm core status` / `--help`。本任务未修改 CLI/Core 行为。
- 隔离 Core + 真实 PTY（最终 release 二进制）：
  - `dotterm core status`、`profile list`、`session open local-smoke`、`session input`/`wait`（匹配 `SMOKE_OK`）/`snapshot`/`close` 全部成功（JSON 结果正确）。
  - `dotterm-mcp-server` stdio：真实 `initialize` → `tools/list` → `tools/call terminal_status` 成功，唯一工具名 16 个（与文档/单测一致）；`dotterm mcp` 同样返回 16 个工具。
  - Core 不存在时 `dotterm-mcp-server --profile local-smoke` 返回 `{"code":"core_unavailable",...}` 且不拉起 Core。
  - `BIN_DIR=<最终 release 目录> bash scripts/e2e/run-core-e2e.sh`：**ALL E2E CHECKS PASSED (244 assertions)**。
- `bash -n scripts/packaging/package-windows.sh` 通过。未运行完整打包脚本（其 `TARGET_DIR="$ROOT/target/$PROFILE"` 与本机外部 `target-dir` 配置不一致，且为了避免向仓库内写入大型 target；两个 cargo 构建命令已分别实跑验证）。
- GUI：仅完成 release 构建与体积测量；**未做 GUI 实机启动/e2e**（桌面由另一并行 Agent 独占，按任务边界不运行）。实机验证需由主智能体在合并后执行 `scripts/e2e/run-gui-e2e.ps1` 或 GUI 冒烟。
- 非 GUI 单测：`cargo test --workspace --exclude dotterm-gui` 退出码 0（1m3s，日志末尾 doc-tests 通过；源码未改，profile 仅影响 release 构建）。
- 验证时间与环境：2026-12-25 21:50–22:04（本机同时有另一并行 Agent 的 GUI/Core 进程，性能绝对值仅供参考；功能断言均通过）。

## 7. 限制与后续待办

- 未测 Linux/macOS 的 release 体积与构建时间；`strip` 在非 Windows 的收益需另行评估。
- GUI 的 `fat LTO` 干净构建耗时未单独记录（包含在 `--workspace` 全量 9m59s 与 GUI 单独 5m32s 中，但后者复用了部分缓存）；如 CI 构建时间敏感，可评估改用仅 `codegen-units = 1`（412s→279s 差值来自非 GUI）。
- 未做 `opt-level="s"/"z"` 的运行时性能基准（GUI 帧时间、终端吞吐、输入延迟），故不默认启用；需要时按 §4.2 做 benchmark 后再决定。
- 未实施 `tokio` `fs` feature 收窄、`clap` feature 微调与重复依赖升级（收益小/风险或成本不划算）。
- 共享 target 中旧的 release 产物未被覆盖（其他 Agent 进程占用）；合并后由主智能体按新配置重新构建。
- `dotterm-core` / `dotterm --version` 缺失为既有问题，建议后续补充（需同步测试与文档）。
