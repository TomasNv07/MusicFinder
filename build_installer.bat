@echo off
rem Builds Music Finder and puts the installer, installer\MusicFinder-Setup-<version>.exe, in the installer folder.
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "tools\build-release.ps1" -InstallerDir installer
if errorlevel 1 (echo. & echo Build failed.)
echo.
pause
