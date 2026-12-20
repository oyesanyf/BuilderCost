param(
    [int]$BackendPort = 8000,
    [int]$FrontendPort = 3000,
    [switch]$StrictPorts,
    [switch]$NoBrowser
)

$ErrorActionPreference = 'Stop'

$RootDir = $PSScriptRoot
$LeanDir = Join-Path $RootDir 'lean_validator'
$LeanExe = Join-Path $LeanDir '.lake\build\bin\buildercost_validator.exe'
$BackendDir = Join-Path $RootDir 'backend'
$VenvDir = Join-Path $BackendDir '.venv'
$PythonExe = Join-Path $VenvDir 'Scripts\python.exe'
$RequirementsTxt = Join-Path $BackendDir 'requirements.txt'
$FrontendDir = Join-Path $RootDir 'frontend'
$ExpressDir = Join-Path $FrontendDir 'node_modules\express'

function Test-PortAvailable {
    param(
        [string]$HostAddress = '127.0.0.1',
        [int]$Port
    )
    if ($Port -le 0 -or $Port -gt 65535) {
        return $false
    }
    $listener = $null
    try {
        $ip = [System.Net.IPAddress]::Parse($HostAddress)
        $listener = New-Object System.Net.Sockets.TcpListener($ip, $Port)
        $listener.ExclusiveAddressUse = $true
        $listener.Start()
        return $true
    }
    catch {
        return $false
    }
    finally {
        if ($null -ne $listener) {
            try { $listener.Stop() } catch {}
        }
    }
}

function Find-AvailablePort {
    param(
        [string]$HostAddress = '127.0.0.1',
        [int]$PreferredPort = 8000,
        [int[]]$Exclude = @(),
        [switch]$Strict,
        [int]$MaxAttempts = 100
    )
    if ($PreferredPort -eq 0) {
        for ($i = 0; $i -lt 20; $i++) {
            $listener = $null
            try {
                $ip = [System.Net.IPAddress]::Parse($HostAddress)
                $listener = New-Object System.Net.Sockets.TcpListener($ip, 0)
                $listener.Start()
                $assigned = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
            }
            finally {
                if ($null -ne $listener) { try { $listener.Stop() } catch {} }
            }
            if ($Exclude -notcontains $assigned) {
                return $assigned
            }
        }
        throw "Could not allocate an ephemeral free port on $HostAddress."
    }

    if (($Exclude -notcontains $PreferredPort) -and (Test-PortAvailable -HostAddress $HostAddress -Port $PreferredPort)) {
        return $PreferredPort
    }

    if ($Strict) {
        throw "Requested port $PreferredPort on $HostAddress is already in use (-StrictPorts enabled)."
    }

    for ($offset = 1; $offset -le $MaxAttempts; $offset++) {
        $cand = $PreferredPort + $offset
        if ($cand -gt 65535) { break }
        if ($Exclude -contains $cand) { continue }
        if (Test-PortAvailable -HostAddress $HostAddress -Port $cand) {
            return $cand
        }
    }

    return Find-AvailablePort -HostAddress $HostAddress -PreferredPort 0 -Exclude $Exclude
}

function Test-OllamaReachable {
    try {
        $resp = Invoke-WebRequest -Uri 'http://127.0.0.1:11434/api/tags' -UseBasicParsing -TimeoutSec 2
        return ($resp.StatusCode -eq 200)
    }
    catch {
        return $false
    }
}

function Find-OllamaExe {
    $cmd = Get-Command ollama -ErrorAction SilentlyContinue
    if ($cmd -and (Test-Path $cmd.Source)) {
        return $cmd.Source
    }
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Ollama\ollama.exe'),
        (Join-Path $env:LOCALAPPDATA 'Ollama\ollama.exe'),
        (Join-Path $env:ProgramFiles 'Ollama\ollama.exe')
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) {
            return $candidate
        }
    }
    return $null
}

