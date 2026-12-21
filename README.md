# BuilderCost Studio — AI & Lean 4 Construction Cost Estimator

**BuilderCost Studio** is a full-stack, mathematically verified building construction cost estimator. Upload any architectural floor plan or multi-page permit set (`PDF`, `PNG`, `JPG`, or `WEBP`), and BuilderCost Studio will:

1. **Inspect & Enhance the Blueprint** — Automatically scores image quality, sharpens/upscales poor-quality scans, scans multi-page permit PDFs in parallel across CPU cores to locate the primary floor plan, detects embedded residential street addresses and permit-driven code items (e.g., `NFPA 13D` sprinklers, brick veneer, basement waterproofing, county DPIE/WSSC/geotech fees), and stamps architectural **Room Codes (`RM-101` .. `RM-2xx`)** directly onto the plan.
2. **Extract Components & Trades with Local or Cloud AI** — Auto-provisions local **Ollama** (installing Ollama automatically if absent on Windows, macOS, or Linux, and pulling hardware-appropriate **Vision**, **Reasoning**, and **Search** models), or optionally routes through paid providers (**Google Gemini**, **OpenAI**, **Anthropic**) whose keys are strictly blank by default and never stored on disk.
3. **Price Every Line Item Globally & Locally** — Queries live online retailers (`Home Depot`, `Lowe's`, `Menards`, `B&Q`, `Screwfix`, `RONA`, `Bunnings`, etc.) alongside **current-year auto-adapting regional construction benchmarks** (RSMeans / NAHB / Turner & Townsend / RLB), burdened trade labor rates (`1.52×`), 15 canonical CSI takeoff divisions, configurable international construction methods & systems, and 30+ independent display currencies.
4. **Formally Prove Arithmetic & Takeoff Accuracy in Lean 4** — Verifies every **Low (Economy)**, **Medium (Standard)**, and **High (Premium)** tier through a compiled **Lean 4 (`v4.36.0`)** formal validator (`BuilderCost.validateEstimate_sound`, zero `sorry`) using exact integer-cent arithmetic, and stamps printable executive reports with a tamper-evident **SHA-256 Lean 4 Certificate**.
5. **Continuously Learn via Reinforcement Learning (RL)** — Persists anonymized extraction & calibration trajectories in a local SQLite WAL store (`backend/data/rl_memory.db`) using a **UCB1 extraction strategy bandit**, **experience-replay prompt lessons**, **TD(0) regional pricing calibration**, and **RLVR** rewards grounded in Lean 4 verification and real contractor feedback.

---

## System Architecture

```mermaid
flowchart LR
    U["Developer / Estimator Browser"] -->|HTTP + Dynamic Port| UI["Node.js Express 5 Web UI & BFF<br/>(frontend/server.js)"]
    UI -->|"/api/* Stream Proxy (600s timeout)"| API["Python FastAPI Backend<br/>(backend/app/main.py)"]
    API -->|ProcessPoolExecutor| PDF["Multiprocess PDF Scanner,<br/>Image Enhancer & Room Coder"]
    API -->|Local Default| OLL["Ollama Local Vision /<br/>Reasoning / Search Models"]
    API -.->|Optional Blank-by-Default| PAID["Gemini / OpenAI / Anthropic"]
    API -->|ThreadPoolExecutor| PRC["Live Retailer Search +<br/>Current-Year Global Benchmarks"]
    API -->|Subprocess JSON Stdin| LEAN["Lean 4 Formal Validator<br/>(buildercost_validator)"]
    API <--> RL["Continuous RL Engine<br/>(SQLite WAL: UCB1 + TD(0))"]
```

---

## Key Capabilities

| Capability | Description | Documentation |
| --- | --- | --- |
| **Multiprocess PDF & Poor-Image Enhancer** | Parallel multi-page PDF sheet scoring (`pypdfium2` + `Pillow`), automatic contrast/denoise/upscale enhancement, street-address & permit-note detection | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Architectural Room Coding** | Stamps unique codes (`RM-101`, `RM-102`, `RM-201`, ...) directly onto the enhanced plan image and renders a structured Room Code Schedule in the UI and printable report | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Lean 4 Formal Verification** | Kernel-checked integer-cent, milli-quantity, and basis-point proofs across 15 CSI divisions with zero `sorry` and SHA-256 report certification | [docs/LEAN4_FORMAL_VERIFICATION.md](docs/LEAN4_FORMAL_VERIFICATION.md) |
| **Current-Year Global Benchmarks & Multi-Tier Pricing** | Auto-adapting annual cost escalation across US metros/suburbs and international cities (`USD`, `NGN`, `GBP`, `EUR`, `CAD`, `AUD`, `INR`, `GHS`, `KES`, `ZAR`, `AED`, `JPY`, etc.) with Low / Medium / High tiers | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **International Methods & Permit Dropdowns** | Concrete block / RC frame vs. timber / brick / steel, rebar rods for beams/slabs, gravel & sand, POP vs. suspended ceilings, roofing, doors/windows, plumbing/borehole/septic, electrical/solar, municipal permits, and debris collection | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **Continuous RL Engine** | Online UCB1 strategy selection, experience-replay extraction lessons, TD(0) location pricing calibration, contractor feedback loop, and JSONL RL export | [docs/BENCHMARKS_PRICING_AND_RL.md](docs/BENCHMARKS_PRICING_AND_RL.md) |
| **Session Persistence, Navigation & Themes** | Automatic `localStorage` session restore (strictly excluding paid API keys), recent estimate history switcher, clickable 5-step breadcrumb bar, Quick-Jump pills, **New / Clear** reset, and 5 architectural themes + 5 accent presets | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| **Dynamic Port Assignment & Auto-Provisioning** | Automatic free-port reassignment whenever `8000` or `3000` is occupied, plus one-command installation of Python `.venv`, Node modules, Lean 4 binary, and Ollama | [docs/INSTALLATION_AND_MSI.md](docs/INSTALLATION_AND_MSI.md) |
| **Windows MSI Self-Contained Installer** | WiX v5 single-file `.msi` packaging backend, Node.js UI + bundled `node_modules`, prebuilt standalone `buildercost_validator.exe`, launchers, icons, docs, and shortcuts | [docs/INSTALLATION_AND_MSI.md](docs/INSTALLATION_AND_MSI.md) |
| **RAPTOR Security CI & Solo-Dev Governance** | Gitleaks, Semgrep (RAPTOR ruleset SARIF), Bandit, `pip-audit`, `npm audit`, CodeQL, Lean 4 zero-`sorry` gate, `@oyesanyf` CODEOWNERS, and solo-developer branch protection | [docs/SECURITY_AND_GOVERNANCE.md](docs/SECURITY_AND_GOVERNANCE.md) |

