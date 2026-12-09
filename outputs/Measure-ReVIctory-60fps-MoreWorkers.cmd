@echo off
call "%~dp0Measure-ReVIctory-60fps.cmd" -CpuWorkers LauncherAuto %*
exit /b %errorlevel%
