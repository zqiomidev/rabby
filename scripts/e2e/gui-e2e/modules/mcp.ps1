# Module: mcp
# Settings -> MCP page (3 tabs: Basic / Access control / Session binding).
# Basic is built from three scheme A cards:
#   1. MCP service: enabled toggle + HTTP service status / connections /
#      start-stop-restart (linked update: enabled + transports[stdio,http] +
#      auto_start + generated token)
#   2. Listen & auth: bind IP / port / allow non-loopback / token (immediate
#      validation, no save button)
#   3. Client access: HTTP/stdio segmented preview + copy config
# All interactions use stable accessibility ids (UIA AutomationId) and verify
# persistence against Core `profile show global`, `profile validate global`
# and `daemon status` (embedded HTTP hot reload).

function Get-McpGlobalDoc {
  return (Invoke-Cli @("profile", "show", "global")).data
}

function Wait-McpContent([string]$Pattern, [int]$TimeoutMs = 6000, [string]$What = "global MCP setting") {
  return Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match $Pattern) { $p } else { $null }
  } $TimeoutMs $What
}

function Wait-McpSaved([string]$Pattern, [int]$TimeoutMs = 8000, [string]$What = "global MCP setting") {
  return Wait-McpContent $Pattern $TimeoutMs $What
}

function Get-McpHttpStatus {
  $r = Invoke-Cli @("daemon", "status")
  return $r.mcp_http
}

function Click-McpTab([string]$Name) {
  $probe = @{ X = 360; Y = 55; W = 760; H = 300 }
  $before = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  $id = "settings-mcp-tab-$Name"
  $pt = Get-E2EUiaPoint -Id $id -TimeoutMs 4000
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    Click-Rel $pt.X $pt.Y
    Start-Sleep -Milliseconds 300
    if ((Get-RegionHash $probe.X $probe.Y $probe.W $probe.H) -ne $before) { return }
    Ensure-Foreground
    Start-Sleep -Milliseconds 200
  }
  Fail "MCP tab '$Name' did not switch after clicks"
}

function Set-McpEditValue([int]$Index, [string]$Value) {
  $edits = @(Get-E2EUiaEdits)
  if ($Index -ge $edits.Count) { Fail "MCP edit index $Index not available (found $($edits.Count) edits)" }
  $edit = $edits[$Index]
  if (-not [string]::IsNullOrEmpty($edit.Id)) {
    $pt = Get-E2EUiaPoint -Id $edit.Id -TimeoutMs 3000
    $edit.CenterX = $pt.X
    $edit.CenterY = $pt.Y
  }
  Set-E2EEditAt -Edit $edit -Value $Value
  Key $VK.Enter
  Start-Sleep -Milliseconds 180
}

