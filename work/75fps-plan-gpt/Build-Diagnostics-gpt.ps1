param([ValidateSet('BaselineTests','Tests','Check','Build')][string]$Step='Tests')
$ErrorActionPreference='Stop'
$ws='C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases'
$repo=Join-Path $ws 'work\CNF-Larp-diag-gpt'
$env:RUSTUP_HOME=Join-Path $ws 'work\revictory-rust\rustup'
$env:CARGO_HOME=Join-Path $ws 'work\revictory-rust\cargo'
$llvm=Join-Path $ws 'work\revictory-rust\llvm-mingw-20261202-ucrt-x86_64\bin'
$env:PATH="$llvm;$ws\work\revictory-rust\rustup\toolchains\1.98.1-x86_64-pc-windows-gnullvm\bin;$env:PATH"
$env:CC='clang'; $env:CXX='clang++'; $env:AR='llvm-ar'
$env:DXC=Join-Path $ws 'work\CNF-sdk-gpt\microsoft.direct3d.dxc\build\native\bin\x64\dxc.exe'
$env:CARGO_TARGET_DIR=Join-Path $repo 'target'
Set-Location $repo
$log=Join-Path $ws "outputs\75fps-build-gpt\$Step-gpt.log"
switch($Step){
 'BaselineTests' { & cargo test --offline --locked --workspace -j 8 *> $log }
 'Tests' { & cargo test --offline --locked --workspace -j 8 *> $log }
 'Check' { & cargo check --offline --locked --workspace --features diagnostics -j 8 *> $log }
 'Build' { & cargo rustc --offline --locked --release -j 8 -p larp --bin larp -- -C "link-arg=$repo\target\agility-gpt.def" *> $log }
}
$code=$LASTEXITCODE
Get-Content $log -Tail 20
Write-Output "BUILD_STEP=$Step EXIT=$code"
exit $code
