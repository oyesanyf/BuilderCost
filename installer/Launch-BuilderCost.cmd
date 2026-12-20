@echo off
setlocal enabledelayedexpansion
title BuilderCost Studio - AI & Lean 4 Construction Cost Estimator
cd /d "%~dp0"

echo ============================================================
echo  BuilderCost Studio - AI ^& Lean 4 Construction Cost Estimator
echo ============================================================
echo.

set "PYTHON_CMD="
where python >nul 2>&1 && set "PYTHON_CMD=python"
if not defined PYTHON_CMD (
    where py >nul 2>&1 && set "PYTHON_CMD=py -3"
)

if not defined PYTHON_CMD (
    echo [BuilderCost] Python 3 not found on PATH. Attempting automatic install via winget...
    where winget >nul 2>&1
    if !errorlevel! equ 0 (
        winget install --id Python.Python.3.12 -e --silent --accept-package-agreements --accept-source-agreements
        set "PATH=%LOCALAPPDATA%\Programs\Python\Python312;%LOCALAPPDATA%\Programs\Python\Python312\Scripts;%PATH%"
        where python >nul 2>&1 && set "PYTHON_CMD=python"
    )
)

if not defined PYTHON_CMD (
    echo [BuilderCost:ERROR] Python 3.11+ is required to run BuilderCost Studio.
    echo Please install Python from https://www.python.org/downloads/ and check "Add Python to PATH".
    pause
    exit /b 1
)

where node >nul 2>&1
if errorlevel 1 (
    echo [BuilderCost] Node.js not found on PATH. Attempting automatic install via winget...
    where winget >nul 2>&1
    if !errorlevel! equ 0 (
        winget install --id OpenJS.NodeJS.LTS -e --silent --accept-package-agreements --accept-source-agreements
        set "PATH=%ProgramFiles%\nodejs;%PATH%"
    )
)

where node >nul 2>&1
if errorlevel 1 (
    echo [BuilderCost:ERROR] Node.js 18+ is required to run BuilderCost Studio Web UI.
    echo Please install Node.js LTS from https://nodejs.org/ and relaunch BuilderCost Studio.
    pause
    exit /b 1
)

%PYTHON_CMD% "%~dp0start.py" %*
set "EXIT_CODE=%ERRORLEVEL%"
if not "%EXIT_CODE%"=="0" (
    echo.
    echo [BuilderCost] Application exited with code %EXIT_CODE%.
    pause
)
exit /b %EXIT_CODE%
