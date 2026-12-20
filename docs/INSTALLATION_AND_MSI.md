# Installation, Dynamic Port Assignment & Windows MSI Packaging

This guide explains how to install and run BuilderCost Studio via the **self-contained Windows MSI installer**, how to launch from source with **dynamic port assignment**, and how to **build the MSI package** locally or via GitHub Actions.

---

## 1. Self-Contained Windows MSI Installer (`BuilderCostStudio-1.0.0-x64.msi`)

### What Is Packaged Inside the MSI?

The Windows Installer (`.msi`) is built with **WiX Toolset v5** (`EmbedCab="yes"` — single self-contained file, no sidecar `.cab` files) and packages the complete BuilderCost Studio stack:

| Packaged Component | Purpose |
| --- | --- |
| **Python FastAPI Backend (`backend/app/*.py`, `requirements.txt`, `.env.example`)** | Full multiprocess estimation engine, global current-year benchmarks, room coding, image enhancer, Continuous RL engine, and Lean 4 bridge |
| **Node.js Express 5 Web UI + Pre-Bundled `frontend/node_modules`** | Instant Web UI & streaming BFF proxy with zero `npm install` delay |
| **Lean 4 Formal Validator Binary (`buildercost_validator.exe`) + Lean 4 Proof Sources (`lean_validator/`)** | Standalone native Windows Lean `4.36.0` validator executable — works **immediately out-of-the-box** without requiring `elan` or `lake` to be installed |
| **Auto-Provisioning Launchers (`start.py`, `start.ps1`, `Launch-BuilderCost.cmd`)** | One-click launch with automatic Python `.venv` creation, Ollama auto-install/start, dynamic port assignment, and automatic browser opening |
| **Full Documentation Suite (`README.md`, `SECURITY.md`, `docs/*.md`)** | Complete offline architectural, Lean 4, pricing/RL, API, and security documentation |
| **Icons & Windows Shortcuts (`favicon.ico`)** | Custom icon in **Windows Apps & Features**, **Start Menu (`BuilderCost Studio`)**, and **Desktop shortcut**, plus clean `MajorUpgrade` and full uninstall support |

> **Why is `backend/.venv` auto-created on first launch rather than pre-baked into the MSI?**  
> Python virtual environments on Windows hardcode absolute interpreter paths inside `pyvenv.cfg` and `Scripts\*.exe`. Creating `backend/.venv` automatically inside the user's writable install directory (`%LocalAppData%\Programs\BuilderCost Studio\backend\.venv`) on first launch guarantees portability across every Windows 10/11 machine and Python version.

### Per-User Installation Path (Zero UAC Friction)

