# Module: quick-connect
# Connection selector groups/filter/Esc, open config folder, single-click
# connect, SSH quick-connect password dialog, serial COM3 baud dialog
# (default 115200, cancel leaves no session).
#
# The selector right-click menu (edit profile / set default) is intentionally
# removed from the product and is NOT tested here.

function Invoke-GuiE2EQuickConnect {
  $L = Get-UiLayout
  $P = $L.Picker
  $topProbe = $L.TopDialogProbe
  $centerProbe = $L.CenterProbe

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  $baseCount = $startup.data.Count
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"

  Write-Host "[gui-e2e][quick-connect] selector groups + open config folder footer"
  Open-ProfilePicker
  Start-Sleep -Milliseconds 350
  Shot "picker-groups"
  # With the empty query the picker list overflows and the panel is capped at
  # its max height, so the footer sits at a deterministic panel-bottom point.
  $dataProfilesDir = Join-Path $script:E2E.DataDir "profiles"
  $sessionsBeforeFolder = (Get-Sessions).data.Count
  Click-E2EUiaId "picker-open-folder" 4000 -AllowFocusChange | Out-Null
  Start-Sleep -Milliseconds 900
  Shot "folder-opened"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "open-folder footer action keeps GUI alive"
  Check (Test-Path -LiteralPath $dataProfilesDir) "data-root profiles directory exists for open-folder ($dataProfilesDir)"
  Check ((Get-Sessions).data.Count -eq $sessionsBeforeFolder) "open-folder footer does not open a session"
  Pass "picker open-folder footer launches the platform file manager"
  Close-FolderWindowsForPath $dataProfilesDir
  Start-Sleep -Milliseconds 200
  Ensure-Foreground
  Start-Sleep -Milliseconds 300
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  Check ((Get-Sessions).data.Count -eq $baseCount) "picker closes with Esc after folder action"

  Write-Host "[gui-e2e][quick-connect] selector filter groups, Esc"
  Open-ProfilePicker
  Start-Sleep -Milliseconds 250
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Shot "picker-filter-gui-local"
  Key $VK.Esc
  Start-Sleep -Milliseconds 300
  $afterPickerEsc = Get-Sessions
  Check ($afterPickerEsc.data.Count -eq $baseCount) "connection selector Esc closed without opening a session"
  Pass "connection selector opens with grouped rows and closes on Esc"

  Write-Host "[gui-e2e][quick-connect] single-click connects existing profile"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Shot "picker-single-profile"
  Click-Rel $P.Row.X $P.Row.Y
  $picked = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge $baseCount + 1) { $s } else { $null }
  } 12000 "session via picker single click"
  $pickedSid = ($picked.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  $pickedProfile = ($picked.data | Where-Object { $_.id -eq $pickedSid }).profile_id
  Check ([bool]$pickedSid) "picker single click opened a new session ($pickedSid)"
  Check ($pickedProfile -eq "gui-second") "picker single click opened gui-second"
  Check ($picked.focused_session_id -eq $pickedSid) "picker-opened session is focused"
  Start-Sleep -Milliseconds 300
  Shot "picker-opened"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $null = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -eq $baseCount) { $s } else { $null }
  } 8000 "picker session closed"
  Pass "picker-opened session closed with Ctrl+W"

  Write-Host "[gui-e2e][quick-connect] SSH quick connect password dialog"
  $sshBaselineProbe = Get-RegionHash $topProbe.X $topProbe.Y $topProbe.W $topProbe.H
  $centerBaselineProbe = Get-RegionHash $centerProbe.X $centerProbe.Y $centerProbe.W $centerProbe.H
  $profilesBeforeSsh = Get-Profiles
  $beforeSshIds = @($profilesBeforeSsh | ForEach-Object { $_.id })
  $sessionsBeforeSsh = (Get-Sessions).data.Count
  Open-ProfilePicker
  Send-Text "ssh e2e@127.0.0.1:1"
  Start-Sleep -Milliseconds 300
  Shot "picker-quick-ssh"
  Key $VK.Enter
  Start-Sleep -Milliseconds 900
  Shot "ssh-password-dialog"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "SSH quick connect shows the password dialog"
  $sshDialogProbe = Get-RegionHash $topProbe.X $topProbe.Y $topProbe.W $topProbe.H
  $sshDialogCenter = Get-RegionHash $centerProbe.X $centerProbe.Y $centerProbe.W $centerProbe.H
  Check ($sshDialogProbe -ne $sshBaselineProbe) "SSH password top floating card is visible"
  Check ($sshDialogCenter -eq $centerBaselineProbe) "SSH password dialog is a top card (center of window stays clear)"
  Check ($null -ne (Wait-E2EUiaId -Id "password-dialog-cancel" -TimeoutMs 2000)) "SSH password dialog is open"
  Check ((Get-Sessions).data.Count -eq $sessionsBeforeSsh) "SSH quick connect waits for password before opening a session"
  $sshProfiles = @(Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeSshIds })
    if ($new.Count -ge 1) { $new } else { $null }
  } 6000 "SSH quick connect created profile via Core")
  Check ($sshProfiles.Count -ge 1) "SSH quick connect created a user config via Core"
  Key $VK.Esc
  Start-Sleep -Milliseconds 500
  Shot "ssh-password-dialog-cancelled"
  Check ((Get-Sessions).data.Count -eq $sessionsBeforeSsh) "cancelling SSH password leaves no session"
  Check (Wait-E2EUiaAbsent -Id "password-dialog-cancel" -TimeoutMs 2500) "SSH password dialog closes on Esc"
  # The SSH quick-connect config stays in this module's isolated profile dir
  # (CLI has no profile delete subcommand; later checks snapshot the baseline).
  Start-Sleep -Milliseconds 300

  Write-Host "[gui-e2e][quick-connect] serial COM3 baud dialog (cancel)"
  $baudBaselineProbe = Get-RegionHash $topProbe.X $topProbe.Y $topProbe.W $topProbe.H
  $profilesBeforeSerial = Get-Profiles
  $beforeSerialIds = @($profilesBeforeSerial | ForEach-Object { $_.id })
  $sessionsBeforeSerial = (Get-Sessions).data.Count
  Open-ProfilePicker
  Send-Text "COM3"
  Start-Sleep -Milliseconds 350
  Shot "picker-filter-com3"
  Key $VK.Enter
  Start-Sleep -Milliseconds 700
  Shot "serial-baud-dialog"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "serial profile selection opens the baud dialog"
  $baudDialogProbe = Get-RegionHash $topProbe.X $topProbe.Y $topProbe.W $topProbe.H
  Check ($baudDialogProbe -ne $baudBaselineProbe) "serial baud selector top floating card is visible"
  Check ((Get-Sessions).data.Count -eq $sessionsBeforeSerial) "serial baud dialog waits before opening a session"
  Key $VK.Esc
  Start-Sleep -Milliseconds 400
  Shot "serial-baud-dialog-cancelled"
  Check ((Get-Sessions).data.Count -eq $sessionsBeforeSerial) "cancelling serial baud dialog leaves no session"
  $afterCancelProfiles = Get-Profiles
  $unexpectedSerial = @($afterCancelProfiles | Where-Object { $_.id -notin $beforeSerialIds })
  Check ($unexpectedSerial.Count -eq 0) "cancelling serial baud dialog does not create a config"
  $baudAfterCancelProbe = Get-RegionHash $topProbe.X $topProbe.Y $topProbe.W $topProbe.H
  Check ($baudAfterCancelProbe -eq $baudBaselineProbe) "serial baud dialog closes on Esc"
  Pass "quick connect serial baud dialog is wired"

  Write-Host "[gui-e2e][quick-connect] serial baud default selection (115200)"
  $beforeDefaultIds = @(Get-Profiles | ForEach-Object { $_.id })
  Open-ProfilePicker
  Send-Text "COM3"
  Start-Sleep -Milliseconds 350
  Key $VK.Enter
  Start-Sleep -Milliseconds 700
  Shot "serial-baud-default"
  # Enter confirms the pre-selected row; the persisted config must record 115200.
  Key $VK.Enter
  $serialDefaultProfiles = @(Wait-Until {
    $now = Get-Profiles
    $new = @($now | Where-Object { $_.id -notin $beforeDefaultIds })
    $matched = @()
    if ($new.Count -ge 1) {
      foreach ($p in $new) {
        $doc = Invoke-Cli @("profile", "show", $p.id)
        if ($doc -and $doc.data -and ($doc.data.content -match "baud_rate:\s*115200")) { $matched += $p }
      }
    }
    if ($matched.Count -ge 1) { $matched } else { $null }
  } 8000 "serial baud default 115200 profile")
  Check ($serialDefaultProfiles.Count -ge 1) "serial baud dialog defaults to 115200 (persisted baud_rate)"
  Shot "serial-baud-confirmed"
  Start-Sleep -Milliseconds 1200
  $sessionsAfterSerial = Get-Sessions
  if ($sessionsAfterSerial.data.Count -gt $sessionsBeforeSerial) {
    Combo @($VK.Ctrl) ([byte][char]'W')
    $null = Wait-Until {
      $s = Get-Sessions
      if ($s.data.Count -le $sessionsBeforeSerial) { $s } else { $null }
    } 8000 "serial session closed"
  }
  Start-Sleep -Milliseconds 300
  Pass "serial baud default 115200 verified (isolated profile and session closed)"
}
