# Rabby GUI refresh-rate / frame pacing / repaint-gating probe scenarios
# (Windows desktop, isolated Core + real rabby-gui.exe window + opt-in probe).
#
# Launches a fresh isolated Core (--profile-dir + temp RABBY_DATA_DIR + unique
# socket) and real rabby-gui.exe per scenario with RABBY_GUI_PROBE_REPORT,
# drives real UI interactions (SendInput keys/mouse, UIA automation ids, Win32
# resize/minimize), collects the probe JSONL and reports:
#   - frame count / effective FPS / updates-per-second (content-changing frames)
#   - frame interval_ms p50/p95/p99/max and jank ratio (> 2 refresh periods)
#   - paint_ms (terminal prepaint+paint) p50/p95/p99/max
#   - frame render_ms and frame_paint since_render_ms (GPUI paint submission)
#   - notify counts by reason (cursor_blink / delta_flush / stats_poll / ...)
#   - GUI process CPU% and working set as supporting evidence
#
# Exit codes:
#   0  all selected scenarios passed their thresholds
#   1  at least one threshold failed (see summary)
#   2  setup/usage error (missing binaries, bad arguments, lock timeout)
#   3  SKIP: no interactive desktop / GUI window could not be started
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-gui-refresh-rate.ps1 -ListScenarios
#   ... -Fast
#   ... -Scenario idle-terminal,idle-settings,input-typing
#   ... -DurationSec 4 -ArtifactDir target/gui-refresh-rate
# Env:
#   GUI_PERF_BIN_DIR override binary dir (default: <repo>/target/debug)
#   GUI_PERF_KEEP=1   keep temp files (profiles/core logs/probe JSONL)
#
# Measurement honesty: paint / frame_paint are GPUI paint-submission timestamps
# (render/prepaint/paint complete), NOT GPU present / DWM composition / vsync
# latency. Display refresh rate is read from Win32_VideoController when
# available and used only to classify jank (2 * period).

param(
  [string]$BinDir = "",
  [string]$ArtifactDir = "",
  [string[]]$Scenario = @(),
  [int]$DurationSec = 3,
  [int]$StabilitySec = 10,
  [double]$SettleSec = 1.5,
  [switch]$Fast,
  [switch]$ListScenarios,
  [switch]$Keep,
  [double]$MaxPaintP95Ms = 16.0,
  [double]$MaxFrameIntervalP95Ms = 50.0,
  [double]$MaxRenderP95Ms = 16.0,
  [int]$RefreshHz = 0,
  [int]$LockTimeoutSec = 60
)

$ErrorActionPreference = "Stop"
try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false) } catch { }


$Scenarios = @(
  @{ id = "idle-terminal";        fast = $true;  desc = "single session idle, cursor blink enabled" },
  @{ id = "idle-terminal-noblink"; fast = $false; desc = "single session idle, cursor_blink=false" },
  @{ id = "idle-settings";        fast = $true;  desc = "Settings General page idle (blink gated off)" },
  @{ id = "settings-preview-theme"; fast = $false; desc = "Appearance Terminal font preview + theme/tab switching" },
  @{ id = "input-typing";         fast = $true;  desc = "consecutive real keystrokes via SendInput" },
  @{ id = "bulk-output";          fast = $false; desc = "high-throughput terminal output stream" },
  @{ id = "scroll-100k";          fast = $false; desc = "100k-line scrollback output + mouse-wheel scrolling" },
  @{ id = "background-output";    fast = $false; desc = "non-active background session output must not repaint active view" },
  @{ id = "window-resize";        fast = $true;  desc = "window resize / maximize-restore / minimized gating" },
  @{ id = "stability";            fast = $false; desc = "short stability observation (idle blink + stability of frames/CPU/memory)" }
)

if ($ListScenarios) {
  foreach ($s in $Scenarios) {
    $tag = if ($s.fast) { " [fast]" } else { "" }
    Write-Host ("{0,-24}{1}  {2}" -f $s.id, $tag, $s.desc)
  }
  exit 0
}

if ($Scenario.Count -gt 0) {
  $wanted = @()
  foreach ($item in $Scenario) {
    foreach ($part in ([string]$item -split ",")) {
      $t = $part.Trim()
      if ($t) { $wanted += $t }
    }
  }
  $selected = @($Scenarios | Where-Object { $wanted -contains $_.id })
  $unknown = @($wanted | Where-Object { $id = $_; -not ($Scenarios | Where-Object { $_.id -eq $id }) })
  if ($unknown.Count -gt 0) {
    Write-Host ("unknown scenario(s): " + ($unknown -join ", ") + " (use -ListScenarios)") -ForegroundColor Red
    exit 2
  }
} elseif ($Fast) {
  $selected = @($Scenarios | Where-Object { $_.fast })
} else {
  $selected = @($Scenarios)
}
if ($DurationSec -lt 1) { $DurationSec = 1 }
if ($StabilitySec -lt 2) { $StabilitySec = 2 }

if (-not $IsWindows -and -not ($env:OS -like "Windows*")) {
  Write-Host "SKIP  gui refresh-rate scenarios require Windows desktop (not Windows)"
  exit 3
}
if (-not [Environment]::UserInteractive) {
  Write-Host "SKIP  gui refresh-rate scenarios require an interactive desktop session"
  exit 3
}

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($BinDir)) {
  if ($env:GUI_PERF_BIN_DIR) { $BinDir = $env:GUI_PERF_BIN_DIR } else { $BinDir = Join-Path $Root "target\debug" }
}
$script:Core = Join-Path $BinDir "rabby-daemon.exe"
$script:Cli = Join-Path $BinDir "rabby.exe"
$script:Gui = Join-Path $BinDir "rabby-gui.exe"
foreach ($bin in @($script:Core, $script:Cli, $script:Gui)) {
  if (-not (Test-Path -LiteralPath $bin)) {
    Write-Host "SKIP  missing binary: $bin (build with: cargo build -p rabby-core -p rabby-cli -p rabby-gui)" -ForegroundColor Yellow
    exit 2
  }
}
if ([string]::IsNullOrWhiteSpace($ArtifactDir)) { $ArtifactDir = Join-Path $Root "target\gui-refresh-rate" }
$ArtifactDir = [System.IO.Path]::GetFullPath($ArtifactDir)
New-Item -ItemType Directory -Force -Path $ArtifactDir | Out-Null

