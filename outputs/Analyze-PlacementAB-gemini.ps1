[CmdletBinding()]
param(
    [string[]]$CsvFiles,
    [string]$Directory = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\work\CNF-Larp-home-gemini\logs',
    [string]$Pattern = 'frames-ab-*.csv',
    [double]$DeadlineMs = 13.333,
    [int]$WarmupFrames = 120,
    [int]$WorldSettleSec = 5,
    [switch]$IncludeLoading
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $CsvFiles -or $CsvFiles.Count -eq 0) {
    if (-not (Test-Path $Directory)) {
        throw "CSV directory not found: $Directory"
    }
    $found = @(Get-ChildItem -Path $Directory -Filter $Pattern -File | Sort-Object LastWriteTime)
    if ($found.Count -eq 0) {
        throw "No CSV files matching '$Pattern' in $Directory"
    }
    $CsvFiles = @($found | ForEach-Object { $_.FullName })
}

function Get-Percentile {
    param([double[]]$Sorted, [double]$Pct)
    if ($Sorted.Count -eq 0) { return 0.0 }
    $idx = [int][math]::Floor(($Sorted.Count - 1) * $Pct)
    return $Sorted[$idx]
}

function Parse-UtcPrefix {
    param([string]$Line)
    if ($Line -match '^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)\s') {
        return [datetimeoffset]::Parse($Matches[1], [System.Globalization.CultureInfo]::InvariantCulture)
    }
    return $null
}

$deadlineUs = $DeadlineMs * 1000.0
$summaryRows = New-Object System.Collections.Generic.List[object]
$attrRows = New-Object System.Collections.Generic.List[object]
$envRows = New-Object System.Collections.Generic.List[object]

