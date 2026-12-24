param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath,

    [string]$CorpusDir = (Join-Path $env:TEMP 'sodamd-bench\corpus'),

    [string]$ResultsDir = (Join-Path $env:TEMP 'sodamd-bench\results'),

    [ValidateRange(1, 100)]
    [int]$Samples = 7,

    [ValidateRange(0, 20)]
    [int]$Warmup = 1,

    [ValidateRange(100, 120000)]
    [int]$TimeoutMs = 30000,

    [ValidateRange(0, 10000)]
    [int]$SettleMs = 1000,

    [ValidateRange(100, 60000)]
    [int]$CloseTimeoutMs = 20000,

    [string]$ExpectedSha256 = ''
)

# Measures fresh-process startup to the first visible SodaMD top-level window and
# process memory at that point and after SettleMs. Never builds, never edits the
# binary, and only closes/kills the child process created by this script.

$ErrorActionPreference = 'Stop'
$script:activeProc = $null

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace SodamdBench
{
    public class MemSample
    {
        public ulong WorkingSet;
        public ulong PeakWorkingSet;
        public ulong Pagefile;
        public ulong PeakPagefile;
    }

    public static class Native
    {
        [StructLayout(LayoutKind.Sequential)]
        private struct PROCESS_MEMORY_COUNTERS
        {
            public uint cb;
            public uint PageFaultCount;
            public UIntPtr PeakWorkingSetSize;
            public UIntPtr WorkingSetSize;
            public UIntPtr QuotaPeakPagedPoolUsage;
            public UIntPtr QuotaPagedPoolUsage;
            public UIntPtr QuotaPeakNonPagedPoolUsage;
            public UIntPtr QuotaNonPagedPoolUsage;
            public UIntPtr PagefileUsage;
            public UIntPtr PeakPagefileUsage;
        }

        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowTextLength(IntPtr hWnd);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr hWnd, StringBuilder sb, int maxCount);

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);

        [DllImport("user32.dll")]
        public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern IntPtr OpenProcess(uint access, bool inherit, int pid);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr h);

        [DllImport("psapi.dll", SetLastError = true)]
        private static extern bool GetProcessMemoryInfo(IntPtr h, out PROCESS_MEMORY_COUNTERS pmc, uint cb);

        [DllImport("winmm.dll")]
        public static extern uint timeBeginPeriod(uint period);

        [DllImport("winmm.dll")]
        public static extern uint timeEndPeriod(uint period);

        public static IntPtr FindVisibleWindow(int pid)
        {
            IntPtr found = IntPtr.Zero;
            EnumWindows(delegate(IntPtr h, IntPtr l)
            {
                uint owner;
                GetWindowThreadProcessId(h, out owner);
                if (owner != (uint)pid) return true;
                if (!IsWindowVisible(h)) return true;
                int len = GetWindowTextLength(h);
                if (len <= 0) return true;
                StringBuilder sb = new StringBuilder(len + 2);
                GetWindowText(h, sb, sb.Capacity);
                string title = sb.ToString();
                if (title.IndexOf("SodaMD", StringComparison.OrdinalIgnoreCase) < 0) return true;
                found = h;
                return false;
            }, IntPtr.Zero);
            return found;
        }

        public static string GetTitle(IntPtr h)
        {
            int len = GetWindowTextLength(h);
            if (len <= 0) return "";
            StringBuilder sb = new StringBuilder(len + 2);
            GetWindowText(h, sb, sb.Capacity);
            return sb.ToString();
        }

        public static MemSample ReadMemory(int pid)
        {
            IntPtr h = OpenProcess(0x0410, false, pid);
            if (h == IntPtr.Zero) return null;
            try
            {
                PROCESS_MEMORY_COUNTERS pmc;
                uint cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS));
                if (!GetProcessMemoryInfo(h, out pmc, cb)) return null;
                MemSample m = new MemSample();
                m.WorkingSet = pmc.WorkingSetSize.ToUInt64();
                m.PeakWorkingSet = pmc.PeakWorkingSetSize.ToUInt64();
                m.Pagefile = pmc.PagefileUsage.ToUInt64();
                m.PeakPagefile = pmc.PeakPagefileUsage.ToUInt64();
                return m;
            }
            finally
            {
                CloseHandle(h);
            }
        }
    }
}
'@

