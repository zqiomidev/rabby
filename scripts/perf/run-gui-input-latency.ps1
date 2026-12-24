# Dotterm GUI end-to-end input latency probe (Windows desktop, real window +
# real Core IPC + real PTY + real GPUI paint).
#
# Launches an isolated Core + real dotterm-gui.exe with the opt-in GUI probe
# (DOTTERM_GUI_PROBE_REPORT), focuses the window, injects real keystrokes with
# SendInput, and measures:
#   - script SendInput first key -> first character visible in a painted frame
#   - script SendInput first key -> all typed characters visible in a frame
#   - script SendInput second key -> all typed characters visible
#   - GUI-side input received -> first/all visible paint (probe clock)
#   - per-paint prepaint+paint duration
# Repeats -Iterations times and reports p50/p95/p99/max. The GUI is refocused
# before every sample; samples where another window holds foreground are
# retried and counted as skipped. Windows cross-process clock comparison uses
# the shared system clock (~1 ms resolution here), so absolute numbers include
# that noise; internal GUI/input and paint durations are single-process clocked.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-gui-input-latency.ps1
#   ... -Iterations 20 -ArtifactDir target/gui-latency
# Env:
#   GUI_PERF_BIN_DIR override binary dir (default: <repo>/target/debug)
#   GUI_PERF_KEEP=1   keep temp files (profiles/core logs/probe JSONL)

param(
  [string]$BinDir = "",
  [string]$ArtifactDir = "",
  [int]$Iterations = 20,
  [int]$KeyGapMs = 0,
  [ValidateSet("json","shm")][string]$CoreDataPlane = "json",
  [switch]$Keep
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($BinDir)) {
  if ($env:GUI_PERF_BIN_DIR) { $BinDir = $env:GUI_PERF_BIN_DIR } else { $BinDir = Join-Path $Root "target\debug" }
}
$Core = Join-Path $BinDir "dotterm-core.exe"
$Cli = Join-Path $BinDir "dotterm.exe"
$Gui = Join-Path $BinDir "dotterm-gui.exe"
foreach ($bin in @($Core, $Cli, $Gui)) {
  if (-not (Test-Path -LiteralPath $bin)) {
    Write-Error "missing binary: $bin (build with: cargo build -p dotterm-core -p dotterm-cli -p dotterm-gui)"
    exit 2
  }
}
if ([string]::IsNullOrWhiteSpace($ArtifactDir)) {
  $ArtifactDir = Join-Path $Root "target\gui-latency"
}
$ArtifactDir = [System.IO.Path]::GetFullPath($ArtifactDir)
New-Item -ItemType Directory -Force -Path $ArtifactDir | Out-Null

$Tmp = Join-Path $env:TEMP ("dotterm-gui-latency-" + $PID + "-" + (Get-Random))
$Profiles = Join-Path $Tmp "profiles"
$HomeDir = Join-Path $Tmp "home"
# Pick a working directory whose prompt contains no 'l' so first/all "l"
# detection is unambiguous (fall back to temp dir if C:\ is not writable).
$WorkDir = "C:\dtperf-" + $PID + "-" + (Get-Random)
try {
  New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
} catch {
  $WorkDir = Join-Path $Tmp "work"
  New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
}
New-Item -ItemType Directory -Force -Path $Profiles, $HomeDir | Out-Null
$WorkNative = ($WorkDir -replace '\\', '/')
$Socket = "dotterm-gui-lat-" + $PID + "-" + (Get-Random)
$ProbeReport = Join-Path $ArtifactDir "probe.jsonl"
Remove-Item -Force -ErrorAction SilentlyContinue $ProbeReport

$script:CoreProc = $null
$script:GuiProc = $null
$script:Hwnd = [IntPtr]::Zero
$script:Left = 0
$script:Top = 0
$script:Width = 1200
$script:Height = 800

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class DottermGuiPerf {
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
    [DllImport("user32.dll")] public static extern short GetKeyState(int vk);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string pwszKLID, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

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
    public static void TapVk(ushort vk) {
        var inputs = new INPUT[2];
        inputs[0].type = 1;
        inputs[0].wVk = vk;
        inputs[0].wScan = (ushort)MapVirtualKey(vk, 0);
        inputs[1] = inputs[0];
        inputs[1].dwFlags = 0x0002u;
        SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT)));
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

