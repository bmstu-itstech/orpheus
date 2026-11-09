# Orpheus — check build prerequisites (BLD-01/BLD-03). Thin wrapper over `cargo xtask bootstrap`.
# Usage: .\scripts\bootstrap.ps1 [--yes] [--strict]
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoHome = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path (Join-Path $cargoHome 'cargo.exe')) {
        $env:Path = "$cargoHome;$env:Path"
    } else {
        Write-Host @'
Rust (cargo) не найден / Rust (cargo) was not found.

Установите Rust через rustup / Install Rust with rustup:
    https://rustup.rs
    winget install Rustlang.Rustup

Также нужны Visual Studio Build Tools (C++) / Visual Studio Build Tools (C++) are also required:
    winget install Microsoft.VisualStudio.2022.BuildTools

Затем откройте новый терминал и повторите / Then open a new terminal and re-run:
    .\scripts\bootstrap.ps1
'@ -ForegroundColor Yellow
        exit 1
    }
}

& cargo xtask bootstrap @args
exit $LASTEXITCODE