- **Install Scope**: `perUser` (`%LocalAppData%\Programs\BuilderCost Studio\`)
- **Why Per-User?**: Matches VS Code User Setup and Ollama for Windows — installs cleanly without requiring Administrator UAC elevation, gives BuilderCost Studio full write access to create `backend\.venv` and persist `backend\data\rl_memory.db` (Continuous RL memory), and uninstalls cleanly through Windows **Settings → Apps → Installed apps**.

### Installing & Running from the MSI

1. Download **`BuilderCostStudio-1.0.0-x64.msi`** from GitHub Actions Artifacts (or locate it in `dist/msi/` after building locally).
2. Double-click **`BuilderCostStudio-1.0.0-x64.msi`** (or run silent install: `msiexec /i BuilderCostStudio-1.0.0-x64.msi /qn`).
3. Double-click the **BuilderCost Studio** Desktop shortcut (or open **Start Menu → BuilderCost Studio**).
4. On first run, `Launch-BuilderCost.cmd` automatically verifies Python, creates `backend\.venv` if needed, checks Node.js, uses the pre-bundled `buildercost_validator.exe`, installs/starts local **Ollama** if absent, dynamically selects free local ports, and opens the Web UI in your default browser.

### Uninstalling Cleanly

Open **Windows Settings → Apps → Installed apps → BuilderCost Studio → Uninstall**, or run:
```powershell
msiexec /x BuilderCostStudio-1.0.0-x64.msi
```

---

## 2. Dynamic Port Assignment (Zero Port Collisions)

If another application (or another BuilderCost Studio window) is already occupying port `8000` (backend) or port `3000` (Web UI), BuilderCost Studio **never fails with a port-in-use collision or silently connects to the wrong service**:

1. **Exclusive Bind Probing (`start.py` & `start.ps1`)**:
   - Uses `SO_EXCLUSIVEADDRUSE` / `TcpListener.ExclusiveAddressUse = true` on `127.0.0.1` to confirm the preferred port is genuinely unoccupied.
   - If preferred port `8000` is busy, automatically scans `8001..8100` (and falls back to an OS ephemeral port `0`).
   - If preferred port `3000` is busy, automatically scans `3001..3100` (excluding the chosen backend port) and falls back to an OS ephemeral port `0`.
   - Dynamically wires `BACKEND_URL`, `FRONTEND_PORT`, and `CORS_ORIGINS` together and opens the browser to the exact assigned `http://127.0.0.1:<assigned_frontend_port>` URL.
2. **Standalone Express Fallback (`frontend/server.js`)**:
   - Even if you start `node server.js` manually without `start.py`, catching `EADDRINUSE` / `EACCES` automatically retries up to 100 sequential ports before requesting an OS ephemeral port, unless `STRICT_PORT=1` is set.
3. **Explicit CLI Control**:
   ```powershell
   # Force completely dynamic OS-assigned ports
   python start.py --backend-port 0 --frontend-port 0

   # Prefer specific ports with automatic fallback
   python start.py --backend-port 8050 --frontend-port 3050

   # Fail fast instead of reassigning (useful for automated test harnesses)
   python start.py --strict-ports
   ```

---

## 3. Building the MSI Locally

### Prerequisites
- Windows 10 / 11 (x64)
- **WiX Toolset v5** (`dotnet tool install --global wix --version 5.0.2`)
- Compiled Lean 4 validator binary (`lean_validator\.lake\build\bin\buildercost_validator.exe` — built automatically by `build-msi.ps1` if absent)
- `frontend\node_modules` installed (`npm.cmd ci --omit=dev` — installed automatically by `build-msi.ps1` if absent)

### One-Command MSI Build

```powershell
# Recommended (Python stdlib — works with any PowerShell execution policy)
python installer/build_msi.py --version 1.0.0 --output-dir dist/msi

# Or PowerShell script
.\installer\build-msi.ps1 -Version 1.0.0 -OutputDir dist\msi
```

The build script:
1. Stages a clean, reproducible payload in `dist/msi-stage` (strictly excluding `.git`, `.venv`, `.env`, `*.db`, `__pycache__`, `.pytest_cache`, and temporary files).
2. Generates a deterministic WiX v5 component manifest (`installer/Product.wxs`) with embedded cabinet (`EmbedCab="yes"`), custom `favicon.ico` icon, Start Menu & Desktop shortcuts, and `MajorUpgrade` support.
3. Compiles and links **`dist/msi/BuilderCostStudio-<Version>-x64.msi`** using `wix build -arch x64`.
4. Computes and writes its **SHA-256 checksum** (`BuilderCostStudio-<Version>-x64.msi.sha256`).

---

## 4. Automated GitHub Actions MSI Artifact Builds

Every push to `main` (and manual `workflow_dispatch`) runs the **`build-windows-msi`** job inside `.github/workflows/raptor-security-ci.yml` on `windows-latest`:
1. Builds `lean_validator/.lake/build/bin/buildercost_validator.exe` from Lean 4 (`v4.36.0`) source.
2. Installs production `frontend/node_modules`.
3. Installs **WiX Toolset v5** (`dotnet tool install --global wix`).
4. Runs `.\installer\build-msi.ps1` to produce `BuilderCostStudio-1.0.0-x64.msi` and its `.sha256` checksum.
5. Uploads the `.msi` + `.sha256` as a downloadable **GitHub Actions Build Artifact** (`BuilderCostStudio-Windows-MSI`).
