---
id: 0005-ssh-known-hosts-and-auth
title: "SSH known_hosts 与认证策略"
summary: "SSH 主机密钥校验、认证方式、ProxyJump 与转发策略"
type: adr
status: accepted
updated: 2026-12-26
related: [05-terminal-adapters, 03-profile-spec]
---

# ADR-0005：SSH known_hosts 与认证策略


## 背景

SSH 适配器需兼容 OpenSSH 生态并防止中间人攻击；认证凭据不能明文落盘。Windows Pageant、2FA、ProxyJump 与端口转发在实际环境中差异较大。

## 决策

1. 实现：`russh`（纯 Rust/Tokio）作为正式 SSH 后端；系统 `ssh` 仅允许作为显式可选早期后备，不作唯一方案。
2. 认证：`agent`（含 Pageant）/`private_key`（加密私钥 passphrase 来自 `secret://`）/`password`（`secret://`）/`keyboard-interactive`（多轮挑战由客户端响应）。Profile 中只允许 `secret://` 引用，拒绝明文密码。
3. known_hosts：默认 `strict`；支持 `accept-new`（首次记录、变更拒绝）与 `ask`（返回 `ssh_host_key_confirmation_required` 携带指纹详情，由 CLI/GUI 交互确认后安全追加）；禁止 `insecure` 与静默接受密钥变更；不匹配/被撤销/被拒绝的证书分别返回独立错误码。
4. 复用独立校验层支持 hashed、`@cert-authority`、revoked 语义；`ask` 的非交互调用绝不自动接受。
5. 传输重连按 `runtime.reconnect` 指数退避；ProxyJump 经 `channel.into_stream()`，端口转发 Local/Remote/SOCKS5 随会话关闭释放。

## 后果

- 安全默认严格，首次连接需用户确认或显式 `accept-new`。
- 未在实机验证的项（Windows agent、真实 TTY 交互、多因子 OTP、hashed/revoked/cert-authority 真实夹具）必须列为待验证，不伪造结果（见 ADR-0011）。

## 验证

- `cargo test -p dotterm-adapter-ssh -p dotterm-core`（known_hosts 校验、认证错误、ProxyJump、转发、重连、ask 结构化错误）。
- 真实 WSL OpenSSH sshd 联调（`scripts/runtime/run-ssh-reconnect.sh`、`run-ssh-stress.sh`）。
