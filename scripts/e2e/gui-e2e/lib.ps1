# Rabby GUI e2e shared library (Windows PowerShell 5.1 compatible).
#
# Provides:
#   - Win32 input/focus/screenshot helpers (real foreground window + real keys/mouse)
#   - isolated Core + GUI lifecycle (per module temp HOME/profiles/logs/socket/processes)
#   - fixture writers, check/pass/fail helpers, CLI wrappers
#   - centralized UI geometry (Get-UiLayout) so coordinates stay in one place
#     and match the current GUI layout (status bar, dock, picker, settings,
#     connections, dialogs).
#
# This file is dot-sourced by scripts/e2e/run-gui-e2e.ps1; module files live in
# scripts/e2e/gui-e2e/modules/<module>.ps1 and define Invoke-GuiE2E<Module>.
#
# Keep this file ASCII-only: Windows PowerShell 5.1 reads BOM-less scripts using
# the system ANSI code page, so non-ASCII literals can be corrupted.

$ErrorActionPreference = "Stop"

# CLI/Core JSON is UTF-8. Windows PowerShell 5.1 decodes native stdout with the
# console output code page (GBK on this host), which corrupts non-ASCII JSON
# (e.g. plugin names/descriptions) and breaks ConvertFrom-Json. Force UTF-8.
try {
  [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
} catch { }

# ---------------------------------------------------------------------------
# Win32 helpers
# ---------------------------------------------------------------------------
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

if (-not ("RabbyGuiE2E" -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class RabbyGuiE2E {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X; public int Y; }

    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT point);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT pt);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hWnd, uint gaFlags);
    public static IntPtr RootWindowAt(int x, int y) {
        POINT p; p.X = x; p.Y = y;
        IntPtr h = WindowFromPoint(p);
        if (h == IntPtr.Zero) return IntPtr.Zero;
        IntPtr root = GetAncestor(h, 2);
        return root != IntPtr.Zero ? root : h;
    }
    public static bool PointHitsWindow(IntPtr hWnd, int x, int y) {
        return RootWindowAt(x, y) == hWnd;
    }
    public static void RaiseTop(IntPtr hWnd) {
        SetWindowPos(hWnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040);
    }
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extraInfo);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extraInfo);
    [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "VkKeyScanW")] public static extern short VkKeyScan(char ch);
    [DllImport("imm32.dll")] public static extern IntPtr ImmAssociateContext(IntPtr hWnd, IntPtr hIMC);
    [DllImport("imm32.dll")] public static extern bool ImmAssociateContextEx(IntPtr hWnd, IntPtr hIMC, uint flags);
    [DllImport("user32.dll")] public static extern short GetKeyState(int vk);
    [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string pwszKLID, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "GetWindowTextW")] public static extern int GetWindowTextW(IntPtr hWnd, System.Text.StringBuilder text, int maxCount);

    public static string WindowTitle(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return "";
        var sb = new System.Text.StringBuilder(256);
        GetWindowTextW(hWnd, sb, sb.Capacity);
        return sb.ToString();
    }

    public static uint WindowPid(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return 0;
        uint procId = 0;
        GetWindowThreadProcessId(hWnd, out procId);
        return procId;
    }

    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public ushort wVk;
        [FieldOffset(10)] public ushort wScan;
        [FieldOffset(12)] public uint dwFlags;
        [FieldOffset(16)] public uint time;
        [FieldOffset(24)] public IntPtr dwExtraInfo;
    }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint count, INPUT[] inputs, int size);

    public static bool IsExtended(byte vk) {
        return (vk >= 0x21 && vk <= 0x28) || vk == 0x2D || vk == 0x2E;
    }
    public static void KeyDown(byte vk) {
        uint flags = IsExtended(vk) ? 0x0001u : 0u;
        keybd_event(vk, (byte)MapVirtualKey(vk, 0), flags, UIntPtr.Zero);
    }
    public static void KeyUp(byte vk) {
        uint flags = (IsExtended(vk) ? 0x0001u : 0u) | 0x0002u;
        keybd_event(vk, (byte)MapVirtualKey(vk, 0), flags, UIntPtr.Zero);
    }
    public static void KeyTap(byte vk) {
        KeyDown(vk);
        System.Threading.Thread.Sleep(25);
        KeyUp(vk);
        System.Threading.Thread.Sleep(25);
    }
    public static void Combo(byte[] mods, byte vk) {
        foreach (var m in mods) { KeyDown(m); System.Threading.Thread.Sleep(15); }
        KeyDown(vk);
        System.Threading.Thread.Sleep(30);
        KeyUp(vk);
        for (int i = mods.Length - 1; i >= 0; i--) { KeyUp(mods[i]); System.Threading.Thread.Sleep(15); }
    }
    public static void UnicodeChar(char ch) {
        var inputs = new INPUT[2];
        inputs[0].type = 1;
        inputs[0].wVk = 0;
        inputs[0].wScan = ch;
        inputs[0].dwFlags = 0x0004;
        inputs[1].type = 1;
        inputs[1].wVk = 0;
        inputs[1].wScan = ch;
        inputs[1].dwFlags = 0x0004 | 0x0002;
        SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
    }
    public static void TapVk(ushort vk, bool extended) {
        var inputs = new INPUT[2];
        inputs[0].type = 1;
        inputs[0].wVk = vk;
        inputs[0].wScan = (ushort)MapVirtualKey(vk, 0);
        inputs[0].dwFlags = extended ? 0x0001u : 0u;
        inputs[1] = inputs[0];
        inputs[1].dwFlags |= 0x0002u;
        SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
    }
    public static void Mouse(uint flags) {
        mouse_event(flags, 0, 0, 0, UIntPtr.Zero);
    }

    public static void ForceForeground(IntPtr hWnd) {
        SetWindowPos(hWnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040);
        IntPtr fg = GetForegroundWindow();
        uint procId = 0;
        uint fgThread = fg != IntPtr.Zero ? GetWindowThreadProcessId(fg, out procId) : 0;
        uint curThread = GetCurrentThreadId();
        if (fgThread != 0 && fgThread != curThread) {
            AttachThreadInput(curThread, fgThread, true);
        }
        keybd_event(0x12, 0, 0, UIntPtr.Zero);
        keybd_event(0x12, 0, 2, UIntPtr.Zero);
        ShowWindow(hWnd, 9);
        BringWindowToTop(hWnd);
        SetForegroundWindow(hWnd);
        SetFocus(hWnd);
        if (fgThread != 0 && fgThread != curThread) {
            AttachThreadInput(curThread, fgThread, false);
        }
    }
    public static void EnsureForegroundFor(IntPtr hWnd) {
        for (int i = 0; i < 6; i++) {
            if (GetForegroundWindow() == hWnd) { return; }
            ForceForeground(hWnd);
            System.Threading.Thread.Sleep(80);
        }
    }
    public static void UnicodeCharFocused(char ch, IntPtr hWnd) {
        EnsureForegroundFor(hWnd);
        UnicodeChar(ch);
    }
    public static void TypeText(string text, IntPtr hWnd) {
        bool capsLock = (GetKeyState(0x14) & 1) != 0;
        foreach (char ch in text) {
            EnsureForegroundFor(hWnd);
            short mapped = VkKeyScan(ch);
            if (mapped == -1) continue;
            byte vk = (byte)(mapped & 0xff);
            byte mods = (byte)((mapped >> 8) & 0xff);
            bool shift = (mods & 1) != 0;
            bool ctrl = (mods & 2) != 0;
            bool alt = (mods & 4) != 0;
            if (capsLock && vk >= 0x41 && vk <= 0x5A) { shift = !shift; }
            if (shift) KeyDown(0x10);
            if (ctrl) KeyDown(0x11);
            if (alt) KeyDown(0x12);
            KeyTap(vk);
            if (alt) KeyUp(0x12);
            if (ctrl) KeyUp(0x11);
            if (shift) KeyUp(0x10);
            System.Threading.Thread.Sleep(18);
        }
    }
}
"@
}

$script:E2E = $null

$VK = @{
  Ctrl = 0x11; Shift = 0x10; Alt = 0x12; Enter = 0x0D; Esc = 0x1B; Tab = 0x09; Backspace = 0x08
  Up = 0x26; Down = 0x28; Left = 0x25; Right = 0x27
}

# ---------------------------------------------------------------------------
# Context / lifecycle
# ---------------------------------------------------------------------------
function New-E2EContext {
  param(
    [string]$Module,
    [string]$BinDir,
    [string]$Core,
    [string]$Cli,
    [string]$Gui,
    [string]$ArtifactRoot,
    [switch]$Keep
  )
  return @{
    Module = $Module
    BinDir = $BinDir
    Core = $Core
    Cli = $Cli
    Gui = $Gui
    ArtifactRoot = $ArtifactRoot
    ArtifactDir = (Join-Path $ArtifactRoot $Module)
    Keep = [bool]$Keep
    Tmp = $null
    Profiles = $null
    HomeDir = $null
    WorkDir = $null
    LogsDir = $null
    DataDir = $null
    QuickCommandsFile = $null
    WorkNative = $null
    LogsNative = $null
    Socket = $null
    CoreProc = $null
    GuiProc = $null
    Hwnd = [IntPtr]::Zero
    Rect = $null
    Left = 0
    Top = 0
    Width = 0
    Height = 0
    Checks = 0
    Failed = 0
    ShotIndex = 0
    FocusRetries = 0
    DiagLog = $null
    CoreLogIndex = 0
    CoreOutPath = $null
    CoreErrPath = $null
    PrevEnv = $null
    Initialized = $false
  }
}

