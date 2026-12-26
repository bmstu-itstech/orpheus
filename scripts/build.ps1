# Orpheus — one-command build, install, or portable build (Windows PowerShell):
#
# Usage: .\scripts\build.ps1 [OPTIONS] [-- app args]
#   -Install        build release and install into the system (Start Menu / Inno Setup)
#   -Portable       build a single self-contained portable .exe in dist\
#   -Release        optimised build (for run / -NoRun)
#   -SkipBootstrap  build even if prerequisites are reported missing
#                   (also: $env:ORPHEUS_SKIP_BOOTSTRAP = "1")
#   -NoRun          only build (do not launch)
param(
    [switch]$Install,
    [switch]$Portable,
    [switch]$Release,
    [switch]$SkipBootstrap,
    [switch]$NoRun,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$AppArgs
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if ($env:ORPHEUS_SKIP_BOOTSTRAP -eq '1') { $SkipBootstrap = $true }
$cargoArgs = @()
if ($Release) { $cargoArgs += '--release' }
if ($AppArgs -and $AppArgs[0] -eq '--') { $AppArgs = $AppArgs[1..($AppArgs.Length - 1)] }

if (-not $SkipBootstrap) {
    & (Join-Path $PSScriptRoot 'bootstrap.ps1')
    if ($LASTEXITCODE -ne 0) {
        Write-Host @'

Не все зависимости установлены (см. «What to do» выше).
Some prerequisites are missing (see "What to do" above).

Исправьте их или попробуйте собрать всё равно / Fix them, or try building anyway:
    .\scripts\build.ps1 -SkipBootstrap
(Qt 6 обязателен для интерфейса; FFmpeg и Poppler нужны во время работы для видео и PDF)
'@ -ForegroundColor Yellow
        exit 1
    }
}

if ($Install) {
    & cargo xtask install
    exit $LASTEXITCODE
}

if ($Portable) {
    & cargo xtask portable
    exit $LASTEXITCODE
}

& cargo xtask build @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (-not $NoRun) {
    if ($AppArgs -and $AppArgs.Length -gt 0) {
        & cargo xtask run @cargoArgs -- @AppArgs
    } else {
        & cargo xtask run @cargoArgs
    }
    exit $LASTEXITCODE
}
