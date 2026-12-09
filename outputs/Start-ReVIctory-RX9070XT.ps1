[CmdletBinding()]
param(
    [ValidateSet(30, 40, 45, 50, 60)]
    [int]$FrameCap = 40,

    [ValidateSet('quality', 'balanced')]
    [string]$Upscale = 'quality',

    [ValidateSet('3840x2160', '2560x1440')]
    [string]$OutputSize = '3840x2160',

    [ValidateSet('Balanced', 'LauncherAuto')]
    [string]$CpuWorkers = 'Balanced',

    [string]$GameExe = 'C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game\game_scarlett_master.exe',

    [string]$Victory,

    [switch]$Patched,

    [switch]$Next,

    [switch]$Desktop45,

    [switch]$Fork060,

    [switch]$ForkDarner,

    [switch]$Prepare,

    [switch]$Measure,

    [switch]$Borderless,

    [switch]$InPlace,

    [switch]$TitleFree,

    [switch]$MemProbe,

    [switch]$Preview
)

$ErrorActionPreference = 'Stop'
$workspace = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $workspace 'work'))) {
    $workspace = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
}
$isCustomFork = $Desktop45 -or $Fork060
if ($ForkDarner) {
    if ($Next -or $Desktop45 -or $Fork060 -or $Patched -or $Victory -or $InPlace -or $TitleFree -or $MemProbe) {
        throw 'Select one runtime and its supported profile options.'
    }
    if ($OutputSize -ne '2560x1440') { throw 'The Darner profile requires -OutputSize 2560x1440.' }
    $darnerRoot = Join-Path $workspace 'work\Darner'
    $darner = (Get-Item -LiteralPath (Join-Path $darnerRoot 'target\diag\darner.exe')).FullName
    $darnerHome = Join-Path $workspace 'work\Darner-home'
    $ffxDir = Join-Path $darnerRoot 'target\diag\fidelityfx'
    $fullscreenScript = Join-Path $darnerRoot 'scripts\fullscreen.ps1'
    $game = (Get-Item -LiteralPath $GameExe).FullName
    $workers = if ($CpuWorkers -eq 'LauncherAuto') { @{ Translate = 16; Copy = 10 } } else { @{ Translate = 12; Copy = 8 } }
    $options = @('play', $game, '--res', '1440', '--fg-type', 'fsr4', '--dlss', $Upscale, '--fps', [string]$FrameCap, '--no-framegen-ready')
    $settings = [ordered]@{
        DARNER_NATIVE_1440P      = '1'
        DARNER_PC_FSR            = '1'
        DARNER_DLSS_MODE         = $Upscale
        DARNER_FRAME_INTERVAL_US = [string][int][math]::Round(1000000 / $FrameCap)
        DARNER_HEAP_HOOKS        = '1'
        DARNER_CARD_ALL          = '0'
        DARNER_CARD_STEPS        = '1'
        DARNER_TEXTURE_QUALITY   = 'high'
        DARNER_CARD_CPU_FILE     = '1'
        DARNER_PAGE_BUFFERS      = '3'
        DARNER_TEX_PARK          = '1'
        DARNER_RANGE_LOCK        = '1'
        DARNER_RAM_TRIM          = 'whole'
        DARNER_TILE_HEAP_MB      = '4096'
        DARNER_AMD_LOSS_GUARD    = 'split'
        DARNER_CACHE_CORES       = '0'
        DARNER_SUBMIT_CORE_ALONE = '0'
        DARNER_THIN_THREADS      = [string]$workers.Translate
        DARNER_WIDE_THREADS      = [string]$workers.Copy
    }
    $darnerLogFilter = $null
    if ($Measure -and -not $Prepare) {
        $settings.DARNER_STATS_LOG = '1'
        $settings.DARNER_LONG_FRAMES = '1'
        $settings.DARNER_PANEL = '1'
        $darnerLogFilter = 'warn,darner_gpu::cores=info,darner_gpu::heap_hooks=info,darner_gpu::ramtrim=info,darner_gpu::fileback=info,darner_gpu::watch::rangelock=info,darner_gpu::host=info,darner_loader::heap_budget=info,darner_hle::modules::fidelityfx::pc=info,darner_hle::streamline::fsr=info'
    }
    foreach ($key in $settings.Keys) { $options += @('--set', "$key=$($settings[$key])") }
    if ($Prepare) { $options += '--preload' }
    if ($Preview) {
        [pscustomobject]@{
            Launcher      = $darner
            Game          = $game
            DarnerHome    = $darnerHome
            FidelityFxDir = $ffxDir
            Upscaler      = "FSR 4 $Upscale"
            Output        = $OutputSize
            FrameCap      = $FrameCap
            Borderless    = [bool]$Borderless
            LogFilter     = $darnerLogFilter
            Settings      = $settings
            Arguments     = $options -join ' '
        }
        return
    }
    if (Get-Process -Name darner -ErrorAction SilentlyContinue) {
        throw 'Close the running darner.exe process before starting this profile.'
    }
    New-Item -Path $darnerHome -ItemType Directory -Force | Out-Null
    $drnSaveRoot = Join-Path $darnerHome 'data\7952987A'
    $revSaveRoot = Join-Path $env:LOCALAPPDATA 'ReVIctory\data\7952987A'
    if (-not (Test-Path -LiteralPath (Join-Path $drnSaveRoot 'saves')) -and (Test-Path -LiteralPath (Join-Path $revSaveRoot 'saves'))) {
        New-Item -Path $drnSaveRoot -ItemType Directory -Force | Out-Null
        foreach ($part in @('saves', 'storage')) {
            $srcPart = Join-Path $revSaveRoot $part
            if (Test-Path -LiteralPath $srcPart) {
                Copy-Item -Path $srcPart -Destination $drnSaveRoot -Recurse -Force
            }
        }
    }
    $env:DARNER_HOME = $darnerHome
    if (Test-Path -LiteralPath $ffxDir) { $env:DARNER_FIDELITYFX_DIR = $ffxDir }
    if ($darnerLogFilter) { $env:DARNER_LOG = $darnerLogFilter }
    if ($Borderless -and -not $Prepare -and (Test-Path -LiteralPath $fullscreenScript)) {
        Start-Process powershell.exe -WindowStyle Hidden -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'RemoteSigned', '-File', $fullscreenScript) | Out-Null
    }
    & $darner @options
    exit $LASTEXITCODE
}
$sourceFolder = if ($Fork060) { 'work\ReVIctory-0.60' } elseif ($Desktop45) { 'work\ReVIctory-45' } elseif ($Next) { 'work\ReVIctory-next' } else { 'work\ReVIctory' }
$sourceRoot = Join-Path $workspace $sourceFolder
$playScript = Join-Path $sourceRoot 'scripts\play.ps1'
$GameExe = (Get-Item -LiteralPath $GameExe).FullName
if (@(@($Fork060, $Desktop45, $Next, $Patched, $Victory) | Where-Object { $_ }).Count -gt 1) {
    throw 'Choose one of -Fork060, -Desktop45, -Next, -Patched, or -Victory.'
}
if ($Next) {
    $Victory = Join-Path $sourceRoot 'target\diag\victory-measured.exe'
} elseif ($Patched -or $isCustomFork) {
    $Victory = Join-Path $sourceRoot 'target\diag\victory.exe'
} elseif (-not $Victory) {
    $Victory = Join-Path (Split-Path -Parent $GameExe) 'victory.exe'
}
$Victory = (Get-Item -LiteralPath $Victory).FullName

