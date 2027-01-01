# Module: terminal
# Terminal right-click context menu (select all / copy / clear), native
# status-bar recording toggle (Core session.logging, source=gui), and basic
# terminal I/O.

function Invoke-GuiE2ETerminal {
  $L = Get-UiLayout
  $T = $L.Terminal
  $M = $T.Menu
  Write-Host "[gui-e2e][terminal] basic terminal input/output"

  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened gui-local ($sid1)"
  # Core can report the session before the GUI has mounted the terminal
  # surface; clicking the pending placeholder leaves input unfocused.
  $null = Wait-TerminalMounted -SessionId $sid1 -TimeoutMs 8000

  Release-Mods
  Disable-Ime
  Start-Sleep -Milliseconds 80
  Click-Rel $T.Focus.X $T.Focus.Y
  Start-Sleep -Milliseconds 180
  Type-Ascii "set G=TERMOK"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  Type-Ascii "echo %G%_7c1d"
  Key $VK.Enter
  Start-Sleep -Milliseconds 400
  Shot "terminal-typed"
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "TERMOK_7c1d", "--timeout-ms", "800", "--interval-ms", "80")
      $true
    } catch { $false }
  } 12000 "terminal keyboard output TERMOK_7c1d" | Out-Null
  Pass "terminal keyboard input reached session and output rendered"
  Shot "terminal-output"

  Write-Host "[gui-e2e][terminal] right-click context menu (select all / copy / clear)"
  $itemX = $M.X + $M.ItemXOffset
  $rowCopyOrPaste = $M.Y + $M.FirstCenter
  $rowSelectAllNoSel = $M.Y + $M.FirstCenter + 1 * $M.RowHeight
  $rowClearWithSel = $M.Y + $M.FirstCenter + 4 * $M.RowHeight

  # No selection: rows are Paste (0) / Select All (1) / Search (2) / Clear (3).
  Click-Rel $M.X $M.Y 1
  Start-Sleep -Milliseconds 300
  Shot "term-context-menu"
  Click-Rel $itemX $rowSelectAllNoSel
  Start-Sleep -Milliseconds 250
  Shot "term-select-all"

  # With a selection: Copy is row 0, Clear is row 4.
  Click-Rel $M.X $M.Y 1
  Start-Sleep -Milliseconds 250
  Click-Rel $itemX $rowCopyOrPaste
  Start-Sleep -Milliseconds 350
  $clip = Get-Clipboard -Raw
  Check ($clip -match "TERMOK_7c1d") "right-click select-all + copy placed terminal text on clipboard"

  Click-Rel $M.X $M.Y 1
  Start-Sleep -Milliseconds 250
  Click-Rel $itemX $rowClearWithSel
  Start-Sleep -Milliseconds 350
  Shot "term-cleared"
  $snapCleared = Wait-Until {
    $snap = Invoke-Cli @("session", "snapshot", $sid1)
    if ($snap.data.text -notmatch "TERMOK_7c1d") { $snap } else { $null }
  } 5000 "Core clear applied"
  Check ($null -ne $snapCleared) "context-menu clear clears the Core viewport and scrollback"
  $sessionStill = Invoke-Cli @("session", "list")
  Check ([bool]($sessionStill.data | Where-Object { $_.id -eq $sid1 })) "context-menu clear keeps the running Core session"

  Write-Host "[gui-e2e][terminal] status-bar recording toggle"
  Test-StatusRecordingToggle -SessionId $sid1 -Marker "GUI_REC_MARKER_4c2a" -Point $L.StatusBar.Record -ShotPrefix "terminal-"
}
