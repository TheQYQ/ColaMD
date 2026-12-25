<#
.SYNOPSIS
    Builds the shipped Noto Sans SC subsets and audits the character coverage.

.DESCRIPTION
    Runs the whole font pipeline:

      1. (optional) regenerate assets/fonts/gb2312-subset.txt from the
         platform's `gb2312` codec;
      2. subset both upstream Noto Sans SC weights down to that character set
         and rewrite their name table;
      3. audit every character the repository draws against the character set.

    The generated subsets are committed, so a normal build never needs Python.
    This script is only needed when the character set changes.

    fontTools is not a project dependency: it is installed into a scratch
    directory so the machine's Python environment stays untouched.

.EXAMPLE
    pwsh -File scripts/fonts/Subset-Fonts.ps1

.EXAMPLE
    pwsh -File scripts/fonts/Subset-Fonts.ps1 -RegenerateCharset
#>
param(
    [switch]$RegenerateCharset,

    [string]$Python = 'python'
)

$ErrorActionPreference = 'Stop'

$scriptRoot = $PSScriptRoot
$repoRoot = (Resolve-Path (Join-Path $scriptRoot '..\..')).Path

function Get-Python {
    $command = Get-Command $Python -ErrorAction SilentlyContinue
    if (-not $command) { throw "python not found (looked for '$Python')" }
    return $command.Source
}

$pythonExe = Get-Python

# fontTools lives in a scratch directory: nothing is installed into the
# machine's Python environment.
$scratch = Join-Path $env:TEMP 'sodamd-fonttools'
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
$env:PYTHONPATH = $scratch

$hasFontTools = & $pythonExe -c 'import fontTools' 2>$null
if ($LASTEXITCODE -ne 0) {
    Write-Host 'installing fontTools into a scratch directory...'
    # `no_proxy` keeps pip from picking up a proxy the machine cannot reach.
    $env:no_proxy = '*'
    $env:NO_PROXY = '*'
    & $pythonExe -m pip install --disable-pip-version-check --no-warn-script-location `
        --target $scratch --retries 2 fonttools
    if ($LASTEXITCODE -ne 0) { throw 'failed to install fontTools' }
}

if ($RegenerateCharset) {
    Write-Host '== regenerating the character set =='
    & $pythonExe (Join-Path $scriptRoot 'gb2312-charset.py')
    if ($LASTEXITCODE -ne 0) { throw 'gb2312-charset.py failed' }
}

Write-Host '== building the subsets =='
& $pythonExe (Join-Path $scriptRoot 'subset-fonts.py')
if ($LASTEXITCODE -ne 0) { throw 'subset-fonts.py failed' }

Write-Host ''
Write-Host '== auditing coverage =='
# Run the checker with the PowerShell that is actually installed: Windows
# PowerShell 5.1 ships with the system, PowerShell 7 does not.
$psExe = if ($PSVersionTable.PSEdition -eq 'Core') { 'pwsh' } else { 'powershell.exe' }
$psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $scriptRoot 'Check-Coverage.ps1'))
& $psExe @psArgs
if ($LASTEXITCODE -ne 0) { throw 'Check-Coverage.ps1 failed' }
