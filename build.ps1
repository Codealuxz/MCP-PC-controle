# Compile pc-control-mcp avec le MinGW-w64 portable sur le PATH.
# Usage : .\build.ps1   (build release)   |   .\build.ps1 debug
param([string]$mode = "release")

$ErrorActionPreference = "Stop"
$mingw = "C:\Users\codea\mingw64\bin"
if (-not (Test-Path "$mingw\as.exe")) {
    Write-Error "MinGW introuvable dans $mingw — relance l'installation du toolchain."
    exit 1
}
$env:PATH = "$mingw;$env:PATH"
Set-Location $PSScriptRoot

if ($mode -eq "debug") { cargo build } else { cargo build --release }

$dir = if ($mode -eq "debug") { "debug" } else { "release" }
Write-Host ""
Write-Host "Binaire : $PSScriptRoot\target\$dir\pc-control-mcp.exe"
