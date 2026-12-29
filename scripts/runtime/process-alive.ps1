# Exit code 0 when the process exists (is alive), 1 otherwise.
param([Parameter(Mandatory = $true)][uint32]$ProcessId)
if (Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) { exit 0 } else { exit 1 }
