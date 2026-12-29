# Module: connections
# Real GPU window end-to-end: Settings -> Configs & connections with the real
# `rabby-gui.exe` (real rendering, real OS mouse/keyboard, Windows UIA
# AutomationId lookup), creating/editing saved connections through the UI and
# opening real sessions for Local, WSL, SSH, Telnet and Serial (COM3).

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$script:RealSshKeyMarker = "rabby-e2e-real-gpu"
$script:RealTelnetPassword = "pttest-e2e-pass-7731"

function Get-E2EClientOrigin {
  $e = $script:E2E
  $origin = New-Object RabbyGuiE2E+POINT
  $origin.X = 0
  $origin.Y = 0
  [RabbyGuiE2E]::ClientToScreen($e.Hwnd, [ref]$origin) | Out-Null
  return $origin
}

function Find-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $e = $script:E2E
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($e.Hwnd)
      if ($null -ne $root) {
        $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -ne $el) { return $el }
      }
    } catch { }
    Start-Sleep -Milliseconds 100
  }
  return $null
}

function Wait-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    $found = Find-E2EUiaId -Id $Id -TimeoutMs 120
    if ($null -ne $found) { return $found }
    Start-Sleep -Milliseconds 100
  }
  return $null
}

function Wait-E2EUiaAbsent {
  param([string]$Id, [int]$TimeoutMs = 8000)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    if ($null -eq (Find-E2EUiaId -Id $Id -TimeoutMs 100)) { return $true }
    Start-Sleep -Milliseconds 100
  }
  return $false
}

function Get-E2EUiaPoint {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $el = Wait-E2EUiaId -Id $Id -TimeoutMs $TimeoutMs
  if ($null -eq $el) { Fail "UIA element not found: $Id" }
  $rect = $el.Current.BoundingRectangle
  if ([double]::IsInfinity($rect.X) -or $rect.Width -le 0 -or $rect.Height -le 0) {
    Fail "UIA element has invalid bounds: $Id ($($rect.X),$($rect.Y) $($rect.Width)x$($rect.Height))"
  }
  $origin = Get-E2EClientOrigin
  return @{
    X = [int]($rect.X - $origin.X + $rect.Width / 2)
    Y = [int]($rect.Y - $origin.Y + $rect.Height / 2)
  }
}

function Click-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $pt = Get-E2EUiaPoint -Id $Id -TimeoutMs $TimeoutMs
  Click-Rel $pt.X $pt.Y
  Start-Sleep -Milliseconds 200
}

function Move-Rel {
  param([int]$X, [int]$Y)
  $e = $script:E2E
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
  [RabbyGuiE2E]::SetCursorPos($e.Left + $X, $e.Top + $Y) | Out-Null
  Start-Sleep -Milliseconds 90
  [RabbyGuiE2E]::SetCursorPos($e.Left + $X + 2, $e.Top + $Y) | Out-Null
  Start-Sleep -Milliseconds 80
  [RabbyGuiE2E]::SetCursorPos($e.Left + $X, $e.Top + $Y) | Out-Null
  Start-Sleep -Milliseconds 160
}

function Click-E2EUiaRowAction {
  param([string]$RowId, [string]$ActionId, [int]$TimeoutMs = 5000)
  $rp = Get-E2EUiaPoint -Id $RowId -TimeoutMs $TimeoutMs
  Move-Rel $rp.X $rp.Y
  Start-Sleep -Milliseconds 180
  Click-E2EUiaId $ActionId $TimeoutMs
}

function Set-E2EUiaInput {
  param([string]$Id, [string]$Value, [int]$TimeoutMs = 5000)
  $pt = Get-E2EUiaPoint -Id $Id -TimeoutMs $TimeoutMs
  Click-Rel $pt.X $pt.Y
  Start-Sleep -Milliseconds 140
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 80
  if ([string]::IsNullOrEmpty($Value)) { Key $VK.Backspace } else { Type-Ascii $Value }
  Start-Sleep -Milliseconds 140
}

