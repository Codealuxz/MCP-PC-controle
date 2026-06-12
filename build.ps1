# Compile pc-control-mcp. Detecte automatiquement le toolchain :
#   - MinGW-w64 portable present dans %USERPROFILE%\mingw64 -> toolchain GNU
#   - sinon -> toolchain MSVC (Build Tools requis)
# Usage : .\build.ps1   (build release)   |   .\build.ps1 debug
param([string]$mode = "release")

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$mingw = Join-Path $env:USERPROFILE "mingw64\bin"
if (Test-Path "$mingw\gcc.exe") {
    $env:PATH = "$mingw;$env:PATH"
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "$mingw\gcc.exe"
    $env:RUSTFLAGS = "-Cdlltool=$mingw\dlltool.exe"
    $toolchain = "stable-x86_64-pc-windows-gnu"
    Write-Host "Toolchain : GNU (MinGW : $mingw)"
} else {
    $toolchain = "stable-x86_64-pc-windows-msvc"
    Write-Host "Toolchain : MSVC"
}

# cargo ecrit sa progression sur stderr : ne pas la traiter comme une erreur.
$ErrorActionPreference = "Continue"
if ($mode -eq "debug") { cargo +$toolchain build } else { cargo +$toolchain build --release }
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$ErrorActionPreference = "Stop"

$dir = if ($mode -eq "debug") { "debug" } else { "release" }
Write-Host ""
Write-Host "Binaire : $PSScriptRoot\target\$dir\pc-control-mcp.exe"
