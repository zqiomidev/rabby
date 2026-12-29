# Module: reconnect
# Split from the old monolithic script sections 8b-reconnect / 9 / 9b:
#   1. In-place reconnect from the status bar after local shell exit keeps the
#      session id and scrollback output.
#   2. Close GUI -> Core keeps sessions -> GUI restart adopts existing sessions
#      without duplicates.
#   3. Restart Core -> GUI reopens the recorded sessions.
#   4. Final process state + custom caption close button.

function Invoke-GuiE2EReconnect {
  $L = Get-UiLayout
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"

  Write-Host "[gui-e2e][reconnect] open second session for persistence tests"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Key $VK.Enter
  $both = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 2) { $s } else { $null }
  } 12000 "two sessions open"
  $sid2 = ($both.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  Check ([bool]$sid2) "opened gui-second session ($sid2)"
  Check ($both.focused_session_id -eq $sid2) "gui-second session is focused"
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match 'open_profiles:\s*\[[^\]]*"gui-local"[^\]]*"gui-second"[^\]]*\]') { $p } else { $null }
  } 5000 "open_profiles persisted"
  Pass "open session profiles recorded to global.yaml"
  Shot "two-sessions-open"

  Write-Host "[gui-e2e][reconnect] in-place reconnect keeps session id and history"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Release-Mods
  Disable-Ime
  Type-Ascii "set R=RECONN"
  Key $VK.Enter
  Start-Sleep -Milliseconds 300
  Type-Ascii "echo %R%_A7"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid2, "--text", "RECONN_A7", "--timeout-ms", "1000", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "reconnect pre-marker" | Out-Null
  Type-Ascii "exit"
  Key $VK.Enter
  $disc = Wait-Until {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $sid2 -and $_.state -eq "Disconnected" }
    if ($hit) { $s } else { $null }
  } 10000 "session disconnected after exit"
  Check ([bool]($disc.data | Where-Object { $_.id -eq $sid2 })) "local process exit shows Disconnected (session kept)"
  Start-Sleep -Milliseconds 400
  Shot "status-disconnected"

  $reconnectPoint = Get-StatusSegmentPoint -Id "status-reconnect" -Fallback $L.StatusBar.Reconnect
  $reconnected = Click-Until -Point $reconnectPoint -Attempts 3 -TimeoutMs 5000 -What "status-bar reconnect" -Cond {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $sid2 -and $_.state -eq "Connected" }
    if ($hit) { $s } else { $null }
  }
  if ($null -eq $reconnected) { Fail "timed out waiting for session reconnected in place" }
  Check ($reconnected.data.Count -eq 2) "reconnect did not create a new session/tab"
  Check ([bool]($reconnected.data | Where-Object { $_.id -eq $sid2 })) "reconnect kept the same session id $sid2"
  Start-Sleep -Milliseconds 500
  Shot "status-reconnected"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Type-Ascii "echo AFTER_RECONNECT_9e"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid2, "--text", "AFTER_RECONNECT_9e", "--timeout-ms", "1200", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "post-reconnect output" | Out-Null
  $recSnap = Invoke-Cli @("session", "snapshot", $sid2)
  Check ($recSnap.data.text -match "RECONN_A7") "reconnect preserved previous terminal output"
  Check ($recSnap.data.text -match "AFTER_RECONNECT_9e") "reconnected shell accepts input/output"
  Pass "status-bar reconnect reuses session id and keeps scrollback"

  Write-Host "[gui-e2e][reconnect] GUI restart attaches existing Core sessions"
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI (sessions recorded)"
  $script:E2E.CoreProc.Refresh()
  Check (-not $script:E2E.CoreProc.HasExited) "Core keeps running after GUI exits"
  Start-Sleep -Milliseconds 300

  Start-GuiWindow
  $attached = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 2) { $s } else { $null }
  } 15000 "reattached sessions after GUI restart"
  Start-Sleep -Milliseconds 1200
  $attached2 = Get-Sessions
  Check ($attached2.data.Count -eq 2) "GUI restart attached to the 2 existing Core sessions (no duplicates)"
  $profilesAttached = @($attached2.data | ForEach-Object { $_.profile_id } | Sort-Object)
  Check (($profilesAttached -join ",") -eq "gui-local,gui-second") "reattached sessions are gui-local + gui-second"
  Shot "gui-restart-attached"
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI (before Core restart)"
  Start-Sleep -Milliseconds 300

  Write-Host "[gui-e2e][reconnect] Core restart restores recorded sessions"
  Restart-CoreProcess
  Start-GuiWindow
  $restored = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 2) { $s } else { $null }
  } 20000 "sessions restored after Core restart"
  Start-Sleep -Milliseconds 1000
  $restored2 = Get-Sessions
  Check ($restored2.data.Count -eq 2) "GUI reopened the 2 recorded sessions after Core restart"
  $profilesRestored = @($restored2.data | ForEach-Object { $_.profile_id } | Sort-Object)
  Check (($profilesRestored -join ",") -eq "gui-local,gui-second") "restored sessions are gui-local + gui-second"
  Check ([bool]$restored2.focused_session_id) "restored sessions have a focused session"
  Shot "restored-after-core-restart"

  Write-Host "[gui-e2e][reconnect] final process state + custom close button"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "GUI process still alive after reconnect chain"
  $script:E2E.CoreProc.Refresh()
  Check (-not $script:E2E.CoreProc.HasExited) "Core process still alive"
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI"
  Start-Sleep -Milliseconds 300
  $script:E2E.CoreProc.Refresh()
  Check (-not $script:E2E.CoreProc.HasExited) "Core keeps running after GUI exits"

  Write-Host "[gui-e2e][reconnect] closing GUI with exit_daemon_on_gui_close=true stops Core"
  Start-GuiWindow
  $null = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 15000 "startup session for exit-daemon toggle"
  Ensure-Foreground
  Open-Settings
  Open-SettingsPage "general"
  Click-E2EUiaId "settings-general-exit-daemon" 4000 | Out-Null
  $savedExitDaemon = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "exit_daemon_on_gui_close:\s*true") { $p } else { $null }
  } 5000 "exit_daemon_on_gui_close saved true"
  Check ($null -ne $savedExitDaemon) "settings toggle saves app.exit_daemon_on_gui_close: true"
  Ensure-Foreground
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI with default shutdown enabled"
  $coreExited = Wait-For {
    $script:E2E.CoreProc.Refresh()
    if ($script:E2E.CoreProc.HasExited) { $true } else { $null }
  } 6000
  Check ([bool]$coreExited) "Core daemon exits gracefully after closing GUI (exit_daemon_on_gui_close=true)"
}