# Monotonic-script-clock -> epoch microseconds mapping (shared with Rust
# SystemTime::now); calibrated once so samples do not include file polling.
$script:QpcFreq = [System.Diagnostics.Stopwatch]::Frequency
$script:QpcCal = [System.Diagnostics.Stopwatch]::GetTimestamp()
$script:EpochAtCalUs = [DottermGuiPerf]::PreciseEpochUs()
function Get-EpochUs {
  $ticks = [System.Diagnostics.Stopwatch]::GetTimestamp()
  return [int64]($script:EpochAtCalUs + [int64](($ticks - $script:QpcCal) * 1000000 / $script:QpcFreq))
}

function Cleanup {
  if ($script:GuiProc -and -not $script:GuiProc.HasExited) {
    Stop-Process -Id $script:GuiProc.Id -Force -ErrorAction SilentlyContinue
  }
  if ($script:CoreProc -and -not $script:CoreProc.HasExited) {
    Stop-Process -Id $script:CoreProc.Id -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Milliseconds 150
  if ($Keep -or ($env:GUI_PERF_KEEP -eq "1")) {
    Write-Host "kept temp dir: $Tmp"
  } else {
    if ($WorkDir -like "C:\dtperf-*") { Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $WorkDir }
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $Tmp
  }
}

function Invoke-Cli([string[]]$CliArgs) {
  $out = & $Cli --socket $Socket @CliArgs 2>$null
  $text = ($out -join "`n")
  if ([string]::IsNullOrWhiteSpace($text)) { return $null }
  try { return ($text | ConvertFrom-Json) } catch { return $text }
}

function Get-ProbeEvents {
  if (-not (Test-Path -LiteralPath $ProbeReport)) { return @() }
  $events = New-Object System.Collections.Generic.List[object]
  try {
    $stream = [System.IO.File]::Open($ProbeReport, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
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

function Last-NonEmptyLine([string]$text) {
  $lines = @($text -split "`n")
  for ($i = $lines.Count - 1; $i -ge 0; $i--) {
    $t = $lines[$i].TrimEnd()
    if (-not [string]::IsNullOrEmpty($t)) { return $t }
  }
  return ""
}

function Ensure-Foreground {
  for ($i = 0; $i -lt 4; $i++) {
    if ([DottermGuiPerf]::GetForegroundWindow() -eq $script:Hwnd) { return $true }
    [DottermGuiPerf]::ForceForeground($script:Hwnd)
    Start-Sleep -Milliseconds 80
  }
  return ([DottermGuiPerf]::GetForegroundWindow() -eq $script:Hwnd)
}

function Percentile([double[]]$values, [double]$p) {
  if ($values.Count -eq 0) { return 0.0 }
  $sorted = $values | Sort-Object
  $rank = [Math]::Min([Math]::Max([int][Math]::Ceiling($p / 100.0 * $sorted.Count), 1), $sorted.Count)
  return [double]$sorted[$rank - 1]
}
function StatsLine([double[]]$values) {
  $sorted = $values | Sort-Object
  $mean = if ($sorted.Count -gt 0) { ($sorted | Measure-Object -Average).Average } else { 0.0 }
  return ("p50={0:F2} p95={1:F2} p99={2:F2} max={3:F2} mean={4:F2}" -f (Percentile $sorted 50), (Percentile $sorted 95), (Percentile $sorted 99), ($sorted[-1]), $mean)
}

$script:Failed = $false
try {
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
  cwd: '$WorkNative'
"@
  [System.IO.File]::WriteAllText((Join-Path $Profiles "gui-perf.yaml"), $localYaml, (New-Object System.Text.UTF8Encoding($false)))
  [System.IO.File]::WriteAllText((Join-Path $Profiles "global.yaml"), "schema_version: 1`nid: global`nkind: global`nname: Global`nworkspace:`n  default_profile: gui-perf`n", (New-Object System.Text.UTF8Encoding($false)))

  $env:DOTTERM_SOCKET = $Socket
  $env:HOME = $HomeDir
  $env:USERPROFILE = $HomeDir
  $env:DOTTERM_CORE = $Core
  $env:DOTTERM_GUI_PROBE_REPORT = $ProbeReport

  Write-Host "[gui-latency] starting isolated Core (socket $Socket)"
  $coreOut = Join-Path $Tmp "core.out.log"
  $coreErr = Join-Path $Tmp "core.err.log"
  $script:CoreProc = Start-Process -FilePath $Core -ArgumentList @("--socket", $Socket, "--profile-dir", $Profiles, "--log-level", "info", "--data-plane", $CoreDataPlane) -PassThru -RedirectStandardOutput $coreOut -RedirectStandardError $coreErr -WindowStyle Hidden
  $deadline = [DateTime]::UtcNow.AddSeconds(15)
  while ([DateTime]::UtcNow -lt $deadline) {
    if ((Test-Path $coreErr) -and ((Get-Content $coreErr -Raw -ErrorAction SilentlyContinue) -match "listening")) { break }
    Start-Sleep -Milliseconds 100
  }
  if (-not ((Get-Content $coreErr -Raw -ErrorAction SilentlyContinue) -match "listening")) { throw "Core did not start listening" }

  Write-Host "[gui-latency] starting GUI with probe report $ProbeReport"
  $script:GuiProc = Start-Process -FilePath $Gui -PassThru
  $hwnd = [IntPtr]::Zero
  $deadline = [DateTime]::UtcNow.AddSeconds(20)
  while ([DateTime]::UtcNow -lt $deadline) {
    $script:GuiProc.Refresh()
    if ($script:GuiProc.HasExited) { throw "GUI exited early with code $($script:GuiProc.ExitCode)" }
    if ($script:GuiProc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $script:GuiProc.MainWindowHandle; break }
    Start-Sleep -Milliseconds 120
  }
  if ($hwnd -eq [IntPtr]::Zero) { throw "GUI main window did not appear" }
  $script:Hwnd = $hwnd
  Start-Sleep -Milliseconds 2500
  $client = New-Object DottermGuiPerf+RECT
  [DottermGuiPerf]::GetClientRect($script:Hwnd, [ref]$client) | Out-Null
  $origin = New-Object DottermGuiPerf+POINT
  [DottermGuiPerf]::ClientToScreen($script:Hwnd, [ref]$origin) | Out-Null
  $script:Left = $origin.X; $script:Top = $origin.Y
  $script:Width = $client.Right - $client.Left; $script:Height = $client.Bottom - $client.Top
  # Disable IME for the test window so injected keys produce plain ASCII WM_CHAR.
  [DottermGuiPerf]::ImmAssociateContextEx($script:Hwnd, [IntPtr]::Zero, 0) | Out-Null
  [DottermGuiPerf]::ImmAssociateContext($script:Hwnd, [IntPtr]::Zero) | Out-Null
  $usHkl = [DottermGuiPerf]::LoadKeyboardLayout("00000409", 1)
  if ($usHkl -ne [IntPtr]::Zero) { [DottermGuiPerf]::PostMessage($script:Hwnd, 0x0050, [IntPtr]::Zero, $usHkl) | Out-Null }
  if (-not (Ensure-Foreground)) { throw "could not bring GUI to foreground" }
  # Focus the terminal by clicking inside the terminal area (away from sidebar/top bar).
  [DottermGuiPerf]::SetCursorPos($script:Left + $script:Width - 250, $script:Top + 240) | Out-Null
  Start-Sleep -Milliseconds 80
  [DottermGuiPerf]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 30
  [DottermGuiPerf]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
  Start-Sleep -Milliseconds 500
  [DottermGuiPerf]::ImmAssociateContextEx($script:Hwnd, [IntPtr]::Zero, 0) | Out-Null

  # Wait for the startup session + first probe paint.
  $deadline = [DateTime]::UtcNow.AddSeconds(15)
  $sid = $null
  while ([DateTime]::UtcNow -lt $deadline) {
    $s = Invoke-Cli @("session", "list")
    if ($s -and $s.data.Count -ge 1) { $sid = $s.data[0].id }
    $paints = @(Get-ProbeEvents | Where-Object { $_.event -eq "paint" })
    if ($sid -and $paints.Count -gt 0) {
      $last = Last-NonEmptyLine ($paints[$paints.Count - 1].text)
      if ($last -match ">") { break }
    }
    Start-Sleep -Milliseconds 100
  }
  if (-not $sid) { throw "GUI startup session did not open" }
  Write-Host "[gui-latency] session=$sid foreground_ok=$([DottermGuiPerf]::GetForegroundWindow() -eq $script:Hwnd)"
  if (-not (Ensure-Foreground)) { throw "could not focus GUI before sampling" }

  $firstVisible = New-Object System.Collections.Generic.List[double]
  $allVisible = New-Object System.Collections.Generic.List[double]
  $secondToAll = New-Object System.Collections.Generic.List[double]
  $guiInputToFirst = New-Object System.Collections.Generic.List[double]
  $guiInputToAll = New-Object System.Collections.Generic.List[double]
  $scriptToGuiInput = New-Object System.Collections.Generic.List[double]
  $paintMs = New-Object System.Collections.Generic.List[double]
  $rpcToDelta = New-Object System.Collections.Generic.List[double]
  $skipped = 0
  $samples = @()

  for ($iteration = 0; $iteration -lt $Iterations; $iteration++) {
    if (-not (Ensure-Foreground)) { $skipped++; Write-Host "  iter $iteration skipped: foreground not acquired"; continue }
    # Clear current line with Ctrl+C and wait until the prompt is the last line.
    [DottermGuiPerf]::CtrlC()
    $cleanDeadline = [DateTime]::UtcNow.AddSeconds(2)
    $promptReady = $false
    while ([DateTime]::UtcNow -lt $cleanDeadline) {
      Start-Sleep -Milliseconds 25
      $paints = @(Get-ProbeEvents | Where-Object { $_.event -eq "paint" })
      if ($paints.Count -gt 0) {
        $last = Last-NonEmptyLine ($paints[$paints.Count - 1].text)
        if ($last.TrimEnd().EndsWith(">")) { $promptReady = $true; break }
      }
    }
    if (-not $promptReady) { Start-Sleep -Milliseconds 80 }
    if (-not (Ensure-Foreground)) { $skipped++; Write-Host "  iter $iteration skipped: foreground lost before input"; continue }

    $probeBefore = (Get-ProbeEvents).Count
    $tFirst = Get-EpochUs
    [DottermGuiPerf]::TapChar('l')
    if ($KeyGapMs -gt 0) { Start-Sleep -Milliseconds $KeyGapMs }
    $tSecond = Get-EpochUs
    [DottermGuiPerf]::TapChar('l')

    $firstPaint = $null
    $allPaint = $null
    $waitDeadline = [DateTime]::UtcNow.AddSeconds(2)
    while ([DateTime]::UtcNow -lt $waitDeadline) {
      $events = Get-ProbeEvents
      foreach ($ev in $events) {
        if ($ev.event -ne "paint") { continue }
        if ([int64]$ev.t_us -lt [int64]$tFirst) { continue }
        $last = Last-NonEmptyLine ($ev.text)
        if (-not $firstPaint -and $last.EndsWith("l")) { $firstPaint = $ev }
        if (-not $allPaint -and $last.EndsWith("ll")) { $allPaint = $ev; break }
      }
      if ($allPaint) { break }
      Start-Sleep -Milliseconds 5
    }
    if (-not $allPaint) {
      $skipped++
      Write-Host "  iter $iteration skipped: painted 'll' not observed"
      continue
    }
    if (-not $firstPaint) { $firstPaint = $allPaint }

    $firstMs = ([double]$firstPaint.t_us - [double]$tFirst) / 1000.0
    $allMs = ([double]$allPaint.t_us - [double]$tFirst) / 1000.0
    $secondMs = ([double]$allPaint.t_us - [double]$tSecond) / 1000.0
    if ($firstMs -lt -50 -or $allMs -gt 2000) {
      $skipped++
      Write-Host "  iter $iteration skipped: implausible timing first=$firstMs all=$allMs (clock/test noise)"
      continue
    }
    $firstVisible.Add($firstMs)
    $allVisible.Add($allMs)
    $secondToAll.Add($secondMs)
    $paintMs.Add([double]$allPaint.paint_ms)
    # GUI probe internal timestamps for the two chars and deltas in this window
    # (slice by event index so cross-process clock offset never mis-selects).
    $events = Get-ProbeEvents
    $window = if ($probeBefore -lt $events.Count) { @($events[$probeBefore..($events.Count - 1)]) } else { @() }
    $inputs = @($window | Where-Object { $_.event -eq "input" })
    if ($inputs.Count -ge 1) {
      $guiInputToFirst.Add(([double]$firstPaint.t_us - [double]$inputs[0].t_us) / 1000.0)
      $guiInputToAll.Add(([double]$allPaint.t_us - [double]$inputs[0].t_us) / 1000.0)
      $scriptToGuiInput.Add(([double]$inputs[0].t_us - [double]$tFirst) / 1000.0)
    }
    $deltas = @($window | Where-Object { $_.event -eq "delta_applied" -and [int64]$_.t_us -ge [int64]$tSecond })
    if ($deltas.Count -ge 1) {
      $rpcToDelta.Add(([double]$deltas[0].t_us - [double]$tSecond) / 1000.0)
    }
    $samples += [pscustomobject]@{
      iteration = $iteration
      first_visible_ms = [Math]::Round($firstMs, 2)
      first_to_all_ms = [Math]::Round($allMs, 2)
      second_to_all_ms = [Math]::Round($secondMs, 2)
      paint_ms = [Math]::Round([double]$allPaint.paint_ms, 2)
      first_paint_t_us = $firstPaint.t_us
    }
    if (($iteration % 5) -eq 0) {
      Write-Host ("  iter {0}: first={1:F2}ms all={2:F2}ms paint={3:F2}ms" -f $iteration, $firstMs, $allMs, $allPaint.paint_ms)
    }
    Start-Sleep -Milliseconds 15
  }

  if ($firstVisible.Count -eq 0) { throw "no valid GUI latency samples (skipped=$skipped)" }

  # Optional shared-memory data plane check from Core metrics (when enabled).
  $coreMetrics = $null
  try { $coreMetrics = Invoke-Cli @("core", "metrics") } catch { }
  if ($CoreDataPlane -eq "shm") {
    $shmFrames = 0
    if ($coreMetrics -and $coreMetrics.data.shm_frames_sent) { $shmFrames = [int64]$coreMetrics.data.shm_frames_sent }
    if ($shmFrames -le 0) { throw "shared-memory data plane enabled but Core reported shm_frames_sent=$shmFrames" }
  }

  # -------------------------------------------------------------------------
  # Background / non-focusing mode check: CLI background open + input must not
  # change Core focus, the GUI active tab (rendered session), or steal OS focus.
  # -------------------------------------------------------------------------
  Write-Host "[gui-latency] background mode check (GUI active tab + Core focus + OS focus)"
  $focusBefore = Invoke-Cli @("session", "focus")
  $sidFocusBefore = $focusBefore.data.session_id
  if ($sidFocusBefore -ne $sid) { throw "expected focused session $sid before background check, got $sidFocusBefore" }
  $paintsBefore = @(Get-ProbeEvents | Where-Object { $_.event -eq "paint" })
  $activeBefore = if ($paintsBefore.Count -gt 0) { $paintsBefore[$paintsBefore.Count - 1].session_id } else { $null }
  if ($activeBefore -ne $sid) { throw "expected GUI active session $sid before background check, got $activeBefore" }
  if (-not (Ensure-Foreground)) { throw "GUI not foreground before background check" }
  $bgOpenStart = Get-EpochUs
  $bgOutRaw = & $Cli --socket $Socket --background session open gui-perf 2>$null
  if ($LASTEXITCODE -ne 0) { throw "background CLI session open failed: $bgOutRaw" }
  $bgOut = (($bgOutRaw -join "`n") | ConvertFrom-Json)
  $sidBg = $bgOut.data.id
  if (-not $sidBg -or $sidBg -eq $sid) { throw "background CLI session open returned invalid id: $bgOutRaw" }
  $focusAfterOpen = Invoke-Cli @("session", "focus")
  if ($focusAfterOpen.data.session_id -ne $sid) { throw "background open changed Core focus to $($focusAfterOpen.data.session_id)" }
  # GUI active tab must stay on the original session (paint event from the
  # SessionCreated notify, or any later paint, renders the active session id).
  $deadlineBg = [DateTime]::UtcNow.AddSeconds(3)
  $paintAfterOpen = $null
  while ([DateTime]::UtcNow -lt $deadlineBg) {
    $paints = @(Get-ProbeEvents | Where-Object { $_.event -eq "paint" -and [int64]$_.t_us -ge ($bgOpenStart - 200000) })
    if ($paints.Count -gt 0) { $paintAfterOpen = $paints[$paints.Count - 1]; break }
    Start-Sleep -Milliseconds 40
  }
  if (-not $paintAfterOpen) { throw "GUI did not repaint after background session open (active tab unverifiable)" }
  if ($paintAfterOpen.session_id -ne $sid) { throw "GUI active tab switched to $($paintAfterOpen.session_id) after background open (expected $sid)" }

  $bgMarker = "GUI_BG_MARK_91f3"
  $bgInputRaw = & $Cli --socket $Socket session input $sidBg --background --data "echo $bgMarker" 2>$null
  if ($LASTEXITCODE -ne 0) { throw "background CLI session input failed: $bgInputRaw" }
  $bgWaitRaw = & $Cli --socket $Socket --background session wait $sidBg --text $bgMarker --timeout-ms 15000 --interval-ms 100 2>$null
  if ($LASTEXITCODE -ne 0) { throw "background session did not receive input: $bgWaitRaw" }
  $focusAfterInput = Invoke-Cli @("session", "focus")
  if ($focusAfterInput.data.session_id -ne $sid) { throw "background input changed Core focus to $($focusAfterInput.data.session_id)" }
  Start-Sleep -Milliseconds 250
  $paintsAfterInput = @(Get-ProbeEvents | Where-Object { $_.event -eq "paint" })
  $activeAfterInput = if ($paintsAfterInput.Count -gt 0) { $paintsAfterInput[$paintsAfterInput.Count - 1].session_id } else { $null }
  if ($activeAfterInput -ne $sid) { throw "GUI active tab switched to $activeAfterInput after background input (expected $sid)" }
  $fgAfter = [DottermGuiPerf]::GetForegroundWindow()
  $fgOk = ($fgAfter -eq $script:Hwnd)
  if (-not $fgOk) { throw "OS foreground window changed away from GUI after background CLI operations" }
  $null = & $Cli --socket $Socket session close $sidBg 2>$null
  $focusAfterClose = Invoke-Cli @("session", "focus")
  if ($focusAfterClose.data.session_id -ne $sid) { throw "closing background session changed Core focus to $($focusAfterClose.data.session_id)" }
  $backgroundCheck = [pscustomobject]@{
    focused_session_id_before = $sid
    background_session_id = $sidBg
    focused_session_id_after_open = $focusAfterOpen.data.session_id
    focused_session_id_after_input = $focusAfterInput.data.session_id
    focused_session_id_after_close = $focusAfterClose.data.session_id
    gui_active_session_before = $activeBefore
    gui_active_session_after_open = $paintAfterOpen.session_id
    gui_active_session_after_input = $activeAfterInput
    os_foreground_kept_gui = $fgOk
  }
  Write-Host "  background CHECK PASSED (focus=$sid unchanged; GUI active tab=$sid unchanged; OS foreground=GUI)"
  if ($coreMetrics) {
    $shmInfo = "frames=$(if ($coreMetrics.data.shm_frames_sent) { $coreMetrics.data.shm_frames_sent } else { 0 }) bytes=$(if ($coreMetrics.data.shm_bytes_sent) { $coreMetrics.data.shm_bytes_sent } else { 0 }) fallbacks=$(if ($coreMetrics.data.shm_fallbacks) { $coreMetrics.data.shm_fallbacks } else { 0 })"
    Write-Host "  core metrics: $shmInfo ipc_frames=$($coreMetrics.data.frames_sent) ipc_bytes=$($coreMetrics.data.bytes_sent)"
  }

  $summary = [pscustomobject]@{
    iterations_requested = $Iterations
    iterations_valid = $firstVisible.Count
    iterations_skipped = $skipped
    key_gap_ms = $KeyGapMs
    kind = "gui_ll_typing_first_key_to_painted_frame"
    first_key_to_first_visible_ms = (StatsLine $firstVisible.ToArray())
    first_key_to_all_visible_ms = (StatsLine $allVisible.ToArray())
    second_key_to_all_visible_ms = (StatsLine $secondToAll.ToArray())
    gui_input_to_first_paint_ms = (StatsLine $guiInputToFirst.ToArray())
    gui_input_to_all_paint_ms = (StatsLine $guiInputToAll.ToArray())
    script_send_to_gui_input_ms = (StatsLine $scriptToGuiInput.ToArray())
    paint_prepaint_paint_ms = (StatsLine $paintMs.ToArray())
    second_key_to_delta_applied_ms = (StatsLine $rpcToDelta.ToArray())
    core_data_plane = $CoreDataPlane
    core_metrics = $coreMetrics
    background_check = $backgroundCheck
    note = "SendInput-based script clock (GetSystemTimePreciseAsFileTime, ~1ms) vs GUI SystemTime; paint = GPUI prepaint+paint completion (GPU present not included)."
    samples = $samples
  }
  $summaryPath = Join-Path $ArtifactDir "summary.json"
  $summary | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 $summaryPath
  Write-Host ""
  Write-Host "PERF gui_input_latency: valid=$($firstVisible.Count) skipped=$skipped key_gap_ms=$KeyGapMs data_plane=$CoreDataPlane"
  Write-Host "  first_key_to_first_visible_ms: $(StatsLine $firstVisible.ToArray())"
  Write-Host "  first_key_to_all_visible_ms:   $(StatsLine $allVisible.ToArray())"
  Write-Host "  second_key_to_all_visible_ms:  $(StatsLine $secondToAll.ToArray())"
  Write-Host "  gui_input_to_first_paint_ms:   $(StatsLine $guiInputToFirst.ToArray())"
  Write-Host "  gui_input_to_all_paint_ms:     $(StatsLine $guiInputToAll.ToArray())"
  Write-Host "  script_send_to_gui_input_ms:   $(StatsLine $scriptToGuiInput.ToArray())"
  Write-Host "  paint_prepaint_paint_ms:       $(StatsLine $paintMs.ToArray())"
  Write-Host "  second_key_to_delta_applied_ms:$(StatsLine $rpcToDelta.ToArray())"
  Write-Host "  report: $summaryPath (raw probe: $ProbeReport)"
}
catch {
  Write-Host "GUI LATENCY FAILED: $_" -ForegroundColor Red
  $script:Failed = $true
}
finally {
  Cleanup
}
if ($script:Failed) { exit 1 }
exit 0
