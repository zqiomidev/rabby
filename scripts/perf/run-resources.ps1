#requires -Version 5.1
<#
.SYNOPSIS
  Dotterm resource-usage baseline (P0): CPU, memory, multi-session scaling and
  release artifact size.

.DESCRIPTION
  Launches an isolated Core (unique socket, isolated temp HOME/profile dirs),
  measures real process CPU (normalized to one logical core) and memory with a
  helper sampler (GetProcessTimes via Process.TotalProcessorTime), drives real
  sessions through the CLI, and optionally builds/measures release artifacts.
  Never kills processes by name: only PIDs started by this script are stopped.
  Other processes / shared sockets / the default config dir are left untouched.

  Covered scenarios:
    - Core idle (no sessions) and Core + GUI idle (60s by default)
    - regular interactive input/echo
    - 100k line high-throughput output
    - 1/5/10(/N) concurrent sessions: per-session memory increment
    - 1M line output stability vs scrollback budget
    - repeated session open/close leak check
    - release binary sizes, packaged dist size and zip size (optional)

  Results are printed and saved as JSON under target/perf-resources/.

.PARAMETER Configuration
  Cargo profile whose binaries are measured: debug (default) or release.

.PARAMETER SkipGui
  Skip launching dotterm-gui.exe (e.g. headless/RDP-less session or when another
  agent is using the shared desktop). Core-only idle is still measured.

.PARAMETER SkipRelease
  Skip the release build/package size section (useful for quick iterations).

.PARAMETER SkipReleaseBuild
  Reuse existing target/release binaries instead of running cargo build --release.

.PARAMETER SkipMillion
  Skip the 1M-line stability scenario.

.PARAMETER IdleSeconds
  Seconds to sample Core+GUI idle (default 60).

.PARAMETER CoreIdleSeconds
  Seconds to sample Core-only idle (default 30; 0 skips).

.PARAMETER SessionCount
  Maximum concurrent local sessions for scaling (default 20; 1/5/10/20 are sampled when possible).

.PARAMETER OpenCloseIterations
  Iterations for the open/close leak check (default 30).

.PARAMETER JsonOut
  Output JSON path (default target/perf-resources/resources-<configuration>.json).

.EXAMPLE
  cargo build -p dotterm-core -p dotterm-cli
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-resources.ps1 -SkipGui

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/perf/run-resources.ps1 -Configuration release
#>
[CmdletBinding()]
param(
    [ValidateSet('debug', 'release')]
    [string]$Configuration = 'debug',
    [string]$BinDir = '',
    [switch]$SkipGui,
    [switch]$SkipRelease,
    [switch]$SkipReleaseBuild,
    [switch]$SkipMillion,
    [int]$IdleSeconds = 60,
    [int]$CoreIdleSeconds = 30,
    [int]$SessionCount = 20,
    [int]$OpenCloseIterations = 30,
    [string]$JsonOut = '',
    [switch]$KeepTemp
)

$ErrorActionPreference = 'Stop'

$script:Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $BinDir) { $BinDir = Join-Path $script:Root "target\$Configuration" }
$script:BinDir = (Resolve-Path $BinDir -ErrorAction Stop).Path
$script:CoreExe = Join-Path $script:BinDir 'dotterm-core.exe'
$script:CliExe = Join-Path $script:BinDir 'dotterm.exe'
$script:GuiExe = Join-Path $script:BinDir 'dotterm-gui.exe'
foreach ($required in @($script:CoreExe, $script:CliExe)) {
    if (-not (Test-Path $required)) {
        throw "missing binary: $required (run: cargo build -p dotterm-core -p dotterm-cli)"
    }
}
if (-not $JsonOut) { $JsonOut = Join-Path $script:Root "target\perf-resources\resources-$Configuration.json" }

# ---------------------------------------------------------------------------
# C# helpers: CPU/memory sampler + fast fixture writer (no external tools).
# CPU is normalized to one logical core: delta(process CPU seconds) / wall * 100.
# ---------------------------------------------------------------------------
$helperCode = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Threading;

public class DottermResourceSampler
{
    private class ProcState
    {
        public Process Process;
        public bool Exited;
        public double LastCpu;
        public DateTime LastTime;
        public double CpuDeltaTotal;
        public double TotalWall;
        public double PeakCpu;
        public long LastWs;
        public long MaxWs;
        public long LastPriv;
        public long MaxPriv;
        public long PeakWs64;
    }

    private readonly int _intervalMs;
    private readonly Thread _thread;
    private volatile bool _stop;
    private readonly Dictionary<int, ProcState> _procs = new Dictionary<int, ProcState>();

    public static DottermResourceSampler Start(int[] pids, int intervalMs)
    {
        return new DottermResourceSampler(pids, intervalMs);
    }

