# BuilderCost Studio — Native Rust & Lean 4 AI Construction Cost Estimator

**BuilderCost Studio** is a **100% native Rust** full-stack, mathematically verified building construction cost estimator. Upload any architectural floor plan or multi-page permit set (`PDF`, `PNG`, `JPG`, or `WEBP`), and BuilderCost Studio will:

1. **Inspect & Enhance the Blueprint** — Automatically scores image quality, sharpens/upscales poor-quality scans, scans multi-page permit PDFs in parallel across CPU cores (`hayro` + `pdf-extract` + `imageproc`), detects embedded residential street addresses and permit-driven code items (e.g., `NFPA 13D` sprinklers, brick veneer, basement waterproofing, county DPIE/WSSC/geotech fees), and stamps architectural **Room Codes (`RM-101` .. `RM-2xx`)** directly onto the plan.
2. **Extract Components & Trades with Local or Cloud AI** — Auto-provisions local **Ollama** (installing Ollama automatically if absent on Windows, macOS, or Linux, and pulling hardware-appropriate **Vision**, **Reasoning**, and **Search** models), or optionally routes through paid providers (**Google Gemini**, **OpenAI**, **Anthropic**) whose keys are strictly blank by default and never stored on disk.
3. **Price Every Line Item Globally & Locally** — Queries live online retailers (`Home Depot`, `Lowe's`, `Menards`, `B&Q`, `Screwfix`, `RONA`, `Bunnings`, etc.) alongside **current-year auto-adapting regional construction benchmarks** (RSMeans / NAHB / Turner & Townsend / RLB), burdened trade labor rates (`1.52x`), 15 canonical CSI takeoff divisions, configurable international construction methods & systems, and 30+ independent display currencies.
4. **Formally Prove Arithmetic & Takeoff Accuracy in Lean 4** — Verifies every **Low (Economy)**, **Medium (Standard)**, and **High (Premium)** tier in parallel through a compiled **Lean 4 (`v4.36.0`)** formal validator (`BuilderCost.validateEstimate_sound`, zero `sorry`) using exact integer-cent arithmetic, exports **9-sheet** certified Excel workbooks via `rust_xlsxwriter`, and stamps printable executive reports with a tamper-evident **SHA-256 Lean 4 Certificate**.
5. **Continuously Learn via Reinforcement Learning (RL)** — Persists anonymized extraction & calibration trajectories in a local SQLite WAL store (`rl_memory.db`) using a **UCB1 extraction strategy bandit**, **experience-replay prompt lessons**, **TD(0) regional pricing calibration**, and **RLVR** rewards grounded in Lean 4 verification and real contractor feedback.

---

## System Architecture (All-Rust Native Stack)

Runtime, Windows Service, Web UI server, and developer/packaging CLI are all compiled native Rust with **zero Python `.venv`**, **zero `pip install`**, **zero Node.js `server.js`**, **zero C#**, and **zero `.cmd`/`.ps1` wrappers** (GUI subsystem `IMAGE_SUBSYSTEM_WINDOWS_GUI == 2` + `CREATE_NO_WINDOW` guarantees **zero DOS console popups**).

```mermaid
flowchart LR
    U["Developer / Estimator Browser"] -->|HTTP + Dynamic Port| SVC["BuilderCostService.exe<br/>(buildercost-launcher + embedded buildercost-server Axum)"]
    SVC -->|Static UI| UI["frontend/public/<br/>(HTML / CSS / App.js)"]
    SVC -->|"/api/* (22 REST Endpoints, 600s timeout)"| CORE["buildercost-core<br/>(Rayon + Tokio Parallel Engine)"]
    CORE -->|Rayon IO/CPU Pool| PDF["Native Rust PDF Scanner,<br/>Image Enhancer & Room Coder"]
    CORE -->|Local Default| OLL["Ollama Local Vision /<br/>Reasoning / Search Models"]
    CORE -.->|Optional Blank-by-Default| PAID["Gemini / OpenAI / Anthropic"]
    CORE -->|Async Reqwest| PRC["Live Retailer Search +<br/>Current-Year Global Benchmarks"]
    CORE -->|Hidden Subprocess JSON Stdin| LEAN["Lean 4 Formal Validator<br/>(buildercost_validator)"]
    CORE <--> RL["Continuous RL & SQLite WAL<br/>(buildercost.db + rl_memory.db)"]
```

