# Module: status-bar
# Status-bar right-side layout/order screenshot, recording toggle, and
# reconnect button.
#
# Layout note: the current GUI has [reconnect][record] right-aligned (record is
# rightmost). The planned merged layout is [command-bar toggle][record]
# [reconnect] with reconnect rightmost. Segment centers are derived from
# Get-UiLayout().StatusBar.Segments; update that list after the GUI merge and
# the behavioral checks here keep working. A future dock-toggle segment will
# also appear in Segments and can be covered additionally.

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
  Write-Host "[gui-e2e][status-bar] TODO(GUI merge): future order is dock toggle, record, reconnect (rightmost)"
  Check ($S.Segments.ContainsKey("record") -and $S.Segments.ContainsKey("reconnect")) "status-bar layout defines record and reconnect segments"
  Check (($S.Reconnect.X -gt ($L.Width / 2)) -and ($S.Record.X -gt ($L.Width / 2))) "status-bar action segments are right-aligned"
  Check ($S.Reconnect.X -ne $S.Record.X) "status-bar action segments occupy distinct positions"
  Write-Host ("  reconnect=({0},{1}) record=({2},{3})" -f $S.Reconnect.X, $S.Reconnect.Y, $S.Record.X, $S.Record.Y)

  Write-Host "[gui-e2e][status-bar] recording toggle"
  Test-StatusRecordingToggle -SessionId $sid1 -Marker "GUI_REC_MARKER_SB" -Point $S.Record -ShotPrefix "status-"

  Write-Host "[gui-e2e][status-bar] reconnect button"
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
  Click-Rel $S.Reconnect.X $S.Reconnect.Y
  $reconnected = Wait-Until {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $sid1 -and $_.state -eq "Connected" }
    if ($hit) { $s } else { $null }
  } 12000 "session reconnected from status bar"
  Check ($reconnected.data.Count -eq 1) "reconnect did not create a new session"
  Check ([bool]($reconnected.data | Where-Object { $_.id -eq $sid1 })) "status-bar reconnect kept the same session id $sid1"
  Start-Sleep -Milliseconds 500
  Shot "status-reconnected"
  Pass "status-bar reconnect button reconnects the active session"

  # TODO(GUI merge): if StatusBar.Segments gains "dock-toggle", add coverage
  # here that clicking it toggles the bottom command dock (rightmost reconnect
  # remains the revert target).
  if ($S.Segments.ContainsKey("dock-toggle")) {
    Write-Host "[gui-e2e][status-bar] dock-toggle segment present; add dock visibility assertions after UI merge"
  }
}
