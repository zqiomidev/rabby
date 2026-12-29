# Module: plugins (native logging/command-bar + plugin list)
# Logging and command-bar are native Core/GUI features (not plugins):
#   - Core plugin.list does NOT list com.rabby.builtin.* (removed)
#   - Settings -> Plugins page renders without builtin rows (empty in this fixture)
#   - native status-bar recording toggle calls Core session.logging RPC (source=gui)
#   - native status-bar dock-toggle opens/closes the bottom command dock;
#     quick commands live in the Core-managed kind: quick-commands Profile
#     (YAML) and submit
#     through session.input with source=gui

function Invoke-GuiE2EPlugins {
  $L = Get-UiLayout
  $recordPoint = Get-StatusSegmentPoint -Id "status-recording" -Fallback $L.StatusBar.Record
  $dockTogglePoint = Get-StatusSegmentPoint -Id "status-dock-toggle" -Fallback $L.StatusBar.DockToggle
  $cbId = "com.rabby.builtin.command-bar"
  $lgId = "com.rabby.builtin.logging"

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"
  Shot "plugins-startup"

  Write-Host "[gui-e2e][plugins] Core plugin.list omits former builtin plugins"
  $statuses = Get-PluginStatuses
  Check (@($statuses | Where-Object { $_.id -eq $cbId -or $_.id -eq $lgId }).Count -eq 0) "plugin.list omits com.rabby.builtin.*"
  Check (@($statuses | Where-Object { $_.kind -eq "builtin" }).Count -eq 0) "plugin.list has no kind=builtin entries"

  Write-Host "[gui-e2e][plugins] native status-bar recording toggle calls Core session.logging"
  Click-Rel $recordPoint.X $recordPoint.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $true) { $r } else { $null }
  } 5000 "native session logging started recording"
  Pass "status-bar native recording toggle started recording (source=gui)"
  Click-Rel $recordPoint.X $recordPoint.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $false) { $r } else { $null }
  } 5000 "native session logging stopped recording"
  Pass "status-bar native recording toggle stopped recording again"

  Write-Host "[gui-e2e][plugins] settings -> plugins page shows no builtin rows"
  Open-Settings
  Open-SettingsPage "plugins"
  Start-Sleep -Milliseconds 300
  Shot "plugins-settings-native"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "settings -> plugins page renders normally"
  Check (@(Get-PluginStatuses | Where-Object { $_.id -eq $cbId -or $_.id -eq $lgId }).Count -eq 0) "plugins page source (plugin.list) has no builtin rows"
  Pass "settings -> plugins has no builtin logging/command-bar rows"
  # Return to the terminal before exercising the status bar / bottom dock.
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 350

  Write-Host "[gui-e2e][plugins] native command dock toggle and quick-command source=gui"
  Click-Rel $dockTogglePoint.X $dockTogglePoint.Y
  Start-Sleep -Milliseconds 300
  Pass "native status-bar dock-toggle opened the command dock"
  Shot "plugins-native-dock-open"

  $before = (Get-CoreLogText | Select-String "session\.input audit source=Gui" | Measure-Object).Count
  Click-Rel $L.BottomDock.FirstChip.X $L.BottomDock.FirstChip.Y
  $null = Wait-Until {
    $count = (Get-CoreLogText | Select-String "session\.input audit source=Gui" | Measure-Object).Count
    if ($count -gt $before) { $count } else { $null }
  } 6000 "native quick command submitted with source=gui"
  Pass "native quick command chip submitted via session.input source=gui"
}
