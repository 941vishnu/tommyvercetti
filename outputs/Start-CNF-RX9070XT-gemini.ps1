[CmdletBinding()]
param(
    [string]$GameExe = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game\game_scarlett_master.exe',
    [string]$Fps = '60',
    [string]$Resolution = '2560x1440',
    [ValidateSet('series-x', 'series-s')]
    [string]$Console = 'series-x',
    [int]$CardBudgetMB = 12800,
    [int]$StreamBudgetMB = 5376,
    [int]$PlaceCapMB = 8192,
    [int]$UploadCeilingMB = 2048,
    [ValidateSet('Single', 'Split', 'Off')]
    [string]$AliasMode = 'Split',
    [ValidateSet('off', '2x')]
    [string]$FrameGen = 'off',
    [ValidateSet('Native', 'UltraQuality', 'Quality', 'Balanced', 'BalancedPlus', 'Performance')]
    [string]$UpscalerMode = 'Balanced',
    [ValidateSet('auto', '4.1.2', '3.1.6')]
    [string]$FsrVersion = 'auto',
    [ValidateSet('xbox', 'auto', 'playstation', 'keys')]
    [string]$Prompts = 'xbox',
    [ValidateSet('WorldSmith', 'Kerosene', 'None')]
    [string]$Trainer = 'WorldSmith',
    [ValidateSet('0', '1', 'force')]
    [string]$AntiLag2 = '0',
    [ValidateSet('Consistent60', 'ConsoleDefault', 'HighUntested', 'Keep')]
    [string]$GraphicsPreset = 'Consistent60',
    [int]$FakeSystemBudgetMB = 0,
    [switch]$DisableAutoMipDrop,
    [switch]$DisableCpuMemoCaches,
    [switch]$CardTimes,
    [switch]$Dred,
    [switch]$Preload,
    [switch]$MultiQueue,
    [int]$SubrenderWorkers = 0,
    [ValidateSet('current', 'wide-ccd0', 'wide-relay-ccd0', 'wide-relay-tex-ccd0', 'single-ccd')]
    [string]$PlacementArm = 'wide-relay-ccd0',
    [switch]$DiagCsv,
    [string]$DiagTag = '',
    [switch]$HighUntested,
    [switch]$Wave32,
    [switch]$Wave64,
    [switch]$SkipPostQA,
    [switch]$Preview
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$workspace = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$runtime   = "$workspace\outputs\CNF-RX9070XT-gemini"
$exe       = "$runtime\bin\larp-gemini.exe"
$fsrDir    = "$runtime\bin\fsr"
$shaderDir = "$runtime\bin\shader-replace"
$homeDir   = "$workspace\work\CNF-Larp-home-gemini"
$dataDir   = "$homeDir\data"
$cacheDir  = 'D:\CNF-cache-gemini'
$logDir    = "$homeDir\logs"
$titleSave = "$dataDir\7952987A"
$srcSave   = 'C:\Users\user\AppData\Local\ReVIctory\data\7952987A'
$qaScript  = "$workspace\outputs\Test-CNF-QAGate-gemini.ps1"

foreach ($required in @($GameExe, $exe, "$runtime\bin\D3D12\D3D12Core.dll", "$fsrDir\amd_fidelityfx_loader_dx12.dll", $shaderDir)) {
    if (-not (Test-Path $required)) {
        throw "Required file/folder missing: $required"
    }
}

New-Item -ItemType Directory -Force -Path $homeDir, $dataDir, $cacheDir, $logDir, $titleSave | Out-Null

# Migrate saves + storage ONLY from ReVIctory (per CNF docs: never copy settings.ini or temp/)
if ((Test-Path "$srcSave\saves") -and -not (Test-Path "$titleSave\saves")) {
    Write-Host "[CNF-gemini] Seeding saves and storage from $srcSave ..."
    Copy-Item -Recurse -Force "$srcSave\saves" "$titleSave\saves"
    if (Test-Path "$srcSave\storage") {
        Copy-Item -Recurse -Force "$srcSave\storage" "$titleSave\storage"
    }
}

# Map 'uncapped' to 240 rather than 1000: in larp_gpu::frame::wait, clock_interval=1ms (1000 fps)
# makes limit < clock_interval FALSE for 1ms title polls (turning EventPoll into blocking EventWait
# and dropping GPU busy from 100% to 79%). 240 (4.17ms tick) keeps 1-4ms polls non-blocking.
$isUncappedFps = $Fps.Trim() -match '^(?i:uncapped|unlimited|max|off|0|1000)$'
$effectiveFps  = if ($isUncappedFps) { '240' } else { $Fps.Trim() }
if ($effectiveFps -notmatch '^[0-9]+$' -or [int]$effectiveFps -lt 1 -or [int]$effectiveFps -gt 1000) {
    throw "Invalid -Fps '$Fps': specify an integer 1..1000 or 'uncapped'."
}
$iniFrameRate  = if ([int]$effectiveFps -in @(30, 40, 45, 50, 60, 120, 240)) { $effectiveFps } elseif ([int]$effectiveFps -gt 240) { '240' } else { '60' }
$fpsProvTag    = if ($isUncappedFps) { 'uncapped(240)' } else { $effectiveFps }
$fpsLabel      = if ($isUncappedFps) { 'Uncapped (240 clock)' } else { "$effectiveFps fps" }
$effectivePreset = if ($HighUntested) { 'HighUntested' } else { $GraphicsPreset }

$aliasShare = if ($AliasMode -eq 'Off') { '0' } else { '1' }
$aliasSplit = if ($AliasMode -eq 'Split') { '1' } else { '0' }
$autoMipDrop = if ($DisableAutoMipDrop) { '0' } else { '1' }
$cpuMemos = if ($DisableCpuMemoCaches) { '0' } else { '1' }
$hostWave = if ($Wave32 -and -not $Wave64) { '32' } else { '64' }
if ($SubrenderWorkers -gt 0) {
    if ($SubrenderWorkers -lt 5 -or $SubrenderWorkers -gt 8) {
        throw "Invalid -SubrenderWorkers '$SubrenderWorkers': must be 5..8."
    }
    $effectiveSubrenderWorkers = "$SubrenderWorkers"
} elseif ($MultiQueue) {
    # Async compute requires staying within the title's 5 recording workers (12 track slots).
    $effectiveSubrenderWorkers = '5'
} else {
    $effectiveSubrenderWorkers = '6'
}
$upscalerScale = switch ($UpscalerMode) {
    'Native'       { '1.000' }
    'UltraQuality' { '0.770' }
    'Quality'      { '0.667' }
    'Balanced'     { '0.580' }
    'BalancedPlus' { '0.540' }
    'Performance'  { '0.500' }
    default        { '0.580' }
}
$iniUpscalerMode = switch ($UpscalerMode) {
    'Native'       { 'native' }
    'UltraQuality' { 'ultra quality' }
    'Quality'      { 'quality' }
    'Balanced'     { 'balanced' }
    'BalancedPlus' { 'balanced' }
    'Performance'  { 'performance' }
    default        { 'balanced' }
}

$envMap = [ordered]@{
    LARP_GAME_DIR             = (Split-Path -Parent $GameExe)
    LARP_DATA_DIR             = $dataDir
    LARP_CACHE_DIR            = $cacheDir
    LARP_FSR_PATH             = $fsrDir
    LARP_SHADER_REPLACE       = $shaderDir
    LARP_CORES                = 'fast'
    LARP_PLACEMENT_ARM        = $PlacementArm
    LARP_SUBMIT_CORE          = '1'
    LARP_SUBRENDER_WORKERS    = $effectiveSubrenderWorkers
    LARP_PIPELINE_WAIT_MS     = '4'
    LARP_ONE_QUEUE            = $(if ($MultiQueue) { '0' } else { '1' })
    LARP_HOST_MAX_WAVE        = $hostWave
    LARP_FAST_F16             = '1'
    LARP_FAST_MINMAX          = '1'
    LARP_ALIAS_SHARE          = $aliasShare
    LARP_ALIAS_SPLIT_HEAPS    = $aliasSplit
    LARP_PLACE_CAP_MB         = "$PlaceCapMB"
    LARP_UPLOAD_CEILING_MB    = "$UploadCeilingMB"
    LARP_AUTO_TEXTURE_DROP    = $autoMipDrop
    LARP_MAX_INFLIGHT_LISTS   = '192'
    LARP_FAST_HEAP_TABLES     = '1'
    LARP_OPT_COPY_BATCH       = '1'
    LARP_OPT_VIEW_MIRROR      = '1'
    LARP_OPT_LIST_REUSE       = '1'
    LARP_OPT_RELEASE_HELD     = '1'
    LARP_HEAP_ONE             = '1'
    LARP_WC_KEEP              = '1'
    LARP_STRICT_SRV_LAYOUT    = '0'
    LARP_PIPELINE_HOLD_PRIORITY = 'normal'
    LARP_PIPELINE_INPLAY_NORMAL = '1'
    LARP_TEXTURE_AT_CACHE     = $cpuMemos
    LARP_COPY_MEMO            = $cpuMemos
    LARP_FG_PACE_MADE         = '1'
    LARP_SWEEP_IN_AIR         = '1'
    LARP_WINDOW_MAPPED_MB     = '3072'
    LARP_SOUND_THREADS        = '1'
    LARP_ANTILAG2             = $AntiLag2
    LARP_PROMPTS              = $Prompts
    LARP_HOST_NAME            = 'larp.exe'
    LARP_TRAINER              = '1'
    LARP_RESOLUTION           = $Resolution
    LARP_FRAME_RATE           = $effectiveFps
    LARP_UPSCALER             = 'fsr'
    LARP_UPSCALER_SCALE       = $upscalerScale
    LARP_FRAME_GENERATION     = $FrameGen
    LARP_FRAME_GENERATOR      = 'fsr'
    LARP_DISPLAY_MODE         = 'borderless'
    LARP_KEEP_DRAWN_PIPELINES = '1'
    LARP_COMPILER_GUARD       = '1'
    LARP_PRELOAD_THREADS      = $(if ($Preload) { '12' } else { '8' })
    LARP_DSTORAGE_WORKERS     = '8'
    LARP_DSTORAGE_STAGING_MB  = '64'
    LARP_NO_ADVISOR           = '1'
    NO_COLOR                  = '1'
}
if ($FsrVersion -ne 'auto') {
    $envMap['LARP_FSR_VERSION'] = $FsrVersion
}
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if ($CardTimes) {
    $envMap['LARP_CARD_TIMES'] = '1'
}
if ($Dred) {
    $envMap['LARP_D3D12_DRED'] = '1'
}
if ($DiagCsv) {
    $sanitizedTag = ($DiagTag.Trim() -replace '[^A-Za-z0-9_-]', '')
    $tagPart = if ($sanitizedTag) { "-$sanitizedTag" } else { '' }
    $diagCsvPath = "$logDir\frames-ab-$PlacementArm$tagPart-$stamp.csv"
    $envMap['LARP_DIAGNOSTICS_GPT'] = '1'
    $envMap['LARP_DIAG_FRAME_CSV'] = $diagCsvPath
} else {
    $diagCsvPath = $null
}
if ($FakeSystemBudgetMB -gt 0) {
    $envMap['LARP_FAKE_SYSTEM_BUDGET_MB'] = "$FakeSystemBudgetMB"
}
if ($Preload) {
    $envMap['LARP_PRELOAD'] = '1'
    $envMap['LARP_PRELOAD_FLUSH_S'] = '120'
}
if ($Trainer -in @('Kerosene', 'None')) {
    # Kerosene loads via ViceHook's xinput1_4.dll proxy (single instance); None disables all mods.
    $envMap['LARP_NO_MODS'] = '1'
}

$runArgs = @('run', $GameExe, '--execute', '--console', $Console)
if ($CardBudgetMB -gt 0) {
    $runArgs += @('--card-budget', "$CardBudgetMB")
}
if ($StreamBudgetMB -gt 0) {
    $runArgs += @('--stream-budget', "$StreamBudgetMB")
}

if ($Preview) {
    Write-Host "[CNF-gemini Preview] Executable: $exe"
    Write-Host "[CNF-gemini Preview] GraphicsPreset: $effectivePreset | UpscalerMode: $UpscalerMode ($upscalerScale)"
    Write-Host "[CNF-gemini Preview] Args: $($runArgs -join ' ')"
    $envMap.GetEnumerator() | ForEach-Object { Write-Host ("  {0} = {1}" -f $_.Key, $_.Value) }
    return
}

# Pre-flight cleanup & quick RAM/VRAM health check
$existing = @(Get-Process -Name 'larp-gemini', 'larp-gpt', 'larp' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    Write-Host "[CNF-gemini] Closing $($existing.Count) previous larp instance(s) to free RAM/VRAM and unlock caches..." -ForegroundColor Yellow
    $existing | Stop-Process -Force
    Start-Sleep -Milliseconds 400
}

# Apply or seed clean UTF-8 (no BOM) settings.ini after closing any running instance so F10/file state never races
$settingsIni = "$titleSave\settings.ini"
$needsSeed = (-not (Test-Path $settingsIni)) -or ($effectivePreset -ne 'Keep')
if (-not $needsSeed -and (Test-Path $settingsIni)) {
    $rawBytes = [System.IO.File]::ReadAllBytes($settingsIni)
    if ($rawBytes.Length -ge 3 -and $rawBytes[0] -eq 0xEF -and $rawBytes[1] -eq 0xBB -and $rawBytes[2] -eq 0xBF) {
        $needsSeed = $true
    }
}
if ($needsSeed) {
    $preservedFirstPerson = 'off'
    if (Test-Path $settingsIni) {
        Copy-Item -Force $settingsIni "$settingsIni.bak"
        $oldLines = Get-Content $settingsIni -ErrorAction SilentlyContinue
        foreach ($ol in $oldLines) {
            if ($ol -match '^\s*first_person\s*=\s*(on|off)\s*$') {
                $preservedFirstPerson = $Matches[1].ToLowerInvariant()
            }
        }
    }
    $untestedBlock = switch ($effectivePreset) {
        'Consistent60' {
@"

[untested]
; Consistent 60 FPS RDNA 4 profile: trims Series X 30-FPS RT/cascade/raymarch spikes while keeping full textures & geometry
rt_directional_shadows = low
rt_dynamic_shadows = off
rt_local_shadows = low
rt_lod_light_shadows = off
bvh_quality = medium
directional_shadow_quality = medium
local_shadow_quality = medium
shadow_soft_shadows = medium
shadow_grass_shadows = low
reflection_quality = medium
volumetrics_quality = medium
volumetrics_lighting_quality = medium
water_lighting_quality = medium
tree_tessellation_enabled = off
max_tex_upgrades_per_frame = 2
ssro_sample_count = 1
small_cull_threshold = 2
"@
        }
        'HighUntested' {
@"

[untested]
directional_shadow_quality = high
global_illumination_quality = high
lighting_quality = high
local_shadow_quality = high
mirror_quality = high
reflection_quality = high
subsurface_scatter_quality = high
tessellation = high
texture_quality = high
volumetrics_quality = high
water_quality = high
particle_quality = high
decal_quality = high
pom_quality = high
tree_quality = high
rt_directional_shadows = high
rt_local_shadows = high
bvh_quality = high
shadow_soft_shadows = high
volumetrics_lighting_quality = high
water_lighting_quality = high
water_simulation_quality = high
water_surface_wave_sim_quality = high
water_tessellation_quality = high
directional_screen_space_shadow_quality = 2
world_height_shadow_quality = 2
"@
        }
        default { "" }
    }
    $iniText = @"
; Tuned RX 9070 XT + 9950X3D2 profile for larp-gemini (preset=$effectivePreset; editable live via F10)
[picture]
resolution = $Resolution
frame_rate = $iniFrameRate
upscaler = fsr
upscaler_mode = $iniUpscalerMode
frame_generation = $FrameGen
frame_generator = fsr
texture_detail = full
first_person = $preservedFirstPerson$untestedBlock
"@
    [System.IO.File]::WriteAllText($settingsIni, ($iniText -replace "`r?`n", "`r`n"), [System.Text.UTF8Encoding]::new($false))
}
if (Test-Path "$exe.v7-active") {
    Remove-Item -Force "$exe.v7-active" -ErrorAction SilentlyContinue
}

# Sync active trainer selection across workspace and Downloads\outputs runtimes
$dlRuntime = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\outputs\CNF-RX9070XT-gemini'
foreach ($rt in @($runtime, $dlRuntime)) {
    if (-not (Test-Path $rt)) { continue }
    Get-ChildItem -Path "$rt\bin","$rt\mods" -Filter '*.kero-active' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path "$rt\mods" | Out-Null
    switch ($Trainer) {
        'WorldSmith' {
            foreach ($kFile in @("$rt\bin\xinput1_4.dll", "$rt\mods\ViceHook.dll", "$rt\mods\Kerosene.asi")) {
                if (Test-Path $kFile) { Remove-Item -Force $kFile }
            }
            if (Test-Path "$rt\mods-optional\WorldSmith\worldsmith.dll") {
                Copy-Item -Force "$rt\mods-optional\WorldSmith\worldsmith.dll" "$rt\mods\worldsmith.dll"
            }
        }
        'Kerosene' {
            if (Test-Path "$rt\mods\worldsmith.dll") { Remove-Item -Force "$rt\mods\worldsmith.dll" }
            if (Test-Path "$rt\mods-optional\Kerosene\xinput1_4.dll") {
                Copy-Item -Force "$rt\mods-optional\Kerosene\xinput1_4.dll" "$rt\bin\xinput1_4.dll"
                Copy-Item -Force "$rt\mods-optional\Kerosene\ViceHook.dll" "$rt\mods\ViceHook.dll"
                Copy-Item -Force "$rt\mods-optional\Kerosene\Kerosene.asi" "$rt\mods\Kerosene.asi"
                if (Test-Path "$rt\mods-optional\Kerosene\Kerosene") {
                    $savedIni = $null
                    if (Test-Path "$rt\mods\Kerosene\settings.ini") {
                        $savedIni = [System.IO.File]::ReadAllBytes("$rt\mods\Kerosene\settings.ini")
                    }
                    New-Item -ItemType Directory -Force -Path "$rt\mods\Kerosene" | Out-Null
                    Copy-Item -Recurse -Force "$rt\mods-optional\Kerosene\Kerosene\*" "$rt\mods\Kerosene"
                    if ($null -ne $savedIni) {
                        [System.IO.File]::WriteAllBytes("$rt\mods\Kerosene\settings.ini", $savedIni)
                    }
                }
            }
        }
        'None' {
            foreach ($mFile in @("$rt\bin\xinput1_4.dll", "$rt\mods\ViceHook.dll", "$rt\mods\Kerosene.asi", "$rt\mods\worldsmith.dll")) {
                if (Test-Path $mFile) { Remove-Item -Force $mFile }
            }
        }
    }
}

$osInfo = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue
if ($osInfo) {
    $freeRamGB = [math]::Round($osInfo.FreePhysicalMemory / 1MB, 1)
    if ($freeRamGB -lt 9.0) {
        Write-Host "[CNF-gemini Pre-Flight WARN] Low free physical RAM (${freeRamGB} GB); closing heavy background apps is recommended." -ForegroundColor Yellow
    }
}

foreach ($stale in @(
    'LARP_PIPELINE_WAIT_MS', 'LARP_PRELOAD', 'LARP_VIEW_HEAP', 'LARP_PROMPTS',
    'LARP_TRAINER', 'LARP_NO_MODS', 'LARP_HOST_NAME', 'LARP_REBAR_UPLOAD',
    'LARP_WINDOW_MAPPED_MB', 'LARP_ALIAS_SHARE', 'LARP_ALIAS_SPLIT_HEAPS',
    'LARP_PLACE_CAP_MB', 'LARP_UPLOAD_CEILING_MB', 'LARP_AUTO_TEXTURE_DROP',
    'LARP_FRAME_GENERATION', 'LARP_FAKE_SYSTEM_BUDGET_MB', 'LARP_FSR_VERSION',
    'LARP_CARD_TIMES', 'LARP_STRICT_SRV_LAYOUT', 'LARP_FAST_F16',
    'LARP_FAST_MINMAX', 'LARP_CARD_LEAST_KB', 'LARP_HOST_MAX_WAVE',
    'LARP_TEXTURE_AT_CACHE', 'LARP_COPY_MEMO',
    'LARP_DIAGNOSTICS_GPT', 'LARP_DIAG_FRAME_CSV', 'LARP_D3D12_DRED', 'LARP_D3D12_DEBUG',
    'LARP_PLACEMENT_ARM', 'LARP_PIPELINE_HOLD_PRIORITY', 'LARP_PIPELINE_INPLAY_NORMAL'
)) {
    [Environment]::SetEnvironmentVariable($stale, $null, 'Process')
}
foreach ($entry in $envMap.GetEnumerator()) {
    [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
}

$logFile = "$logDir\larp-gemini-$stamp.log"
$exeHash  = (Get-FileHash $exe -Algorithm SHA256).Hash
$exeMtime = (Get-Item $exe).LastWriteTimeUtc.ToString('o')
$provUtc  = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.ffffffZ')
$provLine = "$provUtc  INFO larp_launcher: provenance exe=""$exe"" exe_sha256=$exeHash exe_mtime=""$exeMtime"" fps=$fpsProvTag fg=$FrameGen wave=$hostWave preset=$effectivePreset antilag2=$AntiLag2 upscaler=$UpscalerMode fsr_ver=$FsrVersion alias_mode=$AliasMode multi_queue=$([int][bool]$MultiQueue) subrender_workers=$effectiveSubrenderWorkers placement_arm=$PlacementArm card_budget_mb=$CardBudgetMB stream_budget_mb=$StreamBudgetMB place_cap_mb=$PlaceCapMB upload_ceiling_mb=$UploadCeilingMB auto_mip_drop=$autoMipDrop fake_sys_budget_mb=$FakeSystemBudgetMB trainer=$Trainer`r`n"
[System.IO.File]::WriteAllText($logFile, $provLine, [System.Text.UTF8Encoding]::new($false))

$trainerHint = switch ($Trainer) {
    'WorldSmith' { 'WorldSmith v2026.12.06 (RB + D-Pad Left or F8; Cash & Bank)' }
    'Kerosene'   { 'Kerosene v0.9.1-alpha (RB + D-Pad Left or F5; Cash & BuckMe)' }
    default      { 'None (vanilla)' }
}
Write-Host "[CNF-gemini v17] Starting $exe ($Resolution @ $fpsLabel, Arm=$PlacementArm, Preset=$effectivePreset, FG=$FrameGen, AntiLag2=$AntiLag2, Wave=$hostWave, FSR=$UpscalerMode/$FsrVersion, MultiQueue=$([bool]$MultiQueue), Workers=$effectiveSubrenderWorkers, AliasMode=$AliasMode, CardBudget=${CardBudgetMB}MB, StreamBudget=${StreamBudgetMB}MB, Trainer=$trainerHint)..." -ForegroundColor Cyan
Write-Host "[CNF-gemini v17] Log: $logFile (exe_sha256=$($exeHash.Substring(0,16))...)"
if ($diagCsvPath) {
    Write-Host "[CNF-gemini v17] Frame CSV: $diagCsvPath" -ForegroundColor Green
}

# Direct kernel file-handle append redirection (preserves line-1 provenance header and avoids PowerShell 5.1 ErrorRecord + conhost pipe backpressure on Present!)
$quotedArgs = ($runArgs | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
$cmdLine = """""$exe"" $quotedArgs >> ""$logFile"" 2>&1"""
& cmd.exe /d /s /c $cmdLine
$exitCode = $LASTEXITCODE

if (-not $SkipPostQA -and (Test-Path $qaScript) -and (Test-Path $logFile)) {
    Write-Host "`n[CNF-gemini Post-Session QA Scorecard]" -ForegroundColor Cyan
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $qaScript -AnalyzeLog $logFile
}

exit $exitCode
