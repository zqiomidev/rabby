# Dotterm 示例插件（Windows PowerShell 入口）。
# Host 通过 stdin/stdout 的逐行 JSON 协议与插件通信：
#   <- {"type":"hello","plugin_id":...,"manifest_digest":...,"api_version":"1",...}
#   -> {"type":"ready","plugin_id":"<DOTTERM_PLUGIN_ID>"}
#   <- {"type":"action","request_id":...,"action_id":"greet","session_id":...,"args":{...}}
#   -> {"type":"action_result","request_id":...,"ok":true,"message":"..."}
# 插件不直接读写 PTY/Profile 文件；需要 Core 数据时通过 dotterm-sdk / plugin.hello 连接。
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$line = [Console]::In.ReadLine()
if ($null -eq $line) { exit 2 }
$msg = $line | ConvertFrom-Json
if ($msg.type -ne 'hello') { exit 3 }

[Console]::Out.WriteLine('{"type":"ready","plugin_id":"' + $env:DOTTERM_PLUGIN_ID + '"}')
[Console]::Out.Flush()

while (($line = [Console]::In.ReadLine()) -ne $null) {
  $m = $line | ConvertFrom-Json
  if ($m.type -eq 'action') {
    if ($m.action_id -eq 'greet') {
      $sid = if ($null -eq $m.session_id) { '(none)' } else { [string]$m.session_id }
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":true,"message":"Hello from plugin (session ' + $sid + ')"}')
    } else {
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":false,"message":"unknown action"}')
    }
    [Console]::Out.Flush()
  }
}