function Invoke-GuiE2EMcp {
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  Check ($startup.data.Count -ge 1) "startup session available for MCP e2e"

  Write-Host "[gui-e2e][mcp] open settings -> MCP"
  Open-Settings
  Open-SettingsPage "mcp"
  Start-Sleep -Milliseconds 350
  Shot "mcp-basic"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "settings -> MCP page renders"

  Write-Host "[gui-e2e][mcp] legacy switches and save button are removed"
  foreach ($gone in @("settings-mcp-stdio", "settings-mcp-http", "settings-mcp-auto-start", "settings-mcp-save")) {
    Check ($null -eq (Find-E2EUiaId -Id $gone -TimeoutMs 150)) "legacy MCP control '$gone' is absent"
  }
  Check ($null -ne (Find-E2EUiaId -Id "settings-mcp-enabled" -TimeoutMs 1500)) "enabled toggle is present"
  Check ($null -eq (Find-E2EUiaId -Id "settings-mcp-tab-basic" -TimeoutMs 300)) "MCP master switch off hides the tab strip"

  Write-Host "[gui-e2e][mcp] enabling master switch links enabled + transports + auto_start + token"
  Click-E2EUiaId "settings-mcp-enabled" 4000 | Out-Null
  $savedEnabled = Wait-McpSaved 'enabled: true' 8000 "MCP enabled linked save"
  Start-Sleep -Milliseconds 400
  $c1 = (Get-McpGlobalDoc).content
  Check ($c1 -match 'transports:\s*\[stdio, streamable-http\]') "enabled toggle saved transports with stdio + streamable-http"
  Check ($c1 -match 'auto_start:\s*true') "enabled toggle saved http.auto_start: true"
  Check ($c1 -match 'token_secret:\s*"?[^"\r\n]{20,}"?') "enabled toggle ensured a persisted token_secret"
  Check ($c1 -match "# e2e-global-comment") "MCP saves preserved YAML comments"
  Check ($null -ne (Wait-E2EUiaId -Id "settings-mcp-tab-basic" -TimeoutMs 4000)) "enabling MCP reveals the tab strip"

  Write-Host "[gui-e2e][mcp] 3 tabs render distinct content"
  $hashes = @{}
  $probe = @{ X = 360; Y = 55; W = 760; H = 300 }
  foreach ($name in @("access", "sessions", "basic")) {
    Click-McpTab $name
    Start-Sleep -Milliseconds 180
    Shot ("mcp-tab-" + $name)
    $hashes[$name] = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  }
  Check (@($hashes.Values | Sort-Object -Unique).Count -eq 3) "MCP page has 3 tabs with distinct content"

  Write-Host "[gui-e2e][mcp] listen & auth: immediate bind edit + invalid port rejected"
  $edits = @(Get-E2EUiaEdits)
  Check ($edits.Count -ge 2) "Basic tab exposes bind IP and port inputs ($($edits.Count) edits)"
  Set-McpEditValue 1 "8799"
  $savedBind = Wait-McpSaved 'bind:\s*"?127\.0\.0\.1:8799"?' 5000 "bind port saved immediately"
  Check ($null -ne $savedBind) "bind port edit persisted to mcp_server.http.bind without a save button"
  $revBeforeBadPort = [int](Get-McpGlobalDoc).revision
  Set-McpEditValue 1 "0"
  Start-Sleep -Milliseconds 650
  $afterBadPort = Get-McpGlobalDoc
  Check ([int]$afterBadPort.revision -eq $revBeforeBadPort) "invalid port is rejected without writing global.yaml"
  Check ($afterBadPort.content -match 'bind:\s*"?127\.0\.0\.1:8799"?') "invalid port keeps the valid bind in global.yaml"
  Set-McpEditValue 1 "8799"
  Start-Sleep -Milliseconds 350

  Write-Host "[gui-e2e][mcp] edited bind persists and listener follows"
  $c1 = (Get-McpGlobalDoc).content
  Check ($c1 -match 'transports:\s*\[stdio, streamable-http\]') "linked enabled state keeps transports with stdio + streamable-http"
  Check ($c1 -match 'auto_start:\s*true') "linked enabled state keeps http.auto_start: true"
  Check ($c1 -match 'token_secret:\s*"?[^"\r\n]{20,}"?') "linked enabled state keeps persisted token_secret"
  Check ($c1 -match "# e2e-global-comment") "MCP saves preserved YAML comments"
  Check ($c1 -match 'bind:\s*"?127\.0\.0\.1:8799"?') "bind edit kept the saved bind"
  $http1 = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $true -and $h.auto_start -eq $true -and $h.bind -eq "127.0.0.1:8799" -and $h.state -eq "connected") { $h } else { $null }
  } 12000 "Core mcp_http connected on 127.0.0.1:8799"
  Check ($http1.enabled -eq $true -and $http1.state -eq "connected") "embedded HTTP listener is connected on the configured bind"

  Write-Host "[gui-e2e][mcp] service controls: stop / start / restart / current connections"
  $stop = Wait-E2EUiaId -Id "settings-mcp-service-stop" -TimeoutMs 4000
  $restart = Wait-E2EUiaId -Id "settings-mcp-service-restart" -TimeoutMs 4000
  Check (($null -ne $stop) -and ($null -ne $restart)) "connected state shows stop and restart service buttons"
  Click-E2EUiaId "settings-mcp-service-stop" 4000 | Out-Null
  $null = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.state -eq "stopped" -or $h.state -eq "disabled") { $h } else { $null }
  } 8000 "Core mcp_http stopped via service control"
  Check ($null -ne (Wait-E2EUiaId -Id "settings-mcp-service-start" -TimeoutMs 4000)) "stopped state shows start service button"
  Click-E2EUiaId "settings-mcp-service-start" 4000 | Out-Null
  $null = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.state -eq "connected") { $h } else { $null }
  } 8000 "Core mcp_http restarted from stopped state"
  Pass "service stop/start controls drive Core mcp.httpControl"
  Click-E2EUiaId "settings-mcp-service-restart" 4000 | Out-Null
  $null = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.state -eq "connected") { $h } else { $null }
  } 10000 "Core mcp_http connected after restart"
  Pass "service restart keeps the listener connected"

  Click-E2EUiaId "settings-mcp-connections" 4000 | Out-Null
  Check ($null -ne (Wait-E2EUiaId -Id "settings-mcp-connections-refresh" -TimeoutMs 4000)) "current connections dialog opens from the service card"
  Check ($null -ne (Wait-E2EUiaId -Id "mcp-connections-dialog-close" -TimeoutMs 2500)) "connections dialog exposes shared Dialog close button"
  Click-E2EUiaId "mcp-connections-dialog-close" 3000 | Out-Null
  $null = Wait-E2EUiaAbsent -Id "settings-mcp-connections-refresh" -TimeoutMs 3000
  Pass "connections dialog opens and closes with the shared Dialog"

  Write-Host "[gui-e2e][mcp] token regenerate, reveal and plaintext rejection"
  $docBeforeRegen = Get-McpGlobalDoc
  $revBeforeRegen = [int]$docBeforeRegen.revision
  Click-E2EUiaId "settings-mcp-token-generate" 4000 | Out-Null
  $regen = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ([int]$p.data.revision -gt $revBeforeRegen) { $p } else { $null }
  } 6000 "token regenerated persisted"
  Check ($null -ne $regen) "token regenerate button immediately persists a new token"
  Check ($regen.data.content -notmatch "plain-token-value") "regenerated token is not the rejected plaintext value"
  $revBeforeBadToken = [int](Get-McpGlobalDoc).revision
  $editsRevealed = @(Get-E2EUiaEdits)
  if ($editsRevealed.Count -lt 3) {
    # Regenerate already reveals the token; reveal explicitly only when still masked.
    Click-E2EUiaId "settings-mcp-token-eye" 4000 | Out-Null
    Start-Sleep -Milliseconds 250
    $editsRevealed = @(Get-E2EUiaEdits)
  }
  Check ($editsRevealed.Count -ge 3) "revealing token shows an editable token input ($($editsRevealed.Count) edits)"
  if ($editsRevealed.Count -ge 3) {
    Set-E2EEditAt -Edit $editsRevealed[2] -Value "plain-token-value"
    Key $VK.Enter
    Start-Sleep -Milliseconds 750
    $afterBadToken = Get-McpGlobalDoc
    Check ([int]$afterBadToken.revision -eq $revBeforeBadToken) "plaintext token is rejected locally (revision unchanged)"
    Check ($afterBadToken.content -notmatch "plain-token-value") "plaintext token never reaches global.yaml"
  }
  Shot "mcp-token-validation-error"
  Click-E2EUiaId "settings-mcp-token-eye" 4000 | Out-Null
  Start-Sleep -Milliseconds 200

  Write-Host "[gui-e2e][mcp] client access HTTP/stdio preview + copy config"
  Click-E2EUiaId "settings-mcp-client-stdio" 4000 | Out-Null
  Start-Sleep -Milliseconds 180
  Set-ClipboardText "clipboard-baseline"
  Click-E2EUiaId "settings-mcp-install-prompt" 4000 | Out-Null
  $stdioClip = Wait-Until {
    $c = Get-Clipboard -Raw
    if ($c -match '"command"\s*:\s*"rabby"' -and $c -match '"args"\s*:\s*\[\s*"mcp"\s*,\s*"--json"\s*\]') { $c } else { $null }
  } 4000 "stdio MCP config copied"
  Check ($null -ne $stdioClip) "stdio segment copy config contains rabby mcp --json client JSON"
  Shot "mcp-client-stdio"
  Click-E2EUiaId "settings-mcp-client-http" 4000 | Out-Null
  Start-Sleep -Milliseconds 180
  Set-ClipboardText "clipboard-baseline"
  Click-E2EUiaId "settings-mcp-install-prompt" 4000 | Out-Null
  $httpClip = Wait-Until {
    $c = Get-Clipboard -Raw
    if ($c -match '"type"\s*:\s*"http"' -and $c -match '127\.0\.0\.1:8799/mcp' -and $c -match 'Authorization') { $c } else { $null }
  } 4000 "HTTP MCP config copied"
  Check ($null -ne $httpClip) "HTTP segment copy config contains http url + Authorization header"
  Shot "mcp-client-http"

  Write-Host "[gui-e2e][mcp] enabled toggle off stops the embedded listener and hides page content"
  Click-E2EUiaId "settings-mcp-enabled" 4000 | Out-Null
  $null = Wait-McpSaved 'enabled: false' 8000 "MCP disabled"
  $httpDisabled = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $false) { $h } else { $null }
  } 8000 "Core mcp_http disabled"
  Check ($httpDisabled.enabled -eq $false) "enabled=false persists and Core reports disabled"
  Check ($null -ne (Wait-E2EUiaAbsent -Id "settings-mcp-tab-basic" -TimeoutMs 3000)) "MCP master switch off hides the tab strip"
  Check ($null -ne (Wait-E2EUiaAbsent -Id "settings-mcp-token-generate" -TimeoutMs 3000)) "MCP master switch off hides the service/auth cards"
  Shot "mcp-master-off"
  Ensure-Foreground
  Click-E2EUiaId "settings-mcp-enabled" 4000 | Out-Null
  $savedReenabled = Wait-McpSaved 'enabled: true' 8000 "MCP re-enabled for access tests"
  Check ($null -ne $savedReenabled) "MCP master switch re-enables the page and listener linkage"
  $null = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $true -and $h.state -eq "connected") { $h } else { $null }
  } 12000 "Core mcp_http reconnected after re-enable"
  Check ($null -ne (Wait-E2EUiaId -Id "settings-mcp-tab-basic" -TimeoutMs 4000)) "MCP tabs return after re-enable"

  Write-Host "[gui-e2e][mcp] access control lists, tool groups and limits"
  Click-McpTab "access"
  Start-Sleep -Milliseconds 300
  $accessEdits = @(Get-E2EUiaEdits)
  Check ($accessEdits.Count -ge 9) "Access tab exposes 5 access + 4 limit inputs ($($accessEdits.Count) edits)"
  if ($accessEdits.Count -ge 9) {
    Set-McpEditValue 0 "127.0.0.1/32, 10.0.0.0/8"
    $null = Wait-McpSaved 'allow:\s*\[127\.0\.0\.1/32, 10\.0\.0\.0/8\]' 5000 "access.allow"
    Set-McpEditValue 1 "192.168.1.50/32"
    $null = Wait-McpSaved 'deny:\s*\[192\.168\.1\.50/32\]' 5000 "access.deny"
    Set-McpEditValue 2 "127.0.0.1, localhost"
    $null = Wait-McpSaved 'allowed_hosts:\s*\[127\.0\.0\.1, localhost\]' 5000 "access.allowed_hosts"
    Set-McpEditValue 3 "http://localhost:3000"
    $null = Wait-McpSaved 'allowed_origins:\s*\["http://localhost:3000"\]' 5000 "access.allowed_origins"
    Set-McpEditValue 4 "127.0.0.1/32"
    $null = Wait-McpSaved 'trusted_proxies:\s*\[127\.0\.0\.1/32\]' 5000 "access.trusted_proxies"
    Set-McpEditValue 5 "4096"
    $null = Wait-McpSaved 'max_body_bytes:\s*4096' 5000 "limits.max_body_bytes"
    Set-McpEditValue 6 "16"
    $null = Wait-McpSaved 'max_concurrent_requests:\s*16' 5000 "limits.max_concurrent_requests"
    Set-McpEditValue 7 "30000"
    $null = Wait-McpSaved 'request_timeout_ms:\s*30000' 5000 "limits.request_timeout_ms"
    Set-McpEditValue 8 "120"
    $null = Wait-McpSaved 'rate_limit_per_minute:\s*120' 5000 "limits.rate_limit_per_minute"
    Check ($true) "access lists and limits persisted immediately"
    Shot "mcp-access-saved"
    # Out-of-range limit is rejected without changing global.yaml.
    $revBeforeBadLimit = [int](Get-McpGlobalDoc).revision
    Set-McpEditValue 5 "10"
    Start-Sleep -Milliseconds 700
    $afterBadLimit = Get-McpGlobalDoc
    Check ([int]$afterBadLimit.revision -eq $revBeforeBadLimit) "out-of-range max_body_bytes is rejected without writing"
    Check ($afterBadLimit.content -match "max_body_bytes:\s*4096") "invalid limit keeps the previous value"
    Shot "mcp-limit-validation-error"
    Set-McpEditValue 5 "4096"
    Start-Sleep -Milliseconds 250
  }
  # Tool group toggle: off adds deny, on restores empty deny.
  Click-E2EUiaId "settings-mcp-group-input" 4000 | Out-Null
  $null = Wait-McpSaved 'deny:\s*\[[^\]]*session_input' 5000 "tool group off added deny"
  Check ((Get-McpGlobalDoc).content -match 'deny:\s*\[[^\]]*session_input') "tool group toggle off writes tools.deny"
  Click-E2EUiaId "settings-mcp-group-input" 4000 | Out-Null
  $null = Wait-McpSaved 'deny:\s*\[\]' 5000 "tool group on restored allow"
  Check ((Get-McpGlobalDoc).content -match 'deny:\s*\[\]') "tool group toggle on restores tools.deny to empty"
  Shot "mcp-access-tools"

  Write-Host "[gui-e2e][mcp] session binding tab"
  Click-McpTab "sessions"
  Start-Sleep -Milliseconds 300
  $tempToggle = Wait-E2EUiaId -Id "settings-mcp-allow-temporary" -TimeoutMs 4000
  Check ($null -ne $tempToggle) "session binding page renders allow-temporary switch"
  Click-E2EUiaId "settings-mcp-allow-temporary" 4000 | Out-Null
  $null = Wait-McpSaved 'allow_temporary:\s*true' 5000 "allow temporary sessions"
  Check ((Get-McpGlobalDoc).content -match 'allow_temporary:\s*true') "allow temporary sessions toggle persisted immediately"
  Click-E2EUiaId "settings-mcp-allow-temporary" 4000 | Out-Null
  $null = Wait-McpSaved 'allow_temporary:\s*false' 5000 "allow temporary sessions restored"
  Check ((Get-McpGlobalDoc).content -match 'allow_temporary:\s*false') "allow temporary sessions toggle restored false"
  Shot "mcp-session-binding"

  Write-Host "[gui-e2e][mcp] reopen page and final validation"
  Click-McpTab "basic"
  Start-Sleep -Milliseconds 250
  $basicHash = Get-RegionHash 360 55 760 300
  Open-SettingsPage "plugins"
  Start-Sleep -Milliseconds 300
  Open-SettingsPage "mcp"
  Start-Sleep -Milliseconds 300
  Check ($null -ne (Find-E2EUiaId -Id "settings-mcp-enabled" -TimeoutMs 2500)) "MCP page reopens cleanly"
  Check ($null -ne (Find-E2EUiaId -Id "settings-mcp-tab-basic" -TimeoutMs 2000)) "MCP tabs render after reopening enabled page"
  Ensure-Foreground
  Click-E2EUiaId "settings-mcp-enabled" 4000 | Out-Null
  $null = Wait-McpSaved 'enabled: false' 8000 "MCP disabled for final state"
  Check ($null -ne (Wait-E2EUiaAbsent -Id "settings-mcp-tab-basic" -TimeoutMs 3000)) "MCP master switch off hides tabs for the final disabled state"
  $finalHTTPDisabled = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $false) { $h } else { $null }
  } 8000 "Core mcp_http disabled for final state"
  Check ($finalHTTPDisabled.enabled -eq $false) "final Core mcp_http listener is not left running"
  $finalVal = Invoke-Cli @("profile", "validate", "global")
  $finalErrs = @($finalVal.data | Where-Object { $_.severity -eq "error" })
  Check ($finalErrs.Count -eq 0) "final Core profile.validate global has no MCP errors"
  $finalContent = (Get-McpGlobalDoc).content
  Check ($finalContent -match "# e2e-global-comment") "YAML comments preserved through all MCP saves"
  Check ($finalContent -notmatch "plain-token-value") "no plaintext token was ever persisted"
  Shot "mcp-final"

  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  $afterEsc = Get-Sessions
  Check ($afterEsc.data.Count -ge 1) "Esc closes settings after MCP checks and keeps sessions"
}
