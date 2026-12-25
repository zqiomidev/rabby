# Hello Plugin（Dotterm 示例插件）

这是 `docs/15-plugin-sdk.md` §6.4「v1 精选插件能力面」的示例插件：独立外部进程、声明式 Manifest、最小权限、工具栏/动作与数据贡献。

## 目录结构

```text
hello-plugin/
  plugin.yaml                  # schema_version/api_version/id/name/version/runtime/permissions/contributes
  bin/hello-plugin.ps1         # Windows 入口（Host 通过 powershell.exe -File 启动）
  bin/hello-plugin.sh          # POSIX 入口（把 plugin.yaml 的 command 改为它）
  templates/hello-terminal.yaml# Profile 模板（纯数据贡献）
  assets/hello.svg             # 安全校验通过的 SVG 图标
```

## 本地验证

```bash
dotterm plugin validate examples/plugins/hello-plugin
```

## 安装与启用（Profile-first）

1. 把 `hello-plugin/` 复制到用户插件目录 `<数据根>/plugins/`（便携安装为 `<安装根>/data/plugins/`；开发/回退为用户数据目录，如 Windows `%LOCALAPPDATA%\dotterm\plugins`），或用 `dotterm-core --plugin-dir examples/plugins` 启动 Core。
2. 在用户 `global.yaml`（`<数据根>/profiles/global.yaml`）启用并显式授权（默认拒绝）：

   ```bash
   dotterm plugin enable com.dotterm.example.hello \
     --operation session.list \
     --operation session.read \
     --operation hooks.subscribe \
     --event session.opened \
     --event session.closed \
     --event session.state_changed
   ```

   等价 YAML（`dotterm plugin enable/disable` 会保留 `global.yaml` 原有注释与其他配置段）：

   ```yaml
   # ============================================================================
   # plugins：插件启用与显式授权（默认关闭、默认拒绝）
   # ============================================================================
   # 有效权限 = 插件 Manifest 声明 ∩ 此处显式授权；secret/keychain 等能力硬禁止。
   plugins:
     entries:
       com.dotterm.example.hello:
         # 是否启用该插件（默认 false）
         enabled: true
         # 授权的 Core 操作（按需最小化）
         operations: [session.list, session.read, hooks.subscribe]
         # 订阅的观察型 Hook 事件（按需最小化）
         events: [session.opened, session.closed, session.state_changed]
   ```

3. 查看状态与声明式贡献：`dotterm plugin list`。GUI 会话工具栏会在存在 `location: session_toolbar_more` 的工具栏项时显示「更多」菜单，点击由 Core 以有界超时向插件进程投递 `action`。

## 运行协议（Host ⇄ 插件进程）

Host 通过 stdin/stdout 逐行 JSON 通信，插件必须：

- 收到 `{"type":"hello", ...}` 后回复 `{"type":"ready","plugin_id":"<manifest id>"}`；
- 收到 `{"type":"action","request_id":"...","action_id":"...","session_id":...,"args":{...}}` 后回复 `{"type":"action_result","request_id":"...","ok":true|false,"message":"..."}`；
- 不向 stdout 输出无关内容（非 JSON 行被忽略，超长行会被判定为协议错误并重启进程）；
- 不依赖 Core 的密钥/Profile 文件；需要 Core 数据时通过 SDK/`plugin.hello` 连接并按授权调用。

权限模型：未声明/未授权操作与事件默认拒绝；`secret`/`keychain`/`credential`/`password` 等能力在 Manifest 与 `global.yaml` 中都被硬禁止；`terminal.output`、`session.input` 等高频事件必须显式声明并由用户授权。