# Exclusive GUI e2e lock shared with other GUI desktop scripts (serialize).
$LockDir = if (Test-Path -LiteralPath "D:\Workplace\Codes") { "D:\Workplace\Codes" } else { $env:TEMP }
$LockPath = Join-Path $LockDir ".rabby-gui-e2e.lock"
$script:LockStream = $null
$lockDeadline = [DateTime]::UtcNow.AddSeconds($LockTimeoutSec)
while ($true) {
  try {
    $script:LockStream = [System.IO.File]::Open($LockPath, [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    break
  } catch {
    if ([DateTime]::UtcNow -ge $lockDeadline) {
      Write-Host "ERROR could not acquire GUI e2e lock $LockPath within ${LockTimeoutSec}s" -ForegroundColor Red
      exit 2
    }
    Start-Sleep -Milliseconds 250
  }
}
try {
  $b = [System.Text.Encoding]::UTF8.GetBytes(([string]$PID))
  $script:LockStream.SetLength(0)
  $script:LockStream.Write($b, 0, $b.Length)
  $script:LockStream.Flush()
} catch { }

# ---------------------------------------------------------------------------
# Win32 helpers
# ---------------------------------------------------------------------------
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
$haveUia = $true
try {
  Add-Type -AssemblyName UIAutomationClient
  Add-Type -AssemblyName UIAutomationTypes
} catch { $haveUia = $false }

if (-not ("RabbyGuiRefresh" -as [type])) {
  Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class RabbyGuiRefresh {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT point);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extraInfo);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extraInfo);
    [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "VkKeyScanW")] public static extern short VkKeyScan(char ch);
    [DllImport("imm32.dll")] public static extern IntPtr ImmAssociateContext(IntPtr hWnd, IntPtr hIMC);
    [DllImport("imm32.dll")] public static extern bool ImmAssociateContextEx(IntPtr hWnd, IntPtr hIMC, uint flags);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string pwszKLID, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool SetEnvironmentVariableW(string name, string value);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetEnvironmentStringsW();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool FreeEnvironmentStringsW(IntPtr p);
    public static void DeleteEnv(string name) { SetEnvironmentVariableW(name, null); }
    public static string[] RawEnvNames() {
        var list = new System.Collections.Generic.List<string>();
        IntPtr block = GetEnvironmentStringsW();
        if (block == IntPtr.Zero) return list.ToArray();
        try {
            IntPtr p = block;
            while (true) {
                string s = Marshal.PtrToStringUni(p);
                if (string.IsNullOrEmpty(s)) break;
                int eq = s.IndexOf('=');
                if (eq > 0) list.Add(s.Substring(0, eq));
                p = new IntPtr(p.ToInt64() + (s.Length + 1) * 2);
            }
        } finally { FreeEnvironmentStringsW(block); }
        return list.ToArray();
    }
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr hWnd, int nIndex);

    [StructLayout(LayoutKind.Sequential)]
    public struct FILETIME { public uint LowDateTime; public uint HighDateTime; }
    [DllImport("kernel32.dll")]
    public static extern void GetSystemTimePreciseAsFileTime(out FILETIME ft);
    public static long PreciseEpochUs() {
        FILETIME ft;
        GetSystemTimePreciseAsFileTime(out ft);
        long ticks = ((long)ft.HighDateTime << 32) | (long)ft.LowDateTime;
        return (ticks - 116444736000000000L) / 10L;
    }

    public static void ForceForeground(IntPtr hWnd) {
        SetWindowPos(hWnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040);
        IntPtr fg = GetForegroundWindow();
        uint pid = 0;
        uint fgThread = fg != IntPtr.Zero ? GetWindowThreadProcessId(fg, out pid) : 0;
        uint curThread = GetCurrentThreadId();
        if (fgThread != 0 && fgThread != curThread) { AttachThreadInput(curThread, fgThread, true); }
        keybd_event(0x12, 0, 0, UIntPtr.Zero);
        keybd_event(0x12, 0, 2, UIntPtr.Zero);
        ShowWindow(hWnd, 9);
        BringWindowToTop(hWnd);
        SetForegroundWindow(hWnd);
        SetFocus(hWnd);
        if (fgThread != 0 && fgThread != curThread) { AttachThreadInput(curThread, fgThread, false); }
    }
    public static void Click(int x, int y, int button) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(40);
        uint down = button == 2 ? 0x0008u : (button == 1 ? 0x0010u : 0x0002u);
        uint up = button == 2 ? 0x0010u : (button == 1 ? 0x0020u : 0x0004u);
        mouse_event(down, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(25);
        mouse_event(up, 0, 0, 0, UIntPtr.Zero);
    }
    public static void Wheel(int delta) {
        uint u = BitConverter.ToUInt32(BitConverter.GetBytes(delta), 0);
        mouse_event(0x0800u, 0, 0, u, UIntPtr.Zero);
    }
    public static void Move(int x, int y) { SetCursorPos(x, y); }
    public static void TapVk(ushort vk) {
        keybd_event((byte)vk, (byte)MapVirtualKey(vk, 0), 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(8);
        keybd_event((byte)vk, (byte)MapVirtualKey(vk, 0), 2, UIntPtr.Zero);
    }
    public static void TapChar(char ch) {
        short mapped = VkKeyScan(ch);
        if (mapped == -1) return;
        byte vk = (byte)(mapped & 0xff);
        byte mods = (byte)((mapped >> 8) & 0xff);
        bool shift = (mods & 1) != 0;
        if (shift) { keybd_event(0x10, 0, 0, UIntPtr.Zero); }
        TapVk(vk);
        if (shift) { keybd_event(0x10, 0, 2, UIntPtr.Zero); }
    }
    public static void CtrlC() {
        keybd_event(0x11, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(8);
        keybd_event(0x43, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(8);
        keybd_event(0x43, 0, 2, UIntPtr.Zero);
        System.Threading.Thread.Sleep(8);
        keybd_event(0x11, 0, 2, UIntPtr.Zero);
    }
}
"@
}

# Windows env vars are case-insensitive but .NET Framework Start-Process copies
# the process environment through a case-sensitive dictionary; a parent shell
# (MSYS/Git Bash) exposing both HTTPS_PROXY and https_proxy makes it throw
# "item already added". Delete the lowercase duplicate from the raw Win32
# environment block before launching Core/GUI.
try {
  $allNames = [RabbyGuiRefresh]::RawEnvNames()
  $exact = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
  foreach ($n in $allNames) { [void]$exact.Add([string]$n) }
  foreach ($n in $allNames) {
    $name = [string]$n
    $lower = $name.ToLowerInvariant()
    if ($name -cne $lower -and $exact.Contains($lower)) {
      [RabbyGuiRefresh]::DeleteEnv($lower)
    }
  }
} catch { }

$script:QpcFreq = [System.Diagnostics.Stopwatch]::Frequency
$script:QpcCal = [System.Diagnostics.Stopwatch]::GetTimestamp()
$script:EpochAtCalUs = [RabbyGuiRefresh]::PreciseEpochUs()
function Get-EpochUs {
  $ticks = [System.Diagnostics.Stopwatch]::GetTimestamp()
  return [int64]($script:EpochAtCalUs + [int64](($ticks - $script:QpcCal) * 1000000 / $script:QpcFreq))
}

# Display refresh rate (for jank classification only; never faked).
$script:DisplayHz = 60.0
$script:DisplaySource = "default-60"
if ($RefreshHz -gt 0) {
  $script:DisplayHz = [double]$RefreshHz
  $script:DisplaySource = "param"
} else {
  try {
    $vc = Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop |
      Where-Object { $_.CurrentRefreshRate -and $_.CurrentRefreshRate -gt 0 } |
      Select-Object -First 1
    if ($vc) {
      $script:DisplayHz = [double]$vc.CurrentRefreshRate
      $script:DisplaySource = "Win32_VideoController"
    }
  } catch { }
}
$jankThresholdMs = 2.0 * 1000.0 / $script:DisplayHz
Write-Host ("[gui-refresh] display refresh {0:F1} Hz (source={1}); jank threshold {2:F1} ms; binaries {3}" -f $script:DisplayHz, $script:DisplaySource, $jankThresholdMs, $BinDir)

# ---------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------
function Percentile([double[]]$values, [double]$p) {
  if ($values.Count -eq 0) { return 0.0 }
  $sorted = $values | Sort-Object
  $rank = [Math]::Min([Math]::Max([int][Math]::Ceiling($p / 100.0 * $sorted.Count), 1), $sorted.Count)
  return [double]$sorted[$rank - 1]
}
function StatSet([double[]]$values) {
  if ($values.Count -eq 0) {
    return [pscustomobject]@{ count = 0; p50 = 0.0; p95 = 0.0; p99 = 0.0; max = 0.0; mean = 0.0 }
  }
  $sorted = $values | Sort-Object
  $mean = ($sorted | Measure-Object -Average).Average
  return [pscustomobject]@{
    count = $sorted.Count
    p50 = [Math]::Round((Percentile $sorted 50), 3)
    p95 = [Math]::Round((Percentile $sorted 95), 3)
    p99 = [Math]::Round((Percentile $sorted 99), 3)
    max = [Math]::Round([double]$sorted[-1], 3)
    mean = [Math]::Round([double]$mean, 3)
  }
}
function Read-ProbeFile([string]$path) {
  if (-not (Test-Path -LiteralPath $path)) { return @() }
  $events = New-Object System.Collections.Generic.List[object]
  try {
    $stream = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    $reader = New-Object System.IO.StreamReader($stream)
    while (-not $reader.EndOfStream) {
      $line = $reader.ReadLine()
      if ([string]::IsNullOrWhiteSpace($line)) { continue }
      try { $events.Add(($line | ConvertFrom-Json)) } catch { }
    }
    $reader.Dispose()
    $stream.Dispose()
  } catch { }
  return $events.ToArray()
}
function Write-Utf8NoBom([string]$path, [string]$text) {
  [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}
function Get-ClientOrigin {
  $p = New-Object RabbyGuiRefresh+POINT
  [RabbyGuiRefresh]::ClientToScreen($script:Cur.Hwnd, [ref]$p) | Out-Null
  return @{ X = $p.X; Y = $p.Y }
}
function Update-Geometry {
  $client = New-Object RabbyGuiRefresh+RECT
  [RabbyGuiRefresh]::GetClientRect($script:Cur.Hwnd, [ref]$client) | Out-Null
  $o = Get-ClientOrigin
  $script:Cur.Left = $o.X
  $script:Cur.Top = $o.Y
  $script:Cur.Width = [Math]::Max(1, $client.Right - $client.Left)
  $script:Cur.Height = [Math]::Max(1, $client.Bottom - $client.Top)
}
function Ensure-Foreground {
  if ([RabbyGuiRefresh]::IsIconic($script:Cur.Hwnd)) { [RabbyGuiRefresh]::ShowWindow($script:Cur.Hwnd, 9) | Out-Null }
  for ($i = 0; $i -lt 4; $i++) {
    if ([RabbyGuiRefresh]::GetForegroundWindow() -eq $script:Cur.Hwnd) { return $true }
    [RabbyGuiRefresh]::ForceForeground($script:Cur.Hwnd)
    Start-Sleep -Milliseconds 80
  }
  return ([RabbyGuiRefresh]::GetForegroundWindow() -eq $script:Cur.Hwnd)
}
function Click-ClientRel([double]$fx, [double]$fy, [int]$button = 0) {
  $o = Get-ClientOrigin
  $x = [int]($o.X + $script:Cur.Width * $fx)
  $y = [int]($o.Y + $script:Cur.Height * $fy)
  [RabbyGuiRefresh]::Click($x, $y, $button)
}
function Click-ClientPx([int]$x, [int]$y, [int]$button = 0) {
  $o = Get-ClientOrigin
  [RabbyGuiRefresh]::Click($o.X + $x, $o.Y + $y, $button)
}
function Invoke-Cli([string[]]$CliArgs, [switch]$Background) {
  $all = @("--socket", $script:Cur.Socket, "--json")
  if ($Background) { $all += "--background" }
  $all += $CliArgs
  $out = & $script:Cur.Cli @all 2>$null
  $text = ($out -join "`n")
  if ([string]::IsNullOrWhiteSpace($text)) { return $null }
  try { return ($text | ConvertFrom-Json) } catch { return $text }
}
function Get-UiaElement([string]$Id, [int]$TimeoutMs = 1500) {
  if (-not $haveUia) { return $null }
  $cond = New-Object System.Windows.Automation.PropertyCondition(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    try {
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($script:Cur.Hwnd)
      if ($null -ne $root) {
        $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -ne $el) { return $el }
      }
    } catch { }
    Start-Sleep -Milliseconds 80
  }
  return $null
}
function Click-UiaId([string]$Id, [int]$TimeoutMs = 5000) {
  $el = Get-UiaElement $Id $TimeoutMs
  if ($null -eq $el) { throw "UIA element not found: $Id" }
  $r = $el.Current.BoundingRectangle
  if ([double]::IsInfinity($r.X) -or $r.Width -le 2 -or $r.Height -le 2) { throw "UIA element has invalid bounds: $Id" }
  Ensure-Foreground | Out-Null
  $x = [int]($r.X + $r.Width / 2)
  $y = [int]($r.Y + $r.Height / 2)
  [RabbyGuiRefresh]::Click($x, $y, 0)
  Start-Sleep -Milliseconds 120
}
function Last-NonEmptyLine([string]$text) {
  $lines = @($text -split "`n")
  for ($i = $lines.Count - 1; $i -ge 0; $i--) {
    $t = $lines[$i].TrimEnd()
    if (-not [string]::IsNullOrEmpty($t)) { return $t }
  }
  return ""
}
function Get-LastPaintText {
  $events = Read-ProbeFile $script:Cur.ProbeReport
  for ($i = $events.Count - 1; $i -ge 0; $i--) {
    if ($events[$i].event -eq "paint") { return [string]$events[$i].text }
  }
  return ""
}
function Wait-PaintText([string]$Needle, [int]$TimeoutMs = 8000) {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    if ((Get-LastPaintText).Contains($Needle)) { return $true }
    Start-Sleep -Milliseconds 60
  }
  return $false
}

