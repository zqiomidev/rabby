# Sends CTRL_C_EVENT to the console shared by the target PID.
# Used by run-windows-lifecycle.sh to verify Core's graceful Ctrl+C shutdown.
param(
  [Parameter(Mandatory = $true)][uint32]$TargetPid,
  [uint32]$EventCode = 0
)

$src = @"
using System;
using System.Runtime.InteropServices;
public class PtConsoleCtrl {
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool FreeConsole();
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool AttachConsole(uint pid);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool SetConsoleCtrlHandler(IntPtr h, bool add);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GenerateConsoleCtrlEvent(uint ev, uint group);
}
"@
try { Add-Type -TypeDefinition $src -ErrorAction Stop } catch { }

[PtConsoleCtrl]::FreeConsole() | Out-Null
if (-not [PtConsoleCtrl]::AttachConsole($TargetPid)) {
  $err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
  Write-Output ("attach_failed err=" + $err)
  exit 2
}
[PtConsoleCtrl]::SetConsoleCtrlHandler([IntPtr]::Zero, $true) | Out-Null
Start-Sleep -Milliseconds 100
$ok = [PtConsoleCtrl]::GenerateConsoleCtrlEvent($EventCode, 0)
$err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
Write-Output ("console_ctrl event=" + $EventCode + " sent=" + $ok + " err=" + $err)
Start-Sleep -Milliseconds 100
[PtConsoleCtrl]::FreeConsole() | Out-Null
if ($ok) { exit 0 } else { exit 1 }