function Select-E2EUiaDropdown {
  param([string]$TriggerId, [int]$RowIndex, [int]$TimeoutMs = 5000)
  Click-E2EUiaId $TriggerId $TimeoutMs
  $rowId = "ui-dropdown-row-$RowIndex"
  Wait-E2EUiaId -Id $rowId -TimeoutMs $TimeoutMs | Out-Null
  Click-E2EUiaId $rowId $TimeoutMs
  Start-Sleep -Milliseconds 150
}

function Get-E2EUiaDump {
  param([int]$Max = 60)
  try {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($script:E2E.Hwnd)
    $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
      [System.Windows.Automation.Condition]::TrueCondition)
    $ids = @()
    $names = @()
    foreach ($item in $all) {
      $aid = $item.Current.AutomationId
      if ($aid) { $ids += $aid }
      if ($names.Count -lt 10) { $names += ($item.Current.Name + "|" + $item.Current.ControlType.ProgrammaticName) }
    }
    return "count=$($all.Count) ids=[" + (($ids | Select-Object -First $Max) -join ",") + "] names=[" + ($names -join ";") + "]"
  } catch { return "dump failed: $_" }
}

function Open-E2EConnectionsPage {
  $newBtn = Find-E2EUiaId -Id "connections-new" -TimeoutMs 300
  if ($null -ne $newBtn) { return }
  $nav = Find-E2EUiaId -Id "settings-nav-connections" -TimeoutMs 300
  if ($null -eq $nav) {
    $gear = Wait-E2EUiaId -Id "open-global" -TimeoutMs 6000
    if ($null -eq $gear) {
      Write-Diag ("UIA ids on terminal: " + (Get-E2EUiaDump 60))
      Fail "UIA element not found: open-global"
    }
    Click-E2EUiaId "open-global" 6000
    Wait-E2EUiaId -Id "settings-nav-connections" -TimeoutMs 6000 | Out-Null
  }
  Click-E2EUiaId "settings-nav-connections" 6000
  $new = Wait-E2EUiaId -Id "connections-new" -TimeoutMs 6000
  if ($null -eq $new) { Fail "connections page did not open" }
  Start-Sleep -Milliseconds 250
}

function Get-E2EProfileByName {
  param([string]$Name)
  $all = Get-Profiles
  return ($all | Where-Object { $_.name -eq $Name } | Select-Object -First 1)
}

function Wait-E2EProfileByName {
  param([string]$Name, [int]$TimeoutMs = 8000)
  $hit = Wait-For {
    $p = Get-E2EProfileByName -Name $Name
    if ($null -ne $p) { $p } else { $null }
  } $TimeoutMs
  if ($null -eq $hit) { Fail "profile not created: $Name" }
  return $hit
}

function Get-E2EProfileContent {
  param([string]$Id)
  $r = Invoke-Cli @("profile", "show", $Id)
  return [string]$r.data.content
}

function Open-E2ENewTemplateModal {
  param([int]$TemplateIndex, [int]$TimeoutMs = 6000)
  Open-E2EConnectionsPage
  Click-E2EUiaId "connections-new" $TimeoutMs
  Wait-E2EUiaId -Id "connections-new-profile" -TimeoutMs $TimeoutMs | Out-Null
  Click-E2EUiaId "connections-new-profile" $TimeoutMs
  $rowId = "connections-picker-row-$TemplateIndex"
  Wait-E2EUiaId -Id $rowId -TimeoutMs $TimeoutMs | Out-Null
  Click-E2EUiaId $rowId $TimeoutMs
  Wait-E2EUiaId -Id "connection-modal-save" -TimeoutMs $TimeoutMs | Out-Null
  Start-Sleep -Milliseconds 250
}

function Save-E2EConnectionModal {
  param([int]$TimeoutMs = 10000)
  Click-E2EUiaId "connection-modal-save" $TimeoutMs
  $closed = Wait-E2EUiaAbsent -Id "connection-modal-save" -TimeoutMs $TimeoutMs
  if (-not $closed) { Fail "connection modal did not close after save" }
  Start-Sleep -Milliseconds 300
}

