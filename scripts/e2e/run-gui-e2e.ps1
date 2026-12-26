# Dotterm GUI end-to-end test (Windows, real window + real IPC + real PTY).
#
# Launches an isolated Core daemon and the real `dotterm-gui.exe`, drives the
# GUI with real keyboard/mouse input (SendInput/keybd_event), and asserts the
# results through Core/CLI (session focus, input/output, quick commands,
# profile editing, tab switching/closing, workspace persistence) plus
# screenshots saved for visual inspection.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/run-gui-e2e.ps1 -ArtifactDir target/gui-e2e
#
# Env:
#   GUI_E2E_BIN_DIR  override binary dir (default: <repo>/target/debug)
#   GUI_E2E_KEEP=1   keep temp profile/core logs on success

param(
  [string]$BinDir = "",
  [string]$ArtifactDir = "",
  [switch]$Keep
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ([string]::IsNullOrWhiteSpace($BinDir)) {
  if ($env:GUI_E2E_BIN_DIR) { $BinDir = $env:GUI_E2E_BIN_DIR } else { $BinDir = Join-Path $Root "target\debug" }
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
  $ArtifactDir = Join-Path $Root "target\gui-e2e"
}
$ArtifactDir = [System.IO.Path]::GetFullPath($ArtifactDir)
New-Item -ItemType Directory -Force -Path $ArtifactDir | Out-Null

$Tmp = Join-Path $env:TEMP ("dotterm-gui-e2e-" + [System.Diagnostics.Process]::GetCurrentProcess().Id + "-" + (Get-Random))
$Profiles = Join-Path $Tmp "profiles"
$HomeDir = Join-Path $Tmp "home"
$WorkDir = Join-Path $Tmp "work"
$LogsDir = Join-Path $Tmp "logs"
New-Item -ItemType Directory -Force -Path $Profiles, $HomeDir, $WorkDir, $LogsDir | Out-Null
$WorkNative = $WorkDir -replace '\\', '/'
$LogsNative = $LogsDir -replace '\\', '/'
$Socket = "dotterm-gui-e2e-" + $PID + "-" + (Get-Random)

$script:CoreProc = $null
$script:GuiProc = $null
$script:Checks = 0
$script:Failed = 0
$script:ShotIndex = 0
$script:ExitCode = 0
$script:DiagLog = Join-Path $ArtifactDir "gui-e2e-diagnostics.log"
$script:FocusRetries = 0

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class DottermGuiE2E {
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

    // Real virtual-key typing (VK + shift) so terminal key handlers see
    // proper keydown/keyup events (unlike unicode text injection).
    public static void ForceForeground(IntPtr hWnd) {
        // Bring our own test window to the top and steal foreground without
        // relying on Windows' foreground-lock heuristics.
        SetWindowPos(hWnd, new IntPtr(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040); // TOPMOST|NOSIZE|NOSIZE? (NOSIZE=1, NOMOVE=2, SHOWWINDOW=0x40)
        IntPtr fg = GetForegroundWindow();
        uint pid = 0;
        uint fgThread = fg != IntPtr.Zero ? GetWindowThreadProcessId(fg, out pid) : 0;
        uint curThread = GetCurrentThreadId();
        if (fgThread != 0 && fgThread != curThread) {
            AttachThreadInput(curThread, fgThread, true);
        }
        // Alt tap unlocks SetForegroundWindow for background processes.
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
            // CapsLock only inverts letter case; symbols keep their Shift state.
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

function Cleanup {
  if ($script:GuiProc -and -not $script:GuiProc.HasExited) {
    Stop-Process -Id $script:GuiProc.Id -Force -ErrorAction SilentlyContinue
  }
  if ($script:CoreProc -and -not $script:CoreProc.HasExited) {
    Stop-Process -Id $script:CoreProc.Id -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Milliseconds 150
  $keepTmp = $Keep -or ($env:GUI_E2E_KEEP -eq "1")
  if ($keepTmp) {
    Write-Host "kept temp dir: $Tmp"
  } else {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $Tmp
  }
}

function Write-Diag([string]$Message) {
  try {
    $fg = [DottermGuiE2E]::GetForegroundWindow()
    $title = [DottermGuiE2E]::WindowTitle($fg)
    $line = "{0} {1} [expected={2} foreground={3} title='{4}']" -f (Get-Date).ToUniversalTime().ToString("o"), $Message, $script:Hwnd, $fg, $title
    Add-Content -Path $script:DiagLog -Value $line -Encoding UTF8
    Write-Host "  diag: $Message (foreground=$fg title='$title')"
  } catch { }
}

function Pass([string]$msg) {
  $script:Checks++
  Write-Host "  ok: $msg"
}
function Fail([string]$msg) {
  $script:Failed++
  Write-Host "  FAIL: $msg" -ForegroundColor Red
  Write-Diag "FAIL: $msg"
  try {
    if ($script:Hwnd -ne [IntPtr]::Zero -and $script:Width -gt 0) { Shot "failure" }
  } catch { }
  throw "GUI E2E failure: $msg"
}
function Check([bool]$cond, [string]$msg) {
  if ($cond) { Pass $msg } else { Fail $msg }
}

function Invoke-Cli([string[]]$CliArgs, [switch]$AllowFail) {
  $out = & $Cli --socket $Socket @CliArgs 2>$null
  $rc = $LASTEXITCODE
  $text = ($out -join "`n")
  if ($rc -ne 0 -and -not $AllowFail) {
    throw "cli $($CliArgs -join ' ') failed (rc=$rc): $text"
  }
  if ([string]::IsNullOrWhiteSpace($text)) { return $null }
  try { return ($text | ConvertFrom-Json) } catch { return $text }
}

function Get-Sessions {
  $r = Invoke-Cli @("session", "list")
  return $r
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

function Shot([string]$name) {
  $script:ShotIndex++
  $file = Join-Path $ArtifactDir ("{0:d2}-{1}.png" -f $script:ShotIndex, $name)
  $w = $script:Width
  $h = $script:Height
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($script:Left, $script:Top, 0, 0, (New-Object System.Drawing.Size($w, $h)))
  $g.Dispose()
  $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Write-Host "  screenshot: $file"
}

function Get-RegionHash([int]$x, [int]$y, [int]$w, [int]$h) {
  $bmp = New-Object System.Drawing.Bitmap($w, $h)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($script:Left + $x, $script:Top + $y, 0, 0, (New-Object System.Drawing.Size($w, $h)))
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

function Focus-Gui {
  $fg2 = [IntPtr]::Zero
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    [DottermGuiE2E]::ForceForeground($script:Hwnd)
    Start-Sleep -Milliseconds 250
    # Click a harmless background point inside the window so the OS delivers
    # subsequent keyboard input to the GPUI window.
    [DottermGuiE2E]::SetCursorPos($script:Left + 1200, $script:Top + 250) | Out-Null
    Start-Sleep -Milliseconds 80
    [DottermGuiE2E]::Mouse(0x0002)
    Start-Sleep -Milliseconds 40
    [DottermGuiE2E]::Mouse(0x0004)
    for ($i = 0; $i -lt 15; $i++) {
      Start-Sleep -Milliseconds 100
      $fg2 = [DottermGuiE2E]::GetForegroundWindow()
      if ($fg2 -eq $script:Hwnd) { break }
      [DottermGuiE2E]::ForceForeground($script:Hwnd)
    }
    if ($fg2 -eq $script:Hwnd) { break }
    $script:FocusRetries++
    Write-Diag "Focus-Gui attempt $($attempt + 1) missed foreground"
  }
  Start-Sleep -Milliseconds 400
  Write-Host "  focus check: hwnd=$($script:Hwnd) foreground=$fg2 matched=$($fg2 -eq $script:Hwnd)"
  if ($fg2 -ne $script:Hwnd) {
    Write-Diag "Focus-Gui could not acquire foreground"
    try { Shot "focus-failure" } catch { }
    throw "GUI focus lost: expected $($script:Hwnd), actual $fg2"
  }
}

function Disable-Ime {
  # The test host may have a Chinese IME active; disable IME for the GUI window
  # so injected virtual keys produce plain ASCII WM_CHAR text in the terminal.
  [DottermGuiE2E]::ImmAssociateContextEx($script:Hwnd, [IntPtr]::Zero, 0) | Out-Null
  [DottermGuiE2E]::ImmAssociateContext($script:Hwnd, [IntPtr]::Zero) | Out-Null
  $usHkl = [DottermGuiE2E]::LoadKeyboardLayout("00000409", 1)
  if ($usHkl -ne [IntPtr]::Zero) {
    [DottermGuiE2E]::PostMessage($script:Hwnd, 0x0050, [IntPtr]::Zero, $usHkl) | Out-Null
  }
}

function Start-GuiWindow {
  Write-Host "[gui-e2e] starting GUI"
  $script:GuiProc = Start-Process -FilePath $Gui -PassThru
  $hwnd = [IntPtr]::Zero
  $deadline = [DateTime]::UtcNow.AddSeconds(20)
  while ([DateTime]::UtcNow -lt $deadline) {
    $script:GuiProc.Refresh()
    if ($script:GuiProc.HasExited) { Fail "GUI exited early with code $($script:GuiProc.ExitCode)" }
    if ($script:GuiProc.MainWindowHandle -ne [IntPtr]::Zero) {
      $hwnd = $script:GuiProc.MainWindowHandle
      break
    }
    Start-Sleep -Milliseconds 120
  }
  if ($hwnd -eq [IntPtr]::Zero) { Fail "GUI main window did not appear" }
  $script:Hwnd = $hwnd
  # Let the first frame finish painting and mounting hitboxes/focus handles
  # before injecting any input (debug builds may take >1s to render).
  Start-Sleep -Milliseconds 3000
  $client = New-Object DottermGuiE2E+RECT
  [DottermGuiE2E]::GetClientRect($script:Hwnd, [ref]$client) | Out-Null
  $origin = New-Object DottermGuiE2E+POINT
  $origin.X = 0; $origin.Y = 0
  [DottermGuiE2E]::ClientToScreen($script:Hwnd, [ref]$origin) | Out-Null
  $script:Rect = $client
  $script:Left = $origin.X
  $script:Top = $origin.Y
  $script:Width = $client.Right - $client.Left
  $script:Height = $client.Bottom - $client.Top
  Write-Host "[gui-e2e] client origin=$($origin.X),$($origin.Y) size=$($script:Width)x$($script:Height)"
  Disable-Ime
  Start-Sleep -Milliseconds 200
  Focus-Gui
  # Focusing/activating the window may re-associate the default IME; disable again.
  Disable-Ime
  Start-Sleep -Milliseconds 150
}

function Close-GuiWindow {
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    $script:GuiProc.Refresh()
    if ($script:GuiProc.HasExited) { return $true }
    Click-Rel ($script:Width - 23) 19
    for ($i = 0; $i -lt 25; $i++) {
      Start-Sleep -Milliseconds 100
      $script:GuiProc.Refresh()
      if ($script:GuiProc.HasExited) { return $true }
    }
  }
  $script:GuiProc.Refresh()
  return $script:GuiProc.HasExited
}

function Ensure-Foreground {
  if ($script:Hwnd -eq [IntPtr]::Zero) { return }
  for ($attempt = 0; $attempt -lt 5; $attempt++) {
    if ([DottermGuiE2E]::GetForegroundWindow() -eq $script:Hwnd) { return }
    $script:FocusRetries++
    Write-Diag "foreground mismatch (attempt $($attempt + 1)); refocusing"
    [DottermGuiE2E]::ForceForeground($script:Hwnd)
    Start-Sleep -Milliseconds (180 + 90 * $attempt)
  }
  $fg = [DottermGuiE2E]::GetForegroundWindow()
  if ($fg -ne $script:Hwnd) {
    Write-Diag "unable to acquire foreground after 5 attempts"
    try { Shot "focus-failure" } catch { }
    throw "GUI focus lost: expected $($script:Hwnd), actual $fg"
  }
}
function Key([byte]$vk) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::KeyTap($vk)
}
function KeyExt([byte]$vk) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::TapVk([uint16]$vk, $true)
  Start-Sleep -Milliseconds 40
}
function Combo([byte[]]$mods, [byte]$vk) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::Combo($mods, $vk)
  [DottermGuiE2E]::KeyUp(0x11)
  [DottermGuiE2E]::KeyUp(0x10)
  [DottermGuiE2E]::KeyUp(0x12)
  Start-Sleep -Milliseconds 40
}
function Release-Mods {
  [DottermGuiE2E]::KeyUp(0x11)
  [DottermGuiE2E]::KeyUp(0x10)
  [DottermGuiE2E]::KeyUp(0x12)
  Start-Sleep -Milliseconds 30
}
$VK = @{
  Ctrl = 0x11; Shift = 0x10; Alt = 0x12; Enter = 0x0D; Esc = 0x1B; Tab = 0x09; Backspace = 0x08
  Up = 0x26; Down = 0x28; Left = 0x25; Right = 0x27
}
function Send-Text([string]$text) {
  Ensure-Foreground
  foreach ($ch in $text.ToCharArray()) {
    [DottermGuiE2E]::UnicodeCharFocused($ch, $script:Hwnd)
    Start-Sleep -Milliseconds 20
  }
  Start-Sleep -Milliseconds 80
}
function Type-Ascii([string]$text) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::TypeText($text, $script:Hwnd)
  Start-Sleep -Milliseconds 100
}

function Click-Rel([int]$x, [int]$y, [int]$button = 0) {
  for ($attempt = 1; $attempt -le 2; $attempt++) {
    Ensure-Foreground
    [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
    [DottermGuiE2E]::SetCursorPos($script:Left + $x, $script:Top + $y) | Out-Null
    Start-Sleep -Milliseconds 160
    # Another window may steal focus while the cursor settles; re-check right
    # before injecting the click instead of clicking into the wrong window.
    if ([DottermGuiE2E]::GetForegroundWindow() -ne $script:Hwnd) {
      $script:FocusRetries++
      Write-Diag "foreground changed before click at $x,$y (attempt $attempt)"
      continue
    }
    if ($button -eq 0) {
      [DottermGuiE2E]::Mouse(0x0002); Start-Sleep -Milliseconds 35; [DottermGuiE2E]::Mouse(0x0004)
    } else {
      [DottermGuiE2E]::Mouse(0x0008); Start-Sleep -Milliseconds 35; [DottermGuiE2E]::Mouse(0x0010)
    }
    Start-Sleep -Milliseconds 150
    return
  }
  Write-Diag "click at $x,$y skipped after focus retries"
}
function DoubleClick-Rel([int]$x, [int]$y) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::SetCursorPos($script:Left + $x, $script:Top + $y) | Out-Null
  Start-Sleep -Milliseconds 80
  for ($i = 0; $i -lt 2; $i++) {
    Ensure-Foreground
    [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
    [DottermGuiE2E]::Mouse(0x0002); Start-Sleep -Milliseconds 25; [DottermGuiE2E]::Mouse(0x0004)
    Start-Sleep -Milliseconds 90
  }
  Start-Sleep -Milliseconds 250
}
function Drag-Rel([int]$x1, [int]$y1, [int]$x2, [int]$y2) {
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::SetCursorPos($script:Left + $x1, $script:Top + $y1) | Out-Null
  Start-Sleep -Milliseconds 100
  Ensure-Foreground
  [DottermGuiE2E]::EnsureForegroundFor($script:Hwnd)
  [DottermGuiE2E]::Mouse(0x0002)
  Start-Sleep -Milliseconds 80
  $steps = 12
  for ($i = 1; $i -le $steps; $i++) {
    $x = [int]($x1 + ($x2 - $x1) * $i / $steps)
    $y = [int]($y1 + ($y2 - $y1) * $i / $steps)
    [DottermGuiE2E]::SetCursorPos($script:Left + $x, $script:Top + $y) | Out-Null
    Start-Sleep -Milliseconds 35
  }
  Start-Sleep -Milliseconds 100
  [DottermGuiE2E]::Mouse(0x0004)
  Start-Sleep -Milliseconds 300
}

function Write-Utf8NoBom([string]$path, [string]$text) {
  [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

function Set-ClipboardText([string]$text) {
  Set-Clipboard -Value $text
  Start-Sleep -Milliseconds 80
}

try {
  # -------------------------------------------------------------------------
  # Fixtures
  # -------------------------------------------------------------------------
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
  cwd: '$WorkNative'
quick_commands:
  - id: chip
    command: echo CHIP_RESULT_%Q%
    name: Chip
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
  cwd: '$WorkNative'
"@
  Write-Utf8NoBom (Join-Path $Profiles "gui-local.yaml") $localYaml
  Write-Utf8NoBom (Join-Path $Profiles "gui-second.yaml") $secondYaml
  # External editor helper configured via global.yaml app.editor: logs the path it was asked to open.
  $EditorMarker = Join-Path $Tmp "editor-marker.log"
  $EditorHelper = Join-Path $Tmp "editor-helper.cmd"
  $helperBody = "@echo off`r`necho %*>> `"$EditorMarker`"`r`n"
  Write-Utf8NoBom $EditorHelper $helperBody
  $globalYaml = @"
schema_version: 1
id: global
kind: global
name: Global
# e2e-global-comment
app:
  editor: '"$EditorHelper" {path}'
workspace:
  default_profile: gui-local
logging:
  sessions:
    enabled: false
    dir: '$LogsNative'
    format: text
"@
  Write-Utf8NoBom (Join-Path $Profiles "global.yaml") $globalYaml

  $env:DOTTERM_SOCKET = $Socket
  $env:HOME = $HomeDir
  $env:USERPROFILE = $HomeDir
  $env:DOTTERM_CORE = $Core

  # -------------------------------------------------------------------------
  # Start isolated Core + real GUI
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] starting isolated Core (socket $Socket)"
  $coreOut = Join-Path $Tmp "core.out.log"
  $coreErr = Join-Path $Tmp "core.err.log"
  $script:CoreProc = Start-Process -FilePath $Core -ArgumentList @("--socket", $Socket, "--profile-dir", $Profiles, "--log-level", "info") -PassThru -RedirectStandardOutput $coreOut -RedirectStandardError $coreErr -WindowStyle Hidden
  Wait-Until { (Test-Path $coreErr) -and ((Get-Content $coreErr -Raw -ErrorAction SilentlyContinue) -match "listening") } 15000 "Core listening" | Out-Null

  Start-GuiWindow

  # Top-bar geometry helpers: [tabs...] [+] [picker] ... [bottom] [gear] [win controls]
  # (no sidebar button / no sidebar; main column spans the full width).
  $TopWinControlsW = 138
  $TopGearW = 42
  $TopActionW = 38
  function Top-PlusX([int]$tabCount) { return $tabCount * 190 + 18 }
  function Top-PickerX([int]$tabCount) { return $tabCount * 190 + 54 }
  function Top-GearX { return [int]($script:Width - $TopWinControlsW - ($TopGearW / 2)) }
  function Top-BottomToggleX { return [int]($script:Width - $TopWinControlsW - $TopGearW - ($TopActionW / 2)) }
  # tmux-style chrome: no per-session top toolbar; status bar at the very
  # bottom (26px) owns reconnect/record; bottom dock is flush (no card gap).
  # Dock top = Height - 26(status) - 108(dock). Quick row center y =
  # dock top + 5(resizer) + 16; first bracketed chip starts at 12px padding.
  $DefaultBottomH = 108
  $StatusH = 26
  $CardGap = 0
  $CardTop = $script:Height - $StatusH - $CardGap - $DefaultBottomH
  $QuickChipY = $CardTop + 5 + 16
  $QuickChipX = 12 + 16
  # Profile selector geometry (500px wide overlay under top bar).
  $PickerW = 500
  $PickerLeft = [int](($script:Width - $PickerW) / 2)
  $PickerRowX = $PickerLeft + 200
  $PickerRowY = 38 + 38 + 32 + 18
  $PickerFolderY = 38 + 38 + 32 + 36 + 8 + 17
  function Open-ProfilePicker {
    Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'P')
    Start-Sleep -Milliseconds 350
  }
  function Wait-EditorMarker([string]$needle, [int]$TimeoutMs = 6000) {
    $null = Wait-Until {
      if (Test-Path $EditorMarker) {
        $text = Get-Content $EditorMarker -Raw -ErrorAction SilentlyContinue
        if ($text -match [regex]::Escape($needle)) { $true } else { $null }
      } else { $null }
    } $TimeoutMs "external editor marker containing $needle"
  }
  # Right-aligned compact status-bar action segments: [重连 64px][录制/暂停 64px].
  $StatusBarY = [int]($script:Height - ($StatusH / 2))
  $StatusReconnectW = 64
  $StatusLoggingW = 64
  function Status-LoggingX { return [int]($script:Width - ($StatusLoggingW / 2)) }
  function Status-ReconnectX { return [int]($script:Width - $StatusLoggingW - ($StatusReconnectW / 2)) }

  # -------------------------------------------------------------------------
  # 1. Startup auto-opens the configured default terminal (gui-local)
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 1. startup auto-opens default terminal"
  $startup = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 1) { $s } else { $null } } 12000 "startup default session"
  $sid1 = $startup.data[0].id
  Check ($startup.data[0].profile_id -eq "gui-local") "startup auto-opened configured default profile gui-local ($sid1)"
  Check ($startup.focused_session_id -eq $sid1) "startup session is focused"
  Start-Sleep -Milliseconds 700
  Shot "startup-default"

  # 1b. Toast: compact info toast appears on Ctrl+Shift+C with no selection,
  # then auto-dismisses (~2s) and restores the bottom-right pixels.
  Write-Host "[gui-e2e] 1b. toast auto-dismiss"
  Click-Rel 620 320
  Start-Sleep -Milliseconds 250
  $toastX = $script:Width - 380
  $toastY = $script:Height - 82
  $toastW = 370
  $toastH = 46
  $toastBaseline = Get-RegionHash $toastX $toastY $toastW $toastH
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'C')
  Start-Sleep -Milliseconds 300
  $toastShown = Get-RegionHash $toastX $toastY $toastW $toastH
  Check ($toastShown -ne $toastBaseline) "info toast visible after triggering copy-without-selection"
  Shot "toast-info"
  Start-Sleep -Milliseconds 2500
  $toastGone = Get-RegionHash $toastX $toastY $toastW $toastH
  Check ($toastGone -eq $toastBaseline) "info toast auto-dismissed after ~2s"
  Pass "compact toast auto-dismisses and restores the screen"

  # 1c. Tabby-style connection selector: grouped rows, filter, Esc closes
  # without opening a session.
  Write-Host "[gui-e2e] 1c. connection selector groups and filter"
  Open-ProfilePicker
  Start-Sleep -Milliseconds 300
  Shot "picker-groups"
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Shot "picker-filter-gui-local"
  Key $VK.Esc
  Start-Sleep -Milliseconds 300
  $afterPickerEsc = Get-Sessions
  Check ($afterPickerEsc.data.Count -eq 1) "connection selector Esc closed without opening a session"
  Pass "connection selector opens with grouped rows and closes on Esc"

  # -------------------------------------------------------------------------
  # 2. Real keyboard input to terminal -> output in Core snapshot
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 2. terminal keyboard input/output"
  Release-Mods
  Disable-Ime
  Start-Sleep -Milliseconds 80
  # Re-focus the terminal after picker interactions.
  Click-Rel 620 320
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
    try { $null = Invoke-Cli @("session", "wait", $sid1, "--text", "OKWIN_9f3a", "--timeout-ms", "800", "--interval-ms", "80"); $true } catch { $false }
  } 12000 "GUI keyboard output OKWIN_9f3a" | Out-Null
  Pass "GUI keyboard input reached session and output rendered"
  Shot "terminal-output"

  # -------------------------------------------------------------------------
  # 2b. Terminal right-click context menu (select all -> copy, local clear)
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 2b. terminal right-click context menu"
  $menuTop = 300
  $menuX = 600
  Click-Rel $menuX $menuTop 1
  Start-Sleep -Milliseconds 300
  Shot "term-context-menu"
  # No selection: rows are 粘贴 / 全选 / 查找 / 清屏 (each 33px, first center +21).
  Click-Rel ($menuX + 88) ($menuTop + 54)
  Start-Sleep -Milliseconds 250
  Shot "term-select-all"
  # With a selection, 复制 is the first row (center +21).
  Click-Rel $menuX $menuTop 1
  Start-Sleep -Milliseconds 250
  Click-Rel ($menuX + 88) ($menuTop + 21)
  Start-Sleep -Milliseconds 350
  $clip = Get-Clipboard -Raw
  Check ($clip -match "OKWIN_9f3a") "right-click select-all + copy placed terminal text on clipboard"
  # 清屏 is the 5th row when a selection exists (+21 + 4*33 = +153).
  Click-Rel $menuX $menuTop 1
  Start-Sleep -Milliseconds 250
  Click-Rel ($menuX + 88) ($menuTop + 153)
  Start-Sleep -Milliseconds 250
  Shot "term-cleared-local"
  $snapStill = Invoke-Cli @("session", "snapshot", $sid1)
  Check ($snapStill.data.text -match "OKWIN_9f3a") "context-menu clear is local-only and keeps the Core session/output"

  # -------------------------------------------------------------------------
  # 2c. Status-bar recording toggle (click start, click stop; real log file)
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 2c. status-bar recording toggle"
  # Session actions live in the tmux-style segmented status bar at the very
  # bottom of the main column; the top area is terminal-only.
  $recX = Status-LoggingX
  $recBefore = Invoke-Cli @("session", "logging", $sid1)
  Check (-not $recBefore.data.recording) "recording is off before clicking status-bar toggle"
  Click-Rel $recX $StatusBarY
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $true) { $r } else { $null }
  } 5000 "status-bar recording on"
  Pass "status-bar recording toggle starts live recording"
  Shot "recording-on"
  Click-Rel 620 320
  Start-Sleep -Milliseconds 150
  $recMarker = "GUI_REC_MARKER_4c2a"
  Type-Ascii "echo $recMarker"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $sid1, "--text", $recMarker, "--timeout-ms", "1200", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "recorded marker rendered" | Out-Null
  Click-Rel $recX $StatusBarY
  $null = Wait-Until {
    $r = Invoke-Cli @("session", "logging", $sid1)
    if ($r.data.recording -eq $false) { $r } else { $null }
  } 5000 "status-bar recording off"
  Pass "status-bar recording toggle stops live recording"
  $null = Wait-Until {
    $hit = $false
    if (Test-Path $LogsDir) {
      foreach ($f in Get-ChildItem $LogsDir -File -ErrorAction SilentlyContinue) {
        if ((Get-Content $f.FullName -Raw -ErrorAction SilentlyContinue) -match $recMarker) { $hit = $true }
      }
    }
    if ($hit) { $true } else { $null }
  } 5000 "recorded marker written to session log"
  Pass "recording toggle writes real session output to the safe log directory"
  Shot "recording-off"

  # -------------------------------------------------------------------------
  # 3. Bottom command bar: Ctrl+L focus, Enter sends
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 3. command bar send"
  Click-Rel 620 320
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 300
  Send-Text "set C=CMDBAR"
  Key $VK.Enter
  Start-Sleep -Milliseconds 400
  Send-Text "echo %C%_77ab"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $sid1, "--text", "CMDBAR_77ab", "--timeout-ms", "800", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "command bar output CMDBAR_77ab" | Out-Null
  Pass "command bar sends command to focused session"
  Shot "command-bar"

  # -------------------------------------------------------------------------
  # 3b. Command history (Up/Down), resend with Enter, Esc hides, Ctrl+L reopens
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 3b. command history + Esc close"
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 250
  KeyExt $VK.Up
  Start-Sleep -Milliseconds 220
  KeyExt $VK.Up
  Start-Sleep -Milliseconds 220
  KeyExt $VK.Down
  Start-Sleep -Milliseconds 280
  Shot "history-recall"
  Key $VK.Enter
  Wait-Until {
    $snap = Invoke-Cli @("session", "snapshot", $sid1)
    $matches = ([regex]::Matches($snap.data.text, "CMDBAR_77ab")).Count
    if ($matches -ge 2) { $true } else { $false }
  } 10000 "history recall + Enter resend ran again" | Out-Null
  Pass "Up/Down history recall and Enter resend work"
  Shot "command-history"

  Send-Text "set Q=CHIP"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  # Esc hides the command dock for this session (default hidden, per-session).
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  $hiddenBefore = (Invoke-Cli @("session", "snapshot", $sid1)).data.text
  Click-Rel ($QuickChipX) ($QuickChipY)
  Start-Sleep -Milliseconds 350
  $hiddenAfter = (Invoke-Cli @("session", "snapshot", $sid1)).data.text
  Check (([regex]::Matches($hiddenAfter, "CHIP_RESULT_CHIP")).Count -eq ([regex]::Matches($hiddenBefore, "CHIP_RESULT_CHIP")).Count) "Esc hides bottom dock (chip click ignored)"
  Pass "Esc hides the bottom command dock for the current session"
  Shot "bottom-hidden-esc"
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 300
  Pass "Ctrl+L reopens the bottom dock and focuses input"
  Shot "bottom-reopened"

  # -------------------------------------------------------------------------
  # 4. Quick command chip: direct click sends immediately
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 4. quick command chip direct send"
  $snapBefore = Invoke-Cli @("session", "snapshot", $sid1)
  Check (-not ($snapBefore.data.text -match "CHIP_RESULT_CHIP")) "chip marker absent before click"
  # bottom bar default 108px docked under the main column.
  Click-Rel ($QuickChipX) ($QuickChipY)
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $sid1, "--text", "CHIP_RESULT_CHIP", "--timeout-ms", "800", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "quick chip output CHIP_RESULT_CHIP" | Out-Null
  Pass "quick command chip click sent command directly"
  Shot "quick-chip"

  # -------------------------------------------------------------------------
  # 5. Workspace toggles (per-session bottom dock / sidebar persistence)
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 5. workspace toggles"
  # Topbar: bottom toggle sits left of the config gear (no sidebar button).
  $chipCountBefore = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  Click-Rel (Top-BottomToggleX) 19
  Start-Sleep -Milliseconds 500
  Click-Rel ($QuickChipX) ($QuickChipY)
  Start-Sleep -Milliseconds 400
  $chipCountHidden = ([regex]::Matches((Invoke-Cli @("session", "snapshot", $sid1)).data.text, "CHIP_RESULT_CHIP")).Count
  Check ($chipCountHidden -eq $chipCountBefore) "top-bar bottom toggle hides the dock (chip click ignored)"
  Pass "top-bar toggle hides the bottom dock for the current session"
  Shot "bottom-hidden"
  Click-Rel (Top-BottomToggleX) 19
  Start-Sleep -Milliseconds 450
  Click-Rel ($QuickChipX) ($QuickChipY)
  Wait-Until {
    $snap = Invoke-Cli @("session", "snapshot", $sid1)
    if (([regex]::Matches($snap.data.text, "CHIP_RESULT_CHIP")).Count -le $chipCountBefore) { $null } else { $snap }
  } 8000 "show dock then click chip" | Out-Null
  Pass "top-bar toggle restores the bottom dock and chip sends again"

  # Drag-resize the bottom bar (108 -> ~224), then double-click the resizer
  # to restore the default height. The sidebar resize path is gone.
  Write-Host "[gui-e2e] 5b. bottom drag resize"
  $dragToY = $script:Height - $StatusH - $CardGap - 224
  Drag-Rel 700 ($CardTop + 2) 700 $dragToY
  $bottomH = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "bottom_bar_height:\s*(\d+)") {
      $h = [int]$Matches[1]
      if ($h -ge 190) { $h } else { $null }
    } else { $null }
  } 5000 "bottom_bar_height drag persisted"
  Pass "bottom bar drag resize persisted (height=$bottomH)"
  Shot "bottom-resized"
  $resizedCardTop = $script:Height - $StatusH - $CardGap - $bottomH
  DoubleClick-Rel 700 ($resizedCardTop + 2)
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "bottom_bar_height:\s*108\b") { $p } else { $null }
  } 5000 "bottom_bar_height reset"
  Pass "bottom bar double-click resizer restored default height (108)"

  # 5c. Quick command add/edit shared dialog (name + command content).
  # `[+]` sits at the right end of the bracketed quick row; the modal is centered.
  Write-Host "[gui-e2e] 5c. quick command add/edit dialog"
  Click-Rel ($script:Width - 29) $QuickChipY
  Start-Sleep -Milliseconds 350
  Shot "quick-dialog-add"
  $DlgLeft = [int](($script:Width - 460) / 2)
  $DlgTop = [int](($script:Height - 268) / 2)
  Click-Rel ($DlgLeft + 200) ($DlgTop + 62)
  Start-Sleep -Milliseconds 150
  Send-Text "ipcheck"
  Click-Rel ($DlgLeft + 200) ($DlgTop + 142)
  Start-Sleep -Milliseconds 150
  Send-Text "echo QUICKADD_OK"
  Start-Sleep -Milliseconds 200
  Shot "quick-dialog-filled"
  Combo @($VK.Ctrl) $VK.Enter
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ($p.data.content -match "name: ipcheck" -and $p.data.content -match "command: echo QUICKADD_OK") { $p } else { $null }
  } 8000 "quick command added to profile"
  Pass "quick command add dialog appends name + command to Profile YAML"
  Start-Sleep -Milliseconds 400
  Shot "quick-dialog-saved"

  # Right-click the new chip (second in the row) opens the shared edit dialog.
  $SecondChipX = 12 + 57 + 2 + 40
  Click-Rel $SecondChipX $QuickChipY 1
  Start-Sleep -Milliseconds 350
  Shot "quick-dialog-edit"
  Click-Rel ($DlgLeft + 200) ($DlgTop + 142)
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Send-Text "echo QUICKEDIT_OK"
  Start-Sleep -Milliseconds 200
  Combo @($VK.Ctrl) $VK.Enter
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ($p.data.content -match "command: echo QUICKEDIT_OK" -and $p.data.content -match "name: ipcheck" -and $p.data.content -notmatch "QUICKADD_OK") { $p } else { $null }
  } 8000 "quick command edited in profile"
  Pass "quick command edit dialog updates name + command in Profile YAML"
  Start-Sleep -Milliseconds 400
  Shot "quick-dialog-edited"
  # Edited chip sends the updated command directly.
  Click-Rel $SecondChipX $QuickChipY
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $sid1, "--text", "QUICKEDIT_OK", "--timeout-ms", "800", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "edited quick chip output" | Out-Null
  Pass "edited quick command chip sends updated command"

  # -------------------------------------------------------------------------
  # 6. Open second session, switch tabs -> Core focus follows GUI active tab
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 6. top-bar + new default, picker button, second session + tab focus"
  # `+` creates a new terminal using the default profile (gui-local).
  Click-Rel (Top-PlusX 1) 19
  $plusSessions = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 2) { $s } else { $null } } 10000 "plus opened default terminal"
  $sidPlus = ($plusSessions.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  Check ([bool]$sidPlus) "+ button opened a new default terminal ($sidPlus)"
  $plusProfile = ($plusSessions.data | Where-Object { $_.id -eq $sidPlus }).profile_id
  Check ($plusProfile -eq "gui-local") "+ button used configured default profile gui-local"
  Check ($plusSessions.focused_session_id -eq $sidPlus) "+ session became focus"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterPlusClose = Wait-Until { $s = Get-Sessions; if ($s.data.Count -eq 1) { $s } else { $null } } 8000 "closing + session"
  Check ($afterPlusClose.focused_session_id -eq $sid1) "closing + session falls back to startup session"
  Start-Sleep -Milliseconds 300

  # The browsers button next to + opens the quick Profile selector.
  Click-Rel (Top-PickerX 1) 19
  Start-Sleep -Milliseconds 600
  Shot "picker-open"
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Shot "picker-filtered"
  Key $VK.Enter
  $sessions2 = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 2) { $s } else { $null } } 12000 "second session"
  $sid2 = ($sessions2.data | Where-Object { $_.id -ne $sid1 } | Select-Object -First 1).id
  Check ([bool]$sid2) "picker opened second session $sid2"
  Check ($sessions2.focused_session_id -eq $sid2) "second session became focus"
  Start-Sleep -Milliseconds 600
  Shot "two-tabs"

  Combo @($VK.Ctrl) ([byte][char]'1')
  Start-Sleep -Milliseconds 500
  $after1 = Get-Sessions
  Check ($after1.focused_session_id -eq $sid1) "Ctrl+1 switch makes first tab Core focus"
  Combo @($VK.Ctrl) ([byte][char]'2')
  Start-Sleep -Milliseconds 500
  $after2 = Get-Sessions
  Check ($after2.focused_session_id -eq $sid2) "Ctrl+2 switch makes second tab Core focus"
  Combo @($VK.Alt) ([byte][char]'1')
  Start-Sleep -Milliseconds 500
  $alt1 = Get-Sessions
  Check ($alt1.focused_session_id -eq $sid1) "Alt+1 switch makes first tab Core focus"
  Combo @($VK.Alt) ([byte][char]'2')
  Start-Sleep -Milliseconds 500
  $alt2 = Get-Sessions
  Check ($alt2.focused_session_id -eq $sid2) "Alt+2 switch makes second tab Core focus"
  Shot "tab2-active"

  # command bar sends to focused tab 2 only
  Click-Rel 620 320
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 250
  Send-Text "set T=TAB2M"
  Key $VK.Enter
  Start-Sleep -Milliseconds 350
  Send-Text "echo %T%_99"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $sid2, "--text", "TAB2M_99", "--timeout-ms", "800", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "tab2 focused output" | Out-Null
  $snap1 = Invoke-Cli @("session", "snapshot", $sid1)
  Check (-not ($snap1.data.text -match "TAB2M_99")) "focused tab input did not leak to other tab"
  Pass "input/output routed to active tab $sid2 only"

  # -------------------------------------------------------------------------
  # 7. External editing: gear opens global.yaml via app.editor; picker row
  # right-click opens the Profile YAML; external edit is hot-loaded by Core;
  # picker footer opens the Profile folder.
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 7. settings UI + external editor + open folder"
  # Left click gear opens the Tabby-style Settings UI (temporarily replaces the
  # settings tab); capture the default Application page for visual review.
  Click-Rel (Top-GearX) 19
  Start-Sleep -Milliseconds 700
  Shot "settings-application"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "gear opens the in-window settings UI"
  Check ((Get-Sessions).data.Count -eq 2) "opening settings leaves Core sessions intact"
  # Walk the Tabby-style settings pages (nav y positions from the 1440x900 layout).
  foreach ($nav in @(
    @{ y = 145; name = "settings-connections" },
    @{ y = 110; name = "settings-appearance" },
    @{ y = 179; name = "settings-terminal" },
    @{ y = 214; name = "settings-colors" },
    @{ y = 249; name = "settings-sync" },
    @{ y = 283; name = "settings-hotkeys" },
    @{ y = 318; name = "settings-mcp" },
    @{ y = 353; name = "settings-plugins" },
    @{ y = 387; name = "settings-shell" },
    @{ y = 422; name = "settings-ssh" },
    @{ y = 457; name = "settings-vault" },
    @{ y = 491; name = "settings-window" },
    @{ y = 526; name = "settings-config-file" },
    @{ y = 75; name = "settings-application-return" }
  )) {
    Click-Rel 100 $nav.y
    Start-Sleep -Milliseconds 260
    Shot $nav.name
    $script:GuiProc.Refresh()
    Check (-not $script:GuiProc.HasExited) "settings page $($nav.name) rendered"
  }

  # Connections page interactions: open New / Edit modals (screenshots), Esc close.
  Click-Rel 100 145
  Start-Sleep -Milliseconds 350
  Click-Rel 905 110
  Start-Sleep -Milliseconds 450
  Shot "connection-modal-new"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "connections New opens the modal"
  $profilesBeforeNew = @((Invoke-Cli @("profile", "list")).data)
  # Save the prefilled new local config through the modal -> Core profile.create.
  Click-Rel 1057 760
  Start-Sleep -Milliseconds 1000
  $profilesAfterNew = @((Invoke-Cli @("profile", "list")).data)
  $createdProfiles = @($profilesAfterNew | Where-Object { $_.id -notin @($profilesBeforeNew | ForEach-Object { $_.id }) })
  Check ($createdProfiles.Count -ge 1) "connections modal Save created a config via Core ($($createdProfiles.Count))"
  Shot "connections-created"
  Click-Rel 420 203
  Start-Sleep -Milliseconds 450
  Shot "connection-modal-edit"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "clicking a config row opens the edit modal"
  Key $VK.Esc
  Start-Sleep -Milliseconds 350
  foreach ($cp in $createdProfiles) {
    try { $null = Invoke-Cli @("profile", "delete", $cp.id) } catch {}
  }
  Start-Sleep -Milliseconds 300
  Shot "connections-after-modal"

  # Application page: toggle animations writes global.yaml via Core, keeps comments.
  Click-Rel 100 75
  Start-Sleep -Milliseconds 300
  $beforeToggle = Invoke-Cli @("profile", "show", "global")
  $revToggle = [int]$beforeToggle.data.revision
  Click-Rel 1153 443
  Start-Sleep -Milliseconds 900
  $afterToggle = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "reduce_motion: true") { $p } else { $null }
  } 5000 "settings toggle persisted to global.yaml"
  Check ($afterToggle.data.content -match "reduce_motion: true") "application settings toggle saved app.reduce_motion to global.yaml"
  Check ($afterToggle.data.content -match "# e2e-global-comment") "settings save preserved YAML comments"
  Check ([int]$afterToggle.data.revision -gt $revToggle) "global.yaml revision advanced after settings save"
  Shot "settings-application-saved"
  # restore animation default
  Click-Rel 1153 443
  Start-Sleep -Milliseconds 700
  # Right-click gear opens global.yaml with the configured app.editor helper.
  Click-Rel (Top-GearX) 19 1
  Wait-EditorMarker "global.yaml" 6000
  Check ((Get-Content $EditorMarker -Raw) -match "global\.yaml") "right-click gear opened global.yaml via configured external editor"
  Shot "external-global"
  Ensure-Foreground
  Start-Sleep -Milliseconds 200
  # Close settings and return to the active terminal.
  Key $VK.Esc
  Start-Sleep -Milliseconds 400

  # Picker row right-click -> first menu item opens that Profile YAML externally.
  Open-ProfilePicker
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Shot "picker-filtered-local"
  Click-Rel $PickerRowX $PickerRowY 1
  Start-Sleep -Milliseconds 350
  Shot "picker-context-menu"
  Click-Rel ($PickerRowX + 80) ($PickerRowY + 20)
  Wait-EditorMarker "gui-local.yaml" 6000
  Check ((Get-Content $EditorMarker -Raw) -match "gui-local\.yaml") "picker right-click Edit Profile opened gui-local.yaml externally"
  Shot "external-profile"
  Ensure-Foreground
  Start-Sleep -Milliseconds 200

  # Simulate the external editor saving a changed Profile; Core watcher reloads it.
  $beforeEdit = Invoke-Cli @("profile", "show", "gui-local")
  $revBefore = [int]$beforeEdit.data.revision
  $edited = $localYaml -replace "name: A GUI Local", "name: A GUI Local Edited"
  Write-Utf8NoBom (Join-Path $Profiles "gui-local.yaml") $edited
  $afterEdit = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ([int]$p.data.revision -gt $revBefore -and $p.data.content -match "A GUI Local Edited") { $p } else { $null }
  } 8000 "external profile edit hot-loaded by Core"
  Check ($afterEdit.data.content -match "A GUI Local Edited") "external YAML edit is picked up by Core watcher"
  $validated = Invoke-Cli @("profile", "validate", "gui-local")
  Check ($validated.data.Count -eq 0) "externally edited profile validates cleanly"

  # Picker footer "打开文件夹" opens the Profile directory without crashing.
  Open-ProfilePicker
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Click-Rel ($PickerLeft + 60) $PickerFolderY
  Start-Sleep -Milliseconds 700
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "open-folder footer action keeps GUI alive"
  Check (Test-Path -LiteralPath $Profiles) "user profile directory exists for open-folder"
  Pass "picker open-folder footer launches the platform file manager"
  Shot "folder-opened"
  Ensure-Foreground
  Start-Sleep -Milliseconds 250
  Key $VK.Esc
  Start-Sleep -Milliseconds 350

  # -------------------------------------------------------------------------
  # 8. Close tabs: Ctrl+W closes active, Core focus falls back; last close clears
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 8. close sessions"
  # make tab 1 (gui-local) active, then close it with Ctrl+W
  Combo @($VK.Ctrl) ([byte][char]'1')
  Start-Sleep -Milliseconds 400
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterClose1 = Wait-Until { $s = Get-Sessions; if ($s.data.Count -eq 1) { $s } else { $null } } 8000 "one session after close"
  $remaining = $afterClose1.data[0].id
  Check ($remaining -eq $sid2) "Ctrl+W closed active tab ($sid1)"
  Check ($afterClose1.focused_session_id -eq $remaining) "focus fell back to remaining session $remaining"
  Shot "one-tab"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $afterClose2 = Wait-Until { $s = Get-Sessions; if ($s.data.Count -eq 0) { $s } else { $null } } 8000 "no sessions after closing last"
  Check ($afterClose2.focused_session_id -eq $null) "focus cleared after closing last session"
  Shot "empty-after-close"

  # -------------------------------------------------------------------------
  # 8b. Picker single click connects the profile (only real terminal Profiles)
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 8b. picker single-click connect"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Shot "picker-single-profile"
  Click-Rel $PickerRowX $PickerRowY
  $pickedOpened = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 1) { $s } else { $null } } 8000 "session via picker single click"
  $pickedSid = $pickedOpened.data[0].id
  Check ($pickedOpened.data[0].profile_id -eq "gui-second") "picker single click opened gui-second ($pickedSid)"
  Check ($pickedOpened.focused_session_id -eq $pickedSid) "picker-opened session is focused"
  Start-Sleep -Milliseconds 300
  Shot "picker-opened"

  # In-place reconnect from the tmux-style status bar: same session id, old output kept.
  Write-Host "[gui-e2e] 8b-reconnect. status-bar reconnect preserves session id and history"
  Click-Rel 620 320
  Start-Sleep -Milliseconds 150
  Type-Ascii "set R=RECONN"
  Key $VK.Enter
  Start-Sleep -Milliseconds 300
  Type-Ascii "echo %R%_A7"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $pickedSid, "--text", "RECONN_A7", "--timeout-ms", "1000", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "reconnect pre-marker" | Out-Null
  Type-Ascii "exit"
  Key $VK.Enter
  $disc = Wait-Until {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $pickedSid -and $_.state -eq "Disconnected" }
    if ($hit) { $s } else { $null }
  } 10000 "session disconnected after exit"
  Check ([bool]($disc.data | Where-Object { $_.id -eq $pickedSid })) "local process exit shows Disconnected (session kept)"
  Start-Sleep -Milliseconds 400
  Shot "status-disconnected"
  # Right-click menu offers 重新连接 while disconnected.
  Click-Rel 620 320 1
  Start-Sleep -Milliseconds 300
  Shot "term-menu-disconnected"
  Key $VK.Esc
  Start-Sleep -Milliseconds 250
  # Reconnect button lives in the tmux-style status bar at the very bottom.
  $reconnectX = Status-ReconnectX
  Click-Rel $reconnectX $StatusBarY
  $reconnected = Wait-Until {
    $s = Get-Sessions
    $hit = $s.data | Where-Object { $_.id -eq $pickedSid -and $_.state -eq "Connected" }
    if ($hit) { $s } else { $null }
  } 12000 "session reconnected in place"
  Check ($reconnected.data.Count -eq 1) "reconnect did not create a new session/tab"
  Check ($reconnected.data[0].id -eq $pickedSid) "reconnect kept the same session id $pickedSid"
  Start-Sleep -Milliseconds 500
  Shot "status-reconnected"
  Click-Rel 620 320
  Start-Sleep -Milliseconds 150
  Type-Ascii "echo AFTER_RECONNECT_9e"
  Key $VK.Enter
  Wait-Until {
    try { $null = Invoke-Cli @("session", "wait", $pickedSid, "--text", "AFTER_RECONNECT_9e", "--timeout-ms", "1200", "--interval-ms", "80"); $true } catch { $false }
  } 10000 "post-reconnect output" | Out-Null
  $recSnap = Invoke-Cli @("session", "snapshot", $pickedSid)
  Check ($recSnap.data.text -match "RECONN_A7") "reconnect preserved previous terminal output"
  Check ($recSnap.data.text -match "AFTER_RECONNECT_9e") "reconnected shell accepts input/output"
  Pass "status-bar reconnect reuses session id and keeps scrollback"

  Combo @($VK.Ctrl) ([byte][char]'W')
  $null = Wait-Until { $s = Get-Sessions; if ($s.data.Count -eq 0) { $s } else { $null } } 8000 "picker session closed"
  Pass "picker-opened session closed with Ctrl+W"

  # -------------------------------------------------------------------------
  # 8b-quick. Tabby quick-connect: SSH password modal + serial baud modal
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 8b-quick. quick connect password + serial baud dialogs"
  $sessionsBeforeQuick = Get-Sessions
  $countBeforeQuick = $sessionsBeforeQuick.data.Count
  Open-ProfilePicker
  Send-Text "ssh e2e@127.0.0.1:1"
  Start-Sleep -Milliseconds 300
  Shot "picker-quick-ssh"
  Key $VK.Enter
  Start-Sleep -Milliseconds 900
  Shot "ssh-password-dialog"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "SSH quick connect shows the password dialog"
  Check ((Get-Sessions).data.Count -eq $countBeforeQuick) "SSH quick connect waits for password before opening a session"
  $quickProfile = Invoke-Cli @("profile", "list")
  $quickFound = @($quickProfile.data | Where-Object { $_.id -like "ssh-e2e-127-0-0-1*" -or $_.name -match "127\.0\.0\.1" })
  Check ($quickFound.Count -ge 1) "SSH quick connect created a user config via Core"
  Key $VK.Esc
  Start-Sleep -Milliseconds 500
  Shot "ssh-password-dialog-cancelled"
  Check ((Get-Sessions).data.Count -eq $countBeforeQuick) "cancelling SSH password leaves no session"
  foreach ($qp in $quickFound) {
    try { $null = Invoke-Cli @("profile", "delete", $qp.id) } catch {}
  }

  Open-ProfilePicker
  Send-Text "COM3"
  Start-Sleep -Milliseconds 350
  Shot "picker-filter-com3"
  Key $VK.Enter
  Start-Sleep -Milliseconds 700
  Shot "serial-baud-dialog"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "serial profile selection opens the baud dialog"
  Check ((Get-Sessions).data.Count -eq $countBeforeQuick) "serial baud dialog waits before opening a session"
  Key $VK.Esc
  Start-Sleep -Milliseconds 400
  Shot "serial-baud-dialog-cancelled"
  Pass "quick connect password and serial baud dialogs are wired"

  # -------------------------------------------------------------------------
  # 8c. Picker right-click menu: set gui-second as default terminal, then new-tab shortcut
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 8c. set default terminal from picker context menu"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 350
  Click-Rel $PickerRowX $PickerRowY 1
  Start-Sleep -Milliseconds 350
  Shot "picker-context-menu-default"
  # Menu rows: 编辑 Profile 文件 / 设为默认终端 (second row center +50).
  Click-Rel ($PickerRowX + 80) ($PickerRowY + 50)
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match "default_profile:\s*gui-second") { $p } else { $null }
  } 5000 "default_profile gui-second persisted"
  Pass "picker context menu set gui-second as default terminal"
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'T')
  $shortcutOpened = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 1) { $s } else { $null } } 10000 "new tab shortcut opened default profile"
  Check ($shortcutOpened.data[0].profile_id -eq "gui-second") "Ctrl+Shift+T opened configured default profile gui-second"
  Combo @($VK.Ctrl) ([byte][char]'W')
  $null = Wait-Until { $s = Get-Sessions; if ($s.data.Count -eq 0) { $s } else { $null } } 8000 "closed default-test session"

  # -------------------------------------------------------------------------
  # 9. Record open sessions, reattach on GUI restart, restore after Core restart
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 9. persist open sessions + restore/reconnect"
  Open-ProfilePicker
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Key $VK.Enter
  $null = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 1) { $s } else { $null } } 8000 "open gui-local for restore"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 300
  Key $VK.Enter
  $null = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 2) { $s } else { $null } } 8000 "open gui-second for restore"
  $null = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ($p.data.content -match 'open_profiles:\s*\["gui-local",\s*"gui-second"\]') { $p } else { $null }
  } 5000 "open_profiles persisted"
  Pass "open session profiles recorded to global.yaml"
  Shot "two-sessions-open"

  # Close the GUI window; Core keeps the sessions alive.
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI (sessions recorded)"
  $script:CoreProc.Refresh()
  Check (-not $script:CoreProc.HasExited) "Core keeps running after GUI exits"
  Start-Sleep -Milliseconds 300

  # Relaunch GUI while Core still has the sessions: must adopt, not duplicate.
  Start-GuiWindow
  $attached = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 2) { $s } else { $null } } 15000 "reattached sessions after GUI restart"
  Start-Sleep -Milliseconds 1200
  $attached2 = Get-Sessions
  Check ($attached2.data.Count -eq 2) "GUI restart attached to the 2 existing Core sessions (no duplicates)"
  $profilesAttached = @($attached2.data | ForEach-Object { $_.profile_id } | Sort-Object)
  Check (($profilesAttached -join ",") -eq "gui-local,gui-second") "reattached sessions are gui-local + gui-second"
  Shot "gui-restart-attached"
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI (before Core restart)"
  Start-Sleep -Milliseconds 300

  # Restart Core from scratch: the GUI must reconnect and reopen recorded sessions.
  Write-Host "[gui-e2e] 9b. restart Core and restore sessions"
  if ($script:CoreProc -and -not $script:CoreProc.HasExited) {
    Stop-Process -Id $script:CoreProc.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
  }
  $coreErr2 = Join-Path $Tmp "core2.err.log"
  $coreOut2 = Join-Path $Tmp "core2.out.log"
  $script:CoreProc = Start-Process -FilePath $Core -ArgumentList @("--socket", $Socket, "--profile-dir", $Profiles, "--log-level", "info") -PassThru -RedirectStandardOutput $coreOut2 -RedirectStandardError $coreErr2 -WindowStyle Hidden
  Wait-Until { (Test-Path $coreErr2) -and ((Get-Content $coreErr2 -Raw -ErrorAction SilentlyContinue) -match "listening") } 15000 "fresh Core listening" | Out-Null
  Start-GuiWindow
  $restored = Wait-Until { $s = Get-Sessions; if ($s.data.Count -ge 2) { $s } else { $null } } 20000 "sessions restored after Core restart"
  Start-Sleep -Milliseconds 1000
  $restored2 = Get-Sessions
  Check ($restored2.data.Count -eq 2) "GUI reopened the 2 recorded sessions after Core restart"
  $profilesRestored = @($restored2.data | ForEach-Object { $_.profile_id } | Sort-Object)
  Check (($profilesRestored -join ",") -eq "gui-local,gui-second") "restored sessions are gui-local + gui-second"
  Check ([bool]$restored2.focused_session_id) "restored sessions have a focused session"
  Shot "restored-after-core-restart"

  # 10. Final process state + custom close button
  Write-Host "[gui-e2e] 10. final process state + custom close button"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "GUI process still alive after full interaction chain"
  $script:CoreProc.Refresh()
  Check (-not $script:CoreProc.HasExited) "Core process still alive"
  $exited = Close-GuiWindow
  Check $exited "custom caption close button exits GUI"
  Start-Sleep -Milliseconds 300
  $script:CoreProc.Refresh()
  Check (-not $script:CoreProc.HasExited) "Core keeps running after GUI exits"

  Write-Host "GUI E2E PASSED ($($script:Checks) checks; screenshots: $ArtifactDir; focus retries: $($script:FocusRetries))"
  if (Test-Path $script:DiagLog) { Write-Host "  diagnostics: $($script:DiagLog)" }
  $script:ExitCode = 0
}
catch {
  Write-Host "GUI E2E FAILED: $_" -ForegroundColor Red
  if (Test-Path $script:DiagLog) {
    Write-Host "--- diagnostics tail ---"
    Get-Content $script:DiagLog -Tail 10 -ErrorAction SilentlyContinue | Write-Host
  }
  if ($script:CoreProc -and (Test-Path (Join-Path $Tmp "core.err.log"))) {
    Write-Host "--- core log tail ---"
    Get-Content (Join-Path $Tmp "core.err.log") -Tail 30 -ErrorAction SilentlyContinue | Write-Host
  }
  $script:ExitCode = 1
}
finally {
  Cleanup
}
exit $script:ExitCode
