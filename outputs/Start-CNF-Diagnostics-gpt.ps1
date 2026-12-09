[CmdletBinding()]
param(
    [string]$GameExe = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game\game_scarlett_master.exe',
    [string]$Fps = 'uncapped',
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
    [ValidateSet('0', '1', 'force')]
    [string]$AntiLag2 = '0',
    [ValidateSet('Keep', 'Consistent60', 'HighUntested')]
    [string]$GraphicsPreset = 'Keep',
    [switch]$DisableAutoMipDrop,
    [switch]$CardTimes,
    [switch]$MultiQueue,
    [int]$SubrenderWorkers = 0,
    [switch]$Dred,
    [switch]$D3d12Debug,
    [int]$CanarySeconds = 0,
    [switch]$Preview
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$workspace = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$runtime   = "$workspace\outputs\CNF-RX9070XT-diag-gpt"
$exe       = "$runtime\bin\larp-diag-gpt.exe"
$fsrDir    = "$runtime\bin\fsr"
$shaderDir = "$runtime\bin\shader-replace"
$homeDir   = "$workspace\work\CNF-Diagnostics-home-gpt"
$dataDir   = "$homeDir\data"
$cacheDir  = 'D:\CNF-cache-gemini'
$logDir    = "$homeDir\logs"
$titleSave = "$dataDir\7952987A"

foreach ($required in @($GameExe, $exe, "$runtime\bin\D3D12\D3D12Core.dll", "$fsrDir\amd_fidelityfx_loader_dx12.dll", $shaderDir)) {
    if (-not (Test-Path $required)) {
        throw "Required file/folder missing: $required"
    }
}

New-Item -ItemType Directory -Force -Path $homeDir, $dataDir, $cacheDir, $logDir, $titleSave | Out-Null

$isUncappedFps = $Fps.Trim() -match '^(?i:uncapped|unlimited|max|off|0|1000)$'
$effectiveFps  = if ($isUncappedFps) { '240' } else { $Fps.Trim() }
if ($effectiveFps -notmatch '^[0-9]+$' -or [int]$effectiveFps -lt 1 -or [int]$effectiveFps -gt 1000) {
    throw "Invalid -Fps '$Fps': specify an integer 1..1000 or 'uncapped'."
}
$iniFrameRate = if ([int]$effectiveFps -in @(30, 40, 45, 50, 60, 120, 240)) { $effectiveFps } elseif ([int]$effectiveFps -gt 240) { '240' } else { '60' }
$fpsProvTag   = if ($isUncappedFps) { 'uncapped(240)' } else { $effectiveFps }
$fpsLabel     = if ($isUncappedFps) { 'Uncapped (240 clock)' } else { "$effectiveFps fps" }

$aliasShare = if ($AliasMode -eq 'Off') { '0' } else { '1' }
$aliasSplit = if ($AliasMode -eq 'Split') { '1' } else { '0' }
$autoMipDrop = if ($DisableAutoMipDrop) { '0' } else { '1' }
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

$stamp   = Get-Date -Format 'yyyyMMdd-HHmmss'
$logFile = "$logDir\larp-diag-gpt-$stamp.log"
$csvFile = "$logDir\frames-diag-gpt-$stamp.csv"

$envMap = [ordered]@{
    LARP_GAME_DIR             = (Split-Path -Parent $GameExe)
    LARP_DATA_DIR             = $dataDir
    LARP_CACHE_DIR            = $cacheDir
    LARP_FSR_PATH             = $fsrDir
    LARP_SHADER_REPLACE       = $shaderDir
    LARP_CORES                = 'fast'
    LARP_SUBMIT_CORE          = '1'
    LARP_SUBRENDER_WORKERS    = $effectiveSubrenderWorkers
    LARP_PIPELINE_WAIT_MS     = '4'
    LARP_ONE_QUEUE            = $(if ($MultiQueue) { '0' } else { '1' })
    LARP_HOST_MAX_WAVE        = '64'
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
    LARP_TEXTURE_AT_CACHE     = '1'
    LARP_COPY_MEMO            = '1'
    LARP_FG_PACE_MADE         = '1'
    LARP_SWEEP_IN_AIR         = '1'
    LARP_WINDOW_MAPPED_MB     = '3072'
    LARP_SOUND_THREADS        = '1'
    LARP_ANTILAG2             = $AntiLag2
    LARP_PROMPTS              = $Prompts
    LARP_HOST_NAME            = 'larp.exe'
    LARP_NO_MODS              = '1'
    LARP_RESOLUTION           = $Resolution
    LARP_FRAME_RATE           = $effectiveFps
    LARP_UPSCALER             = 'fsr'
    LARP_UPSCALER_SCALE       = $upscalerScale
    LARP_FRAME_GENERATION     = $FrameGen
    LARP_FRAME_GENERATOR      = 'fsr'
    LARP_DISPLAY_MODE         = 'borderless'
    LARP_KEEP_DRAWN_PIPELINES = '1'
    LARP_COMPILER_GUARD       = '1'
    LARP_PRELOAD_THREADS      = '8'
    LARP_DSTORAGE_WORKERS     = '8'
    LARP_DSTORAGE_STAGING_MB  = '64'
    LARP_NO_ADVISOR           = '1'
    LARP_DIAGNOSTICS_GPT      = '1'
    LARP_DIAG_FRAME_CSV       = $csvFile
    NO_COLOR                  = '1'
}
if ($FsrVersion -ne 'auto') {
    $envMap['LARP_FSR_VERSION'] = $FsrVersion
}
if ($CardTimes) {
    $envMap['LARP_CARD_TIMES'] = '1'
}
if ($Dred) {
    $envMap['LARP_D3D12_DRED'] = '1'
}
if ($D3d12Debug) {
    $envMap['LARP_D3D12_DEBUG'] = '1'
}

$runArgs = @('run', $GameExe, '--execute', '--console', $Console)
if ($CardBudgetMB -gt 0) {
    $runArgs += @('--card-budget', "$CardBudgetMB")
}
if ($StreamBudgetMB -gt 0) {
    $runArgs += @('--stream-budget', "$StreamBudgetMB")
}

if ($Preview) {
    Write-Host "[CNF-Diag-gpt Preview] Executable: $exe"
    Write-Host "[CNF-Diag-gpt Preview] Home: $homeDir | Preset: $GraphicsPreset | UpscalerMode: $UpscalerMode ($upscalerScale)"
    Write-Host "[CNF-Diag-gpt Preview] Log: $logFile | CSV: $csvFile"
    $envMap.GetEnumerator() | ForEach-Object { Write-Host ("  {0} = {1}" -f $_.Key, $_.Value) }
    return
}

$existing = @(Get-Process -Name 'larp-diag-gpt', 'larp-gemini', 'larp-gpt', 'larp' -ErrorAction SilentlyContinue)
if ($existing.Count -gt 0) {
    $existing | Stop-Process -Force
    Start-Sleep -Milliseconds 400
}

$settingsIni = "$titleSave\settings.ini"
if ($GraphicsPreset -ne 'Keep' -or -not (Test-Path $settingsIni)) {
    $untestedBlock = switch ($GraphicsPreset) {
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
        default {
@"

[untested]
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
    }
    $iniText = @"
; Isolated diagnostics profile for larp-diag-gpt (preset=$GraphicsPreset)
[picture]
resolution = $Resolution
frame_rate = $iniFrameRate
upscaler = fsr
upscaler_mode = $iniUpscalerMode
frame_generation = $FrameGen
frame_generator = fsr
texture_detail = full
first_person = off$untestedBlock
"@
    [System.IO.File]::WriteAllText($settingsIni, ($iniText -replace "`r?`n", "`r`n"), [System.Text.UTF8Encoding]::new($false))
}

foreach ($stale in @('LARP_CARD_TIMES', 'LARP_FSR_VERSION', 'LARP_TRAINER', 'LARP_D3D12_DRED', 'LARP_D3D12_DEBUG')) {
    [Environment]::SetEnvironmentVariable($stale, $null, 'Process')
}
foreach ($entry in $envMap.GetEnumerator()) {
    [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
}

$exeHash  = (Get-FileHash $exe -Algorithm SHA256).Hash
$exeMtime = (Get-Item $exe).LastWriteTimeUtc.ToString('o')
$provUtc  = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.ffffffZ')
$provLine = "$provUtc  INFO larp_launcher: provenance exe=""$exe"" exe_sha256=$exeHash exe_mtime=""$exeMtime"" diag_gpt=1 build=release_lightweight multi_queue=$([int][bool]$MultiQueue) subrender_workers=$effectiveSubrenderWorkers dred=$([int][bool]$Dred) d3d12_debug=$([int][bool]$D3d12Debug) csv=""$csvFile"" fps=$fpsProvTag fg=$FrameGen preset=$GraphicsPreset upscaler=$UpscalerMode card_budget_mb=$CardBudgetMB stream_budget_mb=$StreamBudgetMB place_cap_mb=$PlaceCapMB upload_ceiling_mb=$UploadCeilingMB`r`n"
[System.IO.File]::WriteAllText($logFile, $provLine, [System.Text.UTF8Encoding]::new($false))

Write-Host "[CNF-Diag-gpt] Starting isolated diagnostics build ($Resolution @ $fpsLabel, Preset=$GraphicsPreset, Upscaler=$UpscalerMode, MultiQueue=$([bool]$MultiQueue), Workers=$effectiveSubrenderWorkers, CardTimes=$([bool]$CardTimes), Dred=$([bool]$Dred))..." -ForegroundColor Cyan
Write-Host "[CNF-Diag-gpt] Log: $logFile"
Write-Host "[CNF-Diag-gpt] CSV: $csvFile"

$quotedArgs = ($runArgs | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
$cmdLine = """""$exe"" $quotedArgs >> ""$logFile"" 2>&1"""

if ($CanarySeconds -gt 0) {
    $proc = Start-Process -FilePath 'cmd.exe' -ArgumentList '/d', '/s', '/c', $cmdLine -PassThru -WindowStyle Hidden
    $deadline = (Get-Date).AddSeconds($CanarySeconds)
    while ((Get-Date) -lt $deadline -and -not $proc.HasExited) {
        Start-Sleep -Milliseconds 500
    }
    $alive = @(Get-Process -Name 'larp-diag-gpt', 'larp' -ErrorAction SilentlyContinue)
    if ($alive.Count -gt 0) {
        $alive | Stop-Process -Force
        Start-Sleep -Milliseconds 600
    }
    if (-not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
    exit 0
} else {
    & cmd.exe /d /s /c $cmdLine
    exit $LASTEXITCODE
}
