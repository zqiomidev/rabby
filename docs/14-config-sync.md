---
id: 14-config-sync
title: "配置同步（文件夹与 WebDAV）"
summary: "用户 Profile YAML 的文件夹/WebDAV 双向同步：global.sync 配置、三方清单、冲突、密钥与 Core/GUI 契约"
type: spec
status: current
order: 14
updated: 2026-12-29
tags: [config, sync, webdav]
related: [02-architecture, 03-profile-spec, 04-config-system, 12-ui-design]
---

# 配置同步（文件夹与 WebDAV）

## 1. 范围与目标

配置同步由 **Core** 独占执行（`crates/config-sync` 引擎 + `apps/core/src/sync.rs` 生命周期管理），把用户 Profile 目录中的 **YAML 配置文件** 双向同步到用户自选的存储位置；GUI 只通过 Core IPC 读写 `global.sync`、查询状态、触发同步和保存 WebDAV 密码。

- 同步对象：用户 Profile 目录直属的 `*.yaml` / `*.yml` 普通文件（含 `global.yaml`、终端/主题等用户 Profile；GUI/Core `profile.create` 均写入该目录直属文件）。不递归子目录（手工放在子目录中的 Profile 不在同步范围），忽略符号链接、隐藏文件、非 YAML 文件与 `.rabby-sync-manifest.json` 之外的其他文件。
- 不进入同步：内置/自动检测 Profile（不落盘）、会话日志、插件、运行状态（`state/`）、同步清单本身不参与内容同步、任何明文秘密。
- 支持两种传输：**本地文件夹**（`mode: folder`，如 OneDrive / 坚果云 / Dropbox 本地目录）与 **WebDAV**（`mode: webdav`，HTTP(S) + Basic Auth）。
- 同步是全量双向的三方比较（本地当前 / 远端当前 / 上次同步清单哈希），不是覆盖式单向备份。
- 冲突不覆盖任一方：双方都修改同一文件时记录冲突并保留双方内容，等待用户手动解决后再次同步。
- 单文件上限 1 MiB（与 Profile 限制一致）；远端清单上限 256 KiB。

## 2. 配置模型（`global.sync`）

`sync` 仅允许出现在 `kind: global` Profile（`global.yaml`），字段定义与校验见 [03-profile-spec.md](03-profile-spec.md) §5；未知字段、非 global 文档中的 `sync` 均被拒绝。

```yaml
sync:
  enabled: true
  mode: folder              # folder（默认）| webdav
  auto_sync: true           # 默认 true；仅 enabled 时参与自动同步
  folder: D:/Sync/Rabby     # mode: folder 必填（启用时）
  webdav:                   # mode: webdav 时使用
    url: https://dav.example.com/rabby   # 仅 http/https，禁止内嵌用户名/密码、query、fragment
    username: alice         # 可选；填写后必须已保存 keychain 密码
    remote_path: devices/pc1  # 可选相对目录，禁止绝对路径、`..`、`.`、反斜杠与控制字符
    password_secret: secret://sync/webdav/password  # 可选；缺省使用固定默认引用
```

- `mode`：`folder`（本地同步文件夹）或 `webdav`。
- `auto_sync`：Core 检测到用户 Profile 变更后是否自动触发同步；手动同步不受该开关影响。
- `folder`：本地同步目录路径；`~` 展开为用户主目录。必须是已存在目录，且不能与用户 Profile 目录相同、为其子目录或其父目录（`sync_folder_invalid`）。
- `webdav.url`：WebDAV 根集合 URL；校验失败返回 `sync_invalid_config`。不得在 URL 中写 `user:password@host`（凭据只走 `username` + keychain）。
- `webdav.username`：WebDAV 用户名。为空时按匿名请求发送；非空时必须能从 keychain 解析到密码，否则 `sync_password_missing`。
- `webdav.remote_path`：WebDAV 根地址下的相对子目录（可空）；Core 按需用 `MKCOL` 创建目录链。
- `webdav.password_secret`：可选的 `secret://<namespace>/<id>/<field>` 引用；缺省使用 `SYNC_WEBDAV_PASSWORD_SECRET = secret://sync/webdav/password`。**明文密码被 Profile 校验与同步引擎共同拒绝**，且永不写入 `global.yaml`。
- 校验诊断码：`profile.semantic.sync_kind`、`sync_folder_invalid`、`sync_folder_required`、`sync_webdav_required`、`sync_webdav_url`、`sync_webdav_remote_path`、`sync_webdav_password_secret`。错误/诊断只报告字段指针，不回显字段值。
- 同步配置本身位于 `global.yaml` 并随其同步；若多台设备使用不同的本机 `folder` 路径，请在每台设备确认路径有效，或改用 WebDAV。

