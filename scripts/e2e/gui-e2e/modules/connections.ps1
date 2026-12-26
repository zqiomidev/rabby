# Module: connections
# Settings -> Connections page: grouped list + filter screenshots, New modal
# save (Core profile.create), Edit modal + Esc, Duplicate, Delete confirm
# (Esc cancel + confirm), and read-only builtin row not opening the edit modal.
#
# All coordinates come from Get-UiLayout / Get-ConnectionRowPoint in lib.ps1;
# tune them there after GUI changes.

function Invoke-GuiE2EConnections {
  $L = Get-UiLayout
  $C = $L.Connections
  $probe = $L.Probe

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id

  Write-Host "[gui-e2e][connections] open settings -> connections"
  Open-Settings
  Open-SettingsPage "connections"
  Start-Sleep -Milliseconds 120
  Shot "connections-groups"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "settings -> connections page renders"

  Write-Host "[gui-e2e][connections] filter lists"
  $list = $C.ListRegion
  $hashAll = Get-RegionHash $list.X $list.Y $list.W $list.H
  Click-Rel $C.Filter.X $C.Filter.Y
  Start-Sleep -Milliseconds 150
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 350
  Shot "connections-filter"
  $hashFiltered = Get-RegionHash $list.X $list.Y $list.W $list.H
  Check ($hashFiltered -ne $hashAll) "connections filter narrows the list"
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Key $VK.Backspace
  Start-Sleep -Milliseconds 350
  Shot "connections-filter-cleared"
  $hashCleared = Get-RegionHash $list.X $list.Y $list.W $list.H
  Check ($hashCleared -eq $hashAll) "clearing the connections filter restores the full grouped list"
  Pass "connections list groups and filter work"
  Start-Sleep -Milliseconds 200

  $modalBaseline = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H

  Write-Host "[gui-e2e][connections] New modal saves via Core profile.create"
  $profilesBeforeNew = Get-Profiles
  $beforeIds = @($profilesBeforeNew | ForEach-Object { $_.id })
  Click-Rel $C.NewButton.X $C.NewButton.Y
  Start-Sleep -Milliseconds 450
  Shot "connection-modal-new"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "connections New opens the modal"
  $modalProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($modalProbe -ne $modalBaseline) "new connection modal backdrop is visible"
  # Ctrl+Enter submits the modal (same action as the Save button).
  Combo @($VK.Ctrl) $VK.Enter
  $createdProfiles = @(Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeIds })
    if ($new.Count -ge 1) { $new } else { $null }
  } 8000 "connections modal Save created profile")
  Check ($createdProfiles.Count -ge 1) "connections modal save created a config via Core ($($createdProfiles.Count))"
  $createdId = $createdProfiles[0].id
  Start-Sleep -Milliseconds 600
  Shot "connections-created"
  $afterCreateProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($afterCreateProbe -eq $modalBaseline) "new connection modal closed after save"

  Write-Host "[gui-e2e][connections] Edit modal opens and closes on Esc"
  $profilesAfterNew = Get-Profiles
  $editPoint = Get-ConnectionRowPoint -RowIndex 0 -Action "row"
  Click-Rel $editPoint.X $editPoint.Y
  Start-Sleep -Milliseconds 450
  Shot "connection-modal-edit"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "clicking a config row opens the edit modal"
  $editProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($editProbe -ne $modalBaseline) "edit connection modal backdrop is visible"
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  $afterEditProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($afterEditProbe -eq $modalBaseline) "Esc closes the edit connection modal"
  Check ((Get-Profiles).Count -eq $profilesAfterNew.Count) "Esc closing the edit modal does not change profiles"
  Shot "connections-after-edit"

  Write-Host "[gui-e2e][connections] duplicate config"
  # The created local config ("New Config") sorts after gui-local / gui-second
  # in the ungrouped user group, so it is the third user row (index 2).
  $createdRowIndex = 2
  $dupPoint = Get-ConnectionRowPoint -RowIndex $createdRowIndex -Action "dup"
  $beforeDup = Get-Profiles
  $beforeDupIds = @($beforeDup | ForEach-Object { $_.id })
  Click-Rel $dupPoint.X $dupPoint.Y
  $duplicated = @(Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeDupIds })
    if ($new.Count -ge 1) { $new } else { $null }
  } 8000 "duplicate connection created profile")
  Check ($duplicated.Count -ge 1) "duplicate action created a copied config via Core"
  Shot "connections-duplicated"
  Start-Sleep -Milliseconds 600
  # The copied config sorts right after the created row in the same group; the
  # CLI has no profile.delete subcommand, so remove it through the GUI delete
  # confirmation flow (also covers real Core profile deletion).
  $dupRowIndex = $createdRowIndex + 1
  $dupDelPoint = Get-ConnectionRowPoint -RowIndex $dupRowIndex -Action "del"
  Click-Rel $dupDelPoint.X $dupDelPoint.Y
  Start-Sleep -Milliseconds 400
  $dupDeleteProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($dupDeleteProbe -ne $modalBaseline) "delete confirmation dialog for the duplicate is visible"
  Click-Rel $C.DeleteConfirm.X $C.DeleteConfirm.Y
  $null = Wait-Until {
    $now = Get-Profiles
    if ($now.Count -eq $beforeDup.Count) { $now } else { $null }
  } 8000 "duplicated profile removed through confirmation"
  Pass "duplicate config removed through the delete confirmation dialog"
  Shot "connections-duplicate-deleted"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][connections] delete confirm cancel + confirm"
  $delPoint = Get-ConnectionRowPoint -RowIndex $createdRowIndex -Action "del"
  Click-Rel $delPoint.X $delPoint.Y
  Start-Sleep -Milliseconds 400
  Shot "connection-delete-confirm"
  $deleteProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($deleteProbe -ne $modalBaseline) "delete confirmation dialog is visible"
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  $stillThere = @((Get-Profiles) | Where-Object { $_.id -eq $createdId })
  Check ($stillThere.Count -eq 1) "Esc cancels the delete confirmation and keeps the config"
  $afterDeleteCancelProbe = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Check ($afterDeleteCancelProbe -eq $modalBaseline) "Esc closes the delete confirmation dialog"
  Click-Rel $delPoint.X $delPoint.Y
  Start-Sleep -Milliseconds 350
  Click-Rel $C.DeleteConfirm.X $C.DeleteConfirm.Y
  $null = Wait-Until {
    $now = Get-Profiles
    $gone = @($now | Where-Object { $_.id -eq $createdId })
    if ($gone.Count -eq 0) { $now } else { $null }
  } 8000 "created profile deleted through confirmation"
  Pass "delete confirmation removes the config via Core"
  Shot "connections-deleted"
  Start-Sleep -Milliseconds 500

  Write-Host "[gui-e2e][connections] read-only builtin config is not editable"
  # Filter to the built-in read-only profile so host auto-detected groups
  # (PC/SSH/WSL/serial) cannot shift its row position.
  Click-Rel $C.Filter.X $C.Filter.Y
  Start-Sleep -Milliseconds 150
  Send-Text "local-default"
  Start-Sleep -Milliseconds 350
  Shot "connections-readonly-filter"
  $roPoint = Get-ConnectionRowPoint -RowIndex 0 -Action "row"
  $roProbeBefore = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  Click-Rel $roPoint.X $roPoint.Y
  Start-Sleep -Milliseconds 450
  Shot "connections-readonly"
  $roProbeAfter = Get-RegionHash $probe.X $probe.Y $probe.W $probe.H
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "clicking a read-only config keeps GUI alive"
  Check ($roProbeAfter -eq $roProbeBefore) "read-only builtin config does not open the edit modal"
  Click-Rel $C.Filter.X $C.Filter.Y
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Key $VK.Backspace
  Start-Sleep -Milliseconds 350
  Pass "read-only connection item is not editable"

  # The default-terminal button (conn-default-<id>) is the leftmost row action
  # (before play), hover-revealed and always shown for the current default.
  Write-Host "[gui-e2e][connections] default terminal action updates global.yaml"
  Click-Rel $C.Filter.X $C.Filter.Y
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 350
  Shot "connections-default-filter"
  $defaultPoint = Get-ConnectionRowPoint -RowIndex 0 -Action "default"
  $defaultSaved = Click-Until -Point $defaultPoint -Attempts 3 -TimeoutMs 4000 -What "default terminal gui-second" -Cond {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "default_profile:\s*gui-second") { $p } else { $null }
  }
  Check ($null -ne $defaultSaved -and $defaultSaved.data.content -match "default_profile:\s*gui-second") "default action set workspace.default_profile to gui-second"
  Check ($null -ne $defaultSaved -and $defaultSaved.data.content -match "# e2e-global-comment") "setting the default terminal preserved YAML comments"
  Shot "connections-default-set"
  # Restore the original default (gui-local) through the same row action.
  Click-Rel $C.Filter.X $C.Filter.Y
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 350
  $restorePoint = Get-ConnectionRowPoint -RowIndex 0 -Action "default"
  $defaultRestored = Click-Until -Point $restorePoint -Attempts 3 -TimeoutMs 4000 -What "default terminal gui-local" -Cond {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "default_profile:\s*gui-local") { $p } else { $null }
  }
  Check ($null -ne $defaultRestored -and $defaultRestored.data.content -match "default_profile:\s*gui-local") "default action restored workspace.default_profile to gui-local"
  Shot "connections-default-restored"
  Pass "settings -> connections default-terminal action persists workspace.default_profile"
}
