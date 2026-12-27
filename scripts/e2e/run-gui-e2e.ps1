# Dotterm GUI end-to-end tests (Windows, real window + real IPC + real PTY),
# split into independently runnable modules.
#
# Each module creates its own isolated temp HOME / Profiles / Logs / Core
# socket / Core process / GUI process, so modules do not depend on execution
# order and can be run individually.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1
#       Default module: smoke.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module settings,connections
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module all
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ListModules
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -Module smoke -DryRun
#
# -Module accepts one or more names separated by commas (or repeated array
# values); "all" runs every registered module in order (pending modules are
# reported as SKIPPED).
#
# Artifacts (screenshots + diagnostics) go to <ArtifactDir>/<module>/;
# default ArtifactDir is <repo>/target/gui-e2e.
#
# Env:
#   GUI_E2E_BIN_DIR  override binary dir (default: <repo>/target/debug)
#   GUI_E2E_KEEP=1   keep temp profile/core logs on success (same as -Keep)
#
# Shared helpers and all tunable UI coordinates live in
# scripts/e2e/gui-e2e/lib.ps1. Per-module checks live in
# scripts/e2e/gui-e2e/modules/<module>.ps1. See scripts/e2e/README.md.

param(
  [string[]]$Module = @("smoke"),
  [switch]$ListModules,
  [switch]$DryRun,
  [string]$BinDir = "",
  [string]$ArtifactDir = "",
  [switch]$Keep
)

$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path

$Modules = @(
  @{
    Name = "smoke"
    File = "smoke.ps1"
    Function = "Invoke-GuiE2ESmoke"
    Enabled = $true
    Desc = "startup default terminal, foreground double check, toast auto-dismiss, basic input/output"
  },
  @{
    Name = "terminal"
    File = "terminal.ps1"
    Function = "Invoke-GuiE2ETerminal"
    Enabled = $true
    Desc = "terminal right-click menu (select all/copy/clear), recording toggle, basic terminal I/O"
  },
  @{
    Name = "command-bar"
    File = "command-bar.ps1"
    Function = "Invoke-GuiE2ECommandBar"
    Enabled = $true
    Desc = "bottom dock show/hide, command send, history, quick chip, add/edit dialog, drag resize"
  },
  @{
    Name = "workspace"
    File = "workspace.ps1"
    Function = "Invoke-GuiE2EWorkspace"
    Enabled = $true
    Desc = "new default tab, second session via selector, tab focus sync, close/fallback, default shortcut"
  },
  @{
    Name = "settings"
    File = "settings.ps1"
    Function = "Invoke-GuiE2ESettings"
    Enabled = $true
    Desc = "settings pages walkthrough screenshots, application toggle persistence, config-file page, Esc back"
  },
  @{
    Name = "mcp"
    File = "mcp.ps1"
    Function = "Invoke-GuiE2EMcp"
    Enabled = $true
    Desc = "settings -> MCP: 5 tabs, all mcp_server controls saved/validated, Core HTTP status hot reload, reload persistence"
  },
  @{
    Name = "connections"
    File = "connections.ps1"
    Function = "Invoke-GuiE2EConnections"
    Enabled = $true
    Desc = "settings -> connections: group/filter, new/edit/duplicate/delete modals, read-only item"
  },
  @{
    Name = "quick-connect"
    File = "quick-connect.ps1"
    Function = "Invoke-GuiE2EQuickConnect"
    Enabled = $true
    Desc = "selector groups/filter/Esc, open folder, single-click connect, SSH password, serial baud 115200"
  },
  @{
    Name = "reconnect"
    File = "reconnect.ps1"
    Function = "Invoke-GuiE2EReconnect"
    Enabled = $true
    Desc = "in-place reconnect, GUI restart attach, Core restart restore, final close button"
  },
  @{
    Name = "status-bar"
    File = "status-bar.ps1"
    Function = "Invoke-GuiE2EStatusBar"
    Enabled = $true
    Desc = "status-bar right-side order screenshot/layout, recording toggle, reconnect button"
  },
  @{
    Name = "plugins"
    File = "plugins.ps1"
    Function = "Invoke-GuiE2EPlugins"
    Enabled = $true
    Desc = "native logging/command-bar (no builtin plugins), settings plugins page, audit/source=gui"
  },
  @{
    Name = "connections-real"
    File = "connections-real.ps1"
    Function = "Invoke-GuiE2EConnectionsReal"
    Enabled = $true
    Desc = "real GPU window: settings -> connections via UIA, create/edit saved connections and open real Local/WSL/SSH/Telnet/Serial sessions"
  }
)

function Get-ModuleSpec([string]$name) {
  foreach ($m in $Modules) {
    if ($m.Name -eq $name) { return $m }
  }
  return $null
}

# ---------------------------------------------------------------------------
# -ListModules: print the registry and exit without touching binaries/GUI.
# ---------------------------------------------------------------------------
if ($ListModules) {
  Write-Host "Available GUI E2E modules:"
  foreach ($m in $Modules) {
    $state = if ($m.Enabled) { "" } else { " [pending]" }
    Write-Host ("  {0,-14} {1}{2}" -f $m.Name, $m.Desc, $state)
  }
  Write-Host ("  {0,-14} {1}" -f "all", "run every registered module in order (each in its own isolated environment)")
  Write-Host ""
  Write-Host "Default module: smoke"
  Write-Host "Usage: run-gui-e2e.ps1 [-Module <name[,name...]>] [-BinDir <dir>] [-ArtifactDir <dir>] [-Keep] [-DryRun]"
  exit 0
}

