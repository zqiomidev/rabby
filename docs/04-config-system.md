---
id: 04-config-system
title: "配置系统"
summary: "YAML 加载、合并、校验、热更新、保存、乐观锁与配置同步"
type: spec
status: current
order: 4
updated: 2026-12-29
---

# 配置系统

## 1. 职责

Profile 仅支持 YAML 单格式（不再支持 TOML，降低双格式维护成本）。

配置系统负责把磁盘上的 YAML 变成 Core 可执行的 `ResolvedProfile`，并保证：

- 可校验。

- 可继承。

- 可热更新。

- 可回滚。

- 可审计。

- 不泄露秘密。

## 2. 处理流水线

  ```mermaid
  flowchart LR
      DISC[Discover Files] --> READ[Read Snapshot]
      READ --> PARSE[YAML Parse]
      PARSE --> RAW[RawProfile Value]
      RAW --> RESOLVE[Extends + Variables]
      RESOLVE --> SCHEMA[JSON Schema]
      SCHEMA -->     SEM[Semantic Validation]
      SEM --> REG[Profile Registry]
      REG --> EVT[Profile Changed Event]
      REG -. 连接前按需触发 .-> CAP[Capability Check]
  ```

每个文件维护：

- `path`

- `content_hash`

- `mtime`

- `revision`

- `parse_status`

- `diagnostics`

## 3. 发现规则

搜索顺序：

1. 内置 Profile。

1. 用户配置目录。

1. 项目 `.rabby/profiles`。

1. CLI `--profile-dir` 指定目录。

忽略：

- `.git/`

- `*.tmp`

- `*.bak`

- 隐藏临时文件

- 超过 1 MiB 的异常文件（报告但不加载）

## 4. 加载策略

- 启动时全量加载。

- 运行时通过 `notify` 监听目录。

- 事件防抖 150–300ms。

- 原子保存：写临时文件 → fsync → rename。

- 读取时比较 hash，避免重复解析相同内容。

- 单文件失败不阻塞其他 Profile。

## 5. 继承解析

  ```yaml
  extends: [base-ssh, team-defaults]
  ```

算法：

1. 构建依赖图。

1. 检测循环。

1. 拓扑排序。

1. 按顺序深度合并。

1. 记录每个字段的来源，供诊断与 Hover 使用。

Map 递归合并；List 默认替换；`quick_commands` 按 `id` 合并；`plugins.entries` 按插件 id 合并。

## 6. Schema 生成与校验

### 6.1 单一事实来源

Rust 类型 + Serde + Schemars 生成 JSON Schema 2020-12。Core、GUI 表单与诊断使用同一份生成产物，避免规则漂移。

### 6.2 校验库

- `serde_yaml`：解析。

- `schemars`：从 Rust 类型生成 Schema。

- `jsonschema`：执行 JSON Schema 校验并产生结构化错误。

### 6.3 诊断模型

  ```json
  {
    "severity": "error",
    "code": "profile.schema.port_range",
    "message": "port must be between 1 and 65535",
    "source": "schema",
    "range": {
      "start": { "line": 17, "column": 10 },
      "end": { "line": 17, "column": 14 }
    },
    "pointer": "/connection/port"
  }
  ```

错误码必须稳定，便于国际化、测试与用户搜索。

### 6.4 JSON Pointer → 源码行列映射

`jsonschema` 只返回 JSON Pointer（如 `/connection/port`），不直接给出 YAML 源码行列；但 6.3 要求精确 `range`，且 `extends` 合并后字段可能来自另一文件。实现方案：

1. **保留 CST/字节偏移**：解析阶段使用保留源码位置的解析器（YAML 用 `serde_yaml` 的标记或 `yaml-rust` 的 `MarkedYaml`），为每个映射键与标量记录 `(文件, 起始字节, 结束字节)`，构建 `pointer → Span` 表。
2. **按来源文件归属诊断**：5. 中记录的字段来源（来源文件 + 原始 pointer）让诊断能落回**定义该字段的原始文件**，而非合并后的虚拟文档；继承覆盖产生的冲突标注到子文件，父文件只读展示。
3. **字节偏移 → 行列**：按文件换行表把字节区间换算成 1-based `(line, column)`，作为 `range` 返回；无对应 Span（如跨文件缺失必填字段）时回退到该对象/文件根范围，并标注 `code = profile.schema.missing_*`。
4. **Core 与客户端共用**：该映射表由 `profile` crate 统一提供，GUI/CLI 诊断直接消费，避免两套定位逻辑漂移。

