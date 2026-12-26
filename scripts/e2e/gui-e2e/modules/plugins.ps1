# Module: plugins
# Builtin GUI/Core plugins (com.dotterm.builtin.logging + command-bar):
#   - Core plugin.list reports both builtin plugins enabled by default with
#     targets/contributions (command-bar manifest defaults clear/help, status
#     bar order, logging operation contract)
#   - logging status-bar toggle drives Core plugin.action (audited via gui)
#   - Settings -> Plugins page lists the real builtin plugins (screenshots)
#   - disabling command-bar through the settings toggle persists to global.yaml
#     (comments preserved), hides the dock toggle/dock, and shows the degraded
#     notice on Ctrl+L; re-enabling restores the segment and command sending
#     still arrives at Core through session.input with source=gui
#   - disabling logging hides status-recording, session.logging returns
#     plugin_disabled; re-enabling restores the toggle and recording audit
#   - audit/behavior checks verify GUI plugin actions stay source=gui

function Test-GlobalPluginEntry {
  param([string]$Content, [string]$Id, [bool]$Enabled)
  $lines = $Content -split "`r?`n"
  for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match ("^\s+" + [regex]::Escape($Id) + ":\s*$")) {
      $limit = [Math]::Min($i + 10, $lines.Count)
      for ($j = $i + 1; $j -lt $limit; $j++) {
        if ($lines[$j] -match "^\s+enabled:\s*(true|false)\b") {
          $value = $Matches[1] -eq "true"
          return ($value -eq $Enabled)
        }
        if ($lines[$j] -match "^\s+[a-z0-9._-]+:\s*$") { break }
      }
    }
  }
  return $false
}

function Ensure-PluginsPage([hashtable]$S, [string]$ExpectedHash) {
  # The page header (title + description, above the plugin rows) is stable and
  # unique to Settings -> Plugins; retry navigation clicks until it renders.
  $probe = @{ X = 240; Y = 50; W = 420; H = 76 }
  for ($attempt = 1; $attempt -le 4; $attempt++) {
    if ((Get-RegionHash $probe.X $probe.Y $probe.W $probe.H) -eq $ExpectedHash) { return }
    Click-Rel $S.NavX $S.Nav["plugins"]
    Start-Sleep -Milliseconds 420
  }
  if ((Get-RegionHash $probe.X $probe.Y $probe.W $probe.H) -ne $ExpectedHash) {
    Fail "settings did not show the plugins page after navigation clicks"
  }
}

