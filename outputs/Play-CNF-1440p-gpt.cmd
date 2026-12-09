@echo off
setlocal
set "bundle=%~dp0CNF-RX9070XT-gpt"
if not exist "%bundle%\larp-gpt.exe" set "bundle=C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\outputs\CNF-RX9070XT-gpt"
set "LARP_GAME_DIR=C:\Users\user\Downloads\GTA.6.Recomp-InsaneRamZes\Game"
set "LARP_DATA_DIR=C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\work\CNF-data-gpt"
set "LARP_CACHE_DIR=D:\CNF-cache-gpt"
set "LARP_FSR_PATH=%bundle%\fidelityfx"
set "LARP_RESOLUTION=2560x1440"
set "LARP_FRAME_RATE=45"
set "LARP_UPSCALER=fsr"
set "LARP_UPSCALER_SCALE=quality"
set "LARP_FRAME_GENERATION=0"
set "LARP_TEXTURE_DETAIL=full"
set "LARP_CORES=fast"
set "LARP_PIPELINE_WORKERS=16"
set "LARP_PIPELINES_ON_DEMAND=1"
set "LARP_LOG=info"
if /i "%~1"=="--check" goto check
if not exist "%LARP_DATA_DIR%\logs" mkdir "%LARP_DATA_DIR%\logs" || exit /b 1
for /f %%T in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss-fff"') do set "stamp=%%T"
echo Running at 1440p with a 45 FPS target. Alt+Enter toggles fullscreen.
echo Log: "%LARP_DATA_DIR%\logs\play-%stamp%-gpt.log"
"%bundle%\larp-gpt.exe" run "%LARP_GAME_DIR%\game_scarlett_master.exe" --execute >"%LARP_DATA_DIR%\logs\play-%stamp%-gpt.log" 2>&1
set "result=%errorlevel%"
if not "%result%"=="0" (
  echo Game exited with code %result%. See the log above.
  pause
)
exit /b %result%
:check
"%bundle%\larp-gpt.exe" run "%LARP_GAME_DIR%\game_scarlett_master.exe"
exit /b %errorlevel%