function Initialize-E2EEnvironment {
  $e = $script:E2E
  New-Item -ItemType Directory -Force -Path $e.ArtifactDir | Out-Null
  $e.DiagLog = Join-Path $e.ArtifactDir "gui-e2e-$($e.Module)-diagnostics.log"
  if (Test-Path -LiteralPath $e.DiagLog) { Remove-Item -Force -ErrorAction SilentlyContinue $e.DiagLog }

  $e.Tmp = Join-Path $env:TEMP ("rabby-gui-e2e-" + $e.Module + "-" + $PID + "-" + (Get-Random))
  $e.Profiles = Join-Path $e.Tmp "profiles"
  $e.HomeDir = Join-Path $e.Tmp "home"
  $e.WorkDir = Join-Path $e.Tmp "work"
  $e.LogsDir = Join-Path $e.Tmp "logs"
  # Explicit isolated data root for default data-layout probing.
  $e.DataDir = Join-Path $e.Tmp "data"
  $e.QuickCommandsFile = Join-Path $e.Profiles "quick-commands.yaml"
  New-Item -ItemType Directory -Force -Path $e.Profiles, $e.HomeDir, $e.WorkDir, $e.LogsDir, $e.DataDir | Out-Null
  $e.WorkNative = $e.WorkDir -replace '\\', '/'
  $e.LogsNative = $e.LogsDir -replace '\\', '/'
  $e.Socket = "rabby-gui-e2e-" + $e.Module + "-" + $PID + "-" + (Get-Random)

  $e.PrevEnv = @{
    RABBY_SOCKET = $env:RABBY_SOCKET
    HOME = $env:HOME
    USERPROFILE = $env:USERPROFILE
    RABBY_CORE = $env:RABBY_CORE
    RABBY_DATA_DIR = $env:RABBY_DATA_DIR
  }
  $env:RABBY_SOCKET = $e.Socket
  $env:HOME = $e.HomeDir
  $env:USERPROFILE = $e.HomeDir
  $env:RABBY_CORE = $e.Core
  $env:RABBY_DATA_DIR = $e.DataDir

  Write-GuiFixtures
  Start-CoreProcess
  Start-GuiWindow
  $e.Initialized = $true
}

function Cleanup-E2EEnvironment {
  $e = $script:E2E
  if ($null -eq $e) { return }
  if ($e.GuiProc -and -not $e.GuiProc.HasExited) {
    Stop-Process -Id $e.GuiProc.Id -Force -ErrorAction SilentlyContinue
  }
  if ($e.CoreProc -and -not $e.CoreProc.HasExited) {
    Stop-Process -Id $e.CoreProc.Id -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Milliseconds 150
  $keepTmp = $e.Keep -or ($env:GUI_E2E_KEEP -eq "1")
  if ($e.Tmp) {
    if ($keepTmp) {
      Write-Host "kept temp dir: $($e.Tmp)"
    } else {
      Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $e.Tmp
    }
  }
  if ($e.PrevEnv) {
    $env:RABBY_SOCKET = $e.PrevEnv.RABBY_SOCKET
    $env:HOME = $e.PrevEnv.HOME
    $env:USERPROFILE = $e.PrevEnv.USERPROFILE
    $env:RABBY_CORE = $e.PrevEnv.RABBY_CORE
    $env:RABBY_DATA_DIR = $e.PrevEnv.RABBY_DATA_DIR
    $e.PrevEnv = $null
  }
  $e.Initialized = $false
}

function Invoke-GuiE2EModule {
  param(
    [hashtable]$Spec,
    [string]$BinDir,
    [string]$Core,
    [string]$Cli,
    [string]$Gui,
    [string]$ArtifactRoot,
    [switch]$Keep
  )
  $name = $Spec.Name
  $script:E2E = New-E2EContext -Module $name -BinDir $BinDir -Core $Core -Cli $Cli -Gui $Gui -ArtifactRoot $ArtifactRoot -Keep:$Keep
  if (-not $Spec.Enabled) {
    Write-Host ("GUI E2E MODULE {0} SKIPPED ({1})" -f $name, $Spec.Pending)
    return @{ Name = $name; Passed = $true; Skipped = $true; Checks = 0 }
  }
  try {
    Initialize-E2EEnvironment
    $null = & $Spec.Function
    if ($script:E2E.Failed -gt 0) {
      throw "GUI E2E module $name had $($script:E2E.Failed) failed check(s)"
    }
    Write-Host ("GUI E2E MODULE {0} PASSED ({1} checks)" -f $name, $script:E2E.Checks)
    Write-Host ("  screenshots: {0}; focus retries: {1}" -f $script:E2E.ArtifactDir, $script:E2E.FocusRetries)
    return @{ Name = $name; Passed = $true; Skipped = $false; Checks = $script:E2E.Checks }
  } catch {
    Write-Host ("GUI E2E MODULE {0} FAILED: {1}" -f $name, $_) -ForegroundColor Red
    if ($script:E2E.DiagLog -and (Test-Path -LiteralPath $script:E2E.DiagLog)) {
      Write-Host "--- diagnostics tail ($name) ---"
      Get-Content -LiteralPath $script:E2E.DiagLog -Tail 10 -ErrorAction SilentlyContinue | Write-Host
    }
    if ($script:E2E.CoreErrPath -and (Test-Path -LiteralPath $script:E2E.CoreErrPath)) {
      Write-Host "--- core log tail ($name) ---"
      Get-Content -LiteralPath $script:E2E.CoreErrPath -Tail 30 -ErrorAction SilentlyContinue | Write-Host
    }
    if ($script:E2E.ArtifactDir) {
      Write-Host ("  screenshots: {0}" -f $script:E2E.ArtifactDir)
    }
    return @{ Name = $name; Passed = $false; Skipped = $false; Checks = $script:E2E.Checks }
  } finally {
    Cleanup-E2EEnvironment
  }
}

function Write-GuiFixtures {
  $e = $script:E2E
  $localYaml = @"
schema_version: 1
id: gui-local
kind: terminal
name: A GUI Local
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/Q"]
  cwd: '$($e.WorkNative)'
"@
  $secondYaml = @"
schema_version: 1
id: gui-second
kind: terminal
name: B GUI Second
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/Q"]
  cwd: '$($e.WorkNative)'
"@
  Write-Utf8NoBom (Join-Path $e.Profiles "gui-local.yaml") $localYaml
  Write-Utf8NoBom (Join-Path $e.Profiles "gui-second.yaml") $secondYaml
  # Quick commands are a Core-managed kind: quick-commands Profile (YAML).
  $quickYaml = @"
schema_version: 1
id: quick-commands
kind: quick-commands
name: Quick Commands
enabled: true
default_group: default
groups:
  - id: default
    name: Default
    commands:
      - id: chip
        name: Chip
        command: echo CHIP_RESULT_%Q%
        enabled: true
"@
  Write-Utf8NoBom $e.QuickCommandsFile $quickYaml
  $globalYaml = @"
schema_version: 1
id: global
kind: global
name: Global
# e2e-global-comment
app:
  locale: null
  # Keep the pre-existing "close GUI, Core stays" attach/restart checks
  # deterministic (tray hides the window instead of exiting; the new default
  # exit_daemon_on_gui_close=true is verified explicitly by the reconnect module).
  close_behavior: exit
  exit_daemon_on_gui_close: false
workspace:
  default_profile: gui-local
logging:
  # Product defaults for the five feature modules are disabled; the shared e2e
  # fixture explicitly enables session logging / highlights so settings,
  # status-bar and plugin modules can exercise their controls.
  highlights_enabled: true
  sessions:
    feature_enabled: true
    enabled: false
    dir: '$($e.LogsNative)'
    format: text
mcp_server:
  enabled: false
"@
  Write-Utf8NoBom (Join-Path $e.Profiles "global.yaml") $globalYaml
}

function Start-CoreProcess {
  $e = $script:E2E
  $e.CoreLogIndex++
  $idx = $e.CoreLogIndex
  $suffix = ""
  if ($idx -gt 1) { $suffix = [string]$idx }
  $e.CoreOutPath = Join-Path $e.Tmp ("core$suffix.out.log")
  $e.CoreErrPath = Join-Path $e.Tmp ("core$suffix.err.log")
  Write-Host ("[gui-e2e][{0}] starting isolated Core (socket {1})" -f $e.Module, $e.Socket)
  $e.CoreProc = Start-Process -FilePath $e.Core -ArgumentList @("--socket", $e.Socket, "--profile-dir", $e.Profiles, "--log-level", "info") -PassThru -RedirectStandardOutput $e.CoreOutPath -RedirectStandardError $e.CoreErrPath -WindowStyle Hidden
  Wait-Until { (Test-Path -LiteralPath $e.CoreErrPath) -and ((Get-Content -LiteralPath $e.CoreErrPath -Raw -ErrorAction SilentlyContinue) -match "listening") } 15000 "Core listening" | Out-Null
}

function Stop-CoreProcess {
  $e = $script:E2E
  if ($e.CoreProc -and -not $e.CoreProc.HasExited) {
    Stop-Process -Id $e.CoreProc.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
  }
  $e.CoreProc = $null
}

function Restart-CoreProcess {
  Stop-CoreProcess
  Start-CoreProcess
}

# ---------------------------------------------------------------------------
# Logging / checks
# ---------------------------------------------------------------------------
function Write-Diag([string]$Message) {
  try {
    $e = $script:E2E
    if ($null -eq $e -or -not $e.DiagLog) { return }
    $fg = [RabbyGuiE2E]::GetForegroundWindow()
    $fgPid = [RabbyGuiE2E]::WindowPid($fg)
    $title = [RabbyGuiE2E]::WindowTitle($fg)
    $line = "{0} {1} [expected={2} foreground={3} pid={4} title='{5}']" -f (Get-Date).ToUniversalTime().ToString("o"), $Message, $e.Hwnd, $fg, $fgPid, $title
    Add-Content -Path $e.DiagLog -Value $line -Encoding UTF8
    Write-Host "  diag: $Message (foreground=$fg pid=$fgPid title='$title')"
  } catch { }
}

function Pass([string]$msg) {
  $script:E2E.Checks++
  Write-Host "  ok: $msg"
}

function Fail([string]$msg) {
  $script:E2E.Failed++
  Write-Host "  FAIL: $msg" -ForegroundColor Red
  Write-Diag "FAIL: $msg"
  try {
    if ($script:E2E.Hwnd -ne [IntPtr]::Zero -and $script:E2E.Width -gt 0) { Shot "failure" }
  } catch { }
  throw "GUI E2E failure: $msg"
}

function Check([bool]$cond, [string]$msg) {
  if ($cond) { Pass $msg } else { Fail $msg }
}

function Invoke-Cli([string[]]$CliArgs, [switch]$AllowFail) {
  $e = $script:E2E
  $out = & $e.Cli --socket $e.Socket --json @CliArgs 2>$null
  $rc = $LASTEXITCODE
  $text = ($out -join "`n")
  if ($rc -ne 0 -and -not $AllowFail) {
    throw "cli $($CliArgs -join ' ') failed (rc=$rc): $text"
  }
  if ([string]::IsNullOrWhiteSpace($text)) { return $null }
  try { return ($text | ConvertFrom-Json) } catch { return $text }
}

function Get-Sessions {
  return (Invoke-Cli @("session", "list"))
}

function Get-Profiles {
  $r = Invoke-Cli @("profile", "list")
  if ($null -eq $r -or $null -eq $r.data) { return @() }
  return @($r.data)
}

function Get-PluginStatuses {
  $r = Invoke-Cli @("plugin", "list")
  if ($null -eq $r -or $null -eq $r.data) { return @() }
  return @($r.data)
}

function Get-PluginStatus([string]$Id) {
  $all = Get-PluginStatuses
  return ($all | Where-Object { $_.id -eq $Id } | Select-Object -First 1)
}

function Get-CoreLogText {
  $e = $script:E2E
  if ($e.CoreErrPath -and (Test-Path -LiteralPath $e.CoreErrPath)) {
    return (Get-Content -LiteralPath $e.CoreErrPath -Raw -ErrorAction SilentlyContinue)
  }
  return ""
}

function Wait-Until([scriptblock]$Cond, [int]$TimeoutMs = 12000, [string]$What = "condition") {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $value = & $Cond
      if ($value) { return $value }
    } catch { }
    Start-Sleep -Milliseconds 100
  }
  Fail "timed out waiting for $What"
}

