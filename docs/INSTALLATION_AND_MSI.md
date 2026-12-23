# Installation, Dynamic Port Assignment & All-Rust Windows MSI Packaging

This guide explains how to install and run BuilderCost Studio via the **self-contained all-Rust Windows MSI installer**, how to launch directly from source with **dynamic port assignment**, and how to **build the MSI package** locally or via GitHub Actions using `buildercost-cli`.

---

## 1. Self-Contained Signed Windows Service MSI Installer (`BuilderCostStudio-1.2.8-x64.msi`)

### What Is Packaged Inside the MSI?

The Windows Installer (`.msi`) is built with **WiX Toolset v5** (`Scope="perMachine"`, `EmbedCab="yes"` — single self-contained file, no sidecar `.cab` files) via `cargo run -q -p buildercost-cli -- msi-build`. It explicitly counts and manifests every staged file and directory (zero wildcards, zero ICE errors), registers and auto-starts the native Rust Windows Service **`BuilderCostStudio`** (`services.msc`), automatically launches the Web UI in your default browser right after interactive install, and is **Authenticode SHA-256 + RFC 3161 timestamp signed** (covering `BuilderCostService.exe`, `buildercost_validator.exe`, and the `.msi`).

There is **zero Python `.venv`**, **zero `pip install`**, **zero Node.js `server.js` / `node_modules`**, **zero C#**, and **zero `.cmd` / `.bat` / `.ps1` wrapper scripts**:

| Packaged Component | Purpose |
| --- | --- |
| **Native Rust Windows Service & Embedded Server (`BuilderCostService.exe`, GUI subsystem, Authenticode-signed)** | Single native x64 GUI-subsystem executable (`#![cfg_attr(windows, windows_subsystem = "windows")]`, `IMAGE_SUBSYSTEM_WINDOWS_GUI == 2`) built from `crates/buildercost-launcher` + `crates/buildercost-server` + `crates/buildercost-core`. Hosts the `BuilderCostStudio` Windows Service (`Automatic` startup), serves all 22 `/api/*` endpoints and static Web UI assets, assigns child processes to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), writes 10 MB rotating logs to `C:\ProgramData\BuilderCostStudio\logs\service.log`, writes atomic `runtime.json`, and launches the browser via Win32 `ShellExecuteExW` with zero DOS console popups |
| **Static Web UI Assets (`frontend/public/`)** | Pure browser HTML, CSS, JavaScript, and `favicon.ico` served directly by the embedded Axum router (zero `node_modules`, zero `npm install`) |
| **Lean 4 Formal Validator Binary (`buildercost_validator.exe`, Authenticode-signed) + Proof Sources (`lean_validator/`)** | Standalone symbol-stripped (`-s`) native Windows Lean `4.36.0` validator executable — works immediately out-of-the-box without requiring `elan` or `lake` |
| **Blank Config Template (`backend/.env.example`) & Docs (`README.md`, `SECURITY.md`, `docs/*.md`)** | Complete offline documentation plus verified blank-by-default configuration template |
| **Icons & Direct Native Shortcuts (`favicon.ico`)** | Desktop and Start Menu shortcuts target `BuilderCostService.exe --launch-shortcut` directly (never `.cmd`/`.ps1` wrappers), plus clean `MajorUpgrade` (`AllowSameVersionUpgrades="yes"`), Remember Property Pattern (`HKLM\Software\BuilderCostStudio\InstallFolder`), and clean service removal on uninstall |

> **Why are SQLite databases, logs, and `runtime.json` placed in `C:\ProgramData\BuilderCostStudio\` (or `%LOCALAPPDATA%\BuilderCostStudio\` for non-admin user fallback)?**  
> `C:\Program Files\BuilderCost Studio` is read-only for standard users and reserved for immutable signed binaries and UI assets. Storing `data\buildercost.db`, `data\rl_memory.db`, `logs\service.log`, and `runtime.json` under `ProgramData` (or `LOCALAPPDATA` in non-admin desktop mode) preserves estimates across upgrades and ensures zero tampering of signed binaries.

### Per-Machine Windows Service & Shortcut Details

- **Windows Service Name:** `BuilderCostStudio` (`services.msc`)
- **Display Name:** `BuilderCost Studio` (`Automatic` startup)
- **Install Path:** `C:\Program Files\BuilderCost Studio\`
- **Service Data & Logs:** `C:\ProgramData\BuilderCostStudio\` (`data\`, `logs\service.log`, `runtime.json`)
- **Automatic Browser Launch:** On interactive MSI install (`UILevel >= 3`), `LaunchBrowserAfterInstall` executes `BuilderCostService.exe --open-browser --wait-seconds 180` (skipped during silent `/qn` installs or when `LAUNCH_BROWSER_ON_INSTALL=0` is set).
- **Zero-Popup Shortcut Fallback (`BuilderCostService.exe --launch-shortcut`)**:
  1. Checks live `/healthz` / running `BuilderCostStudio` service and opens the default browser immediately.
  2. If the service is stopped, attempts SCM `StartService` (`BuilderCostStudio`), waits for `/healthz`, and opens the browser.
  3. If non-admin or SCM is unavailable, spawns a detached user-space GUI session (`BuilderCostService.exe --console --no-open`) backed by `%LOCALAPPDATA%\BuilderCostStudio\data`, waits for `/healthz`, and opens the browser.

### Installing, Checking & Uninstalling

```powershell
# Interactive install: double-click BuilderCostStudio-1.2.8-x64.msi (UAC Shield prompt -> instant startup)
# Silent IT deployment:
msiexec /i dist\msi\BuilderCostStudio-1.2.8-x64.msi /qn

