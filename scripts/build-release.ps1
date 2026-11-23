# Builds Music Finder at the version in Cargo.toml.
#   powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1                          -> dist\MusicFinder.exe + dist\MusicFinder-Setup-<version>.exe
#   powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -ExeOnly                 -> dist\MusicFinder.exe only
#   powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -InstallerDir installer  -> installer goes to installer\
# Needs Rust (cargo); the installer also needs Inno Setup 6 or 7 (winget install JRSoftware.InnoSetup).
param(
    [string]$InstallerDir = 'dist',
    [switch]$ExeOnly
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Building Music Finder $version" -ForegroundColor Cyan

# A running copy locks the exe; close it first (dist copy and the cargo target copy).
Get-Process MusicFinder, music-finder -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$exePath = Join-Path $root 'dist\MusicFinder.exe'
New-Item -ItemType Directory -Force (Join-Path $root 'dist') | Out-Null
Copy-Item (Join-Path $root 'target\release\music-finder.exe') $exePath -Force
Write-Host "Built $exePath" -ForegroundColor Green

if (-not $ExeOnly) {
    # Find Inno Setup (6 or 7) wherever it was installed, via its uninstall entry, then the usual folders.
    $uninstall = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
                 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
                 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
    $fromRegistry = Get-ItemProperty $uninstall -ErrorAction SilentlyContinue |
        Where-Object { $_.DisplayName -like 'Inno Setup*' -and $_.InstallLocation } |
        Sort-Object DisplayName -Descending | ForEach-Object { Join-Path $_.InstallLocation 'ISCC.exe' }
    $iscc = @($fromRegistry) + @('7', '6' | ForEach-Object {
            "$env:LOCALAPPDATA\Programs\Inno Setup $_\ISCC.exe", "$env:ProgramFiles\Inno Setup $_\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup $_\ISCC.exe" }) |
        Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $iscc) { throw "Inno Setup not found. Install it with: winget install JRSoftware.InnoSetup" }

    $outDir = [IO.Path]::GetFullPath((Join-Path $root $InstallerDir))
    New-Item -ItemType Directory -Force $outDir | Out-Null
    Write-Host "Making the installer with $iscc"
    & $iscc /Q "/DAppVersion=$version" "/O$outDir" installer\MusicFinder.iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    Write-Host "Built $(Join-Path $outDir "MusicFinder-Setup-$version.exe")" -ForegroundColor Green
}
