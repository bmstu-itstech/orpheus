# Orpheus — one command for people who don't know Rust (BLD-03):
#   bootstrap (check prerequisites) -> build -> run.
#
# Usage: .\scripts\build.ps1 [-Release] [-SkipBootstrap] [-NoRun] [-- app args]
#   -Release        optimised build
#   -SkipBootstrap  build even if prerequisites are reported missing
#                   (also: $env:ORPHEUS_SKIP_BOOTSTRAP = "1")
#   -NoRun          only build
param(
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
(текущий pre-alpha код ещё не линкуется с Qt/libmpv/PDFium /
 the current pre-alpha code does not link Qt/libmpv/PDFium yet)
'@ -ForegroundColor Yellow
        exit 1
    }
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