## 3. 传输后端

### 3.1 文件夹（`mode: folder`）

- 路径先规范化为绝对路径并 canonicalize；目录不存在/不可访问返回 `sync_folder_missing`。
- 读写直接作用于用户选择的目录；清单文件 `.rabby-sync-manifest.json` 存放在同一目录。
- 所有写入（本地 Profile 与远端文件）使用同目录临时文件 + `fsync` + `rename` 原子替换；删除不存在文件视为成功（幂等）。
- 文件名必须是通过 `is_sync_file_name` 校验的直属 YAML 文件名（不含路径分隔符、`..`、隐藏前缀、非 `.yaml`/`.yml`）。

### 3.2 WebDAV（`mode: webdav`）

- 协议操作：`PROPFIND Depth: 1` 列目录、`GET` 下载、`PUT` 上传、`DELETE` 删除、`MKCOL` 创建远端目录链。请求 30s 超时、连接 10s 超时、最多 5 次重定向。
- Basic Auth 仅在内存中使用；密码不进入 URL、错误信息或日志。`401`/`403` 映射为 `sync_auth_failed`（只含 HTTP 状态码）。
- 响应体大小受限（列目录 2 MiB，单文件按 1 MiB / 清单 256 KiB）；XML `href` 支持命名空间、实体与百分号解码，只接受直属同步文件名。
- URL、`remote_path` 在建立后端前校验（含 `..` 遍历拒绝），无效配置不会发起网络请求。

## 4. 三方同步算法与冲突

远端（文件夹或 WebDAV）根目录维护清单 `.rabby-sync-manifest.json`：

```json
{
  "schema_version": 1,
  "files": {
    "global.yaml": "<sha256 hex>",
    "work.yaml": "<sha256 hex>"
  }
}
```

清单缺失视为空基线；清单 JSON 损坏、`schema_version` 不支持、文件名或哈希格式非法返回 `sync_manifest_invalid`，不修改任何文件。

每次同步对本地/远端文件并集逐个比较 `(本地哈希, 远端哈希, 基线哈希)`：

| 情况 | 动作 |
| --- | --- |
| 两侧相同 | 无操作；基线更新为当前哈希 |
| 仅本地存在且无基线 | 上传（新增） |
| 仅远端存在且无基线 | 下载（新增） |
| 本地 == 基线，远端变化/删除 | 下载或删除本地 |
| 远端 == 基线，本地变化/删除 | 上传或删除远端 |
| 两侧都变化且不同，或一方删除另一方修改 | **冲突**：两侧均不改动，保留原基线，记录 `SyncConflict { file, base_hash, local_hash, remote_hash }` |
| 两侧均不存在 | 从清单清除 |

- 冲突保持显式状态：每次运行都会继续报告，直到用户把两侧改成相同内容（或被删除）后再同步；解决后基线更新，冲突清除。
- 冲突只包含文件名与哈希，不含文件内容。
- 同步结束仅在清单变化（或首次写入非空清单）时写回清单。
- 先读取并校验本地全部文件与远端全部文件（含明文秘密扫描）再执行任何写操作；任一校验失败则整次同步中止。

## 5. 秘密保护

同步目录/WebDAV/清单均视为**离机存储**，秘密不得离开本机：