function Get-Sha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Read-Mem([int]$ProcessId) {
    $m = [SodamdBench.Native]::ReadMemory($ProcessId)
    if ($null -eq $m) { return $null }
    return [pscustomobject]@{
        WorkingSet     = [uint64]$m.WorkingSet
        PeakWorkingSet = [uint64]$m.PeakWorkingSet
        Pagefile       = [uint64]$m.Pagefile
        PeakPagefile   = [uint64]$m.PeakPagefile
    }
}

function Quote-Arg([string]$Value) {
    if ($Value -notmatch '[\s"]') { return $Value }
    return '"' + ($Value -replace '"', '\"') + '"'
}

function Invoke-SodamdRun {
    param(
        [string]$Exe,
        [string]$Scenario,
        [string]$ArgumentText,
        [string]$Phase,
        [int]$Sample,
        [string]$ConfigDir,
        [int]$Timeout,
        [int]$Settle,
        [int]$CloseTimeout,
        [string]$RunId
    )

    $row = [ordered]@{
        run_id                  = $RunId
        timestamp               = (Get-Date).ToString('o')
        phase                   = $Phase
        scenario                = $Scenario
        sample                  = $Sample
        arguments               = $ArgumentText
        startup_ms              = ''
        startup_ok              = $false
        window_title            = ''
        window_title_settled    = ''
        ready_ws_bytes          = ''
        ready_peak_ws_bytes     = ''
        ready_pagefile_bytes    = ''
        settled_ws_bytes        = ''
        settled_peak_ws_bytes   = ''
        settled_pagefile_bytes  = ''
        exited_during_settle    = ''
        close_mode              = ''
        close_ms                = ''
        exit_code               = ''
        error                   = ''
    }

    if (Test-Path -LiteralPath $ConfigDir) {
        Remove-Item -LiteralPath $ConfigDir -Recurse -Force
    }
    [void](New-Item -ItemType Directory -Path $ConfigDir -Force)

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = $ArgumentText
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = Split-Path -Parent $Exe
    $psi.EnvironmentVariables['SODAMD_CONFIG_DIR'] = $ConfigDir
    $psi.EnvironmentVariables['RUST_BACKTRACE'] = '0'

    $proc = $null
    $hwnd = [IntPtr]::Zero
    $readySeen = $false
    $exitCode = $null

    try {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $proc = [System.Diagnostics.Process]::Start($psi)
        $script:activeProc = $proc
        $pidValue = $proc.Id

        while ($true) {
            if ($proc.HasExited) {
                $row.error = 'process exited before a visible main window was observed'
                $exitCode = $proc.ExitCode
                break
            }
            $hwnd = [SodamdBench.Native]::FindVisibleWindow($pidValue)
            if ($hwnd -ne [IntPtr]::Zero) {
                $startupMs = $sw.Elapsed.TotalMilliseconds
                $readySeen = $true
                $row.startup_ms = $startupMs.ToString('F3', [System.Globalization.CultureInfo]::InvariantCulture)
                $row.window_title = [SodamdBench.Native]::GetTitle($hwnd)
                $mem = Read-Mem -ProcessId $pidValue
                if ($null -ne $mem) {
                    $row.ready_ws_bytes = $mem.WorkingSet
                    $row.ready_peak_ws_bytes = $mem.PeakWorkingSet
                    $row.ready_pagefile_bytes = $mem.Pagefile
                } else {
                    $row.error = 'GetProcessMemoryInfo failed at ready'
                }
                break
            }
            if ($sw.ElapsedMilliseconds -ge $Timeout) {
                $row.error = "timeout waiting for visible main window after ${Timeout} ms"
                break
            }
            [System.Threading.Thread]::Sleep(1)
        }

        if ($readySeen -and -not $proc.HasExited) {
            if ($Settle -gt 0) {
                [System.Threading.Thread]::Sleep($Settle)
            }
            if ($proc.HasExited) {
                $row.exited_during_settle = $true
                $exitCode = $proc.ExitCode
                if ($row.error -eq '') { $row.error = 'process exited during settle window' }
            } else {
                $row.exited_during_settle = $false
                $row.window_title_settled = [SodamdBench.Native]::GetTitle($hwnd)
                $mem = Read-Mem -ProcessId $proc.Id
                if ($null -ne $mem) {
                    $row.settled_ws_bytes = $mem.WorkingSet
                    $row.settled_peak_ws_bytes = $mem.PeakWorkingSet
                    $row.settled_pagefile_bytes = $mem.Pagefile
                } elseif ($row.error -eq '') {
                    $row.error = 'GetProcessMemoryInfo failed after settle'
                }
            }
        } elseif ($readySeen -and $row.error -eq '') {
            $row.exited_during_settle = $true
            $row.error = 'process exited before settle could be sampled'
        }

        $row.startup_ok = [bool]($readySeen -and ($row.error -eq '') -and ($row.settled_ws_bytes -ne ''))

        $closeSw = $null
        if ($null -ne $proc) {
            $closeSw = [System.Diagnostics.Stopwatch]::StartNew()
            if (-not $proc.HasExited) {
                $posted = $false
                if ($hwnd -ne [IntPtr]::Zero) {
                    $posted = [SodamdBench.Native]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
                }
                if ($posted) {
                    if ($proc.WaitForExit($CloseTimeout)) {
                        $row.close_mode = 'WM_CLOSE'
                    } else {
                        $proc.Kill()
                        [void]$proc.WaitForExit(5000)
                        $row.close_mode = 'force-killed-own'
                    }
                } else {
                    $proc.Kill()
                    [void]$proc.WaitForExit(5000)
                    $row.close_mode = 'force-killed-own-no-window'
                }
            } else {
                $row.close_mode = 'already-exited'
            }
            $row.close_ms = $closeSw.Elapsed.TotalMilliseconds.ToString('F0', [System.Globalization.CultureInfo]::InvariantCulture)
            if ($proc.HasExited) { $exitCode = $proc.ExitCode }
        }
    }
    catch {
        $row.error = ($row.error + '; ' + $_.Exception.Message).TrimStart('; ')
        if ($null -ne $proc) {
            try {
                if (-not $proc.HasExited) {
                    $proc.Kill()
                    [void]$proc.WaitForExit(5000)
                    $row.close_mode = 'force-killed-own-after-error'
                }
                if ($proc.HasExited) { $exitCode = $proc.ExitCode }
            } catch { }
        }
    }
    finally {
        if ($null -ne $proc) {
            try {
                if (-not $proc.HasExited) { $proc.Kill(); [void]$proc.WaitForExit(5000) }
            } catch { }
            $proc.Dispose()
            $script:activeProc = $null
        }
        if ($null -ne $exitCode) { $row.exit_code = $exitCode }
        try {
            if (Test-Path -LiteralPath $ConfigDir) {
                Remove-Item -LiteralPath $ConfigDir -Recurse -Force
            }
        } catch { }
    }

    return [pscustomobject]$row
}