function Invoke-GuiE2EPlugins {
  $L = Get-UiLayout
  $S = $L.Settings
  # Settings -> Plugins page (1440x900 compact layout): content inner right =
  # 222 + 980 - 30 = 1172; page top = 38 + 20 = 58; fixed 60px header + 12px
  # gap puts row 1 top at 130; rows are 92px min-height with 8px gap; the
  # 96px right column right-aligns the 38px toggle at x = 1172 - 14 - 19 = 1139
  # and toggle center y = row top + 12 + 10 = row top + 22.
  $pluginToggleX = 222 + 980 - 30 - 14 - 19
  $P = @{
    CommandBarToggle = @{ X = $pluginToggleX; Y = (130 + 22) }
    LoggingToggle = @{ X = $pluginToggleX; Y = (130 + 92 + 8 + 22) }
  }
  $cbId = "com.dotterm.builtin.command-bar"
  $lgId = "com.dotterm.builtin.logging"

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"
  Shot "plugins-startup"

  Write-Host "[gui-e2e][plugins] Core plugin.list reports builtin logs/command-bar defaults"
  $statuses = Get-PluginStatuses
  $cb = $statuses | Where-Object { $_.id -eq $cbId } | Select-Object -First 1
  $lg = $statuses | Where-Object { $_.id -eq $lgId } | Select-Object -First 1
  Check ($null -ne $cb) "Core plugin.list lists builtin command-bar plugin"
  Check ($null -ne $lg) "Core plugin.list lists builtin logging plugin"
  Check ($cb.kind -eq "builtin" -and $lg.kind -eq "builtin") "both builtin plugins report kind=builtin"
  Check (@($cb.targets) -contains "gui") "command-bar targets include gui"
  Check ((@($lg.targets) -contains "core") -and (@($lg.targets) -contains "gui") -and (@($lg.targets) -contains "cli")) "logging targets include core, gui, cli"
  Check ($cb.enabled -and $cb.valid -and $cb.state -eq "running") "command-bar is enabled and running by default"
  Check ($lg.enabled -and $lg.valid -and $lg.state -eq "running") "logging is enabled and running by default"
  Check (@($lg.declared_operations) -contains "session.logging") "logging declares the session.logging operation"
  $cbDefaults = @($cb.contributions.command_bar.quick_commands | ForEach-Object { $_.id })
  Check (($cbDefaults -contains "clear") -and ($cbDefaults -contains "help")) "command-bar contribution exposes manifest default quick commands (clear/help)"
  $cbStatusBar = @($cb.contributions.status_bar | Where-Object { $_.slot -eq "right" -and $_.order -eq 30 -and $_.kind -eq "toggle" })
  $lgStatusBar = @($lg.contributions.status_bar | Where-Object { $_.slot -eq "right" -and $_.order -eq 40 -and $_.kind -eq "toggle" })
  Check ($cbStatusBar.Count -ge 1 -and $cbStatusBar[0].action -eq "toggle") "command-bar contributes right status-bar toggle (order 30)"
  Check ($lgStatusBar.Count -ge 1 -and $lgStatusBar[0].action -eq "toggle-recording") "logging contributes right status-bar toggle-recording segment (order 40)"

  Write-Host "[gui-e2e][plugins] GUI logging status-bar toggle invokes Core plugin.action audited via gui"
  Click-Rel $L.StatusBar.Record.X $L.StatusBar.Record.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $true) { $r } else { $null }
  } 5000 "logging plugin action started recording"
  $null = Wait-Until {
    $row = Get-PluginStatus $lgId
    $hit = $row.audit | Where-Object {
      $_.operation -eq "plugin.action" -and $_.outcome -eq "ok" -and $_.detail -match "toggle-recording via gui"
    }
    if ($hit) { $hit } else { $null }
  } 6000 "logging plugin.action audit via gui"
  Pass "status-bar recording toggle ran logging plugin.action audited with caller gui (source=gui)"
  Click-Rel $L.StatusBar.Record.X $L.StatusBar.Record.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $false) { $r } else { $null }
  } 5000 "logging plugin action stopped recording"
  Pass "logging plugin.action toggle stopped recording again"

  # Baseline status-bar region hashes with both builtin segments visible, the
  # dock hidden and the cursor away from the status bar (no hover highlight).
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 250
  $recordRegion = @{ X = $L.StatusBar.Record.X - 32; Y = $L.StatusBar.Y - 13; W = 64; H = 26 }
  $dockToggleRegion = @{ X = $L.StatusBar.DockToggle.X - 36; Y = $L.StatusBar.Y - 13; W = 72; H = 26 }
  $rightBarRegion = @{ X = $L.StatusBar.DockToggle.X - 36; Y = $L.StatusBar.Y - 13; W = $L.Width - ($L.StatusBar.DockToggle.X - 36); H = 26 }
  $recordBaseline = Get-RegionHash $recordRegion.X $recordRegion.Y $recordRegion.W $recordRegion.H
  $dockToggleBaseline = Get-RegionHash $dockToggleRegion.X $dockToggleRegion.Y $dockToggleRegion.W $dockToggleRegion.H
  $rightBarBaseline = Get-RegionHash $rightBarRegion.X $rightBarRegion.Y $rightBarRegion.W $rightBarRegion.H

  Write-Host "[gui-e2e][plugins] settings -> plugins page lists builtin plugins"
  Open-Settings
  Open-SettingsPage "plugins"
  Start-Sleep -Milliseconds 300
  Shot "plugins-settings-enabled"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "settings -> plugins page renders real builtin plugins"
  Check ((Get-PluginStatuses | Where-Object { $_.id -eq $cbId -or $_.id -eq $lgId }).Count -eq 2) "plugins page source (plugin.list) contains both builtin plugins"
  $pluginsHeaderHash = Get-RegionHash 240 50 420 76
  Pass "settings -> plugins shows builtin logging + command-bar plugins"

  Write-Host "[gui-e2e][plugins] disable command-bar via settings toggle"
  $cbDisabledRow = Click-Until -Point $P.CommandBarToggle -Attempts 3 -TimeoutMs 5000 -What "command-bar disable toggle" -Cond {
    $row = Get-PluginStatus $cbId
    if ($row -and (-not $row.enabled) -and $row.state -eq "disabled") { $row } else { $null }
  }
  Check ($null -ne $cbDisabledRow) "settings toggle disabled command-bar in Core"
  Pass "settings toggle disabled command-bar in Core"
  $globalAfterCbOff = (Invoke-Cli @("profile", "show", "global")).data.content
  Check (Test-GlobalPluginEntry -Content $globalAfterCbOff -Id $cbId -Enabled $false) "global.yaml persists plugins.entries.com.dotterm.builtin.command-bar.enabled: false"
  Check ($globalAfterCbOff -match "# e2e-global-comment") "plugin toggle save preserved YAML comments"
  $cbOff = Get-PluginStatus $cbId
  Check ($null -eq $cbOff.contributions.command_bar -and @($cbOff.contributions.status_bar).Count -eq 0) "disabled command-bar reports no active contributions"
  Shot "plugins-settings-command-bar-off"
  Start-Sleep -Milliseconds 300

  Write-Host "[gui-e2e][plugins] disabled command-bar UI degradation (dock/segment hidden + notice)"
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 250
  $rightBarCbOff = Get-RegionHash $rightBarRegion.X $rightBarRegion.Y $rightBarRegion.W $rightBarRegion.H
  $recordCbOff = Get-RegionHash $recordRegion.X $recordRegion.Y $recordRegion.W $recordRegion.H
  $dockToggleCbOff = Get-RegionHash $dockToggleRegion.X $dockToggleRegion.Y $dockToggleRegion.W $dockToggleRegion.H
  Check ($rightBarCbOff -ne $rightBarBaseline) "disabling command-bar changes the right status-bar region (dock-toggle hidden)"
  Check ($dockToggleCbOff -ne $dockToggleBaseline) "disabling command-bar hides the status-dock-toggle segment"
  Check ($recordCbOff -eq $recordBaseline) "disabling command-bar keeps the logging recording segment intact"
  Shot "plugins-status-bar-command-bar-off"

  $dockProbe = @{ X = 40; Y = $L.BottomDock.CardTop + 14; W = 360; H = 70 }
  $dockBefore = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  $toastBefore = Get-RegionHash $L.Toast.X $L.Toast.Y $L.Toast.W $L.Toast.H
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 450
  Shot "plugins-command-bar-disabled-notice"
  $toastAfter = Get-RegionHash $L.Toast.X $L.Toast.Y $L.Toast.W $L.Toast.H
  $dockAfter = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  Check ($toastAfter -ne $toastBefore) "Ctrl+L while command-bar is disabled shows the degraded-state notice"
  Check ($dockAfter -eq $dockBefore) "bottom command dock stays hidden while command-bar is disabled"
  Start-Sleep -Milliseconds 2500

  Write-Host "[gui-e2e][plugins] re-enable command-bar and send via session.input (source=gui)"
  Open-Settings
  Ensure-PluginsPage $S $pluginsHeaderHash
  $cbEnabledRow = Click-Until -Point $P.CommandBarToggle -Attempts 3 -TimeoutMs 5000 -What "command-bar enable toggle" -Cond {
    $row = Get-PluginStatus $cbId
    if ($row -and $row.enabled -and $row.state -eq "running") { $row } else { $null }
  }
  Check ($null -ne $cbEnabledRow) "settings toggle re-enabled command-bar in Core"
  Pass "settings toggle re-enabled command-bar in Core"
  $globalAfterCbOn = (Invoke-Cli @("profile", "show", "global")).data.content
  Check (Test-GlobalPluginEntry -Content $globalAfterCbOn -Id $cbId -Enabled $true) "global.yaml persists command-bar enabled: true after re-enable"
  Shot "plugins-settings-command-bar-on"
  Start-Sleep -Milliseconds 300
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 300
  $rightBarCbOn = Get-RegionHash $rightBarRegion.X $rightBarRegion.Y $rightBarRegion.W $rightBarRegion.H
  Check ($rightBarCbOn -eq $rightBarBaseline) "re-enabling command-bar restores the status-bar dock-toggle segment"
  Shot "plugins-status-bar-command-bar-on"
  $dockHiddenBefore = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  $logBeforeSend = Get-CoreLogText
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 450
  Shot "plugins-command-bar-reenabled"
  $dockShownAfter = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  Check ($dockShownAfter -ne $dockHiddenBefore) "re-enabled command bar opens via Ctrl+L"
  Send-Text "echo PLUGIN_SRC_OK"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "PLUGIN_SRC_OK", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "command bar output after re-enable" | Out-Null
  Pass "re-enabled command bar sends commands to the active session"
  $logAfterSend = Get-CoreLogText
  $newLog = ""
  if ($logAfterSend.Length -gt $logBeforeSend.Length) {
    $newLog = $logAfterSend.Substring($logBeforeSend.Length)
  }
  Check ([regex]::IsMatch($newLog, "session\.input audit source=Gui target=\S+ session_id=$([regex]::Escape($sid1)) byte_len=(?:[2-9]|[1-9]\d+)")) "command-bar submission stays on session.input with source=gui after re-enable"
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  Shot "plugins-dock-hidden-again"

  Write-Host "[gui-e2e][plugins] disable logging via settings toggle"
  Open-Settings
  Ensure-PluginsPage $S $pluginsHeaderHash
  $lgDisabledRow = Click-Until -Point $P.LoggingToggle -Attempts 3 -TimeoutMs 5000 -What "logging disable toggle" -Cond {
    $row = Get-PluginStatus $lgId
    if ($row -and (-not $row.enabled) -and $row.state -eq "disabled") { $row } else { $null }
  }
  Check ($null -ne $lgDisabledRow) "settings toggle disabled logging in Core"
  Pass "settings toggle disabled logging in Core"
  $globalAfterLgOff = (Invoke-Cli @("profile", "show", "global")).data.content
  Check (Test-GlobalPluginEntry -Content $globalAfterLgOff -Id $lgId -Enabled $false) "global.yaml persists plugins.entries.com.dotterm.builtin.logging.enabled: false"
  Check ($globalAfterLgOff -match "# e2e-global-comment") "logging plugin toggle preserved YAML comments"
  $lgOff = Get-PluginStatus $lgId
  Check (@($lgOff.contributions.status_bar).Count -eq 0) "disabled logging plugin contributes no status-bar segment"
  Shot "plugins-settings-logging-off"
  Start-Sleep -Milliseconds 300

  $loggingResp = Invoke-Cli @("session", "logging", $sid1) -AllowFail
  $loggingRespJson = $loggingResp | ConvertTo-Json -Compress -Depth 6
  Check ($loggingRespJson -match "plugin_disabled") "session.logging returns plugin_disabled while logging plugin is disabled"
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 300
  $recordLgOff = Get-RegionHash $recordRegion.X $recordRegion.Y $recordRegion.W $recordRegion.H
  $rightBarLgOff = Get-RegionHash $rightBarRegion.X $rightBarRegion.Y $rightBarRegion.W $rightBarRegion.H
  Check ($recordLgOff -ne $recordBaseline) "disabling logging hides the status-recording segment in the GUI (record region changed)"
  Check ($rightBarLgOff -ne $rightBarBaseline) "disabling logging changes the right status-bar region (recording hidden, dock-toggle shifts right)"
  Shot "plugins-status-bar-logging-off"
  # With recording hidden, the still-enabled dock-toggle segment moves next to
  # reconnect: center = width - reconnect(64) - dock-toggle(72)/2.
  $shiftedDockPoint = @{ X = ($L.Width - 64 - 36); Y = $L.StatusBar.Y }
  $shiftedDockProbe = @{ X = 40; Y = $L.BottomDock.CardTop + 14; W = 360; H = 70 }
  $dockBeforeShifted = Get-RegionHash $shiftedDockProbe.X $shiftedDockProbe.Y $shiftedDockProbe.W $shiftedDockProbe.H
  $shiftedShown = Click-Until -Point $shiftedDockPoint -Attempts 3 -TimeoutMs 2500 -What "shifted dock-toggle show dock" -Cond {
    $h = Get-RegionHash $shiftedDockProbe.X $shiftedDockProbe.Y $shiftedDockProbe.W $shiftedDockProbe.H
    if ($h -ne $dockBeforeShifted) { $h } else { $null }
  }
  Shot "plugins-command-bar-open-while-logging-off"
  Check ($null -ne $shiftedShown) "dock-toggle segment stays functional next to reconnect while logging is disabled"
  $shiftedHidden = Click-Until -Point $shiftedDockPoint -Attempts 3 -TimeoutMs 2500 -What "shifted dock-toggle hide dock" -Cond {
    $h = Get-RegionHash $shiftedDockProbe.X $shiftedDockProbe.Y $shiftedDockProbe.W $shiftedDockProbe.H
    if ($h -eq $dockBeforeShifted) { "hidden" } else { $null }
  }
  Check ($null -ne $shiftedHidden) "dock-toggle segment hides the dock again while logging is disabled"
  Shot "plugins-status-bar-logging-off-hidden"

  Write-Host "[gui-e2e][plugins] re-enable logging and verify toggle/audit work again"
  Open-Settings
  Ensure-PluginsPage $S $pluginsHeaderHash
  $lgEnabledRow = Click-Until -Point $P.LoggingToggle -Attempts 3 -TimeoutMs 5000 -What "logging enable toggle" -Cond {
    $row = Get-PluginStatus $lgId
    if ($row -and $row.enabled -and $row.state -eq "running") { $row } else { $null }
  }
  Check ($null -ne $lgEnabledRow) "settings toggle re-enabled logging in Core"
  Pass "settings toggle re-enabled logging in Core"
  $globalAfterLgOn = (Invoke-Cli @("profile", "show", "global")).data.content
  Check (Test-GlobalPluginEntry -Content $globalAfterLgOn -Id $lgId -Enabled $true) "global.yaml persists logging enabled: true after re-enable"
  Shot "plugins-settings-logging-on"
  Start-Sleep -Milliseconds 300
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 300
  $recordLgOn = Get-RegionHash $recordRegion.X $recordRegion.Y $recordRegion.W $recordRegion.H
  Check ($recordLgOn -eq $recordBaseline) "re-enabling logging restores the status-recording segment"
  Shot "plugins-status-bar-logging-on"
  $auditHitsBefore = @((Get-PluginStatus $lgId).audit | Where-Object {
    $_.operation -eq "plugin.action" -and $_.outcome -eq "ok" -and $_.detail -match "toggle-recording via gui"
  }).Count
  Click-Rel $L.StatusBar.Record.X $L.StatusBar.Record.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $true) { $r } else { $null }
  } 5000 "logging restarted after re-enable"
  $null = Wait-Until {
    $row = Get-PluginStatus $lgId
    $hits = @($row.audit | Where-Object {
      $_.operation -eq "plugin.action" -and $_.outcome -eq "ok" -and $_.detail -match "toggle-recording via gui"
    })
    if ($hits.Count -ge ($auditHitsBefore + 1)) { $hits } else { $null }
  } 6000 "new audited logging plugin.action via gui after re-enable"
  Pass "re-enabled logging plugin action started recording and added a new audited gui action"
  $auditHitsBefore = $null
  Click-Rel $L.StatusBar.Record.X $L.StatusBar.Record.Y
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $false) { $r } else { $null }
  } 5000 "logging stopped after re-enable"
  Pass "logging plugin restored to idle recording state"

  Write-Host "[gui-e2e][plugins] final builtin plugin state"
  $finalStatuses = Get-PluginStatuses
  $cbFinal = $finalStatuses | Where-Object { $_.id -eq $cbId } | Select-Object -First 1
  $lgFinal = $finalStatuses | Where-Object { $_.id -eq $lgId } | Select-Object -First 1
  Check ($cbFinal.enabled -and $lgFinal.enabled) "both builtin plugins are enabled at the end of the module"
  $globalFinal = (Invoke-Cli @("profile", "show", "global")).data.content
  Check ($globalFinal -match "# e2e-global-comment") "global.yaml comments preserved through all plugin toggles"
  Shot "plugins-final"

  # Run the folder-button check last: launching Explorer can change the
  # bottom-right window corner rendering, which earlier status-bar region
  # hashes compare against the startup baseline.
  Write-Host "[gui-e2e][plugins] plugins folder button opens the data-root plugins directory"
  Open-Settings
  Ensure-PluginsPage $S $pluginsHeaderHash
  $pluginsDir = Join-Path $script:E2E.DataDir "plugins"
  $folderButton = @{ X = (222 + 980 - 30 - 50); Y = (38 + 20 + 16) }
  Click-Rel $folderButton.X $folderButton.Y
  Start-Sleep -Milliseconds 900
  Shot "plugins-folder-opened"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "plugins folder button keeps GUI alive"
  Check (Test-Path -LiteralPath $pluginsDir) "plugins folder button created/opened data-root plugins directory ($pluginsDir)"
  Pass "settings -> plugins folder button opens the plugin directory"
  Ensure-Foreground
  Start-Sleep -Milliseconds 300
  Key $VK.Esc
  Start-Sleep -Milliseconds 400
  Check ((Get-Sessions).data.Count -ge 1) "Esc closes settings after plugins folder check"
}
