# Module: connections
# Settings -> Connections page (Tabby profilesSettingsTab parity):
#   - grouped list, filter / empty state, new/cancel/close modal controls
#   - new/edit tabbed Tabby modal for all five connection types (Local, SSH,
#     WSL, Serial, Telnet) with every retained field written to Core YAML,
#     validated via Core, reopened and edited to verify echo + persistence
#   - validation error switches to the owning tab and shows inline error
#   - duplicate, delete confirm (Esc cancel + confirm), read-only builtin,
#     launch (play), default terminal, row click edit, Esc cancel.
#
# Coordinates are derived from the same layout constants as
# apps/gui/src/gpu_app/connections.rs. Field order/heights mirror the tab
# definitions in config_file_edit.rs (2-column choice grid, 3px/6px rhythm).

function Get-E2EConnectionsLayout {
  $L = Get-UiLayout
  $w = [int]$L.Width
  $h = [int]$L.Height
  $navW = 222
  $contentW = [Math]::Min(780, $w - $navW) - 60
  $contentLeft = $navW + 30
  $contentRight = $contentLeft + $contentW
  $pageTop = 38 + 20
  $headerTop = $pageTop + 32 + 16
  $headerCenterY = $headerTop + 17
  $listTop = $headerTop + 34 + 14
  $row0Y = $listTop + 6 + 34 + 20
  $actionRight = $contentRight - 12

  $modalW = 840
  if (($w - 32) -lt $modalW) { $modalW = [Math]::Max(340, $w - 32) }
  $modalH = [Math]::Min(720, [Math]::Max(420, $h - 48))
  $modalLeft = [int][Math]::Max(8, ($w - $modalW) / 2)
  $modalTop = [int][Math]::Max(12, ($h - $modalH) / 2)
  $baseTop = $modalTop + 52 + 16
  $rightLeft = $modalLeft + 24 + 250 + 24
  $rightW = $modalW - 48 - 250 - 24
  $controlLeft = $rightLeft + $rightW - 320
  $chipCol0 = $controlLeft + 78
  $chipCol1 = $controlLeft + 156 + 8 + 78

  $deleteW = 360.0
  $deleteH = 176.0

  # Modal probe: empty canvas right of the page content (x > 972) on the
  # connections page, inside the modal card header / darkened by any modal
  # backdrop when an overlay is open. Staying away from the extreme top-right
  # corner avoids transient desktop notification/companion popups there.
  $probe = @{ X = ($modalLeft + 750); Y = ($modalTop + 30); W = 70; H = 30 }

  return @{
    Width = $w
    Height = $h
    ContentLeft = $contentLeft
    ContentRight = $contentRight
    HeaderCenterY = $headerCenterY
    ListTop = $listTop
    Row0Y = $row0Y
    RowHeight = 40
    FilterPoint = @{ X = [int]($contentLeft + 120); Y = [int]$headerCenterY }
    NewPoint = @{ X = [int]($contentRight - 30); Y = [int]$headerCenterY }
    RowX = [int]($contentLeft + 120)
    Probe = $probe
    ListRegion = @{ X = [int]$contentLeft; Y = [int]($listTop - 4); W = [int]$contentW; H = 320 }
    DeleteConfirm = @{ X = [int]($w / 2 + 135); Y = [int](($h - $deleteH) / 2 + 99) }
    DeleteCancel = @{ X = [int]($w / 2 + 70); Y = [int](($h - $deleteH) / 2 + 99) }
    ModalLeft = $modalLeft
    ModalTop = $modalTop
    ModalW = $modalW
    ModalH = $modalH
    ModalBottomY = $modalTop + $modalH
    ModalProbe = @{ X = ($modalLeft + 160); Y = ($modalTop + 10); W = 260; H = 32 }
    HeaderClose = @{ X = ($modalLeft + $modalW - 38); Y = ($modalTop + 26) }
    FooterCancel = @{ X = ($modalLeft + $modalW - 120); Y = ($modalTop + $modalH - 28) }
    FooterSave = @{ X = ($modalLeft + $modalW - 53); Y = ($modalTop + $modalH - 28) }
    BaseTop = $baseTop
    LeftNormalX = $modalLeft + 24 + 125
    LeftIconX = $modalLeft + 24 + 106
    LeftIdY = $baseTop + 39
    LeftNameNewY = $baseTop + 68 + 39
    LeftTagsNewY = $baseTop + 136 + 39
    LeftIconInputNewY = $baseTop + 204 + 39
    LeftIconPresetNewY = $baseTop + 204 + 74
    LeftColorNewY = $baseTop + 204 + 86 + 12 + 39
    LeftNameEditY = $baseTop + 39
    LeftTagsEditY = $baseTop + 68 + 39
    LeftIconInputEditY = $baseTop + 136 + 39
    LeftIconPresetEditY = $baseTop + 136 + 74
    LeftColorEditY = $baseTop + 136 + 86 + 12 + 39
    IconPresetX0 = $modalLeft + 24 + 12
    KindY = $baseTop + 15
    KindX0 = $rightLeft + 38 + 44
    KindStep = 96
    RightLeft = $rightLeft
    RightWidth = $rightW
    ControlLeft = $controlLeft
    ControlX = $controlLeft + 160
    ChipCol0X = $chipCol0
    ChipCol1X = $chipCol1
    TabStripTopNew = $baseTop + 40
    TabStripTopEdit = $baseTop
    TabX0 = $rightLeft + 56
    TabStep = 112
  }
}

# ConnectionKind::ALL order in config_file_edit.rs.
$script:E2EConnKindIndex = @{ local = 0; ssh = 1; serial = 2; telnet = 3; wsl = 4 }

function Get-E2EKindsPoint($C, [string]$Kind) {
  $idx = $script:E2EConnKindIndex[$Kind]
  return @{ X = [int]($C.KindX0 + $idx * $C.KindStep); Y = [int]$C.KindY }
}