- 同步前扫描文件中的敏感键（`password`、`passwd`、`passphrase`、`pwd`、`secret`、`token`、`api_key`、`*_secret`、`*_password`、`*_token`、`*_api_key` 等，递归映射/序列）：非空值必须是合法 `secret://<namespace>/<id>/<field>` 引用，否则整次同步失败并返回 `sync_plaintext_secret`。例如 MCP HTTP `token_secret` 若在 `global.yaml` 中保存的是生成的高熵 base64 明文（MCP 页面允许），需改为 `secret://` 引用后才能同步 `global.yaml`。
- 本地或远端任一文件含明文秘密都会阻止同步（远端错误仅报告远端文件名与指针，不下载该文件）；错误消息只含文件名与 YAML 指针，绝不回显值。
- 无法解析的 YAML 返回 `sync_file_invalid`（无法确认是否含明文秘密时不冒险同步）。
- WebDAV 密码只通过 `sync.setPassword` 写入 OS 钥匙串（keyring 服务名 `rabby`，账户名来自 `secret://` 引用）；不写入 `global.yaml`、同步文件、状态文件、响应、事件或日志。
- 协议层 `SecretInput` 序列化为普通字符串但 `Debug` 恒为 `<redacted>`，避免请求调试输出泄露密码。
- `<state-dir>/sync-status.json` 只持久化阶段、计数、冲突文件哈希、错误码/消息与 `password_configured` 布尔值，不保存密码或秘密值。

## 6. Core 生命周期、RPC 与事件

Core 启动时创建 `SyncManager`（Data/State 目录来自 `rabby-paths`），并将其注入 `CoreState`。同步运行串行化（`tokio::sync::Mutex`），一次只允许一个同步任务。

### 6.1 RPC 与事件

| 请求/事件 | 说明 |
| --- | --- |
| `sync.status` → `Response::SyncStatus` | 只读状态快照：`enabled/mode/auto_sync`（来自 `global.sync`）、`phase`（`disabled`/`idle`/`syncing`/`ok`/`conflict`/`error`）、`last_sync_unix_secs`、`uploaded/downloaded/deleted_local/deleted_remote`、`conflicts`、`error_code/error_message`、`password_configured`（仅布尔） |
| `sync.run` → `Response::SyncStatus` | 立即执行一次双向同步；成功/冲突/失败均更新状态并通过 `Event::SyncStatus` 广播；若有文件变更则重载 ProfileStore 并广播 `ProfileChanged`/`ProfileDiagnostics`，`global` 变更时重载 MCP HTTP/插件/会话日志等全局子系统 |
| `sync.setPassword { password }` | 将 WebDAV 密码写入 OS 钥匙串；空密码返回 `sync_password_invalid`；不返回、不记录密码；成功后更新 `password_configured` 并广播状态 |
| `Event::SyncStatus(SyncStatus)` (`syncStatus`) | 状态变化广播：运行开始 `syncing`，结束 `ok`/`conflict`/`error`；不含任何秘密 |

- 连接能力：`system.hello` 能力列表包含 `sync.config`。插件连接调用上述任意同步请求均被硬拒绝（`permission_denied`，operation `sync.config`）。
- 审计操作名：`sync.status`、`sync.run`、`sync.setPassword`（静态名称，不含请求载荷）。

### 6.2 自动同步

- 触发点：Profile watcher 检测到变更、`profile.save`、`profile.create`、`profile.import`、`profile.delete` 成功后调用 `schedule_auto_sync`。
- 条件：`sync.enabled && sync.auto_sync`；未配置/关闭/解析失败时静默跳过。
- 防抖与冷却：每次调度延迟约 300ms 合并变更；运行中通过 `try_lock` 跳过并发触发；每次运行结束后 1 秒内跳过自动触发（防止下载文件回写导致循环）。手动 `sync.run` 不受冷却限制。
- 启动时若配置满足条件也会调度一次自动同步。

### 6.3 状态持久化

- 状态写入 `<state-dir>/sync-status.json`（临时文件 + rename）；重启读取时清除陈旧的 `syncing` 阶段与上次错误，保留计数/时间/冲突；配置禁用时状态为 `disabled` 并清空冲突与错误。
- `global.yaml` 的 `sync` 段无法解析时：`sync.status` 返回 `phase: error`、`error_code: sync_invalid_config`；`sync.run` 返回同名错误且不触碰任何文件。

## 7. 错误码

