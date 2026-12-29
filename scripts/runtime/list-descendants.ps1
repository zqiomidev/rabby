# Lists all descendant processes of -RootPid recursively.
# Output: one "pid|name" line per descendant.
param([Parameter(Mandatory = $true)][uint32]$RootPid)

$all = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name)
$children = @{}
foreach ($p in $all) {
  $ppid = [uint32]$p.ParentProcessId
  if (-not $children.ContainsKey($ppid)) { $children[$ppid] = New-Object System.Collections.ArrayList }
  [void]$children[$ppid].Add($p)
}
$queue = New-Object System.Collections.Queue
$queue.Enqueue($RootPid)
$seen = @{}
while ($queue.Count -gt 0) {
  $cur = [uint32]$queue.Dequeue()
  if ($seen.ContainsKey($cur)) { continue }
  $seen[$cur] = $true
  if ($children.ContainsKey($cur)) {
    foreach ($c in $children[$cur]) {
      Write-Output ("{0}|{1}" -f $c.ProcessId, $c.Name)
      $queue.Enqueue([uint32]$c.ProcessId)
    }
  }
}