function Wait-E2ESessionText {
  param([string]$SessionId, [string]$Text, [int]$TimeoutMs = 15000)
  $hit = Wait-For {
    try {
      $null = Invoke-Cli @("session", "wait", $SessionId, "--text", $Text, "--timeout-ms", "$TimeoutMs", "--interval-ms", "100")
      $true
    } catch { $false }
  } ($TimeoutMs + 2500)
  if (-not $hit) { Fail "session $SessionId did not show text: $Text" }
}

function Send-E2ESessionKeys {
  param([string]$Text)
  Ensure-Foreground
  Disable-Ime
  Click-Rel 720 420
  Start-Sleep -Milliseconds 220
  Type-Ascii $Text
  Key $VK.Enter
  Start-Sleep -Milliseconds 180
}

function Start-E2ESessionFromRow {
  param([string]$ProfileId, [int]$TimeoutMs = 15000)
  Open-E2EConnectionsPage
  $before = @((Get-Sessions).data | ForEach-Object { $_.id })
  Click-E2EUiaRowAction -RowId "conn-row-$ProfileId" -ActionId "conn-play-$ProfileId" -TimeoutMs 6000
  $hit = Wait-Until {
    $s = Get-Sessions
    $new = @($s.data | Where-Object {
      $_.profile_id -eq $ProfileId -and ($before -notcontains $_.id)
    }) | Select-Object -First 1
    if ($null -ne $new) { $new } else { $null }
  } $TimeoutMs "session for $ProfileId"
  return $hit.id
}

function Ensure-E2EWslServices {
  $ok = $false
  try {
    $c1 = New-Object System.Net.Sockets.TcpClient
    $c1.Connect("127.0.0.1", 2222); $c1.Close()
    $c2 = New-Object System.Net.Sockets.TcpClient
    $c2.Connect("127.0.0.1", 2323); $c2.Close()
    $ok = $true
  } catch { $ok = $false }
  if (-not $ok) {
    $scriptText = @'
set -e
mkdir -p /run/sshd /tmp/rabby-e2e-svc
echo 'pttest:pttest-e2e-pass-7731' | chpasswd
if ! ss -ltn | grep -q ':2222 '; then
  cat > /tmp/rabby-e2e-svc/sshd_config <<'CFG'
Port 2222
ListenAddress 0.0.0.0
HostKey /etc/ssh/ssh_host_ed25519_key
HostKey /etc/ssh/ssh_host_rsa_key
PasswordAuthentication yes
PubkeyAuthentication yes
PermitRootLogin yes
UsePAM no
StrictModes no
PrintMotd no
UseDNS no
PidFile /tmp/rabby-e2e-svc/sshd.pid
Subsystem sftp internal-sftp
CFG
  /usr/sbin/sshd -f /tmp/rabby-e2e-svc/sshd_config -E /tmp/rabby-e2e-svc/sshd.log
fi
if ! ss -ltn | grep -q ':2323 '; then
  printf '2323 stream tcp nowait root /usr/sbin/telnetd telnetd -h\n' > /tmp/rabby-e2e-svc/inetd.conf
  nohup /usr/sbin/inetutils-inetd --pidfile=/tmp/rabby-e2e-svc/inetd.pid /tmp/rabby-e2e-svc/inetd.conf > /tmp/rabby-e2e-svc/inetd.log 2>&1 &
fi
sleep 1
ss -ltn | grep -E ':2222|:2323'
'@
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($scriptText))
    & wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "echo $b64 | base64 -d | bash" 2>&1 | Out-Null
    Start-Sleep -Milliseconds 600
  }
  $deadline = [DateTime]::UtcNow.AddSeconds(8)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $c1 = New-Object System.Net.Sockets.TcpClient
      $c1.Connect("127.0.0.1", 2222); $c1.Close()
      $c2 = New-Object System.Net.Sockets.TcpClient
      $c2.Connect("127.0.0.1", 2323); $c2.Close()
      return
    } catch { Start-Sleep -Milliseconds 250 }
  }
  Fail "WSL SSH(2222)/Telnet(2323) services are not reachable"
}