function Wait-EndpointReady {
    param(
        [string]$Url,
        [System.Diagnostics.Process]$Process,
        [string]$Label,
        [int]$TimeoutSeconds = 45
    )

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if ($null -ne $Process -and $Process.HasExited) {
            throw "$Label exited prematurely with code $($Process.ExitCode)."
        }
        try {
            $resp = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 2
            if ($resp.StatusCode -eq 200) {
                return
            }
        }
        catch {
            Start-Sleep -Milliseconds 400
        }
    }
    throw "Timed out waiting for $Label at $Url"
}

# ==============================================================================
# Step 1: Python .venv & Dependencies
# ==============================================================================
Write-Host '[BuilderCost] Step 1/5: Checking Python virtual environment...' -ForegroundColor Cyan
$pythonReady = $false
if (Test-Path $PythonExe) {
    & $PythonExe -c "import fastapi, uvicorn, httpx, PIL, pypdfium2, pydantic, pydantic_settings, ddgs, openpyxl, playwright" 2>$null
    if ($LASTEXITCODE -eq 0) {
        $pythonReady = $true
    }
}

if (-not $pythonReady) {
    if (-not (Test-Path $PythonExe)) {
        Write-Host '[BuilderCost] Creating Python virtual environment in backend\.venv...' -ForegroundColor Yellow
        $basePy = Get-Command python -ErrorAction SilentlyContinue
        if ($basePy) {
            & $basePy.Source -m venv $VenvDir
        }
        else {
            $pyLauncher = Get-Command py -ErrorAction SilentlyContinue
            if (-not $pyLauncher) {
                throw 'Python 3 executable not found on PATH. Install Python 3.14+ and re-run start.ps1.'
            }
            & $pyLauncher.Source -3 -m venv $VenvDir
        }
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path $PythonExe)) {
            throw "Failed to create Python virtual environment at $VenvDir."
        }
    }

    if (-not (Test-Path $RequirementsTxt)) {
        throw "Backend requirements file not found at $RequirementsTxt"
    }

    Write-Host '[BuilderCost] Installing Python backend packages from requirements.txt...' -ForegroundColor Yellow
    & $PythonExe -m pip install -r $RequirementsTxt
    if ($LASTEXITCODE -ne 0) {
        throw "pip install -r $RequirementsTxt failed with exit code $LASTEXITCODE"
    }
}
Write-Host "[BuilderCost] Python backend environment ready: $PythonExe" -ForegroundColor Green

# ==============================================================================
# Step 2: Node.js frontend\node_modules
# ==============================================================================
Write-Host '[BuilderCost] Step 2/5: Checking Node.js frontend dependencies...' -ForegroundColor Cyan
if (-not (Test-Path $ExpressDir)) {
    Write-Host '[BuilderCost] Installing Node.js frontend dependencies via npm.cmd...' -ForegroundColor Yellow
    Push-Location $FrontendDir
    try {
        & npm.cmd install
        if ($LASTEXITCODE -ne 0) {
            throw "npm.cmd install failed with exit code $LASTEXITCODE"
        }
    }
    finally {
        Pop-Location
    }
}
Write-Host '[BuilderCost] Node.js frontend dependencies ready.' -ForegroundColor Green

# ==============================================================================
# Step 3: Lean 4 Toolchain & buildercost_validator.exe
# ==============================================================================
Write-Host '[BuilderCost] Step 3/5: Checking Lean 4 toolchain and validator binary...' -ForegroundColor Cyan
$ElanBin = Join-Path $env:USERPROFILE '.elan\bin'
if (Test-Path $ElanBin) {
    $env:PATH = "$ElanBin;$env:PATH"
}