    public static void WriteLines(string path, int count, string prefix)
    {
        using (var writer = new StreamWriter(path, false, Encoding.ASCII, 1 << 16))
        {
            for (int i = 0; i < count; i++)
            {
                writer.WriteLine(prefix + i.ToString(CultureInfo.InvariantCulture) + " xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
            }
        }
    }

    private DottermResourceSampler(int[] pids, int intervalMs)
    {
        _intervalMs = intervalMs;
        foreach (int pid in pids)
        {
            var state = new ProcState();
            try
            {
                state.Process = Process.GetProcessById(pid);
                state.Process.Refresh();
                state.LastCpu = state.Process.TotalProcessorTime.TotalSeconds;
                state.LastWs = state.Process.WorkingSet64;
                state.LastPriv = state.Process.PrivateMemorySize64;
                state.MaxWs = state.LastWs;
                state.MaxPriv = state.LastPriv;
                state.PeakWs64 = state.Process.PeakWorkingSet64;
            }
            catch
            {
                state.Exited = true;
            }
            state.LastTime = DateTime.UtcNow;
            _procs[pid] = state;
        }
        _thread = new Thread(Loop);
        _thread.IsBackground = true;
        _thread.Start();
    }

    private void Loop()
    {
        while (!_stop)
        {
            Thread.Sleep(_intervalMs);
            Sample();
        }
    }

    private void Sample()
    {
        DateTime now = DateTime.UtcNow;
        foreach (var pair in _procs)
        {
            ProcState state = pair.Value;
            if (state.Exited || state.Process == null) continue;
            try
            {
                state.Process.Refresh();
                if (state.Process.HasExited)
                {
                    state.Exited = true;
                    continue;
                }
                double cpu = state.Process.TotalProcessorTime.TotalSeconds;
                double wall = (now - state.LastTime).TotalSeconds;
                if (wall > 0)
                {
                    double delta = cpu - state.LastCpu;
                    if (delta < 0) delta = 0;
                    double pct = delta / wall * 100.0;
                    if (pct > state.PeakCpu) state.PeakCpu = pct;
                    state.CpuDeltaTotal += delta;
                    state.TotalWall += wall;
                }
                state.LastCpu = cpu;
                state.LastTime = now;
                state.LastWs = state.Process.WorkingSet64;
                if (state.LastWs > state.MaxWs) state.MaxWs = state.LastWs;
                state.LastPriv = state.Process.PrivateMemorySize64;
                if (state.LastPriv > state.MaxPriv) state.MaxPriv = state.LastPriv;
                long peak = state.Process.PeakWorkingSet64;
                if (peak > state.PeakWs64) state.PeakWs64 = peak;
            }
            catch
            {
                state.Exited = true;
            }
        }
    }

    public string Stop()
    {
        _stop = true;
        try { _thread.Join(_intervalMs * 4); } catch { }
        Sample();
        var sb = new StringBuilder();
        sb.Append("[");
        bool first = true;
        foreach (var pair in _procs)
        {
            ProcState state = pair.Value;
            if (!first) sb.Append(",");
            first = false;
            double avg = state.TotalWall > 0 ? state.CpuDeltaTotal / state.TotalWall * 100.0 : 0.0;
            sb.Append("{\"pid\":").Append(pair.Key);
            sb.Append(",\"exited\":").Append(state.Exited ? "true" : "false");
            sb.Append(",\"avg_cpu_pct\":").Append(avg.ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"peak_cpu_pct\":").Append(state.PeakCpu.ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"working_set_mb\":").Append((state.LastWs / 1048576.0).ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"max_working_set_mb\":").Append((state.MaxWs / 1048576.0).ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"private_mb\":").Append((state.LastPriv / 1048576.0).ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"max_private_mb\":").Append((state.MaxPriv / 1048576.0).ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"os_peak_working_set_mb\":").Append((state.PeakWs64 / 1048576.0).ToString("F2", CultureInfo.InvariantCulture));
            sb.Append(",\"sample_seconds\":").Append(state.TotalWall.ToString("F2", CultureInfo.InvariantCulture));
            sb.Append("}");
        }
        sb.Append("]");
        return sb.ToString();
    }
}
'@
Add-Type -TypeDefinition $helperCode -Language CSharp

# Resolve an optional PE symbol stripper before overriding HOME/USERPROFILE
# (rustup resolves its toolchain from the real user profile).
$script:StripTool = $null
foreach ($candidate in @('llvm-objcopy', 'rust-objcopy')) {
    $cmd = Get-Command $candidate -ErrorAction SilentlyContinue
    if ($cmd) { $script:StripTool = $cmd.Source; break }
}
if (-not $script:StripTool) {
    try {
        $sysroot = (& rustc --print sysroot 2>$null | Out-String).Trim()
        if ($sysroot) {
            $candidate = Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-msvc\bin\rust-objcopy.exe'
            if (Test-Path $candidate) { $script:StripTool = $candidate }
        }
    } catch { }
}

# ---------------------------------------------------------------------------
# Result collection
# ---------------------------------------------------------------------------
function Round2([double]$value) { return [math]::Round($value, 2) }

function Get-CimSafe([string]$Class, [string]$Property) {
    try {
        $v = (Get-CimInstance -ClassName $Class -ErrorAction Stop | Select-Object -First 1).$Property
        if ($null -ne $v) { return [string]$v }
    } catch { }
    try {
        $v = (Get-WmiObject -Class $Class -ErrorAction Stop | Select-Object -First 1).$Property
        if ($null -ne $v) { return [string]$v }
    } catch { }
    return ''
}

$cpuName = Get-CimSafe 'Win32_Processor' 'Name'
$totalRamBytes = 0
try {
    $cs = Get-CimInstance -ClassName Win32_ComputerSystem -ErrorAction Stop | Select-Object -First 1
    if ($cs) { $totalRamBytes = [int64]$cs.TotalPhysicalMemory }
} catch { }
$rustcInfo = ''
try { $rustcInfo = (& rustc -vV 2>$null | Out-String).Trim() } catch { }
$rustcVersion = ''
$targetTriple = ''
foreach ($line in ($rustcInfo -split "`r?`n")) {
    if ($line -match '^rustc (.+)$') { $rustcVersion = $Matches[1] }
    if ($line -match '^host: (.+)$') { $targetTriple = $Matches[1] }
}
$gitCommit = ''
try {
    Push-Location $script:Root
    $gitCommit = (& git rev-parse --short HEAD 2>$null | Out-String).Trim()
} catch { } finally { Pop-Location }
$buildNotes = if ($Configuration -eq 'debug') {
    'dev profile (unoptimized, debuginfo; GPUI crates opt-level=2 per Cargo.toml); timings are for regression comparison only'
} else {
    'release profile (default Cargo.toml: opt-level=3, debug=false, no LTO, no strip)'
}

$script:Results = [ordered]@{
    environment = [ordered]@{
        timestamp_utc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        configuration = $Configuration
        build_notes = $buildNotes
        bin_dir = $script:BinDir
        os = [System.Environment]::OSVersion.VersionString
        os_arch = $env:PROCESSOR_ARCHITECTURE
        cpu_name = $cpuName
        logical_processors = [System.Environment]::ProcessorCount
        total_memory_gb = Round2 ($totalRamBytes / 1GB)
        rustc = $rustcVersion
        target_triple = $targetTriple
        git_commit = $gitCommit
        powershell = $PSVersionTable.PSVersion.ToString()
        session_shell = 'cmd.exe /Q'
        scrollback_lines = 10000
    }
    method = [ordered]@{
        cpu_unit = 'percent of one logical core (delta process CPU seconds / wall seconds * 100); >100% means multiple threads'
        sampler_interval_ms = 200
        cpu_source = 'System.Diagnostics.Process.TotalProcessorTime sampled every 200 ms'
        memory_source = 'WorkingSet64 / PrivateMemorySize64 sampled every 200 ms; peak_working_set from Process.PeakWorkingSet64'
        throughput = 'CLI sends one command that types a pre-generated 100k/1M line file in cmd.exe; completion detected by session.wait marker; elapsed includes CLI wait polling'
        multi_session = 'each session is an idle local cmd.exe /Q; delta measured against Core baseline before opening sessions'
        open_close = 'repeated session open (CLI) + close of an idle local session; memory sampled after settle'
        gui_idle = 'dotterm-gui.exe launched with isolated HOME and DOTTERM_SOCKET pointing at this Core; default profile session opened by GUI'
    }
    idle = [ordered]@{}
    input_echo = [ordered]@{}
    throughput_100k = [ordered]@{}
    multi_session = [ordered]@{}
    scrollback_1m = [ordered]@{}
    open_close = [ordered]@{}
    release_size = [ordered]@{}
    limitations = @()
}

function Get-ProcMem([int[]]$ProcessIds) {
    $rows = @()
    foreach ($id in $ProcessIds) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($null -eq $p) { continue }
        $rows += [pscustomobject]@{
            pid = $id
            working_set_mb = Round2 ($p.WorkingSet64 / 1MB)
            private_mb = Round2 ($p.PrivateMemorySize64 / 1MB)
            peak_working_set_mb = Round2 ($p.PeakWorkingSet64 / 1MB)
        }
    }
    return $rows
}