function Get-E2ETabPoint($C, [bool]$IsNew, [int]$TabIndex) {
  $top = if ($IsNew) { $C.TabStripTopNew } else { $C.TabStripTopEdit }
  return @{ X = [int]($C.TabX0 + $TabIndex * $C.TabStep); Y = [int]($top + 20) }
}

function Get-E2EContentTop($C, [bool]$IsNew, [bool]$HasTabs) {
  $top = $C.BaseTop
  if ($IsNew) { $top += 40 }
  if ($HasTabs) { $top += 40 }
  return [int]($top + 16)
}

function Get-E2ERowInputPoint($C, [int]$RowTop) {
  return @{ X = [int]$C.ControlX; Y = [int]($RowTop + 24) }
}

function Get-E2ERowTextareaPoint($C, [int]$RowTop) {
  return @{ X = [int]$C.ControlX; Y = [int]($RowTop + 44) }
}

function Get-E2ERowSecretPoint($C, [int]$RowTop) {
  return @{ X = [int]$C.ControlX; Y = [int]($RowTop + 20) }
}

function Get-E2EChoiceHeight([int]$Count) {
  $rows = [Math]::Ceiling($Count / 2.0)
  $chips = $rows * 30 + ($rows - 1) * 8
  return [int][Math]::Max(44, $chips + 8)
}

function Get-E2EChoicePoint($C, [int]$RowTop, [int]$Count, [int]$Index) {
  $rows = [Math]::Ceiling($Count / 2.0)
  $chips = $rows * 30 + ($rows - 1) * 8
  $rowH = [Math]::Max(44, $chips + 8)
  $off = ($rowH - $chips) / 2
  $r = [int][Math]::Floor($Index / 2)
  $col = $Index % 2
  $x = if ($col -eq 0) { $C.ChipCol0X } else { $C.ChipCol1X }
  return @{ X = [int]$x; Y = [int]($RowTop + $off + 15 + $r * 38) }
}

# Next row top given the current top and field height (row gap = 6).
function Get-E2ENextTop([int]$Top, [int]$Height) { return [int]($Top + $Height + 6) }

# Refresh the cached client origin (Start-GuiWindow records it once). If an
# external window manager/overlay moves Dotterm, all coordinate clicks, probes
# and screenshots would otherwise target the old screen position.
function Sync-ConnectionsClientOrigin {
  $e = $script:E2E
  if (-not $e -or $e.Hwnd -eq [IntPtr]::Zero) { return }
  $origin = New-Object DottermGuiE2E+POINT
  $origin.X = 0
  $origin.Y = 0
  [DottermGuiE2E]::ClientToScreen($e.Hwnd, [ref]$origin) | Out-Null
  if ($origin.X -ne $e.Left -or $origin.Y -ne $e.Top) {
    Write-Diag "window moved: client origin $($e.Left),$($e.Top) -> $($origin.X),$($origin.Y)"
    $e.Left = $origin.X
    $e.Top = $origin.Y
  }
}

# Raise Dotterm above always-on-top helper windows (desktop pet / companion
# toast) right before clicks that type or pick values, so a click can never be
# intercepted while the foreground window still reports Dotterm.
function Raise-ConnectionsWindow {
  $e = $script:E2E
  if ($e -and $e.Hwnd -ne [IntPtr]::Zero) {
    Sync-ConnectionsClientOrigin
    [DottermGuiE2E]::ForceForeground($e.Hwnd)
    Start-Sleep -Milliseconds 40
  }
}

function Click-ConnRel([int]$x, [int]$y, [int]$button = 0) {
  Raise-ConnectionsWindow
  Click-Rel $x $y $button
  Sync-ConnectionsClientOrigin
}

function Get-ConnRegionHash([int]$x, [int]$y, [int]$w, [int]$h) {
  Sync-ConnectionsClientOrigin
  return (Get-RegionHash $x $y $w $h)
}

# Focus/hit a control with two consecutive clicks. Transient desktop overlays
# or helper hooks sometimes swallow a single synthetic click; a second click on
# the same field/choice is idempotent and prevents text from landing in the
# previously focused input.
function Click-ConnDouble([int]$X, [int]$Y) {
  Click-ConnRel $X $Y
  Start-Sleep -Milliseconds 90
  Click-ConnRel $X $Y
  Start-Sleep -Milliseconds 110
}

function Click-ConnUntil {
  param(
    [hashtable]$Point,
    [scriptblock]$Cond,
    [int]$Attempts = 3,
    [int]$TimeoutMs = 4000,
    [string]$What = "click effect",
    [switch]$Right
  )
  $e = $script:E2E
  $value = $null
  for ($attempt = 1; $attempt -le $Attempts; $attempt++) {
    if ($attempt -gt 1) {
      $value = Wait-For $Cond 400
      if ($value) { return $value }
      $e.FocusRetries++
      Write-Diag "click at $($Point.X),$($Point.Y) had no effect for $What (attempt $($attempt - 1)); retrying"
      Ensure-Foreground
      Start-Sleep -Milliseconds 220
    }
    if ($Right) {
      Click-ConnRel $Point.X $Point.Y 1
    } else {
      Click-ConnRel $Point.X $Point.Y
    }
    Start-Sleep -Milliseconds 350
    $value = Wait-For $Cond $TimeoutMs
    if ($value) { return $value }
  }
  return $null
}

function Set-E2EFieldText($Point, [string]$Text) {
  Click-ConnDouble $Point.X $Point.Y
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 80
  if ($Text -eq "") { Key $VK.Backspace } else { Send-Text $Text }
  Start-Sleep -Milliseconds 140
}

function Append-E2EFieldText($Point, [string]$Text) {
  Click-ConnDouble $Point.X $Point.Y
  Key 0x23
  Start-Sleep -Milliseconds 80
  Send-Text $Text
  Start-Sleep -Milliseconds 140
}

function Click-E2EChoice($C, [int]$RowTop, [int]$Count, [int]$Index) {
  $pt = Get-E2EChoicePoint $C $RowTop $Count $Index
  Click-ConnDouble $pt.X $pt.Y
  Start-Sleep -Milliseconds 180
}

