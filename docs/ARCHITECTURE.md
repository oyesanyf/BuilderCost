# Architecture & End-to-End Pipeline Deep-Dive

This document explains **how BuilderCost Studio works internally**, from the moment a user drops a building diagram into the browser to the moment a Lean 4 certified cost breakdown and 9-sheet Excel report are rendered and persisted.

---

## 1. High-Level Component Topology (100% Native Rust)

BuilderCost Studio compiles into a **single native GUI-subsystem binary** (`BuilderCostService.exe`, `crates/buildercost-launcher`) that acts as both the **`BuilderCostStudio`** Windows Service host and the interactive desktop shortcut launcher, directly embedding the Axum dual-listener HTTP/UI server (`crates/buildercost-server`) and the parallel estimation engine (`crates/buildercost-core`). There is **no Python `.venv`**, **no `pip install`**, **no Node.js `server.js`**, **no C#**, and **no `.cmd`/`.ps1` wrapper scripts** (guaranteeing zero DOS console windows).

```mermaid
sequenceDiagram
    autonumber
    participant Browser as Web UI (Browser)
    participant SVC as BuilderCostService.exe<br/>(Embedded Axum Dual-Listener Server)
    participant Pool as Rayon / Tokio Pools<br/>(parallel.rs)
    participant AI as Ollama / Paid AI<br/>(ai_providers.rs)
    participant Price as Retailer Search & Benchmarks<br/>(pricing_engine.rs / benchmarks.rs)
    participant Lean as Lean 4 Validator<br/>(buildercost_validator)
    participant RL as Continuous RL & SQLite WAL<br/>(rl_memory.db / buildercost.db)

    Browser->>SVC: POST /api/diagram/inspect (PDF / Image)
    SVC->>Pool: Parallel sheet render + quality scoring + address/permit scan
    Pool-->>SVC: Best floor-plan sheet + detected address + permit notes
    SVC-->>Browser: Pre-fill location, area & blueprint diagnostics

    Browser->>SVC: POST /api/estimate (Diagram + Location + Specs + Options)
    SVC->>RL: Select UCB1 extraction strategy & top replay lessons
    par Parallel Pre-Processing
        SVC->>Pool: Render & enhance poor-quality diagram
        SVC->>Price: Geocode location + fetch BLS/FRED macro series (tokio::join!)
    end
    SVC->>AI: Stage 1 Vision description + Stage 2 JSON takeoff (with JSON repair)
    SVC->>Pool: Reconcile 15 CSI divisions & apply international BuildSpec options
    SVC->>Price: Parallel multi-retailer live pricing & regional fallback
    SVC->>Pool: Aggregate exact integer-cent Low / Medium / High tiers
    par Parallel Verification & Room Coding
        SVC->>Lean: Parallel Lean 4 formal proof validation across all 3 tiers
        SVC->>Pool: Stamp Room Codes (RM-101..) onto enhanced PNG
    end
    Lean-->>SVC: Pass/Fail + kernel-checked invariants + SHA-256 certificate
    SVC->>RL: Record RLVR trajectory & TD(0) benchmark signal + save estimate
    SVC-->>Browser: Complete estimate + Room-Coded PNG + Lean 4 proofs
```

---

## 2. Layer-by-Layer Breakdown

### 2.1 Unified Service & Launcher (`crates/buildercost-launcher/`)

- **Files**: `src/main.rs`, `src/service.rs`, `src/runtime.rs`, `src/win_util.rs`, `src/logging.rs`
- **Zero DOS Console Popups**: `src/main.rs` declares `#![cfg_attr(windows, windows_subsystem = "windows")]` (`IMAGE_SUBSYSTEM_WINDOWS_GUI == 2`) on line 1, never calls `AllocConsole()`, writes `--check-only` / `--service-status` / CLI output cleanly when piped or attached to an existing parent console, launches URLs via Win32 `ShellExecuteExW` (validated strictly by `is_safe_loopback_http_url`), and spawns all child processes (`ollama serve`, `buildercost_validator`) through `buildercost_core::process::command` (`CREATE_NO_WINDOW`).
- **Windows Service & Job Object Lifecycle**:
  - Registers and runs Windows Service **`BuilderCostStudio`** (`services.msc`) via `windows-service`, reporting `ServiceState::Running` immediately so SCM never hits Error `1053`.
  - Assigns child processes to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so stopping the service tears down the entire process tree cleanly.
  - Writes rotating logs (`10 MB` segments `.1` / `.2`) to `%ProgramData%\BuilderCostStudio\logs\service.log` and atomic `runtime.json` (`frontend_url`, `backend_url`, ports, `pid`, `mode`).
- **Three-Step Shortcut Fallback (`--launch-shortcut` or interactive zero-arg launch)**:
  1. Probes live `/healthz` or running `BuilderCostStudio` service -> opens default browser immediately.
  2. If the Windows Service is stopped -> attempts `StartService` via SCM, waits for `/healthz`, opens browser.
  3. If non-admin or SCM start fails -> launches a detached user-space GUI session (`BuilderCostService.exe --console --no-open`) backed by `%LOCALAPPDATA%\BuilderCostStudio\data`, waits for `/healthz`, and opens browser.