### Rust Workspace Crates

| Crate | Binary / Role | Responsibilities |
| --- | --- | --- |
| `crates/buildercost-core` | Library (`buildercost_core`) | Diagram loading (`hayro`, `pdf-extract`, `image`, `imageproc`), room coding, AI providers, Ollama runner-health probing & provisioning, geocoding/FX, live pricing & benchmarks, 3-tier integer-cent estimator, Lean 4 bridge, canonical SHA-256 verifier, 9-sheet `rust_xlsxwriter` Excel export, SQLite WAL persistence, and Continuous RL |
| `crates/buildercost-server` | Library (`buildercost_server`) | Embedded Axum HTTP server (`build_backend_router`, `build_frontend_router`, `serve_dual_listeners`) serving `/healthz`, all 22 `/api/*` endpoints, CORS, 64 MB upload limits, 600s request timeout, and static `frontend/public/` assets |
| `crates/buildercost-launcher` | GUI Binary (`BuilderCostService.exe`) | Unified Windows Service (`BuilderCostStudio`) and desktop shortcut launcher (`#![cfg_attr(windows, windows_subsystem = "windows")]`) with Win32 Job Object teardown, 10 MB `service.log` rotation, atomic `runtime.json`, `SO_EXCLUSIVEADDRUSE` dynamic port selection, hidden `ollama serve` auto-start, and Win32 `ShellExecuteExW` browser launch |
| `crates/buildercost-cli` | CLI Binary (`buildercost-cli`) | Developer, packaging, and governance automation: `msi-build`, `ship`, `release-msi`, `verify-blank-secrets`, and `setup-branch-protection` |

---

## Key Capabilities

| Capability | Description | Documentation |
| --- | --- | --- |
| **Native Rust PDF & Poor-Image Enhancer** | Parallel multi-page PDF sheet scoring (`hayro` + `pdf-extract`), automatic contrast/denoise/upscale enhancement (`imageproc`), street-address & permit-note detection | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Architectural Room Coding** | Stamps unique codes (`RM-101`, `RM-102`, `RM-201`, ...) directly onto the enhanced plan image and renders a structured Room Code Schedule in the UI, 9-sheet `.xlsx`, and printable report | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Lean 4 Formal Verification** | Kernel-checked integer-cent, milli-quantity, and basis-point proofs across 15 CSI divisions with zero `sorry` and SHA-256 report certification | [docs/LEAN4_FORMAL_VERIFICATION.md](docs/LEAN4_FORMAL_VERIFICATION.md) |
| **Current-Year Global Benchmarks & Multi-Tier Pricing** | Auto-adapting annual cost escalation across US metros/suburbs and international cities (`USD`, `NGN`, `GBP`, `EUR`, `CAD`, `AUD`, `INR`, `GHS`, `KES`, `ZAR`, `AED`, `JPY`, etc.) with Low / Medium / High tiers | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **International Methods & Permit Dropdowns** | Concrete block / RC frame vs. timber / brick / steel, rebar rods for beams/slabs, gravel & sand, POP vs. suspended ceilings, roofing, doors/windows, plumbing/borehole/septic, electrical/solar, municipal permits, and debris collection | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **Continuous RL Engine** | Online UCB1 strategy selection, experience-replay extraction lessons, TD(0) location pricing calibration, contractor feedback loop, and JSONL RL export | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **Session Persistence, SQLite Revision History & Themes** | Automatic SQLite WAL persistence (`buildercost.db`) for saved estimates, full timestamped revision history with non-destructive restore (`Rev #1..#N`), global history timeline, agreement checkboxes, clickable 5-step breadcrumb bar, Quick-Jump pills, expandable views, and 5 architectural themes | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Dynamic Port Assignment & Instant Startup** | Automatic `SO_EXCLUSIVEADDRUSE` free-port reassignment whenever `8000` or `3000` is occupied, single GUI binary with embedded Axum server, and zero `.venv`/`npm` cold-start delays | [docs/INSTALLATION_AND_MSI.md](docs/INSTALLATION_AND_MSI.md) |
| **All-Rust Windows MSI Self-Contained Installer** | WiX v5 single-file `.msi` packaging `BuilderCostService.exe`, standalone `buildercost_validator.exe`, static `frontend/public/` assets, docs, and shortcuts with zero `.venv`, `node_modules`, C#, or `.cmd`/`.ps1` wrappers | [docs/INSTALLATION_AND_MSI.md](docs/INSTALLATION_AND_MSI.md) |
| **RAPTOR Security CI & Solo-Dev Governance** | Gitleaks, Semgrep (RAPTOR ruleset SARIF), `cargo-audit`, `cargo clippy --workspace --all-targets -- -D warnings`, CodeQL, Lean 4 zero-`sorry` gate, `@oyesanyf` CODEOWNERS, and `buildercost-cli` branch protection | [docs/SECURITY_AND_GOVERNANCE.md](docs/SECURITY_AND_GOVERNANCE.md) |

