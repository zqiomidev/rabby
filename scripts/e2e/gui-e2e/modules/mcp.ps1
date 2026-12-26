# Module: mcp
# Settings -> MCP page: 5-tab Tabby layout; every mcp_server control is
# operated through the real GUI and verified against Core `profile show
# global`, `profile validate global`, `core status` (embedded HTTP reload)
# and page/tab reopen behavior.
#
# Geometry mirrors apps/gui/src/gpu_app/settings_view.rs + settings_widgets.rs
# (docs/12-ui-design.md layout: content max width 820, horizontal padding 32):
#   content inner left = 222 + 32 = 254, inner right = 222 + 820 - 32 = 1010
#   page top = 38 (top bar) + 20 (content pt) = 58
#   title 36 + description 20 + 10 gap => tabs top 124, height 40
#   body pt 12 => row 0 top 176, row height 64, content min-height 332
#   action bar: mt 16, height 52 => button center y = 176 + 320 + 16 + 26 = 538

function Get-McpUi {
  $contentLeft = 222 + 32
  $contentRight = 222 + 820 - 32
  $tabTop = 38 + 20 + 36 + 20 + 10
  $tabW = 104
  $rowTop = $tabTop + 40 + 12
  $rowH = 64
  $actionTop = $rowTop + 5 * $rowH + 16
  $actionY = $actionTop + 26
  $tabPoints = @{}
  $names = @("basic", "listen", "access", "limits", "permissions")
  for ($i = 0; $i -lt $names.Count; $i++) {
    $tabPoints[$names[$i]] = @{
      X = ($contentLeft + $tabW * $i + [int]($tabW / 2))
      Y = ($tabTop + 20)
    }
  }
  return @{
    Tabs = $tabPoints
    ContentLeft = $contentLeft
    ContentRight = $contentRight
    RowX = ($contentRight - 200)
    ToggleX = ($contentRight - 19)
    RowTop = $rowTop
    RowH = $rowH
    RowClickOffset = 24
    # segmented_control fills the 400px wide control column (2 flex_1 options).
    SegmentAllow = @{ X = ($contentRight - 302); Y = ($rowTop + 24) }
    SegmentDeny = @{ X = ($contentRight - 98); Y = ($rowTop + 24) }
    Save = @{ X = ($contentRight - 37); Y = $actionY }
    Reset = @{ X = ($contentRight - 119); Y = $actionY }
    ContentProbe = @{ X = $contentLeft; Y = $rowTop; W = 756; H = 320 }
    ActionProbe = @{ X = $contentLeft; Y = $actionTop; W = 756; H = 52 }
  }
}

function Click-McpTab([hashtable]$Ui, [string]$Name) {
  $p = $Ui.Tabs[$Name]
  $probe = $Ui.ContentProbe
  $needChange = ($script:McpActiveTab -ne $Name)
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    $before = if ($needChange) { Get-RegionHash $probe.X $probe.Y $probe.W $probe.H } else { "" }
    Click-Rel $p.X $p.Y
    Start-Sleep -Milliseconds 280
    if (-not $needChange) {
      $script:McpActiveTab = $Name
      return
    }
    Ensure-Foreground
    $after = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
    if ($after -ne $before) {
      $script:McpActiveTab = $Name
      return
    }
    Write-Diag "MCP tab click '$Name' did not change the form (attempt $attempt); retrying"
    Start-Sleep -Milliseconds 200
  }
  Fail "MCP tab '$Name' did not switch after clicks"
}

function Set-McpInput([hashtable]$Ui, [int]$RowIndex, [string]$Value) {
  $y = $Ui.RowTop + $RowIndex * $Ui.RowH + $Ui.RowClickOffset
  # Probe the fixed 400px wide control column of this row: typing must visibly
  # change the input, otherwise the click lost focus or the page was wrong.
  $region = @{
    X = ($Ui.ContentRight - 402)
    Y = ($Ui.RowTop + $RowIndex * $Ui.RowH + 5)
    W = 404
    H = 38
  }
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    $before = Get-RegionHash $region.X $region.Y $region.W $region.H
    Click-Rel $Ui.RowX $y
    Start-Sleep -Milliseconds 260
    Ensure-Foreground
    Combo @($VK.Ctrl) ([byte][char]'A')
    Start-Sleep -Milliseconds 120
    if ([string]::IsNullOrEmpty($Value)) {
      Key $VK.Backspace
    } else {
      Type-Ascii $Value
    }
    Start-Sleep -Milliseconds 220
    Ensure-Foreground
    $after = Get-RegionHash $region.X $region.Y $region.W $region.H
    if ($after -ne $before) { return }
    Write-Diag "MCP input row $RowIndex did not change for '$Value' (attempt $attempt); retrying"
    Start-Sleep -Milliseconds 180
  }
  Fail "MCP input row $RowIndex did not accept '$Value'"
}