# Non-fatal condition poll: returns the truthy value or $null on timeout.
# Used with Click-Until when an occasional external overlay can swallow a click.
function Wait-For([scriptblock]$Cond, [int]$TimeoutMs = 3000) {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $value = & $Cond
      if ($value) { return $value }
    } catch { }
    Start-Sleep -Milliseconds 120
  }
  return $null
}

# Click a control and poll for its observable effect; retry the click (with a
# diagnostic + FocusRetries increment) when no effect appears, re-checking the
# condition before each retry so an eventually-applied first click is never
# toggled twice.
function Click-Until {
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
      Click-Rel $Point.X $Point.Y 1
    } else {
      Click-Rel $Point.X $Point.Y
    }
    Start-Sleep -Milliseconds 350
    $value = Wait-For $Cond $TimeoutMs
    if ($value) { return $value }
  }
  return $null
}

# ---------------------------------------------------------------------------
# Screenshots / screen probes
# ---------------------------------------------------------------------------
function Test-OwnWindowCovered {
  param([int]$X = -1, [int]$Y = -1)
  $e = $script:E2E
  if ($e.Hwnd -eq [IntPtr]::Zero -or $e.Width -le 0) { return $false }
  if ($X -lt 0) { $X = [int]($e.Width / 2) }
  if ($Y -lt 0) { $Y = 19 }
  return (-not [RabbyGuiE2E]::PointHitsWindow($e.Hwnd, $e.Left + $X, $e.Top + $Y))
}

function Shot([string]$name) {
  $e = $script:E2E
  if ($e.Width -le 0 -or $e.Height -le 0) { return }
  # Another agent GUI (or a stale topmost window) at the same screen region
  # would be captured instead of our window; raise ours first.
  if (Test-OwnWindowCovered) {
    $e.FocusRetries++
    Write-Diag "screenshot window covered by another topmost window; raising ours"
    [RabbyGuiE2E]::RaiseTop($e.Hwnd)
    Start-Sleep -Milliseconds 160
  }
  $e.ShotIndex++
  $file = Join-Path $e.ArtifactDir ("{0:d2}-{1}.png" -f $e.ShotIndex, $name)
  $w = $e.Width
  $h = $e.Height
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($e.Left, $e.Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
  $g.Dispose()
  $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Write-Host "  screenshot: $file"
}

function Get-RegionHash([int]$x, [int]$y, [int]$w, [int]$h) {
  $e = $script:E2E
  if ($w -le 0 -or $h -le 0) { return "" }
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($e.Left + $x, $e.Top + $y, 0, 0, (New-Object System.Drawing.Size($w, $h)))
  $g.Dispose()
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  $bytes = $ms.ToArray()
  $ms.Dispose()
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $hash = [BitConverter]::ToString($sha.ComputeHash($bytes))
  $sha.Dispose()
  return $hash
}

# ---------------------------------------------------------------------------
# Focus / IME / input
# ---------------------------------------------------------------------------
function Get-GuiForegroundInfo {
  $e = $script:E2E
  $fg = [RabbyGuiE2E]::GetForegroundWindow()
  $procId = [uint32]0
  if ($fg -ne [IntPtr]::Zero) { $procId = [RabbyGuiE2E]::WindowPid($fg) }
  $title = [RabbyGuiE2E]::WindowTitle($fg)
  $expectedPid = [uint32]0
  if ($e.GuiProc) { $expectedPid = [uint32]$e.GuiProc.Id }
  return @{
    Hwnd = $fg
    Pid = $procId
    Title = $title
    ExpectedHwnd = $e.Hwnd
    ExpectedPid = $expectedPid
    Matched = $false
  }
}

function Test-ForegroundInfo($info) {
  if ($null -eq $info) { return $false }
  if ($info.ExpectedHwnd -eq [IntPtr]::Zero) { return $false }
  if ($info.Hwnd -ne $info.ExpectedHwnd) { return $false }
  if ($info.ExpectedPid -eq [uint32]0) { return $false }
  if ($info.Pid -ne $info.ExpectedPid) { return $false }
  if ($info.Title -notlike "*Rabby*") { return $false }
  return $true
}

function Wait-GuiForeground {
  param([int]$TimeoutMs = 5000, [switch]$Refocus)
  $e = $script:E2E
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  $info = Get-GuiForegroundInfo
  while ([DateTime]::UtcNow -lt $deadline) {
    $info = Get-GuiForegroundInfo
    if (Test-ForegroundInfo $info) {
      $info.Matched = $true
      return $info
    }
    if ($Refocus -and $e.Hwnd -ne [IntPtr]::Zero) {
      [RabbyGuiE2E]::ForceForeground($e.Hwnd)
    }
    Start-Sleep -Milliseconds 120
  }
  if (Test-ForegroundInfo $info) { $info.Matched = $true }
  return $info
}

function Confirm-GuiForeground {
  param([int]$TimeoutMs = 5000)
  return (Wait-GuiForeground -TimeoutMs $TimeoutMs -Refocus)
}

function Focus-Gui {
  $e = $script:E2E
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    [RabbyGuiE2E]::ForceForeground($e.Hwnd)
    Start-Sleep -Milliseconds 250
    $clickX = [Math]::Min($e.Width - 60, 1200)
    $clickY = [Math]::Min($e.Height - 60, 250)
    if ($clickX -lt 10) { $clickX = 10 }
    if ($clickY -lt 10) { $clickY = 10 }
    [RabbyGuiE2E]::SetCursorPos($e.Left + $clickX, $e.Top + $clickY) | Out-Null
    Start-Sleep -Milliseconds 80
    [RabbyGuiE2E]::Mouse(0x0002)
    Start-Sleep -Milliseconds 40
    [RabbyGuiE2E]::Mouse(0x0004)
    for ($i = 0; $i -lt 15; $i++) {
      Start-Sleep -Milliseconds 100
      $fg = [RabbyGuiE2E]::GetForegroundWindow()
      if ($fg -eq $e.Hwnd) { break }
      [RabbyGuiE2E]::ForceForeground($e.Hwnd)
    }
    if ($fg -eq $e.Hwnd) { break }
    $e.FocusRetries++
    Write-Diag "Focus-Gui attempt $($attempt + 1) missed foreground"
  }
  Start-Sleep -Milliseconds 400
  $info = Wait-GuiForeground -TimeoutMs 3000 -Refocus
  Write-Host ("  focus check: hwnd={0} foreground={1} pid={2} title='{3}' matched={4}" -f $info.ExpectedHwnd, $info.Hwnd, $info.Pid, $info.Title, $info.Matched)
  if (-not $info.Matched) {
    Write-Diag "Focus-Gui could not acquire foreground (expected hwnd/pid/title)"
    try { Shot "focus-failure" } catch { }
    throw "GUI focus lost: expected hwnd=$($info.ExpectedHwnd) pid=$($info.ExpectedPid) title~Rabby, actual hwnd=$($info.Hwnd) pid=$($info.Pid) title='$($info.Title)'"
  }
  return $info
}