# ---------------------------------------------------------------------------
# Resolve selected modules from -Module (array or comma-separated tokens).
# ---------------------------------------------------------------------------
$rawModules = @($Module)
$tokens = @()
foreach ($raw in $rawModules) {
  if ($null -eq $raw) { continue }
  foreach ($part in ([string]$raw -split ",")) {
    $p = $part.Trim().ToLowerInvariant()
    if ($p.Length -gt 0) { $tokens += $p }
  }
}
if ($tokens.Count -eq 0) { $tokens = @("smoke") }

$selectedSpecs = @()
$seenNames = @{}
foreach ($token in $tokens) {
  if ($token -eq "all") {
    foreach ($m in $Modules) {
      if (-not $seenNames.ContainsKey($m.Name)) {
        $seenNames[$m.Name] = $true
        $selectedSpecs += $m
      }
    }
    continue
  }
  $spec = Get-ModuleSpec $token
  if ($null -eq $spec) {
    Write-Host ("unknown GUI e2e module: '{0}' (use -ListModules to see available modules)" -f $token) -ForegroundColor Red
    exit 2
  }
  if (-not $seenNames.ContainsKey($spec.Name)) {
    $seenNames[$spec.Name] = $true
    $selectedSpecs += $spec
  }
}

# ---------------------------------------------------------------------------
# Resolve paths.
# ---------------------------------------------------------------------------
if ([string]::IsNullOrWhiteSpace($BinDir)) {
  if ($env:GUI_E2E_BIN_DIR) { $BinDir = $env:GUI_E2E_BIN_DIR } else { $BinDir = Join-Path $Root "target\debug" }
}
$Core = Join-Path $BinDir "dotterm-core.exe"
$Cli = Join-Path $BinDir "dotterm.exe"
$Gui = Join-Path $BinDir "dotterm-gui.exe"

if ([string]::IsNullOrWhiteSpace($ArtifactDir)) {
  $ArtifactDir = Join-Path $Root "target\gui-e2e"
}
$ArtifactDir = [System.IO.Path]::GetFullPath($ArtifactDir)

# ---------------------------------------------------------------------------
# Load shared library and selected module files.
# ---------------------------------------------------------------------------
. (Join-Path $PSScriptRoot "gui-e2e\lib.ps1")
$loadedFiles = @{}
foreach ($spec in $selectedSpecs) {
  if ($loadedFiles.ContainsKey($spec.File)) { continue }
  $loadedFiles[$spec.File] = $true
  $modulePath = Join-Path $PSScriptRoot ("gui-e2e\modules\" + $spec.File)
  if (-not (Test-Path -LiteralPath $modulePath)) {
    Write-Host ("missing module file: {0}" -f $modulePath) -ForegroundColor Red
    exit 2
  }
  . $modulePath
}

# ---------------------------------------------------------------------------
# -DryRun: validate module resolution / functions / paths without starting GUI.
# ---------------------------------------------------------------------------
if ($DryRun) {
  Write-Host "[dry-run] binaries:"
  foreach ($bin in @($Core, $Cli, $Gui)) {
    $exists = Test-Path -LiteralPath $bin
    Write-Host ("  {0} ({1})" -f $bin, $(if ($exists) { "present" } else { "missing" }))
  }
  Write-Host ("[dry-run] artifact dir: {0}" -f $ArtifactDir)
  foreach ($spec in $selectedSpecs) {
    if (-not $spec.Enabled) {
      Write-Host ("[dry-run] {0}: SKIPPED ({1})" -f $spec.Name, $spec.Pending)
      continue
    }
    $cmd = Get-Command $spec.Function -ErrorAction SilentlyContinue
    if ($null -eq $cmd) {
      Write-Host ("[dry-run] {0}: ERROR missing function {1}" -f $spec.Name, $spec.Function) -ForegroundColor Red
      exit 2
    }
    Write-Host ("[dry-run] {0}: would run {1} in isolated Core + GUI env (artifacts: {2})" -f $spec.Name, $spec.Function, (Join-Path $ArtifactDir $spec.Name))
  }
  exit 0
}

# ---------------------------------------------------------------------------
# Require binaries only when at least one enabled module will run.
# ---------------------------------------------------------------------------
$hasEnabled = $false
foreach ($spec in $selectedSpecs) {
  if ($spec.Enabled) { $hasEnabled = $true; break }
}
if ($hasEnabled) {
  foreach ($bin in @($Core, $Cli, $Gui)) {
    if (-not (Test-Path -LiteralPath $bin)) {
      Write-Host ("missing binary: {0} (build with: cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui)" -f $bin) -ForegroundColor Red
      exit 2
    }
  }
}

if ($hasEnabled) {
  New-Item -ItemType Directory -Force -Path $ArtifactDir | Out-Null
}

# ---------------------------------------------------------------------------
# Run selected modules (each with its own isolated environment).
# ---------------------------------------------------------------------------
$results = @()
foreach ($spec in $selectedSpecs) {
  $res = Invoke-GuiE2EModule -Spec $spec -BinDir $BinDir -Core $Core -Cli $Cli -Gui $Gui -ArtifactRoot $ArtifactDir -Keep:$Keep
  $results += $res
}

$failed = @($results | Where-Object { -not $_.Passed })
$totalChecks = 0
$ranCount = 0
foreach ($r in $results) {
  if (-not $r.Skipped) { $ranCount++ }
  $totalChecks += [int]$r.Checks
}
if ($failed.Count -gt 0) {
  Write-Host ("GUI E2E FAILED: {0} module(s) failed: {1}" -f $failed.Count, (($failed | ForEach-Object { $_.Name }) -join ", ")) -ForegroundColor Red
  exit 1
}
if ($selectedSpecs.Count -gt 1) {
  Write-Host ("GUI E2E ALL PASSED ({0} modules ran, {1} total checks)" -f $ranCount, $totalChecks)
}
exit 0