---

## Quick Start

### Option 1: Signed Windows Service MSI Installer (Recommended for Windows)

1. Download **`BuilderCostStudio-1.2.1-x64.msi`** from [GitHub Releases](https://github.com/oyesanyf/BuilderCost/releases/latest) (or build it locally via `python installer/build_msi.py`).
2. Double-click the `.msi`, check Accept, and click **Install** (with the Windows UAC Shield) — Windows **automatically prompts for Administrator elevation (UAC)** so you simply click **Yes**. It installs into `C:\Program Files\BuilderCost Studio`, registers and automatically starts the **`BuilderCostStudio`** Windows Service (`services.msc`), stores persistent SQLite data/logs in `C:\ProgramData\BuilderCostStudio`, and **automatically opens the Web UI in your default browser** once startup finishes.
3. Anytime later, double-click the **BuilderCost Studio** Desktop or Start Menu shortcut to connect immediately to the running `BuilderCostStudio` Windows Service in your browser. Manage the service via `services.msc` or uninstall cleanly from Windows Settings.

### Option 2: Run Directly from Source

```powershell
# Cross-platform Python launcher (stdlib only — auto-provisions all tools & dynamically assigns free ports)
python start.py

# Or Windows PowerShell 5.1 launcher
.\start.ps1
```

#### Useful Launcher Flags

```powershell
# Use dynamic ephemeral ports automatically
python start.py --backend-port 0 --frontend-port 0

# Prefer custom ports (still falls back dynamically if busy unless --strict-ports is set)
python start.py --backend-port 8010 --frontend-port 3010

# Verify/provision all local dependencies without starting servers
python start.py --check-only

# Start headless without auto-opening the browser
python start.py --no-open
```

---

## Paid AI Providers — Zero-Secret Guarantee

Local **Ollama** is always the default provider. Optional paid providers (**Google Gemini**, **OpenAI**, **Anthropic**) and optional search APIs (**Brave**, **Serper**, **Tavily**, **BLS**) are **strictly blank (`""`) by default** across `backend/app/config.py`, `backend/.env.example`, and the Web UI:

- Paid API keys are **never** written to disk, `localStorage`, `sessionStorage`, cookies, RL databases, or server logs.
- Selecting a paid provider without an API key fails closed with `MISSING_PROVIDER_API_KEY`.
- Custom provider Base URLs are validated against SSRF rules (blocking loopback, link-local, RFC-1918 private networks, and cloud metadata IPs).

---

## Verification & Automated Tests

```powershell
# Run full automated backend, Lean 4, RL, benchmark, dynamic-port & security test suite
.\backend\.venv\Scripts\python.exe -m pytest tests -v

# Build Lean 4 formal validator from source
cd lean_validator; lake build

# Build self-contained Windows MSI installer (requires WiX Toolset v5)
.\installer\build-msi.ps1
```

---

## Documentation Index

- **[Architecture & Pipeline Deep-Dive](docs/ARCHITECTURE.md)** — Full walkthrough of PDF/image processing, room coding, two-stage AI extraction, multiprocess execution, BFF proxy, session persistence, and Page Theme Settings.
- **[Lean 4 Formal Verification](docs/LEAN4_FORMAL_VERIFICATION.md)** — Integer-cent arithmetic invariants, 15 CSI divisions, `BuilderCost.validateEstimate_sound`, and SHA-256 report certification.
- **[Global Benchmarks, Pricing & Continuous RL](docs/BENCHMARKS_PRICING_AND_RL.md)** — Current-year escalation math, global city calibration, multi-tier Low/Medium/High pricing, international construction dropdowns, and the SQLite Continuous RL engine.
- **[API Reference](docs/API_REFERENCE.md)** — Complete REST endpoint contracts, form parameters, JSON schemas, and error codes.
- **[Installation, Dynamic Ports & Windows MSI Packaging](docs/INSTALLATION_AND_MSI.md)** — MSI architecture, WiX v5 build workflow, auto-provisioning steps, and port conflict handling.
- **[Security Architecture, RAPTOR CI & Solo-Developer Governance](docs/SECURITY_AND_GOVERNANCE.md)** — Threat model, RAPTOR security workflow, CodeQL, Gitleaks, and solo-developer `main` branch protection.
- **[Security Policy](SECURITY.md)** — Vulnerability reporting and security boundaries.
