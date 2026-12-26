---
id: 11-real-device-test-matrix
title: "真实设备与真实服务器测试矩阵（限制说明）"
summary: "真实设备与真实服务器测试矩阵的分档记录与限制说明"
type: adr
status: accepted
status_note: "持续更新"
updated: 2026-12-26
related: [05-terminal-adapters]
---

# 真实设备与真实服务器测试矩阵（限制说明）

## 1. 背景

验收要求“不伪造测试结果”。部分适配器依赖真实硬件/受限环境，必须在文档中明确哪些已实测、哪些受限、哪些未验证，避免把单测/夹具测试当作真机验证。

## 2. 决策

1. 测试结果按“已实测 / 部分实测 / 未实测（受限）”三档记录，未实测项不得写成通过；CI 与本地脚本只运行环境可用的部分，真实设备验证以报告与脚本输出为准。

当前测试矩阵：

| 适配器 | 已实测（真实环境） | 部分/夹具实测 | 未实测（受限原因） |
| --- | --- | --- | --- |
| Local PTY | Windows ConPTY（`cmd.exe`/Git Bash，Job Object 强杀与优雅退出） | 单测覆盖 Shell preset、cwd、env 白名单 | macOS/Linux 实机 Shell 交互未在本次环境验证 |
| WSL | Windows 11 + WSL2 Ubuntu-24.04：真实 `dotterm-core.exe`+`dotterm.exe` 打开、输入/uname/pwd/env、resize、关闭且无残留 `wsl.exe`/bash（`scripts/runtime/run-wsl-e2e.sh`） | adapter-wsl 单测覆盖参数/注入校验/解码 | 默认发行版/默认用户的多样化组合、WSL1 未验证（当前保证 Windows 11 + WSL2） |
| SSH | WSL Ubuntu OpenSSH sshd：private_key、password（keyring）、加密私钥+passphrase、`accept-new`/`strict`、host key mismatch 拒绝、ProxyJump/端口转发/重连脚本（见 PROGRESS）；10 会话并发压测 | in-process server 集成测试（keyboard-interactive 多轮、证书、hashed/revoked known_hosts fixture） | Windows agent/Pageant 实机（环境受限）、真实 TTY 交互、真实多因子 OTP 设备、真实公网服务器未测 |
| Telnet | WSL `inetutils-telnetd` 真实登录与交互 | 本地 mock server：协商/NAWS/TTYPE/半关闭/重连/恶意包不 panic | 老旧交换机/真实网络设备兼容矩阵未验证（无硬件） |
| Serial | 无 | 单测：配置校验、缺失设备错误码（`serial_config_error`/`serial_open_failed`） | 真实串口硬件、USB 拔出、真实设备波特率/流控未验证（无硬件） |

## 3. 后果

- `docs/PROGRESS.md` 中 Serial 真机、Telnet 真实设备矩阵保持未勾选，直到有硬件/设备环境验证。
- 任何新增“已实测”项需附脚本或可复现命令与输出摘要（如 `scripts/perf/README.md`）。

## 4. 验证

- WSL：`cargo build -p dotterm-core -p dotterm-cli && bash scripts/runtime/run-wsl-e2e.sh`
- Windows 生命周期：`bash scripts/runtime/run-windows-lifecycle.sh`
- SSH 重连/压测：`bash scripts/runtime/run-ssh-reconnect.sh` / `run-ssh-stress.sh`
- 性能：`bash scripts/perf/run-perf.sh`