function Disable-Ime {
  $e = $script:E2E
  [RabbyGuiE2E]::ImmAssociateContextEx($e.Hwnd, [IntPtr]::Zero, 0) | Out-Null
  [RabbyGuiE2E]::ImmAssociateContext($e.Hwnd, [IntPtr]::Zero) | Out-Null
  $usHkl = [RabbyGuiE2E]::LoadKeyboardLayout("00000409", 1)
  if ($usHkl -ne [IntPtr]::Zero) {
    [RabbyGuiE2E]::PostMessage($e.Hwnd, 0x0050, [IntPtr]::Zero, $usHkl) | Out-Null
  }
}

function Start-GuiWindow {
  $e = $script:E2E
  Write-Host "[gui-e2e][$($e.Module)] starting GUI"
  # A fresh GUI process starts on the default General settings page; clear any
  # active-page tracker left from a previous GUI process or E2E module.
  $script:E2ESettingsActivePage = $null
  $e.Hwnd = [IntPtr]::Zero
  $e.Width = 0
  $e.Height = 0
  $e.GuiProc = Start-Process -FilePath $e.Gui -PassThru
  $hwnd = [IntPtr]::Zero
  $deadline = [DateTime]::UtcNow.AddSeconds(20)
  while ([DateTime]::UtcNow -lt $deadline) {
    $e.GuiProc.Refresh()
    if ($e.GuiProc.HasExited) { Fail "GUI exited early with code $($e.GuiProc.ExitCode)" }
    if ($e.GuiProc.MainWindowHandle -ne [IntPtr]::Zero) {
      $hwnd = $e.GuiProc.MainWindowHandle
      break
    }
    Start-Sleep -Milliseconds 120
  }
  if ($hwnd -eq [IntPtr]::Zero) { Fail "GUI main window did not appear" }
  $e.Hwnd = $hwnd
  # Let the first frame finish painting and mounting hitboxes/focus handles
  # before injecting any input (debug builds may take >1s to render).
  Start-Sleep -Milliseconds 3000
  $client = New-Object RabbyGuiE2E+RECT
  [RabbyGuiE2E]::GetClientRect($e.Hwnd, [ref]$client) | Out-Null
  $origin = New-Object RabbyGuiE2E+POINT
  $origin.X = 0
  $origin.Y = 0
  [RabbyGuiE2E]::ClientToScreen($e.Hwnd, [ref]$origin) | Out-Null
  $e.Rect = $client
  $e.Left = $origin.X
  $e.Top = $origin.Y
  $e.Width = $client.Right - $client.Left
  $e.Height = $client.Bottom - $client.Top
  Write-Host "[gui-e2e][$($e.Module)] client origin=$($origin.X),$($origin.Y) size=$($e.Width)x$($e.Height)"
  Disable-Ime
  Start-Sleep -Milliseconds 200
  $null = Focus-Gui
  # Focusing/activating the window may re-associate the default IME; disable again.
  Disable-Ime
  Start-Sleep -Milliseconds 150
}

function Close-GuiWindow {
  $e = $script:E2E
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    $e.GuiProc.Refresh()
    if ($e.GuiProc.HasExited) { return $true }
    $closePt = $null
    $closeEl = Find-E2EUiaId -Id "win-close" -TimeoutMs 250
    if ($null -ne $closeEl) {
      $r = Get-E2EUiaRect $closeEl
      if ($null -ne $r) { $closePt = @{ X = [int]($r.X + $r.W / 2); Y = [int]($r.Y + $r.H / 2) } }
    }
    if ($null -ne $closePt) {
      Click-Rel $closePt.X $closePt.Y 0 -AllowFocusChange
    } else {
      $scale = 1.0
      Click-Rel ($e.Width - [int](23 * $scale)) ([int](19 * $scale)) 0 -AllowFocusChange
    }
    for ($i = 0; $i -lt 25; $i++) {
      Start-Sleep -Milliseconds 100
      $e.GuiProc.Refresh()
      if ($e.GuiProc.HasExited) { return $true }
    }
  }
  $e.GuiProc.Refresh()
  return $e.GuiProc.HasExited
}

function Ensure-Foreground {
  $e = $script:E2E
  if ($e.Hwnd -eq [IntPtr]::Zero) { return }
  $info = Get-GuiForegroundInfo
  if (Test-ForegroundInfo $info) {
    if (Test-OwnWindowCovered) {
      $e.FocusRetries++
      Write-Diag "our window is covered by another topmost window; raising it"
      [RabbyGuiE2E]::RaiseTop($e.Hwnd)
      Start-Sleep -Milliseconds 140
    }
    return
  }
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    $e.FocusRetries++
    Write-Diag "foreground mismatch (attempt $($attempt + 1)); refocusing"
    [RabbyGuiE2E]::ForceForeground($e.Hwnd)
    Start-Sleep -Milliseconds (180 + 90 * $attempt)
    $info = Get-GuiForegroundInfo
    if (Test-ForegroundInfo $info) { return }
  }
  $info = Wait-GuiForeground -TimeoutMs 1500 -Refocus
  if (-not $info.Matched) {
    Write-Diag "unable to acquire foreground after 5 attempts"
    try { Shot "focus-failure" } catch { }
    throw "GUI focus lost: expected hwnd=$($info.ExpectedHwnd) pid=$($info.ExpectedPid) title~Rabby, actual hwnd=$($info.Hwnd) pid=$($info.Pid) title='$($info.Title)'"
  }
}

function Key([byte]$vk) {
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($script:E2E.Hwnd)
  [RabbyGuiE2E]::KeyTap($vk)
}

function KeyExt([byte]$vk) {
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($script:E2E.Hwnd)
  [RabbyGuiE2E]::TapVk([uint16]$vk, $true)
  Start-Sleep -Milliseconds 40
}

function Combo([byte[]]$mods, [byte]$vk) {
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($script:E2E.Hwnd)
  [RabbyGuiE2E]::Combo($mods, $vk)
  [RabbyGuiE2E]::KeyUp(0x11)
  [RabbyGuiE2E]::KeyUp(0x10)
  [RabbyGuiE2E]::KeyUp(0x12)
  Start-Sleep -Milliseconds 40
}

function Release-Mods {
  [RabbyGuiE2E]::KeyUp(0x11)
  [RabbyGuiE2E]::KeyUp(0x10)
  [RabbyGuiE2E]::KeyUp(0x12)
  Start-Sleep -Milliseconds 30
}

function Send-Text([string]$text) {
  Ensure-Foreground
  foreach ($ch in $text.ToCharArray()) {
    [RabbyGuiE2E]::UnicodeCharFocused($ch, $script:E2E.Hwnd)
    Start-Sleep -Milliseconds 20
  }
  Start-Sleep -Milliseconds 80
}

function Type-Ascii([string]$text) {
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($script:E2E.Hwnd)
  [RabbyGuiE2E]::TypeText($text, $script:E2E.Hwnd)
  Start-Sleep -Milliseconds 100
}

