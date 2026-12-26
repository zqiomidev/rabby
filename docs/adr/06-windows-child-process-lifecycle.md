---
id: 06-windows-child-process-lifecycle
title: "Windows 子进程生命周期"
summary: "使用 Job Object 管理 Windows PTY/WSL 子进程生命周期"
type: adr
status: accepted
updated: 2026-12-26
related: [02-architecture, 05-terminal-adapters]
---

# Windows 子进程生命周期

## 1. 背景

Core 托管 Shell/ConPTY/WSL 等子进程。Core 被强杀或异常退出时，Windows 不会自动回收子进程树，容易残留 `cmd.exe`/`wsl.exe` 等孤儿进程。

## 2. 决策

1. 每个 PTY 子进程（本地 Shell、`wsl.exe`）启动后立即加入匿名 Job Object，并设置 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`。Core 崩溃或被强杀时，OS 关闭最后一个 Job 句柄并终止全部成员进程及后代。
2. `TerminalIo::close()` 必须幂等：关闭写端 → `ChildKiller::kill()` → `TerminateJobObject` → 释放 Job 句柄；`Drop` 同样触发 Job 关闭。
3. 优雅退出：Core 收到 Ctrl+C/Ctrl+Break/Ctrl+Close/关闭信号或 SIGTERM 后广播 `core.shutdown`，在短窗口后 `close_all` 关闭会话（持久化快照先落盘）再退出。
4. WSL：`wsl.exe` 在 ConPTY 内运行，`WslAdapter` 复用同一 Job Object 方案；关闭 ConPTY/终止 `wsl.exe` 后由 WSL 侧收到挂断并退出 Linux 子进程，同时预检发行版减少启动即失败的会话。
5. Unix 侧使用进程组与 SIGHUP 同等清理（对应实现保持幂等）。

## 3. 后果

- Core 无需依赖正常退出即可避免 Windows 孤儿进程；代价是每个会话持有一个 Job 句柄。
- Linux 内部进程的最终回收依赖 ConPTY/`wsl.exe` 关闭时的挂断语义，测试需同时断言 Windows 进程与 WSL 内 pid 消失。

## 4. 验证

- `scripts/runtime/run-windows-lifecycle.sh`：强杀 Core 后无残留 `cmd.exe/ping.exe/wsl.exe`；Ctrl+Break 优雅退出；`runtime-state.json` 正确。
- `scripts/runtime/run-wsl-e2e.sh`：WSL 会话 close 后无残留 `wsl.exe` 与 WSL 内 bash 进程。
- `adapter-pty`/`adapter-wsl` 单测覆盖 Job Object `close()` 与 `Drop` 清理。