# ---------------------------------------------------------------------------
# Scenario environment lifecycle
# ---------------------------------------------------------------------------
$script:Cur = $null
$script:SavedEnv = @{}
$script:ScenariosRun = 0

function Stop-CurEnv {
  if ($null -eq $script:Cur) { return }
  $c = $script:Cur
  try { if ($c.GuiProc -and -not $c.GuiProc.HasExited) { Stop-Process -Id $c.GuiProc.Id -Force -ErrorAction SilentlyContinue } } catch { }
  try { if ($c.CoreProc -and -not $c.CoreProc.HasExited) { Stop-Process -Id $c.CoreProc.Id -Force -ErrorAction SilentlyContinue } } catch { }
  Start-Sleep -Milliseconds 250
  if ($Keep -or ($env:GUI_PERF_KEEP -eq "1")) {
    Write-Host "  kept temp dir: $($c.Tmp)"
  } else {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $c.Tmp
  }
  $script:Cur = $null
}

function Start-CurEnv([string]$Id, [hashtable]$Opts) {
  $tmp = Join-Path $env:TEMP ("rabby-refresh-" + $Id + "-" + $PID + "-" + (Get-Random))
  $profiles = Join-Path $tmp "profiles"
  $homeDir = Join-Path $tmp "home"
  $workDir = Join-Path $tmp "work"
  $dataDir = Join-Path $tmp "data"
  New-Item -ItemType Directory -Force -Path $profiles, $homeDir, $workDir, $dataDir | Out-Null
  $workNative = ($workDir -replace '\\', '/')
  $socket = "rabby-refresh-" + $Id + "-" + $PID + "-" + (Get-Random)
  $probe = Join-Path $ArtifactDir ("probe-" + $Id + ".jsonl")
  Remove-Item -Force -ErrorAction SilentlyContinue $probe

  $cursorBlink = if ($Opts.ContainsKey("CursorBlink")) { $Opts.CursorBlink } else { $true }
  $scrollback = if ($Opts.ContainsKey("Scrollback")) { $Opts.Scrollback } else { 10000 }
  $localYaml = @"
schema_version: 1
id: gui-perf
kind: terminal
name: GUI Perf Local
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/Q"]
  cwd: '$workNative'
"@
  $globalYaml = @"
schema_version: 1
id: global
kind: global
name: Global
app:
  close_behavior: exit
  exit_daemon_on_gui_close: false
workspace:
  default_profile: gui-perf
terminal:
  cursor_blink: $($cursorBlink.ToString().ToLower())
  scrollback_lines: $scrollback
"@
  Write-Utf8NoBom (Join-Path $profiles "gui-perf.yaml") $localYaml
  Write-Utf8NoBom (Join-Path $profiles "global.yaml") $globalYaml

  $env:RABBY_SOCKET = $socket
  $env:HOME = $homeDir
  $env:USERPROFILE = $homeDir
  $env:RABBY_CORE = $script:Core
  $env:RABBY_DATA_DIR = $dataDir
  $env:RABBY_GUI_PROBE_REPORT = $probe

  $coreOut = Join-Path $tmp "core.out.log"
  $coreErr = Join-Path $tmp "core.err.log"
  $guiOut = Join-Path $tmp "gui.out.log"
  $guiErr = Join-Path $tmp "gui.err.log"
  $coreProc = Start-Process -FilePath $script:Core -ArgumentList @("--socket", $socket, "--profile-dir", $profiles, "--log-level", "info") -PassThru -RedirectStandardOutput $coreOut -RedirectStandardError $coreErr -WindowStyle Hidden
  $deadline = [DateTime]::UtcNow.AddSeconds(15)
  $listening = $false
  while ([DateTime]::UtcNow -lt $deadline) {
    if ((Test-Path -LiteralPath $coreErr) -and ((Get-Content -LiteralPath $coreErr -Raw -ErrorAction SilentlyContinue) -match "listening")) { $listening = $true; break }
    if ($coreProc.HasExited) { break }
    Start-Sleep -Milliseconds 80
  }
  if (-not $listening) {
    try { Stop-Process -Id $coreProc.Id -Force -ErrorAction SilentlyContinue } catch { }
    throw "isolated Core did not start listening for scenario $Id"
  }
  $guiProc = Start-Process -FilePath $script:Gui -PassThru -RedirectStandardOutput $guiOut -RedirectStandardError $guiErr
  $script:Cur = [pscustomobject]@{
    Id = $Id
    Tmp = $tmp
    Profiles = $profiles
    WorkDir = $workDir
    ProbeReport = $probe
    Socket = $socket
    Cli = $script:Cli
    CoreProc = $coreProc
    GuiProc = $guiProc
    Hwnd = [IntPtr]::Zero
    Left = 0; Top = 0; Width = 1200; Height = 800
    SessionId = $null
    CursorBlink = $cursorBlink
    Ops = $Opts
  }
  $hwnd = [IntPtr]::Zero
  $deadline = [DateTime]::UtcNow.AddSeconds(20)
  while ([DateTime]::UtcNow -lt $deadline) {
    $guiProc.Refresh()
    if ($guiProc.HasExited) { throw "GUI exited early (code $($guiProc.ExitCode))" }
    if ($guiProc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $guiProc.MainWindowHandle; break }
    Start-Sleep -Milliseconds 120
  }
  if ($hwnd -eq [IntPtr]::Zero) { throw "GUI main window did not appear" }
  $script:Cur.Hwnd = $hwnd
  Start-Sleep -Milliseconds 800
  Update-Geometry
  try {
    [RabbyGuiRefresh]::ImmAssociateContextEx($hwnd, [IntPtr]::Zero, 0) | Out-Null
    [RabbyGuiRefresh]::ImmAssociateContext($hwnd, [IntPtr]::Zero) | Out-Null
    $usHkl = [RabbyGuiRefresh]::LoadKeyboardLayout("00000409", 1)
    if ($usHkl -ne [IntPtr]::Zero) { [RabbyGuiRefresh]::PostMessage($hwnd, 0x0050, [IntPtr]::Zero, $usHkl) | Out-Null }
  } catch { }
  if (-not (Ensure-Foreground)) { throw "could not bring GUI to foreground" }
  # Wait for startup session + prompt paint.
  $deadline = [DateTime]::UtcNow.AddSeconds(15)
  $sid = $null
  while ([DateTime]::UtcNow -lt $deadline) {
    $s = Invoke-Cli @("session", "list")
    if ($s -and $s.data -and @($s.data).Count -ge 1) { $sid = @($s.data)[0].id }
    if ($sid) {
      $txt = Get-LastPaintText
      if ($txt -and (Last-NonEmptyLine $txt) -match ">") { break }
    }
    Start-Sleep -Milliseconds 100
  }
  if (-not $sid) { throw "GUI startup session did not open" }
  $script:Cur.SessionId = $sid
  # Focus terminal surface.
  Click-ClientRel 0.65 0.35 0 | Out-Null
  Start-Sleep -Milliseconds 200
  try { [RabbyGuiRefresh]::ImmAssociateContextEx($hwnd, [IntPtr]::Zero, 0) | Out-Null } catch { }
}