function Open-E2EModalAt($Point, $C, [string]$PageBaseline, [string]$What) {
  Raise-ConnectionsWindow
  $opened = Click-ConnUntil -Point $Point -Attempts 3 -TimeoutMs 2200 -What $What -Cond {
    if (-not (Test-ForegroundInfo (Get-GuiForegroundInfo))) { return $null }
    $h = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
    if ($h -ne $PageBaseline) { $h } else { $null }
  }
  if ($null -eq $opened) { Fail "modal did not open: $What" }
  Start-Sleep -Milliseconds 250
}

function Wait-E2EModalClosed($C, [string]$PageBaseline, [string]$What) {
  $null = Wait-Until {
    $h = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
    if ($h -eq $PageBaseline) { $true } else { $null }
  } 9000 $What
}

function Set-E2EFilter($C, [string]$Text) {
  Click-ConnDouble $C.FilterPoint.X $C.FilterPoint.Y
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 80
  if ($Text -eq "") { Key $VK.Backspace } else { Send-Text $Text }
  Start-Sleep -Milliseconds 420
}

function Click-E2ERowAction($C, [int]$RowIndex, [string]$Action) {
  $slot = 0
  switch ($Action) {
    "del" { $slot = 0 }
    "dup" { $slot = 1 }
    "edit" { $slot = 2 }
    "play" { $slot = 3 }
    "default" { $slot = 4 }
    default { $slot = 0 }
  }
  $x = [int]($C.ContentRight - 12 - 13 - $slot * 28)
  $y = [int]($C.Row0Y + $RowIndex * $C.RowHeight)
  return @{ X = $x; Y = $y }
}

function Open-E2ESettingsConnections {
  # Self-checked open: the shared Open-Settings helper only compares a region
  # that a blinking terminal cursor / selection can change, so a lost gear
  # click can look like success. Here we require the settings navigation and
  # the connections page's "New" button to actually be on screen.
  $L = Get-UiLayout
  $e = $script:E2E
  $navProbe = @{ X = 16; Y = 395; W = 180; H = 40 }
  $newProbe = @{ X = 902; Y = 108; W = 64; H = 32 }
  $navBaseline = Get-ConnRegionHash $navProbe.X $navProbe.Y $navProbe.W $navProbe.H
  $newBaseline = Get-ConnRegionHash $newProbe.X $newProbe.Y $newProbe.W $newProbe.H
  for ($attempt = 1; $attempt -le 5; $attempt++) {
    $settingsOpen = (Get-ConnRegionHash $navProbe.X $navProbe.Y $navProbe.W $navProbe.H) -ne $navBaseline
    if (-not $settingsOpen) {
      Click-ConnRel $L.TopBar.Gear.X $L.TopBar.Gear.Y
      Start-Sleep -Milliseconds 600
      $settingsOpen = (Get-ConnRegionHash $navProbe.X $navProbe.Y $navProbe.W $navProbe.H) -ne $navBaseline
    }
    if ($settingsOpen) {
      Click-ConnRel $L.Settings.NavX $L.Settings.Nav["connections"]
      Start-Sleep -Milliseconds 450
      if ((Get-ConnRegionHash $newProbe.X $newProbe.Y $newProbe.W $newProbe.H) -ne $newBaseline) {
        Start-Sleep -Milliseconds 250
        Shot "connections-page"
        return
      }
    }
    $e.FocusRetries++
    Write-Diag "connections page not visible after open attempt $attempt"
    Start-Sleep -Milliseconds 250
  }
  Fail "settings -> connections page did not open"
}

function Assert-E2EProfileValid([string]$Id) {
  $r = Invoke-Cli @("profile", "validate", $Id)
  $errors = @($r.data | Where-Object { $_.severity -eq "error" })
  Check ($errors.Count -eq 0) "Core profile validate reports no errors for $Id"
}

function Get-E2EProfileRevision([string]$Id) {
  return [int](Invoke-Cli @("profile", "show", $Id)).data.revision
}