$frameInterval = @{ 30 = '33.333'; 40 = '25'; 45 = '22.222'; 50 = '20'; 60 = '16.667' }
$workers = if ($CpuWorkers -eq 'LauncherAuto') {
    @{ Translate = 16; Copy = 10 }
} else {
    @{ Translate = 12; Copy = 8 }
}
$overrides = @{
    VICTORY_OUTPUT                 = $OutputSize
    VICTORY_FRAME_INTERVAL_MS      = $frameInterval[$FrameCap]
    VICTORY_FSR_FRAMEGEN           = '0'
    VICTORY_PIPELINE_WAIT_MS       = '5'
    VICTORY_HEAP_TEXTURES_PIECE_MS = '4'
    # Keep submit/prep/translators together (cross-CCD split hurt thin+prep in 140346).
    VICTORY_LIST_OTHER             = '0'
    VICTORY_CACHE_CORES            = '0'
    VICTORY_THIN_THREADS           = [string]$workers.Translate
    VICTORY_WIDE_THREADS           = [string]$workers.Copy
}
if ($TitleFree) {
    $overrides.VICTORY_TITLE_FREE = '1'
}
if ($Next -or $isCustomFork) {
    $overrides.VICTORY_RECOMP = '2'
}
if ($isCustomFork) {
    $overrides.VICTORY_THIN_SPLIT = '1'
    $overrides.VICTORY_START_HIGH = '1'
    $overrides.VICTORY_LOD_SCALE = '0.85'
    $overrides.VICTORY_SMALL_CULL = '1.35'
    $overrides.VICTORY_WINDOWS_BAR_MB = '3072'
    $overrides.VICTORY_CARD_BUFFERS_MB = '3072'
    $overrides.VICTORY_WINDOW_KB = '1024'
    $overrides.VICTORY_WINDOW_TAILS = '1'
    $overrides.VICTORY_WINDOW_BUDGET_MB = '2048'
}
if ($Fork060) {
    $overrides.VICTORY_TILE_HEAP_MB = '4096'
}
if ($MemProbe) {
    $overrides.VICTORY_INPLACE_PROBE = '1'
}
if ($Borderless) {
    $overrides.VICTORY_BORDERLESS = '1'
}
if ($InPlace) {
    $overrides.VICTORY_INPLACE = '1'
}
if ($Prepare) {
    $overrides.VICTORY_GAME_DIR = Split-Path -Parent $GameExe
}

