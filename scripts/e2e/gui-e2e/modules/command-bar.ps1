# Module: command-bar
# Native command-bar dock (formerly com.dotterm.builtin.command-bar):
# show/hide (Esc / Ctrl+L / status-bar dock-toggle), command send via Core
# session.input (source=gui), history recall, fixture quick chip direct send,
# quick command add/edit persisted to the plugin data file
# (<data-root>/state/quick_commands.json),
# and drag-resize persistence.

function Get-E2EQuickCommands {
  $path = $script:E2E.QuickCommandsFile
  if (-not (Test-Path -LiteralPath $path)) { return @() }
  try {
    $parsed = (Get-Content -LiteralPath $path -Raw -ErrorAction Stop) | ConvertFrom-Json
    if ($null -eq $parsed) { return @() }
    if ($null -ne $parsed.groups) {
      $group = @($parsed.groups | Where-Object { $_.id -eq $parsed.default_group }) | Select-Object -First 1
      if ($null -eq $group) { $group = @($parsed.groups) | Select-Object -First 1 }
      if ($null -eq $group) { return @() }
      return @($group.commands)
    }
    return @($parsed)
  } catch {
    return @()
  }
}

function Invoke-GuiE2ECommandBar {
  $L = Get-UiLayout
  $D = $L.BottomDock
  $Q = $L.QuickDialog

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"
  Check (Test-Path -LiteralPath $script:E2E.QuickCommandsFile) "native quick_commands.json fixture exists in the isolated data root"

  Write-Host "[gui-e2e][command-bar] command send via Core session.input (source=gui)"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  $logBeforeSend = Get-CoreLogText
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 300
  Send-Text "set C=CMDBAR"
  Key $VK.Enter
  Start-Sleep -Milliseconds 400
  Send-Text "echo %C%_77ab"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "CMDBAR_77ab", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "command bar output CMDBAR_77ab" | Out-Null
  Pass "command bar sends command to focused session"
  $logAfterSend = Get-CoreLogText
  $newLog = ""
  if ($logAfterSend.Length -gt $logBeforeSend.Length) {
    $newLog = $logAfterSend.Substring($logBeforeSend.Length)
  }
  Check ([regex]::IsMatch($newLog, "session\.input audit source=Gui target=\S+ session_id=$([regex]::Escape($sid1)) byte_len=(?:[2-9]|[1-9]\d+)")) "command bar submission reached Core through session.input with source=gui (multi-byte input)"
  Shot "command-bar"

  Write-Host "[gui-e2e][command-bar] history recall + Enter resend"
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 250
  KeyExt $VK.Up
  Start-Sleep -Milliseconds 220
  KeyExt $VK.Up
  Start-Sleep -Milliseconds 220
  KeyExt $VK.Down
  Start-Sleep -Milliseconds 280
  Shot "history-recall"
  Key $VK.Enter
  Wait-Until {
    $snap = Invoke-Cli @("session", "snapshot", $sid1)
    $matches = ([regex]::Matches($snap.data.text, "CMDBAR_77ab")).Count
    if ($matches -ge 2) { $true } else { $false }
  } 10000 "history recall + Enter resend ran again" | Out-Null
  Pass "Up/Down history recall and Enter resend work"
  Shot "command-history"

  Write-Host "[gui-e2e][command-bar] Esc hides the dock for the current session"
  Send-Text "set Q=CHIP"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  $hiddenBefore = (Invoke-Cli @("session", "snapshot", $sid1)).data.text
  Click-Rel $D.FirstChip.X $D.FirstChip.Y
  Start-Sleep -Milliseconds 350
  $hiddenAfter = (Invoke-Cli @("session", "snapshot", $sid1)).data.text
  Check (([regex]::Matches($hiddenAfter, "CHIP_RESULT_CHIP")).Count -eq ([regex]::Matches($hiddenBefore, "CHIP_RESULT_CHIP")).Count) "Esc hides bottom dock (chip click ignored)"
  Pass "Esc hides the bottom command dock for the current session"
  Shot "bottom-hidden-esc"
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 300
  Pass "Ctrl+L reopens the bottom dock and focuses input"
  Shot "bottom-reopened"

  Write-Host "[gui-e2e][command-bar] quick command chip direct send"
  $snapBefore = Invoke-Cli @("session", "snapshot", $sid1)
  Check (-not ($snapBefore.data.text -match "CHIP_RESULT_CHIP")) "chip marker absent before click"
  Click-Rel $D.FirstChip.X $D.FirstChip.Y
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "CHIP_RESULT_CHIP", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "quick chip output CHIP_RESULT_CHIP" | Out-Null
  Pass "quick command chip click sent command directly"
  Shot "quick-chip"

  Write-Host "[gui-e2e][command-bar] toggle hides/restores the dock"
  # The dock toggle is the native command-bar status-bar segment
  # (status-dock-toggle). Get-BottomDockTogglePoint reads it from Get-UiLayout.
  $togglePoint = Get-BottomDockTogglePoint
  $chipCountBefore = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  $dockProbe = @{ X = 20; Y = $D.CardTop + 8; W = 300; H = 60 }
  $dockVisibleHash = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  $dockHidden = Click-Until -Point $togglePoint -Attempts 3 -TimeoutMs 2500 -What "status-dock-toggle hide dock" -Cond {
    $h = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
    if ($h -ne $dockVisibleHash) { $h } else { $null }
  }
  if ($null -eq $dockHidden) { Fail "dock toggle did not hide the command dock" }
  Click-Rel $D.FirstChip.X $D.FirstChip.Y
  Start-Sleep -Milliseconds 400
  $chipCountHidden = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  Check ($chipCountHidden -eq $chipCountBefore) "dock toggle hides the dock (chip click ignored)"
  Pass "dock toggle hides the bottom dock for the current session"
  Shot "bottom-hidden"
  $dockHiddenHash = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
  $dockShown = Click-Until -Point $togglePoint -Attempts 3 -TimeoutMs 2500 -What "status-dock-toggle show dock" -Cond {
    $h = Get-RegionHash $dockProbe.X $dockProbe.Y $dockProbe.W $dockProbe.H
    if ($h -ne $dockHiddenHash) { $h } else { $null }
  }
  if ($null -eq $dockShown) { Fail "dock toggle did not restore the command dock" }
  Click-Rel $D.FirstChip.X $D.FirstChip.Y
  Wait-Until {
    $snap = Invoke-Cli @("session", "snapshot", $sid1)
    if (([regex]::Matches($snap.data.text, "CHIP_RESULT_CHIP")).Count -le $chipCountBefore) { $null } else { $snap }
  } 8000 "show dock then click chip" | Out-Null
  Pass "dock toggle restores the bottom dock and chip sends again"

  Write-Host "[gui-e2e][command-bar] drag resize + double-click reset"
  Drag-Rel $D.Resizer.X $D.Resizer.Y 700 $D.DragTargetY
  $bottomH = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "bottom_bar_height:\s*(\d+)") {
      $h = [int]$Matches[1]
      if ($h -ge 190) { $h } else { $null }
    } else { $null }
  } 5000 "bottom_bar_height drag persisted"
  Pass "bottom bar drag resize persisted (height=$bottomH)"
  Shot "bottom-resized"
  $uiScale = $L.BottomDock.DefaultHeight / 108.0
  $resizedCardTop = $L.Height - $L.StatusBar.Height - [int]($bottomH * $uiScale)
  DoubleClick-Rel 700 ($resizedCardTop + 2)
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "bottom_bar_height:\s*108\b") { $p } else { $null }
  } 5000 "bottom_bar_height reset"
  Pass "bottom bar double-click resizer restored default height (108)"

  Write-Host "[gui-e2e][command-bar] quick command add/edit dialog (shared Dialog + native quick_commands.json)"
  Click-E2EUiaId "quick-add" 4000 | Out-Null
  Start-Sleep -Milliseconds 350
  Check ($null -ne (Wait-E2EUiaId -Id "quick-dialog-name" -TimeoutMs 4000)) "quick add opens the shared Dialog with name input"
  Shot "quick-dialog-add"
  Set-E2EUiaInput -Id "quick-dialog-name" -Value "ipcheck"
  Set-E2EUiaInput -Id "quick-dialog-command" -Value "echo QUICKADD_OK"
  Start-Sleep -Milliseconds 200
  Shot "quick-dialog-filled"
  Click-E2EUiaId "quick-dialog-save" 4000 | Out-Null
  $null = Wait-Until {
    $commands = Get-E2EQuickCommands
    $hit = $commands | Where-Object { $_.name -eq "ipcheck" -and $_.command -eq "echo QUICKADD_OK" }
    if ($hit) { $hit } else { $null }
  } 8000 "quick command added to native quick_commands.json"
  Pass "quick command add dialog writes name + command to native quick_commands.json"
  $profileAfterAdd = Invoke-Cli @("profile", "show", "gui-local")
  Check (-not ($profileAfterAdd.data.content -match "QUICKADD_OK")) "quick command add does not write to the Profile YAML"
  Start-Sleep -Milliseconds 400
  Shot "quick-dialog-saved"

  # Right-click the new chip (second in the row) opens the shared edit dialog.
  Click-Rel $D.SecondChip.X $D.SecondChip.Y 1
  Start-Sleep -Milliseconds 350
  Check ($null -ne (Wait-E2EUiaId -Id "quick-dialog-command" -TimeoutMs 4000)) "quick edit opens the shared Dialog with command input"
  Shot "quick-dialog-edit"
  Set-E2EUiaInput -Id "quick-dialog-command" -Value "echo QUICKEDIT_OK"
  Start-Sleep -Milliseconds 200
  Click-E2EUiaId "quick-dialog-save" 4000 | Out-Null
  $null = Wait-Until {
    $commands = Get-E2EQuickCommands
    $hit = $commands | Where-Object { $_.name -eq "ipcheck" -and $_.command -eq "echo QUICKEDIT_OK" }
    $old = $commands | Where-Object { $_.command -eq "echo QUICKADD_OK" }
    if ($hit -and -not $old) { $hit } else { $null }
  } 8000 "quick command edited in native quick_commands.json"
  Pass "quick command edit dialog updates name + command in native quick_commands.json"
  $profileAfterEdit = Invoke-Cli @("profile", "show", "gui-local")
  Check (-not ($profileAfterEdit.data.content -match "QUICKEDIT_OK")) "quick command edit does not write to the Profile YAML"
  Start-Sleep -Milliseconds 400
  Shot "quick-dialog-edited"
  Click-Rel $D.SecondChip.X $D.SecondChip.Y
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "QUICKEDIT_OK", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "edited quick chip output" | Out-Null
  Pass "edited quick command chip sends updated command"
}