function Invoke-GuiE2EConnections {
  $L = Get-UiLayout
  $C = Get-E2EConnectionsLayout

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id

  Write-Host "[gui-e2e][connections] open settings -> connections"
  Open-E2ESettingsConnections
  $pageBaseline = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
  Check ($pageBaseline.Length -gt 0) "connections page renders with the settings shell"
  $list = $C.ListRegion
  $hashAll = Get-ConnRegionHash $list.X $list.Y $list.W $list.H

  Write-Host "[gui-e2e][connections] filter narrows / clears / empty state"
  Set-E2EFilter $C "gui-local"
  Shot "connections-filter"
  $hashFiltered = Get-ConnRegionHash $list.X $list.Y $list.W $list.H
  Check ($hashFiltered -ne $hashAll) "filter narrows the grouped config list"
  # Single filtered row: row click opens edit, Esc cancels without saving.
  $beforeRevGuiLocal = Get-E2EProfileRevision "gui-local"
  $escBaseline = $pageBaseline
  $pt = @{ X = $C.RowX; Y = $C.Row0Y }
  $openedEdit = Click-ConnUntil -Point $pt -Attempts 3 -TimeoutMs 2200 -What "row click opens edit modal" -Cond {
    if (-not (Test-ForegroundInfo (Get-GuiForegroundInfo))) { return $null }
    $h = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
    if ($h -ne $escBaseline) { $h } else { $null }
  }
  if ($null -eq $openedEdit) { Fail "clicking a config row did not open the edit modal" }
  Start-Sleep -Milliseconds 300
  Shot "connection-modal-edit-gui-local"
  Key $VK.Esc
  Wait-E2EModalClosed $C $pageBaseline "Esc closes the edit modal"
  Check ((Get-E2EProfileRevision "gui-local") -eq $beforeRevGuiLocal) "Esc closing the edit modal leaves the config unchanged"
  Set-E2EFilter $C ""
  $hashCleared = Get-ConnRegionHash $list.X $list.Y $list.W $list.H
  Check ($hashCleared -eq $hashAll) "clearing the filter restores the full grouped list"
  Set-E2EFilter $C "zzz-no-such-config"
  Shot "connections-no-match"
  $hashNoMatch = Get-ConnRegionHash $list.X $list.Y $list.W $list.H
  Check ($hashNoMatch -ne $hashAll) "no-match filter shows the empty state instead of rows"
  Set-E2EFilter $C ""
  Pass "connections list filter, empty state, row edit and Esc cancel work"

  Write-Host "[gui-e2e][connections] New modal cancel + close controls"
  $profilesBefore = @(Get-Profiles)
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens the connection modal"
  Shot "connection-modal-new-local"
  Click-ConnRel $C.FooterCancel.X $C.FooterCancel.Y
  Wait-E2EModalClosed $C $pageBaseline "Cancel button closes the new modal"
  Check ((Get-Profiles).Count -eq $profilesBefore.Count) "Cancel does not create a config"
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New reopens the connection modal"
  Click-ConnRel $C.HeaderClose.X $C.HeaderClose.Y
  Wait-E2EModalClosed $C $pageBaseline "Close (X) button closes the new modal"
  Check ((Get-Profiles).Count -eq $profilesBefore.Count) "Close (X) does not create a config"
  Pass "modal Cancel and Close controls dismiss without writing"

  # ------------------------------------------------------------------
  # Local: all General fields + icon preset + color + Save button click
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] new Local config (General fields, icon, color)"
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens Local modal"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftIdY } "e2e-local"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameNewY } "E2E Local"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftTagsNewY } "e2e, work"
  # Icon preset terminal (index 0 in CONNECTIONS_ICON_PRESETS).
  Click-ConnDouble ($C.IconPresetX0 + 0 * 30) $C.LeftIconPresetNewY
  Start-Sleep -Milliseconds 220
  Set-E2EFieldText @{ X = $C.LeftIconX; Y = $C.LeftColorNewY } "#112233"
  $localT = Get-E2EContentTop $C $true $false
  # Local General rows: ShellPreset(8), ShellProgram, ShellArgs, Cwd, Env.
  Click-E2EChoice $C $localT 8 2   # pwsh
  $row = Get-E2ENextTop $localT (Get-E2EChoiceHeight 8)
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "pwsh.exe"
  $row = Get-E2ENextTop $row 48
  Set-E2EFieldText (Get-E2ERowTextareaPoint $C $row) "-NoLogo"
  $row = Get-E2ENextTop $row 88
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "~/e2e-work"
  $row = Get-E2ENextTop $row 48
  Set-E2EFieldText (Get-E2ERowTextareaPoint $C $row) "E2E_ENV=local"
  Start-Sleep -Milliseconds 200
  Shot "connection-modal-local-filled"
  # Save via the primary button (verifies the button click handler).
  Click-ConnRel $C.FooterSave.X $C.FooterSave.Y
  Wait-E2EModalClosed $C $pageBaseline "Save button creates the Local config"
  $localShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-local") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "name:\s*E2E Local") { $p } else { $null }
  } 8000 "Local profile created via Core"
  $lc = $localShow.data.content
  Check ($lc -match "type:\s*local") "Local YAML connection.type is local"
  Check ($lc -match "tags:\s*\[e2e,\s*work\]") "Local tags field written to YAML"
  Check ($lc -match "icon:\s*terminal") "icon preset click wrote icon: terminal"
  Check ($lc -match 'icon_color:\s*"#112233"') "icon color input wrote icon_color"
  Check ($lc -match "preset:\s*pwsh") "shell preset chip wrote connection.shell.preset: pwsh"
  Check ($lc -match "program:\s*pwsh\.exe") "shell program input wrote shell.program"
  Check ($lc -match 'args:\s*\["-NoLogo"\]') "shell args textarea wrote shell.args"
  Check ($lc -match "cwd:\s*~/e2e-work") "cwd input wrote connection.cwd"
  Check ($lc -match "E2E_ENV:\s*local") "env textarea wrote connection.env map"
  Assert-E2EProfileValid "e2e-local"

  # Reopen in edit mode: verify prefilled values (append), icon preset change,
  # icon color clearing, and full field preservation.
  Set-E2EFilter $C "e2e-local"
  Open-E2EModalAt @{ X = $C.RowX; Y = $C.Row0Y } $C $pageBaseline "Local row opens edit modal"
  Shot "connection-modal-local-edit"
  Append-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameEditY } " Edited"
  # Change icon preset to bash (index 7) and clear icon color.
  Click-ConnDouble ($C.IconPresetX0 + 7 * 30) $C.LeftIconPresetEditY
  Start-Sleep -Milliseconds 220
  Set-E2EFieldText @{ X = $C.LeftIconX; Y = $C.LeftColorEditY } ""
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "Local edit saved"
  $localEdited = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-local")
    if ($p.data.content -match "name:\s*E2E Local Edited") { $p } else { $null }
  } 8000 "Local edit persisted"
  $lec = $localEdited.data.content
  Check ($lec -match "icon:\s*bash") "edit icon preset changed icon to bash"
  Check (-not ($lec -match "icon_color:")) "clearing icon color removed icon_color"
  Check ($lec -match "preset:\s*pwsh" -and $lec -match "program:\s*pwsh\.exe" -and $lec -match "E2E_ENV:\s*local") "edit preserved untouched Local fields"
  Assert-E2EProfileValid "e2e-local"
  Pass "Local new/edit round-trip covers every General field and icon/color"

  # ------------------------------------------------------------------
  # SSH: General / Auth / Security tabs, draft preservation, validation tab jump
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] new SSH config across General/Auth/Security tabs"
  Set-E2EFilter $C ""
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens modal for SSH"
  $sshKind = Get-E2EKindsPoint $C "ssh"
  Click-ConnRel $sshKind.X $sshKind.Y
  Start-Sleep -Milliseconds 380
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftIdY } "e2e-ssh"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameNewY } "E2E SSH"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftTagsNewY } "e2e, remote"
  Click-ConnDouble ($C.IconPresetX0 + 2 * 30) $C.LeftIconPresetNewY   # ssh
  Start-Sleep -Milliseconds 220
  Set-E2EFieldText @{ X = $C.LeftIconX; Y = $C.LeftColorNewY } "#224466"
  $sshT = Get-E2EContentTop $C $true $true
  # General: Host, Port, Username.
  $rHost = $sshT
  Set-E2EFieldText (Get-E2ERowInputPoint $C $rHost) "10.20.30.40"
  $rPort = Get-E2ENextTop $rHost 48
  Set-E2EFieldText (Get-E2ERowInputPoint $C $rPort) "2222"
  $rUser = Get-E2ENextTop $rPort 48
  Set-E2EFieldText (Get-E2ERowInputPoint $C $rUser) "deploy"
  # Auth tab (index 1).
  $authTab = Get-E2ETabPoint $C $true 1
  Click-ConnRel $authTab.X $authTab.Y
  Start-Sleep -Milliseconds 260
  # AuthMethod indices: 0 agent, 1 private_key, 2 password, 3 keyboard-interactive.
  Click-E2EChoice $C $sshT 4 1   # private_key
  $rKey = Get-E2ENextTop $sshT (Get-E2EChoiceHeight 4)
  Set-E2EFieldText (Get-E2ERowInputPoint $C $rKey) "~/.ssh/id_ed25519_e2e"
  $rPass = Get-E2ENextTop $rKey 48
  Set-E2EFieldText (Get-E2ERowSecretPoint $C $rPass) "secret://ssh/e2e/passphrase"
  # Switch to password auth: password_secret row appears.
  Click-E2EChoice $C $sshT 4 2
  $rPwd = Get-E2ENextTop $sshT (Get-E2EChoiceHeight 4)
  Set-E2EFieldText (Get-E2ERowSecretPoint $C $rPwd) "secret://ssh/e2e/password"
  # Switch to keyboard-interactive then back to private_key.
  Click-E2EChoice $C $sshT 4 3
  Start-Sleep -Milliseconds 180
  Click-E2EChoice $C $sshT 4 1
  Start-Sleep -Milliseconds 200
  Shot "connection-modal-ssh-auth"
  # Back to General: verify draft survived tab switches, then append to Host.
  $generalTab = Get-E2ETabPoint $C $true 0
  Click-ConnRel $generalTab.X $generalTab.Y
  Start-Sleep -Milliseconds 260
  Append-E2EFieldText (Get-E2ERowInputPoint $C $rHost) "5"
  # Security tab (index 2): KnownHostsPolicy (accept-new/strict/ask), path.
  $secTab = Get-E2ETabPoint $C $true 2
  Click-ConnRel $secTab.X $secTab.Y
  Start-Sleep -Milliseconds 260
  Click-E2EChoice $C $sshT 3 1   # strict
  $rKnownPath = Get-E2ENextTop $sshT (Get-E2EChoiceHeight 3)
  Set-E2EFieldText (Get-E2ERowInputPoint $C $rKnownPath) "~/.ssh/known_hosts_e2e"
  Shot "connection-modal-ssh-security"
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "SSH new saved"
  $sshShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-ssh") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "host:\s*10\.20\.30\.405") { $p } else { $null }
  } 8000 "SSH profile created via Core"
  $sc = $sshShow.data.content
  Check ($sc -match "type:\s*ssh") "SSH YAML connection.type is ssh"
  Check ($sc -match "name:\s*E2E SSH") "SSH name field written"
  Check ($sc -match "tags:\s*\[e2e,\s*remote\]") "SSH tags field written"
  Check ($sc -match "icon:\s*ssh" -and $sc -match 'icon_color:\s*"#224466"') "SSH icon + color written"
  Check ($sc -match "host:\s*10\.20\.30\.405") "Host draft survived tab switches and appended suffix"
  Check ($sc -match "port:\s*2222") "SSH port written"
  Check ($sc -match "username:\s*deploy") "SSH username written"
  Check ($sc -match "method:\s*private_key") "Auth method chip wrote private_key"
  Check ($sc -match "private_key:\s*~/\.ssh/id_ed25519_e2e") "Private key field written"
  Check ($sc -match "passphrase_secret:\s*secret://ssh/e2e/passphrase") "Passphrase secret ref written"
  Check ($sc -match "password_secret:\s*secret://ssh/e2e/password") "Password secret ref written"
  Check ($sc -match "policy:\s*strict") "Known hosts policy chip wrote strict"
  Check ($sc -match "path:\s*~/\.ssh/known_hosts_e2e") "Known hosts path written"
  Assert-E2EProfileValid "e2e-ssh"
  Shot "connections-ssh-saved"

  Write-Host "[gui-e2e][connections] SSH edit: validation jumps to owning tab + echo"
  Set-E2EFilter $C "e2e-ssh"
  Open-E2EModalAt @{ X = $C.RowX; Y = $C.Row0Y } $C $pageBaseline "SSH row opens edit modal"
  $sshEditT = Get-E2EContentTop $C $false $true
  # General is the initial edit tab; clear Host.
  Set-E2EFieldText (Get-E2ERowInputPoint $C $sshEditT) ""
  # Move to Security tab, then Save: validation must switch to General and show error.
  $editSecTab = Get-E2ETabPoint $C $false 2
  Click-ConnRel $editSecTab.X $editSecTab.Y
  Start-Sleep -Milliseconds 260
  $tabRegion = @{ X = $C.ControlLeft; Y = $sshEditT; W = 320; H = 150 }
  $securityHash = Get-ConnRegionHash $tabRegion.X $tabRegion.Y $tabRegion.W $tabRegion.H
  Combo @($VK.Ctrl) $VK.Enter
  Start-Sleep -Milliseconds 500
  Shot "connection-modal-ssh-validation"
  $errorHash = Get-ConnRegionHash $tabRegion.X $tabRegion.Y $tabRegion.W $tabRegion.H
  $openHash = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
  Check ($openHash -ne $pageBaseline) "invalid SSH save keeps the edit modal open"
  Check ($errorHash -ne $securityHash) "invalid save switched from Security back to the General tab content"
  Check ((Invoke-Cli @("profile", "show", "e2e-ssh")).data.content -match "host:\s*10\.20\.30\.405") "invalid save did not modify the stored profile"
  # Restore Host on General, append to Username (proves edit form was prefilled).
  $editGeneralTab = Get-E2ETabPoint $C $false 0
  Click-ConnRel $editGeneralTab.X $editGeneralTab.Y
  Start-Sleep -Milliseconds 260
  Set-E2EFieldText (Get-E2ERowInputPoint $C $sshEditT) "10.20.30.5"
  $editUserRow = Get-E2ENextTop (Get-E2ENextTop $sshEditT 48) 48
  Append-E2EFieldText (Get-E2ERowInputPoint $C $editUserRow) "x"
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "SSH edit saved after validation fix"
  $sshEdited = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-ssh")
    if ($p.data.content -match "host:\s*10\.20\.30\.5\b") { $p } else { $null }
  } 8000 "SSH edit persisted"
  $sec = $sshEdited.data.content
  Check ($sec -match "username:\s*deployx") "edit form prefilled username (appended suffix persisted)"
  Check ($sec -match "private_key:\s*~/\.ssh/id_ed25519_e2e" -and $sec -match "policy:\s*strict") "SSH edit preserved Auth/Security fields"
  Assert-E2EProfileValid "e2e-ssh"
  Pass "SSH tabs, draft preservation, validation tab jump and edit echo work"

  # ------------------------------------------------------------------
  # WSL: General + Environment tabs
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] new WSL config"
  Set-E2EFilter $C ""
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens modal for WSL"
  $wslKind = Get-E2EKindsPoint $C "wsl"
  Click-ConnRel $wslKind.X $wslKind.Y
  Start-Sleep -Milliseconds 380
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftIdY } "e2e-wsl"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameNewY } "E2E WSL"
  Click-ConnDouble ($C.IconPresetX0 + 6 * 30) $C.LeftIconPresetNewY   # ubuntu
  Start-Sleep -Milliseconds 220
  $wslT = Get-E2EContentTop $C $true $true
  # General: Distro, Username.
  Set-E2EFieldText (Get-E2ERowInputPoint $C $wslT) "Ubuntu-24.04"
  $wslUserRow = Get-E2ENextTop $wslT 48
  Set-E2EFieldText (Get-E2ERowInputPoint $C $wslUserRow) "e2euser"
  # Environment tab (index 1): ShellPreset(4), ShellProgram, ShellArgs, Cwd, Env.
  $wslEnvTab = Get-E2ETabPoint $C $true 1
  Click-ConnRel $wslEnvTab.X $wslEnvTab.Y
  Start-Sleep -Milliseconds 260
  Click-E2EChoice $C $wslT 4 1   # bash (auto, bash, zsh, fish)
  $row = Get-E2ENextTop $wslT (Get-E2EChoiceHeight 4)
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "/bin/bash"
  $row = Get-E2ENextTop $row 48
  Set-E2EFieldText (Get-E2ERowTextareaPoint $C $row) "-l"
  $row = Get-E2ENextTop $row 88
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "~/wsl"
  $row = Get-E2ENextTop $row 48
  Set-E2EFieldText (Get-E2ERowTextareaPoint $C $row) "E2E_ENV=wsl"
  Shot "connection-modal-wsl-environment"
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "WSL new saved"
  $wslShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-wsl") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "distro:\s*Ubuntu-24\.04") { $p } else { $null }
  } 8000 "WSL profile created via Core"
  $wc = $wslShow.data.content
  Check ($wc -match "type:\s*wsl") "WSL YAML connection.type is wsl"
  Check ($wc -match "distro:\s*Ubuntu-24\.04" -and $wc -match "username:\s*e2euser") "WSL General fields written"
  Check ($wc -match "icon:\s*ubuntu") "WSL icon preset written"
  Check ($wc -match "preset:\s*bash" -and $wc -match "program:\s*/bin/bash") "WSL Environment shell fields written"
  Check ($wc -match 'args:\s*\["-l"\]') "WSL shell args written"
  Check ($wc -match "cwd:\s*~/wsl") "WSL cwd written"
  Check ($wc -match "E2E_ENV:\s*wsl") "WSL env written"
  Assert-E2EProfileValid "e2e-wsl"
  Shot "connections-wsl-saved"

  # Esc on an edit modal closes without saving.
  Set-E2EFilter $C "e2e-wsl"
  $revBeforeEsc = Get-E2EProfileRevision "e2e-wsl"
  Open-E2EModalAt @{ X = $C.RowX; Y = $C.Row0Y } $C $pageBaseline "WSL row opens edit modal"
  Start-Sleep -Milliseconds 220
  Key $VK.Esc
  Wait-E2EModalClosed $C $pageBaseline "Esc closes WSL edit modal"
  Check ((Get-E2EProfileRevision "e2e-wsl") -eq $revBeforeEsc) "Esc on edit modal leaves WSL config unchanged"
  Pass "WSL General/Environment tabs persist and Esc edits cancel"

  # ------------------------------------------------------------------
  # Serial: General + Serial params tabs
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] new Serial config"
  Set-E2EFilter $C ""
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens modal for Serial"
  $serialKind = Get-E2EKindsPoint $C "serial"
  Click-ConnRel $serialKind.X $serialKind.Y
  Start-Sleep -Milliseconds 380
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftIdY } "e2e-serial"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameNewY } "E2E Serial"
  Click-ConnDouble ($C.IconPresetX0 + 3 * 30) $C.LeftIconPresetNewY   # serial
  Start-Sleep -Milliseconds 220
  $serT = Get-E2EContentTop $C $true $true
  # General: Device.
  Set-E2EFieldText (Get-E2ERowInputPoint $C $serT) "COM9"
  # Serial params tab (index 1): Baud, DataBits, Parity(3), StopBits(2),
  # FlowControl(3), Encoding, LineEnding(4).
  $serTab = Get-E2ETabPoint $C $true 1
  Click-ConnRel $serTab.X $serTab.Y
  Start-Sleep -Milliseconds 260
  $row = $serT
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "57600"
  $row = Get-E2ENextTop $row 48
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "7"
  $row = Get-E2ENextTop $row 48
  Click-E2EChoice $C $row 3 2   # even (none, odd, even)
  $row = Get-E2ENextTop $row (Get-E2EChoiceHeight 3)
  Click-E2EChoice $C $row 2 1   # two (one, two)
  $row = Get-E2ENextTop $row (Get-E2EChoiceHeight 2)
  Click-E2EChoice $C $row 3 2   # hardware (none, software, hardware)
  $row = Get-E2ENextTop $row (Get-E2EChoiceHeight 3)
  Set-E2EFieldText (Get-E2ERowInputPoint $C $row) "utf-8"
  $row = Get-E2ENextTop $row 48
  Click-E2EChoice $C $row 4 1   # lf (auto, lf, crlf, cr)
  Shot "connection-modal-serial-params"
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "Serial new saved"
  $serShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-serial") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "device:\s*COM9") { $p } else { $null }
  } 8000 "Serial profile created via Core"
  $src = $serShow.data.content
  Check ($src -match "type:\s*serial") "Serial YAML connection.type is serial"
  Check ($src -match "icon:\s*serial") "Serial icon preset written"
  Check ($src -match "device:\s*COM9" -and $src -match "baud_rate:\s*57600") "Serial device + baud written"
  Check ($src -match "data_bits:\s*7" -and $src -match "parity:\s*even") "Serial data bits + parity written"
  Check ($src -match "stop_bits:\s*two" -and $src -match "flow_control:\s*hardware") "Serial stop bits + flow control written"
  Check ($src -match "encoding:\s*utf-8" -and $src -match "line_ending:\s*lf") "Serial encoding + line ending written"
  Assert-E2EProfileValid "e2e-serial"
  Shot "connections-serial-saved"
  Pass "Serial new config writes all framing parameters"

  # ------------------------------------------------------------------
  # Telnet: General + Connection tabs
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] new Telnet config"
  Set-E2EFilter $C ""
  Open-E2EModalAt $C.NewPoint $C $pageBaseline "New opens modal for Telnet"
  $telKind = Get-E2EKindsPoint $C "telnet"
  Click-ConnRel $telKind.X $telKind.Y
  Start-Sleep -Milliseconds 380
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftIdY } "e2e-telnet"
  Set-E2EFieldText @{ X = $C.LeftNormalX; Y = $C.LeftNameNewY } "E2E Telnet"
  Click-ConnDouble ($C.IconPresetX0 + 4 * 30) $C.LeftIconPresetNewY   # telnet
  Start-Sleep -Milliseconds 220
  $telT = Get-E2EContentTop $C $true $true
  # General: Host, Port.
  Set-E2EFieldText (Get-E2ERowInputPoint $C $telT) "10.0.0.9"
  $telPortRow = Get-E2ENextTop $telT 48
  Set-E2EFieldText (Get-E2ERowInputPoint $C $telPortRow) "2323"
  # Connection tab (index 1): Encoding.
  $telConnTab = Get-E2ETabPoint $C $true 1
  Click-ConnRel $telConnTab.X $telConnTab.Y
  Start-Sleep -Milliseconds 260
  Set-E2EFieldText (Get-E2ERowInputPoint $C $telT) "utf-8"
  Shot "connection-modal-telnet-connection"
  Combo @($VK.Ctrl) $VK.Enter
  Wait-E2EModalClosed $C $pageBaseline "Telnet new saved"
  $telShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-telnet") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "host:\s*10\.0\.0\.9") { $p } else { $null }
  } 8000 "Telnet profile created via Core"
  $tc = $telShow.data.content
  Check ($tc -match "type:\s*telnet") "Telnet YAML connection.type is telnet"
  Check ($tc -match "icon:\s*telnet") "Telnet icon preset written"
  Check ($tc -match "host:\s*10\.0\.0\.9" -and $tc -match "port:\s*2323") "Telnet host + port written"
  Check ($tc -match "encoding:\s*utf-8") "Telnet encoding written"
  # Unsupported Tabby fields must not be rendered/written for Telnet.
  Check (-not ($tc -match "(?m)^\s+line_ending:")) "Telnet writes no unsupported line_ending field"
  Check (-not ($tc -match "(?m)^\s+known_hosts:")) "Telnet writes no unsupported known_hosts block"
  Assert-E2EProfileValid "e2e-telnet"
  Shot "connections-telnet-saved"
  Pass "Telnet new config writes host/port/encoding only"

  # ------------------------------------------------------------------
  # Read-only builtin row: click shows hint, no edit modal
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] read-only builtin config"
  Set-E2EFilter $C "local-default"
  Shot "connections-readonly-filter"
  Click-ConnRel $C.RowX $C.Row0Y
  Start-Sleep -Milliseconds 450
  $roProbe = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
  Check ($roProbe -eq $pageBaseline) "clicking a read-only config row does not open the edit modal"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "clicking a read-only config keeps GUI alive"
  Shot "connections-readonly"
  Set-E2EFilter $C ""
  Pass "read-only builtin config row is not editable"

  # ------------------------------------------------------------------
  # Duplicate + delete confirmation (Esc cancel + confirm)
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] duplicate + delete confirmation"
  Set-E2EFilter $C "e2e-local"
  $beforeDupIds = @((Get-Profiles) | ForEach-Object { $_.id })
  $dupPt = Click-E2ERowAction $C 0 "dup"
  Click-ConnRel $dupPt.X $dupPt.Y
  $dupShow = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "e2e-local-copy") -AllowFail
    if ($p -and $p.data -and $p.data.content -match "id:\s*e2e-local-copy") { $p } else { $null }
  } 8000 "duplicate created e2e-local-copy via Core"
  $dc = $dupShow.data.content
  Check ($dc -match "E2E Local Edited") "duplicate kept the source name prefix"
  Check ($dc -match "icon:\s*bash" -and $dc -match "preset:\s*pwsh") "duplicate copied the source config fields"
  Assert-E2EProfileValid "e2e-local-copy"
  Shot "connections-duplicated"
  Start-Sleep -Milliseconds 500
  Set-E2EFilter $C "e2e-local-copy"
  $delPt = Click-E2ERowAction $C 0 "del"
  Click-ConnRel $delPt.X $delPt.Y
  Start-Sleep -Milliseconds 400
  Shot "connection-delete-confirm"
  $delProbe = Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H
  Check ($delProbe -ne $pageBaseline) "delete confirmation dialog is visible"
  # Cancel button ("Keep") dismisses without deleting.
  Click-ConnRel $C.DeleteCancel.X $C.DeleteCancel.Y
  Start-Sleep -Milliseconds 380
  Check (@(Get-Profiles | Where-Object { $_.id -eq "e2e-local-copy" }).Count -eq 1) "Cancel button keeps the config"
  Check ((Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H) -eq $pageBaseline) "Cancel button closes the delete confirmation dialog"
  # Esc also cancels without deleting.
  Click-ConnRel $delPt.X $delPt.Y
  Start-Sleep -Milliseconds 380
  Key $VK.Esc
  Start-Sleep -Milliseconds 380
  Check (@(Get-Profiles | Where-Object { $_.id -eq "e2e-local-copy" }).Count -eq 1) "Esc cancels delete confirmation and keeps the config"
  Check ((Get-ConnRegionHash $C.Probe.X $C.Probe.Y $C.Probe.W $C.Probe.H) -eq $pageBaseline) "Esc closes the delete confirmation dialog"
  # Delete again and confirm through the danger button.
  Click-ConnRel $delPt.X $delPt.Y
  Start-Sleep -Milliseconds 380
  Click-ConnRel $C.DeleteConfirm.X $C.DeleteConfirm.Y
  $null = Wait-Until {
    $now = Get-Profiles
    if (@($now | Where-Object { $_.id -eq "e2e-local-copy" }).Count -eq 0) { $now } else { $null }
  } 8000 "duplicate removed through confirmation"
  Wait-E2EModalClosed $C $pageBaseline "delete confirmation closes after confirming"
  Shot "connections-duplicate-deleted"
  Pass "duplicate + delete confirmation (cancel/confirm) work via Core"

  # Delete a created config through the same confirmation flow. The WSL row
  # has no type badge, so its hover actions stay flush with the row's right
  # edge (badge rows such as Telnet/Serial place the badge rightmost, as in
  # Tabby, and their actions sit to its left).
  Set-E2EFilter $C "e2e-wsl"
  $delWslPt = Click-E2ERowAction $C 0 "del"
  Click-ConnRel $delWslPt.X $delWslPt.Y
  Start-Sleep -Milliseconds 380
  Click-ConnRel $C.DeleteConfirm.X $C.DeleteConfirm.Y
  $null = Wait-Until {
    $now = Get-Profiles
    if (@($now | Where-Object { $_.id -eq "e2e-wsl" }).Count -eq 0) { $now } else { $null }
  } 8000 "created WSL profile deleted through confirmation"
  Pass "delete confirmation removes a created config via Core"
  Start-Sleep -Milliseconds 400
  Set-E2EFilter $C ""

  # ------------------------------------------------------------------
  # Launch (play) action creates a Core session for the profile
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] launch (play) row action"
  Set-E2EFilter $C "gui-second"
  $sessionsBefore = (Get-Sessions).data.Count
  $playPt = Click-E2ERowAction $C 0 "play"
  $playSession = Click-ConnUntil -Point $playPt -Attempts 3 -TimeoutMs 4000 -What "play launches a session for gui-second" -Cond {
    $s = Get-Sessions
    if ($s.data.Count -gt $sessionsBefore -and @($s.data | Where-Object { $_.profile_id -eq "gui-second" }).Count -ge 1) { $s } else { $null }
  }
  Check ($null -ne $playSession) "play action opened a Core session for gui-second"
  Shot "connections-launched"
  Set-E2EFilter $C ""

  # ------------------------------------------------------------------
  # Default terminal action updates global.yaml while keeping comments
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][connections] default terminal action"
  Set-E2EFilter $C "gui-second"
  $defaultPt = Click-E2ERowAction $C 0 "default"
  $defaultSaved = Click-ConnUntil -Point $defaultPt -Attempts 3 -TimeoutMs 4000 -What "default terminal gui-second" -Cond {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "default_profile:\s*gui-second") { $p } else { $null }
  }
  Check ($null -ne $defaultSaved -and $defaultSaved.data.content -match "default_profile:\s*gui-second") "default action set workspace.default_profile to gui-second"
  Check ($null -ne $defaultSaved -and $defaultSaved.data.content -match "# e2e-global-comment") "setting the default terminal preserved YAML comments"
  Shot "connections-default-set"
  Set-E2EFilter $C "gui-local"
  $restorePt = Click-E2ERowAction $C 0 "default"
  $defaultRestored = Click-ConnUntil -Point $restorePt -Attempts 3 -TimeoutMs 4000 -What "default terminal gui-local" -Cond {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "default_profile:\s*gui-local") { $p } else { $null }
  }
  Check ($null -ne $defaultRestored -and $defaultRestored.data.content -match "default_profile:\s*gui-local") "default action restored workspace.default_profile to gui-local"
  Shot "connections-default-restored"
  Set-E2EFilter $C ""
  Pass "connections control matrix passed"
}
