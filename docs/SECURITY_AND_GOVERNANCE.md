# Security Architecture, RAPTOR CI & Solo-Developer Governance

BuilderCost Studio is engineered with **defense-in-depth**, **strict zero-secret defaults**, **pure native Rust process isolation**, **automated RAPTOR security scanning**, and **solo-developer repository governance**.

---

## 1. Application Security Controls

| Threat Vector | Mitigation Implemented in BuilderCost Studio |
| --- | --- |
| **API Key Leakage** | All 24 optional paid AI (`Gemini`, `OpenAI`, `Anthropic`), search, geocoding, FX, and macro fields default to `""` (`crates/buildercost-core/src/config.rs`, `backend/.env.example`, Web UI). Keys are strictly excluded from `localStorage`, disk persistence, SQLite RL memory, HTTP error payloads, and server logs. |
| **SSRF via Custom Provider Base URL** | Custom provider endpoints (`ai_base_url`) are strictly parsed and rejected (`400 INVALID_PROVIDER_BASE_URL`) for non-HTTP(S) schemes (`file://`, `ftp://`, `gopher://`), credentials in URLs, loopback, RFC-1918 private IPs, link-local / cloud metadata (`169.254.169.254`, `fe80::/10`), CGNAT, and IPv4-mapped IPv6 addresses. |
| **Malicious / Spoofed Diagram Uploads** | Uploaded files undergo magic-byte inspection, 50 MB size limits, decompression-bomb pixel guards, and safe pure-Rust `hayro` / `pdf-extract` / `image` decoding — returning clean `400 INVALID_DIAGRAM_FILE` or `413 DIAGRAM_TOO_LARGE` errors. |
| **Command / Shell Injection & Popup Windows** | All subprocesses go exclusively through `buildercost_core::process::command` / `tokio_command` (enforced by static test `audit_no_raw_command_new_outside_process_rs`) with `CREATE_NO_WINDOW = 0x08000000`, `BuilderCostService.exe` uses `windows_subsystem = "windows"` (`Subsystem == 2`), and browser launches validate safe loopback URLs before Win32 `ShellExecuteExW`. |
| **Estimate / Report Tampering & Excel Formula Injection** | Every tier is proved by Lean 4 (`BuilderCost.validateEstimate_sound`), reports are SHA-256 certified (`POST /api/report/verify`), and 9-sheet `.xlsx` exports sanitize leading `=`, `+`, `-`, `@`, `\t`, `\r` formula characters (CWE-1236). |
| **Local Network Exposure** | `buildercost-server` binds exclusively to loopback (`127.0.0.1`) with explicit origin-restricted CORS and `SO_EXCLUSIVEADDRUSE`. |
| **Supply Chain / Dependency Risk** | Automated weekly **Dependabot** updates (`.github/dependabot.yml`) covering `cargo` and `github-actions`, paired with `cargo-audit` and `cargo clippy --workspace --all-targets -- -D warnings` in CI. |

---

## 2. RAPTOR Security Scans & CI Workflow (`.github/workflows/raptor-security-ci.yml`)

Every push to `main`, every pull request targeting `main`, and a weekly schedule runs coordinated CI verification:

1. **`RAPTOR Security Scan (Semgrep, Gitleaks, Cargo Audit)`**
   - **Gitleaks** full-history secret scanning.
   - **Blank-Default Enforcement** via `cargo run -q -p buildercost-cli -- verify-blank-secrets`.
   - **Semgrep SAST (RAPTOR Ruleset)** uploading SARIF results directly to **GitHub Security -> Code Scanning**.
   - **`cargo-audit`** Rust advisory database SCA check.
2. **`CodeQL SAST`**
   - Runs GitHub's `security-extended` CodeQL query suite.
3. **`Lean 4 Formal Verification & Rust Workspace Clippy / Test Suite`**
   - Hard gate rejecting any `sorry` statement in `lean_validator/`.
   - Compiles `buildercost_validator`, runs `cargo clippy --workspace --all-targets -- -D warnings`, and executes `cargo test --workspace`.
4. **`Build Windows MSI Installer Artifact`**
   - Builds `buildercost_validator.exe` and `BuilderCostService.exe` (`IMAGE_SUBSYSTEM_WINDOWS_GUI == 2`), runs `cargo run -q -p buildercost-cli -- msi-build --output-dir dist/msi`, executes a live elevated Windows Service install/health/uninstall E2E verification, and uploads `.msi`, `.sha256`, `.manifest.json`, and `.cer` artifacts.

---

## 3. Solo-Developer Repository Governance & Branch Protection (`buildercost-cli`)

BuilderCost Studio is configured specifically for a **single solo owner (`@oyesanyf`)**:

- **Sole Code Ownership (`.github/CODEOWNERS`)**:
  - Assigns `@oyesanyf` as the sole required owner across the repository.
- **Solo-Developer Main Branch Ruleset (`.github/rulesets/main-solo-dev.json`)**:
  - Protects `refs/heads/main`, blocks branch deletion and force-pushes, enforces linear history, requires passing CI checks, and grants admin bypass (`@oyesanyf`) so the solo owner is never deadlocked.
- **Native Rust Governance & Shipping Commands**:
  ```powershell
  # Verify blank secrets
  cargo run -q -p buildercost-cli -- verify-blank-secrets

  # Audit or apply solo-developer GitHub branch protection & rulesets
  cargo run -q -p buildercost-cli -- setup-branch-protection --verify-only

  # Ship changes via solo-developer PR workflow (auto-review-bot.yml + CI checks + squash merge)
  cargo run -q -p buildercost-cli -- ship --title "feat: ..."

  # Publish signed MSI installer, SHA-256, manifest, and .cer to GitHub Releases
  cargo run -q -p buildercost-cli -- release-msi --version 1.2.4 --msi-dir dist/msi
  ```
- **Always-On Automatic Post-Commit Hook (`.githooks/post-commit`)**:
  - Configured via `git config core.hooksPath .githooks` to ship commits through the PR bot + RAPTOR + Lean 4 + Rust CI gates automatically.