function Get-CoreMem {
    $rows = @(Get-ProcMem @($script:CorePid))
    if ($rows.Count -eq 0) {
        throw "Core process $($script:CorePid) is no longer running (unexpected exit)"
    }
    return $rows[0]
}

function CliText([string[]]$CliArgs) {
    $lines = & $script:CliExe --socket $script:Socket @CliArgs 2>$null
    $rc = $LASTEXITCODE
    $text = (($lines | Out-String).Trim())
    return [pscustomobject]@{ ExitCode = $rc; Text = $text }
}

function Run-Sample {
    param(
        [int[]]$ProcessIds,
        [scriptblock]$Action,
        [int]$IntervalMs = 200
    )
    $sampler = [DottermResourceSampler]::Start([int[]]$ProcessIds, $IntervalMs)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $errorRecord = $null
    try {
        & $Action
    } catch {
        $errorRecord = $_
    } finally {
        $sw.Stop()
        $json = $sampler.Stop()
        $parsed = $json | ConvertFrom-Json
        $samples = @()
        foreach ($item in $parsed) { $samples += $item }
    }
    if ($null -ne $errorRecord) { throw $errorRecord }
    return [pscustomobject]@{
        elapsed_ms = Round2 $sw.Elapsed.TotalMilliseconds
        samples = $samples
    }
}

function New-Session([string]$ProfileId) {
    $r = CliText @('session', 'open', $ProfileId)
    if ($r.ExitCode -ne 0) { throw "session open failed: $($r.Text)" }
    $j = $r.Text | ConvertFrom-Json
    return [string]$j.data.id
}

function Send-SessionRaw([string]$SessionId, [string]$Text, [switch]$NoCr) {
    $payload = if ($NoCr) { $Text } else { $Text + "`r" }
    $b64 = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($payload))
    $r = CliText @('session', 'input', $SessionId, '--base64', $b64)
    if ($r.ExitCode -ne 0) { throw "session input failed: $($r.Text)" }
}

function Wait-SessionText([string]$SessionId, [string]$Text, [int]$TimeoutMs = 30000) {
    $r = CliText @('session', 'wait', $SessionId, '--text', $Text, '--timeout-ms', "$TimeoutMs", '--interval-ms', '100')
    if ($r.ExitCode -ne 0) { throw "session wait '$Text' failed: $($r.Text)" }
}