if (-not (Test-Path $LeanExe)) {
    $lakeCmd = Get-Command lake.exe -ErrorAction SilentlyContinue
    if (-not $lakeCmd) {
        Write-Host '[BuilderCost] lake.exe not found; downloading official elan-init.exe...' -ForegroundColor Yellow
        $elanInstaller = Join-Path $env:TEMP 'elan-init.exe'
        $downloaded = $false
        foreach ($elanUrl in @(
            'https://raw.githubusercontent.com/leanprover/elan/master/elan-init.exe',
            'https://github.com/leanprover/elan/releases/latest/download/elan-init-x86_64-pc-windows-msvc.exe'
        )) {
            try {
                Invoke-WebRequest -Uri $elanUrl -OutFile $elanInstaller -UseBasicParsing -TimeoutSec 60
                if (Test-Path $elanInstaller) {
                    $downloaded = $true
                    break
                }
            }
            catch {
                Write-Warning "Download attempt failed from ${elanUrl}: $($_.Exception.Message)"
            }
        }

        if (-not $downloaded) {
            throw 'Unable to download elan-init.exe (network unavailable or blocked). Install elan manually and re-run start.ps1.'
        }

        Write-Host '[BuilderCost] Installing Lean 4 toolchain (leanprover/lean4:v4.36.0)...' -ForegroundColor Yellow
        & $elanInstaller -y --default-toolchain leanprover/lean4:v4.36.0
        if ($LASTEXITCODE -ne 0) {
            throw "elan-init.exe failed with exit code $LASTEXITCODE"
        }

        if (Test-Path $ElanBin) {
            $env:PATH = "$ElanBin;$env:PATH"
        }
        $lakeCmd = Get-Command lake.exe -ErrorAction SilentlyContinue
        if (-not $lakeCmd) {
            throw "elan installation finished, but lake.exe was not found on PATH or in $ElanBin"
        }
    }

    Write-Host '[BuilderCost] Building Lean 4 validator binary via lake build...' -ForegroundColor Yellow
    if (-not (Test-Path $LeanDir)) {
        throw "Lean validator directory not found at $LeanDir"
    }
    Push-Location $LeanDir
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

if (-not (Test-Path $LeanExe)) {
    throw "Expected Lean 4 validator executable at $LeanExe"
}
Write-Host "[BuilderCost] Lean 4 validator ready: $LeanExe" -ForegroundColor Green

# ==============================================================================
# Step 4: Ollama Service
# ==============================================================================
Write-Host '[BuilderCost] Step 4/5: Checking local Ollama service...' -ForegroundColor Cyan
$ollamaProc = $null
if (-not (Test-OllamaReachable)) {
    $ollamaExe = Find-OllamaExe
    if (-not $ollamaExe) {
        Write-Host '[BuilderCost] Ollama not found on this computer; installing Ollama automatically...' -ForegroundColor Yellow
        $wingetCmd = Get-Command winget -ErrorAction SilentlyContinue
        if ($wingetCmd) {
            try {
                Write-Host '[BuilderCost] Installing Ollama via winget (Ollama.Ollama)...' -ForegroundColor Yellow
                & $wingetCmd.Source install --id Ollama.Ollama -e --silent --accept-package-agreements --accept-source-agreements
            }
            catch {
                Write-Warning "winget Ollama installation attempt failed: $($_.Exception.Message)"
            }
            $ollamaExe = Find-OllamaExe
        }

        if (-not $ollamaExe -and -not (Test-OllamaReachable)) {
            $ollamaSetup = Join-Path $env:TEMP 'OllamaSetup.exe'
            try {
                Write-Host '[BuilderCost] Downloading official Ollama Windows installer (OllamaSetup.exe)...' -ForegroundColor Yellow
                Invoke-WebRequest -Uri 'https://ollama.com/download/OllamaSetup.exe' -OutFile $ollamaSetup -UseBasicParsing -TimeoutSec 600
                Write-Host '[BuilderCost] Running silent Ollama installer (/VERYSILENT /NORESTART)...' -ForegroundColor Yellow
                $instProc = Start-Process -FilePath $ollamaSetup -ArgumentList '/VERYSILENT', '/NORESTART' -Wait -PassThru
                if ($instProc.ExitCode -ne 0) {
                    Write-Warning "OllamaSetup.exe exited with code $($instProc.ExitCode)"
                }
            }
            catch {
                Write-Warning "Could not download/install Ollama automatically: $($_.Exception.Message)"
            }
        }

        # Wait briefly for async installer extraction or auto-started Ollama service
        $installWaitDeadline = (Get-Date).AddSeconds(20)
        while ((Get-Date) -lt $installWaitDeadline) {
            if (Test-OllamaReachable) {
                break
            }
            $ollamaExe = Find-OllamaExe
            if ($ollamaExe) {
                break
            }
            Start-Sleep -Milliseconds 750
        }
    }

    if ($ollamaExe) {
        $ollamaDir = Split-Path -Path $ollamaExe -Parent
        if ($ollamaDir -and ($env:PATH -notlike "*$ollamaDir*")) {
            $env:PATH = "$ollamaDir;$env:PATH"
        }
    }

    if (Test-OllamaReachable) {
        Write-Host '[BuilderCost] Ollama installed and reachable at http://127.0.0.1:11434.' -ForegroundColor Green
    }
    elseif ($ollamaExe) {
        Write-Host "[BuilderCost] Launching Ollama service ($ollamaExe serve)..." -ForegroundColor Yellow
        $ollamaProc = Start-Process -FilePath $ollamaExe -ArgumentList 'serve' -WindowStyle Hidden -PassThru
        $ollamaDeadline = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $ollamaDeadline) {
            if (Test-OllamaReachable) {
                break
            }
            Start-Sleep -Milliseconds 500
        }
        if (Test-OllamaReachable) {
            Write-Host '[BuilderCost] Ollama service is reachable at http://127.0.0.1:11434.' -ForegroundColor Green
        }
        else {
            Write-Warning 'Ollama service did not become reachable within 30s; continuing (paid providers or UI auto-provision remain available).'
        }
    }
    else {
        Write-Warning 'Ollama executable not found and automatic install failed. Continuing without local Ollama.'
    }
}
else {
    Write-Host '[BuilderCost] Ollama service already reachable at http://127.0.0.1:11434.' -ForegroundColor Green
}