foreach ($file in $CsvFiles) {
    if (-not (Test-Path $file)) {
        Write-Warning "Skipping missing CSV: $file"
        continue
    }
    $leaf = [System.IO.Path]::GetFileNameWithoutExtension($file)
    $armLabel = if ($leaf -match '^frames-ab-(.+?)-(\d{8}-\d{6})$') { $Matches[1] } else { $leaf }
    $runStamp = if ($leaf -match '(\d{8}-\d{6})$') { $Matches[1] } else { '' }
    $logDir = Split-Path -Parent $file
    $matchLog = if ($runStamp) { Join-Path $logDir "larp-gemini-$runStamp.log" } else { '' }

    $worldCutoffMonoUs = 0L
    $worldStartSec = $null
    $avgDrawsWorld = $null
    $placementInfo = 'unknown'
    $withoutStoredShader = '?'
    $verifiedArm = '?'

    if ($matchLog -and (Test-Path $matchLog)) {
        $csvOriginUtc = $null
        $provUtc = $null
        $firstWorldUtc = $null
        $worldDrawsList = New-Object System.Collections.Generic.List[double]

        foreach ($line in [System.IO.File]::ReadLines($matchLog)) {
            if (-not $provUtc -and $line -match 'INFO larp_launcher: provenance') {
                $provUtc = Parse-UtcPrefix $line
            }
            if (-not $csvOriginUtc -and $line -match 'framecapture_gpt: enabled per-present CSV telemetry') {
                $csvOriginUtc = Parse-UtcPrefix $line
            }
            if ($line -match 'arm="([^"]+)".*title_cores="([^"]+)".*submit_core="([^"]+)".*wide_cores="([^"]+)".*relay_cores="([^"]+)".*texture_cores="([^"]+)".*background_cores="([^"]+)"') {
                $verifiedArm = $Matches[1]
                $placementInfo = "t=$($Matches[2]) s=$($Matches[3]) w=$($Matches[4]) r=$($Matches[5]) tx=$($Matches[6]) bg=$($Matches[7])"
            }
            if ($line -match 'without_a_stored_shader=(\d+)') {
                $withoutStoredShader = $Matches[1]
            }
            if ($line -match '(\d+) draws/frame') {
                $d = [double]$Matches[1]
                if ($d -ge 1000) {
                    $ts = Parse-UtcPrefix $line
                    if (-not $firstWorldUtc -and $ts) {
                        $firstWorldUtc = $ts
                    }
                    $worldDrawsList.Add($d)
                }
            }
        }

        if ($worldDrawsList.Count -gt 0) {
            $avgDrawsWorld = [math]::Round(($worldDrawsList | Measure-Object -Average).Average, 0)
        }
        $originRef = if ($csvOriginUtc) { $csvOriginUtc } else { $provUtc }
        if (-not $IncludeLoading -and $firstWorldUtc -and $originRef) {
            $secFromOrigin = ($firstWorldUtc - $originRef).TotalSeconds + $WorldSettleSec
            if ($secFromOrigin -gt 0) {
                $worldStartSec = [math]::Round($secFromOrigin, 1)
                $worldCutoffMonoUs = [long]($secFromOrigin * 1000000.0)
            }
        }
    }

    $rawRows = @(Import-Csv -Path $file)
    $valid = New-Object System.Collections.Generic.List[object]
    $seenValid = 0
    $maxDropped = 0L
    $maxErrors = 0L

    foreach ($r in $rawRows) {
        if ([int]$r.interval_valid -ne 1) { continue }
        $iv = 0L
        if (-not [long]::TryParse($r.interval_us, [ref]$iv) -or $iv -le 0) { continue }
        $seenValid++
        if ($worldCutoffMonoUs -gt 0) {
            $mono = [long]$r.mono_us
            if ($mono -lt $worldCutoffMonoUs) { continue }
        } elseif ($seenValid -le $WarmupFrames) {
            continue
        }

        $d = [long]$r.dropped_records_total
        $e = [long]$r.writer_errors_total
        if ($d -gt $maxDropped) { $maxDropped = $d }
        if ($e -gt $maxErrors) { $maxErrors = $e }
        $valid.Add($r)
    }

    $envRows.Add([pscustomobject]@{
        Arm           = $armLabel
        LogArm        = $verifiedArm
        ShaderMiss    = $withoutStoredShader
        WorldStartS   = $(if ($null -ne $worldStartSec) { $worldStartSec } else { 'N/A' })
        AvgWorldDraws = $(if ($null -ne $avgDrawsWorld) { $avgDrawsWorld } else { 'N/A' })
        PinnedMasks   = $placementInfo
    })

    if ($valid.Count -eq 0) {
        Write-Warning "No valid post-filter rows in $file (total_rows=$($rawRows.Count), worldCutoffS=$worldStartSec)"
        continue
    }

    $intervalsMs = New-Object double[] $valid.Count
    $sumMs = 0.0
    $missedCount = 0
    $excessMs = 0.0

    $wideCnt = 0; $wideSum = 0.0; $wideMax = 0.0
    $relayCnt = 0; $relaySum = 0.0; $relayMax = 0.0
    $texWaitCnt = 0; $texWaitSum = 0.0; $texWaitMax = 0.0
    $texDrainCnt = 0; $texDrainSum = 0.0; $texDrainMax = 0.0
    $psoCnt = 0; $psoSum = 0.0; $psoMax = 0.0
    $lockCnt = 0; $lockSum = 0.0; $lockMax = 0.0
    $pureGpuCnt = 0

    for ($i = 0; $i -lt $valid.Count; $i++) {
        $r = $valid[$i]
        $ms = [double]$r.interval_us / 1000.0
        $intervalsMs[$i] = $ms
        $sumMs += $ms

        if ([double]$r.interval_us -gt $deadlineUs) {
            $missedCount++
            $excessMs += ($ms - $DeadlineMs)

            $wUs   = if ($r.PSObject.Properties['wide_wait_us_delta']) { [double]$r.wide_wait_us_delta } else { 0.0 }
            $rlUs  = if ($r.PSObject.Properties['relay_wait_us_delta']) { [double]$r.relay_wait_us_delta } else { 0.0 }
            $twUs  = if ($r.PSObject.Properties['tex_wait_us_delta']) { [double]$r.tex_wait_us_delta } else { 0.0 }
            $tdUs  = if ($r.PSObject.Properties['tex_drain_us_delta']) { [double]$r.tex_drain_us_delta } else { 0.0 }
            $psoUs = if ($r.PSObject.Properties['pso_blocked_thread_us_delta']) { [double]$r.pso_blocked_thread_us_delta } else { 0.0 }
            $lkUs  = if ($r.PSObject.Properties['submit_lock_wait_us_delta']) { [double]$r.submit_lock_wait_us_delta } else { 0.0 }

            if ($wUs -gt 0)   { $wideCnt++;     $m = $wUs / 1000.0;   $wideSum += $m;     if ($m -gt $wideMax)     { $wideMax = $m } }
            if ($rlUs -gt 0)  { $relayCnt++;    $m = $rlUs / 1000.0;  $relaySum += $m;    if ($m -gt $relayMax)    { $relayMax = $m } }
            if ($twUs -gt 0)  { $texWaitCnt++;  $m = $twUs / 1000.0;  $texWaitSum += $m;  if ($m -gt $texWaitMax)  { $texWaitMax = $m } }
            if ($tdUs -gt 0)  { $texDrainCnt++; $m = $tdUs / 1000.0;  $texDrainSum += $m; if ($m -gt $texDrainMax) { $texDrainMax = $m } }
            if ($psoUs -gt 0) { $psoCnt++;      $m = $psoUs / 1000.0; $psoSum += $m;      if ($m -gt $psoMax)      { $psoMax = $m } }
            if ($lkUs -gt 0)  { $lockCnt++;     $m = $lkUs / 1000.0;  $lockSum += $m;     if ($m -gt $lockMax)     { $lockMax = $m } }

            if ($wUs -eq 0 -and $rlUs -eq 0 -and $twUs -eq 0 -and $tdUs -eq 0 -and $psoUs -eq 0 -and $lkUs -eq 0) {
                $pureGpuCnt++
            }
        }
    }

    [Array]::Sort($intervalsMs)
    $meanMs = $sumMs / $valid.Count
    $meanFps = if ($meanMs -gt 0) { 1000.0 / $meanMs } else { 0.0 }
    $p50 = Get-Percentile -Sorted $intervalsMs -Pct 0.50
    $p95 = Get-Percentile -Sorted $intervalsMs -Pct 0.95
    $p99 = Get-Percentile -Sorted $intervalsMs -Pct 0.99
    $maxMs = $intervalsMs[$intervalsMs.Count - 1]
    $missedPct = 100.0 * $missedCount / $valid.Count

    $summaryRows.Add([pscustomobject]@{
        Arm         = $armLabel
        Frames      = $valid.Count
        MeanFPS     = [math]::Round($meanFps, 1)
        p50_ms      = [math]::Round($p50, 2)
        p95_ms      = [math]::Round($p95, 2)
        p99_ms      = [math]::Round($p99, 2)
        Max_ms      = [math]::Round($maxMs, 2)
        Missed      = $missedCount
        MissedPct   = ('{0:N2}%' -f $missedPct)
        Excess_ms   = [math]::Round($excessMs, 1)
        DropErr     = "$maxDropped/$maxErrors"
    })

    $attrRows.Add([pscustomobject]@{
        Arm        = $armLabel
        Missed     = $missedCount
        Wide       = "$wideCnt ($([math]::Round($wideSum,1))ms/$([math]::Round($wideMax,2)))"
        Relay      = "$relayCnt ($([math]::Round($relaySum,1))ms/$([math]::Round($relayMax,2)))"
        TexWait    = "$texWaitCnt ($([math]::Round($texWaitSum,1))ms/$([math]::Round($texWaitMax,2)))"
        TexDrain   = "$texDrainCnt ($([math]::Round($texDrainSum,1))ms/$([math]::Round($texDrainMax,2)))"
        Pso        = "$psoCnt ($([math]::Round($psoSum,1))ms/$([math]::Round($psoMax,2)))"
        SubmitLk   = "$lockCnt ($([math]::Round($lockSum,1))ms/$([math]::Round($lockMax,2)))"
        PureGpu    = $pureGpuCnt
    })
}

$modeLabel = if ($IncludeLoading) { 'All Post-Warmup Frames' } else { "Steady 3D World Only (draws>=1000 + ${WorldSettleSec}s settle)" }
Write-Host "=== Placement A/B Verification (Log Parity) ===" -ForegroundColor Cyan
($envRows | Format-Table -AutoSize | Out-String -Width 260).TrimEnd() | Write-Host
Write-Host ""
Write-Host "=== Placement A/B Frame Pacing ($modeLabel, Deadline=${DeadlineMs}ms / 75 FPS) ===" -ForegroundColor Cyan
($summaryRows | Format-Table -AutoSize | Out-String -Width 260).TrimEnd() | Write-Host
Write-Host ""
Write-Host "=== Wait Attribution on Missed >${DeadlineMs}ms Frames (cnt (sum_ms/max_ms)) ===" -ForegroundColor Cyan
($attrRows | Format-Table -AutoSize | Out-String -Width 260).TrimEnd() | Write-Host
