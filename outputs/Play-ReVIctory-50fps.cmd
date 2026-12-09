@echo off
setlocal
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Start-ReVIctory-RX9070XT.ps1" -Fork060 -FrameCap 50 -OutputSize 2560x1440 -Upscale quality -Borderless -MemProbe -Measure %*
set "launchExit=%errorlevel%"
if not "%launchExit%"=="0" pause
exit /b %launchExit%