# ==============================================================================
# Step 5: Dynamic Port Resolution, FastAPI + Node.js Launch & Model Provisioning
# ==============================================================================
$ResolvedBackendPort = Find-AvailablePort -HostAddress '127.0.0.1' -PreferredPort $BackendPort -Strict:$StrictPorts
if ($ResolvedBackendPort -ne $BackendPort) {
    Write-Host "[BuilderCost] Preferred backend port $BackendPort is in use; dynamically assigned port $ResolvedBackendPort." -ForegroundColor Yellow
}
$ResolvedFrontendPort = Find-AvailablePort -HostAddress '127.0.0.1' -PreferredPort $FrontendPort -Exclude @($ResolvedBackendPort) -Strict:$StrictPorts
if ($ResolvedFrontendPort -ne $FrontendPort) {
    Write-Host "[BuilderCost] Preferred frontend port $FrontendPort is in use; dynamically assigned port $ResolvedFrontendPort." -ForegroundColor Yellow
}

$BackendPort = $ResolvedBackendPort
$FrontendPort = $ResolvedFrontendPort
$BackendUrl = "http://127.0.0.1:$BackendPort"
$FrontendUrl = "http://127.0.0.1:$FrontendPort"

$env:BACKEND_PORT = "$BackendPort"
$env:FRONTEND_PORT = "$FrontendPort"
$env:BACKEND_URL = $BackendUrl
$env:CORS_ORIGINS = "http://127.0.0.1:$FrontendPort,http://localhost:$FrontendPort,http://127.0.0.1:3000,http://localhost:3000"
if ($StrictPorts) {
    $env:STRICT_PORT = '1'
}

