# Module: status-bar
# Status-bar right-side layout/order screenshot + position assertions, recording
# toggle (builtin logging plugin status segment), dock-toggle segment
# (builtin command-bar plugin status segment), and reconnect button (rightmost).
#
# Right-side order (left -> right, status_bar.rs):
#   [plugin more (external toolbar actions only)] -> [dock toggle 72]
#   -> [record 64] -> [reconnect 64, rightmost]
# Segment centers are derived from Get-UiLayout().StatusBar.Segments; the two
# builtin plugin segments (dock-toggle, record) and reconnect are verified by
# real clicks/behavior below.

function Invoke-GuiE2EStatusBar {
  $L = Get-UiLayout
  $S = $L.StatusBar
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"
  Shot "status-bar"

  Write-Host ("[gui-e2e][status-bar] right-side segment order (left -> right): " + ($S.Order -join ", "))
  Check (($S.Order -join ",") -eq "dock-toggle,record,reconnect") "status-bar action order is dock-toggle, record, reconnect (reconnect rightmost)"
  Check ($S.Segments.ContainsKey("dock-toggle") -and $S.Segments.ContainsKey("record") -and $S.Segments.ContainsKey("reconnect")) "status-bar layout defines dock-toggle, record and reconnect segments"
  Check (-not $L.TopBar.ContainsKey("BottomDockToggle")) "top bar no longer exposes a bottom-dock toggle"
  Check (($S.DockToggle.X -lt $S.Record.X) -and ($S.Record.X -lt $S.Reconnect.X)) "right-side segments are strictly ordered left -> right: dock-toggle < record < reconnect"
  Check ($S.Reconnect.X -eq ($L.Width - 32)) "reconnect segment is rightmost (center = width - 32)"
  Check ($S.Record.X -eq ($L.Width - 64 - 32)) "record segment sits immediately left of reconnect (64px wide)"
  Check ($S.DockToggle.X -eq ($L.Width - 64 - 64 - 36)) "dock-toggle segment sits immediately left of record (72px wide)"
  Check (($S.Reconnect.X -gt ($L.Width / 2)) -and ($S.Record.X -gt ($L.Width / 2)) -and ($S.DockToggle.X -gt ($L.Width / 2))) "status-bar action segments are right-aligned"
  Write-Host ("  dock-toggle=({0},{1}) record=({2},{3}) reconnect=({4},{5})" -f $S.DockToggle.X, $S.DockToggle.Y, $S.Record.X, $S.Record.Y, $S.Reconnect.X, $S.Reconnect.Y)

  Write-Host "[gui-e2e][status-bar] recording toggle (logging plugin status segment)"
  Test-StatusRecordingToggle -SessionId $sid1 -Marker "GUI_REC_MARKER_SB" -Point $S.Record -ShotPrefix "status-"

  Write-Host "[gui-e2e][status-bar] dock-toggle segment toggles the bottom command dock"
  # The dock starts hidden; the status-bar dock-toggle (command-bar plugin
  # segment) reveals it and hides it again, while reconnect stays rightmost.
  $dockRegion = @{ X = 40; Y = $L.BottomDock.CardTop + 14; W = 360; H = 70 }
  $dockHiddenHash = Get-RegionHash $dockRegion.X $dockRegion.Y $dockRegion.W $dockRegion.H
  $dockShown = Click-Until -Point $S.DockToggle -Attempts 3 -TimeoutMs 2500 -What "status-bar dock toggle show dock" -Cond {
    $h = Get-RegionHash $dockRegion.X $dockRegion.Y $dockRegion.W $dockRegion.H
    if ($h -ne $dockHiddenHash) { $h } else { $null }
  }
  Start-Sleep -Milliseconds 150
  Shot "status-dock-shown"
  Check ($null -ne $dockShown) "dock-toggle segment shows the bottom command dock"
  $dockRestored = Click-Until -Point $S.DockToggle -Attempts 3 -TimeoutMs 2500 -What "status-bar dock toggle hide dock" -Cond {
    $h = Get-RegionHash $dockRegion.X $dockRegion.Y $dockRegion.W $dockRegion.H
    if ($h -eq $dockHiddenHash) { "hidden" } else { $null }
  }
  Start-Sleep -Milliseconds 150
  Shot "status-dock-hidden"
  Check ($null -ne $dockRestored) "dock-toggle segment hides the bottom command dock again (per-session state)"
  Pass "status-bar dock-toggle segment shows/hides the command dock"

  Write-Host "[gui-e2e][status-bar] reconnect button (rightmost segment)"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Release-Mods
  Disable-Ime
  Type-Ascii "exit"
  Key $VK.Enter
  $disc = Wait-Until {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $sid1 -and $_.state -eq "Disconnected" }
    if ($hit) { $s } else { $null }
  } 10000 "session disconnected after exit"
  Check ([bool]($disc.data | Where-Object { $_.id -eq $sid1 })) "local process exit shows Disconnected (session kept)"
  Start-Sleep -Milliseconds 400
  Shot "status-disconnected"
  $reconnected = Click-Until -Point $S.Reconnect -Attempts 3 -TimeoutMs 5000 -What "status-bar reconnect" -Cond {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $sid1 -and $_.state -eq "Connected" }
    if ($hit) { $s } else { $null }
  }
  if ($null -eq $reconnected) { Fail "timed out waiting for session reconnected from status bar" }
  Check ($reconnected.data.Count -eq 1) "reconnect did not create a new session"
  Check ([bool]($reconnected.data | Where-Object { $_.id -eq $sid1 })) "status-bar reconnect kept the same session id $sid1"
  Start-Sleep -Milliseconds 500
  Shot "status-reconnected"
  Pass "status-bar reconnect button reconnects the active session"
}