---

## Quick Start

### Option 1: Signed All-Rust Windows Service MSI Installer (Recommended for Windows)

1. Download **`BuilderCostStudio-1.2.9-x64.msi`** from [GitHub Releases](https://github.com/oyesanyf/BuilderCost/releases/latest) (or build it locally via `cargo run -q -p buildercost-cli -- msi-build --output-dir dist/msi`).
2. Double-click the `.msi`, check Accept, and click **Install** (with the Windows UAC Shield) — Windows **automatically prompts for Administrator elevation (UAC)** so you simply click **Yes**. It installs into `C:\Program Files\BuilderCost Studio`, registers and automatically starts the **`BuilderCostStudio`** Windows Service (`services.msc`) running `BuilderCostService.exe`, stores persistent SQLite data/logs in `C:\ProgramData\BuilderCostStudio`, and **automatically opens the Web UI in your default browser** with zero DOS console windows.
3. Anytime later, double-click the **BuilderCost Studio** Desktop or Start Menu shortcut (`BuilderCostService.exe --launch-shortcut`) to connect immediately to the running `BuilderCostStudio` Windows Service (or transparently start a local user session if non-admin). Manage the service via `services.msc` or uninstall cleanly from Windows Settings.

### Option 2: Run Directly from Source

```powershell
# Build and launch the native Rust dual-port server & open your default browser
cargo run --release -p buildercost-launcher -- --console

# Or build once and run the GUI-subsystem executable directly
cargo build --release -p buildercost-launcher
.\target\release\BuilderCostService.exe --launch-shortcut
```

#### Useful Launcher Flags (`BuilderCostService.exe`)

```powershell
# Use dynamic ephemeral ports automatically
.\target\release\BuilderCostService.exe --console --backend-port 0 --frontend-port 0

# Prefer custom ports (still falls back dynamically if busy unless --strict-ports is set)
.\target\release\BuilderCostService.exe --console --backend-port 8010 --frontend-port 3010

# Emit JSON installation/service/Lean/runtime diagnostics cleanly (zero console popup)
.\target\release\BuilderCostService.exe --check-only

# Start headless without auto-opening the browser
.\target\release\BuilderCostService.exe --console --no-open
```

---

## Paid AI Providers — Zero-Secret Guarantee

Local **Ollama** is always the default provider. Optional paid providers (**Google Gemini**, **OpenAI**, **Anthropic**) and optional search APIs (**Brave**, **Serper**, **Tavily**, **BLS**, **FRED**, **Census**, **Geoapify**, **OpenCage**, **ExchangeRate**, **1Build**, etc.) are **strictly blank (`""`) by default** across `crates/buildercost-core/src/config.rs`, `backend/.env.example`, and the Web UI:

- Paid API keys are **never** written to disk, `localStorage`, `sessionStorage`, cookies, RL databases, or server logs.
- Selecting a paid provider without an API key fails closed with `MISSING_PROVIDER_API_KEY`.
- Custom provider Base URLs are validated against SSRF rules (blocking loopback, link-local, RFC-1918 private networks, CGNAT, and cloud metadata IPs).

---

## Verification, Packaging & Shipping (`cargo` + `buildercost-cli`)

```powershell
# Run strict Clippy lints and full Rust workspace tests (core, server, launcher, CLI, parity)
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Verify all 24+ secret defaults remain strictly blank
cargo run -q -p buildercost-cli -- verify-blank-secrets

# Build Lean 4 formal validator from source (optional; prebuilt binary checked in)
cd lean_validator; lake build

# Build, ICE-validate, manifest & Authenticode-sign the all-Rust Windows MSI installer (WiX v5)
cargo run -q -p buildercost-cli -- msi-build --output-dir dist/msi

# Ship verified changes via solo-dev PR workflow or publish MSI to GitHub Releases
cargo run -q -p buildercost-cli -- ship --title "feat: ..."
cargo run -q -p buildercost-cli -- release-msi --version 1.2.9 --msi-dir dist/msi
cargo run -q -p buildercost-cli -- setup-branch-protection --verify-only
```

---

## Documentation Index

- **[Architecture & Pipeline Deep-Dive](docs/ARCHITECTURE.md)** — Full walkthrough of native Rust PDF/image processing, room coding, two-stage AI extraction, Rayon/Tokio parallel execution, embedded Axum server, session persistence, and Page Theme Settings.
- **[Lean 4 Formal Verification](docs/LEAN4_FORMAL_VERIFICATION.md)** — Integer-cent arithmetic invariants, 15 CSI divisions, `BuilderCost.validateEstimate_sound`, and SHA-256 report certification.
- **[Global Benchmarks, Pricing & Continuous RL](docs/BENCHMARKS_PRICING_AND_RL.md)** — Current-year escalation math, global city calibration, multi-tier Low/Medium/High pricing, international construction dropdowns, and the SQLite Continuous RL engine.
- **[API Reference](docs/API_REFERENCE.md)** — Complete REST endpoint contracts (`/healthz` + 22 `/api/*` endpoints), form parameters, 9-sheet Excel export, JSON schemas, and error codes.
- **[Installation, Dynamic Ports & Windows MSI Packaging](docs/INSTALLATION_AND_MSI.md)** — All-Rust `BuilderCostService.exe` service/shortcut architecture, WiX v5 MSI build workflow via `buildercost-cli`, zero-DOS-popup guarantees, and dynamic port conflict handling.
- **[Security Architecture, RAPTOR CI & Solo-Developer Governance](docs/SECURITY_AND_GOVERNANCE.md)** — Threat model, RAPTOR security workflow, CodeQL, Gitleaks, `cargo-audit`, and solo-developer `main` branch protection via `buildercost-cli`.
- **[Security Policy](SECURITY.md)** — Vulnerability reporting and security boundaries.

---

## Code signing & security verification

Every Windows release binary (`BuilderCostService.exe`, `buildercost_validator.exe`) and MSI installer (`BuilderCostStudio-<version>-x64.msi`) is **Authenticode SHA-256 + RFC 3161 timestamp signed** (supporting Microsoft Artifact Signing / Azure Trusted Signing and publicly trusted code-signing certificates), verified by automated GitHub Actions builds, Lean 4 formal proofs, RAPTOR/Semgrep, CodeQL, Gitleaks, and `cargo-audit`, and shipped with a per-file SHA-256 manifest.

### Maintainer governance
- **Authors, Committers, and Reviewers:** Repository owner (`@oyesanyf`) — all changes to `main` are submitted through pull requests verified by protected branch rules and automated CI security & formal-verification gates.
- **Release Approvals:** Repository owner (`@oyesanyf`) — every release artifact is built and verified via CI before publication.

### Privacy policy
This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

- Local AI extraction runs against loopback **Ollama** (`127.0.0.1:11434`) by default.
- Optional online market pricing, geocoding, FX, or cloud AI provider requests (`Gemini`, `OpenAI`, `Anthropic`, `OpenStreetMap Nominatim`, `FRED`, `BLS`, etc.) are sent only when explicitly requested or configured by the user; all paid API keys are strictly blank by default and are never persisted on disk or embedded in installers.
- When optional third-party services are invoked by the user, those requests are governed by the respective service providers' privacy policies.

---

## License

BuilderCost Studio is open-source software licensed under the **[MIT License](LICENSE)**.