function Format-Mib($Bytes) {
    if ($null -eq $Bytes -or "$Bytes" -eq '') { return '-' }
    return ([double]$Bytes / 1MB).ToString('0.0', [System.Globalization.CultureInfo]::InvariantCulture)
}

# ---------- preflight ----------
$exeFull = (Resolve-Path -LiteralPath $ExePath).Path
$corpusFull = (Resolve-Path -LiteralPath $CorpusDir).Path
$exeInfo = Get-Item -LiteralPath $exeFull
$exeHash = Get-Sha256 -Path $exeFull
if ($ExpectedSha256 -ne '' -and $exeHash -ne $ExpectedSha256.ToLowerInvariant()) {
    throw "Exe SHA256 mismatch: expected $ExpectedSha256, actual $exeHash"
}

$existing = @(Get-Process -Name sodamd -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    $existingDesc = ($existing | ForEach-Object { "PID $($_.Id) $(try { $_.Path } catch { '?' })" }) -join '; '
    Write-Warning "Another sodamd process is already running ($existingDesc). It will NOT be touched; measurements may be noisier. Close it yourself for an isolated desktop."
}

$corpusFiles = @(
    [pscustomobject]@{ Name = 'bench-100kb.md'; Bytes = 102400 },
    [pscustomobject]@{ Name = 'bench-1mb.md';   Bytes = 1048576 },
    [pscustomobject]@{ Name = 'bench-2.5mb.md'; Bytes = 2621440 },
    [pscustomobject]@{ Name = 'bench-5mb.md';   Bytes = 5242880 }
)
foreach ($f in $corpusFiles) {
    $p = Join-Path (Join-Path $corpusFull 'files') $f.Name
    if (-not (Test-Path -LiteralPath $p)) { throw "Missing corpus file $p. Run scripts/bench/New-BenchCorpus.ps1 first." }
    $len = (Get-Item -LiteralPath $p).Length
    if ($len -ne $f.Bytes) { throw "Unexpected size for $p`: got $len, expected $($f.Bytes)" }
}
$workspaceDir = Join-Path $corpusFull 'workspace-1000'
if (-not (Test-Path -LiteralPath $workspaceDir)) { throw "Missing corpus directory $workspaceDir. Run New-BenchCorpus.ps1 first." }
$workspaceCount = @(Get-ChildItem -LiteralPath $workspaceDir -Filter 'note-*.md' -File).Count
if ($workspaceCount -ne 1000) { throw "Expected 1000 note-*.md files in $workspaceDir, found $workspaceCount." }