# Check installation, service status, Lean validator binary, and runtime URL via JSON (zero popup):
"C:\Program Files\BuilderCost Studio\BuilderCostService.exe" --check-only

# Verify Authenticode digital signature & RFC 3161 timestamp:
Get-AuthenticodeSignature dist\msi\BuilderCostStudio-1.2.8-x64.msi | Format-List

# Uninstall cleanly:
msiexec /x dist\msi\BuilderCostStudio-1.2.8-x64.msi
```

---

## 2. Dynamic Port Assignment (Zero Port Collisions)

If another application (or another BuilderCost Studio session) is already occupying port `8000` (backend) or port `3000` (Web UI), `BuilderCostService.exe` probes `127.0.0.1` using `SO_EXCLUSIVEADDRUSE` and automatically scans `+1..=100` (falling back to OS ephemeral port `0` unless `--strict-ports` is specified):

```powershell
# Force completely dynamic OS-assigned ports
.\target\release\BuilderCostService.exe --console --backend-port 0 --frontend-port 0

# Prefer custom ports with automatic free-port fallback
.\target\release\BuilderCostService.exe --console --backend-port 8050 --frontend-port 3050

# Fail fast if preferred ports are occupied
.\target\release\BuilderCostService.exe --console --strict-ports
```

---

## 3. Building the All-Rust MSI Locally (`buildercost-cli`)

### Prerequisites
- Windows 10 / 11 (x64) with Rust toolchain (`cargo`)
- **WiX Toolset v5** (`dotnet tool install --global wix --version 5.0.2`)
- Compiled Lean 4 validator binary (`lean_validator\.lake\build\bin\buildercost_validator.exe` — built automatically by `buildercost-cli msi-build` if absent and `lake` is installed)

### One-Command All-Rust MSI Build (With Explicit File Counting, ICE Validation & Public-CA Signing)

```powershell
# Option A: Sign with Microsoft Artifact Signing (Azure Trusted Signing — passes Windows 11 Smart App Control)
cargo run -q -p buildercost-cli -- msi-build --version 1.2.8 --output-dir dist/msi `
  --trusted-signing-endpoint https://eus.codesigning.azure.net/ `
  --trusted-signing-account <your-signing-account> `
  --trusted-signing-profile <your-public-trust-profile> `
  --require-trusted-cert

# Option B: Sign with a publicly trusted CA PFX or Windows Certificate Store thumbprint (DigiCert / Sectigo / GlobalSign)
cargo run -q -p buildercost-cli -- msi-build --version 1.2.8 --output-dir dist/msi `
  --sign-pfx C:\certs\public-codesign.pfx --sign-pfx-password <password> --require-trusted-cert

# Option C: Local dev build (falls back to a local self-signed cert when no public CA is configured)
cargo run -q -p buildercost-cli -- msi-build --version 1.2.8 --output-dir dist/msi
```

#### GitHub Actions Public-CA Secrets (for Smart-App-Control-Trusted CI Releases)

Configure **either** of these secret sets in `Settings -> Secrets and variables -> Actions`:
- **Microsoft Artifact Signing (Recommended):** `AZURE_TRUSTED_SIGNING_ENDPOINT`, `AZURE_TRUSTED_SIGNING_ACCOUNT`, `AZURE_TRUSTED_SIGNING_PROFILE`, `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`
- **Public CA PFX:** `MSI_SIGN_PFX_BASE64` (base64-encoded `.pfx`), `MSI_SIGN_PFX_PASSWORD`

When either secret set is present, CI automatically sets `MSI_REQUIRE_TRUSTED_CERT=1` so `BuilderCostService.exe`, `buildercost_validator.exe`, and `BuilderCostStudio-1.2.8-x64.msi` must verify as `Status = Valid` (publicly trusted root) before upload.

What `buildercost-cli msi-build` guarantees:
1. Compiles Win32 `VERSIONINFO` + `favicon.ico` via Windows SDK `rc.exe`, links them into `BuilderCostService.exe` (`cargo rustc --release -p buildercost-launcher --bin BuilderCostService -- -C link-arg=...`), and verifies `IMAGE_SUBSYSTEM_WINDOWS_GUI == 2`.
2. Verifies all 24+ secret fields are strictly blank (`verify_blank_secret_defaults`).
3. Stages a clean, reproducible payload in `dist/msi-stage` — strictly excluding `.git`, `.venv`, `node_modules`, `.env`, `*.db*`, `*.pfx`, `*.key`, `*.pem`, `*.cmd`, `*.bat`, `*.ps1`, `*.py`, `*.cs`, and temporary files.
4. Authenticode-signs `BuilderCostService.exe` and `buildercost_validator.exe` (SHA-256 + RFC 3161 timestamp via Microsoft Artifact Signing, PFX, or Certificate Store), enforces `--require-trusted-cert` when enabled, and runs `verify_staged_executables_launchable` (`BuilderCostService.exe --check-only` + `buildercost_validator.exe`) so any Windows Smart App Control / Application Control (`os error 4551`) block fails closed before MSI compilation.
5. Explicitly enumerates & counts every file and directory into `dist/msi-gen/GeneratedPayload.wxs` with HKCU `RegistryValue` KeyPaths (zero ICE38 errors) and `<RemoveFolder On="uninstall" />` (zero ICE64 errors).
6. Compiles **`dist/msi/BuilderCostStudio-<Version>-x64.msi`** using `wix build -arch x64`, verifies the MSI `File` table row count matches the staged file count 1:1, verifies `MSIFASTINSTALL` skips VSS snapshots and shortcuts do not point to scripts, and runs `wix msi validate`.
7. Authenticode-signs the `.msi`, computes the `.sha256` checksum, and writes `BuilderCostStudio-<Version>-x64.manifest.json`.