function Click-McpToggle([hashtable]$Ui, [int]$RowIndex) {
  $y = $Ui.RowTop + $RowIndex * $Ui.RowH + $Ui.RowClickOffset
  Click-Rel $Ui.ToggleX $y
  Start-Sleep -Milliseconds 180
}

function Click-McpSave([hashtable]$Ui) {
  Click-Rel $Ui.Save.X $Ui.Save.Y
}

function Get-GlobalDoc {
  return (Invoke-Cli @("profile", "show", "global")).data
}

function Wait-McpSaved([string]$Pattern, [int]$TimeoutMs = 8000, [string]$What = "global MCP setting") {
  return Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match $Pattern) { $p } else { $null }
  } $TimeoutMs $What
}

function Get-McpHttpStatus {
  $r = Invoke-Cli @("core", "status")
  return $r.mcp_http
}

function Invoke-GuiE2EMcp {
  $Ui = Get-McpUi
  $L = Get-UiLayout
  $S = $L.Settings
  $probe = $Ui.ContentProbe

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  Check ($startup.data.Count -ge 1) "startup session available for MCP e2e"

  Write-Host "[gui-e2e][mcp] open settings -> MCP"
  Open-Settings
  Open-SettingsPage "mcp"
  Start-Sleep -Milliseconds 350
  $script:McpActiveTab = "basic"
  Shot "mcp-basic"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "settings -> MCP page renders"

  Write-Host "[gui-e2e][mcp] 5 tabs render distinct content (draft-preserving)"
  $hashes = @{}
  foreach ($name in @("basic", "listen", "access", "limits", "permissions")) {
    Click-McpTab $Ui $name
    Start-Sleep -Milliseconds 180
    Shot ("mcp-tab-" + $name)
    $hashes[$name] = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  }
  $unique = @($hashes.Values | Sort-Object -Unique).Count
  Check ($unique -eq 5) "MCP page has 5 tabs with distinct content"

  Write-Host "[gui-e2e][mcp] draft values across all tabs, save once"
  # Permissions tab (currently active): tools allow/deny + default policy deny.
  Set-McpInput $Ui 1 "session_open, session_input"
  Set-McpInput $Ui 2 "profile_save"
  Click-Rel $Ui.SegmentDeny.X $Ui.SegmentDeny.Y
  Start-Sleep -Milliseconds 180
  Shot "mcp-permissions-draft"

  # Basic: enable Streamable HTTP (auto_start is enabled later, after other tabs).
  Click-McpTab $Ui "basic"
  Click-McpToggle $Ui 2
  Start-Sleep -Milliseconds 200
  $beforeDraft = Get-GlobalDoc
  Check ($beforeDraft.content -notmatch "mcp_server:") "MCP form edits stay draft until Save"

  # Listen & Auth: loopback bind + secret:// reference only.
  Click-McpTab $Ui "listen"
  Set-McpInput $Ui 0 "127.0.0.1:8799"
  Set-McpInput $Ui 2 "secret://mcp/server/token"

  # Access control: all five list fields.
  Click-McpTab $Ui "access"
  Set-McpInput $Ui 0 "127.0.0.1/32, 10.0.0.0/8"
  Set-McpInput $Ui 1 "192.168.1.50/32"
  Set-McpInput $Ui 2 "127.0.0.1, localhost"
  Set-McpInput $Ui 3 "http://localhost:3000"
  Set-McpInput $Ui 4 "127.0.0.1/32"
  Shot "mcp-access-draft"

  # Limits: all four numeric fields.
  Click-McpTab $Ui "limits"
  Set-McpInput $Ui 0 "4096"
  Set-McpInput $Ui 1 "16"
  Set-McpInput $Ui 2 "30000"
  Set-McpInput $Ui 3 "120"
  Shot "mcp-limits-draft"

  # Basic: auto_start requires enabled + streamable-http + token (also proves
  # the earlier 5-tab draft edits survived switching tabs).
  Click-McpTab $Ui "basic"
  Click-McpToggle $Ui 3
  Start-Sleep -Milliseconds 200
  $beforeSave = Get-GlobalDoc
  Check ($beforeSave.content -notmatch "mcp_server:") "tab switches keep drafts without touching global.yaml"

  Click-McpSave $Ui
  $saved1 = Wait-McpSaved 'auto_start: true' 8000 "MCP basic save"
  Start-Sleep -Milliseconds 500
  $c1 = $saved1.data.content
  Check ($c1 -match "mcp_server:") "Save created mcp_server in global.yaml"
  Check ($c1 -match "# e2e-global-comment") "MCP save preserved YAML comments"
  Check ($c1 -match "enabled: true") "enabled persisted to mcp_server.enabled"
  Check ($c1 -match 'transports: \[stdio, streamable-http\]') "streamable-http toggle persisted to transports with default stdio"
  Check ($c1 -match 'bind:\s*"?127\.0\.0\.1:8799"?') "bind input persisted to mcp_server.http.bind"
  Check ($c1 -match "auto_start: true") "auto_start toggle persisted to mcp_server.http.auto_start"
  Check ($c1 -match "allow_non_loopback: false") "allow_non_loopback default persisted"
  Check ($c1 -match 'token_secret:\s*"?secret://mcp/server/token"?') "token_secret reference persisted (no plaintext)"
  Check ($c1 -match 'allow: \[127\.0\.0\.1/32, 10\.0\.0\.0/8\]') "access.allow list persisted"
  Check ($c1 -match 'deny: \[192\.168\.1\.50/32\]') "access.deny list persisted"
  Check ($c1 -match 'allowed_hosts: \[127\.0\.0\.1, localhost\]') "access.allowed_hosts list persisted"
  Check ($c1 -match 'allowed_origins: \["http://localhost:3000"\]') "access.allowed_origins list persisted"
  Check ($c1 -match 'trusted_proxies: \[127\.0\.0\.1/32\]') "access.trusted_proxies list persisted"
  Check ($c1 -match "max_body_bytes: 4096") "limits.max_body_bytes persisted"
  Check ($c1 -match "max_concurrent_requests: 16") "limits.max_concurrent_requests persisted"
  Check ($c1 -match "request_timeout_ms: 30000") "limits.request_timeout_ms persisted"
  Check ($c1 -match "rate_limit_per_minute: 120") "limits.rate_limit_per_minute persisted"
  Check ($c1 -match "default: deny") "permissions.default deny segment persisted"
  Check ($c1 -match 'allow: \[session_open, session_input\]') "permissions.tools.allow persisted"
  Check ($c1 -match 'deny: \[profile_save\]') "permissions.tools.deny persisted"
  Shot "mcp-saved-all"

  $val1 = Invoke-Cli @("profile", "validate", "global")
  $errs1 = @($val1.data | Where-Object { $_.severity -eq "error" })
  Check ($errs1.Count -eq 0) "Core profile.validate reports no MCP errors after full save"

  $http1 = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.auto_start -eq $true) { $h } else { $null }
  } 8000 "Core embedded MCP HTTP status auto_start=true"
  Check ($http1.enabled -eq $true) "core status mcp_http.enabled reflects enabled=true"
  Check ($http1.bind -eq "127.0.0.1:8799") "core status mcp_http.bind reflects bind 127.0.0.1:8799"
  Check (@("failed", "connected") -contains $http1.state) "core status mcp_http attempted listener start (state=$($http1.state))"
  if ($http1.state -eq "failed") {
    Check ($http1.error -match "mcp_http_token_unavailable") "missing keychain token surfaces structured token_unavailable error"
  } else {
    Pass "keychain token available; listener connected on loopback bind"
  }

  Write-Host "[gui-e2e][mcp] disable auto_start (stops embedded listener)"
  Click-McpTab $Ui "basic"
  Click-McpToggle $Ui 3
  Click-McpSave $Ui
  $null = Wait-McpSaved 'auto_start: false' 8000 "auto_start off"
  $httpOff = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.auto_start -eq $false -and $h.state -eq "stopped") { $h } else { $null }
  } 8000 "Core mcp_http stopped after auto_start=false"
  Check ($httpOff.auto_start -eq $false -and $httpOff.state -eq "stopped") "turning auto_start off stops Core HTTP listener"
  Start-Sleep -Milliseconds 400

  Write-Host "[gui-e2e][mcp] plaintext token rejected locally (never stored)"
  Click-McpTab $Ui "listen"
  Set-McpInput $Ui 2 "plain-token-value"
  $actionDirty = Get-RegionHash $Ui.ActionProbe.X $Ui.ActionProbe.Y $Ui.ActionProbe.W $Ui.ActionProbe.H
  $revBeforeBadToken = [int](Get-GlobalDoc).revision
  Click-McpSave $Ui
  Start-Sleep -Milliseconds 750
  $afterBadToken = Get-GlobalDoc
  $actionError = Get-RegionHash $Ui.ActionProbe.X $Ui.ActionProbe.Y $Ui.ActionProbe.W $Ui.ActionProbe.H
  Check ([int]$afterBadToken.revision -eq $revBeforeBadToken) "plaintext token Save is blocked (revision unchanged)"
  Check ($afterBadToken.content -notmatch "plain-token-value") "plaintext token never reaches global.yaml"
  Check ($actionError -ne $actionDirty) "validation error is shown in the MCP action/status area"
  Shot "mcp-token-validation-error"
  Set-McpInput $Ui 2 "secret://mcp/valid/token"
  Click-McpSave $Ui
  $savedToken = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ([int]$p.data.revision -gt $revBeforeBadToken -and $p.data.content -match 'secret://mcp/valid/token') { $p } else { $null }
  } 8000 "valid token ref saved"
  Check ($null -ne $savedToken) "fixing the token ref with a valid reference saves again"
  Set-McpInput $Ui 2 "secret://mcp/server/token"
  Click-McpSave $Ui
  $savedTokenBack = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ([int]$p.data.revision -gt [int]$savedToken.data.revision -and $p.data.content -match 'secret://mcp/server/token' -and $p.data.content -notmatch 'valid/token') { $p } else { $null }
  } 8000 "original token ref restored"
  Check ($null -ne $savedTokenBack) "token reference restored to secret://mcp/server/token"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] numeric limit out of range rejected"
  Click-McpTab $Ui "limits"
  Set-McpInput $Ui 0 "10"
  $revBeforeBadLimit = [int](Get-GlobalDoc).revision
  Click-McpSave $Ui
  Start-Sleep -Milliseconds 750
  $afterBadLimit = Get-GlobalDoc
  Check ([int]$afterBadLimit.revision -eq $revBeforeBadLimit) "out-of-range max_body_bytes Save is blocked"
  Check ($afterBadLimit.content -match "max_body_bytes: 4096") "invalid limit does not overwrite global.yaml"
  Shot "mcp-limit-validation-error"
  Set-McpInput $Ui 0 "4096"
  Start-Sleep -Milliseconds 200

  Write-Host "[gui-e2e][mcp] non-loopback bind requires opt-in + Reset restores draft"
  Click-McpTab $Ui "listen"
  Set-McpInput $Ui 0 "0.0.0.0:8799"
  $revBeforeNonLoopback = [int](Get-GlobalDoc).revision
  Click-McpSave $Ui
  Start-Sleep -Milliseconds 750
  $afterNonLoopbackBad = Get-GlobalDoc
  Check ([int]$afterNonLoopbackBad.revision -eq $revBeforeNonLoopback) "non-loopback bind without opt-in is blocked"
  Check ($afterNonLoopbackBad.content -match 'bind:\s*"?127\.0\.0\.1:8799"?') "blocked bind keeps loopback in global.yaml"
  Shot "mcp-nonloopback-validation-error"
  Click-Rel $Ui.Reset.X $Ui.Reset.Y
  Start-Sleep -Milliseconds 450
  $revAfterReset = [int](Get-GlobalDoc).revision
  Click-McpSave $Ui
  Start-Sleep -Milliseconds 600
  Check ([int](Get-GlobalDoc).revision -eq $revAfterReset) "Reset restores saved values (Save is a no-op)"
  Check ((Get-GlobalDoc).content -match 'bind:\s*"?127\.0\.0\.1:8799"?') "Reset restored the saved loopback bind"
  Shot "mcp-after-reset"

  # Enable opt-in, then non-loopback bind saves with a Core risk warning.
  Click-McpToggle $Ui 1
  Set-McpInput $Ui 0 "0.0.0.0:8799"
  Click-McpSave $Ui
  $savedNonLoopback = Wait-McpSaved 'bind:\s*"?0\.0\.0\.0:8799"?' 8000 "non-loopback bind saved"
  Check ($savedNonLoopback.data.content -match "allow_non_loopback: true") "allow_non_loopback toggle persisted"
  Start-Sleep -Milliseconds 700
  $valNonLoopback = Invoke-Cli @("profile", "validate", "global")
  $warnNonLoopback = @($valNonLoopback.data | Where-Object { $_.code -match "mcp_bind_non_loopback" })
  Check ($warnNonLoopback.Count -ge 1 -and $warnNonLoopback[0].severity -eq "warning") "Core validates non-loopback as a warning when opted in"
  Shot "mcp-nonloopback-warning"
  Set-McpInput $Ui 0 "127.0.0.1:8799"
  Click-McpToggle $Ui 1
  Click-McpSave $Ui
  $savedLoopback = Wait-McpSaved 'bind:\s*"?127\.0\.0\.1:8799"?' 8000 "loopback restored"
  Check ($savedLoopback.data.content -match "allow_non_loopback: false") "allow_non_loopback restored to false"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] transport toggles + at-least-one-transport validation"
  Click-McpTab $Ui "basic"
  Click-McpToggle $Ui 1
  Click-McpSave $Ui
  $savedStdioOff = Wait-McpSaved 'transports: \[streamable-http\]' 8000 "stdio disabled"
  Check ($savedStdioOff.data.content -match 'transports: \[streamable-http\]') "stdio toggle persisted transports: [streamable-http]"
  Click-McpToggle $Ui 2
  $revBothOff = [int](Get-GlobalDoc).revision
  Click-McpSave $Ui
  Start-Sleep -Milliseconds 750
  Check ([int](Get-GlobalDoc).revision -eq $revBothOff) "disabling both transports is blocked"
  Check ((Get-GlobalDoc).content -match 'transports: \[streamable-http\]') "blocked transport change does not overwrite global.yaml"
  Shot "mcp-transport-validation-error"
  Click-McpToggle $Ui 1
  Click-McpSave $Ui
  $savedHttpOff = Wait-McpSaved 'transports: \[stdio\]' 8000 "http disabled"
  Check ($savedHttpOff.data.content -match 'transports: \[stdio\]') "streamable-http toggle persisted transports: [stdio]"
  Click-McpToggle $Ui 2
  Click-McpSave $Ui
  $savedBothOn = Wait-McpSaved 'transports: \[stdio, streamable-http\]' 8000 "http re-enabled"
  Check ($savedBothOn.data.content -match 'transports: \[stdio, streamable-http\]') "both transports persisted again"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] enabled toggle updates global.yaml and Core status"
  Click-McpToggle $Ui 0
  Click-McpSave $Ui
  $null = Wait-McpSaved 'enabled: false' 8000 "MCP disabled"
  $httpDisabled = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $false -and $h.state -eq "disabled") { $h } else { $null }
  } 8000 "Core mcp_http disabled"
  Check ($httpDisabled.enabled -eq $false) "enabled=false persists and Core reports disabled"
  Click-McpToggle $Ui 0
  Click-McpSave $Ui
  $null = Wait-McpSaved 'enabled: true' 8000 "MCP re-enabled"
  $httpEnabled = Wait-Until {
    $h = Get-McpHttpStatus
    if ($h.enabled -eq $true -and $h.state -eq "stopped") { $h } else { $null }
  } 8000 "Core mcp_http enabled/stopped"
  Check ($httpEnabled.enabled -eq $true) "enabled=true restored (auto_start stays off)"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] permissions default allow/deny segments"
  Click-McpTab $Ui "permissions"
  Click-Rel $Ui.SegmentAllow.X $Ui.SegmentAllow.Y
  Start-Sleep -Milliseconds 180
  Click-McpSave $Ui
  $savedDefaultAllow = Wait-McpSaved 'default: allow' 8000 "default allow"
  Check ($savedDefaultAllow.data.content -match "default: allow") "allow segment persisted permissions.default: allow"
  Click-Rel $Ui.SegmentDeny.X $Ui.SegmentDeny.Y
  Start-Sleep -Milliseconds 180
  Click-McpSave $Ui
  $savedDefaultDeny = Wait-McpSaved 'default: deny' 8000 "default deny"
  Check ($savedDefaultDeny.data.content -match "default: deny") "deny segment persisted permissions.default: deny"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] tools list Core warning diagnostic (unknown tool)"
  Set-McpInput $Ui 1 "session_open, made_up_tool"
  Click-McpSave $Ui
  $savedUnknownTool = Wait-McpSaved "made_up_tool" 8000 "unknown tool saved"
  Check ($savedUnknownTool.data.content -match "made_up_tool") "tools.allow edit persisted"
  $diagUnknown = Wait-Until {
    $v = Invoke-Cli @("profile", "validate", "global")
    $hit = @($v.data | Where-Object { $_.code -match "mcp_unknown_tool" -and $_.severity -eq "warning" })
    if ($hit.Count -ge 1) { $hit } else { $null }
  } 6000 "Core unknown-tool warning"
  # Wait-Until unrolls a single diagnostic object out of the pipeline; wrap it
  # again before checking Count.
  Check (@($diagUnknown).Count -ge 1) "Core profile.validate emits mcp_unknown_tool warning"
  Start-Sleep -Milliseconds 400
  Shot "mcp-permissions-core-warning"
  Set-McpInput $Ui 1 "session_open, session_input"
  Click-McpSave $Ui
  $null = Wait-McpSaved 'allow: \[session_open, session_input\]' 8000 "tools allow restored"
  $diagClear = Wait-Until {
    $v = Invoke-Cli @("profile", "validate", "global")
    $hit = @($v.data | Where-Object { $_.code -match "mcp_unknown_tool" })
    if ($hit.Count -eq 0) { $v } else { $null }
  } 6000 "Core warning cleared"
  Check ($null -ne $diagClear) "Core warning cleared after restoring tools.allow"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][mcp] reopen tabs/page reloads saved values from Core"
  Click-McpTab $Ui "basic"
  Start-Sleep -Milliseconds 350
  $basicSavedHash = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Click-McpTab $Ui "access"
  Click-McpTab $Ui "basic"
  $basicTabHash = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($basicTabHash -eq $basicSavedHash) "switching tabs away and back keeps the Basic tab render"
  Click-Rel $S.NavX $S.Nav["plugins"]
  Start-Sleep -Milliseconds 400
  Open-SettingsPage "mcp"
  Start-Sleep -Milliseconds 350
  $basicReloadedHash = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($basicReloadedHash -eq $basicSavedHash) "leaving and reopening MCP reloads saved values into the form"
  Shot "mcp-reloaded"

  $finalVal = Invoke-Cli @("profile", "validate", "global")
  $finalErrs = @($finalVal.data | Where-Object { $_.severity -eq "error" })
  Check ($finalErrs.Count -eq 0) "final Core profile.validate global has no errors"
  $finalContent = (Get-GlobalDoc).content
  Check ($finalContent -match "# e2e-global-comment") "YAML comments preserved through all MCP saves"
  $finalHttp = Get-McpHttpStatus
  Check ($finalHttp.auto_start -eq $false -and $finalHttp.state -eq "stopped") "final Core mcp_http listener remains stopped"
  Shot "mcp-final"

  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  $afterEsc = Get-Sessions
  Check ($afterEsc.data.Count -ge 1) "Esc closes settings after MCP checks and keeps sessions"
}
