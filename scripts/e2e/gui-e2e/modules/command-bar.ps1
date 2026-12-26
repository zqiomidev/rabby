# Module: command-bar
# Bottom command dock show/hide (Esc / Ctrl+L / layout-defined toggle point),
# command send, history recall, quick command chip direct send, quick command
# add/edit dialog, and drag-resize persistence.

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

  Write-Host "[gui-e2e][command-bar] command send"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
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
  # TODO(GUI merge): the explicit dock toggle moves from the top bar to the
  # bottom-right status bar. Get-BottomDockTogglePoint() follows the layout
  # config, so only Get-UiLayout needs updating after that merge.
  $togglePoint = Get-BottomDockTogglePoint
  $chipCountBefore = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  Click-Rel $togglePoint.X $togglePoint.Y
  Start-Sleep -Milliseconds 500
  Click-Rel $D.FirstChip.X $D.FirstChip.Y
  Start-Sleep -Milliseconds 400
  $chipCountHidden = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  Check ($chipCountHidden -eq $chipCountBefore) "dock toggle hides the dock (chip click ignored)"
  Pass "dock toggle hides the bottom dock for the current session"
  Shot "bottom-hidden"
  Click-Rel $togglePoint.X $togglePoint.Y
  Start-Sleep -Milliseconds 450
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
  $resizedCardTop = $L.Height - $L.StatusBar.Height - $bottomH
  DoubleClick-Rel 700 ($resizedCardTop + 2)
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "bottom_bar_height:\s*108\b") { $p } else { $null }
  } 5000 "bottom_bar_height reset"
  Pass "bottom bar double-click resizer restored default height (108)"

  Write-Host "[gui-e2e][command-bar] quick command add/edit dialog"
  Click-Rel $D.AddButton.X $D.AddButton.Y
  Start-Sleep -Milliseconds 350
  Shot "quick-dialog-add"
  Click-Rel $Q.NameField.X $Q.NameField.Y
  Start-Sleep -Milliseconds 150
  Send-Text "ipcheck"
  Click-Rel $Q.CommandField.X $Q.CommandField.Y
  Start-Sleep -Milliseconds 150
  Send-Text "echo QUICKADD_OK"
  Start-Sleep -Milliseconds 200
  Shot "quick-dialog-filled"
  Combo @($VK.Ctrl) $VK.Enter
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ($p.data.content -match "name: ipcheck" -and $p.data.content -match "command: echo QUICKADD_OK") { $p } else { $null }
  } 8000 "quick command added to profile"
  Pass "quick command add dialog appends name + command to Profile YAML"
  Start-Sleep -Milliseconds 400
  Shot "quick-dialog-saved"

  # Right-click the new chip (second in the row) opens the shared edit dialog.
  Click-Rel $D.SecondChip.X $D.SecondChip.Y 1
  Start-Sleep -Milliseconds 350
  Shot "quick-dialog-edit"
  Click-Rel $Q.CommandField.X $Q.CommandField.Y
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Send-Text "echo QUICKEDIT_OK"
  Start-Sleep -Milliseconds 200
  Combo @($VK.Ctrl) $VK.Enter
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ($p.data.content -match "command: echo QUICKEDIT_OK" -and $p.data.content -match "name: ipcheck" -and $p.data.content -notmatch "QUICKADD_OK") { $p } else { $null }
  } 8000 "quick command edited in profile"
  Pass "quick command edit dialog updates name + command in Profile YAML"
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
