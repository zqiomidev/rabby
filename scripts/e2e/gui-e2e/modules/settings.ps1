# Module: settings
# Gear opens the settings surface; walk all category pages with screenshots;
# application animations toggle persists to global.yaml while preserving
# comments; config-file page renders; Esc returns to the terminal with the
# session intact.

function Invoke-GuiE2ESettings {
  $L = Get-UiLayout
  $S = $L.Settings
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  $sessionCount = $startup.data.Count

  Write-Host "[gui-e2e][settings] gear opens the settings UI"
  Click-Rel $L.TopBar.Gear.X $L.TopBar.Gear.Y
  Start-Sleep -Milliseconds 700
  Shot "settings-application"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "gear opens the in-window settings UI"
  Check ((Get-Sessions).data.Count -eq $sessionCount) "opening settings leaves Core sessions intact"

  Write-Host "[gui-e2e][settings] walk all category pages"
  $pages = @(
    @{ key = "connections"; name = "settings-connections" },
    @{ key = "appearance"; name = "settings-appearance" },
    @{ key = "terminal"; name = "settings-terminal" },
    @{ key = "color-scheme"; name = "settings-colors" },
    @{ key = "config-sync"; name = "settings-sync" },
    @{ key = "hotkeys"; name = "settings-hotkeys" },
    @{ key = "mcp"; name = "settings-mcp" },
    @{ key = "plugins"; name = "settings-plugins" },
    @{ key = "shell"; name = "settings-shell" },
    @{ key = "ssh"; name = "settings-ssh" },
    @{ key = "vault"; name = "settings-vault" },
    @{ key = "window"; name = "settings-window" },
    @{ key = "config-file"; name = "settings-config-file" },
    @{ key = "application"; name = "settings-application-return" }
  )
  foreach ($page in $pages) {
    $navY = $S.Nav[$page.key]
    Click-Rel $S.NavX $navY
    Start-Sleep -Milliseconds 260
    Shot $page.name
    $script:E2E.GuiProc.Refresh()
    Check (-not $script:E2E.GuiProc.HasExited) "settings page $($page.name) rendered"
  }

  Write-Host "[gui-e2e][settings] application toggle persists to global.yaml"
  Click-Rel $S.NavX $S.Nav["application"]
  Start-Sleep -Milliseconds 300
  $beforeToggle = Invoke-Cli @("profile", "show", "global")
  $revToggle = [int]$beforeToggle.data.revision
  $toggle = $S.AppAnimationsToggle
  Click-Rel $toggle.X $toggle.Y
  Start-Sleep -Milliseconds 900
  $afterToggle = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "reduce_motion: true") { $p } else { $null }
  } 5000 "settings toggle persisted to global.yaml"
  Check ($afterToggle.data.content -match "reduce_motion: true") "application settings toggle saved app.reduce_motion to global.yaml"
  Check ($afterToggle.data.content -match "# e2e-global-comment") "settings save preserved YAML comments"
  Check ([int]$afterToggle.data.revision -gt $revToggle) "global.yaml revision advanced after settings save"
  Shot "settings-application-saved"
  Click-Rel $toggle.X $toggle.Y
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "reduce_motion:\s*false") { $p } else { $null }
  } 5000 "settings toggle restored to default"
  Pass "application animation toggle restored to default"
  Start-Sleep -Milliseconds 400

  Write-Host "[gui-e2e][settings] config file page basic"
  Click-Rel $S.NavX $S.Nav["config-file"]
  Start-Sleep -Milliseconds 350
  Shot "settings-config-file-open"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "config file page renders and keeps GUI alive"
  Check (Test-Path -LiteralPath $script:E2E.Profiles) "profile directory exists for config-file helpers"
  # The "Show config file" button is retained (non-right-click entry). External
  # editor assertions are optional: Wait-EditorMarker is kept in lib.ps1 for a
  # future explicit check, but the removed right-click gear entry is not tested.
  Pass "config file page basic checks passed"

  Write-Host "[gui-e2e][settings] Esc returns to terminal"
  Ensure-Foreground
  Start-Sleep -Milliseconds 200
  Key $VK.Esc
  Start-Sleep -Milliseconds 400
  $afterEsc = Get-Sessions
  Check ($afterEsc.data.Count -eq $sessionCount) "Esc closing settings leaves sessions intact"
  Check ($afterEsc.focused_session_id -eq $sid1) "Esc closing settings keeps session focus"
  Shot "terminal-after-settings"
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Release-Mods
  Disable-Ime
  Start-Sleep -Milliseconds 80
  Type-Ascii "echo AFTER_SETTINGS_1"
  Key $VK.Enter
  Wait-Until {
    try {
      $null = Invoke-Cli @("session", "wait", $sid1, "--text", "AFTER_SETTINGS_1", "--timeout-ms", "1000", "--interval-ms", "80")
      $true
    } catch { $false }
  } 10000 "terminal accepts input after closing settings" | Out-Null
  Pass "Esc returns to the active terminal and accepts input"
}
