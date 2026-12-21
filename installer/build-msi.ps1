<#
.SYNOPSIS
    Builds, ICE-validates, manifests, and Authenticode-signs the self-contained
    Windows MSI installer (BuilderCostStudio-<Version>-x64.msi) via WiX Toolset v5.

.DESCRIPTION
    Delegates to installer/build_msi.py so both PowerShell and Python invocations
    share the exact same explicit per-file WiX generator, security/parity gates,
    WiX ICE validation (zero errors), and Authenticode SHA-256 + RFC 3161 signing.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\installer\build-msi.ps1
    powershell -ExecutionPolicy Bypass -File .\installer\build-msi.ps1 -Version 1.2.1 -OutputDir dist\msi
#>
param(
    [string]$Version = '1.2.1',
    [string]$OutputDir = 'dist\msi',
    [string]$CopyArtifactDir = '',
    [string]$SignThumbprint = '',
    [string]$SignPfx = '',
    [string]$SignPfxPassword = '',
    [string]$SignSubject = '',
    [switch]$SkipLeanBuild,
    [switch]$SkipNpmInstall,
    [switch]$AllowUnsigned,
    [switch]$SkipIceValidation
)

$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$BuildScript = Join-Path $PSScriptRoot 'build_msi.py'
$VenvPython = Join-Path $RepoRoot 'backend\.venv\Scripts\python.exe'

$PythonExe = $null
$PythonPrefixArgs = @()

function Test-WorkingPython {
    param(
        [string]$Executable,
        [string[]]$PrefixArgs = @()
    )
    if (-not $Executable -or -not (Test-Path $Executable)) {
        return $false
    }
    try {
        & $Executable @PrefixArgs -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" 2>$null | Out-Null
        return ($LASTEXITCODE -eq 0)
    }
    catch {
        return $false
    }
}

if (Test-WorkingPython -Executable $VenvPython) {
    $PythonExe = $VenvPython
}
else {
    $pyCmd = Get-Command python -ErrorAction SilentlyContinue
    if ($pyCmd -and (Test-WorkingPython -Executable $pyCmd.Source)) {
        $PythonExe = $pyCmd.Source
    }
    else {
        $pyLauncher = Get-Command py -ErrorAction SilentlyContinue
        if ($pyLauncher -and (Test-WorkingPython -Executable $pyLauncher.Source -PrefixArgs @('-3'))) {
            $PythonExe = $pyLauncher.Source
            $PythonPrefixArgs = @('-3')
        }
    }
}

if (-not $PythonExe) {
    throw 'Working Python 3.10+ executable not found on PATH, via py -3, or in backend\.venv\Scripts\python.exe.'
}

$pyArgs = @()
$pyArgs += $PythonPrefixArgs
$pyArgs += @(
    $BuildScript,
    '--version', $Version,
    '--output-dir', $OutputDir
)
if ($CopyArtifactDir) { $pyArgs += @('--copy-artifact-dir', $CopyArtifactDir) }
if ($SignThumbprint) { $pyArgs += @('--sign-thumbprint', $SignThumbprint) }
if ($SignPfx) { $pyArgs += @('--sign-pfx', $SignPfx) }
if ($SignPfxPassword) { $pyArgs += @('--sign-pfx-password', $SignPfxPassword) }
if ($SignSubject) { $pyArgs += @('--sign-subject', $SignSubject) }
if ($SkipLeanBuild) { $pyArgs += '--skip-lean-build' }
if ($SkipNpmInstall) { $pyArgs += '--skip-npm-install' }
if ($AllowUnsigned) { $pyArgs += '--allow-unsigned' }
if ($SkipIceValidation) { $pyArgs += '--skip-ice-validation' }

& $PythonExe @pyArgs
if ($LASTEXITCODE -ne 0) {
    throw "MSI build failed with exit code $LASTEXITCODE"
}
