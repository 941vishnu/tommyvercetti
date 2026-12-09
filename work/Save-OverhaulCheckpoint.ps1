param(
    [Parameter(Mandatory=$true)][string]$Milestone,
    [Parameter(Mandatory=$true)][string]$Status,
    [string]$Notes = '',
    [string]$NextMilestone = ''
)
$ErrorActionPreference = 'Stop'
$ws = 'C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$srcRoot = "$ws\work\CNF-Larp-gemini"
$baseSrc = 'D:\CNF-build-target-gemini\checkpoints\M0-v18-baseline\src'
$ckptDir = "D:\CNF-build-target-gemini\checkpoints\$Milestone"
New-Item -ItemType Directory -Force -Path "$ckptDir\changed_files" | Out-Null

# Copy every file in crates/ and apps/ whose hash differs from M0-v18-baseline
$changed = @()
Get-ChildItem "$srcRoot\crates","$srcRoot\apps" -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($srcRoot.Length + 1)
    $old = Join-Path $baseSrc $rel
    $isDiff = $true
    if (Test-Path $old) {
        $h1 = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
        $h2 = (Get-FileHash $old -Algorithm SHA256).Hash
        $isDiff = ($h1 -ne $h2)
    }
    if ($isDiff) {
        $changed += $rel
        $dst = Join-Path "$ckptDir\changed_files" $rel
        New-Item -ItemType Directory -Force -Path (Split-Path $dst) | Out-Null
        Copy-Item $_.FullName $dst -Force
    }
}

$buildRsHash = (Get-FileHash "$srcRoot\apps\larp\build.rs" -Algorithm SHA256).Hash
if ($buildRsHash -ne '37706FED0646FFE2CEC1CA3A13FFB2FF387B194967C72843C6C56F99E8A39503') {
    throw "CRITICAL INVARIANT VIOLATION: apps\larp\build.rs hash changed ($buildRsHash)!"
}

$jsonPath = "$ws\work\HYBRID_OVERHAUL_CHECKPOINT.json"
$history = @()
if (Test-Path $jsonPath) {
    $prev = Get-Content $jsonPath -Raw | ConvertFrom-Json
    if ($prev.PSObject.Properties['history']) { $history = @($prev.history) }
}
$entry = [pscustomobject]@{
    timestamp = (Get-Date).ToString('o')
    milestone = $Milestone
    status = $Status
    next_milestone = $NextMilestone
    changed_files_since_v18 = $changed
    changed_count = $changed.Count
    notes = $Notes
}
$history += $entry
$stateObj = [pscustomobject]@{
    updated_at = $entry.timestamp
    current_milestone = $Milestone
    current_status = $Status
    next_milestone = $NextMilestone
    build_rs_sha256_verified = $buildRsHash
    total_changed_files_since_v18 = $changed.Count
    changed_files_since_v18 = $changed
    latest_notes = $Notes
    checkpoint_dir = $ckptDir
    history = $history
}
$stateObj | ConvertTo-Json -Depth 6 | Set-Content -Path $jsonPath -Encoding UTF8
Write-Host "AUTOSAVED [$Milestone = $Status] ($($changed.Count) changed files backed up to $ckptDir)"