| 错误码 | 含义 |
| --- | --- |
| `sync_disabled` | 同步未配置或 `enabled: false` |
| `sync_invalid_config` | `sync` 段非法（模式/URL/路径/未知字段/后端未初始化） |
| `sync_folder_missing` | 同步文件夹不存在、不是目录或不可读 |
| `sync_folder_invalid` | 同步文件夹与用户 Profile 目录相同/嵌套/互为父子 |
| `sync_file_invalid` | 文件名非法、非 UTF-8/YAML、超出大小上限 |
| `sync_io_error` | 本地文件读写/删除/Profile 目录不可访问 |
| `sync_manifest_invalid` | 远端清单 JSON/schema/条目非法 |
| `sync_plaintext_secret` | 文件含非 `secret://` 的明文秘密（本地或远端） |
| `sync_password_invalid` | `sync.setPassword` 提交空密码 |
| `sync_password_missing` | WebDAV 配置了用户名但 keychain 中无密码 |
| `sync_keychain_error` | keychain 读写失败（不回显密码） |
| `sync_network_error` | WebDAV 请求失败/超时/TLS/响应读取失败 |
| `sync_auth_failed` | WebDAV 认证失败（HTTP 401/403） |
| `sync_remote_not_found` | WebDAV 远端路径/目录不存在且无法创建 |
| `sync_remote_error` | 其他 WebDAV HTTP 状态或响应异常 |

## 8. GUI 设置页

设置 → **配置同步**（`SettingsPage::ConfigSync`）全部控件即时生效（无保存配置按钮），写入经 Core `profile.save` 对 `global.yaml` 注释保留 patch：

- 顶部总开关「启用配置同步」→ `sync.enabled`；启用前校验当前模式必填项（文件夹或 WebDAV URL），无效时就地报错且不写盘。
- 卡片「同步设置」：同步方式下拉（同步文件夹 / WebDAV）→ `sync.mode`；自动同步开关 → `sync.auto_sync`。
- 卡片「同步文件夹」：统一 `OpenFolderField` 路径控件（目录选择器）→ `sync.folder`。
- 卡片「WebDAV」：URL、用户名、远端路径输入框（防抖校验后精确 patch，非法值不落盘）。
- 卡片「WebDAV 密码」（`mode: webdav` 时单独一块）：同一行掩码只写输入框 +「保存」按钮（`settings-sync-password-save`，输入为空或保存中禁用），下方单行状态点（已配置/未配置，来自 `SyncStatus.password_configured`）与简短说明；经 `sync.setPassword` 写入 keychain，输入内容不进入 GUI 表单状态/YAML/提示，保存后清空。
- 卡片「同步状态」：立即同步按钮（`sync.run`，运行中禁用）、状态点与阶段文案、上次同步时间（UTC）、最近上传/下载/删除统计、错误码与错误信息（来自 Core 状态）。
- 卡片「冲突文件」（有冲突时显示）：逐文件显示冲突与提示、打开配置文件夹入口，提示用户手动使两侧一致后重新同步。
- 控件、图标、颜色与尺寸全部复用共享组件与主题令牌（`docs/12-ui-design.md`）。

## 9. 客户端范围与验证

- GUI：直接经 `IpcClient` 调用 `syncStatus` / `syncRun` / `syncSetPassword`；订阅 `Event::SyncStatus` 更新页面。
- CLI：当前未提供 `sync` 子命令（未扩展 `core-client` 同步操作；见 `docs/13-optimization-ledger.md`）。
- MCP Server：16 个工具不变，不提供同步工具；MCP 连接调用同步 RPC 非其操作范围。
- SDK：仅暴露 `Event::SyncStatus` 事件；不提供同步请求封装（管理面由 GUI 经 Core IPC 操作）。
- 验证：`crates/config-sync` 单元测试覆盖三方算法/秘密扫描/文件夹/WebDAV mock（本地进程内 mock server 测认证、远端目录、删除、冲突与错误）；`rabby-profile` 覆盖 schema 与校验；`rabby-core` 的 `sync` 模块测试覆盖状态持久化、冲突、秘密阻止、自动同步冷却与配置解析；`rabby-gui --lib` 覆盖同步表单解析/校验/注释保留 patch 与阶段映射。
