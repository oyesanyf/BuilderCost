# Architecture & End-to-End Pipeline Deep-Dive

This document explains **how BuilderCost Studio works internally**, from the moment a user drops a building diagram into the browser to the moment a Lean 4 certified cost breakdown is rendered and persisted.

---

## 1. High-Level Component Topology

BuilderCost Studio is composed of three decoupled runtime layers orchestrated by `start.py` (cross-platform Python) or `start.ps1` (Windows PowerShell):

```mermaid
sequenceDiagram
    autonumber
    participant Browser as Web UI (Browser)
    participant BFF as Node.js Express 5 BFF<br/>(frontend/server.js)
    participant API as FastAPI Backend<br/>(backend/app/main.py)
    participant Pool as ProcessPool / ThreadPool<br/>(parallel_runner.py)
    participant AI as Ollama / Paid AI<br/>(ai_providers.py)
    participant Price as Retailer Search & Benchmarks<br/>(pricing_engine.py / benchmarks.py)
    participant Lean as Lean 4 Validator<br/>(buildercost_validator)
    participant RL as Continuous RL Store<br/>(rl_memory.db)

    Browser->>BFF: POST /api/diagram/inspect (PDF / Image)
    BFF->>API: Stream multipart upload
    API->>Pool: Parallel sheet render + quality scoring + OCR/address scan
    Pool-->>API: Best floor-plan sheet + detected address + permit notes
    API-->>Browser: Pre-fill location, area & blueprint diagnostics

    Browser->>BFF: POST /api/estimate (Diagram + Location + Specs + Options)
    BFF->>API: Stream multipart request (up to 50 MB, 600s timeout)
    API->>RL: Select UCB1 extraction strategy & top replay lessons
    par Parallel Pre-Processing
        API->>Pool: Render & enhance poor-quality diagram
        API->>Price: Geocode location & compute current-year regional benchmarks
    end
    API->>AI: Stage 1 Vision description + Stage 2 JSON takeoff (with JSON repair)
    API->>Pool: Reconcile 15 CSI divisions, stamp Room Codes (RM-101..) onto plan
    API->>Price: Parallel multi-retailer live pricing & regional fallback
    API->>Pool: Aggregate exact integer-cent Low / Medium / High tiers
    API->>Lean: Parallel Lean 4 formal proof validation across all 3 tiers
    Lean-->>API: Pass/Fail + kernel-checked invariants
    API->>RL: Record RLVR trajectory & TD(0) benchmark signal
    API-->>Browser: Complete estimate + Room-Coded PNG + Lean 4 proofs
```

---

## 2. Layer-by-Layer Breakdown

### 2.1 Node.js Express 5 Web UI & BFF (`frontend/`)

- **Files**: `frontend/server.js`, `frontend/public/index.html`, `frontend/public/styles.css`, `frontend/public/app.js`, `frontend/public/favicon.*`
- **Streaming Reverse Proxy**:
  - Mounts `apiProxyMiddleware` on `/api` *before* any body parser so large multipart PDF/image uploads (up to 50 MB) stream directly to FastAPI with intact boundaries.
  - Configured with a `600,000 ms` (10-minute) timeout (`PROXY_TIMEOUT_MS`) to comfortably accommodate first-time local Ollama vision model warm-ups.
  - Clearly distinguishes `504 BACKEND_TIMEOUT` from `502 BACKEND_UNAVAILABLE`.
  - Strips `x-powered-by` and never logs request bodies or paid API keys.
- **Dynamic Port Binding**:
  - Reads `FRONTEND_PORT` (default `3000`). If the port is occupied (`EADDRINUSE` / `EACCES`) and `STRICT_PORT` is not set, automatically increments up to 100 ports and falls back to an OS ephemeral port (`0`), reporting the active bound port on `GET /healthz`.
- **Web UI Features**:
  - **Simple View / Full Controls**: Lets casual users enter only a plan + location while power users can tune every international construction dropdown, AI provider, and search API.
  - **Session Persistence (`localStorage`)**: Saves the active project configuration, theme settings, active estimate results, and a recent estimate history switcher (`buildercost_studio_session_v1`). **Paid provider API keys and custom search API keys are strictly excluded from storage.**
  - **Navigation & Ergonomics**: Clickable 5-step breadcrumb progress bar (`1. Diagram -> 2. Location & Specs -> 3. AI & Pricing -> 4. Estimate & Tiers -> 5. Certified Report`), Quick-Jump pills, **New / Clear** reset button, **Copy Summary**, **Export JSON / CSV**, **↑ Top** button, and **Print Certified Report**.
  - **Page Theme Settings Drawer**: Live switching across 5 architectural themes (**Daylight Blueprint**, **Midnight Slate**, **Warm Sand**, **Emerald Studio**, **High-Contrast Print**), 5 accent palettes, display density (Comfortable / Compact), text scale, and blueprint background grid toggle.

### 2.2 Multiprocess PDF Scanner, Poor-Image Enhancer & Address Detector (`backend/app/diagram_loader.py` & `parallel_runner.py`)

- **Shared Execution Pools (`parallel_runner.py`)**:
  - Initializes a shared `ProcessPoolExecutor` (sized to host CPU cores) for CPU-bound PDF rasterization, image upscaling/enhancement, and room-code rendering, alongside a high-concurrency `ThreadPoolExecutor` for I/O-bound web pricing queries, geocoding, and Lean 4 subprocess calls.
