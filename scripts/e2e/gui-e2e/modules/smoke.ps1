# Module: smoke
# Startup default terminal, Windows foreground double confirmation
# (GetForegroundWindow + PID + title polling), compact toast auto-dismiss,
# and basic keyboard input/output.

function Invoke-GuiE2ESmoke {
  $L = Get-UiLayout
  Write-Host "[gui-e2e][smoke] startup auto-opens the configured default terminal"

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened configured default profile gui-local ($sid1)"
  Check ($startup.focused_session_id -eq $sid1) "startup session is focused"
  Start-Sleep -Milliseconds 700
  Shot "startup-default"

  Write-Host "[gui-e2e][smoke] foreground double confirmation (hwnd + pid + title)"
  $fg = Confirm-GuiForeground -TimeoutMs 6000
  Check ($fg.Hwnd -eq $fg.ExpectedHwnd) "foreground window matches GUI window handle ($($fg.Hwnd))"
  Check ($fg.Pid -eq $fg.ExpectedPid) "foreground window PID matches GUI process ($($fg.Pid))"
  Check ($fg.Title -like "*Dotterm*") "foreground window title identifies Dotterm ('$($fg.Title)')"
  Check ($fg.Matched) "foreground check matched hwnd + PID + title"

  Write-Host "[gui-e2e][smoke] compact toast auto-dismiss"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 250
  $toast = $L.Toast
  $toastBaseline = Get-RegionHash $toast.X $toast.Y $toast.W $toast.H
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'C')
  Start-Sleep -Milliseconds 300
  $toastShown = Get-RegionHash $toast.X $toast.Y $toast.W $toast.H
  Check ($toastShown -ne $toastBaseline) "info toast visible after triggering copy-without-selection"
  Shot "toast-info"
  Start-Sleep -Milliseconds 2500
  $toastGone = Get-RegionHash $toast.X $toast.Y $toast.W $toast.H
  Check ($toastGone -eq $toastBaseline) "info toast auto-dismissed after ~2s"
  Pass "compact toast auto-dismisses and restores the screen"

  Write-Host "[gui-e2e][smoke] basic keyboard input/output"
  Release-Mods
  Disable-Ime
  Start-Sleep -Milliseconds 80
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  $ctrlState = [DottermGuiE2E]::GetAsyncKeyState(0x11)
  Write-Host ("  modifier state before typing: ctrl=0x{0:X4} shift=0x{1:X4} alt=0x{2:X4}" -f $ctrlState, [DottermGuiE2E]::GetAsyncKeyState(0x10), [DottermGuiE2E]::GetAsyncKeyState(0x12))
  Type-Ascii "set G=OKWIN"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  Type-Ascii "echo %G%_9f3a"
  Key $VK.Enter
  Start-Sleep -Milliseconds 400
  Shot "terminal-typed"
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "OKWIN_9f3a", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 12000 "GUI keyboard output OKWIN_9f3a" | Out-Null
  Pass "GUI keyboard input reached session and output rendered"
  Shot "terminal-output"
  $snap = Invoke-Cli @("session", "snapshot", $sid1)
  Check ($snap.data.text -match "OKWIN_9f3a") "terminal snapshot contains typed command output"
}
