# Module: workspace
# New default terminal (+), second session via selector, tab focus sync
# (Ctrl+1/2, Alt+1/2), active-tab input routing, close/fallback, and
# Ctrl+Shift+T using the configured default terminal.
#
# Note: the old selector right-click "set as default terminal" entry is gone.
# Setting the default terminal lives in Settings -> Connections (covered by the
# connections module); here we verify that the configured default_profile from
# global.yaml is honored by + / Ctrl+Shift+T.

function Invoke-GuiE2EWorkspace {
  $L = Get-UiLayout
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened configured default profile gui-local ($sid1)"
  Check ($startup.focused_session_id -eq $sid1) "startup session is focused"

  Write-Host "[gui-e2e][workspace] + button opens a new default terminal"
  Click-E2EUiaId "new-default-tab" 4000 | Out-Null
  $plusSessions = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 2) { $s } else { $null }
  } 10000 "plus opened default terminal"
  $sidPlus = ($plusSessions.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  Check ([bool]$sidPlus) "+ button opened a new default terminal ($sidPlus)"
  $plusProfile = ($plusSessions.data | Where-Object { $_.id -eq $sidPlus }).profile_id
  Check ($plusProfile -eq "gui-local") "+ button used configured default profile gui-local"
  Check ($plusSessions.focused_session_id -eq $sidPlus) "+ session became focus"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterPlusClose = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -eq 1) { $s } else { $null }
  } 8000 "closing + session"
  Check ($afterPlusClose.focused_session_id -eq $sid1) "closing + session falls back to startup session"
  Start-Sleep -Milliseconds 300

  Write-Host "[gui-e2e][workspace] selector opens a second session"
  Click-E2EUiaId "open-profile-picker" 4000 | Out-Null
  Start-Sleep -Milliseconds 600
  Shot "picker-open"
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Shot "picker-filtered"
  Key $VK.Enter
  $sessions2 = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 2) { $s } else { $null }
  } 12000 "second session"
  $sid2 = ($sessions2.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  Check ([bool]$sid2) "selector opened second session $sid2"
  Check ($sessions2.focused_session_id -eq $sid2) "second session became focus"
  Start-Sleep -Milliseconds 600
  Shot "two-tabs"

  Write-Host "[gui-e2e][workspace] tab shortcuts keep Core focus in sync"
  Combo @($VK.Ctrl) ([byte][char]'1')
  Start-Sleep -Milliseconds 500
  $after1 = Get-Sessions
  Check ($after1.focused_session_id -eq $sid1) "Ctrl+1 switch makes first tab Core focus"
  Combo @($VK.Ctrl) ([byte][char]'2')
  Start-Sleep -Milliseconds 500
  $after2 = Get-Sessions
  Check ($after2.focused_session_id -eq $sid2) "Ctrl+2 switch makes second tab Core focus"
  Combo @($VK.Alt) ([byte][char]'1')
  Start-Sleep -Milliseconds 500
  $alt1 = Get-Sessions
  Check ($alt1.focused_session_id -eq $sid1) "Alt+1 switch makes first tab Core focus"
  Combo @($VK.Alt) ([byte][char]'2')
  Start-Sleep -Milliseconds 500
  $alt2 = Get-Sessions
  Check ($alt2.focused_session_id -eq $sid2) "Alt+2 switch makes second tab Core focus"
  Shot "tab2-active"

  Write-Host "[gui-e2e][workspace] input routed to active tab only"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 250
  Send-Text "set T=TAB2M"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  Send-Text "echo %T%_99"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid2, "--text", "TAB2M_99", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "tab2 focused output" | Out-Null
  $snap1 = Invoke-Cli @("session", "snapshot", $sid1)
  Check (-not ($snap1.data.text -match "TAB2M_99")) "focused tab input did not leak to other tab"
  Pass "input/output routed to active tab $sid2 only"

  Write-Host "[gui-e2e][workspace] close tabs with fallback"
  Combo @($VK.Ctrl) ([byte][char]'1')
  Start-Sleep -Milliseconds 400
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterClose1 = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -eq 1) { $s } else { $null }
  } 8000 "one session after close"
  $remaining = $afterClose1.data[0].id
  Check ($remaining -eq $sid2) "Ctrl+W closed active tab ($sid1)"
  Check ($afterClose1.focused_session_id -eq $remaining) "focus fell back to remaining session $remaining"
  Shot "one-tab"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterClose2 = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -eq 0) { $s } else { $null }
  } 8000 "no sessions after closing last"
  Check ($afterClose2.focused_session_id -eq $null) "focus cleared after closing last session"
  Shot "empty-after-close"

  Write-Host "[gui-e2e][workspace] Ctrl+Shift+T opens configured default terminal"
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'T')
  $shortcutOpened = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 10000 "new tab shortcut opened default profile"
  Check ($shortcutOpened.data[0].profile_id -eq "gui-local") "Ctrl+Shift+T opened configured default profile gui-local"
  Check ($shortcutOpened.focused_session_id -eq $shortcutOpened.data[0].id) "Ctrl+Shift+T session is focused"
  Shot "default-terminal-shortcut"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $null = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -eq 0) { $s } else { $null }
  } 8000 "closed default-test session"
  Pass "configured default terminal is honored by new-tab shortcut"
}