- **Multi-Page Permit-Set PDF Scanning**:
  - Uses `pypdfium2` to inspect all sheets in multi-page architectural permit sets (up to 50 MB), scoring each sheet's embedded text and visual density to automatically select the primary floor-plan sheet (while exposing sheet previews and letting the user override the page if desired).
  - Extracts embedded title-block metadata directly from PDF text layers: **residential street address**, **square footage** (upper / lower / total finished area), **building footprint & dimensions**, **story count**, and **permit-driven scope flags** (such as `NFPA 13D` residential sprinklers, brick veneer, poured basement walls/waterproofing, county DPIE permits, WSSC water/sewer tap fees, and licensed geotechnical soil certification).
- **Poor-Image Quality Scoring & Pre-Enhancement**:
  - Measures resolution, sharpness (Laplacian / high-frequency edge variance), contrast spread, and noise before passing images to Vision AI.
  - When quality falls below threshold, automatically applies upscale interpolation, autocontrast, unsharp masking, and denoising, returning before/after quality metrics and an `enhanced_diagram_data_url` for inspection.

### 2.3 Architectural Room Coding (`backend/app/room_coder.py`)

- Every identified room on the floor plan is assigned a deterministic architectural Room Code:
  - Main / Ground floor spaces: `RM-101`, `RM-102`, `RM-103`, ...
  - Upper floor spaces: `RM-201`, `RM-202`, ...
  - Lower / Basement spaces: `RM-001`, `RM-002`, ... (or sequential `RM-1xx`/`RM-2xx` by detected level)
- **Visual Stamping**: Draws high-contrast architectural callout badges (`RM-101`, `RM-102`, ...) directly onto the enhanced floor-plan image (`Pillow` vector-style pills with clean contrast halos) so every room on the drawing visually maps 1:1 to the **Room Code Schedule** table in the Web UI and printable Certified Report.

### 2.4 Two-Stage AI Extraction & Auto-Provisioning (`backend/app/ai_providers.py`, `ollama_provisioner.py`)

- **Local Ollama Auto-Provisioning (Default)**:
  - Inspects host RAM/VRAM and installed Ollama models (`GET /api/tags` + `POST /api/show`).
  - Automatically assigns three distinct roles:
    1. **Vision Model** (e.g., `moondream:latest` or installed multimodal model) for Stage 1 blueprint visual reading.
    2. **Reasoning Model** (e.g., `qwen2.5:7b` or installed 7B–12B model) for Stage 2 strict JSON bill-of-materials structuring.
    3. **Tool / Search Model** for query formulation and retailer quote parsing.
  - If Ollama is not installed on the machine, `start.py`, `start.ps1`, and `tool_provisioner.py` automatically install it (`winget` / `OllamaSetup.exe` on Windows, Homebrew / `Ollama-darwin.zip` on macOS, official `install.sh` on Linux), start `ollama serve`, and pull missing required models.
- **Stage 1 -> Stage 2 Extraction with JSON Repair**:
  - Stage 1 generates a detailed architectural narrative from the enhanced diagram + PDF text cues + RL replay lessons.
  - Stage 2 transforms the narrative into strict typed JSON (`building_summary`, `components`, `labor_hints`), automatically retrying with a targeted JSON-repair prompt if a model emits malformed syntax, and normalizing synonyms into the 15 canonical CSI categories.
- **Optional Paid Providers (`ai_providers.py`)**:
  - Supports **Google Gemini**, **OpenAI**, and **Anthropic** via direct HTTPS REST calls (no extra SDK bloat).
  - Enforces strict SSRF validation on optional custom Base URLs and never leaks API keys in errors or logs.

### 2.5 Full CSI Takeoff Reconciler & Build Spec Engine (`backend/app/build_spec.py`)

- Reconciles raw AI extractions against complete residential construction assemblies so critical cost drivers are never silently omitted (site clearing/excavation, foundation & waterproofing, structural shell/framing or masonry/RC, roofing, exterior envelope, windows & doors, MEP rough-ins & fixtures, mandatory fire protection where specified, insulation & drywall/ceilings, interior finishes, county/municipal permits, utility taps, geotech/engineering soft costs, and debris disposal).
- Respects all user-selected international construction dropdowns (e.g., sandcrete block & reinforced concrete columns/beams with steel rebar rods, POP vs. suspended ceilings, borehole & septic systems, solar inverter backups).

### 2.6 Integer-Cent Cost Aggregation, Lean 4 Proof & Certified Reporting (`backend/app/estimator.py`, `lean_bridge.py`, `report_verifier.py`)

- Converts all quantities to exact milli-units (`×1,000`), unit prices to exact integer cents (`×100`), and location/overhead multipliers to exact basis points (`×10,000`).
- Generates three complete, independently verified tiers (**Low / Economy**, **Medium / Standard**, **High / Premium**).
- Invokes the compiled Lean 4 validator (`buildercost_validator`) in parallel for all three tiers, attaching the exact Lean 4 proof output and theorem witness to every tier.
- On `POST /api/report/verify`, re-runs Lean 4 verification over the exact report payload and issues a **SHA-256 tamper-evident certificate** (`certificate_sha256`, UTC timestamp, Lean version, invariant checklist) embedded directly into the printable Executive Report.
