@echo off
setlocal
title BuilderCost Studio - AI ^& Lean 4 Construction Cost Estimator
cd /d "%~dp0"

echo ============================================================
echo  BuilderCost Studio - AI ^& Lean 4 Construction Cost Estimator
echo ============================================================
echo.

if not "%~1"=="" goto :direct_run
if not exist "%~dp0BuilderCostService.exe" goto :direct_run

echo [BuilderCost] Connecting to Windows Service (BuilderCostStudio)...
"%~dp0BuilderCostService.exe" --open-browser --wait-seconds 45 --no-wait-if-stopped
if not errorlevel 1 exit /b 0

echo [BuilderCost] Windows Service is not currently running. Attempting to start BuilderCostStudio...
sc start BuilderCostStudio >nul 2>&1
if errorlevel 1 goto :fallback_local
"%~dp0BuilderCostService.exe" --open-browser --wait-seconds 90
if not errorlevel 1 exit /b 0

:fallback_local
echo [BuilderCost] Starting local BuilderCost Studio session in user workspace...
if not defined BUILDERCOST_DATA_DIR set "BUILDERCOST_DATA_DIR=%LOCALAPPDATA%\BuilderCostStudio\data"
if not defined BUILDERCOST_VENV_DIR set "BUILDERCOST_VENV_DIR=%LOCALAPPDATA%\BuilderCostStudio\venv"

:direct_run
set "PYTHON_CMD="
python -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >nul 2>&1
if not errorlevel 1 set "PYTHON_CMD=python"

if defined PYTHON_CMD goto :check_node
py -3 -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >nul 2>&1
if not errorlevel 1 set "PYTHON_CMD=py -3"

if defined PYTHON_CMD goto :check_node
echo [BuilderCost] Python 3.10+ not found on PATH. Attempting automatic install via winget...
where winget >nul 2>&1
if errorlevel 1 goto :python_missing
winget install --id Python.Python.3.12 -e --silent --accept-package-agreements --accept-source-agreements
set "PATH=%LOCALAPPDATA%\Programs\Python\Python312;%LOCALAPPDATA%\Programs\Python\Python312\Scripts;%PATH%"
python -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >nul 2>&1
if not errorlevel 1 set "PYTHON_CMD=python"
if defined PYTHON_CMD goto :check_node

:python_missing
echo [BuilderCost:ERROR] Python 3.10+ is required to run BuilderCost Studio.
echo Please install Python from https://www.python.org/downloads/ and check "Add Python to PATH".
pause
exit /b 1

:check_node
node -v >nul 2>&1
if not errorlevel 1 goto :launch_app
echo [BuilderCost] Node.js not found on PATH. Attempting automatic install via winget...
where winget >nul 2>&1
if errorlevel 1 goto :node_missing
winget install --id OpenJS.NodeJS.LTS -e --silent --accept-package-agreements --accept-source-agreements
set "PATH=%ProgramFiles%\nodejs;%PATH%"
node -v >nul 2>&1
if not errorlevel 1 goto :launch_app

:node_missing
echo [BuilderCost:ERROR] Node.js 18+ is required to run BuilderCost Studio Web UI.
echo Please install Node.js LTS from https://nodejs.org/ and relaunch BuilderCost Studio.
pause
exit /b 1

:launch_app
%PYTHON_CMD% "%~dp0start.py" %*
set "EXIT_CODE=%ERRORLEVEL%"
if not "%EXIT_CODE%"=="0" (
    echo.
    echo [BuilderCost] Application exited with code %EXIT_CODE%.
    pause
)
exit /b %EXIT_CODE%
