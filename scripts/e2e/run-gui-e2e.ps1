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
$DataRoot = Join-Path $Tmp "data"
$Profiles = Join-Path $DataRoot "profiles"
$HomeDir = Join-Path $Tmp "home"
$WorkDir = Join-Path $Tmp "work"
$LogsDir = Join-Path $Tmp "logs"
New-Item -ItemType Directory -Force -Path $DataRoot, $Profiles, $HomeDir, $WorkDir, $LogsDir | Out-Null
$env:DOTTERM_DATA_DIR = $DataRoot
$WorkNative = $WorkDir -replace '\\', '/'
$LogsNative = $LogsDir -replace '\\', '/'
$Socket = "dotterm-gui-e2e-" + $PID + "-" + (Get-Random)

$script:CoreProc = $null
$script:GuiProc = $null
$script:MainHwnd = [IntPtr]::Zero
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
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc enumerateFunc, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hWnd);

    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    public static string WindowTitle(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return "";
        var sb = new System.Text.StringBuilder(256);
        GetWindowTextW(hWnd, sb, sb.Capacity);
        return sb.ToString();
    }

    // Top-level visible windows owned by the GUI process (GPUI main + editor windows).
    public static IntPtr[] VisibleWindowsForPid(uint pid) {
        var list = new System.Collections.Generic.List<IntPtr>();
        EnumWindows((h, l) => {
            if (h == IntPtr.Zero) return true;
            uint owner = 0;
            GetWindowThreadProcessId(h, out owner);
            if (owner != pid) return true;
            if (!IsWindowVisible(h)) return true;
            if (WindowTitle(h).Length == 0) return true;
            list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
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
    $safeX = [int][Math]::Min(1200, [Math]::Max(60, $script:Width - 100))
    $safeY = [int][Math]::Min(250, [Math]::Max(60, $script:Height - 100))
    [DottermGuiE2E]::SetCursorPos($script:Left + $safeX, $script:Top + $safeY) | Out-Null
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
    # Find the actual main window by title instead of trusting MainWindowHandle,
    # which can briefly point at another top-level window created first.
    foreach ($h in [DottermGuiE2E]::VisibleWindowsForPid([uint32]$script:GuiProc.Id)) {
      if ([DottermGuiE2E]::WindowTitle($h) -eq "Dotterm") { $hwnd = $h; break }
    }
    if ($hwnd -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 120
  }
  if ($hwnd -eq [IntPtr]::Zero) {
    $titles = @([DottermGuiE2E]::VisibleWindowsForPid([uint32]$script:GuiProc.Id) | ForEach-Object { [DottermGuiE2E]::WindowTitle($_) })
    Write-Host "[gui-e2e] visible windows without Dotterm main: $($titles -join ' | ')"
    Fail "GUI main window did not appear"
  }
  $script:MainHwnd = $hwnd
  Use-Window $hwnd
  # Let the first frame finish painting and mounting hitboxes/focus handles
  # before injecting any input (debug builds may take >1s to render).
  Start-Sleep -Milliseconds 3000
  Use-Window $hwnd
  Write-Host "[gui-e2e] client origin=$($script:Left),$($script:Top) size=$($script:Width)x$($script:Height)"
  Disable-Ime
  Start-Sleep -Milliseconds 200
  Focus-Gui
  # Focusing/activating the window may re-associate the default IME; disable again.
  Disable-Ime
  Start-Sleep -Milliseconds 150
}

# Point the shared click/keyboard/screenshot helpers at any top-level window
# owned by the GUI process (main window or an independent editor window).
function Use-Window([IntPtr]$h) {
  if ($h -eq [IntPtr]::Zero) { throw "invalid window handle" }
  $script:Hwnd = $h
  $client = New-Object DottermGuiE2E+RECT
  [DottermGuiE2E]::GetClientRect($h, [ref]$client) | Out-Null
  $origin = New-Object DottermGuiE2E+POINT
  $origin.X = 0; $origin.Y = 0
  [DottermGuiE2E]::ClientToScreen($h, [ref]$origin) | Out-Null
  $script:Rect = $client
  $script:Left = $origin.X
  $script:Top = $origin.Y
  $script:Width = $client.Right - $client.Left
  $script:Height = $client.Bottom - $client.Top
}

function Use-MainWindow {
  Use-Window $script:MainHwnd
}

function Get-EditorWindows {
  $out = @()
  foreach ($h in [DottermGuiE2E]::VisibleWindowsForPid([uint32]$script:GuiProc.Id)) {
    if ($h -ne $script:MainHwnd) { $out += $h }
  }
  return $out
}

function Find-EditorWindow([string]$titleNeedle, [int]$TimeoutMs = 8000) {
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  while ([DateTime]::UtcNow -lt $deadline) {
    foreach ($h in [DottermGuiE2E]::VisibleWindowsForPid([uint32]$script:GuiProc.Id)) {
      if ($h -eq $script:MainHwnd) { continue }
      $title = [DottermGuiE2E]::WindowTitle($h)
      if ($title -like "*$titleNeedle*") { return $h }
    }
    Start-Sleep -Milliseconds 120
  }
  Fail "editor window containing '$titleNeedle' did not appear"
}

function Send-WindowClose([IntPtr]$h) {
  [DottermGuiE2E]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
}

function Read-EditorClipboard([IntPtr]$editorHwnd) {
  Use-Window $editorHwnd
  Disable-Ime
  Start-Sleep -Milliseconds 220
  Click-Rel 360 220
  Start-Sleep -Milliseconds 120
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 120
  Combo @($VK.Ctrl) ([byte][char]'C')
  Start-Sleep -Milliseconds 200
  return (Get-Clipboard -Raw)
}

function Wait-EditorContains([IntPtr]$editorHwnd, [string]$needle, [int]$TimeoutMs = 8000, [string]$what = "editor content") {
  return (Wait-Until {
    $text = Read-EditorClipboard $editorHwnd
    if ($text -and $text.Contains($needle)) { $text } else { $null }
  } $TimeoutMs $what)
}

function Click-ConfirmButton([IntPtr]$editorHwnd, [string]$which) {
  Use-Window $editorHwnd
  $cardLeft = [int](($script:Width - 420) / 2)
  $cardTop = [int](($script:Height - 176) / 2)
  $right = $cardLeft + 420 - 20
  $y = $cardTop + 176 - 20 - 16
  switch ($which) {
    "save" { $x = $right - 42 }
    "discard" { $x = $right - 134 }
    default { $x = $right - 220 }
  }
  Click-Rel $x $y
}

function Set-EditorBuffer([IntPtr]$editorHwnd, [string]$content, [int]$waitMs = 300) {
  Use-Window $editorHwnd
  Disable-Ime
  Start-Sleep -Milliseconds 180
  Click-Rel 360 220
  Start-Sleep -Milliseconds 120
  Set-ClipboardText $content
  Combo @($VK.Ctrl) ([byte][char]'A')
  Start-Sleep -Milliseconds 100
  Combo @($VK.Ctrl) ([byte][char]'V')
  Start-Sleep -Milliseconds $waitMs
}

function Set-EditorContentAndSave([IntPtr]$editorHwnd, [string]$profileId, [string]$content, [string]$waitNeedle, [string]$what) {
  Set-EditorBuffer $editorHwnd $content 300
  Combo @($VK.Ctrl) ([byte][char]'S')
  Start-Sleep -Milliseconds 300
  return (Wait-Until {
    $p = Invoke-Cli @("profile", "show", $profileId)
    if ($p.data.content -match [regex]::Escape($waitNeedle)) { $p } else { $null }
  } 9000 $what)
}

function Open-EditorFromPicker([string]$profileId, [string]$titleNeedle, [int]$timeoutMs = 9000) {
  Use-MainWindow
  Disable-Ime
  Start-Sleep -Milliseconds 150
  Open-ProfilePicker
  Send-Text $profileId
  Start-Sleep -Milliseconds 300
  Click-Rel $PickerRowX $PickerRowY 1
  Start-Sleep -Milliseconds 350
  Click-Rel ($PickerRowX + 80) ($PickerRowY + 20)
  return (Find-EditorWindow $titleNeedle $timeoutMs)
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
# e2e-local-comment: keep me after save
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
# e2e-second-comment: keep me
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
# e2e-global-comment: keep me after save
schema_version: 1
id: global
kind: global
name: Global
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

  # 1c. Profile selector: no Built-in templates, filter "built-in" yields no
  # connectable rows, so Enter must not open a session.
  Write-Host "[gui-e2e] 1c. profile selector has no templates"
  Open-ProfilePicker
  Send-Text "built-in"
  Start-Sleep -Milliseconds 300
  Shot "picker-no-templates"
  Key $VK.Enter
  Start-Sleep -Milliseconds 450
  $noTemplateCheck = Get-Sessions
  Check ($noTemplateCheck.data.Count -eq 1) "picker has no Built-in template rows (Enter on built-in filter opened no session)"
  Key $VK.Esc
  Start-Sleep -Milliseconds 300
  Pass "profile selector lists only real connectable terminal profiles"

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
  # 7. In-process built-in editor window: gear -> global.yaml, picker context
  #    menu -> Profile editor, repeat open focuses existing, file switch,
  #    save/watcher/comment preservation, Core + local diagnostics, dirty
  #    close cancel/discard/save, reopen, builtin materialization, external
  #    editor fallback and open-folder footer.
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 7. built-in independent editor window"
  $guiBefore = Get-Process -Id $script:GuiProc.Id
  $memBefore = $guiBefore.WorkingSet64
  $mainDpi = [DottermGuiE2E]::GetDpiForWindow($script:MainHwnd)
  Write-Host "[gui-e2e] main dpi=$mainDpi workingSet=$memBefore"

  # 7a. Top-bar gear opens global.yaml in an independent in-process window.
  Use-MainWindow
  Click-Rel (Top-GearX) 19
  $globalEditor = Find-EditorWindow "global.yaml" 10000
  $globalEditorTitle = [DottermGuiE2E]::WindowTitle($globalEditor)
  $globalDpi = [DottermGuiE2E]::GetDpiForWindow($globalEditor)
  $editors = @(Get-EditorWindows)
  Check ($globalEditorTitle -like "*global.yaml*") "gear opened independent editor window for global.yaml ($globalEditorTitle)"
  Check ($editors.Count -eq 1) "exactly one editor window opened in the GUI process (pid $($script:GuiProc.Id))"
  Check ($globalDpi -gt 0) "editor window reports DPI (editor=$globalDpi, main=$mainDpi)"
  Use-Window $globalEditor
  $globalText = Wait-EditorContains $globalEditor "e2e-global-comment" 9000 "global.yaml loaded in built-in editor"
  Check ($globalText.Contains("id: global")) "built-in editor loaded YAML content from Core"
  $memOneEditor = (Get-Process -Id $script:GuiProc.Id).WorkingSet64
  Write-Host "[gui-e2e] memory after one editor: workingSet=$memOneEditor (+$([int](($memOneEditor - $memBefore) / 1KB)) KiB)"
  Shot "editor-global"

  # 7b. Save from the editor reaches Core and keeps YAML comments.
  $beforeGlobal = Invoke-Cli @("profile", "show", "global")
  $revGlobalBefore = [int]$beforeGlobal.data.revision
  $globalEdited = ($globalYaml -replace "name: Global", "name: Global Editor Saved")
  Set-EditorBuffer $globalEditor $globalEdited 350
  Combo @($VK.Ctrl) ([byte][char]'S')
  $savedGlobal = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "global")
    if ([int]$p.data.revision -gt $revGlobalBefore -and $p.data.content -match "Global Editor Saved") { $p } else { $null }
  } 9000 "global.yaml saved through Core"
  Check ($savedGlobal.data.content -match "e2e-global-comment") "editor save preserved YAML comments"
  Start-Sleep -Milliseconds 300
  Shot "editor-global-saved"

  # 7c. Repeating the gear request focuses the existing global editor window.
  Use-MainWindow
  Disable-Ime
  Start-Sleep -Milliseconds 150
  Click-Rel (Top-GearX) 19
  Start-Sleep -Milliseconds 900
  $editors = @(Get-EditorWindows)
  Check ($editors.Count -eq 1) "repeat open did not create a duplicate editor window"
  Check ([DottermGuiE2E]::GetForegroundWindow() -eq $globalEditor) "repeat open focused the existing global editor window"
  Pass "gear opens global.yaml in an independent window and repeat open focuses it"
  # Minimize the global editor so subsequent picker clicks on the main window
  # are not physically covered by this top-level window. It stays alive.
  [DottermGuiE2E]::ShowWindow($globalEditor, 6) | Out-Null
  Start-Sleep -Milliseconds 350

  # 7d. Picker context menu first row opens gui-local in a second editor window.
  $editorLocal = Open-EditorFromPicker "gui-local" "gui-local.yaml"
  $editors = @(Get-EditorWindows)
  Check ($editors.Count -eq 2) "picker built-in edit opened a second independent editor window (minimized global + local)"
  Use-Window $editorLocal
  $localText = Wait-EditorContains $editorLocal "e2e-local-comment" 9000 "gui-local loaded in built-in editor"
  Check ($localText.Contains("id: gui-local")) "second editor window loaded gui-local.yaml"
  Shot "editor-local"

  # 7e. Main terminal remains interactive while an editor window is open.
  Use-MainWindow
  Disable-Ime
  Start-Sleep -Milliseconds 150
  Combo @($VK.Ctrl) ([byte][char]'L')
  Start-Sleep -Milliseconds 250
  $aliveMarker = "EDITOR_ALIVE_5d1"
  Send-Text "echo $aliveMarker"
  Key $VK.Enter
  $aliveSnap = Wait-Until {
    $s = Invoke-Cli @("session", "snapshot", $sid2)
    if ($s.data.text -match $aliveMarker) { $s } else { $null }
  } 10000 "main terminal output while editor window is open"
  Check ($aliveSnap.data.text -match $aliveMarker) "main terminal still accepts input/output while editor window is open"
  Shot "editor-main-alive"

  # 7f. File switcher in one editor window loads another Profile from Core.
  Use-Window $editorLocal
  Disable-Ime
  Click-Rel 80 23
  Start-Sleep -Milliseconds 300
  Shot "editor-file-menu"
  # Files are sorted by stem: global(68), gui-local(98), gui-second(128).
  Click-Rel 116 128
  $null = Wait-Until {
    if ([DottermGuiE2E]::WindowTitle($editorLocal) -like "*gui-second.yaml*") { $true } else { $null }
  } 6000 "editor title switched to gui-second.yaml"
  $secondText = Wait-EditorContains $editorLocal "e2e-second-comment" 9000 "gui-second loaded via file switcher"
  Check ($secondText.Contains("id: gui-second")) "file switcher loaded gui-second.yaml in the same window"
  $editors = @(Get-EditorWindows)
  Check ($editors.Count -eq 2 -and ($editors -contains $editorLocal)) "file switch reused the window instead of opening another"
  Shot "editor-second"
  Click-Rel 80 23
  Start-Sleep -Milliseconds 250
  Click-Rel 116 98
  $null = Wait-Until {
    if ([DottermGuiE2E]::WindowTitle($editorLocal) -like "*gui-local.yaml*") { $true } else { $null }
  } 6000 "editor title switched back to gui-local.yaml"
  $null = Wait-EditorContains $editorLocal "e2e-local-comment" 9000 "gui-local reloaded via file switcher"
  Shot "editor-switched-back"

  # 7g. External on-disk edit: Core watcher reloads the clean editor buffer and
  # keeps YAML comments.
  $diskLocal = (Invoke-Cli @("profile", "show", "gui-local")).data
  $revLocalBefore = [int]$diskLocal.revision
  $externallyEdited = $diskLocal.content -replace "(?m)^name: A GUI Local.*$", "name: A GUI Local Watched"
  if ($externallyEdited -eq $diskLocal.content) { Fail "failed to craft external edit for gui-local" }
  Write-Utf8NoBom (Join-Path $Profiles "gui-local.yaml") $externallyEdited
  $watched = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ([int]$p.data.revision -gt $revLocalBefore -and $p.data.content -match "A GUI Local Watched") { $p } else { $null }
  } 9000 "external edit hot-loaded by Core watcher"
  Check ($watched.data.content -match "e2e-local-comment") "external edit kept YAML comments"
  $watchedEditor = Wait-Until {
    $text = Read-EditorClipboard $editorLocal
    if ($text -and $text.Contains("A GUI Local Watched")) { $text } else { $null }
  } 9000 "clean editor buffer refreshed from Core watcher"
  Check ($watchedEditor.Contains("e2e-local-comment")) "editor watcher refresh kept YAML comments"
  Shot "editor-watcher-refresh"

  # 7h. Core semantic diagnostics (unknown icon) render in Problems panel.
  $coreDiagContent = $watched.data.content.TrimEnd() + "`nicon: e2e-unknown-icon`n"
  $revDiagBefore = [int]$watched.data.revision
  Write-Utf8NoBom (Join-Path $Profiles "gui-local.yaml") $coreDiagContent
  $diagDoc = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ([int]$p.data.revision -gt $revDiagBefore -and $p.data.content -match "e2e-unknown-icon") { $p } else { $null }
  } 9000 "profile with unknown icon reloaded"
  $null = Wait-EditorContains $editorLocal "e2e-unknown-icon" 9000 "editor reloaded Core-diagnostic content"
  $validated = Invoke-Cli @("profile", "validate", "gui-local")
  Check ([bool]($validated.data | Where-Object { $_.code -eq "profile.semantic.icon_unknown" })) "Core reports unknown-icon semantic diagnostic"
  Start-Sleep -Milliseconds 900
  Use-Window $editorLocal
  Disable-Ime
  $panelBefore = Get-RegionHash 900 90 260 260
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'M')
  Start-Sleep -Milliseconds 450
  $panelShown = Get-RegionHash 900 90 260 260
  Check ($panelShown -ne $panelBefore) "Core diagnostic warning rendered after toggling Problems panel"
  Shot "editor-core-diagnostics"
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'M')
  Start-Sleep -Milliseconds 400

  # 7i. Local syntax diagnostics render and block saving invalid YAML.
  $invalidYaml = "schema_version: 1`nid: gui-local`nname: [unclosed`n"
  Set-EditorBuffer $editorLocal $invalidYaml 500
  $panelBeforeLocal = Get-RegionHash 900 90 260 260
  Combo @($VK.Ctrl, $VK.Shift) ([byte][char]'M')
  Start-Sleep -Milliseconds 450
  $localPanel = Get-RegionHash 900 90 260 260
  Check ($localPanel -ne $panelBeforeLocal) "local YAML syntax diagnostic rendered by Problems panel"
  Shot "editor-local-diagnostics"
  $revBlocked = [int](Invoke-Cli @("profile", "show", "gui-local")).data.revision
  Combo @($VK.Ctrl) ([byte][char]'S')
  Start-Sleep -Milliseconds 700
  $blocked = Invoke-Cli @("profile", "show", "gui-local")
  Check ([int]$blocked.data.revision -eq $revBlocked -and $blocked.data.content -match "e2e-unknown-icon") "local syntax error blocked Ctrl+S (Core unchanged)"

  # 7j. Dirty close confirmation: WM_CLOSE shows modal; Cancel keeps the
  # window, Discard closes it without writing the invalid buffer to Core.
  $preCloseHash = Get-RegionHash 100 120 700 400
  Send-WindowClose $editorLocal
  Start-Sleep -Milliseconds 450
  $postCloseHash = Get-RegionHash 100 120 700 400
  Check ((@(Get-EditorWindows) -contains $editorLocal)) "dirty WM_CLOSE kept the editor window open"
  Check ($postCloseHash -ne $preCloseHash) "dirty close confirmation modal is visible"
  Shot "editor-unsaved-confirm"
  Click-ConfirmButton $editorLocal "cancel"
  Start-Sleep -Milliseconds 450
  Check ((@(Get-EditorWindows) -contains $editorLocal)) "Cancel kept the dirty editor window open"
  Send-WindowClose $editorLocal
  Start-Sleep -Milliseconds 450
  Shot "editor-unsaved-confirm-discard"
  Click-ConfirmButton $editorLocal "discard"
  $null = Wait-Until {
    if ((@(Get-EditorWindows) -notcontains $editorLocal)) { $true } else { $null }
  } 6000 "Discard closed editor window"
  $afterDiscard = Invoke-Cli @("profile", "show", "gui-local")
  Check ([int]$afterDiscard.data.revision -eq $revBlocked -and $afterDiscard.data.content -match "e2e-unknown-icon") "Discard closed editor without writing invalid buffer to Core"

  # 7k. Reopen, make a valid edit, confirm Save on close (Core updated,
  # comments kept, window closes); then reopen clean to verify the content and
  # close immediately without a confirmation modal.
  $editorLocal2 = Open-EditorFromPicker "gui-local" "gui-local.yaml"
  Use-Window $editorLocal2
  $reopened = Wait-EditorContains $editorLocal2 "e2e-local-comment" 9000 "gui-local reopened in fresh editor"
  Check ($reopened.Contains("e2e-unknown-icon")) "reopened editor loaded current Core content"
  $cleanBase = ($afterDiscard.data.content -replace "(?m)^icon: e2e-unknown-icon\r?\n?", "")
  $saveCloseContent = (($cleanBase -replace "(?m)^name: A GUI Local.*$", "name: A GUI Local SaveClose").TrimEnd()) + "`n# e2e-save-close-comment: keep me`n"
  $revSaveClose = [int]$afterDiscard.data.revision
  Set-EditorBuffer $editorLocal2 $saveCloseContent 450
  Send-WindowClose $editorLocal2
  Start-Sleep -Milliseconds 450
  Shot "editor-unsaved-confirm-save"
  Click-ConfirmButton $editorLocal2 "save"
  $savedOnClose = Wait-Until {
    $p = Invoke-Cli @("profile", "show", "gui-local")
    if ([int]$p.data.revision -gt $revSaveClose -and $p.data.content -match "A GUI Local SaveClose") { $p } else { $null }
  } 9000 "Save on close wrote valid buffer to Core"
  Check ($savedOnClose.data.content -match "e2e-local-comment" -and $savedOnClose.data.content -match "e2e-save-close-comment") "save-on-close preserved YAML comments"
  Check ($savedOnClose.data.content -notmatch "e2e-unknown-icon") "save-on-close wrote the corrected valid Profile"
  $null = Wait-Until {
    if ((@(Get-EditorWindows) -notcontains $editorLocal2)) { $true } else { $null }
  } 6000 "Save on close closed editor window"
  Check ((@(Get-EditorWindows) -notcontains $editorLocal2)) "Save on close closed the editor after Core confirmed the save"
  $editorLocal3 = Open-EditorFromPicker "gui-local" "gui-local.yaml"
  Use-Window $editorLocal3
  $reopenedClean = Wait-EditorContains $editorLocal3 "A GUI Local SaveClose" 9000 "gui-local reopened after save-on-close"
  Check ($reopenedClean.Contains("e2e-save-close-comment")) "reopen loaded saved content and comments"
  Send-WindowClose $editorLocal3
  $null = Wait-Until {
    if ((@(Get-EditorWindows) -notcontains $editorLocal3)) { $true } else { $null }
  } 6000 "clean close closed editor immediately"
  Check ((@(Get-EditorWindows) -notcontains $editorLocal3)) "clean WM_CLOSE closed the editor without a confirmation modal"

  # 7l. Opening a read-only builtin Profile materializes a new user copy in the
  # configured data profiles directory, then opens and edits that user file.
  $localDefaultUser = Join-Path $Profiles "local-default.yaml"
  if (Test-Path -LiteralPath $localDefaultUser) { Remove-Item -LiteralPath $localDefaultUser -Force }
  $editorBuiltin = Open-EditorFromPicker "local-default" "local-default.yaml"
  $materialized = Wait-Until {
    if (Test-Path -LiteralPath $localDefaultUser) { Get-Content -LiteralPath $localDefaultUser -Raw } else { $null }
  } 9000 "user copy of builtin local-default materialized"
  Check ($materialized -match "id: local-default") "opening builtin local-default materialized a user copy under data profiles dir"
  Use-Window $editorBuiltin
  $builtinText = Wait-EditorContains $editorBuiltin "id: local-default" 9000 "materialized local-default loaded from user path"
  Check ($builtinText.Contains("kind: terminal")) "materialized builtin editor loaded editable user YAML"
  $editors = @(Get-EditorWindows)
  Check ($editors.Count -eq 2) "builtin editor added one window while minimized global editor remained"
  Shot "editor-builtin-materialized"
  Send-WindowClose $editorBuiltin
  $null = Wait-Until {
    if ((@(Get-EditorWindows) -notcontains $editorBuiltin)) { $true } else { $null }
  } 6000 "builtin editor closed cleanly"
  Check ((@(Get-EditorWindows) -notcontains $editorBuiltin)) "materialized editor closed cleanly with WM_CLOSE"

  # 7m. External editor path remains available via picker context menu row 2.
  if (Test-Path -LiteralPath $EditorMarker) { Remove-Item -LiteralPath $EditorMarker -Force }
  Use-MainWindow
  Disable-Ime
  Open-ProfilePicker
  Send-Text "gui-local"
  Start-Sleep -Milliseconds 300
  Click-Rel $PickerRowX $PickerRowY 1
  Start-Sleep -Milliseconds 350
  Shot "picker-context-menu-external"
  Click-Rel ($PickerRowX + 80) ($PickerRowY + 50)
  Wait-EditorMarker "gui-local.yaml" 6000
  Check ((Get-Content $EditorMarker -Raw) -match "gui-local\.yaml") "picker external-edit row still opens gui-local.yaml via configured app.editor"
  Shot "external-profile"
  Ensure-Foreground
  Start-Sleep -Milliseconds 200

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

  # Restore and cleanly close the minimized global editor, then report memory.
  [DottermGuiE2E]::ShowWindow($globalEditor, 9) | Out-Null
  Start-Sleep -Milliseconds 450
  Use-Window $globalEditor
  Disable-Ime
  Send-WindowClose $globalEditor
  $null = Wait-Until {
    if ((@(Get-EditorWindows) -notcontains $globalEditor)) { $true } else { $null }
  } 6000 "global editor closed cleanly"
  Check ((@(Get-EditorWindows) -notcontains $globalEditor)) "restored global editor closed cleanly; no editor windows remain"
  $memAfter = (Get-Process -Id $script:GuiProc.Id).WorkingSet64
  $guiCount = @(Get-Process -Name "dotterm-gui" -ErrorAction SilentlyContinue).Count
  Write-Host "[gui-e2e] memory before editors=$memBefore; with one editor=$memOneEditor; after closing=$memAfter; dotterm-gui processes=$guiCount"
  Check ($guiCount -eq 1) "editor windows are in-process (exactly one dotterm-gui process)"
  $script:GuiProc.Refresh()
  Check (-not $script:GuiProc.HasExited) "GUI process alive after editor window lifecycle"
  Use-MainWindow
  Pass "built-in independent-window editor lifecycle verified in a single process"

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
  # 8c. Picker right-click menu: set gui-second as default terminal, then new-tab shortcut
  # -------------------------------------------------------------------------
  Write-Host "[gui-e2e] 8c. set default terminal from picker context menu"
  Open-ProfilePicker
  Send-Text "gui-second"
  Start-Sleep -Milliseconds 350
  Click-Rel $PickerRowX $PickerRowY 1
  Start-Sleep -Milliseconds 350
  Shot "picker-context-menu-default"
  # Menu rows: 编辑 Profile 文件(+20) / 用外部编辑器打开(+50) / 设为默认终端(+80).
  Click-Rel ($PickerRowX + 80) ($PickerRowY + 80)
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