function Install-E2ETempSshKey {
  $e = $script:E2E
  $keyWin = Join-Path $e.Tmp "real_e2e_ed25519"
  $keyBash = $keyWin -replace '\\', '/'
  & "C:\Program Files\Git\bin\bash.exe" -lc "rm -f '$keyBash' '$keyBash.pub'; ssh-keygen -t ed25519 -N '' -f '$keyBash' -q" | Out-Null
  if (-not (Test-Path -LiteralPath "$keyWin.pub")) { Fail "failed to generate SSH temp key" }
  $pub = (Get-Content -LiteralPath "$keyWin.pub" -Raw).Trim()
  $marker = $script:RealSshKeyMarker
  $scriptText = @"
set -e
mkdir -p /home/pttest/.ssh
touch /home/pttest/.ssh/authorized_keys
grep -v '$marker' /home/pttest/.ssh/authorized_keys > /tmp/rabby-e2e-ak.tmp || true
printf '%s %s\n' '$pub' '$marker' >> /tmp/rabby-e2e-ak.tmp
mv /tmp/rabby-e2e-ak.tmp /home/pttest/.ssh/authorized_keys
chown pttest:pttest /home/pttest/.ssh/authorized_keys
chmod 600 /home/pttest/.ssh/authorized_keys
"@
  $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($scriptText))
  & wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "echo $b64 | base64 -d | bash"
  if ($LASTEXITCODE -ne 0) { Fail "failed to install SSH temp public key in WSL" }
  return ($keyWin -replace '\\', '/')
}

function Remove-E2ETempSshKey {
  $marker = $script:RealSshKeyMarker
  $scriptText = @"
if [ -f /home/pttest/.ssh/authorized_keys ]; then
  grep -v '$marker' /home/pttest/.ssh/authorized_keys > /tmp/rabby-e2e-ak.tmp || true
  mv /tmp/rabby-e2e-ak.tmp /home/pttest/.ssh/authorized_keys
  chown pttest:pttest /home/pttest/.ssh/authorized_keys
  chmod 600 /home/pttest/.ssh/authorized_keys
fi
"@
  try {
    $b64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($scriptText))
    & wsl.exe -d Ubuntu-24.04 -u root -- bash -lc "echo $b64 | base64 -d | bash" 2>&1 | Out-Null
  } catch { }
}

