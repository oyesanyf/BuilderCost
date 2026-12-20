<#
.SYNOPSIS
    Builds a self-contained Windows MSI installer (BuilderCostStudio-<Version>-x64.msi)
    using WiX Toolset v5.

.DESCRIPTION
    Packages the complete BuilderCost Studio stack into a single EmbedCab MSI:
      - Python FastAPI backend source + requirements.txt + .env.example
      - Node.js Express 5 Web UI + pre-bundled frontend/node_modules + custom icons
      - Lean 4 formal validator source + pre-compiled standalone buildercost_validator.exe
      - Cross-platform & Windows auto-provisioning launchers (start.py, start.ps1, Launch-BuilderCost.cmd)
      - Extensive offline documentation (README.md, SECURITY.md, docs/*.md)
      - Start Menu & Desktop shortcuts with Add/Remove Programs icon and MajorUpgrade support

.EXAMPLE
    .\installer\build-msi.ps1
    .\installer\build-msi.ps1 -Version 1.0.0 -OutputDir dist\msi
#>
param(
    [string]$Version = '1.0.0',
    [string]$OutputDir = 'dist\msi',
    [switch]$SkipLeanBuild,
    [switch]$SkipNpmInstall
)

$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$StageDir = Join-Path $RepoRoot 'dist\msi-stage'
$OutFullDir = if ([System.IO.Path]::IsPathRooted($OutputDir)) { $OutputDir } else { Join-Path $RepoRoot $OutputDir }
$WxsPath = Join-Path $PSScriptRoot 'Product.wxs'
$MsiFileName = "BuilderCostStudio-$Version-x64.msi"
$MsiPath = Join-Path $OutFullDir $MsiFileName
$ShaPath = "$MsiPath.sha256"

function Resolve-WixExe {
    $cmd = Get-Command wix -ErrorAction SilentlyContinue
    if ($cmd -and (Test-Path $cmd.Source)) {
        return $cmd.Source
    }
    $dotnetTool = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
    if (Test-Path $dotnetTool) {
        return $dotnetTool
    }
    throw "WiX Toolset v5 ('wix.exe') not found. Install via: dotnet tool install --global wix --version 5.0.2"
}

function Copy-TreeClean {
    param(
        [string]$Source,
        [string]$Destination,
        [string[]]$ExcludeDirs = @('__pycache__', '.pytest_cache', '.venv', '.git', '.lake', 'data'),
        [string[]]$ExcludePatterns = @('*.pyc', '*.pyo', '*.db', '*.db-wal', '*.db-shm', '.env', '*.log')
    )
    if (-not (Test-Path $Source)) {
        throw "Required source directory missing: $Source"
    }
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    $srcRoot = (Resolve-Path $Source).Path.TrimEnd('\')
    $files = Get-ChildItem -Path $srcRoot -Recurse -File -Force
    foreach ($file in $files) {
        $rel = $file.FullName.Substring($srcRoot.Length + 1)
        $parts = $rel.Split('\')
        $skip = $false
        foreach ($part in $parts[0..([Math]::Max(0, $parts.Length - 2))]) {
            if ($ExcludeDirs -contains $part) {
                $skip = $true
                break
            }
        }
        if ($skip) { continue }
        foreach ($pat in $ExcludePatterns) {
            if ($file.Name -like $pat) {
                $skip = $true
                break
            }
        }
        if ($skip) { continue }

        $destFile = Join-Path $Destination $rel
        $destParent = Split-Path -Path $destFile -Parent
        if (-not (Test-Path $destParent)) {
            New-Item -ItemType Directory -Path $destParent -Force | Out-Null
        }
        Copy-Item -Path $file.FullName -Destination $destFile -Force
    }
}

Write-Host "[MSI] Building BuilderCost Studio v$Version MSI installer..." -ForegroundColor Cyan

# 1. Verify WiX Toolset v5
$WixExe = Resolve-WixExe
$wixVer = (& $WixExe --version) -join ''
Write-Host "[MSI] Using WiX Toolset: $WixExe ($wixVer)" -ForegroundColor Green

# 2. Ensure Lean 4 validator binary is built
$LeanBin = Join-Path $RepoRoot 'lean_validator\.lake\build\bin\buildercost_validator.exe'
if (-not (Test-Path $LeanBin)) {
    if ($SkipLeanBuild) {
        throw "Lean 4 validator binary not found at $LeanBin and -SkipLeanBuild was specified."
    }
    $elanBin = Join-Path $env:USERPROFILE '.elan\bin'
    if (Test-Path $elanBin) {
        $env:PATH = "$elanBin;$env:PATH"
    }
    Write-Host '[MSI] Compiling Lean 4 formal validator (lake build)...' -ForegroundColor Yellow
    Push-Location (Join-Path $RepoRoot 'lean_validator')
    try {
        & lake build
        if ($LASTEXITCODE -ne 0) {
            throw "lake build failed with exit code $LASTEXITCODE"
        }
    }
    finally {
        Pop-Location
    }
}
if (-not (Test-Path $LeanBin)) {
    throw "Expected compiled Lean 4 binary at $LeanBin"
}
Write-Host ("[MSI] Lean 4 binary ready: {0:N2} MB" -f ((Get-Item $LeanBin).Length / 1MB)) -ForegroundColor Green

# 3. Ensure frontend/node_modules is present
$ExpressDir = Join-Path $RepoRoot 'frontend\node_modules\express'
if (-not (Test-Path $ExpressDir)) {
    if ($SkipNpmInstall) {
        throw "frontend\node_modules missing and -SkipNpmInstall was specified."
    }
    Write-Host '[MSI] Installing production Node.js dependencies (npm.cmd ci --omit=dev --ignore-scripts)...' -ForegroundColor Yellow
    Push-Location (Join-Path $RepoRoot 'frontend')
    try {
        & npm.cmd ci --omit=dev --ignore-scripts
        if ($LASTEXITCODE -ne 0) {
            throw "npm.cmd ci failed with exit code $LASTEXITCODE"
        }
    }
    finally {
        Pop-Location
    }
}

# 4. Prepare clean staging directory
if (Test-Path $StageDir) {
    Remove-Item -Path $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null
New-Item -ItemType Directory -Path $OutFullDir -Force | Out-Null

Write-Host "[MSI] Staging self-contained application payload in $StageDir ..." -ForegroundColor Cyan

# Top-level launchers & docs
foreach ($topFile in @('start.py', 'start.ps1', 'README.md', 'SECURITY.md')) {
    Copy-Item -Path (Join-Path $RepoRoot $topFile) -Destination (Join-Path $StageDir $topFile) -Force
}
Copy-Item -Path (Join-Path $PSScriptRoot 'Launch-BuilderCost.cmd') -Destination (Join-Path $StageDir 'Launch-BuilderCost.cmd') -Force

# Extensive docs/
Copy-TreeClean -Source (Join-Path $RepoRoot 'docs') -Destination (Join-Path $StageDir 'docs')

# Backend (clean source, requirements, .env.example — NO .venv, NO .env, NO *.db)
New-Item -ItemType Directory -Path (Join-Path $StageDir 'backend') -Force | Out-Null
foreach ($bf in @('requirements.txt', '.env.example')) {
    $srcBf = Join-Path $RepoRoot "backend\$bf"
    if (Test-Path $srcBf) {
        Copy-Item -Path $srcBf -Destination (Join-Path $StageDir "backend\$bf") -Force
    }
}
Copy-TreeClean -Source (Join-Path $RepoRoot 'backend\app') -Destination (Join-Path $StageDir 'backend\app')

# Frontend (server.js, manifests, public assets, and relocatable production node_modules)
New-Item -ItemType Directory -Path (Join-Path $StageDir 'frontend') -Force | Out-Null
foreach ($ff in @('server.js', 'package.json', 'package-lock.json')) {
    $srcFf = Join-Path $RepoRoot "frontend\$ff"
    if (Test-Path $srcFf) {
        Copy-Item -Path $srcFf -Destination (Join-Path $StageDir "frontend\$ff") -Force
    }
}
Copy-TreeClean -Source (Join-Path $RepoRoot 'frontend\public') -Destination (Join-Path $StageDir 'frontend\public')
Copy-TreeClean -Source (Join-Path $RepoRoot 'frontend\node_modules') -Destination (Join-Path $StageDir 'frontend\node_modules') -ExcludeDirs @('.bin', '.cache', '__pycache__') -ExcludePatterns @('*.map', '*.ts')

# Lean 4 source + prebuilt standalone Windows validator binary
New-Item -ItemType Directory -Path (Join-Path $StageDir 'lean_validator\.lake\build\bin') -Force | Out-Null
foreach ($lf in @('lean-toolchain', 'lakefile.toml', 'lake-manifest.json', 'Main.lean')) {
    $srcLf = Join-Path $RepoRoot "lean_validator\$lf"
    if (Test-Path $srcLf) {
        Copy-Item -Path $srcLf -Destination (Join-Path $StageDir "lean_validator\$lf") -Force
    }
}
Copy-TreeClean -Source (Join-Path $RepoRoot 'lean_validator\BuilderCost') -Destination (Join-Path $StageDir 'lean_validator\BuilderCost')
Copy-Item -Path $LeanBin -Destination (Join-Path $StageDir 'lean_validator\.lake\build\bin\buildercost_validator.exe') -Force

# Sanity check: ensure zero secrets, .env, or .db files entered the staging tree
$forbidden = Get-ChildItem -Path $StageDir -Recurse -File -Force | Where-Object {
    $_.Name -eq '.env' -or $_.Name -like '*.db' -or $_.Name -like '*.db-wal' -or $_.Name -like '*.db-shm'
}
if ($forbidden) {
    $list = ($forbidden | ForEach-Object { $_.FullName }) -join ', '
    throw "Refusing to package forbidden runtime/secret files in MSI: $list"
}

$stagedFiles = Get-ChildItem -Path $StageDir -Recurse -File
$stagedMB = ($stagedFiles | Measure-Object -Property Length -Sum).Sum / 1MB
Write-Host ("[MSI] Staged {0} files ({1:N2} MB uncompressed). Compiling MSI with WiX v5..." -f $stagedFiles.Count, $stagedMB) -ForegroundColor Cyan

# 5. Compile & link MSI with WiX Toolset v5
& $WixExe build `
    -arch x64 `
    -d "ProductVersion=$Version" `
    -b "StageDir=$StageDir" `
    -o $MsiPath `
    $WxsPath

if ($LASTEXITCODE -ne 0 -or -not (Test-Path $MsiPath)) {
    throw "WiX build failed with exit code $LASTEXITCODE"
}

# Remove generated .wixpdb sidecar from output directory if desired, keeping clean MSI + sha256
$wixPdb = [System.IO.Path]::ChangeExtension($MsiPath, '.wixpdb')
if (Test-Path $wixPdb) {
    Remove-Item -Path $wixPdb -Force -ErrorAction SilentlyContinue
}

# 6. Compute SHA-256 checksum
$hash = (Get-FileHash -Path $MsiPath -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $MsiFileName" | Set-Content -Path $ShaPath -Encoding ASCII

$msiSizeMB = (Get-Item $MsiPath).Length / 1MB
Write-Host ''
Write-Host '============================================================' -ForegroundColor Green
Write-Host " MSI Build Complete: $MsiPath" -ForegroundColor Green
Write-Host (" Size   : {0:N2} MB (single-file EmbedCab)" -f $msiSizeMB) -ForegroundColor White
Write-Host " SHA256 : $hash" -ForegroundColor White
Write-Host '============================================================' -ForegroundColor Green
