# Launches Core hidden (own console so Ctrl+Break/Ctrl+C events can be sent)
# with stdout/stderr redirected to files, and prints the Windows PID.
param(
  [Parameter(Mandatory = $true)][string]$CorePath,
  [Parameter(Mandatory = $true)][string]$Socket,
  [Parameter(Mandatory = $true)][string]$ProfileDir,
  [string]$StateDir = "",
  [Parameter(Mandatory = $true)][string]$OutFile,
  [Parameter(Mandatory = $true)][string]$ErrFile
)
$coreArgs = @('--socket', $Socket, '--profile-dir', $ProfileDir, '--log-level', 'info')
if ($StateDir -ne "") { $coreArgs += @('--state-dir', $StateDir) }
$p = Start-Process -FilePath $CorePath -ArgumentList $coreArgs `
  -RedirectStandardOutput $OutFile -RedirectStandardError $ErrFile `
  -WindowStyle Hidden -PassThru
Write-Output $p.Id
