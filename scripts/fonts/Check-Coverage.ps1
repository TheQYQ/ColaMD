<#
.SYNOPSIS
    Audits the repository's own text against the shipped fonts.

.DESCRIPTION
    Every non-ASCII character the application can draw has to exist in one of
    the embedded fonts, otherwise it renders as a missing-glyph box. This
    script runs scripts/fonts/check-coverage.py, which reads the character maps
    of the shipped fonts and reports the characters that are not covered.

    Exits with 1 when a character is missing, so it can gate a release.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/fonts/Check-Coverage.ps1
#>
param(
    [string]$Python = 'python'
)

$ErrorActionPreference = 'Stop'

$scriptRoot = $PSScriptRoot
$repoRoot = (Resolve-Path (Join-Path $scriptRoot '..\..')).Path

$command = Get-Command $Python -ErrorAction SilentlyContinue
if (-not $command) { throw "python not found (looked for '$Python')" }

# fontTools is not a project dependency: it lives in a scratch directory so the
# machine's Python environment stays untouched.
$scratch = Join-Path $env:TEMP 'sodamd-fonttools'
if (Test-Path $scratch) { $env:PYTHONPATH = $scratch }

& $command.Source (Join-Path $scriptRoot 'check-coverage.py')
exit $LASTEXITCODE
