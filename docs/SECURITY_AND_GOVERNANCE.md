# Security Architecture, RAPTOR CI & Solo-Developer Governance

BuilderCost Studio is engineered with **defense-in-depth**, **strict zero-secret defaults**, **automated RAPTOR security scanning**, and **solo-developer repository governance**.

---

## 1. Application Security Controls

| Threat Vector | Mitigation Implemented in BuilderCost Studio |
| --- | --- |
| **API Key Leakage** | All paid AI (`Gemini`, `OpenAI`, `Anthropic`) and search (`Brave`, `Serper`, `Tavily`, `BLS`) keys default to `""` (`backend/app/config.py`, `backend/.env.example`, Web UI). Keys are strictly excluded from `localStorage`, disk persistence, SQLite RL memory, HTTP error payloads, and server logs. |
| **SSRF via Custom Provider Base URL** | Custom provider endpoints (`provider_base_url`) are strictly parsed and rejected (`400 INVALID_PROVIDER_BASE_URL`) for non-HTTP(S) schemes (`file://`, `ftp://`, `gopher://`), loopback, RFC-1918 private IPs, link-local / cloud metadata (`169.254.169.254`), and unapproved hosts. |
| **Malicious / Spoofed Diagram Uploads** | Uploaded files undergo magic-byte inspection, 50 MB size limits, Pillow decompression-bomb guards, and safe `pypdfium2` parsing — returning clean `400 INVALID_DIAGRAM` errors rather than crashes or memory exhaustion. |
| **Estimate / Report Tampering** | Every printed report is re-verified by the compiled **Lean 4 formal validator** (`POST /api/report/verify`) and stamped with a deterministic **SHA-256 certificate** over the canonical verified payload. |
| **Local Network Exposure** | Both FastAPI and Express bind exclusively to loopback (`127.0.0.1`) with explicit origin-restricted `CORS_ORIGINS` and `x-powered-by` disabled. |
| **Supply Chain / Dependency Risk** | Automated weekly **Dependabot** updates (`.github/dependabot.yml`) covering `pip` (`/backend`), `npm` (`/frontend`), and `github-actions`, paired with `pip-audit` and `npm audit --omit=dev --audit-level=high` in CI. |

---

## 2. RAPTOR Security Scans & CI Workflow (`.github/workflows/raptor-security-ci.yml`)

Every push to `main`, every pull request targeting `main`, and a weekly Monday `06:00 UTC` schedule runs four coordinated CI jobs:

1. **`RAPTOR Security Scan (Semgrep, Bandit, Gitleaks, SCA)`**
   - **Gitleaks** full-history secret scanning.
   - **Blank-Default Enforcement Test** asserting that all 14 paid AI / search API configuration fields remain strictly `""`.
   - **Semgrep SAST (RAPTOR Ruleset)** scanning Python and JavaScript against `p/default`, `p/python`, `p/javascript`, `p/owasp-top-ten`, and `p/secrets`, uploading SARIF results directly to the **GitHub Security → Code Scanning** tab.
   - **Bandit Python SAST** with a hard **High-severity gate** across `backend/app` and `start.py`.
   - **`pip-audit`** and **`npm audit --omit=dev --audit-level=high`** software composition analysis.
   - **Optional Full RAPTOR Container Scan** (`danielcuthbert/raptor:latest` via `workflow_dispatch` toggle `run_raptor_container: true`).
2. **`CodeQL SAST (python)` & `CodeQL SAST (javascript-typescript)`**
   - Runs GitHub's `security-extended` CodeQL query suite across both backend and frontend codebases.
3. **`Lean 4 Formal Verification & Backend Security Tests`**
   - Hard gate rejecting any `sorry` statement in `lean_validator/`.
   - Installs Lean `v4.36.0`, compiles `buildercost_validator`, installs frontend & backend dependencies, and executes the full pytest suite (Lean 4 formal soundness, SSRF/upload security regressions, Ollama/paid-provider isolation, pricing/geo, Continuous RL, benchmarks, room coding, and dynamic port assignment).
4. **`Build Windows MSI Installer Artifact`**
   - Compiles the standalone Windows `buildercost_validator.exe` on `windows-latest`, bundles `frontend/node_modules`, backend, launchers, and docs into **`BuilderCostStudio-1.0.0-x64.msi`** using WiX Toolset v5, generates a `.sha256` checksum, and uploads both as a downloadable GitHub Actions Artifact.

---

## 3. Solo-Developer Repository Governance & Branch Protection

BuilderCost Studio is configured specifically for a **single solo owner (`@oyesanyf`)**:

- **Sole Code Ownership (`.github/CODEOWNERS`)**:
  - Assigns `@oyesanyf` as the sole required owner across `*`, `/.github/`, `/lean_validator/`, `/backend/`, `/frontend/`, `/installer/`, and `/docs/`.
- **Solo-Developer Main Branch Ruleset (`.github/rulesets/main-solo-dev.json`)**:
  - Protects `refs/heads/main`.
  - **Blocks branch deletion** and **blocks force-pushes** (`non_fast_forward`).
  - Enforces **linear commit history**.
  - Requires **passing RAPTOR Security Scan, CodeQL (Python & JS/TS), and Lean 4 Formal Verification status checks**.
  - Sets `required_approving_review_count: 0` with **Repository Admin (`@oyesanyf`) bypass** so the solo owner is **never deadlocked waiting for an external second reviewer**, while third parties cannot push or merge unverified code.
- **One-Command Python Governance Setup (`scripts/setup_solo_branch_protection.py`, no `gh` CLI needed)**:
  ```powershell
  # Uses Git Credential Manager (or GH_TOKEN) + GitHub REST API directly
  python scripts/setup_solo_branch_protection.py
  ```
  Automatically verifies sole-owner `@oyesanyf` collaborator access, enables GitHub Actions PR approval permissions, enables Dependabot vulnerability alerts & automated security fixes, applies the `.github/rulesets/main-solo-dev.json` Repository Ruleset, and enables classic `main` branch protection.
- **Automated Solo-Developer PR Shipping (`scripts/solo_pr_ship.py` & `.github/workflows/auto-review-bot.yml`)**:
  ```powershell
  python scripts/solo_pr_ship.py --title "feat: ..."
  ```
  Creates a `pr/solo-*` branch, opens a PR against protected `main`, verifies security invariants via `auto-review-bot.yml` (blocking binaries, `.env`, `.db`, private keys, Lean 4 `sorry`, and unsafe workflow permissions), waits for RAPTOR & Lean 4 checks, and squash-merges cleanly.
- **Always-On Automatic Post-Commit Hook (`.githooks/post-commit`)**:
  ```powershell
  git config core.hooksPath .githooks
  ```
  Once enabled (configured automatically in this workspace), **every `git commit` on `main` automatically invokes `scripts/solo_pr_ship.py`** to branch to `pr/solo-*`, open a Pull Request, run `auto-review-bot.yml` + `raptor-security-ci.yml` (Semgrep, Bandit, Gitleaks, CodeQL, Lean 4 proofs & 75 tests, Windows MSI build), squash-merge into protected `main`, delete the feature branch, and sync local `main`.
- **GitHub Release MSI Publishing (`scripts/upload_msi_release.py`)**:
  ```powershell
  python scripts/upload_msi_release.py --version 1.0.0
  ```
  Publishes `BuilderCostStudio-1.0.0-x64.msi` and its `.sha256` checksum directly to GitHub Releases.
- **Access Control Verification**:
  - Confirm under **Settings → Collaborators** that zero external collaborators have write/admin access, ensuring only `@oyesanyf` can commit, merge, or administer `BuilderCost`.