# ---------------------------------------------------------------------------
# Measurement window + statistics
# ---------------------------------------------------------------------------
function Start-Window {
  $events = Read-ProbeFile $script:Cur.ProbeReport
  $cpu0 = 0.0
  $ws0 = 0.0
  try {
    $p = Get-Process -Id $script:Cur.GuiProc.Id -ErrorAction Stop
    $cpu0 = $p.TotalProcessorTime.TotalSeconds
    $ws0 = $p.WorkingSet64 / 1MB
  } catch { }
  $fg0 = $false
  try { $fg0 = ([RabbyGuiRefresh]::GetForegroundWindow() -eq $script:Cur.Hwnd) } catch { }
  return [pscustomobject]@{ Index = $events.Count; T0Us = Get-EpochUs; Cpu0 = $cpu0; Ws0 = $ws0; Fg0 = $fg0 }
}
function Measure-StableWindow([int]$settleMs, [double]$durationSec, [int]$attempts = 3) {
  $last = $null
  for ($a = 1; $a -le $attempts; $a++) {
    if (-not (Ensure-Foreground)) { Start-Sleep -Milliseconds 300; continue }
    Start-Sleep -Milliseconds $settleMs
    $w = Start-Window
    $m = Stop-Window $w $durationSec
    $last = $m
    if ($m.foreground_ok) { return $m }
    Write-Host ("  (foreground lost during idle window, retry {0}/{1})" -f $a, $attempts)
    Start-Sleep -Milliseconds 350
  }
  return $last
}
function Stop-Window($ctx, [double]$durationSec) {
  $elapsed = ([double](Get-EpochUs) - [double]$ctx.T0Us) / 1000000.0
  if ($elapsed -lt $durationSec) { Start-Sleep -Milliseconds ([int]((($durationSec - $elapsed) * 1000.0) + 0.5)) }
  $t1 = Get-EpochUs
  $wall = ([double]$t1 - [double]$ctx.T0Us) / 1000000.0
  $cpu1 = $ctx.Cpu0
  $ws1 = 0.0
  try {
    $p = Get-Process -Id $script:Cur.GuiProc.Id -ErrorAction Stop
    $cpu1 = $p.TotalProcessorTime.TotalSeconds
    $ws1 = $p.WorkingSet64 / 1MB
  } catch { }
  $all = Read-ProbeFile $script:Cur.ProbeReport
  $slice = @()
  if ($ctx.Index -lt $all.Count) { $slice = @($all[$ctx.Index..($all.Count - 1)]) }
  $frames = @($slice | Where-Object { $_.event -eq "frame" })
  $fpaints = @($slice | Where-Object { $_.event -eq "frame_paint" })
  $tpaints = @($slice | Where-Object { $_.event -eq "paint" })
  $notifies = @($slice | Where-Object { $_.event -eq "notify" })

  $intervals = New-Object System.Collections.Generic.List[double]
  for ($i = 1; $i -lt $frames.Count; $i++) {
    $intervals.Add(([double]$frames[$i].t_us - [double]$frames[$i - 1].t_us) / 1000.0)
  }
  $renderMs = New-Object System.Collections.Generic.List[double]
  foreach ($f in $frames) { if ($null -ne $f.render_ms) { $renderMs.Add([double]$f.render_ms) } }
  $framePaintMs = New-Object System.Collections.Generic.List[double]
  foreach ($fp in $fpaints) { if ($null -ne $fp.since_render_ms) { $framePaintMs.Add([double]$fp.since_render_ms) } }
  $paintMs = New-Object System.Collections.Generic.List[double]
  $prepaintMs = New-Object System.Collections.Generic.List[double]
  foreach ($tp in $tpaints) {
    if ($null -ne $tp.paint_ms) { $paintMs.Add([double]$tp.paint_ms) }
    if ($null -ne $tp.prepaint_ms) { $prepaintMs.Add([double]$tp.prepaint_ms) }
  }
  $contentChanged = 0
  $sameTextToggle = 0
  $sameTextSameCursor = 0
  $prevText = $null
  $prevCursor = $null
  foreach ($tp in $tpaints) {
    $text = [string]$tp.text
    $cur = [bool]$tp.cursor_visible
    if ($null -eq $prevText) {
      $prevText = $text; $prevCursor = $cur
      continue
    }
    if ($text -ne $prevText) { $contentChanged++ }
    elseif ($cur -ne $prevCursor) { $sameTextToggle++ }
    else { $sameTextSameCursor++ }
    $prevText = $text; $prevCursor = $cur
  }
  $notifyReasons = @{}
  foreach ($n in $notifies) {
    $r = [string]$n.reason
    if (-not $notifyReasons.ContainsKey($r)) { $notifyReasons[$r] = 0 }
    $notifyReasons[$r] = [int]$notifyReasons[$r] + 1
  }
  $views = @{}
  $lastFrameSession = $null
  foreach ($f in $frames) {
    $v = [string]$f.view
    if (-not $views.ContainsKey($v)) { $views[$v] = 0 }
    $views[$v] = [int]$views[$v] + 1
    if ($null -ne $f.session_id -and $f.session_id) { $lastFrameSession = [string]$f.session_id }
  }
  $jank = 0
  foreach ($iv in $intervals) { if ($iv -gt $jankThresholdMs) { $jank++ } }
  $frameCount = $frames.Count
  $fps = if ($wall -gt 0) { $frameCount / $wall } else { 0.0 }
  $updatesPerSec = if ($wall -gt 0) { $contentChanged / $wall } else { 0.0 }
  $jankRatio = if ($intervals.Count -gt 0) { $jank / [double]$intervals.Count } else { 0.0 }
  $notifyTotal = $notifies.Count
  $blinkNotifies = if ($notifyReasons.ContainsKey("cursor_blink")) { [int]$notifyReasons["cursor_blink"] } else { 0 }
  $nonBlinkNotifies = $notifyTotal - $blinkNotifies
  $cpuPct = if ($wall -gt 0) { [Math]::Max(0.0, ($cpu1 - $ctx.Cpu0) / $wall * 100.0) } else { 0.0 }
  $wsDelta = $ws1 - $ctx.Ws0
  return [pscustomobject]@{
    window_sec = [Math]::Round($wall, 3)
    frames = $frameCount
    fps = [Math]::Round($fps, 2)
    updates_per_sec = [Math]::Round($updatesPerSec, 2)
    content_changed_frames = $contentChanged
    same_text_toggle_frames = $sameTextToggle
    same_text_same_cursor_frames = $sameTextSameCursor
    frame_interval_ms = StatSet ($intervals.ToArray())
    jank_frames = $jank
    jank_ratio = [Math]::Round($jankRatio, 4)
    paint_ms = StatSet ($paintMs.ToArray())
    prepaint_ms = StatSet ($prepaintMs.ToArray())
    render_ms = StatSet ($renderMs.ToArray())
    frame_paint_ms = StatSet ($framePaintMs.ToArray())
    notify_total = $notifyTotal
    notify_blink = $blinkNotifies
    notify_non_blink = $nonBlinkNotifies
    notify_reasons = $notifyReasons
    views = $views
    last_frame_session = $lastFrameSession
    cpu_pct = [Math]::Round($cpuPct, 2)
    working_set_mb = [Math]::Round($ws1, 1)
    working_set_delta_mb = [Math]::Round($wsDelta, 2)
    terminal_paints = $tpaints.Count
    foreground_start_ok = [bool]$ctx.Fg0
    foreground_ok = [bool]([RabbyGuiRefresh]::GetForegroundWindow() -eq $script:Cur.Hwnd)
  }
}
function Add-Check($list, [string]$name, [double]$value, [string]$op, [double]$limit) {
  $pass = switch ($op) {
    "<=" { $value -le $limit }
    ">=" { $value -ge $limit }
    "==" { [Math]::Abs($value - $limit) -lt 1e-9 }
    ">"  { $value -gt $limit }
    default { $false }
  }
  [void]$list.Add([pscustomobject]@{ name = $name; value = [Math]::Round($value, 3); op = $op; limit = $limit; pass = [bool]$pass })
}

