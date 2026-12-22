# Installation, Dynamic Port Assignment & Windows MSI Packaging

This guide explains how to install and run BuilderCost Studio via the **self-contained Windows MSI installer**, how to launch from source with **dynamic port assignment**, and how to **build the MSI package** locally or via GitHub Actions.

---

## 1. Self-Contained Signed Windows Service MSI Installer (`BuilderCostStudio-1.2.3-x64.msi`)

### What Is Packaged Inside the MSI?

The Windows Installer (`.msi`) is built with **WiX Toolset v5** (`Scope="perMachine"`, `EmbedCab="yes"` — single self-contained file, no sidecar `.cab` files), explicitly counts & manifests every staged file and directory (zero wildcards, zero ICE errors), registers and auto-starts the native Windows Service **`BuilderCostStudio`** (`services.msc`), automatically launches the Web UI in your default browser right after interactive install, and is **Authenticode SHA-256 + RFC 3161 timestamp signed** (covering `BuilderCostService.exe`, `buildercost_validator.exe`, and the `.msi`). It packages the complete BuilderCost Studio stack:

| Packaged Component | Purpose |
| --- | --- |
| **Native Windows Service Host (`BuilderCostService.exe`, Authenticode-signed)** | Compiled zero-dependency x64 `.NET Framework 4.x` (`System.ServiceProcess.ServiceBase`) host registered as Windows Service **`BuilderCostStudio`** (`DisplayName: BuilderCost Studio`, Automatic startup), using a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) for leak-free process-tree teardown, rotating logs in `C:\ProgramData\BuilderCostStudio\logs\service.log`, and `--open-browser` automatic browser launching |
| **Python FastAPI Backend (`backend/app/*.py`, `requirements.txt`, `.env.example`)** | Full multiprocess estimation engine, SQLite WAL persistence in `C:\ProgramData\BuilderCostStudio\data\` (`buildercost.db` + `rl_memory.db`), 13 free & paid pricing/search APIs (strictly blank by default), Developer Price Review, 6-sheet Excel report, global benchmarks, room coding, image enhancer, Continuous RL, and Lean 4 bridge |
| **Node.js Express 5 Web UI + Pre-Bundled `frontend/node_modules`** | Instant Web UI & streaming BFF proxy with zero `npm install` delay |
| **Lean 4 Formal Validator Binary (`buildercost_validator.exe`, Authenticode-signed) + Full Lean 4 Proof Sources (`lean_validator/`, including `BuilderCost.lean`)** | Standalone native Windows Lean `4.36.0` validator executable — works **immediately out-of-the-box** without requiring `elan` or `lake` to be installed |
| **Auto-Provisioning Launchers (`start.py`, `start.ps1`, `Launch-BuilderCost.cmd`)** | Service-aware shortcut launcher that opens the browser straight to the already-running `BuilderCostStudio` Windows Service (or falls back cleanly to a local session if stopped) |
| **Full Documentation Suite (`README.md`, `SECURITY.md`, `docs/*.md`)** | Complete offline architectural, Lean 4, pricing/RL, API, and security documentation |
| **Icons & Windows Shortcuts (`favicon.ico`)** | Custom icon in **Windows Apps & Features**, **Start Menu (`BuilderCost Studio`)**, and **Desktop shortcut**, plus clean `MajorUpgrade` (`AllowSameVersionUpgrades="yes"`), Remember Property Pattern (`HKLM\Software\BuilderCostStudio\InstallFolder`), and clean service removal on uninstall |

> **Why are `venv` and SQLite databases placed in `C:\ProgramData\BuilderCostStudio\`?**  
> `C:\Program Files\BuilderCost Studio` is read-only for standard users and reserved for immutable signed binaries & code. Storing `C:\ProgramData\BuilderCostStudio\venv`, `data\buildercost.db`, `data\rl_memory.db`, `logs\service.log`, and `runtime.json` keeps the installed binaries immutable, preserves estimates across upgrades, and lets `LocalSystem` run securely without tampering.

### Per-Machine Windows Service Details (`services.msc`)

- **Windows Service Name:** `BuilderCostStudio`
- **Display Name:** `BuilderCost Studio`
- **Startup Type:** `Automatic` (starts with Windows automatically)
- **Install Path:** `C:\Program Files\BuilderCost Studio\` (requires Administrator UAC approval on install/uninstall)
- **Data, Venv & Logs:** `C:\ProgramData\BuilderCostStudio\` (`data\`, `venv\`, `logs\service.log`, `runtime.json`)
- **Automatic Browser Launch:** On interactive MSI install (`UILevel >= 3`), `LaunchBrowserAfterInstall` automatically waits for the `BuilderCostStudio` Windows Service to come online and opens your default browser straight to the live Web UI URL (skipped during silent `/qn` CI/IT installs or when `LAUNCH_BROWSER_ON_INSTALL=0` is passed).

### Installing & Running from the MSI

1. Download **`BuilderCostStudio-1.2.3-x64.msi`** from GitHub Releases (or locate it in `dist/msi/` after building locally).
2. Double-click **`BuilderCostStudio-1.2.3-x64.msi`**, check **I accept**, and click **Install** (which carries the Windows UAC Shield icon) — Windows **automatically triggers the Administrator UAC prompt** so you simply click **Yes** (no manual "Run as administrator" or elevated terminal needed!). For silent IT deployments, run `msiexec /i BuilderCostStudio-1.2.3-x64.msi /qn`. Fast-install optimizations (`MSIFASTINSTALL=7`, `mszip` cabinet compression, `-s` symbol-stripped Lean 4 binary, pruned `node_modules`, and HKCU-gated legacy cleanup) keep MSI installation and upgrades fast (seconds instead of multi-minute VSS restore stalls).
3. The MSI automatically installs and starts the **`BuilderCostStudio`** Windows Service (`services.msc`) and automatically opens the **BuilderCost Studio** Web UI in your default browser once startup completes (first startup creates `C:\ProgramData\BuilderCostStudio\venv` and takes ~1–2 minutes; subsequent restarts take seconds).
4. Anytime later, double-click the **BuilderCost Studio** Desktop or Start Menu shortcut — it immediately connects to the running `BuilderCostStudio` service and opens your browser.
5. Manage the service anytime via `services.msc` or PowerShell (`Get-Service BuilderCostStudio`, `Restart-Service BuilderCostStudio`, `Stop-Service BuilderCostStudio`).

### Verifying Code Signature & Checksum

```powershell
# Verify Authenticode digital signature & RFC 3161 timestamp
Get-AuthenticodeSignature dist\msi\BuilderCostStudio-1.2.3-x64.msi | Format-List

# Optional: trust the local self-signed publisher cert on this machine (removes self-signed root warning)
Import-Certificate -FilePath dist\msi\BuilderCostStudio-CodeSigning.cer -CertStoreLocation Cert:\CurrentUser\Root
```

### Uninstalling Cleanly

Open **Windows Settings → Apps → Installed apps → BuilderCost Studio → Uninstall**, or from an elevated prompt run:
```powershell
msiexec /x BuilderCostStudio-1.2.3-x64.msi
```
Uninstall automatically stops and removes the `BuilderCostStudio` Windows Service and removes `C:\Program Files\BuilderCost Studio` cleanly.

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

### One-Command MSI Build (With Explicit File Counting, ICE Validation & Signing)

```powershell
# Recommended (Python stdlib — works with any PowerShell execution policy)
python installer/build_msi.py --version 1.2.3 --output-dir dist/msi

# Or PowerShell wrapper (delegates directly to installer/build_msi.py)
.\installer\build-msi.ps1 -Version 1.2.3 -OutputDir dist\msi

# Commercial CA / PFX signing (optional; auto-creates local 4096-bit RSA cert in Cert:\CurrentUser\My if omitted)
python installer/build_msi.py --version 1.2.3 --sign-pfx C:\secure\codesign.pfx --sign-pfx-password $env:MSI_SIGN_PFX_PASSWORD
```

The build script:
1. Stages a clean, reproducible payload in `dist/msi-stage` (strictly excluding `.git`, `.venv`, `.env`, `*.db*`, `*.pfx`, `*.key`, `*.pem`, `__pycache__`, `.pytest_cache`, and temporary files), verifying 1:1 file parity and confirming all 24 paid/optional AI and pricing API defaults are strictly blank.
2. Authenticode-signs the staged `buildercost_validator.exe` binary with SHA-256 + RFC 3161 timestamping.
3. Explicitly enumerates & counts every single file and directory, writing a deterministic WiX v5 fragment (`dist/msi-gen/GeneratedPayload.wxs`) with per-file HKCU `RegistryValue` KeyPaths (zero ICE38 errors) and `<RemoveFolder On="uninstall" />` for every directory (zero ICE64 errors).
4. Compiles and links **`dist/msi/BuilderCostStudio-<Version>-x64.msi`** using `wix build -arch x64`, verifies the MSI `File` table row count matches the staged file count 1:1, and runs `wix msi validate` (failing on any ICE error).
5. Authenticode-signs the `.msi` via `signtool.exe` (SHA-256 + RFC 3161 timestamp), verifies `Get-AuthenticodeSignature`, computes the post-signing SHA-256 checksum (`.sha256`), and writes the full counted file manifest (`BuilderCostStudio-<Version>-x64.manifest.json`).

---

## 4. Automated GitHub Actions MSI Artifact Builds

Every push to `main` (and manual `workflow_dispatch`) runs the **`build-windows-msi`** job inside `.github/workflows/raptor-security-ci.yml` on `windows-latest`:
1. Builds `lean_validator/.lake/build/bin/buildercost_validator.exe` from Lean 4 (`v4.36.0`) source.
2. Installs production `frontend/node_modules`.
3. Installs **WiX Toolset v5** (`dotnet tool install --global wix --version 5.0.2`).
4. Runs `python installer/build_msi.py --version 1.2.2 --output-dir dist/msi --skip-lean-build --skip-npm-install` to compile `BuilderCostService.exe`, build, ICE-validate, manifest, and Authenticode-sign `BuilderCostStudio-1.2.2-x64.msi`.
5. Executes a live elevated Windows Service E2E test (`msiexec /i ... /qn`, verifies `BuilderCostStudio` service `Running`, hits `/healthz` + `/api/health`, and verifies clean `msiexec /x` removal).
6. Uploads `.msi`, `.msi.sha256`, `.manifest.json`, and `BuilderCostStudio-CodeSigning.cer` as a downloadable **GitHub Actions Build Artifact** (`BuilderCostStudio-Windows-MSI`).