[void](New-Item -ItemType Directory -Path $ResultsDir -Force)
$resultsFull = (Resolve-Path -LiteralPath $ResultsDir).Path
$csvPath = Join-Path $resultsFull 'startup-samples.csv'
$runId = (Get-Date).ToString('yyyyMMdd-HHmmss') + '-' + ([guid]::NewGuid().ToString('N').Substring(0, 6))
$runTemp = Join-Path ([System.IO.Path]::GetTempPath()) ("sodamd-bench-run-" + $runId)
[void](New-Item -ItemType Directory -Path $runTemp -Force)

$scenarios = @(
    [pscustomobject]@{ Name = 'empty';      Args = @() },
    [pscustomobject]@{ Name = 'file-100kb'; Args = @((Join-Path $corpusFull 'files\bench-100kb.md')) },
    [pscustomobject]@{ Name = 'file-1mb';   Args = @((Join-Path $corpusFull 'files\bench-1mb.md')) },
    [pscustomobject]@{ Name = 'file-2.5mb'; Args = @((Join-Path $corpusFull 'files\bench-2.5mb.md')) },
    [pscustomobject]@{ Name = 'file-5mb';   Args = @((Join-Path $corpusFull 'files\bench-5mb.md')) },
    [pscustomobject]@{ Name = 'dir-1000';   Args = @($workspaceDir) }
)

Write-Host "=== SodaMD startup baseline (fresh process, visible main window) ==="
Write-Host ("RunId       : {0}" -f $runId)
Write-Host ("Exe         : {0}" -f $exeFull)
Write-Host ("Exe bytes   : {0}" -f $exeInfo.Length)
Write-Host ("Exe SHA256  : {0}" -f $exeHash)
Write-Host ("Corpus      : {0}" -f $corpusFull)
Write-Host ("Samples     : {0} measured + {1} warmup per scenario (warmup excluded from CSV)" -f $Samples, $Warmup)
Write-Host ("Settle      : {0} ms; timeout: {1} ms; timer resolution request: 1 ms" -f $SettleMs, $TimeoutMs)
Write-Host ""
Write-Host ("{0,-12} {1,10} {2,11} {3,13} {4,17} {5,14} {6}" -f 'scenario', 'startup_ms', 'ready_WS_MiB', 'settled_WS_MiB', 'peak_WS@settle_MiB', 'peak_commit_MiB', 'close_mode')

