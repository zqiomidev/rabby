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
  Click-Rel $L.TopBar.Gear.X $L.TopBar.Gear.Y
  Start-Sleep -Milliseconds 700
  Click-Rel $L.Settings.NavX $L.Settings.Nav["connections"]
  Start-Sleep -Milliseconds 450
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
  $createdProfiles = Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeIds })
    if ($new.Count -ge 1) { $new } else { $null }
  } 8000 "connections modal Save created profile"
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
  $duplicated = Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeDupIds })
    if ($new.Count -ge 1) { $new } else { $null }
  } 8000 "duplicate connection created profile"
  Check ($duplicated.Count -ge 1) "duplicate action created a copied config via Core"
  Shot "connections-duplicated"
  Start-Sleep -Milliseconds 400
  foreach ($dup in $duplicated) {
    try { $null = Invoke-Cli @("profile", "delete", $dup.id) } catch { }
  }
  $null = Wait-Until {
    $now = Get-Profiles
    if ($now.Count -eq $beforeDup.Count) { $now } else { $null }
  } 6000 "duplicated profile cleanup"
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
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Key $VK.Backspace
  Start-Sleep -Milliseconds 350
  Pass "read-only connection item is not editable"

  # TODO(GUI merge): the old selector right-click "set as default terminal" is
  # gone; add coverage for the new entry in Settings -> Connections (default
  # terminal action) once its control/coordinates are defined.
  Write-Host "[gui-e2e][connections] TODO: default-terminal setting entry moved to settings -> connections (not asserted yet)"
}
