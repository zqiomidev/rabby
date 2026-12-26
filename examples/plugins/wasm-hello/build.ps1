# 构建示例 WASM 插件（Windows PowerShell）。
# 前置条件：rustup target add wasm32-wasip1
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
rustup target add wasm32-wasip1 2>$null
cargo build --release --target wasm32-wasip1
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Copy-Item 'target\wasm32-wasip1\release\dotterm_wasm_hello.wasm' 'plugin.wasm' -Force
$len = (Get-Item 'plugin.wasm').Length
Write-Host "built $(Join-Path $PSScriptRoot 'plugin.wasm') ($len bytes)"