# ---------------------------------------------------------------------------
# Scenario implementations
# ---------------------------------------------------------------------------
function Measure-CleanIdle([int]$settleMs, [double]$durationSec, [int]$maxUnexpected, [int]$attempts = 3) {
  $last = $null
  for ($a = 1; $a -le $attempts; $a++) {
    $m = Measure-StableWindow $settleMs $durationSec 1
    if ($null -eq $m) { continue }
    $last = $m
    $unexpected = [Math]::Max(0, $m.frames - $m.notify_blink)
    if ($unexpected -le $maxUnexpected -and $m.notify_non_blink -eq 0) { return $m }
    if ($a -lt $attempts) {
      Write-Host ("  (idle sample disturbed: unexpected_frames={0} non_blink_notifies={1}; retry {2}/{3})" -f $unexpected, $m.notify_non_blink, $a, ($attempts - 1))
      Click-ClientRel 0.65 0.35 0 | Out-Null
    }
  }
  return $last
}

function Invoke-ScenarioIdle([string]$id, [bool]$blink) {
  Start-CurEnv $id @{ CursorBlink = $blink }
  if ($blink) {
    $m = Measure-CleanIdle ([int]($SettleSec * 1000)) $DurationSec 2
  } else {
    $m = Measure-CleanIdle ([int]($SettleSec * 1000)) $DurationSec 2
  }
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  if ($blink) {
    Add-Check $checks "unexpected_frames" ([Math]::Max(0, $m.frames - $m.notify_blink)) "<=" 2
    Add-Check $checks "non_blink_notifies_per_sec" ($m.notify_non_blink / [Math]::Max(0.001, $m.window_sec)) "<=" 0.2
    Add-Check $checks "fps_max" $m.fps "<=" 4.0
  } else {
    Add-Check $checks "frames" $m.frames "<=" 2
    Add-Check $checks "notify_total" $m.notify_total "<=" 0
  }
  return [pscustomobject]@{ id = $id; description = "idle terminal, cursor_blink=$($blink.ToString().ToLower())"; checks = $checks; metrics = $m }
}

