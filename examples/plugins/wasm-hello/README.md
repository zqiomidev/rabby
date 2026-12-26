# WASM Hello 示例插件

演示 Dotterm Core 内嵌 Wasmtime 运行时的最小 Rust WASM 插件：声明 `greet` 与 `echo` 两个动作，无任何 UI 贡献、无 WASI/host 导入。

## 前置条件

```bash
rustup target add wasm32-wasip1
```

## 构建

```bash
bash build.sh          # Linux / Git Bash
# 或
powershell -File build.ps1   # Windows
```

产物为同目录的 `plugin.wasm`（示例二进制不提交入库，由构建脚本生成）。

## 安装与调用

将整个目录（含 `plugin.yaml` 与 `plugin.wasm`）复制到 `<data-root>/plugins/com.example.wasm-hello/`，然后：

```bash
dotterm plugin enable com.example.wasm-hello
dotterm plugin list
dotterm plugin action com.example.wasm-hello greet --arg name=Dotterm
dotterm plugin action com.example.wasm-hello echo --arg text=hello
```

`greet` 返回 `data: {"message": "Hello, Dotterm!", "from": "wasm-hello"}`。

## ABI

见 `crates/wasm-plugin-sdk` 与 `docs/10-plugin-sdk.md` §6.5：插件导出 `dotterm_alloc` / `dotterm_dealloc` / `dotterm_invoke`，通过线性内存交换 JSON 请求与响应；Core 限制内存上限、燃料与执行超时，trap/panic 被隔离为 `plugin_wasm_trap`。
