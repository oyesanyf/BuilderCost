---
name: buildercost-msi-fast-install
description: >-
  Use this skill whenever building, optimizing, troubleshooting, or auditing the
  BuilderCost Studio all-Rust Windows MSI installer (`installer/Product.wxs`,
  `crates/buildercost-cli/src/msi_build.rs`, `crates/buildercost-launcher/`,
  `lean_validator/lakefile.toml`).
---

# BuilderCost Studio Fast MSI Packaging & Install Runbook

Follow these invariants and steps whenever modifying or verifying the all-Rust Windows MSI package so installation stays fast (seconds, not minutes), ICE-clean, signed, and completely free of Python, Node.js, C#, or batch/PowerShell popup windows.

## Non-Negotiable Fast-Install & All-Rust Invariants

1. **Skip Multi-Minute VSS System Restore Snapshots (`MSIFASTINSTALL="7"`)**:
   - `installer/Product.wxs` MUST declare `<Property Id="MSIFASTINSTALL" Value="7" />`.
   - Bit `1` skips Windows System Restore VSS snapshot creation (while preserving MSI transactional rollback), bit `2` restricts costing to `FileCost`, and bit `4` reduces UI progress chatter.
   - `verify_msi_service_tables` in `crates/buildercost-cli/src/msi_build.rs` MUST fail closed if `(MSIFASTINSTALL & 1) == 0`.
2. **Fast Cabinet Extraction (`CompressionLevel="mszip"`)**:
   - Use `<MediaTemplate EmbedCab="yes" CompressionLevel="mszip" />` (DEFLATE) instead of LZX `high` for fast compression and install decompression.
3. **Strip Dead COFF Symbols from the Lean 4 Validator Binary**:
   - `lean_validator/lakefile.toml` MUST keep `moreLinkArgs = ["-s"]` on `[[lean_exe]] buildercost_validator`, cutting ~35 MB of dead symbol tables across Windows, Linux, and macOS.
4. **Pure All-Rust Runtime Payload (Zero Python/Node/C#/Batch Bloat)**:
   - `crates/buildercost-cli/src/msi_build.rs` stages ONLY the native GUI-subsystem `BuilderCostService.exe` (embedding `buildercost-server` + `buildercost-core`), `lean_validator/.lake/build/bin/buildercost_validator.exe` + Lean proof sources, `frontend/public` static assets, `backend/.env.example`, and documentation (`README.md`, `SECURITY.md`, `docs/*.md`).
   - Staging MUST forbid `.venv`, `node_modules`, `*.cs`, `*.cmd`, `*.bat`, `*.ps1`, `*.py`, `*.pyc`, `.env`, `*.db*`, `*.pfx`, `*.key`, `*.pem`, and non-blank secret defaults.
5. **Zero DOS/Console Windows & GUI Subsystem**:
   - `crates/buildercost-launcher/src/main.rs` MUST start with `#![cfg_attr(windows, windows_subsystem = "windows")]` (`IMAGE_SUBSYSTEM_WINDOWS_GUI == 2`).
   - Desktop and Start Menu shortcuts in `installer/Product.wxs` MUST invoke `[INSTALLFOLDER]BuilderCostService.exe --launch-shortcut` directly (never `.cmd`, `.bat`, or `.ps1` wrappers), and subprocesses MUST use `buildercost_core::process::command` (`CREATE_NO_WINDOW`).
6. **Never Delay Wizard Launch with Unconditional Legacy Cleanup**:
   - `UninstallLegacyPerUserMsi` MUST be gated by `<Property Id="LEGACY_PER_USER_INSTALLFOLDER">` (`HKCU\Software\BuilderCostStudio\InstallFolder` `RegistrySearch`), scheduled `After="AppSearch"` in both `InstallUISequence` and `InstallExecuteSequence` (so `AppSearch` populates the property first), and run `BuilderCostService.exe --uninstall-legacy-per-user`.
7. **Pre-Set `ROOTDRIVE=[WindowsVolume]` Before `CostInitialize` (Zero Drive-Scan Stalls)**:
   - `installer/Product.wxs` MUST declare `<SetProperty Id="ROOTDRIVE" Value="[WindowsVolume]" Before="CostInitialize" Sequence="both" Condition="NOT ROOTDRIVE" />`.
   - Windows Installer runs `CostInitialize` single-threaded inside `msiexec.exe`; if `ROOTDRIVE` is unset, `msiexec` sequentially probes every mapped/cloud drive letter and can stall for 2-3+ minutes on disconnected drives (e.g., MSI `Note: 1: 1336 2: 2 3: G:\`) during `"Computing space requirements"`. Pre-setting `ROOTDRIVE` eliminates this stall on fresh installs, silent installs, upgrades, and uninstalls, and `verify_msi_service_tables` MUST fail closed if `SetROOTDRIVE` is missing or not ordered before `CostInitialize`.
8. **Zero-Touch PATH & Secrets**:
   - Never add `<Environment Id="PATH" ...>` to WiX XML.
   - Verify all 24+ secret defaults are strictly blank before staging (`verify_blank_secret_defaults`).
9. **Windows 11 Smart App Control Public-CA Code Signing & Win32 `VERSIONINFO`**:
   - Windows 11 Smart App Control (`VerifiedAndReputablePolicyState = 1`, CodeIntegrity Event `3077`/`3118`) requires `Requested Signing Level = 2` (a **publicly trusted Authenticode Code Signing certificate**); unsigned or local self-signed executables fail with `0xc0e90002` (`os error 4551`) -> **MSI Error 1920** during `StartServices`.
   - Production releases MUST be signed with either **Microsoft Artifact Signing (Azure Trusted Signing)** (`--trusted-signing-endpoint` / `--trusted-signing-account` / `--trusted-signing-profile` or `AZURE_TRUSTED_SIGNING_*` env vars) OR a publicly trusted CA `.pfx`/cert store thumbprint (`--sign-pfx` / `MSI_SIGN_PFX_BASE64` / `--sign-thumbprint`) with `--require-trusted-cert` (`MSI_REQUIRE_TRUSTED_CERT=1`) so self-signed `UnknownError` fails closed.
   - `buildercost-cli msi-build` MUST compile Win32 `VERSIONINFO` (`ProductName`, `FileDescription`, `OriginalFilename = BuilderCostService.exe`, `FileVersion`) and `frontend/public/favicon.ico` via Windows SDK `rc.exe` + `cargo rustc -- -C link-arg=...` (avoiding unsigned `build.rs` build-script binaries), and MUST run `verify_staged_executables_launchable()` against staged signed binaries before `wix build`.

## Steps

1. Rebuild Lean 4 validator and verify stripped binary works:
   ```powershell
   $env:PATH = "$env:USERPROFILE\.elan\bin;$env:PATH"
   Push-Location lean_validator; lake build; Pop-Location
   ```
2. Build the release GUI-subsystem service binary and run all MSI/CLI/workspace tests:
   ```powershell
   cargo build --release -p buildercost-launcher
   cargo test --workspace
   ```
3. Build, ICE-validate, manifest, and Authenticode-sign the MSI locally:
   ```powershell
   cargo run -q -p buildercost-cli -- msi-build --output-dir dist/msi
   ```
4. Verify service & UI readiness (`BuilderCostService.exe --check-only`), inspect Windows Event Viewer (`MsiInstaller`), and verify live service status (`Get-Service BuilderCostStudio`).