## 7. 变量展开

展开顺序：

1. `${env:NAME}`。

1. `${HOME}` / `${USER}` 等受控变量。

1. `${secret://...}` 在连接层按需解析。

规则：

- 命令模板中的 `${name}` 是用户参数，不被配置展开器吃掉。

- 未定义变量产生 `profile.variable.undefined`。

- 秘密展开只在 Core 内进行，GUI 不接触明文。

- 所有展开都记录来源，但日志只记录来源，不记录值。

## 8. 热更新

### 8.1 更新流程

1. 文件事件触发。

1. 重新读取并解析。

1. 校验。

1. 生成新 revision。

1. 更新 Registry。

1. 广播 `profile.changed`。

1. 根据 `restart_on_profile_change` 决定是否影响 Session。

### 8.2 失败处理

- 新配置无效：保留最后一份 `ResolvedProfile`。

- Registry 标记 `pending_invalid_revision`。

- GUI 显示错误，但不影响正在运行的会话。

- 用户修复后自动重新加载。

### 8.3 回滚

Core 保存：

- 当前有效版本。

- 上一个有效版本。

- 原始文本快照。

回滚不是静默行为。CLI 提供：

  ```text
  profile rollback <id> --to <revision>
  ```

GUI 显示保存状态/冲突诊断，由用户确认后重新加载或保存（无内置差异/合并编辑器）。

## 9. 并发写

### 9.1 乐观锁

`profile.save` 必须携带：

  ```json
  {
    "id": "dev-server",
    "expected_revision": 12,
    "content": "..."
  }
  ```

如果磁盘 revision 已变为 13，Core 返回 `revision_conflict`，并附上最新内容摘要。GUI 显示三方差异：磁盘版本、用户版本、上次读取版本。

### 9.2 原子保存

1. 校验目标目录权限。

1. 写同目录临时文件。

1. flush + fsync。

1. rename。

1. 重新读取确认。

1. 更新 revision。

## 10. 秘密解析

- `secrets` 模块提供 `resolve(secret_ref)`。

- 只返回 `SecretString`。

- 连接完成后尽快释放。

- 不在 IPC 中返回秘密。

- 不在错误消息中包含秘密引用对应的值。

## 11. 可测试性

必须覆盖：

| 测试 | 期望 |
| --- | --- |
| 循环继承 | 明确错误，不 panic |
| 未知字段 | Schema 错误 |
| 错误端口 | 行列定位准确 |
| 外部修改冲突 | 不覆盖新内容 |
| 保存中断 | 原文件保持完整 |
| 热更新失败 | 旧配置继续生效 |
| 秘密缺失 | 连接失败，日志脱敏 |

## 12. 性能预算

- 典型 Profile \< 5 KiB。

- 单文件解析 + 校验 \< 20ms。

- 100 个 Profile 全量加载 \< 500ms（目标值，需实测）。

- 热更新防抖 150ms。

- Schema 只编译一次，复用 Validator。

## 13. 配置目录权限

- 用户配置目录：`0700`。

- Profile 文件：`0600`（Windows 使用用户 ACL）。

- 不含秘密也要保护，因为 Profile 暴露主机、路径与拓扑。

## 14. 配置同步

用户 Profile YAML 可在 Core 侧双向同步到用户自选的本地文件夹或 WebDAV（`global.sync`）：同步对象仅限用户 Profile 目录直属的 YAML 文件，明文秘密被扫描并阻止离机，WebDAV 密码只存 OS 钥匙串，冲突保留双方内容等待手动解决。配置字段、三方清单算法、RPC/事件与 GUI 行为见 [14-config-sync.md](14-config-sync.md) 与 [03-profile-spec.md](03-profile-spec.md) §5。
