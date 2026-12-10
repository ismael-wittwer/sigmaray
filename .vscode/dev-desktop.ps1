# Builds and launches the Sigmaray desktop UI.
# Visual Studio 18 is present on this machine, but it has no desktop CRT
# libraries (lib\x64\msvcrt.lib). Rust otherwise picks that newest install
# and the link fails with LNK1104. Use the newest Visual Studio that actually
# includes the MSVC desktop toolset, then start Tauri.
$ErrorActionPreference = "Stop"

$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) {
    Write-Error "vswhere.exe was not found. Install Visual Studio with the Desktop development with C++ workload."
    exit 1
}

$install = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $install) {
    Write-Error "No Visual Studio installation includes the MSVC desktop toolset (VC.Tools.x86.x64)."
    exit 1
}

$launcher = Join-Path $install "Common7\Tools\Launch-VsDevShell.ps1"
if (-not (Test-Path $launcher)) {
    Write-Error "Launch-VsDevShell.ps1 was not found under $install."
    exit 1
}

Write-Host "Using MSVC from $install"
& $launcher -Arch amd64 -HostArch amd64 -SkipAutomaticLocation

Set-Location (Join-Path $PSScriptRoot "..\apps\desktop")
npm run tauri dev
exit $LASTEXITCODE