$backendProc = $null
$frontendProc = $null

try {
    Write-Host "[BuilderCost] Step 5/5: Starting FastAPI backend on $BackendUrl ..." -ForegroundColor Cyan
    $backendProc = Start-Process -FilePath $PythonExe `
        -ArgumentList '-m', 'uvicorn', 'app.main:app', '--host', '127.0.0.1', '--port', "$BackendPort" `
        -WorkingDirectory $BackendDir `
        -NoNewWindow `
        -PassThru

    Wait-EndpointReady -Url "$BackendUrl/api/health" -Process $backendProc -Label 'FastAPI backend'
    Write-Host "[BuilderCost] FastAPI backend ready at $BackendUrl" -ForegroundColor Green

    Write-Host "[BuilderCost] Starting Node.js Web UI on $FrontendUrl ..." -ForegroundColor Cyan
    $frontendProc = Start-Process -FilePath 'node' `
        -ArgumentList 'server.js' `
        -WorkingDirectory $FrontendDir `
        -NoNewWindow `
        -PassThru

    Wait-EndpointReady -Url "$FrontendUrl/healthz" -Process $frontendProc -Label 'Node.js Web UI'

    Write-Host '[BuilderCost] Verifying and auto-provisioning all tools & Ollama models...' -ForegroundColor Cyan
    try {
        $provisionBody = '{"auto_install":true,"auto_start_ollama":true,"auto_pull_models":true,"build_lean":true}'
        $provResult = Invoke-RestMethod -Uri "$BackendUrl/api/tools/provision" `
            -Method Post `
            -ContentType 'application/json' `
            -Body $provisionBody `
            -TimeoutSec 360
        $provStatus = $provResult.status
        Write-Host "[BuilderCost] Tool auto-provisioning status: $provStatus" -ForegroundColor Green
        if ($provResult.actions_taken -and $provResult.actions_taken.Count -gt 0) {
            Write-Host ("[BuilderCost] Actions taken: " + ($provResult.actions_taken -join '; ')) -ForegroundColor Gray
        }
    }
    catch {
        Write-Warning "Auto-provision endpoint warning: $($_.Exception.Message)"
    }

    Write-Host ''
    Write-Host '============================================================' -ForegroundColor Green
    Write-Host ' BuilderCost Studio is running!' -ForegroundColor Green
    Write-Host " Web UI  : $FrontendUrl" -ForegroundColor White
    Write-Host " Backend : $BackendUrl" -ForegroundColor White
    Write-Host ' Press Ctrl+C to stop services cleanly.' -ForegroundColor Gray
    Write-Host '============================================================' -ForegroundColor Green
    Write-Host ''

    if (-not $NoBrowser) {
        Write-Host "[BuilderCost] Opening Web UI in default browser: $FrontendUrl" -ForegroundColor Cyan
        try {
            Start-Process $FrontendUrl
        }
        catch {
            Write-Warning "Could not auto-open browser: $($_.Exception.Message)"
        }
    }

    while (-not $backendProc.HasExited -and -not $frontendProc.HasExited) {
        Start-Sleep -Milliseconds 500
    }

    if ($backendProc.HasExited) {
        Write-Warning "FastAPI backend stopped with exit code $($backendProc.ExitCode)."
    }
    if ($frontendProc.HasExited) {
        Write-Warning "Node.js Web UI stopped with exit code $($frontendProc.ExitCode)."
    }
}
finally {
    Write-Host '[BuilderCost] Shutting down child processes...' -ForegroundColor Yellow
    foreach ($proc in @($frontendProc, $backendProc, $ollamaProc)) {
        if ($null -ne $proc -and -not $proc.HasExited) {
            try {
                & taskkill /PID $proc.Id /T /F 2>$null | Out-Null
            }
            catch {
                try {
                    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                }
                catch {}
            }
        }
    }
}
