<#
.SYNOPSIS
Passively sample an existing Windows process and its descendants for five minutes.
.EXAMPLE
& .\Measure-Marqaba.ps1 -TargetPid 1234
.NOTES
Use the resident island PID. The script does not start, stop, focus or trim it.
MiB = bytes / 1048576. WorkingSetPrivate counts resident private pages, not
committed private bytes. Summed working sets can count shared pages twice.
100% core = one logical CPU. 100% machine = all logical CPUs.
Child CPU includes observed deltas. A process that starts and exits between
samples, or CPU consumed after its last observation, may be missed.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$TargetPid,
    [ValidateRange(1,86400)][int]$DurationSeconds = 300,
    [ValidateRange(1,3600)][int]$IntervalSeconds = 5,
    [string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$OutputDirectory) { $OutputDirectory = Join-Path ([IO.Path]::GetTempPath()) "Marqaba-measurements" }
$target = Get-Process -Id $TargetPid
$creation = $target.StartTime.ToFileTimeUtc()
$path = $target.Path
$target.Dispose()
$logical = (Get-CimInstance -ClassName Win32_ComputerSystem -Property NumberOfLogicalProcessors).NumberOfLogicalProcessors
if (!$logical) { throw 'Logical processor count unavailable.' }
$directory = Join-Path $OutputDirectory ("sample-{0}-{1}" -f $TargetPid, (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
$null = New-Item -ItemType Directory -Path $directory
$csv = Join-Path $directory 'samples.csv'
$json = Join-Path $directory 'summary.json'
$csvOptions = @{}
if ($PSVersionTable.PSVersion.Major -lt 6) { $csvOptions.NoTypeInformation = $true }
$rows = [Collections.Generic.List[object]]::new()
$query = 'SELECT IDProcess,CreatingProcessID,WorkingSet,WorkingSetPrivate,PercentProcessorTime,ElapsedTime,Timestamp_Sys100NS,Timestamp_PerfTime,Frequency_PerfTime FROM Win32_PerfRawData_PerfProc_Process'
$previous = @{}
$previousStamp = 0L
$previousWall = 0L
$baseline = 0L
$clock = [Diagnostics.Stopwatch]::new()
$next = 0
$started = [DateTime]::UtcNow

while ($true) {
    $delay = $next * 1000 - $clock.ElapsedMilliseconds
    if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
    # One coherent snapshot for PID, parent PID, birth time, memory and CPU.
    $all = @(Get-CimInstance -Query $query)
    if (!$clock.IsRunning) { $clock.Start() }
    $root = $null
    $byParent = @{}
    foreach ($entry in $all) {
        $id = [int]$entry.IDProcess
        if ($id -eq 0) { continue }
        if ($id -eq $TargetPid) { $root = $entry }
        $parent = [int]$entry.CreatingProcessID
        if (!$byParent.ContainsKey($parent)) { $byParent[$parent] = [Collections.Generic.List[object]]::new() }
        $byParent[$parent].Add($entry)
    }
    # Raw ElapsedTime is the creation FILETIME, so a recycled PID is rejected.
    if (!$root -or $root.ElapsedTime -ne $creation) {
        throw "PID $TargetPid exited or changed identity. Partial samples, if any, are in $directory."
    }
    $stamp = [long]$root.Timestamp_PerfTime
    if (!$baseline) { $baseline = $stamp }
    $elapsed = ($stamp - $baseline) / [double]$root.Frequency_PerfTime
    $dt = ($stamp - $previousStamp) / [double]$root.Frequency_PerfTime
    if ($dt -le 0) { throw 'Performance counter time did not advance.' }
    $tree = [Collections.Generic.List[object]]::new()
    $tree.Add($root)
    $current = @{}
    $childPrivate = 0L
    $childWs = 0L
    $childTicks = 0L
    $rootTicks = 0L
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $entry = $tree[$i]
        $id = [int]$entry.IDProcess
        if ($null -eq $entry.WorkingSetPrivate -or $null -eq $entry.WorkingSet -or $null -eq $entry.PercentProcessorTime) {
            throw "Missing working set or CPU counters for PID $id."
        }
        $current[$id] = $entry
        foreach ($child in $byParent[$id]) {
            if ($child.ElapsedTime -ge $entry.ElapsedTime -and !$current.ContainsKey([int]$child.IDProcess)) {
                $tree.Add($child)
            }
        }
        $ticks = 0L
        if ($previous.ContainsKey($id) -and $previous[$id].ElapsedTime -eq $entry.ElapsedTime) {
            $ticks = [long]$entry.PercentProcessorTime - [long]$previous[$id].PercentProcessorTime
        } elseif ($previousWall -and $entry.ElapsedTime -ge $previousWall) {
            $ticks = [long]$entry.PercentProcessorTime
        }
        if ($i -eq 0) { $rootTicks = $ticks }
        else {
            $childTicks += $ticks
            $childPrivate += [long]$entry.WorkingSetPrivate
            $childWs += [long]$entry.WorkingSet
        }
    }
    $private = [long]$root.WorkingSetPrivate
    $ws = [long]$root.WorkingSet
    $batch = foreach ($scope in @('Resident','Children','Total')) {
        switch ($scope) {
            Resident { $p = $private; $w = $ws; $t = $rootTicks; $n = 1 }
            Children { $p = $childPrivate; $w = $childWs; $t = $childTicks; $n = $tree.Count - 1 }
            Total { $p = $private + $childPrivate; $w = $ws + $childWs; $t = $rootTicks + $childTicks; $n = $tree.Count }
        }
        $core = 100 * ($t / 1e7) / $dt
        [pscustomobject]@{
            Seconds = [math]::Round($elapsed, 4)
            Scope = $scope
            Count = $n
            PrivateWSMiB = $p / 1MB
            WSMiB = $w / 1MB
            CpuSeconds = $t / 1e7
            CpuCorePct = $(if ($previousStamp) { [math]::Round($core, 5) })
            CpuMachinePct = $(if ($previousStamp) { [math]::Round($core / $logical, 5) })
            DescendantPids = ($current.Keys | Where-Object { $_ -ne $TargetPid }) -join ' '
        }
    }
    $rows.AddRange([object[]]$batch)
    $batch | Export-Csv -LiteralPath $csv -Append -Encoding UTF8 @csvOptions
    $previous = $current
    $previousStamp = $stamp
    $previousWall = $root.Timestamp_Sys100NS
    if ($next -ge $DurationSeconds) { break }
    $next = [math]::Min($DurationSeconds, $next + $IntervalSeconds)
}
function Get-WorkingSetTrend($Samples, $Field) {
    $values = $Samples | Measure-Object -Property $Field -Minimum -Maximum -Average
    $meanTime = ($Samples | Measure-Object -Property Seconds -Average).Average
    $numerator = 0.0
    $denominator = 0.0
    foreach ($sample in $Samples) {
        $x = $sample.Seconds - $meanTime
        $numerator += $x * ($sample.$Field - $values.Average)
        $denominator += $x * $x
    }
    [ordered]@{
        Start = $Samples[0].$Field
        End = $Samples[-1].$Field
        Min = $values.Minimum
        Mean = [math]::Round($values.Average, 4)
        Peak = $values.Maximum
        Delta = $Samples[-1].$Field - $Samples[0].$Field
        SlopeMiBPerMinute = [math]::Round(60 * $numerator / $denominator, 5)
    }
}
$result = [ordered]@{
    Pid = $TargetPid
    Executable = $path
    StartedUtc = $started.ToString('o')
    LogicalProcessors = $logical
    DurationSeconds = [math]::Round($elapsed, 4)
    RequestedSeconds = $DurationSeconds
    IntervalSeconds = $IntervalSeconds
    Samples = $rows.Count / 3
    Csv = $csv
    Summary = $json
    Notes = 'WS totals may double count shared pages. Child CPU and peaks between samples can be missed. CPU core percent uses one logical CPU as 100%. Slopes are least squares.'
}
foreach ($scope in @('Resident','Children','Total')) {
    $samples = @($rows | Where-Object Scope -eq $scope)
    $cpu = ($samples | Measure-Object -Property CpuSeconds -Sum).Sum
    $avg = 100 * $cpu / $elapsed
    $result[$scope] = [ordered]@{
        PeakProcesses = ($samples | Measure-Object -Property Count -Maximum).Maximum
        PrivateWSMiB = Get-WorkingSetTrend $samples 'PrivateWSMiB'
        WSMiB = Get-WorkingSetTrend $samples 'WSMiB'
        CpuSeconds = [math]::Round($cpu, 7)
        MeanCpuCorePct = [math]::Round($avg, 5)
        MeanCpuMachinePct = [math]::Round($avg / $logical, 5)
        PeakIntervalCpuCorePct = ($samples | Measure-Object -Property CpuCorePct -Maximum).Maximum
        PeakIntervalCpuMachinePct = ($samples | Measure-Object -Property CpuMachinePct -Maximum).Maximum
    }
}
$report = $result | ConvertTo-Json -Depth 5
$report | Set-Content -LiteralPath $json -Encoding UTF8
$report
