#!/usr/bin/env bash
# 构建示例 WASM 插件（docs/10 §6.5）。
# 前置条件：rustup target add wasm32-wasip1
set -euo pipefail
cd "$(dirname "$0")"
rustup target add wasm32-wasip1 2>/dev/null || true
cargo build --release --target wasm32-wasip1
cp target/wasm32-wasip1/release/dotterm_wasm_hello.wasm plugin.wasm
echo "built $(pwd)/plugin.wasm ($(wc -c < plugin.wasm) bytes)"