- **Dynamic Port Binding**:
  - Uses `SO_EXCLUSIVEADDRUSE` on Windows to probe preferred ports (`8000` backend, `3000` frontend), scanning `+1..=100` and falling back to ephemeral port `0` unless `--strict-ports` is set.

### 2.2 Embedded Axum Dual-Listener Server & Static UI (`crates/buildercost-server/` & `frontend/public/`)

- **Files**: `crates/buildercost-server/src/lib.rs`, `frontend/public/{index.html,styles.css,app.js,favicon.ico}`
- **Zero-Hop Dual Router**:
  - `build_backend_router` serves all 22 `/api/*` endpoints on `backend_port` with origin-restricted CORS, a `64 MB` multipart body limit, and a `600`-second request timeout middleware (`504 BACKEND_TIMEOUT`).
  - `build_frontend_router` serves `GET /healthz`, mounts the exact same `/api/*` handlers directly in-process (eliminating BFF reverse-proxy hop timeouts), and serves `frontend/public/` via `tower_http::services::ServeDir`.
- **Web UI Features**:
  - **Simple View / Full Controls**, **5-step breadcrumb progress bar**, Quick-Jump pills, **New / Clear** reset, **Copy Summary**, **Export JSON / CSV / 9-Sheet `.xlsx`**, **Print Certified Report**, and **5 architectural themes** (`Daylight Blueprint`, `Midnight Slate`, `Warm Sand`, `Emerald Studio`, `High-Contrast Print`).
  - **`localStorage` Session Persistence**: Restores active config, themes, and estimates while strictly excluding paid AI and search API keys.

### 2.3 Native Rust PDF Scanner, Poor-Image Enhancer & Address Detector (`crates/buildercost-core/src/diagram_loader.rs` & `parallel.rs`)

- **Bounded Parallel Execution Pools (`parallel.rs`)**:
  - Uses `rayon` thread pools for CPU-bound PDF rasterization, image enhancement, and room-code rendering, paired with `tokio::sync::Semaphore`-bounded `spawn_blocking` I/O pools for SQLite, file I/O, and Lean 4 validator calls.
- **Multi-Page Permit-Set PDF Scanning**:
  - Uses pure-Rust `hayro` (PDF rendering) and `pdf-extract` (vector text extraction) to inspect all sheets in multi-page permit sets (up to 50 MB), score sheet density, select the primary floor-plan sheet, and extract embedded residential street addresses, area/story cues, and permit-driven drivers (`NFPA 13D`, brick veneer, basement waterproofing, county DPIE/WSSC/geotech fees).
- **Poor-Image Quality Scoring & Pre-Enhancement**:
  - Measures resolution, sharpness, contrast spread, and noise via `image` / `imageproc`, automatically upscaling/sharpening/autocontrasting blurry scans when needed.

### 2.4 Architectural Room Coding (`crates/buildercost-core/src/room_coder.rs`)

- Assigns deterministic architectural Room Codes (`RM-101`, `RM-102`, `RM-201`, ...) and stamps high-contrast callout badges directly onto the enhanced floor-plan PNG image so every drawing space maps 1:1 to the **Room Code Schedule** table in the Web UI, 9-sheet Excel report, and printable Certified Report.

### 2.5 Two-Stage AI Extraction & Auto-Provisioning (`crates/buildercost-core/src/ai_providers.rs`, `ollama_provisioner.rs`, `tool_provisioner.rs`)

- **Local Ollama Auto-Provisioning (Default)**:
  - Inspects runtime **free RAM/VRAM** (`sysinfo` + `nvidia-smi` via `CREATE_NO_WINDOW`) and installed Ollama models (`GET /api/tags` + `POST /api/show`), executes a live 1-token runner smoke probe (`verify_ollama_runner_health`), and assigns Vision, Reasoning, and Search roles.
  - Can install missing Ollama runtimes and pull missing models on demand without shell popups.
- **Stage 1 -> Stage 2 Extraction with JSON Repair**:
  - Stage 1 generates an architectural narrative from the enhanced plan + PDF text cues + RL replay lessons; Stage 2 produces typed JSON (`building_summary`, `components`, `labor_hints`) with automatic JSON-repair retry and 15-category CSI normalization.
- **Optional Paid Providers**:
  - Direct `reqwest` HTTPS integration for **Google Gemini**, **OpenAI**, and **Anthropic** with strict SSRF validation on custom Base URLs and automatic key redaction across errors and logs.

### 2.6 Full CSI Takeoff, Integer-Cent Estimator, Lean 4 Proof & 9-Sheet Excel (`build_spec.rs`, `estimator.rs`, `lean_bridge.rs`, `report_verifier.rs`, `excel_report.rs`)

- Reconciles raw AI takeoffs with regional benchmarks and international construction options (`build_spec.rs`), computes exact fixed-point integer-cent Low/Medium/High tiers (`estimator.rs`), proves all 3 tiers in parallel via `buildercost_validator` (`lean_bridge.rs`), issues canonical SHA-256 report certificates (`report_verifier.rs`), and generates the 9-sheet `.xlsx` workbook via `rust_xlsxwriter` (`excel_report.rs`).