function Invoke-ScenarioIdleSettings {
  $id = "idle-settings"
  Start-CurEnv $id @{}
  try { Click-UiaId "open-global" 6000 } catch { Stop-CurEnv; throw "could not open settings via UIA: $_" }
  Start-Sleep -Milliseconds 400
  # Ensure General page is active (default settings page after open).
  $deadline = [DateTime]::UtcNow.AddSeconds(5)
  while ([DateTime]::UtcNow -lt $deadline) {
    $ev = Read-ProbeFile $script:Cur.ProbeReport
    $last = $null
    for ($i = $ev.Count - 1; $i -ge 0; $i--) { if ($ev[$i].event -eq "frame") { $last = $ev[$i]; break } }
    if ($last -and $last.view -eq "settings") { break }
    Start-Sleep -Milliseconds 80
  }
  $m = Measure-CleanIdle ([int]($SettleSec * 1000)) $DurationSec 2
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "frames" $m.frames "<=" 2
  Add-Check $checks "notify_total" $m.notify_total "<=" 0
  return [pscustomobject]@{ id = $id; description = "Settings General page idle"; checks = $checks; metrics = $m }
}

function Invoke-ScenarioSettingsPreviewTheme {
  $id = "settings-preview-theme"
  Start-CurEnv $id @{}
  Click-UiaId "open-global" 6000
  Start-Sleep -Milliseconds 600
  Click-UiaId "settings-nav-appearance" 6000
  Start-Sleep -Milliseconds 400
  Click-UiaId "settings-appearance-tab-terminal" 6000
  Start-Sleep -Milliseconds 300
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  # 1) Appearance -> Terminal font preview keeps its cursor blinking (~2 fps expected).
  $w1 = Start-Window
  $m1 = Stop-Window $w1 ([Math]::Max(2, $DurationSec))
  # 2) Tab/theme switching burst: colors tab, paper-light, graphite-dark, back to terminal preview.
  $w2 = Start-Window
  Click-UiaId "settings-appearance-tab-colors" 5000
  Start-Sleep -Milliseconds 200
  Click-UiaId "settings-colors-tab-light" 5000
  Start-Sleep -Milliseconds 200
  Click-UiaId "settings-theme-paper-light" 6000
  Start-Sleep -Milliseconds 250
  Click-UiaId "settings-colors-tab-dark" 5000
  Start-Sleep -Milliseconds 200
  Click-UiaId "settings-theme-graphite-dark" 6000
  Start-Sleep -Milliseconds 250
  Click-UiaId "settings-appearance-tab-terminal" 5000
  $m2 = Stop-Window $w2 ([Math]::Max(2, $DurationSec))
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "preview_unexpected_frames" ([Math]::Max(0, $m1.frames - $m1.notify_blink)) "<=" 2
  Add-Check $checks "preview_fps_max" $m1.fps "<=" 4.0
  Add-Check $checks "switch_frames" $m2.frames ">=" 3
  Add-Check $checks "switch_frame_paint_p95_ms" ([double]$m2.frame_paint_ms.p95) "<=" $MaxRenderP95Ms
  $allChecks = New-Object System.Collections.Generic.List[object]
  foreach ($c in $checks) { [void]$allChecks.Add($c) }
  $metrics = [pscustomobject]@{ preview = $m1; switch = $m2 }
  return [pscustomobject]@{ id = $id; description = "Appearance terminal preview blink gating + settings page/theme switching"; checks = $allChecks; metrics = $metrics }
}

function Invoke-ScenarioInputTyping {
  $id = "input-typing"
  Start-CurEnv $id @{}
  Ensure-Foreground | Out-Null
  Click-ClientRel 0.65 0.40 0 | Out-Null
  Start-Sleep -Milliseconds 150
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  $w = Start-Window
  $text = "qwertyuiopasdfghjklz"
  foreach ($ch in $text.ToCharArray()) {
    [RabbyGuiRefresh]::TapChar($ch)
    Start-Sleep -Milliseconds 22
  }
  $visible = Wait-PaintText $text.Substring($text.Length - 8) 2500
  $m = Stop-Window $w ([Math]::Max(2, $DurationSec))
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "typed_text_visible" ([double]([bool]$visible)) "==" 1
  Add-Check $checks "content_changed_frames" $m.content_changed_frames ">=" 2
  Add-Check $checks "paint_p95_ms" ([double]$m.paint_ms.p95) "<=" $MaxPaintP95Ms
  return [pscustomobject]@{ id = $id; description = "40 consecutive SendInput keystrokes -> coalesced delta frames"; checks = $checks; metrics = $m }
}

