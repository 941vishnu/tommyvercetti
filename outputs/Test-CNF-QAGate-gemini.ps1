[CmdletBinding()]
param(
    [switch]$SkipLiveCanary,
    [int]$LiveCanarySeconds = 22,
    [switch]$RunUnitTests,
    [string]$AnalyzeLog = '',
    [int]$AnalyzeRecent = 0,
    [switch]$RequireWorld,
    [switch]$QuietPass
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$workspace = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$dlOut     = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs'
$gameExe   = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game\game_scarlett_master.exe'
$runtime   = "$workspace\outputs\CNF-RX9070XT-gemini"
$wsExe     = "$runtime\bin\larp-gemini.exe"
$dlExe     = "$dlOut\CNF-RX9070XT-gemini\bin\larp-gemini.exe"
$wsPs1     = "$workspace\outputs\Start-CNF-RX9070XT-gemini.ps1"
$dlPs1     = "$dlOut\Start-CNF-RX9070XT-gemini.ps1"
$wsQa      = "$workspace\outputs\Test-CNF-QAGate-gemini.ps1"
$dlQa      = "$dlOut\Test-CNF-QAGate-gemini.ps1"
$homeDir   = "$workspace\work\CNF-Larp-home-gemini"
$logDir    = "$homeDir\logs"
$settings  = "$homeDir\data\7952987A\settings.ini"
$cacheDir  = 'D:\CNF-cache-gemini'

$script:Results = New-Object System.Collections.Generic.List[object]

function Add-Check {
    param(
        [string]$Gate,
        [string]$Check,
        [ValidateSet('PASS', 'WARN', 'FAIL')]
        [string]$Status,
        [string]$Detail
    )
    $script:Results.Add([pscustomobject]@{
        Gate   = $Gate
        Check  = $Check
        Status = $Status
        Detail = $Detail
    })
    if (-not $QuietPass -or $Status -ne 'PASS') {
        $color = switch ($Status) { 'PASS' { 'Green' } 'WARN' { 'Yellow' } 'FAIL' { 'Red' } }
        Write-Host ("[{0,-4}] [{1,-11}] {2}: {3}" -f $Status, $Gate, $Check, $Detail) -ForegroundColor $color
    }
}

function Analyze-SessionLog {
    param([string]$LogPath)
    if (-not (Test-Path $LogPath)) {
        Add-Check 'LOG-AUDIT' (Split-Path -Leaf $LogPath) 'FAIL' "Log file not found: $LogPath"
        return
    }
    $leaf = Split-Path -Leaf $LogPath
    $fs = [System.IO.File]::Open($LogPath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    $sr = New-Object System.IO.StreamReader($fs)
    $raw = ($sr.ReadToEnd() -replace '\x1b\[[0-9;]*m', '')
    $sr.Close(); $fs.Close()

    $entries = @($raw -split '(?=\r?\n2026-)' | ForEach-Object { ($_.Trim() -replace '\r?\n\s*', ' ') } | Where-Object { $_.Length -gt 0 })

    $provHash = ''
    $provFg   = 'unknown'
    $provAlias = 'unknown'
    foreach ($line in $entries) {
        if ($line -match 'larp_launcher:\s+provenance\s+.*?\bexe_sha256=([0-9A-Fa-f]{64})') {
            $provHash = $Matches[1].ToUpperInvariant()
            if ($line -match '\bfg=([^\s]+)') { $provFg = $Matches[1] }
            if ($line -match '\balias_mode=([^\s]+)') { $provAlias = $Matches[1] }
            break
        }
    }
    if ($provHash -ne '') {
        if (Test-Path $wsExe) {
            $activeHash = (Get-FileHash $wsExe -Algorithm SHA256).Hash.ToUpperInvariant()
            if ($provHash -eq $activeHash) {
                Add-Check 'LOG-AUDIT' "$leaf Provenance" 'PASS' "exe_sha256=$($provHash.Substring(0,16))... matches active binary (fg=$provFg, alias_mode=$provAlias)"
            } else {
                Add-Check 'LOG-AUDIT' "$leaf Provenance" 'FAIL' "Binary SHA256 mismatch! log=$($provHash.Substring(0,16))... vs active=$($activeHash.Substring(0,16))..."
            }
        } else {
            Add-Check 'LOG-AUDIT' "$leaf Provenance" 'PASS' "exe_sha256=$($provHash.Substring(0,16))... recorded (fg=$provFg, alias_mode=$provAlias)"
        }
    } else {
        Add-Check 'LOG-AUDIT' "$leaf Provenance" 'WARN' 'Legacy pre-v10 log without startup exe_sha256 provenance header'
    }

    $worldFps = New-Object System.Collections.Generic.List[double]
    $worldPrep = New-Object System.Collections.Generic.List[double]
    $worldGpu = New-Object System.Collections.Generic.List[double]
    $worldLongest = New-Object System.Collections.Generic.List[double]
    $missingPsoFrames = 0
    $severeSpikes = 0
    $lastLongest = 0.0
    $seenWorld = $false
    $trailingLowDrawStreak = 0
    $maxPcUploadMB = 0
    $uploadCeilingHits = 0
    $autoMipAdjusts = 0

    foreach ($line in $entries) {
        if ($line -match 'pc upload\+bind\s+([0-9]+)\s+MB') {
            $pcMb = [int]$Matches[1]
            if ($pcMb -gt $maxPcUploadMB) { $maxPcUploadMB = $pcMb }
        }
        if ($line -match 'upload ceiling reached across placed \+ committed buffers') {
            $uploadCeilingHits++
        }
        if ($line -match 'closed-loop headroom valve adjusted automatic texture mip drop') {
            $autoMipAdjusts++
        }
        if ($line -match 'longest\s+([0-9.]+)') {
            $lastLongest = [double]$Matches[1]
        }
        if ($line -match '([0-9.]+)\s+fps,\s+([0-9.]+)\s+ms/frame\s+\(([0-9.]+)\s+ms\s+preparing:.*?([0-9.]+)\s+ms\s+on\s+the\s+GPU;.*?\),\s+([0-9]+)\s+draws/frame;\s+dropped\s+per\s+frame:\s+([0-9]+)\s+without\s+a\s+host\s+pipeline\s+\(([0-9]+)\s+being\s+made\)') {
            $fps   = [double]$Matches[1]
            $prep  = [double]$Matches[3]
            $gpu   = [double]$Matches[4]
            $draws = [int]$Matches[5]
            $dropP = [int]$Matches[6]
            $makeP = [int]$Matches[7]
            if ($draws -ge 500) {
                $seenWorld = $true
                $trailingLowDrawStreak = 0
                $worldFps.Add($fps)
                $worldPrep.Add($prep)
                $worldGpu.Add($gpu)
                if ($lastLongest -gt 0) {
                    $worldLongest.Add($lastLongest)
                    if ($lastLongest -gt 150.0) { $severeSpikes++ }
                }
                if ($dropP -gt 0 -or $makeP -gt 0) { $missingPsoFrames++ }
            } elseif ($seenWorld -and $draws -le 200) {
                $trailingLowDrawStreak++
            }
        }
    }

    $errors = @($entries | Where-Object { $_ -cmatch '\sERROR\s' -or $_ -match 'device removed|DXGI_ERROR|panicked at' })
    $queueWarns = @($entries | Where-Object { $_ -match 'wait for a memory value was not met' }).Count

    if ($errors.Count -gt 0) {
        Add-Check 'LOG-AUDIT' "$leaf Errors" 'FAIL' "$($errors.Count) error/device-removed line(s): $($errors[0])"
    } else {
        Add-Check 'LOG-AUDIT' "$leaf Errors" 'PASS' "0 runtime ERROR/panic/device-removed events (queue wait warnings: $queueWarns)"
    }

    if ($worldFps.Count -eq 0) {
        if ($RequireWorld) {
            Add-Check 'LOG-AUDIT' "$leaf Gameplay" 'FAIL' "No world gameplay captured (0 intervals >= 500 draws) with -RequireWorld (maxPcUpload=${maxPcUploadMB}MB, uploadCeilingHits=$uploadCeilingHits)"
        } else {
            Add-Check 'LOG-AUDIT' "$leaf Gameplay" 'PASS' "Menu/startup session only (0 world intervals >= 500 draws; maxPcUpload=${maxPcUploadMB}MB, uploadCeilingHits=$uploadCeilingHits)"
        }
        return
    }

    $sortedFps  = @($worldFps | Sort-Object)
    $sortedPrep = @($worldPrep | Sort-Object)
    $sortedGpu  = @($worldGpu | Sort-Object)
    $medFps     = [math]::Round($sortedFps[[int][math]::Floor($sortedFps.Count * 0.5)], 1)
    $p10Fps     = [math]::Round($sortedFps[[int][math]::Floor($sortedFps.Count * 0.1)], 1)
    $medFrameMs = [math]::Round(1000.0 / [math]::Max($medFps, 0.1), 2)
    $medPrep    = [math]::Round($sortedPrep[[int][math]::Floor($sortedPrep.Count * 0.5)], 2)
    $p95Prep    = [math]::Round($sortedPrep[[int][math]::Floor($sortedPrep.Count * 0.95)], 2)
    $medGpu     = [math]::Round($sortedGpu[[int][math]::Floor($sortedGpu.Count * 0.5)], 2)
    $p95Gpu     = [math]::Round($sortedGpu[[int][math]::Floor($sortedGpu.Count * 0.95)], 2)
    $maxSpike   = if ($worldLongest.Count -gt 0) { [math]::Round(($worldLongest | Measure-Object -Maximum).Maximum, 1) } else { 0.0 }

    $diag = "intervals=$($worldFps.Count), medFPS=$medFps (medFrame=${medFrameMs}ms vs 16.67ms@60fps, p10=$p10Fps, fg=$provFg, alias=$provAlias), medPrep=${medPrep}ms (p95=${p95Prep}ms), medHostGpuWait=${medGpu}ms (p95=${p95Gpu}ms), maxFrame=${maxSpike}ms, >150ms_windows=$severeSpikes, psoMissWindows=$missingPsoFrames, maxPcUpload=${maxPcUploadMB}MB, autoMipSteps=$autoMipAdjusts"

    # Automated root-cause signature classifier
    if ($trailingLowDrawStreak -ge 12) {
        $wedgeSec = $trailingLowDrawStreak * 5
        Add-Check 'LOG-AUDIT' "$leaf Wedge" 'FAIL' "SIGNATURE [MISSION_OR_MENU_STATE_WEDGE]: Session ended stuck at <=200 draws/frame for ~${wedgeSec}s after world play ($diag)"
    } elseif ($p95Gpu -gt 16.0 -and $medPrep -lt 6.0) {
        Add-Check 'LOG-AUDIT' "$leaf Signature" 'FAIL' "SIGNATURE [GPU_VRAM_DEMOTION_TRAP]: Host GPU wait p95=${p95Gpu}ms while CPU prep=${medPrep}ms ($diag)"
    } elseif ($p95Prep -gt 8.5) {
        Add-Check 'LOG-AUDIT' "$leaf Signature" 'FAIL' "SIGNATURE [CPU_RAM_OR_REBAR_FALLBACK]: CPU prep p95=${p95Prep}ms ($diag)"
    } elseif ($medFps -lt 35.0) {
        Add-Check 'LOG-AUDIT' "$leaf Pacing" 'FAIL' "World median FPS below 35 FPS partial-improvement floor ($diag)"
    } elseif ($severeSpikes -gt 2 -or $missingPsoFrames -gt 0) {
        Add-Check 'LOG-AUDIT' "$leaf Pacing" 'WARN' "Steady FPS ($medFps FPS) but $severeSpikes spike window(s) >150ms / $missingPsoFrames PSO misses ($diag)"
    } elseif ($medFps -ge 58.0) {
        Add-Check 'LOG-AUDIT' "$leaf Pacing" 'PASS' "Native 60 FPS target achieved (<=17.2ms; $diag)"
    } elseif ($medFps -ge 45.0) {
        Add-Check 'LOG-AUDIT' "$leaf Pacing" 'PASS' "45+ FPS milestone achieved (approaching 60 FPS / 16.67ms native target; $diag)"
    } else {
        Add-Check 'LOG-AUDIT' "$leaf Pacing" 'PASS' "Partial-improvement milestone met (>=35 FPS, below 60 FPS / 16.67ms target; $diag)"
    }
}

# If invoked solely for post-session log analysis, run Gate 5 only and exit cleanly
if ($AnalyzeLog -ne '' -or $AnalyzeRecent -gt 0) {
    if ($AnalyzeLog -ne '') {
        Analyze-SessionLog -LogPath $AnalyzeLog
    }
    if ($AnalyzeRecent -gt 0) {
        $recent = @(Get-ChildItem "$logDir\larp-gemini-*.log" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First $AnalyzeRecent)
        foreach ($f in $recent) {
            Analyze-SessionLog -LogPath $f.FullName
        }
    }
    exit $(if (@($script:Results | Where-Object Status -eq 'FAIL').Count -gt 0) { 1 } else { 0 })
}

Write-Host "======================================================================" -ForegroundColor Cyan
Write-Host " CNF-RX9070XT-gemini Automated 5-Stage QA Gate (9950X3D2 + RX 9070 XT)" -ForegroundColor Cyan
Write-Host "======================================================================" -ForegroundColor Cyan

# ---------------------------------------------------------------------------
# STAGE 1: Static Binary, PE Export, Shader Replacement & Sync Parity Gate
# ---------------------------------------------------------------------------
foreach ($req in @(
    @{ Name='Game Executable'; Path=$gameExe },
    @{ Name='Workspace Binary'; Path=$wsExe },
    @{ Name='Synced User Binary'; Path=$dlExe },
    @{ Name='Agility D3D12Core'; Path="$runtime\bin\D3D12\D3D12Core.dll" },
    @{ Name='FidelityFX Loader'; Path="$runtime\bin\fsr\amd_fidelityfx_loader_dx12.dll" },
    @{ Name='WorldSmith Staged'; Path="$runtime\mods-optional\WorldSmith\worldsmith.dll" },
    @{ Name='Kerosene Staged'; Path="$runtime\mods-optional\Kerosene\Kerosene.asi" },
    @{ Name='Locale Table (en)'; Path="$runtime\locales\en.json" }
)) {
    if (Test-Path $req.Path) {
        Add-Check 'STATIC' $req.Name 'PASS' $req.Path
    } else {
        Add-Check 'STATIC' $req.Name 'FAIL' "Missing required file: $($req.Path)"
    }
}

if ((Test-Path $wsExe) -and (Test-Path $dlExe)) {
    $h1 = (Get-FileHash $wsExe -Algorithm SHA256).Hash
    $h2 = (Get-FileHash $dlExe -Algorithm SHA256).Hash
    if ($h1 -eq $h2) {
        Add-Check 'STATIC' 'Binary SHA256 Parity' 'PASS' "Synced ($($h1.Substring(0,16))...)"
    } else {
        Add-Check 'STATIC' 'Binary SHA256 Parity' 'FAIL' "Drift detected! ws=$h1 vs dl=$h2"
    }

    # Verify D3D12SDKVersion & D3D12SDKPath exports in PE binary
    $exeBytes = [System.IO.File]::ReadAllBytes($wsExe)
    $ascii = [System.Text.Encoding]::ASCII.GetString($exeBytes)
    if ($ascii.Contains('D3D12SDKVersion') -and $ascii.Contains('D3D12SDKPath')) {
        Add-Check 'STATIC' 'Agility SDK Exports' 'PASS' 'D3D12SDKVersion + D3D12SDKPath exported in PE'
    } else {
        Add-Check 'STATIC' 'Agility SDK Exports' 'FAIL' 'Missing D3D12SDKVersion/D3D12SDKPath export (agility-gemini.def not linked!)'
    }
}

if ((Test-Path $wsQa) -and (Test-Path $dlQa)) {
    $q1 = (Get-FileHash $wsQa -Algorithm SHA256).Hash
    $q2 = (Get-FileHash $dlQa -Algorithm SHA256).Hash
    if ($q1 -eq $q2) {
        Add-Check 'STATIC' 'QA Script SHA256 Parity' 'PASS' "Synced ($($q1.Substring(0,16))...)"
    } else {
        Add-Check 'STATIC' 'QA Script SHA256 Parity' 'FAIL' "QA gate script drift between workspace and Downloads\outputs!"
    }
}

if ((Test-Path $wsPs1) -and (Test-Path $dlPs1)) {
    $p1 = (Get-FileHash $wsPs1 -Algorithm SHA256).Hash
    $p2 = (Get-FileHash $dlPs1 -Algorithm SHA256).Hash
    if ($p1 -eq $p2) {
        Add-Check 'STATIC' 'Launcher SHA256 Parity' 'PASS' "Synced ($($p1.Substring(0,16))...)"
    } else {
        Add-Check 'STATIC' 'Launcher SHA256 Parity' 'FAIL' "Launcher script drift between workspace and Downloads\outputs!"
    }

    # Guard against regression-inducing launcher parameters
    $ps1Text = [System.IO.File]::ReadAllText($wsPs1)
    $hasAliasModes = $ps1Text -match "ValidateSet\('Single',\s*'Split',\s*'Off'\)"
    $placeCapMatch = [regex]::Match($ps1Text, '\[int\]\$PlaceCapMB\s*=\s*([0-9]+)')
    $placeCapVal   = if ($placeCapMatch.Success) { [int]$placeCapMatch.Groups[1].Value } else { 0 }
    if ($hasAliasModes -and $placeCapVal -ge 7800 -and $placeCapVal -le 8500) {
        Add-Check 'STATIC' 'AliasMode & PlaceCap Guard' 'PASS' "AliasMode=(Single|Split|Off) paired with PlaceCapMB=$placeCapVal (prevents +1.1 GiB cold shadow spill into VRAM)"
    } else {
        Add-Check 'STATIC' 'AliasMode & PlaceCap Guard' 'FAIL' "Missing AliasMode ValidateSet or safe PlaceCapMB (7800..8500); found PlaceCapMB=$placeCapVal"
    }
    if ($ps1Text -match '\[int\]\$CardBudgetMB\s*=\s*([0-9]+)') {
        $cb = [int]$Matches[1]
        $effMayPlace = if ($placeCapVal -gt 0) { [math]::Min([int]($cb * 0.8), $placeCapVal) } else { [int]($cb * 0.8) }
        if ($cb -lt 10240 -or $effMayPlace -lt 7800) {
            Add-Check 'STATIC' 'CardBudget & may_place Guard' 'FAIL' "CardBudgetMB=$cb / effective may_place=${effMayPlace}MB out of range!"
        } else {
            Add-Check 'STATIC' 'CardBudget & may_place Guard' 'PASS' "CardBudgetMB=$cb (target=$([int]($cb - [math]::Max([int]($cb/16), 512)))MB, effective may_place=${effMayPlace}MB)"
        }
    }
    if ($ps1Text -match '\[int\]\$UploadCeilingMB\s*=\s*([0-9]+)') {
        $upMb = [int]$Matches[1]
        if ($upMb -ge 1024 -and $upMb -le 4096) {
            Add-Check 'STATIC' 'Upload Ceiling Guard' 'PASS' "UploadCeilingMB=$upMb (caps placed + committed upload buffers through fence retirement)"
        } else {
            Add-Check 'STATIC' 'Upload Ceiling Guard' 'FAIL' "UploadCeilingMB=$upMb outside safe 1024..4096 MB bound!"
        }
    } else {
        Add-Check 'STATIC' 'Upload Ceiling Guard' 'FAIL' 'Missing $UploadCeilingMB parameter in launcher!'
    }
    if ($ps1Text -match '\[int\]\$StreamBudgetMB\s*=\s*([0-9]+)') {
        $sbMb = [int]$Matches[1]
        if ($sbMb -gt 0 -and $sbMb -lt 3600) {
            Add-Check 'STATIC' 'StreamBudget Starvation Guard' 'FAIL' "StreamBudgetMB=$sbMb (<3600MB on Series X starves mission/cutscene/menu streaming!)"
        } else {
            Add-Check 'STATIC' 'StreamBudget Starvation Guard' 'PASS' "StreamBudgetMB=$sbMb (safe mission/cutscene streaming headroom)"
        }
    }
    if ($ps1Text -match 'Tee-Object') {
        Add-Check 'STATIC' 'Stderr Pipe Stall Guard' 'FAIL' 'Tee-Object detected on native stderr (causes PowerShell 5.1 ErrorRecord/conhost stalls!)'
    } else {
        Add-Check 'STATIC' 'Stderr Pipe Stall Guard' 'PASS' 'Direct file-handle redirection (zero console pipe backpressure)'
    }
    if ($ps1Text -match "LARP_PRELOAD_THREADS\s*=.*?else\s*\{\s*'([0-9]+)'\s*\}\s*\)" -and [int]$Matches[1] -le 8) {
        Add-Check 'STATIC' 'AMDxc64 Worker Cap Guard' 'PASS' "LARP_PRELOAD_THREADS=$($Matches[1]) (<=8 protects amdxc64.dll during PSO rebuild)"
    } else {
        Add-Check 'STATIC' 'AMDxc64 Worker Cap Guard' 'WARN' 'LARP_PRELOAD_THREADS > 8 in normal play may overload amdxc64.dll (#669)'
    }
    $hasWorldSmith = Test-Path "$runtime\mods\worldsmith.dll"
    $hasViceHook   = (Test-Path "$runtime\bin\xinput1_4.dll") -or (Test-Path "$runtime\mods\ViceHook.dll") -or (Test-Path "$runtime\mods\Kerosene.asi")
    if ($hasWorldSmith -and $hasViceHook) {
        Add-Check 'STATIC' 'Trainer Conflict Guard' 'FAIL' 'Both WorldSmith and ViceHook/Kerosene are active simultaneously (VM hook collision risk!)'
    } elseif ($hasWorldSmith) {
        Add-Check 'STATIC' 'Active Trainer Check' 'PASS' 'WorldSmith v2026.12.06 active in mods\worldsmith.dll (RB+D-Pad Left / F8; Cash & Bank enabled; ViceHook parked)'
    } elseif ($hasViceHook) {
        Add-Check 'STATIC' 'Active Trainer Check' 'PASS' 'Kerosene v0.9.1-alpha active via ViceHook (RB+D-Pad Left / F5; Cash & BuckMe enabled; WorldSmith parked)'
    } else {
        Add-Check 'STATIC' 'Active Trainer Check' 'PASS' 'Trainer=None (vanilla mode)'
    }
}

$wideDxil = @(Get-ChildItem "$runtime\bin\shader-replace\heap-2097152\*.dxil" -ErrorAction SilentlyContinue)
if ($wideDxil.Count -ge 87) {
    Add-Check 'STATIC' 'Wide-Heap Shaders' 'PASS' "$($wideDxil.Count) wide-heap (2,097,152) DXIL replacements staged"
} else {
    Add-Check 'STATIC' 'Wide-Heap Shaders' 'FAIL' "Expected >=87 wide-heap DXIL shaders, found $($wideDxil.Count)"
}

if (Test-Path $settings) {
    $sb = [System.IO.File]::ReadAllBytes($settings)
    if ($sb.Length -ge 3 -and $sb[0] -eq 0xEF -and $sb[1] -eq 0xBB -and $sb[2] -eq 0xBF) {
        Add-Check 'STATIC' 'settings.ini Encoding' 'FAIL' 'UTF-8 BOM detected in settings.ini!'
    } else {
        Add-Check 'STATIC' 'settings.ini Encoding' 'PASS' 'Clean UTF-8 without BOM'
    }
}

# ---------------------------------------------------------------------------
# STAGE 2: Hardware, OS Registry, RAM & Desktop VRAM Pre-Flight Gate
# ---------------------------------------------------------------------------
$gfxReg = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -ErrorAction SilentlyContinue
$tdr = if ($gfxReg -and ($gfxReg.PSObject.Properties.Name -contains 'TdrDelay')) { [int]$gfxReg.TdrDelay } else { 2 }
$tdrDdi = if ($gfxReg -and ($gfxReg.PSObject.Properties.Name -contains 'TdrDdiDelay')) { [int]$gfxReg.TdrDdiDelay } else { 5 }
if ($tdr -ge 10 -and $tdrDdi -ge 10) {
    Add-Check 'ENVIRONMENT' 'WDDM TDR Timeout' 'PASS' "TdrDelay=${tdr}s, TdrDdiDelay=${tdrDdi}s"
} else {
    Add-Check 'ENVIRONMENT' 'WDDM TDR Timeout' 'WARN' "TdrDelay=${tdr}s, TdrDdiDelay=${tdrDdi}s (<10s risks false TDR during heavy BVH/PSO spikes)"
}

$runningGame = @(Get-Process -Name 'larp-gemini', 'larp-gpt', 'larp' -ErrorAction SilentlyContinue)
$gameRamGB = if ($runningGame.Count -gt 0) { [math]::Round(($runningGame | Measure-Object -Property WorkingSet64 -Sum).Sum / 1GB, 2) } else { 0.0 }
$os = Get-CimInstance Win32_OperatingSystem
$freeRamGB = [math]::Round($os.FreePhysicalMemory / 1MB, 2)
$effectiveFreeRamGB = [math]::Round($freeRamGB + $gameRamGB, 2)
$totalRamGB = [math]::Round($os.TotalVisibleMemorySize / 1MB, 2)
$ramNote = if ($gameRamGB -gt 0) { "${freeRamGB} GB free + ${gameRamGB} GB active larp session (${effectiveFreeRamGB} GB effective)" } else { "${freeRamGB} GB free of ${totalRamGB} GB" }
if ($effectiveFreeRamGB -lt 8.0) {
    Add-Check 'ENVIRONMENT' 'Free Physical DDR5' 'FAIL' "$ramNote (<8 GB risks SSD pagefile thrashing & audio crackle)"
} elseif ($effectiveFreeRamGB -lt 12.0) {
    Add-Check 'ENVIRONMENT' 'Free Physical DDR5' 'WARN' "$ramNote (close heavy background apps if possible)"
} else {
    Add-Check 'ENVIRONMENT' 'Free Physical DDR5' 'PASS' $ramNote
}

$gpuAdapters = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory -ErrorAction SilentlyContinue | Where-Object { $_.DedicatedUsage -gt 0 })
$deskVramMB = if ($gpuAdapters.Count -gt 0) { [math]::Round(($gpuAdapters | Measure-Object -Property DedicatedUsage -Maximum).Maximum / 1MB, 1) } else { 0.0 }
if ($runningGame.Count -eq 0) {
    if ($deskVramMB -gt 4500) {
        Add-Check 'ENVIRONMENT' 'Pre-Launch VRAM Headroom' 'FAIL' "Desktop apps already hold ${deskVramMB} MB Dedicated VRAM (>4.5 GB on 16 GB RX 9070 XT!)"
    } elseif ($deskVramMB -gt 3200) {
        Add-Check 'ENVIRONMENT' 'Pre-Launch VRAM Headroom' 'WARN' "Desktop apps hold ${deskVramMB} MB Dedicated VRAM (closing idle Steam/browser tabs frees VRAM)"
    } else {
        Add-Check 'ENVIRONMENT' 'Pre-Launch VRAM Headroom' 'PASS' "Desktop Dedicated VRAM = ${deskVramMB} MB (~$([math]::Round(13600 - $deskVramMB, 0)) MB budget headroom)"
    }
}

foreach ($drv in @(@{Drive='C'; Warn=5.0; Fail=1.5}, @{Drive='D'; Warn=20.0; Fail=5.0})) {
    $d = Get-PSDrive $drv.Drive -ErrorAction SilentlyContinue
    if ($d) {
        $freeGB = [math]::Round($d.Free / 1GB, 2)
        if ($freeGB -lt $drv.Fail) {
            Add-Check 'ENVIRONMENT' "Disk $($drv.Drive): Free" 'FAIL' "${freeGB} GB free"
        } elseif ($freeGB -lt $drv.Warn) {
            Add-Check 'ENVIRONMENT' "Disk $($drv.Drive): Free" 'WARN' "${freeGB} GB free"
        } else {
            Add-Check 'ENVIRONMENT' "Disk $($drv.Drive): Free" 'PASS' "${freeGB} GB free"
        }
    }
}

if (Test-Path "$cacheDir\pipelines") {
    Add-Check 'ENVIRONMENT' 'PSO Cache Directory' 'PASS' "$cacheDir\pipelines present"
} else {
    Add-Check 'ENVIRONMENT' 'PSO Cache Directory' 'WARN' "$cacheDir\pipelines not found (first run may compile PSOs)"
}

# ---------------------------------------------------------------------------
# STAGE 3: Optional Rust Unit Test Suite
# ---------------------------------------------------------------------------
if ($RunUnitTests) {
    Push-Location "$workspace\work\CNF-Larp-gemini"
    try {
        $tcBin = "$workspace\work\revictory-rust\rustup\toolchains\1.98.1-x86_64-pc-windows-gnullvm\bin"
        $llvm  = "$workspace\work\revictory-rust\llvm-mingw-20261202-ucrt-x86_64\bin"
        $env:RUSTUP_HOME = "$workspace\work\revictory-rust\rustup"
        $env:CARGO_HOME  = "$workspace\work\revictory-rust\cargo"
        $env:DXC         = "$workspace\work\CNF-sdk-gpt\microsoft.direct3d.dxc\build\native\bin\x64\dxc.exe"
        $env:PATH        = "$tcBin;$llvm;$env:PATH"
        $env:RUSTFLAGS   = '-C target-cpu=znver5'
        $testOut = & "$tcBin\cargo.exe" test --offline --locked --release --target-dir "D:\CNF-build-target-gemini" -j 16 -p larp-core -p larp-shader -p larp-formats -p larp-pipeline -p larp-loader -p larp-game -p larp-gpu -p larp-hle -p larp --lib --bins 2>&1
        if ($LASTEXITCODE -eq 0) {
            $passed = (@($testOut | Select-String 'test result: ok\.') -join ' | ')
            Add-Check 'UNIT-TESTS' 'Full Workspace Suite' 'PASS' $passed
        } else {
            Add-Check 'UNIT-TESTS' 'Full Workspace Suite' 'FAIL' "cargo test exited with code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

# ---------------------------------------------------------------------------
# STAGE 4: Live Runtime Canary & Telemetry Verification
# ---------------------------------------------------------------------------
if (-not $SkipLiveCanary -and $runningGame.Count -eq 0) {
    $canaryStart = Get-Date
    $proc = Start-Process -FilePath 'powershell.exe' -ArgumentList @(
        '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $dlPs1, '-SkipPostQA'
    ) -PassThru -WindowStyle Minimized

    Start-Sleep -Seconds $LiveCanarySeconds

    $live = @(Get-Process -Name 'larp-gemini' -ErrorAction SilentlyContinue)
    if ($live.Count -eq 1 -and $live[0].Responding) {
        $ramMB = [math]::Round($live[0].WorkingSet64 / 1MB, 1)
        $gProc = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue | Where-Object { $_.Name -match "^pid_$($live[0].Id)_" })
        $dedMB = if ($gProc.Count -gt 0) { [math]::Round(($gProc | Measure-Object -Property DedicatedUsage -Sum).Sum / 1MB, 1) } else { 0.0 }
        $nlMB  = if ($gProc.Count -gt 0) { [math]::Round(($gProc | Measure-Object -Property NonLocalUsage -Sum).Sum / 1MB, 1) } else { 0.0 }
        Add-Check 'LIVE-CANARY' 'Window & Responsiveness' 'PASS' "PID $($live[0].Id) Responding=True, Title='$($live[0].MainWindowTitle)', RAM=${ramMB}MB, DedicatedVRAM=${dedMB}MB, NonLocal=${nlMB}MB"
    } else {
        Add-Check 'LIVE-CANARY' 'Window & Responsiveness' 'FAIL' "larp-gemini not running or not responding after ${LiveCanarySeconds}s!"
    }

    if ($live.Count -gt 0) { $live | Stop-Process -Force -ErrorAction SilentlyContinue }
    if ($proc -and -not $proc.HasExited) { $proc | Stop-Process -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 1200

    $canaryLog = Get-ChildItem "$logDir\larp-gemini-*.log" -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $canaryStart.AddSeconds(-2) } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($canaryLog) {
        $cfs = [System.IO.File]::Open($canaryLog.FullName, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        $csr = New-Object System.IO.StreamReader($cfs)
        $cText = ($csr.ReadToEnd() -replace '\x1b\[[0-9;]*m', '')
        $csr.Close(); $cfs.Close()
        $checks = @(
            @{ Name='1ms Audio Timer'; Pattern='timeBeginPeriod.*rc=0' },
            @{ Name='Wide 2M Bindless Heap'; Pattern='views=2097152\s+missing_wide_variants=0' },
            @{ Name='3-Zone Dual-CCD Split'; Pattern='3-zone L3 topology active' },
            @{ Name='Range Allocator Lock'; Pattern="range allocator's slot ensure runs under the allocator's lock" },
            @{ Name='Non-Tex Categories Kept'; Pattern='non-texture categories preserved=true' },
            @{ Name='RDNA4 Wave Size Active'; Pattern='effective=(32|64)' },
            @{ Name='RDNA4 Heap First-Lane'; Pattern='heap_first_lane=true' },
            @{ Name='RDNA4 No-Live-Quads'; Pattern='LARP_NO_LIVE_QUADS' },
            @{ Name='Zero Refused Shaders'; Pattern='refused=0' },
            @{ Name='Startup Exe SHA256 Provenance'; Pattern='larp_launcher: provenance .*exe_sha256=[0-9A-Fa-f]{64}' },
            @{ Name='DXGI Budget Watcher'; Pattern='DXGI budget-change notification watcher active' },
            @{ Name='Upload Soak Telemetry'; Pattern='upload soak: queued' },
            @{ Name='Active Frame Present'; Pattern='fps, .* ms/frame' }
        )
        foreach ($c in $checks) {
            if ($cText -match $c.Pattern) {
                Add-Check 'LIVE-CANARY' $c.Name 'PASS' "Verified in $($canaryLog.Name)"
            } else {
                Add-Check 'LIVE-CANARY' $c.Name 'FAIL' "Pattern '$($c.Pattern)' missing in $($canaryLog.Name)"
            }
        }
        if ($cText -match 'NativeCommandError') {
            Add-Check 'LIVE-CANARY' 'Clean Unwrapped Log' 'FAIL' 'PowerShell NativeCommandError wrapper found in log!'
        } else {
            Add-Check 'LIVE-CANARY' 'Clean Unwrapped Log' 'PASS' 'Clean UTF-8 native log output (no PowerShell ErrorRecord noise)'
        }
        if (Test-Path "$runtime\mods\worldsmith.dll") {
            if ($cText -match 'mod_name=worldsmith.*mod loaded|Mod worldsmith loaded') {
                Add-Check 'LIVE-CANARY' 'WorldSmith Loaded' 'PASS' 'worldsmith.dll loaded cleanly without ViceHook conflict'
            } else {
                Add-Check 'LIVE-CANARY' 'WorldSmith Loaded' 'FAIL' 'worldsmith.dll not reported loaded in canary log!'
            }
        } elseif (Test-Path "$runtime\mods\ViceHook.log") {
            $vhText = [System.IO.File]::ReadAllText("$runtime\mods\ViceHook.log")
            $kFibers = @([regex]::Matches($vhText, 'script registered by module ([0-9A-Fa-f]+)') | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
            if ($vhText -match 'plugin Kerosene\.asi loaded' -and $kFibers.Count -le 2) {
                Add-Check 'LIVE-CANARY' 'Kerosene Single-Instance' 'PASS' "Kerosene.asi loaded cleanly without duplicate mods\ registration (modules=$($kFibers.Count))"
            } else {
                Add-Check 'LIVE-CANARY' 'Kerosene Single-Instance' 'FAIL' "Unexpected ViceHook module count ($($kFibers.Count)) or missing Kerosene load!"
            }
        }
    } else {
        Add-Check 'LIVE-CANARY' 'Canary Log Created' 'FAIL' 'No canary log file produced!'
    }

    $crashEvents = @(Get-WinEvent -FilterHashtable @{LogName='Application','System'; StartTime=$canaryStart} -ErrorAction SilentlyContinue | Where-Object { $_.Id -in 1000,1001,1002,2004,4101 })
    if ($crashEvents.Count -eq 0) {
        Add-Check 'LIVE-CANARY' 'Windows Crash/TDR Events' 'PASS' '0 Application Hang / Fault / OOM / TDR events during canary'
    } else {
        Add-Check 'LIVE-CANARY' 'Windows Crash/TDR Events' 'FAIL' "$($crashEvents.Count) OS crash/hang/TDR event(s) logged!"
    }
}

# ---------------------------------------------------------------------------
# Summary Scorecard
# ---------------------------------------------------------------------------
$passCount = @($script:Results | Where-Object Status -eq 'PASS').Count
$warnCount = @($script:Results | Where-Object Status -eq 'WARN').Count
$failCount = @($script:Results | Where-Object Status -eq 'FAIL').Count

Write-Host "----------------------------------------------------------------------" -ForegroundColor Cyan
$verdictColor = if ($failCount -gt 0) { 'Red' } elseif ($warnCount -gt 0) { 'Yellow' } else { 'Green' }
$verdict = if ($failCount -gt 0) { 'QA GATE FAILED' } elseif ($warnCount -gt 0) { 'QA GATE PASSED WITH WARNINGS' } else { 'QA GATE PASSED (ALL CHECKS GREEN)' }
Write-Host (" {0}  |  PASS: {1}  |  WARN: {2}  |  FAIL: {3}" -f $verdict, $passCount, $warnCount, $failCount) -ForegroundColor $verdictColor
Write-Host "======================================================================" -ForegroundColor Cyan

exit $(if ($failCount -gt 0) { 1 } else { 0 })