function Click-Rel([int]$x, [int]$y, [int]$button = 0, [switch]$AllowFocusChange) {
  $e = $script:E2E
  for ($attempt = 1; $attempt -le 4; $attempt++) {
    Ensure-Foreground
    [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
    [RabbyGuiE2E]::SetCursorPos($e.Left + $x, $e.Top + $y) | Out-Null
    Start-Sleep -Milliseconds 160
    # Another window may steal focus or cover the target while the cursor
    # settles; verify both activation and hit-testing right before clicking.
    if ([RabbyGuiE2E]::GetForegroundWindow() -ne $e.Hwnd) {
      $e.FocusRetries++
      Write-Diag "foreground changed before click at $x,$y (attempt $attempt)"
      continue
    }
    if (-not [RabbyGuiE2E]::PointHitsWindow($e.Hwnd, $e.Left + $x, $e.Top + $y)) {
      $e.FocusRetries++
      Write-Diag "click target $x,$y covered by another window (attempt $attempt); raising ours"
      [RabbyGuiE2E]::RaiseTop($e.Hwnd)
      [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
      Start-Sleep -Milliseconds 140
      continue
    }
    if ($button -eq 0) {
      [RabbyGuiE2E]::Mouse(0x0002); Start-Sleep -Milliseconds 35; [RabbyGuiE2E]::Mouse(0x0004)
    } else {
      [RabbyGuiE2E]::Mouse(0x0008); Start-Sleep -Milliseconds 35; [RabbyGuiE2E]::Mouse(0x0010)
    }
    Start-Sleep -Milliseconds 150
    # Focus may be stolen mid-click (external overlay popping up); the press
    # then never reached the GUI. Retry instead of silently losing the click.
    if (-not $AllowFocusChange -and [RabbyGuiE2E]::GetForegroundWindow() -ne $e.Hwnd) {
      $e.FocusRetries++
      Write-Diag "foreground changed during click at $x,$y (attempt $attempt)"
      continue
    }
    return
  }
  Write-Diag "click at $x,$y skipped after focus retries"
}

function DoubleClick-Rel([int]$x, [int]$y) {
  $e = $script:E2E
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
  [RabbyGuiE2E]::SetCursorPos($e.Left + $x, $e.Top + $y) | Out-Null
  Start-Sleep -Milliseconds 80
  for ($i = 0; $i -lt 2; $i++) {
    Ensure-Foreground
    [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
    [RabbyGuiE2E]::Mouse(0x0002); Start-Sleep -Milliseconds 25; [RabbyGuiE2E]::Mouse(0x0004)
    Start-Sleep -Milliseconds 90
  }
  Start-Sleep -Milliseconds 250
}

function Drag-Rel([int]$x1, [int]$y1, [int]$x2, [int]$y2) {
  $e = $script:E2E
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
  [RabbyGuiE2E]::SetCursorPos($e.Left + $x1, $e.Top + $y1) | Out-Null
  Start-Sleep -Milliseconds 100
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
  [RabbyGuiE2E]::Mouse(0x0002)
  Start-Sleep -Milliseconds 80
  $steps = 12
  for ($i = 1; $i -le $steps; $i++) {
    $x = [int]($x1 + ($x2 - $x1) * $i / $steps)
    $y = [int]($y1 + ($y2 - $y1) * $i / $steps)
    [RabbyGuiE2E]::SetCursorPos($e.Left + $x, $e.Top + $y) | Out-Null
    Start-Sleep -Milliseconds 35
  }
  Start-Sleep -Milliseconds 100
  [RabbyGuiE2E]::Mouse(0x0004)
  Start-Sleep -Milliseconds 300
}

# ---------------------------------------------------------------------------
# UIA accessibility helpers (prefer AutomationId over static coordinates)
# ---------------------------------------------------------------------------
function Find-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 300)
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
    if ($TimeoutMs -le 150) { break }
    Start-Sleep -Milliseconds 80
  }
  return $null
}

function Wait-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    $found = Find-E2EUiaId -Id $Id -TimeoutMs 120
    if ($null -ne $found) { return $found }
    Start-Sleep -Milliseconds 80
  }
  return $null
}

function Wait-E2EUiaAbsent {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    if ($null -eq (Find-E2EUiaId -Id $Id -TimeoutMs 100)) { return $true }
    Start-Sleep -Milliseconds 80
  }
  return $false
}

function Wait-TerminalMounted {
  param([string]$SessionId, [int]$TimeoutMs = 8000)
  # The custom TerminalElement exposes its AccessKit node as a Document with
  # a localized name (empty AutomationId). Wait until that surface is painted
  # so the following click targets the terminal container instead of the
  # startup placeholder (which would leave keyboard input unfocused).
  $doc = Wait-Until {
    foreach ($el in @(Get-E2EUiaElements ([System.Windows.Automation.ControlType]::Document))) {
      $r = Get-E2EUiaRect $el
      if ($null -ne $r -and $r.W -ge 200 -and $r.H -ge 200) { return $el }
    }
    $null
  } $TimeoutMs "terminal surface mounted for $SessionId"
  return $doc
}

function Find-E2EUiaPrefix {
  param([string]$Prefix, [int]$TimeoutMs = 300)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $e = $script:E2E
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($e.Hwnd)
      if ($null -ne $root) {
        $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
          [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($item in $all) {
          $aid = [string]$item.Current.AutomationId
          if ($aid -and $aid.StartsWith($Prefix)) { return $item }
        }
      }
    } catch { }
    if ($TimeoutMs -le 150) { break }
    Start-Sleep -Milliseconds 80
  }
  return $null
}

function Get-E2EUiaRect {
  param($Element)
  if ($null -eq $Element) { return $null }
  $e = $script:E2E
  $r = $Element.Current.BoundingRectangle
  if ([double]::IsInfinity($r.X) -or $r.Width -le 0 -or $r.Height -le 0) { return $null }
  return @{
    X = [int]($r.X - $e.Left)
    Y = [int]($r.Y - $e.Top)
    W = [int]$r.Width
    H = [int]$r.Height
  }
}

function Wheel-ScrollContent {
  param([int]$Notches = 3, [int]$X = -1, [int]$Y = -1)
  $e = $script:E2E
  if ($X -lt 0) { $X = [int]($e.Width / 2) }
  if ($Y -lt 0) { $Y = [int]($e.Height / 2) }
  Ensure-Foreground
  [RabbyGuiE2E]::EnsureForegroundFor($e.Hwnd)
  [RabbyGuiE2E]::SetCursorPos($e.Left + $X, $e.Top + $Y) | Out-Null
  Start-Sleep -Milliseconds 90
  $count = [Math]::Abs($Notches)
  $delta = if ($Notches -gt 0) { -240 } else { 240 }
  $u = [BitConverter]::ToUInt32([BitConverter]::GetBytes([int]$delta), 0)
  for ($i = 0; $i -lt $count; $i++) {
    [RabbyGuiE2E]::mouse_event(0x0800, 0, 0, $u, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 70
  }
  Start-Sleep -Milliseconds 160
}

function Get-E2EUiaPoint {
  param([string]$Id, [int]$TimeoutMs = 5000)
  $el = Wait-E2EUiaId -Id $Id -TimeoutMs $TimeoutMs
  if ($null -eq $el) { Fail "UIA element not found: $Id" }
  $e = $script:E2E
  for ($attempt = 0; $attempt -le 10; $attempt++) {
    $el = Find-E2EUiaId -Id $Id -TimeoutMs 200
    if ($null -eq $el) { Fail "UIA element not found: $Id" }
    $r = Get-E2EUiaRect $el
    if ($null -eq $r) { Fail "UIA element has invalid bounds: $Id" }
    $cy = $r.Y + $r.H / 2
    if ($cy -ge 42 -and $cy -le ($e.Height - 34)) {
      return @{ X = [int]($r.X + $r.W / 2); Y = [int]$cy }
    }
    if ($attempt -eq 10) { break }
    # Scroll from the lower-center of the window: pinned PageShell pages keep
    # their preview/tabs above the scrollable body (window center may sit in
    # the pinned region, where wheel events never reach the scroll container).
    $probeX = [int]($e.Width / 2)
    $probeY = [int]($e.Height * 0.70)
    if ($cy -gt ($e.Height - 34)) { Wheel-ScrollContent 2 -X $probeX -Y $probeY } else { Wheel-ScrollContent -2 -X $probeX -Y $probeY }
  }
  $el = Find-E2EUiaId -Id $Id -TimeoutMs 300
  $r = Get-E2EUiaRect $el
  if ($null -eq $r) { Fail "UIA element offscreen or invalid bounds: $Id" }
  return @{ X = [int]($r.X + $r.W / 2); Y = [int]($r.Y + $r.H / 2) }
}

function Click-E2EUiaId {
  param([string]$Id, [int]$TimeoutMs = 5000, [switch]$AllowFocusChange)
  $pt = Get-E2EUiaPoint -Id $Id -TimeoutMs $TimeoutMs
  Click-Rel $pt.X $pt.Y 0 -AllowFocusChange:$AllowFocusChange
  Start-Sleep -Milliseconds 180
  return $pt
}

# Folder windows opened by the platform handler: Explorer (Shell COM) or a
# third-party default file manager whose window title is "<leaf> - <app>".
function Get-ExternalFolderWindowProcesses([string]$Path) {
  $leaf = Split-Path -Leaf $Path
  $guiPid = 0
  if ($script:E2E -and $script:E2E.GuiProc) { $guiPid = $script:E2E.GuiProc.Id }
  return @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
    $_.Id -ne $guiPid -and $_.MainWindowHandle -ne 0 -and ([string]$_.MainWindowTitle).StartsWith("$leaf - ")
  })
}

function Close-FolderWindowsForPath([string]$Path) {
  try {
    $sh = New-Object -ComObject Shell.Application
    foreach ($w in @($sh.Windows())) {
      try {
        if ([string]$w.Document.Folder.Self.Path -ieq $Path) { $w.Quit() }
      } catch { }
    }
  } catch { }
  foreach ($p in @(Get-ExternalFolderWindowProcesses $Path)) {
    try { [void]$p.CloseMainWindow() } catch { }
  }
}