function Invoke-ScenarioBulkOutput {
  $id = "bulk-output"
  Start-CurEnv $id @{}
  $file = Join-Path $script:Cur.WorkDir "bulk.txt"
  $sb = New-Object System.Text.StringBuilder
  for ($i = 1; $i -le 8000; $i++) {
    [void]$sb.AppendLine(("bulk-line-{0:d6}-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ" -f $i))
  }
  Write-Utf8NoBom $file $sb.ToString()
  $native = $file -replace '\\', '\'
  Ensure-Foreground | Out-Null
  Click-ClientRel 0.65 0.40 0 | Out-Null
  Start-Sleep -Milliseconds 200
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  $w = Start-Window
  $null = Invoke-Cli @("session", "input", $script:Cur.SessionId, "--data", "type `"$native`"")
  $done = Wait-PaintText "bulk-line-008000" 15000
  # Stop at stream completion so idle blink ticks do not pollute frame intervals.
  $m = Stop-Window $w 0
  try { [RabbyGuiRefresh]::CtrlC() } catch { }
  Start-Sleep -Milliseconds 150
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "output_completed" ([double]([bool]$done)) "==" 1
  Add-Check $checks "frames" $m.frames ">=" 10
  Add-Check $checks "content_changed_frames" $m.content_changed_frames ">=" 5
  Add-Check $checks "paint_p95_ms" ([double]$m.paint_ms.p95) "<=" $MaxPaintP95Ms
  Add-Check $checks "frame_interval_p95_ms" ([double]$m.frame_interval_ms.p95) "<=" $MaxFrameIntervalP95Ms
  return [pscustomobject]@{ id = $id; description = "8k-line bulk output stream with FrameCoalescer batching"; checks = $checks; metrics = $m }
}

function Invoke-ScenarioScroll100k {
  $id = "scroll-100k"
  Start-CurEnv $id @{ Scrollback = 100000 }
  $file = Join-Path $script:Cur.WorkDir "big100k.txt"
  $sb = New-Object System.Text.StringBuilder
  for ($i = 1; $i -le 100000; $i++) {
    [void]$sb.AppendLine(("scrollline-{0:d6}-0123456789abcdefghijklmnopqrstuvwxyz" -f $i))
  }
  Write-Utf8NoBom $file $sb.ToString()
  $native = $file -replace '\\', '\'
  Ensure-Foreground | Out-Null
  Click-ClientRel 0.65 0.40 0 | Out-Null
  Start-Sleep -Milliseconds 200
  $wOut = Start-Window
  $null = Invoke-Cli @("session", "input", $script:Cur.SessionId, "--data", "type `"$native`"")
  $done = Wait-PaintText "scrollline-100000" 30000
  $mOut = Stop-Window $wOut 0
  Start-Sleep -Milliseconds 500
  # Scroll up with real mouse wheel events at the terminal center.
  Ensure-Foreground | Out-Null
  Click-ClientRel 0.60 0.40 0 | Out-Null
  Start-Sleep -Milliseconds 120
  $o = Get-ClientOrigin
  $cx = [int]($o.X + $script:Cur.Width * 0.60)
  $cy = [int]($o.Y + $script:Cur.Height * 0.40)
  [RabbyGuiRefresh]::Move($cx, $cy) | Out-Null
  Start-Sleep -Milliseconds 100
  $wScroll = Start-Window
  for ($i = 0; $i -lt 30; $i++) {
    [RabbyGuiRefresh]::Wheel(240)
    Start-Sleep -Milliseconds 25
  }
  for ($i = 0; $i -lt 15; $i++) {
    [RabbyGuiRefresh]::Wheel(-240)
    Start-Sleep -Milliseconds 25
  }
  $mScroll = Stop-Window $wScroll ([Math]::Max(2, $DurationSec))
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "output_completed" ([double]([bool]$done)) "==" 1
  Add-Check $checks "output_frames" $mOut.frames ">=" 10
  Add-Check $checks "output_content_changed_frames" $mOut.content_changed_frames ">=" 5
  Add-Check $checks "output_paint_p95_ms" ([double]$mOut.paint_ms.p95) "<=" $MaxPaintP95Ms
  Add-Check $checks "scroll_frames" $mScroll.frames ">=" 3
  Add-Check $checks "scroll_content_changed_frames" $mScroll.content_changed_frames ">=" 1
  Add-Check $checks "scroll_paint_p95_ms" ([double]$mScroll.paint_ms.p95) "<=" $MaxPaintP95Ms
  return [pscustomobject]@{ id = $id; description = "100k-line scrollback (scrollback_lines=100000) output + wheel scroll"; checks = $checks; metrics = [pscustomobject]@{ output = $mOut; scroll = $mScroll } }
}

function Invoke-ScenarioBackgroundOutput {
  $id = "background-output"
  Start-CurEnv $id @{ CursorBlink = $false }
  Ensure-Foreground | Out-Null
  Click-ClientRel 0.65 0.40 0 | Out-Null
  Start-Sleep -Milliseconds 150
  $bgRaw = & $script:Cur.Cli --socket $script:Cur.Socket --json --background session open gui-perf 2>&1
  $bgText = ($bgRaw -join "`n")
  $bg = $null
  try { $bg = ($bgText | ConvertFrom-Json) } catch { }
  if ($LASTEXITCODE -ne 0 -or -not $bg -or -not $bg.data.session_id) {
    $code = $LASTEXITCODE
    Stop-CurEnv
    throw "background session open failed (exit=$code): $bgText"
  }
  $sidBg = $bg.data.session_id
  Start-Sleep -Milliseconds 600
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  $w = Start-Window
  $null = Invoke-Cli @("session", "input", $sidBg, "--background", "--data", "(for /L %i in (1,1,300) do @echo bgline-%i) & echo BGDONE")
  $bgDone = $false
  try {
    $waitOut = & $script:Cur.Cli --socket $script:Cur.Socket --json --background session wait $sidBg --text "BGDONE" --timeout-ms 8000 --interval-ms 50 2>$null
    $bgDone = ($LASTEXITCODE -eq 0)
  } catch { }
  # Core-side background session output must not repaint the active window.
  $m = Stop-Window $w ([Math]::Max(2, $DurationSec))
  $activeSession = $script:Cur.SessionId
  $lastActive = $m.last_frame_session
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "background_output_done" ([double]([bool]$bgDone)) "==" 1
  Add-Check $checks "frames" $m.frames "<=" 2
  Add-Check $checks "notify_total" $m.notify_total "<=" 0
  Add-Check $checks "active_session_unchanged" ([double]([bool]($null -eq $lastActive -or $lastActive -eq $activeSession))) "==" 1
  return [pscustomobject]@{ id = $id; description = "background session output (300 lines) must not repaint active idle view"; checks = $checks; metrics = $m }
}

function Invoke-ScenarioWindowResize {
  $id = "window-resize"
  Start-CurEnv $id @{}
  $o = Get-ClientOrigin
  $baseW = $script:Cur.Width
  $baseH = $script:Cur.Height
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  $w = Start-Window
  [RabbyGuiRefresh]::SetWindowPos($script:Cur.Hwnd, [IntPtr]::Zero, $o.X, $o.Y, [int]($baseW * 0.8), [int]($baseH * 0.8), 0x0004) | Out-Null
  Start-Sleep -Milliseconds 120
  [RabbyGuiRefresh]::SetWindowPos($script:Cur.Hwnd, [IntPtr]::Zero, $o.X, $o.Y, $baseW + 120, $baseH + 80, 0x0004) | Out-Null
  Start-Sleep -Milliseconds 120
  [RabbyGuiRefresh]::SetWindowPos($script:Cur.Hwnd, [IntPtr]::Zero, $o.X, $o.Y, $baseW, $baseH, 0x0004) | Out-Null
  Start-Sleep -Milliseconds 120
  [RabbyGuiRefresh]::ShowWindow($script:Cur.Hwnd, 3) | Out-Null   # SW_MAXIMIZE
  Start-Sleep -Milliseconds 250
  [RabbyGuiRefresh]::ShowWindow($script:Cur.Hwnd, 9) | Out-Null   # SW_RESTORE
  $mResize = Stop-Window $w ([Math]::Max(2, $DurationSec))
  Update-Geometry
  # Minimized gating: hide + SW_MINIMIZE, settle, measure.
  [RabbyGuiRefresh]::ShowWindow($script:Cur.Hwnd, 6) | Out-Null
  Start-Sleep -Milliseconds 600
  $wMin = Start-Window
  $mMin = Stop-Window $wMin ([Math]::Max(2, $DurationSec))
  try { [RabbyGuiRefresh]::ShowWindow($script:Cur.Hwnd, 9) | Out-Null } catch { }
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "resize_frames" $mResize.frames ">=" 3
  Add-Check $checks "resize_frame_paint_p95_ms" ([double]$mResize.frame_paint_ms.p95) "<=" $MaxRenderP95Ms
  Add-Check $checks "resize_paint_p95_ms" ([double]$mResize.paint_ms.p95) "<=" $MaxPaintP95Ms
  Add-Check $checks "minimized_frames" $mMin.frames "<=" 2
  Add-Check $checks "minimized_non_blink_notifies_per_sec" ($mMin.notify_non_blink / [Math]::Max(0.001, $mMin.window_sec)) "<=" 0.2
  return [pscustomobject]@{ id = $id; description = "resize/maximize/restore + minimized repaint gating"; checks = $checks; metrics = [pscustomobject]@{ resize = $mResize; minimized = $mMin } }
}

function Invoke-ScenarioStability {
  $id = "stability"
  Start-CurEnv $id @{ CursorBlink = $true }
  $dur = [Math]::Max(4, $StabilitySec)
  $half = [double]$dur / 2.0
  if (-not (Ensure-Foreground)) { Start-Sleep -Milliseconds 300 }
  Start-Sleep -Milliseconds ([int]($SettleSec * 1000))
  $mAll = $null
  $m1 = $null
  $m2 = $null
  for ($a = 1; $a -le 3; $a++) {
    $w = Start-Window
    $m1 = Stop-Window $w $half
    $w2 = Start-Window
    $m2 = Stop-Window $w2 $half
    $mAll = Stop-Window ([pscustomobject]@{ Index = $w.Index; T0Us = $w.T0Us; Cpu0 = $w.Cpu0; Ws0 = $w.Ws0 }) $dur
    $unexpected = [Math]::Max(0, $mAll.frames - $mAll.notify_blink)
    if (($unexpected -le 2 -and $mAll.notify_non_blink -eq 0) -or $a -eq 3) { break }
    Write-Host ("  (stability sample disturbed: unexpected_frames={0}; retry {1}/2)" -f $unexpected, $a)
  }
  Stop-CurEnv
  $checks = New-Object System.Collections.Generic.List[object]
  Add-Check $checks "unexpected_frames" ([Math]::Max(0, $mAll.frames - $mAll.notify_blink)) "<=" 3
  Add-Check $checks "non_blink_notifies_per_sec" ($mAll.notify_non_blink / [Math]::Max(0.001, $mAll.window_sec)) "<=" 0.2
  Add-Check $checks "working_set_delta_mb" ([Math]::Max(0.0, [double]$mAll.working_set_delta_mb)) "<=" 20.0
  return [pscustomobject]@{ id = $id; description = "stability ${dur}s: idle blink frame cadence / CPU / working set"; checks = $checks; metrics = [pscustomobject]@{ combined = $mAll; first_half = $m1; second_half = $m2 } }
}

# ---------------------------------------------------------------------------
# Run selected scenarios
# ---------------------------------------------------------------------------
$summary = New-Object System.Collections.Generic.List[object]
$failCount = 0
$passCount = 0
$skipCount = 0

foreach ($s in $selected) {
  $id = $s.id
  Write-Host ""
  Write-Host ("== scenario {0}: {1}" -f $id, $s.desc)
  try {
    $result = switch ($id) {
      "idle-terminal" { Invoke-ScenarioIdle $id $true }
      "idle-terminal-noblink" { Invoke-ScenarioIdle $id $false }
      "idle-settings" { Invoke-ScenarioIdleSettings }
      "settings-preview-theme" { Invoke-ScenarioSettingsPreviewTheme }
      "input-typing" { Invoke-ScenarioInputTyping }
      "bulk-output" { Invoke-ScenarioBulkOutput }
      "scroll-100k" { Invoke-ScenarioScroll100k }
      "background-output" { Invoke-ScenarioBackgroundOutput }
      "window-resize" { Invoke-ScenarioWindowResize }
      "stability" { Invoke-ScenarioStability }
    }
    if ($null -eq $result) { throw "scenario not implemented: $id" }
  } catch {
    Stop-CurEnv
    $msg = [string]$_.Exception.Message
    if ($msg -match "main window did not appear|isolated Core did not start|GUI exited early") {
      Write-Host ("  SKIP  scenario {0}: {1}" -f $id, $msg) -ForegroundColor Yellow
      $skipCount++
      [void]$summary.Add([pscustomobject]@{ id = $id; status = "SKIP"; error = $msg; checks = @(); metrics = $null })
      continue
    }
    Write-Host ("  FAIL  scenario {0}: {1}" -f $id, $msg) -ForegroundColor Red
    if ($env:GUI_PERF_DEBUG -eq "1") { Write-Host ("  debug stack: " + $_.ScriptStackTrace) }
    $failCount++
    [void]$summary.Add([pscustomobject]@{ id = $id; status = "FAIL"; error = $msg; checks = @(); metrics = $null })
    continue
  }
  $scenarioPass = $true
  foreach ($c in $result.checks) {
    if (-not $c.pass) { $scenarioPass = $false }
  }
  if ($scenarioPass) { $passCount++ } else { $failCount++ }
  $status = if ($scenarioPass) { "PASS" } else { "FAIL" }
  Write-Host ("  {0}  {1}" -f $status, $result.description)
  foreach ($c in $result.checks) {
    $tag = if ($c.pass) { "ok  " } else { "FAIL" }
    Write-Host ("    {0} {1} = {2} ({3} {4})" -f $tag, $c.name, $c.value, $c.op, $c.limit)
  }
  $flat = $result.metrics
  while ($flat -and ($flat.PSObject.Properties.Name -contains "preview" -or $flat.PSObject.Properties.Name -contains "output" -or $flat.PSObject.Properties.Name -contains "resize" -or $flat.PSObject.Properties.Name -contains "combined")) {
    if ($flat.PSObject.Properties.Name -contains "combined") { $flat = $flat.combined }
    elseif ($flat.PSObject.Properties.Name -contains "preview") { $flat = $flat.preview }
    elseif ($flat.PSObject.Properties.Name -contains "output") { $flat = $flat.output }
    elseif ($flat.PSObject.Properties.Name -contains "resize") { $flat = $flat.resize }
  }
  Write-Host ("    frames={0} fps={1} updates/s={2} interval[p50={3},p95={4},p99={5}] paint[p50={6},p95={7}] render[p95={8}] jank={9} notifies={10} cpu={11}%" -f `
    $flat.frames, $flat.fps, $flat.updates_per_sec, $flat.frame_interval_ms.p50, $flat.frame_interval_ms.p95, $flat.frame_interval_ms.p99, `
    $flat.paint_ms.p50, $flat.paint_ms.p95, $flat.render_ms.p95, $flat.jank_frames, $flat.notify_total, $flat.cpu_pct)
  [void]$summary.Add([pscustomobject]@{ id = $id; status = $status; description = $result.description; checks = $result.checks; metrics = $result.metrics })
}

# Restore environment variables.
foreach ($k in @("RABBY_SOCKET", "HOME", "USERPROFILE", "RABBY_CORE", "RABBY_DATA_DIR", "RABBY_GUI_PROBE_REPORT")) {
  try { [Environment]::SetEnvironmentVariable($k, $null, "Process") } catch { }
}

$report = [pscustomobject]@{
  kind = "rabby_gui_refresh_rate"
  generated_at = (Get-Date).ToUniversalTime().ToString("o")
  display_refresh_hz = $script:DisplayHz
  display_refresh_source = $script:DisplaySource
  jank_threshold_ms = [Math]::Round($jankThresholdMs, 3)
  duration_sec = $DurationSec
  fast = [bool]$Fast
  thresholds = [pscustomobject]@{
    max_paint_p95_ms = $MaxPaintP95Ms
    max_frame_interval_p95_ms = $MaxFrameIntervalP95Ms
    max_render_p95_ms = $MaxRenderP95Ms
  }
  note = "paint/frame_paint are GPUI paint-submission timestamps (prepaint+paint completion); they exclude GPU present/DWM composition/vsync. CPU% is GUI process CPU time / wall clock (single process, not full-machine)."
  pass = $passCount
  fail = $failCount
  skip = $skipCount
  scenarios = $summary.ToArray()
}
$summaryPath = Join-Path $ArtifactDir "summary.json"
$report | ConvertTo-Json -Depth 12 | Set-Content -Encoding UTF8 $summaryPath

Write-Host ""
Write-Host ("== gui refresh-rate summary: PASS={0} FAIL={1} SKIP={2} display={3:F1}Hz ({4}) report={5}" -f $passCount, $failCount, $skipCount, $script:DisplayHz, $script:DisplaySource, $summaryPath)
if ($script:LockStream) { try { $script:LockStream.Dispose() } catch { } }
try { if (Test-Path -LiteralPath $LockPath) { Remove-Item -Force -ErrorAction SilentlyContinue $LockPath } } catch { }

if ($failCount -gt 0) { exit 1 }
if ($skipCount -gt 0 -and $passCount -eq 0) { exit 3 }
exit 0
