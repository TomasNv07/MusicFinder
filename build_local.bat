@echo off
rem Builds dist\MusicFinder.exe at the version in Cargo.toml.
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "tools\build-release.ps1" -ExeOnly
if errorlevel 1 (echo. & echo Build failed.)
echo.
pause