function Wait-FolderWindowForPath([string]$Path, [int]$TimeoutMs = 5000) {
  return (Wait-For {
    try {
      $sh = New-Object -ComObject Shell.Application
      foreach ($w in @($sh.Windows())) {
        try {
          if ([string]$w.Document.Folder.Self.Path -ieq $Path) { return $Path }
        } catch { }
      }
    } catch { }
    $procs = @(Get-ExternalFolderWindowProcesses $Path)
    if ($procs.Count -gt 0) { return $Path }
    return $null
  } $TimeoutMs)
}

function Set-E2EUiaInput {
  param([string]$Id, [string]$Value, [int]$TimeoutMs = 5000)
  $pt = Get-E2EUiaPoint -Id $Id -TimeoutMs $TimeoutMs
  Click-Rel $pt.X $pt.Y
  Start-Sleep -Milliseconds 120
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 80
  if ([string]::IsNullOrEmpty($Value)) { Key $VK.Backspace } else { Type-Ascii $Value }
  Start-Sleep -Milliseconds 160
}

function Get-E2EUiaElements {
  param($ControlType = $null)
  $e = $script:E2E
  $out = @()
  try {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($e.Hwnd)
    if ($null -eq $root) { return $out }
    $cond = [System.Windows.Automation.Condition]::TrueCondition
    if ($null -ne $ControlType) {
      $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $ControlType)
    }
    $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
    foreach ($item in $all) { $out += $item }
  } catch { }
  return $out
}

function Get-E2EUiaEdits {
  $out = @()
  foreach ($el in @(Get-E2EUiaElements ([System.Windows.Automation.ControlType]::Edit))) {
    $r = Get-E2EUiaRect $el
    if ($null -eq $r) { continue }
    $out += @{
      Id = [string]$el.Current.AutomationId
      Name = [string]$el.Current.Name
      X = $r.X; Y = $r.Y; W = $r.W; H = $r.H
      CenterX = [int]($r.X + $r.W / 2)
      CenterY = [int]($r.Y + $r.H / 2)
    }
  }
  return @($out | Sort-Object @{Expression={$_.Y}}, @{Expression={$_.X}})
}

function Set-E2EEditAt {
  param([hashtable]$Edit, [string]$Value)
  Click-Rel $Edit.CenterX $Edit.CenterY
  Start-Sleep -Milliseconds 120
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 80
  if ([string]::IsNullOrEmpty($Value)) { Key $VK.Backspace } else { Type-Ascii $Value }
  Start-Sleep -Milliseconds 180
}

function Select-E2EUiaDropdown {
  param([string]$TriggerId, [int]$RowIndex, [int]$TimeoutMs = 5000, [string]$RowIdPrefix = "")
  $rowId = if ($RowIdPrefix) { "$RowIdPrefix-$RowIndex" } else { "settings-dropdown-$RowIndex" }
  $row = $null
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    Click-E2EUiaId $TriggerId $TimeoutMs | Out-Null
    $row = Wait-E2EUiaId -Id $rowId -TimeoutMs 1200
    if ($null -eq $row -and -not $RowIdPrefix) {
      # Connections page dropdown rows use the shared ui-dropdown-row-N id.
      $rowId = "ui-dropdown-row-$RowIndex"
      $row = Wait-E2EUiaId -Id $rowId -TimeoutMs 1200
    }
    if ($null -ne $row) { break }
    Ensure-Foreground
    Start-Sleep -Milliseconds 150
  }
  if ($null -eq $row) { Fail "dropdown option row $RowIndex not found after opening $TriggerId" }
  Click-E2EUiaId $rowId $TimeoutMs | Out-Null
  $null = Wait-E2EUiaAbsent -Id $rowId -TimeoutMs 2000
  Start-Sleep -Milliseconds 120
}

function Wait-E2EUiaName {
  param([string]$Name, [int]$TimeoutMs = 5000)
  $e = $script:E2E
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($e.Hwnd)
      if ($null -ne $root) {
        $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -ne $el) { return $el }
      }
    } catch { }
    Start-Sleep -Milliseconds 80
  }
  return $null
}

function Click-E2EUiaName {
  param([string]$Name, [int]$TimeoutMs = 5000)
  $el = Wait-E2EUiaName -Name $Name -TimeoutMs $TimeoutMs
  if ($null -eq $el) { Fail "UIA element not found by name: $Name" }
  $r = Get-E2EUiaRect $el
  if ($null -eq $r) { Fail "UIA element has invalid bounds: $Name" }
  Click-Rel ([int]($r.X + $r.W / 2)) ([int]($r.Y + $r.H / 2))
  Start-Sleep -Milliseconds 180
}

function Select-E2EUiaDropdownByName {
  param([string]$TriggerId, [string]$OptionName, [int]$TimeoutMs = 5000)
  Click-E2EUiaId $TriggerId $TimeoutMs | Out-Null
  Start-Sleep -Milliseconds 180
  Click-E2EUiaName -Name $OptionName -TimeoutMs $TimeoutMs
  Start-Sleep -Milliseconds 180
}

# Keyboard-select a dropdown option by moving the highlighted row down N
# times from the currently selected row (first row = current value). This works
# for long scrollable option lists whose target rows are offscreen for UIA clicks.
function Select-E2EUiaDropdownByDown {
  param([string]$TriggerId, [int]$DownCount, [int]$TimeoutMs = 5000)
  $row = $null
  for ($attempt = 1; $attempt -le 3; $attempt++) {
    Click-E2EUiaId $TriggerId $TimeoutMs | Out-Null
    $row = Wait-E2EUiaId -Id "settings-dropdown-0" -TimeoutMs 1500
    if ($null -ne $row) { break }
    Ensure-Foreground
    Start-Sleep -Milliseconds 150
  }
  if ($null -eq $row) { Fail "dropdown did not open for $TriggerId" }
  for ($i = 0; $i -lt $DownCount; $i++) {
    KeyExt $VK.Down
    Start-Sleep -Milliseconds 70
  }
  Key $VK.Enter
  $null = Wait-E2EUiaAbsent -Id "settings-dropdown-0" -TimeoutMs 2000
  Start-Sleep -Milliseconds 120
}

