# Module: settings
# Scheme A settings surface (13 nav categories, centered grouped cards).
# All interactions prefer stable accessibility ids (UIA AutomationId) and
# verify persisted effects against Core `profile show global`:
#   - nav exposes 13 categories in SettingsPage::ALL and no removed placeholders
#   - General: language dropdown (hot-switch + comment preservation), density,
#     restore-layout toggle
#   - Appearance: Font tab selects/toggles + Color scheme mode/tabs/theme cards
#   - Terminal: anchored right-click dropdown (mouse + keyboard + Esc) + toggles
#   - Hotkeys: filter, capture add, duplicate conflict, remove
#   - Config file: open folder, edit, save
#   - Config sync / Logging / Highlights / Quick commands / Plugins / MCP / About
#     pages render without crashing
#   - Esc returns to the terminal with the session intact and accepting input.

function Get-E2ESettingsGlobalContent {
  $r = Invoke-Cli @("profile", "show", "global")
  return [string]$r.data.content
}

function Wait-E2ESettingsGlobal([string]$Pattern, [int]$TimeoutMs = 4000) {
  $result = Wait-For {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match $Pattern) { $c } else { $null }
  } $TimeoutMs
  return $result
}

function Get-ExplorerWindowPaths {
  $paths = @()
  try {
    $sh = New-Object -ComObject Shell.Application
    foreach ($w in @($sh.Windows())) {
      try { $paths += [string]$w.Document.Folder.Self.Path } catch { }
    }
  } catch { }
  return $paths
}

function Close-ExplorerWindowForPath([string]$Path) {
  try {
    $sh = New-Object -ComObject Shell.Application
    foreach ($w in @($sh.Windows())) {
      try {
        if ([string]$w.Document.Folder.Self.Path -ieq $Path) { $w.Quit() }
      } catch { }
    }
  } catch { }
}

function Wait-ExplorerWindowForPath([string]$Path, [int]$TimeoutMs = 5000) {
  return (Wait-For {
    if ((Get-ExplorerWindowPaths) -contains $Path) { $Path } else { $null }
  } $TimeoutMs)
}

function Invoke-E2ESettingsToggle {
  param([string]$Id, [string]$Pattern, [string]$What)
  $pt = Get-E2EUiaPoint -Id $Id -TimeoutMs 4000
  $hit = Click-Until -Point $pt -Attempts 3 -TimeoutMs 3500 -What $What -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match $Pattern) { $c } else { $null }
  }
  Check ($null -ne $hit) $What
}

function Invoke-E2ESettingsSelect {
  param([string]$TriggerId, [string]$OptionName, [string]$Pattern, [string]$What)
  Select-E2EUiaDropdownByName -TriggerId $TriggerId -OptionName $OptionName
  $hit = Wait-E2ESettingsGlobal $Pattern 3500
  Check ($null -ne $hit) $What
}

