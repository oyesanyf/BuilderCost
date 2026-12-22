---
name: buildercost-msi-fast-install
description: >-
  Use this skill whenever building, optimizing, troubleshooting, or auditing the
  BuilderCost Studio Windows MSI installer (`installer/Product.wxs`, `installer/build_msi.py`,
  `installer/service/BuilderCostService.cs`, `lean_validator/lakefile.toml`).
---

# BuilderCost Studio Fast MSI Packaging & Install Runbook

Follow these invariants and steps whenever modifying or verifying the Windows MSI package so installation stays fast (seconds, not minutes), ICE-clean, signed, and safe on Windows.

## Non-Negotiable Fast-Install & Safety Invariants

1. **Skip Multi-Minute VSS System Restore Snapshots (`MSIFASTINSTALL="7"`)**:
   - `installer/Product.wxs` MUST declare `<Property Id="MSIFASTINSTALL" Value="7" />`.
   - Bit `1` skips Windows System Restore VSS snapshot creation (which can stall `msiexec` for 3-6+ minutes under disk load while MSI transactional rollback stays active), bit `2` restricts costing to `FileCost`, and bit `4` reduces UI progress chatter.
   - `verify_msi_service_tables()` in `installer/build_msi.py` MUST fail closed if `(MSIFASTINSTALL & 1) == 0`.
2. **Fast Cabinet Extraction (`CompressionLevel="mszip"`)**:
   - Use `<MediaTemplate EmbedCab="yes" CompressionLevel="mszip" />` (DEFLATE) instead of LZX `high` for 3-5x faster decompression during install and faster MSI builds.
3. **Strip Dead COFF Symbols from the Lean 4 Validator Binary**:
   - `lean_validator/lakefile.toml` MUST keep `moreLinkArgs = ["-s"]` on `[[lean_exe]] buildercost_validator`, cutting ~35 MB of dead symbol tables across Windows, Linux, and macOS.
4. **Prune Non-Runtime `frontend/node_modules` Bloat Before Packing**:
   - `installer/build_msi.py` MUST exclude non-runtime `node_modules` directories (`test`, `tests`, `__tests__`, `.github`, `docs`, `example`, `examples`, `.bin`, `.cache`) and non-runtime files (`*.md`, `*.yml`, `*.ts`, `*.map`, `.eslintrc*`, `.nycrc`, `.editorconfig`, `Makefile`) while preserving all runtime `.js`/`.cjs`/`.mjs`/`.json` and `LICENSE*` files and zero ghost empty directories.
5. **Never Delay Wizard Launch with Unconditional Legacy Cleanup**:
   - `UninstallLegacyPerUserMsi` MUST be gated by `<Property Id="LEGACY_PER_USER_INSTALLFOLDER">` (`HKCU\Software\BuilderCostStudio\InstallFolder` `RegistrySearch`) so fresh installs and v1.2+ upgrades never extract `LegacyCleanupExe` or boot `.NET` before `WelcomeEulaDlg`.
6. **Zero-Touch PATH & Secrets**:
   - Never add `<Environment Id="PATH" ...>` to WiX XML.
   - Never stage `.env`, `*.db*`, `*.pfx`, `*.key`, `*.pem`, `*.pyc`, or non-blank API key defaults.

## Steps

1. Rebuild Lean 4 validator and verify stripped binary works:
   ```powershell
   $env:PATH = "$env:USERPROFILE\.elan\bin;$env:PATH"
   Push-Location lean_validator; lake build; Pop-Location
   ```
2. Run MSI unit and regression tests:
   ```powershell
   pytest tests/test_msi_packaging.py -v
   ```
3. Build, ICE-validate, and sign the MSI locally (or via Windows CI):
   ```powershell
   python installer/build_msi.py --output-dir dist/msi
   ```
4. Verify fast-install telemetry in Windows Event Viewer (`Application` log, provider `MsiInstaller` — confirm zero `System Restore` Event `8194` stalls) and check live service status (`Get-Service BuilderCostStudio`).
