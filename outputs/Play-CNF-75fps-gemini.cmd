@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\Users\user\Documents\Codex\2026-12-04\https-github-com-reterrydavis-revictory-releases\outputs\Start-CNF-RX9070XT-gemini.ps1" -Fps 75 -FrameGen off -Resolution 2560x1440 -UpscalerMode Balanced -GraphicsPreset Consistent60 %*
if errorlevel 1 pause
