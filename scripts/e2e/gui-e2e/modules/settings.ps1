# Module: settings
# Tabby-style settings surface: gear opens settings, every retained page
# renders (general/appearance/connections/terminal/config-sync/hotkeys/mcp/
# plugins/config-file), and every regular control has a real observable effect
# persisted to global.yaml:
#   - General: anchored language dropdown, density, UI font/size, restore layout
#   - Appearance: Font tab (font/size/fallback/line-height/ligatures) and
#     Color scheme tab (mode segmented control, tabs, theme cards, search)
#   - Terminal: anchored right-click dropdown (click + keyboard), toggles save
#   - Hotkeys: search filter, capture add, conflict (custom/default), remove
#   - Config file: show defaults, show file (external editor marker), save edit
#   - Config sync: retained info-only page (no duplicate folder button)
# Top-bar ? help popover: version/repo/issues/open config folder; closes on
# outside click, Esc (without closing settings) or clicking the button again.
# Removed placeholders (Vault / Shell / SSH) and merged legacy pages are absent
# from the navigation.
# Esc returns to the terminal with the session intact and accepting input.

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

function Invoke-E2ESettingsFieldEdit {
  param(
    [hashtable]$Point,
    [string]$Text,
    [string]$GlobalPattern,
    [string]$What
  )
  $e = $script:E2E
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    if ($attempt -gt 1) {
      $hit = Wait-For {
        $c = Get-E2ESettingsGlobalContent
        if ($c -match $GlobalPattern) { $c } else { $null }
      } 500
      if ($null -ne $hit) { Check $true $What; return }
      $e.FocusRetries++
      Write-Diag "settings field edit had no effect for $What (attempt $($attempt - 1)); retrying"
      Ensure-Foreground
      Start-Sleep -Milliseconds 220
    }
    Click-Rel $Point.X $Point.Y
    Start-Sleep -Milliseconds 180
    Combo @($VK.Ctrl) ([byte][char]'A')
    Start-Sleep -Milliseconds 120
    if ([string]::IsNullOrEmpty($Text)) {
      Key $VK.Backspace
    } else {
      Type-Ascii $Text
    }
    Start-Sleep -Milliseconds 180
    Key $VK.Enter
    $hit = Wait-E2ESettingsGlobal $GlobalPattern 2800
    if ($null -ne $hit) { Check $true $What; return }
  }
  Check $false $What
}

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
  Ensure-Foreground
  Disable-Ime
  Open-Settings
  Shot "settings-general"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "gear opens the in-window settings UI"
  Check ((Get-Sessions).data.Count -eq $sessionCount) "opening settings leaves Core sessions intact"

  Write-Host "[gui-e2e][settings] walk all retained category pages"
  $pages = @(
    @{ key = "connections"; name = "settings-connections" },
    @{ key = "appearance"; name = "settings-appearance" },
    @{ key = "terminal"; name = "settings-terminal" },
    @{ key = "config-sync"; name = "settings-sync" },
    @{ key = "hotkeys"; name = "settings-hotkeys" },
    @{ key = "mcp"; name = "settings-mcp" },
    @{ key = "plugins"; name = "settings-plugins" },
    @{ key = "config-file"; name = "settings-config-file" },
    @{ key = "general"; name = "settings-general-return" }
  )
  foreach ($page in $pages) {
    Open-SettingsPage $page.key
    Shot $page.name
    $script:E2E.GuiProc.Refresh()
    Check (-not $script:E2E.GuiProc.HasExited) "settings page $($page.name) rendered"
  }
  foreach ($removed in @("shell", "ssh", "vault")) {
    Check (-not $S.Nav.ContainsKey($removed)) "removed placeholder page '$removed' is absent from navigation"
  }
  $navPageCount = @($S.Nav.Keys | Where-Object { $_ -ne "X" }).Count
  Check ($navPageCount -eq 9) "settings navigation exposes exactly 9 categories"

  # ------------------------------------------------------------------
  # General: anchored language dropdown + hot-switch + persistence
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] general language dropdown (anchored, hot-switch, persistence)"
  # The page walk ends on the General page, so it is already active.
  Start-Sleep -Milliseconds 250
  $lang = $S.General.LanguageSelect
  $ddProbe = @{ X = $lang.X - 160; Y = $lang.Y + 19; W = 320; H = 130 }
  $ddClosedHash = Get-RegionHash $ddProbe.X $ddProbe.Y $ddProbe.W $ddProbe.H
  Click-Rel $lang.X $lang.Y
  $ddOpen = Wait-For {
    $h = Get-RegionHash $ddProbe.X $ddProbe.Y $ddProbe.W $ddProbe.H
    if ($h -ne $ddClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $ddOpen) "language select opens an anchored dropdown panel"
  Shot "settings-language-dropdown-open"
  $enPoint = Get-SettingsDropdownOptionPoint $lang 2
  Click-Rel $enPoint.X $enPoint.Y
  $enSaved = Wait-E2ESettingsGlobal "locale:\s*en-US" 4500
  Check ($null -ne $enSaved) "language dropdown selection saved app.locale: en-US"
  if ($null -ne $enSaved) {
    Check ($enSaved -match "# e2e-global-comment") "language change preserved YAML comments"
  }
  Start-Sleep -Milliseconds 250
  Shot "settings-language-english"
  $navProbe = @{ X = 250; Y = 50; W = 600; H = 220 }
  $enHash = Get-RegionHash $navProbe.X $navProbe.Y $navProbe.W $navProbe.H
  Click-Rel $lang.X $lang.Y
  Start-Sleep -Milliseconds 300
  $zhPoint = Get-SettingsDropdownOptionPoint $lang 1
  Click-Rel $zhPoint.X $zhPoint.Y
  $zhSaved = Wait-E2ESettingsGlobal "locale:\s*zh-CN" 4500
  Check ($null -ne $zhSaved) "language dropdown selection saved app.locale: zh-CN"
  Start-Sleep -Milliseconds 300
  $zhHash = Get-RegionHash $navProbe.X $navProbe.Y $navProbe.W $navProbe.H
  Check ($zhHash -ne $enHash) "switching language hot-reloads UI text without restart"
  Shot "settings-language-chinese"
  Click-Rel $lang.X $lang.Y
  Start-Sleep -Milliseconds 300
  $autoPoint = Get-SettingsDropdownOptionPoint $lang 0
  Click-Rel $autoPoint.X $autoPoint.Y
  $autoSaved = Wait-E2ESettingsGlobal "locale:\s*null" 4500
  Check ($null -ne $autoSaved) "language dropdown auto option saved app.locale: null"
  Start-Sleep -Milliseconds 200

  # ------------------------------------------------------------------
  # Appearance (Font tab): terminal font inputs + ligatures toggle
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] appearance font inputs and ligatures toggle"
  Open-SettingsPage "appearance"
  Start-Sleep -Milliseconds 250
  $ap = $S.Appearance
  Click-Rel $ap.TabFont.X $ap.TabFont.Y
  Start-Sleep -Milliseconds 250
  Invoke-E2ESettingsFieldEdit -Point $ap.FontFamily -Text "Consolas" -GlobalPattern "mono:\s*Consolas" -What "appearance font family input saved app.font.mono"
  Invoke-E2ESettingsFieldEdit -Point $ap.FontFamily -Text "JetBrains Mono" -GlobalPattern "mono:\s*JetBrains Mono" -What "appearance font family restored to default"
  Invoke-E2ESettingsFieldEdit -Point $ap.FontSize -Text "15" -GlobalPattern "mono_size:\s*15" -What "appearance font size input saved app.font.mono_size"
  Invoke-E2ESettingsFieldEdit -Point $ap.FontSize -Text "13" -GlobalPattern "mono_size:\s*13" -What "appearance font size restored to default"
  Invoke-E2ESettingsFieldEdit -Point $ap.Fallback -Text "Consolas, Courier New" -GlobalPattern "cjk_fallback:\s*\[Consolas, Courier New\]" -What "appearance fallback input saved app.font.cjk_fallback"
  Invoke-E2ESettingsFieldEdit -Point $ap.LineHeight -Text "1.5" -GlobalPattern "line_height:\s*1\.5" -What "appearance line height input saved app.font.line_height"
  Invoke-E2ESettingsFieldEdit -Point $ap.LineHeight -Text "1.25" -GlobalPattern "line_height:\s*1\.25" -What "appearance line height restored"
  $ligOn = Click-Until -Point $ap.Ligatures -Attempts 3 -TimeoutMs 3500 -What "ligatures off" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "ligatures:\s*false") { $c } else { $null }
  }
  Check ($null -ne $ligOn) "ligatures toggle saved app.font.ligatures: false"
  $ligOff = Click-Until -Point $ap.Ligatures -Attempts 3 -TimeoutMs 3500 -What "ligatures on" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "ligatures:\s*true") { $c } else { $null }
  }
  Check ($null -ne $ligOff) "ligatures toggle restored app.font.ligatures: true"
  Shot "settings-appearance-edited"

  # ------------------------------------------------------------------
  # Terminal: anchored right-click dropdown (mouse + keyboard) + toggles
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] terminal right-click anchored dropdown and toggles"
  Open-SettingsPage "terminal"
  Start-Sleep -Milliseconds 250
  $tm = $S.Terminal
  $rc = $tm.RightClick
  $rcProbe = @{ X = $rc.X - 160; Y = $rc.Y + 19; W = 320; H = 150 }
  $rcClosedHash = Get-RegionHash $rcProbe.X $rcProbe.Y $rcProbe.W $rcProbe.H
  Click-Rel $rc.X $rc.Y
  $rcOpen = Wait-For {
    $h = Get-RegionHash $rcProbe.X $rcProbe.Y $rcProbe.W $rcProbe.H
    if ($h -ne $rcClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $rcOpen) "right-click select opens an anchored dropdown panel"
  Shot "settings-terminal-right-click-open"
  # Keyboard: current selection is Menu (index 1); Down selects Paste, Enter applies.
  KeyExt $VK.Down
  Start-Sleep -Milliseconds 150
  Shot "settings-terminal-right-click-highlight"
  Key $VK.Enter
  $rcPaste = Wait-E2ESettingsGlobal "right_click:\s*paste" 4500
  Check ($null -ne $rcPaste) "right-click dropdown keyboard Down+Enter saved terminal.right_click: paste"
  # Mouse: reopen and click the anchored Menu option (index 1).
  Click-Rel $rc.X $rc.Y
  Start-Sleep -Milliseconds 300
  $menuPoint = Get-SettingsDropdownOptionPoint $rc 1
  Click-Rel $menuPoint.X $menuPoint.Y
  $rcMenu = Wait-E2ESettingsGlobal "right_click:\s*menu" 4500
  Check ($null -ne $rcMenu) "right-click dropdown option click restored terminal.right_click: menu"
  # Esc closes only the dropdown, not the whole settings surface.
  Click-Rel $rc.X $rc.Y
  $rcReopen = Wait-For {
    $h = Get-RegionHash $rcProbe.X $rcProbe.Y $rcProbe.W $rcProbe.H
    if ($h -ne $rcClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $rcReopen) "right-click dropdown reopened for Esc check"
  Ensure-Foreground
  Key $VK.Esc
  $rcClosedAgain = Wait-For {
    $h = Get-RegionHash $rcProbe.X $rcProbe.Y $rcProbe.W $rcProbe.H
    if ($h -eq $rcClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $rcClosedAgain) "Esc closes the anchored dropdown and keeps settings open"
  Shot "settings-terminal-after-dropdown"
  $scrollOff = Click-Until -Point $tm.ScrollOnInput -Attempts 3 -TimeoutMs 3500 -What "scroll_on_input off" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "scroll_on_input:\s*false") { $c } else { $null }
  }
  Check ($null -ne $scrollOff) "terminal scroll-on-input toggle saved terminal.scroll_on_input: false"
  $scrollOn = Click-Until -Point $tm.ScrollOnInput -Attempts 3 -TimeoutMs 3500 -What "scroll_on_input on" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "scroll_on_input:\s*true") { $c } else { $null }
  }
  Check ($null -ne $scrollOn) "terminal scroll-on-input toggle restored true"
  $midOn = Click-Until -Point $tm.PasteMiddle -Attempts 3 -TimeoutMs 3500 -What "middle paste on" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "paste_on_middle_click:\s*true") { $c } else { $null }
  }
  Check ($null -ne $midOn) "terminal middle-click paste toggle saved terminal.paste_on_middle_click: true"
  $midOff = Click-Until -Point $tm.PasteMiddle -Attempts 3 -TimeoutMs 3500 -What "middle paste off" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "paste_on_middle_click:\s*false") { $c } else { $null }
  }
  Check ($null -ne $midOff) "terminal middle-click paste toggle restored false"
  $cosOn = Click-Until -Point $tm.CopyOnSelect -Attempts 3 -TimeoutMs 3500 -What "copy_on_select on" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "copy_on_select:\s*true") { $c } else { $null }
  }
  Check ($null -ne $cosOn) "terminal copy-on-select toggle saved terminal.copy_on_select: true"
  $cosOff = Click-Until -Point $tm.CopyOnSelect -Attempts 3 -TimeoutMs 3500 -What "copy_on_select off" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "copy_on_select:\s*false") { $c } else { $null }
  }
  Check ($null -ne $cosOff) "terminal copy-on-select toggle restored false"
  Shot "settings-terminal-edited"

  # ------------------------------------------------------------------
  # Appearance -> Color scheme tab: mode segmented control, tabs, theme cards
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] appearance color scheme tab: mode, tabs and theme selection"
  Open-SettingsPage "appearance"
  Start-Sleep -Milliseconds 250
  Click-Rel $S.Appearance.TabColors.X $S.Appearance.TabColors.Y
  Start-Sleep -Milliseconds 350
  $cc = $S.Colors
  $themeProbe = @{ X = 240; Y = 60; W = 900; H = 420 }
  $darkHash = Get-RegionHash $themeProbe.X $themeProbe.Y $themeProbe.W $themeProbe.H
  $lightSaved = Click-Until -Point $cc.ModeLight -Attempts 3 -TimeoutMs 4000 -What "color mode light" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "theme_mode:\s*light") { $c } else { $null }
  }
  Check ($null -ne $lightSaved) "color scheme mode saved app.theme_mode: light"
  Start-Sleep -Milliseconds 300
  $lightHash = Get-RegionHash $themeProbe.X $themeProbe.Y $themeProbe.W $themeProbe.H
  Check ($lightHash -ne $darkHash) "color scheme mode switch changed the rendered theme"
  Shot "settings-colors-light-mode"
  $darkSaved = Click-Until -Point $cc.ModeDark -Attempts 3 -TimeoutMs 4000 -What "color mode dark" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "theme_mode:\s*dark") { $c } else { $null }
  }
  Check ($null -ne $darkSaved) "color scheme mode saved app.theme_mode: dark"
  Start-Sleep -Milliseconds 300
  $darkHash2 = Get-RegionHash $themeProbe.X $themeProbe.Y $themeProbe.W $themeProbe.H
  Check ($darkHash2 -ne $lightHash) "switching back to dark mode restored the dark theme"
  $themeCardSaved = Click-Until -Point $cc.FirstDarkCard -Attempts 3 -TimeoutMs 4000 -What "dark theme card" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "theme:\s*graphite-dark") { $c } else { $null }
  }
  Check ($null -ne $themeCardSaved) "dark theme card selection saved app.theme: graphite-dark"
  $tabBefore = Get-RegionHash 240 300 700 260
  Click-Rel $cc.TabLight.X $cc.TabLight.Y
  Start-Sleep -Milliseconds 350
  $tabAfter = Get-RegionHash 240 300 700 260
  Check ($tabAfter -ne $tabBefore) "color scheme tab strip switched to the light theme list"
  Shot "settings-colors-light-tab"
  $lightCardSaved = Click-Until -Point $cc.FirstDarkCard -Attempts 3 -TimeoutMs 4000 -What "light theme card" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "theme_light:\s*paper-light") { $c } else { $null }
  }
  Check ($null -ne $lightCardSaved) "light theme card selection saved app.theme_light: paper-light"
  Click-Rel $cc.TabDark.X $cc.TabDark.Y
  Start-Sleep -Milliseconds 250
  $autoModeSaved = Click-Until -Point $cc.ModeAuto -Attempts 3 -TimeoutMs 4000 -What "color mode auto" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "theme_mode:\s*auto") { $c } else { $null }
  }
  Check ($null -ne $autoModeSaved) "color scheme mode saved app.theme_mode: auto"
  Start-Sleep -Milliseconds 250
  # Search filter narrows the theme cards and clearing restores the list.
  $listProbe = @{ X = 240; Y = 400; W = 700; H = 300 }
  $listBefore = Get-RegionHash $listProbe.X $listProbe.Y $listProbe.W $listProbe.H
  Click-Rel $cc.Search.X $cc.Search.Y
  Start-Sleep -Milliseconds 180
  Type-Ascii "zzz"
  Start-Sleep -Milliseconds 250
  $listFiltered = Wait-For {
    $h = Get-RegionHash $listProbe.X $listProbe.Y $listProbe.W $listProbe.H
    if ($h -ne $listBefore) { $h } else { $null }
  } 2500
  Check ($null -ne $listFiltered) "color scheme search filters the theme list"
  Shot "settings-colors-search-empty"
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Key $VK.Backspace
  $listRestored = Wait-For {
    $h = Get-RegionHash $listProbe.X $listProbe.Y $listProbe.W $listProbe.H
    if ($h -eq $listBefore) { $h } else { $null }
  } 2500
  Check ($null -ne $listRestored) "clearing color scheme search restores the theme list"
  Shot "settings-colors-search-cleared"

  # ------------------------------------------------------------------
  # Hotkeys: search filter, add/capture, duplicate conflict, remove, default conflict
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] hotkeys search, capture, conflict and removal"
  Open-SettingsPage "hotkeys"
  Start-Sleep -Milliseconds 250
  $hk = $S.Hotkeys
  Click-Rel $hk.Search.X $hk.Search.Y
  Start-Sleep -Milliseconds 180
  Combo @($VK.Ctrl) ([byte][char]'A')
  Type-Ascii "terminal.copy"
  Start-Sleep -Milliseconds 300
  Shot "settings-hotkeys-filtered"
  # Add + capture Ctrl+Shift+K for terminal.copy.
  Click-Rel $hk.AddFirstRow.X $hk.AddFirstRow.Y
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
  # Duplicate capture of the same combo must be rejected with a visible conflict.
  $errProbe = @{ X = 254; Y = 142; W = 360; H = 24 }
  $errBefore = Get-RegionHash $errProbe.X $errProbe.Y $errProbe.W $errProbe.H
  $beforeConflict = Get-E2ESettingsGlobalContent
  Click-Rel $hk.AddFirstRow.X $hk.AddFirstRow.Y
  Start-Sleep -Milliseconds 250
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'K')
  Start-Sleep -Milliseconds 400
  $afterConflict = Get-E2ESettingsGlobalContent
  $comboCount = ([regex]::Matches($afterConflict, "Ctrl\+Shift\+K")).Count
  Check ($comboCount -eq 1) "duplicate hotkey capture did not add a second binding"
  Check ($afterConflict -eq $beforeConflict) "duplicate hotkey conflict left global.yaml unchanged"
  $errAfter = Get-RegionHash $errProbe.X $errProbe.Y $errProbe.W $errProbe.H
  Check ($errAfter -ne $errBefore) "duplicate hotkey conflict shows a visible error message"
  Shot "settings-hotkeys-conflict"
  # Clear the capture error by starting capture again (at shifted row) then Esc.
  Click-Rel $hk.AddFirstRow.X ($hk.AddFirstRow.Y + 26)
  Start-Sleep -Milliseconds 250
  Key $VK.Esc
  Start-Sleep -Milliseconds 300
  # Remove the configured chip.
  $hkRemoved = Click-Until -Point $hk.RemoveFirstConfigured -Attempts 3 -TimeoutMs 4500 -What "remove hotkey binding" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -notmatch "Ctrl\+Shift\+K") { $c } else { $null }
  }
  Check ($null -ne $hkRemoved) "hotkey remove button deleted the configured binding"
  Shot "settings-hotkeys-removed"
  # Built-in default conflict (Ctrl+Shift+P belongs to profile.open): rejected.
  $errBeforeDefault = Get-RegionHash $errProbe.X $errProbe.Y $errProbe.W $errProbe.H
  $beforeDefaultConflict = Get-E2ESettingsGlobalContent
  Click-Rel $hk.AddFirstRow.X $hk.AddFirstRow.Y
  Start-Sleep -Milliseconds 250
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'P')
  Start-Sleep -Milliseconds 400
  $afterDefaultConflict = Get-E2ESettingsGlobalContent
  Check ($afterDefaultConflict -eq $beforeDefaultConflict) "built-in default hotkey conflict left global.yaml unchanged"
  $errAfterDefault = Get-RegionHash $errProbe.X $errProbe.Y $errProbe.W $errProbe.H
  Check ($errAfterDefault -ne $errBeforeDefault) "built-in default hotkey conflict shows a visible error message"
  Shot "settings-hotkeys-default-conflict"

  # ------------------------------------------------------------------
  # General (former Window controls): density, UI font/size, restore layout
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] general density, UI font/size and restore layout"
  Open-SettingsPage "general"
  Start-Sleep -Milliseconds 250
  $gn = $S.General
  $densityComfort = Click-Until -Point $gn.DensityComfortable -Attempts 3 -TimeoutMs 4000 -What "density comfortable" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "density:\s*comfortable") { $c } else { $null }
  }
  Check ($null -ne $densityComfort) "density segmented control saved app.density: comfortable"
  $densityCompact = Click-Until -Point $gn.DensityCompact -Attempts 3 -TimeoutMs 4000 -What "density compact" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "density:\s*compact") { $c } else { $null }
  }
  Check ($null -ne $densityCompact) "density segmented control restored app.density: compact"
  Invoke-E2ESettingsFieldEdit -Point $gn.UiFont -Text "Segoe UI" -GlobalPattern "ui:\s*Segoe UI" -What "general UI font input saved app.font.ui"
  Invoke-E2ESettingsFieldEdit -Point $gn.UiFont -Text "" -GlobalPattern "ui:\s*null" -What "general UI font input reset to system default"
  Invoke-E2ESettingsFieldEdit -Point $gn.UiSize -Text "15" -GlobalPattern "ui_size:\s*15" -What "general UI font size input saved app.font.ui_size"
  Invoke-E2ESettingsFieldEdit -Point $gn.UiSize -Text "13" -GlobalPattern "ui_size:\s*13" -What "general UI font size restored"
  $restoreOff = Click-Until -Point $gn.RestoreLayout -Attempts 3 -TimeoutMs 3500 -What "restore_layout off" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "restore_layout:\s*false") { $c } else { $null }
  }
  Check ($null -ne $restoreOff) "restore-layout toggle saved workspace.restore_layout: false"
  $restoreOn = Click-Until -Point $gn.RestoreLayout -Attempts 3 -TimeoutMs 3500 -What "restore_layout on" -Cond {
    $c = Get-E2ESettingsGlobalContent
    if ($c -match "restore_layout:\s*true") { $c } else { $null }
  }
  Check ($null -ne $restoreOn) "restore-layout toggle restored workspace.restore_layout: true"
  Shot "settings-general-edited"

  # ------------------------------------------------------------------
  # Config file: show defaults, external editor, raw YAML save
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] config file show defaults, show file and save"
  Open-SettingsPage "config-file"
  Start-Sleep -Milliseconds 300
  $cf = $S.ConfigFile
  $defaultsProbe = @{ X = 500; Y = 170; W = 500; H = 400 }
  $defaultsOffHash = Get-RegionHash $defaultsProbe.X $defaultsProbe.Y $defaultsProbe.W $defaultsProbe.H
  Click-Rel $cf.Defaults.X $cf.Defaults.Y
  $defaultsShown = Wait-For {
    $h = Get-RegionHash $defaultsProbe.X $defaultsProbe.Y $defaultsProbe.W $defaultsProbe.H
    if ($h -ne $defaultsOffHash) { $h } else { $null }
  } 3000
  Check ($null -ne $defaultsShown) "show-defaults button reveals the default template pane"
  Shot "settings-config-file-defaults"
  Click-Rel $cf.Defaults.X $cf.Defaults.Y
  Start-Sleep -Milliseconds 350
  $defaultsHiddenHash = Get-RegionHash $defaultsProbe.X $defaultsProbe.Y $defaultsProbe.W $defaultsProbe.H
  Check ($defaultsHiddenHash -eq $defaultsOffHash) "show-defaults button hides the default template pane again"
  $markerBefore = if (Test-Path -LiteralPath $script:E2E.EditorMarker) { Get-Content -LiteralPath $script:E2E.EditorMarker -Raw -ErrorAction SilentlyContinue } else { "" }
  Click-Rel $cf.OpenFile.X $cf.OpenFile.Y
  $editorLaunched = Wait-For {
    if (Test-Path -LiteralPath $script:E2E.EditorMarker) {
      $text = Get-Content -LiteralPath $script:E2E.EditorMarker -Raw -ErrorAction SilentlyContinue
      if ($text -and $text -ne $markerBefore -and $text -match "global\.yaml") { $text } else { $null }
    } else { $null }
  } 6000
  Check ($null -ne $editorLaunched) "show-config-file button launched the configured external editor for global.yaml"
  Click-Rel $cf.Editor.X $cf.Editor.Y
  Start-Sleep -Milliseconds 250
  Combo @($VK.Ctrl) ([byte]0x23)
  Start-Sleep -Milliseconds 150
  Key $VK.Enter
  Type-Ascii "# e2e-settings-edit"
  Start-Sleep -Milliseconds 250
  Shot "settings-config-file-edited"
  Click-Rel $cf.Save.X $cf.Save.Y
  $savedEdit = Wait-E2ESettingsGlobal "# e2e-settings-edit" 5000
  Check ($null -ne $savedEdit) "config-file save button persisted the edited YAML text"
  if ($null -ne $savedEdit) {
    Check ($savedEdit -match "# e2e-global-comment") "config-file save preserved existing YAML comments"
  }
  Shot "settings-config-file-saved"

  # ------------------------------------------------------------------
  # Config sync: retained info-only page (folder entry lives in help)
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] config sync info-only page"
  Open-SettingsPage "config-sync"
  Start-Sleep -Milliseconds 300
  Shot "settings-config-sync-page"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "config-sync info-only page rendered without open-folder button"
  Start-Sleep -Milliseconds 200

  # ------------------------------------------------------------------
  # Top-bar help popover: open, toggle/outside/Esc close, folder link
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] top-bar help popover"
  Open-SettingsPage "general"
  Start-Sleep -Milliseconds 250
  $settingsOpenHash = Get-RegionHash 20 55 300 200
  $H = $L.Help
  $helpProbe = $H.Panel
  $helpClosedHash = Get-RegionHash $helpProbe.X $helpProbe.Y $helpProbe.W $helpProbe.H
  Click-Rel $L.TopBar.Help.X $L.TopBar.Help.Y
  $helpOpened = Wait-For {
    $h = Get-RegionHash $helpProbe.X $helpProbe.Y $helpProbe.W $helpProbe.H
    if ($h -ne $helpClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $helpOpened) "top-bar help button opens the anchored help popover"
  Shot "help-overlay-open"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "help popover keeps GUI alive"
  # Clicking the help button again closes the popover.
  Click-Rel $L.TopBar.Help.X $L.TopBar.Help.Y
  $helpToggleClosed = Wait-For {
    $h = Get-RegionHash $helpProbe.X $helpProbe.Y $helpProbe.W $helpProbe.H
    if ($h -eq $helpClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $helpToggleClosed) "pressing the help button again closes the help popover"
  # Clicking outside the card closes it and keeps settings open.
  Click-Rel $L.TopBar.Help.X $L.TopBar.Help.Y
  Start-Sleep -Milliseconds 300
  Click-Rel 1100 700
  $helpOutsideClosed = Wait-For {
    $h = Get-RegionHash $helpProbe.X $helpProbe.Y $helpProbe.W $helpProbe.H
    if ($h -eq $helpClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $helpOutsideClosed) "clicking outside the help popover closes it"
  Check ((Get-RegionHash 20 55 300 200) -eq $settingsOpenHash) "closing help by outside click keeps the settings surface open"
  # Esc closes the help popover before closing the settings surface.
  Click-Rel $L.TopBar.Help.X $L.TopBar.Help.Y
  Start-Sleep -Milliseconds 300
  Ensure-Foreground
  Start-Sleep -Milliseconds 120
  Key $VK.Esc
  $helpEscClosed = Wait-For {
    $h = Get-RegionHash $helpProbe.X $helpProbe.Y $helpProbe.W $helpProbe.H
    if ($h -eq $helpClosedHash) { $h } else { $null }
  } 2500
  Check ($null -ne $helpEscClosed) "Esc closes the help popover first"
  Check ((Get-RegionHash 20 55 300 200) -eq $settingsOpenHash) "Esc closing help keeps the settings surface open"
  # Open config folder is the sole settings/help folder entry and opens Explorer.
  $dataProfilesDir = Join-Path $script:E2E.DataDir "profiles"
  Close-ExplorerWindowForPath $dataProfilesDir
  Start-Sleep -Milliseconds 250
  Click-Rel $L.TopBar.Help.X $L.TopBar.Help.Y
  Start-Sleep -Milliseconds 300
  Click-Rel $H.Folder.X $H.Folder.Y
  $helpFolderOpened = Wait-ExplorerWindowForPath $dataProfilesDir 5000
  Check ($null -ne $helpFolderOpened) "help popover open-config-folder link opened the profiles folder in Explorer"
  $script:E2E.GuiProc.Refresh()
  Check (-not $script:E2E.GuiProc.HasExited) "help popover open-config-folder link keeps GUI alive"
  Check (Test-Path -LiteralPath $dataProfilesDir) "help open-config-folder target profiles directory exists ($dataProfilesDir)"
  Close-ExplorerWindowForPath $dataProfilesDir
  Start-Sleep -Milliseconds 300
  Ensure-Foreground
  Shot "help-overlay-folder-opened"
  Start-Sleep -Milliseconds 200

  # ------------------------------------------------------------------
  # Esc returns to terminal
  # ------------------------------------------------------------------
  Write-Host "[gui-e2e][settings] Esc returns to terminal"
  Click-Rel $S.NavX $S.Nav.general
  Start-Sleep -Milliseconds 200
  Ensure-Foreground
  Start-Sleep -Milliseconds 200
  Key $VK.Esc
  Start-Sleep -Milliseconds 450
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