function Get-SessionIds {
    $r = CliText @('session', 'list')
    if ($r.ExitCode -ne 0) { return @() }
    try {
        $j = $r.Text | ConvertFrom-Json
        return @($j.data | ForEach-Object { [string]$_.id })
    } catch {
        return @()
    }
}

function Close-AllSessions {
    foreach ($sid in @(Get-SessionIds)) {
        [void](CliText @('session', 'close', $sid))
    }
    Start-Sleep -Milliseconds 500
}

function Conv-Samples($Samples) {
    $out = @()
    foreach ($s in @($Samples)) {
        $out += [ordered]@{
            pid = $s.pid
            exited = $s.exited
            avg_cpu_pct = $s.avg_cpu_pct
            peak_cpu_pct = $s.peak_cpu_pct
            working_set_mb = $s.working_set_mb
            max_working_set_mb = $s.max_working_set_mb
            private_mb = $s.private_mb
            max_private_mb = $s.max_private_mb
            os_peak_working_set_mb = $s.os_peak_working_set_mb
            sample_seconds = $s.sample_seconds
        }
    }
    return $out
}

# ---------------------------------------------------------------------------
# Isolated temp environment + Core startup
# ---------------------------------------------------------------------------
$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("dotterm-res-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
$script:Profiles = Join-Path $temp 'profiles'
$script:HomeDir = Join-Path $temp 'home'
$guiConfigDir = Join-Path $script:HomeDir '.config\dotterm\profiles'
New-Item -ItemType Directory -Force -Path $script:Profiles, $guiConfigDir | Out-Null
$script:Socket = "dotterm-res-$PID-$(Get-Random -Minimum 1000 -Maximum 99999)"
$script:CoreProc = $null
$script:GuiProc = $null
$script:CorePid = 0
$coreOut = Join-Path $temp 'core.out'
$coreErr = Join-Path $temp 'core.err'

$profileYaml = @"
schema_version: 1
id: local-res
kind: terminal
name: Resource Local
connection:
  type: local
  shell:
    program: cmd.exe
    args: ["/Q"]
  cwd: '$($script:Profiles)'
terminal:
  scrollback_lines: 10000
"@
Set-Content -Path (Join-Path $script:Profiles 'local-res.yaml') -Value $profileYaml -Encoding UTF8
Set-Content -Path (Join-Path $guiConfigDir 'local-res.yaml') -Value $profileYaml -Encoding UTF8
$globalYaml = @"
schema_version: 1
id: global
kind: global
workspace:
  default_profile: local-res
"@
Set-Content -Path (Join-Path $guiConfigDir 'global.yaml') -Value $globalYaml -Encoding UTF8

$envBackup = @{
    HOME = $env:HOME
    USERPROFILE = $env:USERPROFILE
    DOTTERM_SOCKET = $env:DOTTERM_SOCKET
    DOTTERM_CORE = $env:DOTTERM_CORE
}
$env:HOME = $script:HomeDir
$env:USERPROFILE = $script:HomeDir
$env:DOTTERM_SOCKET = $script:Socket
$env:DOTTERM_CORE = $script:CoreExe

function Stop-OwnedProcess($Process) {
    if ($null -eq $Process) { return }
    try {
        if (-not $Process.HasExited) {
            Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
            [void]$Process.WaitForExit(3000)
        }
    } catch { }
}

try {
    Write-Host "== Dotterm resource baseline ($Configuration) =="
    Write-Host "   binaries: $($script:BinDir)"
    Write-Host "   temp:     $temp"
    Write-Host "   socket:   $($script:Socket)"

    $argLine = "--socket `"$($script:Socket)`" --profile-dir `"$($script:Profiles)`" --log-level warn"
    $script:CoreProc = Start-Process -FilePath $script:CoreExe -ArgumentList $argLine -PassThru -WindowStyle Hidden -RedirectStandardOutput $coreOut -RedirectStandardError $coreErr
    $script:CorePid = $script:CoreProc.Id
    $ready = $false
    for ($i = 0; $i -lt 100; $i++) {
        $r = CliText @('core', 'status')
        if ($r.ExitCode -eq 0) { $ready = $true; break }
        Start-Sleep -Milliseconds 100
    }
    if (-not $ready) {
        $errText = ''
        if (Test-Path $coreErr) { $errText = Get-Content $coreErr -Raw -ErrorAction SilentlyContinue }
        throw "Core did not become ready. stderr: $errText"
    }
    $baseCoreMem = Get-CoreMem
    $script:Results.environment.core_baseline = $baseCoreMem
    Write-Host ("   core baseline: working_set={0} MiB private={1} MiB" -f $baseCoreMem.working_set_mb, $baseCoreMem.private_mb)

    # ------------------------------------------------------------------
    # [1] Idle CPU: Core only, then Core + GUI
    # ------------------------------------------------------------------
    Write-Host "`n[1] Idle CPU"
    if ($CoreIdleSeconds -gt 0) {
        $coreIdle = Run-Sample -ProcessIds @($script:CorePid) -Action { Start-Sleep -Seconds $CoreIdleSeconds }
        $script:Results.idle.core_only = [ordered]@{
            duration_s = $CoreIdleSeconds
            core = @(Conv-Samples $coreIdle.samples)
            core_memory_after = (Get-CoreMem)
        }
        $c = @($coreIdle.samples)[0]
        Write-Host ("   core only {0}s: avg={1}% peak={2}% of 1 core; mem={3} MiB" -f $CoreIdleSeconds, $c.avg_cpu_pct, $c.peak_cpu_pct, $c.working_set_mb)
    }

    $guiStarted = $false
    if (-not $SkipGui -and (Test-Path $script:GuiExe)) {
        try {
            $script:GuiProc = Start-Process -FilePath $script:GuiExe -PassThru
            Start-Sleep -Seconds 5
            if ($script:GuiProc.HasExited) {
                $script:Results.idle.gui = [ordered]@{ status = 'exited_early'; exit_code = $script:GuiProc.ExitCode }
                $script:Results.limitations += "GUI exited before idle sampling (exit code $($script:GuiProc.ExitCode)); Core-only idle recorded."
                Write-Host "   GUI exited early (code $($script:GuiProc.ExitCode)); skipping Core+GUI idle"
            } else {
                $guiStarted = $true
                # Wait briefly for the GUI to open the default profile session.
                for ($i = 0; $i -lt 20; $i++) {
                    if (@(Get-SessionIds).Count -gt 0) { break }
                    Start-Sleep -Milliseconds 500
                }
                $sessionsDuringGui = @(Get-SessionIds)
                $idle = Run-Sample -ProcessIds @($script:CorePid, $script:GuiProc.Id) -Action { Start-Sleep -Seconds $IdleSeconds }
                $allSamples = @($idle.samples)
                $coreS = $allSamples | Where-Object { [int]$_.pid -eq [int]$script:CorePid } | Select-Object -First 1
                $guiS = $allSamples | Where-Object { [int]$_.pid -ne [int]$script:CorePid } | Select-Object -First 1
                $script:Results.idle.core_and_gui = [ordered]@{
                    duration_s = $IdleSeconds
                    sessions_open = $sessionsDuringGui.Count
                    core = @($coreS | ForEach-Object { Conv-Samples @($_) } | ForEach-Object { $_ })
                    gui = @($guiS | ForEach-Object { Conv-Samples @($_) } | ForEach-Object { $_ })
                    core_memory_after = (Get-CoreMem)
                    gui_memory_after = (Get-ProcMem @($script:GuiProc.Id))
                }
                Write-Host ("   core+gui {0}s ({1} session(s)): core avg={2}% peak={3}% mem={4} MiB; gui avg={5}% peak={6}% mem={7} MiB" -f $IdleSeconds, $sessionsDuringGui.Count, $coreS.avg_cpu_pct, $coreS.peak_cpu_pct, $coreS.working_set_mb, $guiS.avg_cpu_pct, $guiS.peak_cpu_pct, $guiS.working_set_mb)
                Stop-OwnedProcess $script:GuiProc
                $script:GuiProc = $null
                Start-Sleep -Milliseconds 800
                Close-AllSessions
            }
        } catch {
            $script:Results.idle.gui = [ordered]@{ status = 'error'; error = $_.Exception.Message }
            $script:Results.limitations += "GUI idle sampling failed: $($_.Exception.Message)"
            Write-Host "   GUI idle sampling failed: $($_.Exception.Message)"
            Stop-OwnedProcess $script:GuiProc
            $script:GuiProc = $null
        }
    } else {
        $reason = if ($SkipGui) { 'skipped by -SkipGui' } else { 'dotterm-gui.exe not built in BinDir' }
        $script:Results.idle.gui = [ordered]@{ status = 'skipped'; reason = $reason }
        $script:Results.limitations += "GUI idle not measured ($reason); Core-only idle recorded."
        Write-Host "   GUI idle skipped ($reason)"
    }

    # ------------------------------------------------------------------
    # [2] Regular interactive input / echo
    # ------------------------------------------------------------------
    Write-Host "`n[2] Interactive input/echo"
    Close-AllSessions
    $sid = New-Session 'local-res'
    Start-Sleep -Milliseconds 500
    Send-SessionRaw $sid 'echo DOTTERM_PERF_READY'
    Wait-SessionText $sid 'DOTTERM_PERF_READY' 15000
    $commands = 50
    $memBefore = Get-CoreMem
    $sample = Run-Sample -ProcessIds @($script:CorePid) -Action {
        for ($i = 1; $i -le $commands; $i++) {
            Send-SessionRaw $sid "echo regular-input-$i"
        }
        Wait-SessionText $sid "regular-input-$commands" 20000
    }
    $memAfter = Get-CoreMem
    $coreS = @($sample.samples)[0]
    $script:Results.input_echo = [ordered]@{
        commands = $commands
        elapsed_ms = $sample.elapsed_ms
        avg_cpu_pct = $coreS.avg_cpu_pct
        peak_cpu_pct = $coreS.peak_cpu_pct
        core = @(Conv-Samples $sample.samples)
        memory_before_mb = $memBefore.working_set_mb
        memory_after_mb = $memAfter.working_set_mb
    }
    Write-Host ("   {0} echo commands in {1} ms: core avg={2}% peak={3}% (1 core); mem {4} -> {5} MiB" -f $commands, $sample.elapsed_ms, $coreS.avg_cpu_pct, $coreS.peak_cpu_pct, $memBefore.working_set_mb, $memAfter.working_set_mb)

    # Fixtures for large output (native StreamWriter, no PowerShell loops).
    $file100k = Join-Path $temp 'lines-100k.txt'
    [DottermResourceSampler]::WriteLines($file100k, 100000, 'line ')

    # ------------------------------------------------------------------
    # [3] 100k line high-throughput output
    # ------------------------------------------------------------------
    Write-Host "`n[3] 100k line throughput"
    $memBefore = Get-CoreMem
    $marker100k = 'DOTTERM_PERF_DONE_100K'
    $sample = Run-Sample -ProcessIds @($script:CorePid) -Action {
        Send-SessionRaw $sid ('type "' + $file100k + '" & echo ' + $marker100k)
        Wait-SessionText $sid $marker100k 180000
    }
    $memAfter = Get-CoreMem
    $coreS = @($sample.samples)[0]
    $linesPerSec = Round2 (100000 / ($sample.elapsed_ms / 1000.0))
    $script:Results.throughput_100k = [ordered]@{
        lines = 100000
        elapsed_ms = $sample.elapsed_ms
        lines_per_s = $linesPerSec
        avg_cpu_pct = $coreS.avg_cpu_pct
        peak_cpu_pct = $coreS.peak_cpu_pct
        core = @(Conv-Samples $sample.samples)
        memory_before_mb = $memBefore.working_set_mb
        memory_after_mb = $memAfter.working_set_mb
        memory_delta_mb = Round2 ($memAfter.working_set_mb - $memBefore.working_set_mb)
    }
    Write-Host ("   100k lines in {0} ms ({1} lines/s): core avg={2}% peak={3}%; mem {4} -> {5} MiB (delta {6})" -f $sample.elapsed_ms, $linesPerSec, $coreS.avg_cpu_pct, $coreS.peak_cpu_pct, $memBefore.working_set_mb, $memAfter.working_set_mb, (Round2 ($memAfter.working_set_mb - $memBefore.working_set_mb)))
    Close-AllSessions

    # ------------------------------------------------------------------
    # [4] Concurrent sessions memory scaling (1 / 5 / 10 / N)
    # ------------------------------------------------------------------
    Write-Host "`n[4] Concurrent sessions"
    Close-AllSessions
    $memBaseline = Get-CoreMem
    $maxSessions = [math]::Max(1, $SessionCount)
    $targets = @(1, 5, 10, 20) | Where-Object { $_ -le $maxSessions }
    $scaling = [ordered]@{}
    $openSessions = @()
    for ($i = 1; $i -le $maxSessions; $i++) {
        $openSessions += New-Session 'local-res'
        Start-Sleep -Milliseconds 250
        if ($targets -contains $i) {
            $mem = Get-CoreMem
            $scaling["sessions_$i"] = [ordered]@{
                sessions = $i
                core_working_set_mb = $mem.working_set_mb
                core_private_mb = $mem.private_mb
                delta_working_set_mb = Round2 ($mem.working_set_mb - $memBaseline.working_set_mb)
                per_session_delta_mb = Round2 (($mem.working_set_mb - $memBaseline.working_set_mb) / $i)
            }
            Write-Host ("   {0} sessions: core working_set={1} MiB private={2} MiB (delta {3} MiB, {4} MiB/session)" -f $i, $mem.working_set_mb, $mem.private_mb, (Round2 ($mem.working_set_mb - $memBaseline.working_set_mb)), (Round2 (($mem.working_set_mb - $memBaseline.working_set_mb) / $i)))
        }
    }
    $memWithAll = Get-CoreMem
    Close-AllSessions
    $memAfterClose = Get-CoreMem
    $script:Results.multi_session = [ordered]@{
        baseline_working_set_mb = $memBaseline.working_set_mb
        baseline_private_mb = $memBaseline.private_mb
        scaling = $scaling
        all_open_working_set_mb = $memWithAll.working_set_mb
        all_open_private_mb = $memWithAll.private_mb
        after_close_working_set_mb = $memAfterClose.working_set_mb
        after_close_private_mb = $memAfterClose.private_mb
        after_close_delta_mb = Round2 ($memAfterClose.working_set_mb - $memBaseline.working_set_mb)
    }
    Write-Host ("   after closing all {0}: working_set={1} MiB (delta vs baseline {2} MiB)" -f $maxSessions, $memAfterClose.working_set_mb, (Round2 ($memAfterClose.working_set_mb - $memBaseline.working_set_mb)))

    # ------------------------------------------------------------------
    # [5] 1M line output / scrollback budget
    # ------------------------------------------------------------------
    if ($SkipMillion) {
        $script:Results.scrollback_1m = [ordered]@{ status = 'skipped'; reason = 'SkipMillion' }
        Write-Host "`n[5] 1M line stability skipped (-SkipMillion)"
    } else {
        Write-Host "`n[5] 1M line output / scrollback budget"
        $file1m = Join-Path $temp 'lines-1m.txt'
        [DottermResourceSampler]::WriteLines($file1m, 1000000, 'line ')
        $sid = New-Session 'local-res'
        Start-Sleep -Milliseconds 500
        Send-SessionRaw $sid 'echo DOTTERM_PERF_READY_1M'
        Wait-SessionText $sid 'DOTTERM_PERF_READY_1M' 15000
        $memBefore = Get-CoreMem
        $marker1m = 'DOTTERM_PERF_DONE_1M'
        $sample = Run-Sample -ProcessIds @($script:CorePid) -Action {
            Send-SessionRaw $sid ('type "' + $file1m + '" & echo ' + $marker1m)
            Wait-SessionText $sid $marker1m 300000
        }
        $memAfter = Get-CoreMem
        $coreS = @($sample.samples)[0]
        $delta = Round2 ($memAfter.working_set_mb - $memBefore.working_set_mb)
        $script:Results.scrollback_1m = [ordered]@{
            lines = 1000000
            elapsed_ms = $sample.elapsed_ms
            lines_per_s = Round2 (1000000 / ($sample.elapsed_ms / 1000.0))
            avg_cpu_pct = $coreS.avg_cpu_pct
            peak_cpu_pct = $coreS.peak_cpu_pct
            memory_before_mb = $memBefore.working_set_mb
            memory_after_mb = $memAfter.working_set_mb
            memory_delta_mb = $delta
            max_working_set_mb = $coreS.max_working_set_mb
            within_16mib_budget = ($delta -le 16.0)
            core = @(Conv-Samples $sample.samples)
        }
        Write-Host ("   1M lines in {0} ms ({1} lines/s): core avg={2}% peak={3}%; mem {4} -> {5} MiB (delta {6}, budget<=16 MiB: {7})" -f $sample.elapsed_ms, ($script:Results.scrollback_1m.lines_per_s), $coreS.avg_cpu_pct, $coreS.peak_cpu_pct, $memBefore.working_set_mb, $memAfter.working_set_mb, $delta, ($delta -le 16.0))
        Close-AllSessions
    }

    # ------------------------------------------------------------------
    # [6] Repeated open/close leak check
    # ------------------------------------------------------------------
    Write-Host "`n[6] Repeated open/close ($OpenCloseIterations iterations)"
    Close-AllSessions
    $warmBaseline = Get-CoreMem
    $history = @()
    for ($i = 1; $i -le $OpenCloseIterations; $i++) {
        $s = New-Session 'local-res'
        Start-Sleep -Milliseconds 150
        [void](CliText @('session', 'close', $s))
        Start-Sleep -Milliseconds 120
        if (($i % 5 -eq 0) -or ($i -eq 1)) {
            $m = Get-CoreMem
            $history += [ordered]@{ iteration = $i; working_set_mb = $m.working_set_mb; private_mb = $m.private_mb }
        }
    }
    Start-Sleep -Milliseconds 600
    $finalMem = Get-CoreMem
    $script:Results.open_close = [ordered]@{
        iterations = $OpenCloseIterations
        baseline_working_set_mb = $warmBaseline.working_set_mb
        final_working_set_mb = $finalMem.working_set_mb
        growth_mb = Round2 ($finalMem.working_set_mb - $warmBaseline.working_set_mb)
        final_private_mb = $finalMem.private_mb
        history = $history
    }
    Write-Host ("   after {0} open/close: working_set {1} -> {2} MiB (growth {3} MiB)" -f $OpenCloseIterations, $warmBaseline.working_set_mb, $finalMem.working_set_mb, (Round2 ($finalMem.working_set_mb - $warmBaseline.working_set_mb)))

    # ------------------------------------------------------------------
    # [7] Release artifact sizes (and strip / package evaluation)
    # ------------------------------------------------------------------
    if ($SkipRelease) {
        $script:Results.release_size = [ordered]@{ status = 'skipped'; reason = 'SkipRelease' }
        Write-Host "`n[7] Release artifact sizes skipped (-SkipRelease)"
    } else {
        Write-Host "`n[7] Release artifact sizes"
        $relDir = Join-Path $script:Root 'target\release'
        if (-not $SkipReleaseBuild) {
            Write-Host '   building release (dotterm-cli, dotterm-core, dotterm-gui)...'
            Push-Location $script:Root
            $savedHome = $env:HOME
            $savedProfile = $env:USERPROFILE
            $env:HOME = $envBackup.HOME
            $env:USERPROFILE = $envBackup.USERPROFILE
            try {
                & cargo build --release -p dotterm-cli -p dotterm-core -p dotterm-gui
                $buildRc = $LASTEXITCODE
            } finally {
                $env:HOME = $savedHome
                $env:USERPROFILE = $savedProfile
                Pop-Location
            }
            if ($buildRc -ne 0) { throw "cargo build --release failed with exit code $buildRc" }
        }
        $sizes = [ordered]@{}
        foreach ($name in @('dotterm-core.exe', 'dotterm-gui.exe', 'dotterm.exe')) {
            $relPath = Join-Path $relDir $name
            $dbgPath = Join-Path $script:Root "target\debug\$name"
            $entry = [ordered]@{}
            if (Test-Path $relPath) { $entry.release_mb = Round2 ((Get-Item $relPath).Length / 1MB); $entry.release_bytes = (Get-Item $relPath).Length }
            if (Test-Path $dbgPath) { $entry.debug_mb = Round2 ((Get-Item $dbgPath).Length / 1MB); $entry.debug_bytes = (Get-Item $dbgPath).Length }
            $sizes[$name] = $entry
        }
        $script:Results.release_size.binaries = $sizes
        foreach ($name in $sizes.Keys) {
            $e = $sizes[$name]
            $relTxt = if ($e.Contains('release_mb')) { "$($e.release_mb) MiB" } else { 'n/a' }
            $dbgTxt = if ($e.Contains('debug_mb')) { "$($e.debug_mb) MiB" } else { 'n/a' }
            Write-Host ("   {0,-18} release={1,-12} debug={2}" -f $name, $relTxt, $dbgTxt)
        }

        # Optional informational: copy release binaries and strip PE symbols with
        # rust-objcopy / llvm-objcopy (no rebuild; shows the `strip` profile gain).
        $stripTool = $script:StripTool
        $stripResult = [ordered]@{ available = [bool]$stripTool; tool = $stripTool }
        if ($stripTool) {
            $stripDir = Join-Path $temp 'stripped'
            New-Item -ItemType Directory -Force -Path $stripDir | Out-Null
            $stripResult.files = [ordered]@{}
            foreach ($name in @('dotterm-core.exe', 'dotterm-gui.exe', 'dotterm.exe')) {
                $src = Join-Path $relDir $name
                if (-not (Test-Path $src)) { continue }
                $dst = Join-Path $stripDir $name
                & $stripTool '--strip-all' $src $dst 2>$null | Out-Null
                if ($LASTEXITCODE -eq 0 -and (Test-Path $dst)) {
                    $stripResult.files[$name] = [ordered]@{
                        release_mb = $sizes[$name].release_mb
                        stripped_mb = Round2 ((Get-Item $dst).Length / 1MB)
                    }
                    Write-Host ("   {0,-18} stripped={1} MiB" -f $name, $stripResult.files[$name].stripped_mb)
                }
            }
            if ($stripResult.files.Count -eq 0) {
                $stripResult.note = 'objcopy found but produced no output; measure profile.release.strip separately'
            }
        } else {
            $stripResult.note = 'rust-objcopy/llvm-objcopy not found; measure -C strip=symbols or profile.release.strip separately'
        }
        $script:Results.release_size.strip = $stripResult

        # Package layout + zip, measured on temp copy of dist (does not require modifying tracked files).
        $packScript = Join-Path $script:Root 'scripts\packaging\package-windows.sh'
        $bashCmd = Get-Command bash -ErrorAction SilentlyContinue
        if ((Test-Path $packScript) -and $bashCmd) {
            Push-Location $script:Root
            $savedHome = $env:HOME
            $savedProfile = $env:USERPROFILE
            $env:HOME = $envBackup.HOME
            $env:USERPROFILE = $envBackup.USERPROFILE
            # Windows PowerShell 5.1 turns native stderr (cargo progress) into
            # NativeCommandError under ErrorActionPreference=Stop when redirected;
            # keep EAP Continue for this invocation and rely on $LASTEXITCODE.
            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = 'Continue'
            try {
                & bash $packScript *> (Join-Path $temp 'package.log')
                $packRc = $LASTEXITCODE
            } finally {
                $ErrorActionPreference = $prevEap
                $env:HOME = $savedHome
                $env:USERPROFILE = $savedProfile
                Pop-Location
            }
            if ($packRc -ne 0) {
                $packLog = ''
                if (Test-Path (Join-Path $temp 'package.log')) {
                    $packLog = (Get-Content (Join-Path $temp 'package.log') -Raw -ErrorAction SilentlyContinue)
                }
                throw "package-windows.sh failed (rc=$packRc): $packLog"
            }
            $distDir = Join-Path $script:Root 'dist\Dotterm'
            $distFiles = [ordered]@{}
            $total = 0
            foreach ($f in Get-ChildItem -Path $distDir -Recurse -File | Sort-Object FullName) {
                $rel = $f.FullName.Substring($distDir.Length + 1)
                $distFiles[$rel] = Round2 ($f.Length / 1MB)
                $total += $f.Length
            }
            $zipPath = Join-Path $temp 'Dotterm-windows-x64.zip'
            Compress-Archive -Path (Join-Path $distDir '*') -DestinationPath $zipPath -CompressionLevel Optimal -Force
            $zipMb = Round2 ((Get-Item $zipPath).Length / 1MB)
            $script:Results.release_size.package = [ordered]@{
                dist_files_mb = $distFiles
                dist_total_mb = Round2 ($total / 1MB)
                zip_mb = $zipMb
            }
            Write-Host ("   dist total={0} MiB, zip={1} MiB" -f (Round2 ($total / 1MB)), $zipMb)
        } else {
            $script:Results.limitations += 'Packaging skipped: bash/package-windows.sh not available.'
        }
    }
} catch {
    $script:Results.error = $_.Exception.Message
    Write-Host "ERROR: $($_.Exception.Message)" -ForegroundColor Red
    throw
} finally {
    if ($script:GuiProc) { Stop-OwnedProcess $script:GuiProc }
    if ($script:CoreProc) { Stop-OwnedProcess $script:CoreProc }
    # Restore environment
    foreach ($key in @('HOME', 'USERPROFILE', 'DOTTERM_SOCKET', 'DOTTERM_CORE')) {
        if ($null -eq $envBackup[$key]) {
            Remove-Item "Env:$key" -ErrorAction SilentlyContinue
        } else {
            Set-Item "Env:$key" $envBackup[$key]
        }
    }
    $jsonDir = Split-Path -Parent $JsonOut
    if ($jsonDir) { New-Item -ItemType Directory -Force -Path $jsonDir | Out-Null }
    ($script:Results | ConvertTo-Json -Depth 10) | Set-Content -Path $JsonOut -Encoding UTF8
    Write-Host "`nResults written to $JsonOut"
    if ($KeepTemp) {
        Write-Host "Kept temp dir: $temp"
    } else {
        Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
    }
}