function Invoke-GuiE2ESettings {
  $startup = Wait-Until {
    $s = Get-Sessions
    if ($s.data.Count -ge 1) { $s } else { $null }
  } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  $sessionCount = $startup.data.Count

  Write-Host "[gui-e2e][settings] gear opens the settings UI"
  Ensure-Foreground
  Disable-Ime
  Open-Settings
  Shot "settings-general"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "gear opens the in-window settings UI"
  Check ((Get-Sessions).data.Count -eq $sessionCount) "opening settings leaves Core sessions intact"

  Write-Host "[gui-e2e][settings] walk all 13 category pages"
  $pages = @(
    @{ key = "connections"; name = "settings-connections" },
    @{ key = "appearance"; name = "settings-appearance" },
    @{ key = "terminal"; name = "settings-terminal" },
    @{ key = "config-sync"; name = "settings-sync" },
    @{ key = "hotkeys"; name = "settings-hotkeys" },
    @{ key = "plugins"; name = "settings-plugins" },
    @{ key = "config-file"; name = "settings-config-file" },
    @{ key = "logging"; name = "settings-logging" },
    @{ key = "highlights"; name = "settings-highlights" },
    @{ key = "quick-commands"; name = "settings-quick-commands" },
    @{ key = "mcp"; name = "settings-mcp" },
    @{ key = "about"; name = "settings-about" },
    @{ key = "general"; name = "settings-general-return" }
  )
  foreach ($page in $pages) {
    Open-SettingsPage $page.key
    Shot $page.name
    $script:E2E.GuiProc.Refresh()
    Check (-not $script:E2E.GuiProc.HasExited) "settings page $($page.name) rendered"
  }
  foreach ($removed in @("shell", "ssh", "vault")) {
    Check ($null -eq (Find-E2EUiaId -Id "settings-nav-$removed" -TimeoutMs 150)) "removed placeholder page '$removed' is absent from navigation"
  }
  Check ($null -ne (Find-E2EUiaId -Id "settings-nav-about" -TimeoutMs 300)) "about page is pinned as a navigation entry"
  Check ($null -eq (Find-E2EUiaId -Id "open-help" -TimeoutMs 150)) "top bar no longer exposes the removed help popover"

  # ------------------------------------------------------------------
  # General: language dropdown + hot-switch + density + restore layout
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] general language dropdown (anchored, hot-switch, persistence)"
  Open-SettingsPage "general"
  Start-Sleep -Milliseconds 250
  Select-E2EUiaDropdown -TriggerId "settings-language" -RowIndex 2
  $enSaved = Wait-E2ESettingsGlobal "locale:\s*en-US" 4500
  Check ($null -ne $enSaved) "language dropdown selection saved app.locale: en-US"
  if ($null -ne $enSaved) {
    Check ($enSaved -match "# e2e-global-comment") "language change preserved YAML comments"
  }
  Start-Sleep -Milliseconds 250
  Shot "settings-language-english"
  $enHash = Get-RegionHash 360 55 760 260
  Select-E2EUiaDropdown -TriggerId "settings-language" -RowIndex 1
  $zhSaved = Wait-E2ESettingsGlobal "locale:\s*zh-CN" 4500
  Check ($null -ne $zhSaved) "language dropdown selection saved app.locale: zh-CN"
  Start-Sleep -Milliseconds 300
  $zhHash = Get-RegionHash 360 55 760 260
  Check ($zhHash -ne $enHash) "switching language hot-reloads UI text without restart"
  Shot "settings-language-chinese"
  Select-E2EUiaDropdown -TriggerId "settings-language" -RowIndex 0
  $autoSaved = Wait-E2ESettingsGlobal "locale:\s*null" 4500
  Check ($null -ne $autoSaved) "language dropdown auto option saved app.locale: null"
  Start-Sleep -Milliseconds 200

  Select-E2EUiaDropdown -TriggerId "settings-window-density" -RowIndex 2
  $densityComfort = Wait-E2ESettingsGlobal "density:\s*comfortable" 4000
  Check ($null -ne $densityComfort) "density dropdown saved app.density: comfortable"
  Select-E2EUiaDropdown -TriggerId "settings-window-density" -RowIndex 0
  $densityCompact = Wait-E2ESettingsGlobal "density:\s*compact" 4000
  Check ($null -ne $densityCompact) "density dropdown restored app.density: compact"
  Check ($null -ne (Find-E2EUiaId -Id "settings-window-ui-font" -TimeoutMs 500)) "UI font select is rendered"
  Check ($null -ne (Find-E2EUiaId -Id "settings-window-ui-size" -TimeoutMs 500)) "UI font size select is rendered"
  Check ($null -ne (Find-E2EUiaId -Id "settings-window-ui-scale" -TimeoutMs 500)) "UI scale select is rendered"
  Invoke-E2ESettingsToggle -Id "settings-window-restore-layout" -Pattern "restore_layout:\s*false" -What "restore-layout toggle saved workspace.restore_layout: false"
  Invoke-E2ESettingsToggle -Id "settings-window-restore-layout" -Pattern "restore_layout:\s*true" -What "restore-layout toggle restored workspace.restore_layout: true"
  Shot "settings-general-edited"

  # ------------------------------------------------------------------
  # Appearance: Font tab selects/toggles and Color scheme tab
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] appearance font selects and toggles"
  Open-SettingsPage "appearance"
  Start-Sleep -Milliseconds 250
  Click-E2EUiaId "settings-appearance-tab-font" 3000 | Out-Null
  Start-Sleep -Milliseconds 200
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font" -OptionName "Consolas" -Pattern "mono:\s*Consolas" -What "appearance font select saved app.font.mono: Consolas"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font" -OptionName "JetBrains Mono" -Pattern "mono:\s*JetBrains Mono" -What "appearance font select restored app.font.mono: JetBrains Mono"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-size" -OptionName "15" -Pattern "mono_size:\s*15" -What "appearance font size select saved app.font.mono_size: 15"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-size" -OptionName "13" -Pattern "mono_size:\s*13" -What "appearance font size select restored app.font.mono_size: 13"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-line-height" -OptionName "1.5" -Pattern "line_height:\s*1\.5" -What "appearance line height select saved app.font.line_height: 1.5"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-line-height" -OptionName "1.25" -Pattern "line_height:\s*1\.25" -What "appearance line height select restored app.font.line_height: 1.25"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-weight" -OptionName "500" -Pattern "font_weight:\s*500" -What "appearance normal font weight saved app.font.font_weight: 500"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-weight" -OptionName "400" -Pattern "font_weight:\s*400" -What "appearance normal font weight restored app.font.font_weight: 400"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-weight-bold" -OptionName "800" -Pattern "font_weight_bold:\s*800" -What "appearance bold font weight saved app.font.font_weight_bold: 800"
  Invoke-E2ESettingsSelect -TriggerId "settings-appearance-font-weight-bold" -OptionName "700" -Pattern "font_weight_bold:\s*700" -What "appearance bold font weight restored app.font.font_weight_bold: 700"
  Invoke-E2ESettingsToggle -Id "settings-appearance-ligatures" -Pattern "ligatures:\s*false" -What "ligatures toggle saved app.font.ligatures: false"
  Invoke-E2ESettingsToggle -Id "settings-appearance-ligatures" -Pattern "ligatures:\s*true" -What "ligatures toggle restored app.font.ligatures: true"
  Click-E2EUiaId "settings-appearance-cursor-shape" 3000 | Out-Null
  Start-Sleep -Milliseconds 180
  Click-E2EUiaId "settings-dropdown-2" 3000 | Out-Null
  $cursorUnderline = Wait-E2ESettingsGlobal "cursor_shape:\s*underline" 3500
  Check ($null -ne $cursorUnderline) "cursor shape dropdown saved terminal.cursor_shape: underline"
  Click-E2EUiaId "settings-appearance-cursor-shape" 3000 | Out-Null
  Start-Sleep -Milliseconds 180
  Click-E2EUiaId "settings-dropdown-0" 3000 | Out-Null
  $cursorBlock = Wait-E2ESettingsGlobal "cursor_shape:\s*block" 3500
  Check ($null -ne $cursorBlock) "cursor shape dropdown restored terminal.cursor_shape: block"
  Invoke-E2ESettingsToggle -Id "settings-appearance-cursor-blink" -Pattern "cursor_blink:\s*false" -What "cursor blink toggle saved terminal.cursor_blink: false"
  Invoke-E2ESettingsToggle -Id "settings-appearance-cursor-blink" -Pattern "cursor_blink:\s*true" -What "cursor blink toggle restored terminal.cursor_blink: true"
  Shot "settings-appearance-edited"

  Write-Host "[gui-e2e][settings] appearance color scheme tab: mode, tabs and theme cards"
  Click-E2EUiaId "settings-appearance-tab-colors" 3000 | Out-Null
  Start-Sleep -Milliseconds 300
  Click-E2EUiaId "settings-color-mode-2" 3000 | Out-Null
  $lightMode = Wait-E2ESettingsGlobal "theme_mode:\s*light" 3500
  Check ($null -ne $lightMode) "color scheme mode saved app.theme_mode: light"
  Shot "settings-colors-light-mode"
  Click-E2EUiaId "settings-color-mode-1" 3000 | Out-Null
  $darkMode = Wait-E2ESettingsGlobal "theme_mode:\s*dark" 3500
  Check ($null -ne $darkMode) "color scheme mode saved app.theme_mode: dark"
  Click-E2EUiaId "settings-colors-tab-dark" 3000 | Out-Null
  Start-Sleep -Milliseconds 200
  Click-E2EUiaId "settings-theme-graphite-dark" 4000 | Out-Null
  $darkTheme = Wait-E2ESettingsGlobal "theme:\s*graphite-dark" 3500
  Check ($null -ne $darkTheme) "dark theme card selection saved app.theme: graphite-dark"
  Click-E2EUiaId "settings-colors-tab-light" 3000 | Out-Null
  Start-Sleep -Milliseconds 200
  Click-E2EUiaId "settings-theme-paper-light" 4000 | Out-Null
  $lightTheme = Wait-E2ESettingsGlobal "theme_light:\s*paper-light" 3500
  Check ($null -ne $lightTheme) "light theme card selection saved app.theme_light: paper-light"
  Click-E2EUiaId "settings-color-mode-0" 3000 | Out-Null
  $autoMode = Wait-E2ESettingsGlobal "theme_mode:\s*auto" 3500
  Check ($null -ne $autoMode) "color scheme mode restored app.theme_mode: auto"
  Shot "settings-colors-light-tab"
  Click-E2EUiaId "settings-appearance-tab-font" 3000 | Out-Null
  Start-Sleep -Milliseconds 200

  # ------------------------------------------------------------------
  # Terminal: anchored right-click dropdown (mouse + keyboard + Esc) + toggles
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] terminal right-click anchored dropdown and toggles"
  Open-SettingsPage "terminal"
  Start-Sleep -Milliseconds 250
  Click-E2EUiaId "settings-terminal-right-click" 3000 | Out-Null
  $rcOpen = Wait-E2EUiaId -Id "settings-dropdown-0" -TimeoutMs 2500
  Check ($null -ne $rcOpen) "right-click select opens an anchored dropdown panel"
  Shot "settings-terminal-right-click-open"
  Click-E2EUiaId "settings-dropdown-2" 3000 | Out-Null
  $rcPaste = Wait-E2ESettingsGlobal "right_click:\s*paste" 4000
  Check ($null -ne $rcPaste) "right-click dropdown click saved terminal.right_click: paste"
  Click-E2EUiaId "settings-terminal-right-click" 3000 | Out-Null
  Start-Sleep -Milliseconds 180
  Click-E2EUiaId "settings-dropdown-1" 3000 | Out-Null
  $rcMenu = Wait-E2ESettingsGlobal "right_click:\s*menu" 4000
  Check ($null -ne $rcMenu) "right-click dropdown restored terminal.right_click: menu"
  Click-E2EUiaId "settings-terminal-right-click" 3000 | Out-Null
  Check ($null -ne (Wait-E2EUiaId -Id "settings-dropdown-0" -TimeoutMs 2500)) "right-click dropdown reopened for Esc check"
  Ensure-Foreground
  Key $VK.Esc
  $rcClosed = Wait-E2EUiaAbsent -Id "settings-dropdown-0" -TimeoutMs 2500
  Check $rcClosed "Esc closes the anchored dropdown and keeps settings open"
  Check ($null -ne (Find-E2EUiaId -Id "settings-nav-terminal" -TimeoutMs 300)) "settings remains open after closing dropdown with Esc"
  Invoke-E2ESettingsToggle -Id "settings-terminal-scroll-on-input" -Pattern "scroll_on_input:\s*false" -What "terminal scroll-on-input toggle saved terminal.scroll_on_input: false"
  Invoke-E2ESettingsToggle -Id "settings-terminal-scroll-on-input" -Pattern "scroll_on_input:\s*true" -What "terminal scroll-on-input toggle restored true"
  Invoke-E2ESettingsToggle -Id "settings-terminal-scroll-on-output" -Pattern "scroll_on_output:\s*false" -What "terminal scroll-on-output toggle saved terminal.scroll_on_output: false"
  Invoke-E2ESettingsToggle -Id "settings-terminal-scroll-on-output" -Pattern "scroll_on_output:\s*true" -What "terminal scroll-on-output toggle restored true"
  Invoke-E2ESettingsToggle -Id "settings-terminal-middle-paste" -Pattern "paste_on_middle_click:\s*true" -What "terminal middle-click paste toggle saved true"
  Invoke-E2ESettingsToggle -Id "settings-terminal-middle-paste" -Pattern "paste_on_middle_click:\s*false" -What "terminal middle-click paste toggle restored false"
  Invoke-E2ESettingsToggle -Id "settings-terminal-copy-on-select" -Pattern "copy_on_select:\s*true" -What "terminal copy-on-select toggle saved true"
  Invoke-E2ESettingsToggle -Id "settings-terminal-copy-on-select" -Pattern "copy_on_select:\s*false" -What "terminal copy-on-select toggle restored false"
  Shot "settings-terminal-edited"

  # ------------------------------------------------------------------
  # Hotkeys: filter, capture add, duplicate conflict, remove
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] hotkeys search, capture, conflict and removal"
  Open-SettingsPage "hotkeys"
  Start-Sleep -Milliseconds 250
  Set-E2EUiaInput -Id "settings-hotkeys-search" -Value "terminal.copy"
  Start-Sleep -Milliseconds 300
  Shot "settings-hotkeys-filtered"
  Click-E2EUiaId "hotkey-add-terminal.copy" 4000 | Out-Null
  Start-Sleep -Milliseconds 250
  Shot "settings-hotkeys-capturing"
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'K')
  $hkAdded = Wait-E2ESettingsGlobal "action:\s*terminal\.copy" 4500
  Check ($null -ne $hkAdded) "hotkey capture added keymap.bindings entry for terminal.copy"
  if ($null -ne $hkAdded) {
    Check ($hkAdded -match "keys:\s*Ctrl\+Shift\+K") "hotkey capture saved keys: Ctrl+Shift+K"
    Check ($hkAdded -match "# e2e-global-comment") "hotkey binding save preserved YAML comments"
  }
  Start-Sleep -Milliseconds 250
  Shot "settings-hotkeys-added"
  # Duplicate capture of the same combo must be rejected.
  $beforeConflict = Get-E2ESettingsGlobalContent
  Click-E2EUiaId "hotkey-add-terminal.copy" 4000 | Out-Null
  Start-Sleep -Milliseconds 250
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'K')
  Start-Sleep -Milliseconds 450
  $afterConflict = Get-E2ESettingsGlobalContent
  $comboCount = ([regex]::Matches($afterConflict, "Ctrl\+Shift\+K")).Count
  Check ($comboCount -eq 1) "duplicate hotkey capture did not add a second binding"
  Check ($afterConflict -eq $beforeConflict) "duplicate hotkey conflict left global.yaml unchanged"
  Shot "settings-hotkeys-conflict"
  Ensure-Foreground
  Key $VK.Esc
  Start-Sleep -Milliseconds 250
  $removeEl = Find-E2EUiaPrefix -Prefix "hotkey-remove-terminal.copy-" -TimeoutMs 3000
  if ($null -eq $removeEl) { Fail "configured hotkey remove button not found" }
  $rr = Get-E2EUiaRect $removeEl
  Click-Rel ([int]($rr.X + $rr.W / 2)) ([int]($rr.Y + $rr.H / 2))
  $hkRemoved = Wait-For {
    $c = Get-E2ESettingsGlobalContent
    if ($c -notmatch "Ctrl\+Shift\+K") { $c } else { $null }
  } 4500
  Check ($null -ne $hkRemoved) "hotkey remove button deleted the configured binding"
  Shot "settings-hotkeys-removed"

  # ------------------------------------------------------------------
  # Config file: open folder, edit, save
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] config file open folder, edit and save"
  Open-SettingsPage "config-file"
  Start-Sleep -Milliseconds 300
  $dataProfilesDir = Join-Path $script:E2E.DataDir "profiles"
  Close-ExplorerWindowForPath $dataProfilesDir
  Start-Sleep -Milliseconds 250
  Click-E2EUiaId "settings-config-open-folder" 4000 | Out-Null
  $configFolderOpened = Wait-ExplorerWindowForPath $dataProfilesDir 5000
  Check ($null -ne $configFolderOpened) "config-file open-folder button opened the profiles folder in Explorer"
  Close-ExplorerWindowForPath $dataProfilesDir
  Start-Sleep -Milliseconds 300
  Ensure-Foreground
  Start-Sleep -Milliseconds 120
  Click-Rel 860 360
  Start-Sleep -Milliseconds 250
  Combo @($VK.Ctrl) ([byte]0x23)
  Start-Sleep -Milliseconds 150
  Key $VK.Enter
  Type-Ascii "# e2e-settings-edit"
  Start-Sleep -Milliseconds 250
  Shot "settings-config-file-edited"
  Click-E2EUiaId "settings-config-save" 4000 | Out-Null
  $savedEdit = Wait-E2ESettingsGlobal "e2e-settings-edit" 5000
  Check ($null -ne $savedEdit) "config-file save button persisted the edited YAML text"
  if ($null -ne $savedEdit) {
    Check ($savedEdit -notmatch "e2e-global-comment") "config-file editor hides existing YAML comments and save drops them"
  }
  Shot "settings-config-file-saved"

  # ------------------------------------------------------------------
  # Config sync info-only page and About page
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] config sync info-only page"
  Open-SettingsPage "config-sync"
  Start-Sleep -Milliseconds 300
  Shot "settings-config-sync-page"
  Check ($null -ne (Find-E2EUiaId -Id "settings-nav-config-sync" -TimeoutMs 500)) "config-sync page rendered"
  Start-Sleep -Milliseconds 150

  Write-Host "[gui-e2e][settings] about page carries help/config-folder links"
  Open-SettingsPage "about"
  Start-Sleep -Milliseconds 300
  Shot "settings-about"
  foreach ($aboutId in @(
      "settings-about-check-update", "settings-about-auto-update",
      "settings-about-app-log-enabled", "settings-about-copy-log-path",
      "settings-about-open-log-folder", "settings-about-github",
      "settings-about-issues", "settings-about-releases",
      "settings-about-config-folder")) {
    Check ($null -ne (Find-E2EUiaId -Id $aboutId -TimeoutMs 2500)) "about page renders $aboutId"
  }

  # ------------------------------------------------------------------
  # Esc returns to terminal
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] Esc returns to terminal"
  Open-SettingsPage "general"
  Start-Sleep -Milliseconds 200
  Ensure-Foreground
  Start-Sleep -Milliseconds 200
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
  $afterEsc = Get-Sessions
  Check ($afterEsc.data.Count -eq $sessionCount) "Esc closing settings leaves sessions intact"
  Check ($afterEsc.focused_session_id -eq $sid1) "Esc closing settings keeps session focus"
  Shot "terminal-after-settings"
  Click-Rel 620 320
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