function Invoke-GuiE2EConnections {
  $L = Get-UiLayout
  $e = $script:E2E
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"

  Ensure-E2EWslServices
  Pass "WSL SSH(2222) and Telnet(2323) test services reachable from Windows"
  $sshKeyForward = Install-E2ETempSshKey

  try {
    Write-Host "[gui-e2e][connections] open settings -> connections via UIA"
    Ensure-Foreground
    Disable-Ime
    Open-E2EConnectionsPage
    Check ($null -ne (Wait-E2EUiaId -Id "connections-new" -TimeoutMs 5000)) "UIA finds connections-new on the real GPU connections page"
    Check ($null -ne (Wait-E2EUiaId -Id "conn-row-gui-local" -TimeoutMs 5000)) "UIA finds conn-row-gui-local in the real GPU list"
    Shot "connections-page"

    # ------------------------------------------------------------------
    # Edit existing Local profile through the real modal.
    # ------------------------------------------------------------------
    Write-Host "[gui-e2e][connections] edit Local profile via real modal"
    Click-E2EUiaId "conn-row-gui-local" 5000
    $save = Wait-E2EUiaId -Id "connection-modal-save" -TimeoutMs 6000
    Check ($null -ne $save) "row click opens the Local edit modal"
    Check ($null -ne (Wait-E2EUiaId -Id "cu-input:modal.local_command" -TimeoutMs 3000)) "Local edit modal renders the command line input"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-colors" -TimeoutMs 3000)) "Local edit modal renders the Colors tab"
    Check ($null -ne (Wait-E2EUiaId -Id "ui-local-run-admin" -TimeoutMs 3000)) "Local edit modal renders the Run as administrator toggle"
    Click-E2EUiaId "connection-tab-colors" 3000
    Check ($null -ne (Wait-E2EUiaId -Id "ui-select-Theme" -TimeoutMs 3000)) "Local Colors tab renders the color scheme selector"
    Click-E2EUiaId "connection-tab-general" 3000
    Wait-E2EUiaId -Id "cu-input:modal.color" -TimeoutMs 3000 | Out-Null
    Set-E2EUiaInput "cu-input:modal.color" "#123456"
    Shot "connections-local-modal"
    Save-E2EConnectionModal
    $localYaml = Wait-Until {
      $c = Get-E2EProfileContent "gui-local"
      if ($c -match "#123456") { $c } else { $null }
    } 6000 "Local color persisted"
    Check ($localYaml -match "(?s)color:\s*['""]?#123456") "Local edit saved color to Core YAML"
    Pass "Local profile edit modal reads/writes through the real GPU UI"

    # ------------------------------------------------------------------
    # Create SSH (key auth), Serial COM3 and Telnet profiles via real modal.
    # ------------------------------------------------------------------
    Write-Host "[gui-e2e][connections] create SSH profile via real modal"
    Open-E2ENewTemplateModal 0
    Set-E2EUiaInput "cu-input:modal.name" "real-ssh"
    Set-E2EUiaInput "cu-input:modal.host" "127.0.0.1"
    Set-E2EUiaInput "cu-input:modal.port" "2222"
    Set-E2EUiaInput "cu-input:modal.username" "pttest"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-ciphers" -TimeoutMs 3000)) "SSH modal renders the Ciphers tab"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-colors" -TimeoutMs 3000)) "SSH modal renders the Colors tab"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-login-scripts" -TimeoutMs 3000)) "SSH modal renders the Login scripts tab"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-input" -TimeoutMs 3000)) "SSH modal renders the Input tab"
    Select-E2EUiaDropdown "ui-select-ConnectionMode" 3 4000
    Check ($null -ne (Wait-E2EUiaId -Id "cu-input:modal.socks_host" -TimeoutMs 3000)) "SSH SOCKS proxy mode renders proxy host input"
    Select-E2EUiaDropdown "ui-select-ConnectionMode" 0 4000
    Wait-E2EUiaId -Id "cu-input:modal.host" -TimeoutMs 3000 | Out-Null
    Click-E2EUiaId "ui-auth-key" 4000
    Wait-E2EUiaId -Id "ui-ssh-add-key" -TimeoutMs 3000 | Out-Null
    Click-E2EUiaId "ui-ssh-add-key" 4000
    Set-E2EUiaInput "cu-input:modal.privkey.0" $sshKeyForward
    Shot "connections-ssh-modal"
    Save-E2EConnectionModal 12000
    $sshProfile = Wait-E2EProfileByName "real-ssh" 8000
    $sshYaml = Get-E2EProfileContent $sshProfile.id
    Check ($sshYaml -match "type:\s*ssh" -and $sshYaml -match "host:\s*127\.0\.0\.1" -and $sshYaml -match "port:\s*2222") "SSH profile saved via real UI"
    Check ($sshYaml -match "method:\s*private_key" -and $sshYaml -match [regex]::Escape($sshKeyForward)) "SSH key-auth fields saved via real UI"

    Write-Host "[gui-e2e][connections] create Serial profile via real modal"
    Open-E2ENewTemplateModal 2
    Set-E2EUiaInput "cu-input:modal.name" "real-serial"
    Set-E2EUiaInput "cu-input:modal.device" "COM3"
    Set-E2EUiaInput "cu-input:modal.baud" "9600"
    Check ($null -ne (Wait-E2EUiaId -Id "ui-select-InputMode" -TimeoutMs 3000)) "Serial modal renders stream input mode"
    Check ($null -ne (Wait-E2EUiaId -Id "ui-select-OutputMode" -TimeoutMs 3000)) "Serial modal renders stream output mode"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-login-scripts" -TimeoutMs 3000)) "Serial modal renders Login scripts tab"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-input" -TimeoutMs 3000)) "Serial modal renders Input tab"
    Shot "connections-serial-modal"
    Save-E2EConnectionModal 10000
    $serialProfile = Wait-E2EProfileByName "real-serial" 8000
    $serialYaml = Get-E2EProfileContent $serialProfile.id
    Check ($serialYaml -match "type:\s*serial" -and $serialYaml -match "device:\s*COM3" -and $serialYaml -match "baud_rate:\s*9600") "Serial profile saved via real UI"

    Write-Host "[gui-e2e][connections] create Telnet profile via real modal"
    Open-E2ENewTemplateModal 1
    Set-E2EUiaInput "cu-input:modal.name" "real-telnet"
    Set-E2EUiaInput "cu-input:modal.host" "127.0.0.1"
    Set-E2EUiaInput "cu-input:modal.port" "2323"
    Check ($null -ne (Wait-E2EUiaId -Id "ui-select-InputMode" -TimeoutMs 3000)) "Telnet modal renders stream input mode"
    Check ($null -ne (Wait-E2EUiaId -Id "ui-select-OutputNewlines" -TimeoutMs 3000)) "Telnet modal renders stream output newlines"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-login-scripts" -TimeoutMs 3000)) "Telnet modal renders Login scripts tab"
    Check ($null -ne (Wait-E2EUiaId -Id "connection-tab-input" -TimeoutMs 3000)) "Telnet modal renders Input tab"
    Shot "connections-telnet-modal"
    Save-E2EConnectionModal 10000
    $telnetProfile = Wait-E2EProfileByName "real-telnet" 8000
    $telnetYaml = Get-E2EProfileContent $telnetProfile.id
    Check ($telnetYaml -match "type:\s*telnet" -and $telnetYaml -match "host:\s*127\.0\.0\.1" -and $telnetYaml -match "port:\s*2323") "Telnet profile saved via real UI"

    Write-Host "[gui-e2e][connections] clone auto WSL profile via real row action"
    Open-E2EConnectionsPage
    Set-E2EUiaInput "connections-filter-box" "auto-wsl-ubuntu-24-04"
    Wait-E2EUiaId -Id "conn-row-auto-wsl-ubuntu-24-04" -TimeoutMs 4000 | Out-Null
    Click-E2EUiaRowAction -RowId "conn-row-auto-wsl-ubuntu-24-04" -ActionId "conn-dup-auto-wsl-ubuntu-24-04" -TimeoutMs 6000
    $wslModalSave = Wait-E2EUiaId -Id "connection-modal-save" -TimeoutMs 6000
    if ($null -eq $wslModalSave) { Fail "WSL clone modal did not open" }
    Set-E2EUiaInput "cu-input:modal.name" "real-wsl"
    Set-E2EUiaInput "cu-input:modal.wsl_distro" "Ubuntu-24.04"
    Set-E2EUiaInput "cu-input:modal.wsl_user" "root"
    Shot "connections-wsl-modal"
    Save-E2EConnectionModal 10000
    $wslProfile = Wait-E2EProfileByName "real-wsl" 8000
    $wslYaml = Get-E2EProfileContent $wslProfile.id
    Check ($wslYaml -match "type:\s*wsl" -and $wslYaml -match "distro:\s*Ubuntu-24\.04" -and $wslYaml -match "username:\s*root") "WSL profile cloned and saved via real UI"
    Shot "connections-created-list"
    Set-E2EUiaInput "connections-filter-box" ""
    Start-Sleep -Milliseconds 250

    # ------------------------------------------------------------------
    # Open and verify real sessions through the GPU connections list UI.
    # ------------------------------------------------------------------
    Write-Host "[gui-e2e][connections] open real Local session via row play"
    $sidLocal = Start-E2ESessionFromRow "gui-local"
    Start-Sleep -Milliseconds 700
    Send-E2ESessionKeys "echo REAL_LOCAL_OK"
    Wait-E2ESessionText $sidLocal "REAL_LOCAL_OK" 12000
    Shot "connections-local-session"
    Pass "real GPU Local session connects and runs a command"

    Write-Host "[gui-e2e][connections] open real WSL session via row play"
    $sidWsl = Start-E2ESessionFromRow $wslProfile.id
    Start-Sleep -Milliseconds 1200
    Send-E2ESessionKeys "echo REAL_WSL_OK"
    Wait-E2ESessionText $sidWsl "REAL_WSL_OK" 15000
    Shot "connections-wsl-session"
    Pass "real GPU WSL session connects and runs a command"

    Write-Host "[gui-e2e][connections] open real SSH session via row play"
    $sidSsh = Start-E2ESessionFromRow $sshProfile.id 15000
    Start-Sleep -Milliseconds 1800
    Send-E2ESessionKeys "echo REAL_SSH_OK"
    Wait-E2ESessionText $sidSsh "REAL_SSH_OK" 15000
    Shot "connections-ssh-session"
    Pass "real GPU SSH session (key auth to WSL sshd:2222) connects and runs a command"

    Write-Host "[gui-e2e][connections] SSH session SFTP status button opens file sidebar"
    Check ($null -ne (Find-E2EUiaId -Id "status-sftp" -TimeoutMs 3000)) "SSH session exposes the status-sftp button"
    Click-E2EUiaId "status-sftp" 4000 | Out-Null
    Check ($null -ne (Wait-E2EUiaId -Id "sftp-refresh" -TimeoutMs 6000)) "SFTP sidebar opens for the SSH session"
    Check ($null -ne (Find-E2EUiaId -Id "sftp-mkdir" -TimeoutMs 2500)) "SFTP sidebar renders mkdir control"
    $sftpCliList = Wait-For {
      try {
        $r = Invoke-Cli @("sftp", "list", $sidSsh, "/home/pttest")
        if ($r.result -eq "sftpListed" -and $r.data.files.Count -gt 0) { $r } else { $null }
      } catch { $null }
    } 8000
    Check ($null -ne $sftpCliList) "SFTP sidebar/Core lists remote home entries for the GUI-opened SSH session"
    Shot "connections-ssh-sftp-sidebar"
    Click-E2EUiaId "sftp-close" 4000 | Out-Null
    Check ($null -ne (Wait-E2EUiaAbsent -Id "sftp-refresh" -TimeoutMs 3000)) "SFTP sidebar closes via its close button"

    Write-Host "[gui-e2e][connections] open real Serial session via row play"
    $sidSerial = Start-E2ESessionFromRow $serialProfile.id 15000
    Start-Sleep -Milliseconds 700
    Ensure-Foreground
    Disable-Ime
    Click-Rel 720 420
    Start-Sleep -Milliseconds 200
    Type-Ascii "help"
    Key $VK.Enter
    Wait-E2ESessionText $sidSerial "ESP8266" 15000
    Shot "connections-serial-session"
    Pass "real GPU Serial session (COM3 9600) talks to the ESP8266"

    Write-Host "[gui-e2e][connections] open real Telnet session via row play"
    $sidTelnet = Start-E2ESessionFromRow $telnetProfile.id 15000
    Wait-E2ESessionText $sidTelnet "login:" 12000
    Ensure-Foreground
    Disable-Ime
    Click-Rel 720 420
    Start-Sleep -Milliseconds 200
    Type-Ascii "pttest"
    Key $VK.Enter
    Wait-E2ESessionText $sidTelnet "Password:" 10000
    Ensure-Foreground
    Click-Rel 720 420
    Start-Sleep -Milliseconds 150
    Type-Ascii $script:RealTelnetPassword
    Key $VK.Enter
    Start-Sleep -Milliseconds 1200
    Send-E2ESessionKeys "echo REAL_TELNET_OK"
    Wait-E2ESessionText $sidTelnet "REAL_TELNET_OK" 15000
    Shot "connections-telnet-session"
    Pass "real GPU Telnet session (WSL telnetd:2323) logs in and runs a command"
  } finally {
    Remove-E2ETempSshKey
  }
}