# ---------------------------------------------------------------------------
# Misc helpers
# ---------------------------------------------------------------------------
function Write-Utf8NoBom([string]$path, [string]$text) {
  [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

function Set-ClipboardText([string]$text) {
  Set-Clipboard -Value $text
  Start-Sleep -Milliseconds 80
}

function Open-ProfilePicker {
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'P')
  Start-Sleep -Milliseconds 350
}

# Click the top-bar gear and confirm the settings surface replaced the terminal
# view (left panel region hash changes). Retries a lost click when an external
# window briefly stole focus and records the retry in diagnostics.
function Open-Settings {
  $e = $script:E2E
  for ($attempt = 1; $attempt -le 4; $attempt++) {
    if ($null -ne (Find-E2EUiaId -Id "settings-nav-general" -TimeoutMs 150)) {
      # Settings opened (possibly on a previous attempt whose 300ms probe
      # timed out). A fresh open shows the default General page, so keep the
      # active-page tracker in sync or Open-SettingsPage "general" would
      # compare identical region hashes and fail.
      if ($null -eq $script:E2ESettingsActivePage -or $script:E2ESettingsActivePage -eq "") {
        $script:E2ESettingsActivePage = "general"
      }
      return
    }
    $gear = Find-E2EUiaId -Id "open-global" -TimeoutMs 400
    if ($null -ne $gear) {
      $pt = Get-E2EUiaPoint -Id "open-global" -TimeoutMs 500
    } else {
      $L = Get-UiLayout
      $pt = @{ X = $L.TopBar.Gear.X; Y = $L.TopBar.Gear.Y }
    }
    Click-Rel $pt.X $pt.Y
    Start-Sleep -Milliseconds 700
    if ($null -ne (Find-E2EUiaId -Id "settings-nav-general" -TimeoutMs 300)) {
      if ($null -eq $script:E2ESettingsActivePage -or $script:E2ESettingsActivePage -eq "") {
        $script:E2ESettingsActivePage = "general"
      }
      return
    }
    $e.FocusRetries++
    Write-Diag "Open-Settings click did not open settings (attempt $attempt); retrying"
  }
  Fail "settings did not open after gear clicks"
}

# Switch to a settings category by its stable accessibility id and confirm the
# content surface changed (retries a lost click, recording the retry).
function Open-SettingsPage {
  param([string]$PageKey, [int]$Attempts = 3)
  $e = $script:E2E
  if ($script:E2ESettingsActivePage -eq $PageKey) { return }
  $navId = "settings-nav-$PageKey"
  $probeX = 360
  $probeY = 55
  $probeW = 760
  $probeH = 280
  for ($attempt = 1; $attempt -le $Attempts; $attempt++) {
    $nav = Wait-E2EUiaId -Id $navId -TimeoutMs 3000
    if ($null -eq $nav) { Fail "settings nav item not found: $navId" }
    $pt = Get-E2EUiaPoint -Id $navId -TimeoutMs 1000
    $before = Get-RegionHash $probeX $probeY $probeW $probeH
    Click-Rel $pt.X $pt.Y
    Start-Sleep -Milliseconds 420
    $after = Get-RegionHash $probeX $probeY $probeW $probeH
    if ($after -ne $before) {
      $script:E2ESettingsActivePage = $PageKey
      return
    }
    $e.FocusRetries++
    Write-Diag "settings page click '$PageKey' did not change content (attempt $attempt); retrying"
    Ensure-Foreground
    Start-Sleep -Milliseconds 220
  }
  Fail "settings page '$PageKey' did not open after clicks"
}

# Shared status-bar recording toggle check (status-recording segment owned by
# the builtin logging plugin; clicks run Core plugin.action with source=gui).
# Pass the segment point explicitly so coordinates stay centralized.
function Test-StatusRecordingToggle {
  param(
    [string]$SessionId,
    [string]$Marker,
    [hashtable]$Point = $null,
    [string]$ShotPrefix = ""
  )
  $L = Get-UiLayout
  $livePoint = Get-StatusSegmentPoint -Id "status-recording" -Fallback $null
  if ($null -ne $livePoint) { $Point = $livePoint }
  if ($null -eq $Point) { $Point = $L.StatusBar.Record }
  $recBefore = Invoke-Cli @("session", "logging", $SessionId)
  Check (-not $recBefore.data.recording) "recording is off before clicking status-bar toggle"
  $recOn = Click-Until -Point $Point -Attempts 3 -TimeoutMs 3500 -What "status-bar recording on" -Cond {
    $r = Invoke-Cli @("session", "logging", $SessionId)
    if ($r.data.recording -eq $true) { $r } else { $null }
  }
  Check ($null -ne $recOn) "status-bar recording toggle starts live recording"
  Shot ($ShotPrefix + "recording-on")
  Click-Rel $L.Terminal.Focus.X $L.Terminal.Focus.Y
  Start-Sleep -Milliseconds 150
  Type-Ascii "echo $Marker"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $SessionId, "--text", $Marker, "--timeout-ms", "1200", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "recorded marker rendered" | Out-Null
  $recOff = Click-Until -Point $Point -Attempts 3 -TimeoutMs 3500 -What "status-bar recording off" -Cond {
    $r = Invoke-Cli @("session", "logging", $SessionId)
    if ($r.data.recording -eq $false) { $r } else { $null }
  }
  Check ($null -ne $recOff) "status-bar recording toggle stops live recording"
  $null = Wait-Until {
    $hit = $false
    if (Test-Path -LiteralPath $script:E2E.LogsDir) {
      foreach ($f in Get-ChildItem -LiteralPath $script:E2E.LogsDir -File -ErrorAction SilentlyContinue) {
        if ((Get-Content -LiteralPath $f.FullName -Raw -ErrorAction SilentlyContinue) -match [regex]::Escape($Marker)) { $hit = $true }
      }
    }
    if ($hit) { $true } else { $null }
  } 5000 "recorded marker written to session log"
  Pass "recording toggle writes real session output to the safe log directory"
  Shot ($ShotPrefix + "recording-off")
}

# ---------------------------------------------------------------------------
# Centralized UI geometry
# ---------------------------------------------------------------------------
# All coordinates are client-relative pixels for the default 1440x900 frameless
# window. Keep GUI chrome constants in sync with:
#   apps/gui/src/gpu_app/topbar.rs, status_bar.rs, bottom.rs, picker.rs,
#   settings_view.rs, connections.rs, connection_dialogs.rs, term_menu.rs
# The top bar no longer carries a command-bar toggle; the bottom dock toggle
# lives in the bottom-right status bar as a plugin-contributed segment.
function Get-TopPlusX([int]$TabCount) {
  # New default tab button (38px wide) sits right after the tabs.
  return $TabCount * 190 + 19
}

function Get-TopPickerX([int]$TabCount) {
  # Profile picker button (38px wide) sits right after the + button.
  return $TabCount * 190 + 38 + 19
}

# Live UIA center of a status-bar action segment (falls back to the static
# layout table when the segment is not currently rendered/found).
function Get-StatusSegmentPoint {
  param([string]$Id, [hashtable]$Fallback = $null, [int]$TimeoutMs = 500)
  $el = Find-E2EUiaId -Id $Id -TimeoutMs $TimeoutMs
  if ($null -ne $el) {
    $r = Get-E2EUiaRect $el
    if ($null -ne $r) {
      return @{ X = [int]($r.X + $r.W / 2); Y = [int]($r.Y + $r.H / 2) }
    }
  }
  return $Fallback
}

function Get-BottomDockTogglePoint {
  $L = Get-UiLayout
  $live = Get-StatusSegmentPoint -Id "status-dock-toggle" -Fallback $null
  if ($null -ne $live) { return $live }
  if ($L.StatusBar.Segments.ContainsKey("dock-toggle")) {
    return $L.StatusBar.Segments["dock-toggle"]
  }
  return $L.TopBar.BottomDockToggle
}

function Get-UiLayout {
  $w = [int]$script:E2E.Width
  $h = [int]$script:E2E.Height

  # --- top bar: [tabs...] [+] ... [select profile pill] [settings pill] [win controls] ---
  # Right cluster uses capsules; UIA ids are preferred and this table is only a
  # fallback when accessibility lookup is unavailable.
  $topWinControlsW = 138
  $topGearW = 42
  $topRowY = 19
  $topGearX = [int]($w - $topWinControlsW - ($topGearW / 2))

  # --- status bar: right-aligned action segments; last entry is rightmost ---
  # Strict left -> right order (status_bar.rs):
  #   [plugin more (when present)] -> [dock toggle] -> [record] -> [reconnect]
  # Segments are content+padding sized (~84/70/70 px at 100% zoom).
  $statusH = 26
  $statusY = [int]($h - ($statusH / 2))
  $statusSegments = @(
    @{ Name = "dock-toggle"; Width = 84 },
    @{ Name = "record"; Width = 70 },
    @{ Name = "reconnect"; Width = 70 }
  )
  $segmentPositions = @{}
  $cursorX = $w
  for ($i = $statusSegments.Count - 1; $i -ge 0; $i--) {
    $seg = $statusSegments[$i]
    $cursorX = $cursorX - [int]$seg.Width
    $segmentPositions[$seg.Name] = @{ X = [int]($cursorX + ($seg.Width / 2)); Y = $statusY }
  }
  $statusOrder = @($statusSegments | ForEach-Object { $_.Name })

  # --- bottom command dock (base default height 108 at 100%; scales with rem) ---
  $scale = 1.0
  $defaultBottomH = [int](108 * $scale)
  $cardTop = $h - $statusH - $defaultBottomH
  $quickChipY = $cardTop + [int]((4 + 16) * $scale)
  $quickChipX = [int]((12 + 16) * $scale)

  # --- terminal context menu (anchored at right-click point) ---
  # Rows are 36 base px high with 2 base px gap, padding 4 -> first center ~25.
  $termMenu = @{
    X = 600
    Y = 300
    ItemXOffset = 90
    FirstCenter = 25
    RowHeight = 44
  }

  # --- connection selector (picker): shared Dialog Top (width overlay 520 rem) ---
  # card top = top bar (38), body padding y 20, search 36, gap 8,
  # group header 30, row 44 (all scaled by $scale); no open-folder footer.
  $pickerW = [int](520 * $scale)
  $pickerLeft = [int](($w - $pickerW) / 2)
  $pickerMaxH = [int](720 * $scale)
  $pickerHeaderH = [int](30 * $scale)
  $pickerRow = @{ X = [int]($w / 2); Y = [int](38 + (20 + 36 + 8 + 30 + 22) * $scale) }

  # --- settings navigation (y centers for the 1440x900 compact density) ---
  # Nav rows: 34px high + 1px gap, top padding 20 below the 38px top bar.
  # Twelve categories (docs/12 §4): General (Basic / About tabs), Appearance,
  # Connections, Terminal, Config sync, Hotkeys, Plugins, Config file, Logging,
  # Highlights, Quick commands, MCP. Vault / Shell / SSH / standalone About
  # placeholders were removed. UIA ids are used for navigation.
  $settingsNav = @{
    X = 100
    general = 75
    appearance = 110
    connections = 145
    terminal = 180
    "config-sync" = 215
    hotkeys = 250
    mcp = 285
    plugins = 320
    "config-file" = 355
    logging = 390
    highlights = 425
    "quick-commands" = 460
  }
  # Content column: nav 222 + max width 820 with 32px horizontal padding.
  # Controls are right-aligned at content right (1010); normal column 320
  # (center 850), wide column 400 (center 810), toggles right-inset 19 (991).
  $settingsContentLeft = 222 + 32
  $settingsContentRight = 222 + 820 - 32
  $settingsControlX = $settingsContentRight - 160
  $settingsWideControlX = $settingsContentRight - 200
  $settingsToggleX = $settingsContentRight - 19
  $settingsDropdown = @{
    TriggerHeight = 34
    RowHeight = 34
    OffsetY = 4
    Border = 1
    Padding = 4
  }
  # Page control centers (derived from the 1440x900 compact layout; row heights
  # follow docs/12-ui-design.md: title 30+16, FormRow min 48/py8, section 22+24+8).
  # General page (former Application + Window): language, density, UI font,
  # UI size, restore layout; all rows carry descriptions (56px pitch).
  $settingsGeneral = @{
    LanguageSelect = @{ X = $settingsControlX; Y = 132 }
    DensityCompact = @{ X = 675; Y = 188 }
    DensityCozy = @{ X = 810; Y = 188 }
    DensityComfortable = @{ X = 944; Y = 188 }
    UiFont = @{ X = $settingsWideControlX; Y = 244 }
    UiSize = @{ X = $settingsControlX; Y = 300 }
    RestoreLayout = @{ X = $settingsToggleX; Y = 356 }
  }
  # Appearance page: outer TabStrip (Font / Color scheme) sits below the title
  # and shifts both tabs' content down by 56px. Font tab controls below are
  # the former appearance page controls shifted by that tab strip.
  $settingsAppearance = @{
    TabFont = @{ X = 272; Y = 124 }
    TabColors = @{ X = 342; Y = 124 }
    FontFamily = @{ X = $settingsWideControlX; Y = 185 }
    FontSize = @{ X = $settingsWideControlX; Y = 235 }
    Ligatures = @{ X = $settingsToggleX; Y = 284 }
    Fallback = @{ X = $settingsWideControlX; Y = 336 }
    LineHeight = @{ X = $settingsControlX; Y = 392 }
  }
  $settingsTerminal = @{
    ScrollOnInput = @{ X = $settingsToggleX; Y = 186 }
    ScrollOnOutput = @{ X = $settingsToggleX; Y = 242 }
    RightClick = @{ X = $settingsControlX; Y = 349 }
    PasteMiddle = @{ X = $settingsToggleX; Y = 399 }
    CopyOnSelect = @{ X = $settingsToggleX; Y = 503 }
  }
  # Color scheme tab inside Appearance (no duplicate page title; shifted down
  # by the outer Appearance TabStrip).
  $settingsColors = @{
    ModeAuto = @{ X = 675; Y = 185 }
    ModeDark = @{ X = 810; Y = 185 }
    ModeLight = @{ X = 944; Y = 185 }
    TabDark = @{ X = 290; Y = 390 }
    TabLight = @{ X = 370; Y = 390 }
    Search = @{ X = 400; Y = 442 }
    FirstDarkCard = @{ X = 554; Y = 556 }
  }
  $settingsHotkeys = @{
    Search = @{ X = 420; Y = 121 }
    AddFirstRow = @{ X = 984; Y = 174 }
    # Configured chip (112px) precedes the built-in default chip and add chip.
    RemoveFirstConfigured = @{ X = 838; Y = 174 }
  }
  # Config file page: editor fills the remaining window height; footer is
  # anchored at the bottom (open-folder path field + save button).
  $settingsConfigFile = @{
    Editor = @{ X = 500; Y = 320 }
    OpenFolder = @{ X = 800; Y = 863 }
    Save = @{ X = 955; Y = 863 }
  }
  # Config sync keeps only an info card (the config-folder entry moved to the
  # top-bar help popover).

  # --- legacy top-bar help popover geometry removed; help lives in About page ---
  $helpOverlay = @{
    Panel = @{ X = 0; Y = 0; W = 0; H = 0 }
    Github = @{ X = 0; Y = 0 }
    Issues = @{ X = 0; Y = 0 }
    Folder = @{ X = 0; Y = 0 }
  }

  # --- settings -> plugins page (measured on 1440x900 compact layout) ---
  # Row 1 (command-bar) top = 113, height 116, gap 8; toggle center = row top
  # + 20, right-aligned at inner content right - 14 - 19.
  $pluginsToggleX = $settingsContentRight - 14 - 19
  $settingsPlugins = @{
    ToggleX = $pluginsToggleX
    CommandBarToggle = @{ X = $pluginsToggleX; Y = 152 }
    LoggingToggle = @{ X = $pluginsToggleX; Y = 252 }
  }

  # --- settings -> connections page ---
  $connNavW = 222
  $connPad = 20
  $connContentLeft = $connNavW + $connPad
  $connContentW = [Math]::Min(700, $w - $connNavW - 2 * $connPad)
  $connListRight = $connContentLeft + $connContentW
  $connections = @{
    Filter = @{ X = [int]($connContentLeft + 260); Y = 110 }
    NewButton = @{ X = [int]($connListRight - 37); Y = 110 }
    RowX = 420
    FirstRowY = 202
    RowHeight = 40
    ActionRightInset = 12
    ActionGap = 2
    ActionWidth = 26
    DeleteConfirm = @{ X = [int]($w / 2 + 135); Y = [int](($h - 176) / 2 + 99) }
    ListRegion = @{ X = 250; Y = 140; W = 640; H = 300 }
    ContentLeft = $connContentLeft
    ContentWidth = $connContentW
    ListRight = $connListRight
  }

  # --- quick command add/edit dialog (shared Dialog Medium; use UIA ids) ---
  $dlgW = [int](640 * $scale)
  $dlgLeft = [int](($w - $dlgW) / 2)
  $dlgTop = [int](($h - 420) / 2)
  $quickDialog = @{
    NameField = @{ X = [int]($w / 2); Y = $dlgTop + 150 }
    CommandField = @{ X = [int]($w / 2); Y = $dlgTop + 290 }
  }

  # --- quick-connect dialogs (top-centered Tabby floating cards) ---
  $quickConnect = @{
    PasswordDialog = @{ X = [int](($w - 420) / 2); Y = 38; W = 420 }
    BaudDialog = @{ X = [int](($w - 340) / 2); Y = 38; W = 340 }
  }

  return @{
    Width = $w
    Height = $h
    TopBar = @{
      RowY = $topRowY
      Gear = @{ X = $topGearX; Y = $topRowY }
    }
    Help = $helpOverlay
    StatusBar = @{
      Height = $statusH
      Y = $statusY
      Order = $statusOrder
      Segments = $segmentPositions
      DockToggle = $segmentPositions["dock-toggle"]
      Reconnect = $segmentPositions["reconnect"]
      Record = $segmentPositions["record"]
    }
    BottomDock = @{
      DefaultHeight = $defaultBottomH
      CardTop = $cardTop
      QuickChipY = $quickChipY
      FirstChip = @{ X = $quickChipX; Y = $quickChipY }
      SecondChip = @{ X = 12 + 57 + 8 + 40; Y = $quickChipY }
      AddButton = @{ X = $w - 29; Y = $quickChipY }
      Resizer = @{ X = 700; Y = $cardTop + 2 }
      DragTargetY = $h - $statusH - 224
    }
    Terminal = @{
      Focus = @{ X = 620; Y = 320 }
      Menu = $termMenu
    }
    Picker = @{
      Width = $pickerW
      Left = $pickerLeft
      MaxHeight = $pickerMaxH
      HeaderHeight = $pickerHeaderH
      Row = $pickerRow
    }
    Settings = @{
      NavX = $settingsNav.X
      Nav = $settingsNav
      ContentLeft = $settingsContentLeft
      ContentRight = $settingsContentRight
      ControlX = $settingsControlX
      WideControlX = $settingsWideControlX
      ToggleX = $settingsToggleX
      Dropdown = $settingsDropdown
      General = $settingsGeneral
      Appearance = $settingsAppearance
      Terminal = $settingsTerminal
      Colors = $settingsColors
      Hotkeys = $settingsHotkeys
      ConfigFile = $settingsConfigFile
      Plugins = $settingsPlugins
    }
    Connections = $connections
    QuickDialog = $quickDialog
    QuickConnect = $quickConnect
    Toast = @{ X = $w - 380; Y = $h - 82; W = 370; H = 46 }
    # Top-center region over the transparent top-floating dialogs (password /
    # baud), away from the terminal prompt text, used to detect open/close.
    TopDialogProbe = @{ X = [int]($w / 2 - 190); Y = 58; W = 220; H = 90 }
    # Right-center clear region used to prove the SSH password dialog is the
    # top floating card (not a centered modal with scrim); avoids both the
    # centered connecting placeholder card and the top dialog.
    CenterProbe = @{ X = [int]($w * 0.75); Y = [int]($h / 2 - 60); W = 200; H = 100 }
    Probe = @{ X = $w - 220; Y = 60; W = 120; H = 80 }
  }
}

# Anchored select dropdown option center: attached directly below the trigger
# (same width), offset 4px, 1px border + 4px padding, 34px rows.
function Get-SettingsDropdownOptionPoint {
  param([hashtable]$Trigger, [int]$Index = 0)
  $D = (Get-UiLayout).Settings.Dropdown
  $y = $Trigger.Y + ($D.TriggerHeight / 2) + $D.OffsetY + $D.Border + $D.Padding + ($D.RowHeight / 2) + ($Index * $D.RowHeight)
  return @{ X = [int]$Trigger.X; Y = [int]$y }
}

function Get-ConnectionRowPoint {
  param([int]$RowIndex = 0, [string]$Action = "row")
  $L = Get-UiLayout
  $C = $L.Connections
  $y = $C.FirstRowY + $RowIndex * $C.RowHeight
  $x = $C.RowX
  if ($Action -ne "row") {
    $right = $C.ListRight - $C.ActionRightInset
    $slot = 0
    switch ($Action) {
      "del" { $slot = 0 }
      "dup" { $slot = 1 }
      "edit" { $slot = 2 }
      "play" { $slot = 3 }
      "default" { $slot = 4 }
      default { $slot = 0 }
    }
    $centerOffset = ($C.ActionWidth / 2) + ($slot * ($C.ActionWidth + $C.ActionGap))
    $x = [int]($right - $centerOffset)
  }
  return @{ X = [int]$x; Y = [int]$y }
}