$rows = New-Object System.Collections.ArrayList
$timerRaised = $false
try {
    if ([SodamdBench.Native]::timeBeginPeriod(1) -eq 0) { $timerRaised = $true }
    foreach ($scenario in $scenarios) {
        $argText = ($scenario.Args | ForEach-Object { Quote-Arg $_ }) -join ' '
        $total = $Warmup + $Samples
        for ($i = 1; $i -le $total; $i++) {
            $isWarmup = ($i -le $Warmup)
            $phase = if ($isWarmup) { 'warmup' } else { 'measured' }
            $sampleNo = if ($isWarmup) { $i } else { $i - $Warmup }
            $cfgDir = Join-Path $runTemp ("cfg-" + $scenario.Name + "-" + $phase + "-" + $sampleNo)
            $row = Invoke-SodamdRun -Exe $exeFull -Scenario $scenario.Name -ArgumentText $argText -Phase $phase -Sample $sampleNo -ConfigDir $cfgDir -Timeout $TimeoutMs -Settle $SettleMs -CloseTimeout $CloseTimeoutMs -RunId $runId
            if (-not $isWarmup) { [void]$rows.Add($row) }
            $peakWs = if ($row.settled_peak_ws_bytes -ne '') { $row.settled_peak_ws_bytes } else { $row.ready_peak_ws_bytes }
            $commit = if ($row.settled_pagefile_bytes -ne '') { $row.settled_pagefile_bytes } else { $row.ready_pagefile_bytes }
            Write-Host ("{0,-12} {1,10} {2,11} {3,13} {4,17} {5,14} {6}" -f $scenario.Name, $row.startup_ms, (Format-Mib $row.ready_ws_bytes), (Format-Mib $row.settled_ws_bytes), (Format-Mib $peakWs), (Format-Mib $commit), $row.close_mode)
            if ($row.error -ne '') { Write-Host ("  ! {0}: {1}" -f $scenario.Name, $row.error) }
        }
    }
}
finally {
    if ($null -ne $script:activeProc) {
        try {
            if (-not $script:activeProc.HasExited) {
                $script:activeProc.Kill()
                [void]$script:activeProc.WaitForExit(5000)
            }
        } catch { }
    }
    if ($timerRaised) { [void][SodamdBench.Native]::timeEndPeriod(1) }
    try {
        if (Test-Path -LiteralPath $runTemp) { Remove-Item -LiteralPath $runTemp -Recurse -Force }
    } catch { Write-Warning "Could not remove temp config root ${runTemp}: $($_.Exception.Message)" }
}

if ($rows.Count -gt 0) {
    $rows | Export-Csv -LiteralPath $csvPath -NoTypeInformation -Encoding UTF8
}
$failed = @($rows | Where-Object {
    $_.startup_ok -ne $true -or
    $_.close_mode -like 'force-killed*' -or
    [string]$_.exit_code -ne '0' -or
    $_.error -ne ''
})
$killed = @($rows | Where-Object { $_.close_mode -like 'force-killed*' })
Write-Host ""
Write-Host ("RAW CSV     : {0}" -f $csvPath)
Write-Host ("Measured    : {0}; failed: {1}; forced-closed-own: {2}" -f $rows.Count, $failed.Count, $killed.Count)
if ($failed.Count -gt 0) {
    Write-Host "FAILED: at least one measured sample is invalid; see startup_ok, close_mode, exit_code and error columns in CSV."
    exit 2
}
exit 0