$measurementLog = $null
if ($Measure -and -not $Prepare) {
    $measurementFolder = Join-Path $workspace 'work\ReVIctory-measurements'
    $measurementName = 'play-{0}-{1}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $PID
    $measurementLog = Join-Path $measurementFolder $measurementName
    $overrides.VICTORY_LOG_FILE = $measurementLog
    $overrides.VICTORY_STATS_LOG = '1'
    $overrides.VICTORY_PANEL_LOG = '1'
    if ($Next -or $isCustomFork) {
        $overrides.VICTORY_PANEL_HITCH_MS = '25'
    }
    $overrides.VICTORY_LOG = @(
        'warn'
        'victory::stats=info'
        'victory_gpu::perf=info'
        'victory_gpu::host::present=info'
        'victory_gpu::host::prep=info'
        'victory_gpu::host::upq=info'
        'victory_gpu::inplace=info'
        'victory_gpu::live=info'
        'victory_gpu::overlay::ui=info'
        'victory_gpu::vram=info'
        'victory_recomp=info'
    ) -join ','
    if ($isCustomFork) {
        $overrides.VICTORY_LOG += ',victory_gpu::cores=info,victory_gpu::host::refresh=info,victory_gpu::list::thin=info,victory_hle::title_settings=info,victory_hle::title_cheats=info'
    }
    if ($Fork060) {
        $overrides.VICTORY_LOG += ',victory_loader::memory_budget=info'
    }
}

if ($Preview) {
    [pscustomobject]@{
        Game         = $GameExe
        Launcher     = $Victory
        PlayScript   = (Get-Item -LiteralPath $playScript).FullName
        Upscaler     = "FSR 4 $Upscale"
        Output       = $overrides.VICTORY_OUTPUT
        FrameCap     = $FrameCap
        Borderless   = [bool]$Borderless
        FrameGen     = 'Off'
        RayTracing   = 'Off'
        Prepare      = [bool]$Prepare
        MeasureLog   = $measurementLog
        Cpu          = "9950X3D2: $($workers.Translate) command translators, $($workers.Copy) copy helpers, both CCDs available"
        Overrides    = $overrides
    }
    return
}

if (Get-Process -Name victory,victory-measured -ErrorAction SilentlyContinue) {
    $gameOrWarm = Get-CimInstance -ClassName Win32_Process -Filter "Name = 'victory.exe' OR Name = 'victory-measured.exe'" |
        Where-Object { $_.CommandLine -match '(?i)\s(?:run|shaders|warm|warm-worker)(?:\s|$)' }
    if ($gameOrWarm) {
        throw 'Close the running game or let the cache warm-up finish before starting this profile.'
    }
}

$launch = @{
    Victory = $Victory
    Exe     = $GameExe
    Console = 'series-x'
    Fsr4K   = $Upscale
    More    = $overrides
}
if ($isCustomFork) { $launch.NoPcQuality = $true }
if ($Prepare) {
    & $playScript @launch -Shaders
    if ($LASTEXITCODE -ne 0) { throw "Shader translation exited with code $LASTEXITCODE." }
    & $playScript @launch -Warm
    if ($LASTEXITCODE -ne 0) { throw "Pipeline warm-up exited with code $LASTEXITCODE." }
} elseif ($measurementLog) {
    New-Item -Path $measurementFolder -ItemType Directory -Force | Out-Null
    $session = [ordered]@{
        Started           = Get-Date -Format o
        Executable        = $Victory
        ExecutableSha256  = (Get-FileHash -LiteralPath $Victory -Algorithm SHA256).Hash
        FrameRateGoal     = $FrameCap
        FrameCap          = $FrameCap
        Upscaler          = "FSR 4 $Upscale"
        ConsoleProfile    = $launch.Console
        Settings          = $overrides
    }
    $session | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath ([IO.Path]::ChangeExtension($measurementLog, 'json')) -Encoding utf8
    Write-Host "Measurement log: $measurementLog"
    Write-Host 'Press F4 when you see an artifact or feel a hitch to mark the log.'
    & $playScript @launch
} else {
    & $playScript @launch -Log
}
