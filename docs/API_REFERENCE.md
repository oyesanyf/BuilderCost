# HTTP API Reference

BuilderCost Studio exposes a clean REST API from FastAPI (`backend/app/main.py`) proxied seamlessly at `/api/*` through the Node.js Express 5 BFF (`frontend/server.js`).

> **Base URL**:
> - Through the Web UI / BFF (recommended): `http://127.0.0.1:<frontend_port>/api/...` (default `3000`, dynamically reassigned if busy)
> - Direct FastAPI backend: `http://127.0.0.1:<backend_port>/api/...` (default `8000`, dynamically reassigned if busy)
> - Interactive OpenAPI / Swagger UI: `http://127.0.0.1:<backend_port>/docs`

---

## 1. Health & Runtime Provisioning

### `GET /healthz` (Node.js Web UI / BFF)
Returns the live bound UI port and upstream backend URL.
```json
{
  "status": "ok",
  "port": 3000,
  "backend_url": "http://127.0.0.1:8000"
}
```

### `GET /api/health`
Returns backend health, Lean 4 readiness, execution pool mode, and active provider readiness.

### `GET /api/tools/status`
Inspects all local runtime dependencies without modifying the system:
- `python_env` (`ready`, `python_version`, `missing_packages`)
- `node_frontend` (`ready`, `node_version`, `node_modules_present`)
- `lean4` (`ready`, `elan_installed`, `lean_version`, `validator_binary_built`, `binary_path`)
- `ollama_service` (`ready`, `binary_found`, `reachable`, `base_url`)
- `ollama_models` (`ready`, `selected_vision_model`, `selected_reasoning_model`, `selected_search_model`, `missing_required_roles`)
- `overall_ready`

### `POST /api/tools/provision`
Idempotently provisions any missing runtime or model:
```json
{
  "auto_install": true,
  "auto_start_ollama": true,
  "auto_pull_models": true,
  "build_lean": true
}
```

### `GET /api/providers/status`
Returns public configuration status for local **Ollama** and optional paid providers (**Gemini**, **OpenAI**, **Anthropic**). Never returns API key strings or prefixes.

---

## 2. Benchmarks & Blueprint Pre-Inspection

### `GET /api/benchmarks`
Query current-year auto-adapting regional construction benchmarks.

| Query Param | Type | Default | Description |
| --- | --- | --- | --- |
| `location` | string | `"United States"` | City, state/region, or country (e.g., `"Lanham, MD"`, `"Lagos, Nigeria"`, `"London, UK"`) |
| `year` | int | Current UTC year | Target benchmark year for automatic annual escalation |

Returns regional hard-cost bands (`low_usd_per_sqft`, `medium_usd_per_sqft`, `high_usd_per_sqft`), soft-cost percentage ranges, annual inflation rate, currency metadata, and benchmark sources.

### `POST /api/diagram/inspect` (`multipart/form-data`)
Fast pre-scan of a single image (`PNG`, `JPG`, `WEBP`) or multi-page permit PDF (up to 50 MB) across CPU cores:
- Scores every PDF sheet and identifies the primary floor-plan sheet (`selected_page`, `total_pages`, sheet summaries).
- Detects embedded **residential street address**, **square footage**, **stories**, and **permit-driven scope flags** (`NFPA 13D` sprinklers, brick veneer, basement waterproofing, county DPIE/WSSC/geotech fees).
- Evaluates image sharpness/contrast/resolution and reports whether automatic poor-image enhancement will be applied.

---

## 3. Cost Estimation (`POST /api/estimate`)

Executes the full AI + multi-retailer pricing + regional benchmark + room coding + Lean 4 verification pipeline (`multipart/form-data`).

### Key Form Fields

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `diagram` | file (required) | — | Floor plan or multi-page permit set (`PNG`, `JPG`, `WEBP`, `PDF`, max 50 MB) |
| `location` | string (required) | — | Property street address or city/region/country (auto-augmented if plan embeds a street address) |
| `display_currency` | string | `"USD"` | Independent display currency code (`USD`, `NGN`, `GBP`, `EUR`, `CAD`, `GHS`, `KES`, `ZAR`, `INR`, `AUD`, `AED`, `JPY`, etc.) |
| `pdf_page` | int (optional) | auto | Explicit 1-based page number to override automatic floor-plan sheet selection |
| `construction_method` | string | `"auto"` | `wood_frame`, `concrete_block_rc`, `brick_masonry`, `steel_frame`, `icf`, or `auto` |
| `finish_level` | string | `"standard"` | `economy`, `standard`, or `luxury` |
| `ceiling_type` | string | `"drywall"` | `drywall`, `pop`, `suspended_grid`, `exposed_timber` |
| `roofing_type` | string | `"asphalt_shingle"` | `asphalt_shingle`, `metal_longspan`, `clay_tile`, `concrete_slab` |
| `plumbing_system` | string | `"municipal"` | `municipal`, `borehole_septic` |
| `electrical_system` | string | `"standard_grid"` | `standard_grid`, `solar_hybrid` |
| `include_permits` | bool | `true` | Include municipal building/grading permits & inspections |
| `include_debris` | bool | `true` | Include construction debris hauling & dumpster fees |
| `overhead_percent` | float | `10.0` | Overhead & contingency percentage (`0.0`–`40.0`) |
| `ai_provider` | string | `"ollama"` | `"ollama"`, `"gemini"`, `"openai"`, or `"anthropic"` |
| `api_key` | string | `""` | Ephemeral per-request paid API key (blank by default; never stored or logged) |
| `model_override` | string | `""` | Optional provider model override (blank by default) |
| `provider_base_url` | string | `""` | Optional custom provider base URL (SSRF-validated; blank by default) |
| `reconcile_full_takeoff` | bool | `true` | Reconcile raw AI items into complete 15-division CSI residential takeoff |

### Response Highlights
- `estimate_id`, `location`, `detected_address`, `current_year_benchmark`
- `diagram_diagnostics` (quality score before/after enhancement, PDF sheet selected, permit specs detected)
- `room_code_schedule` (`RM-101`, `RM-102`, ...) + `room_coded_diagram_data_url` (enhanced plan image stamped with room callouts)
- `tiers.low`, `tiers.medium`, `tiers.high` — each with itemized CSI components (live retailer quotes + URLs), burdened trade labor lines, exact integer-cent totals, display-currency formatted totals, and **Lean 4 formal validation result (`valid`, `theorem`, `lean_version`, `invariants_checked`)**
- `rl_metadata` (UCB1 strategy used, applied TD(0) regional calibration factor, episode ID)

---

### `POST /api/estimate/recalculate`
Accepts developer-edited material quantities / unit prices (`material_edits`) and trade labor hours / hourly rates (`labor_edits`), recomputes exact integer-cent totals across Low / Medium / High tiers preserving `Low ≤ Medium ≤ High` ordering, re-proves all 3 tiers in **Lean 4**, mints a fresh **SHA-256 Report Certificate**, refreshes the 5-phase regional benchmark rollup, and optionally teaches the **Continuous RL** TD(0) pricing engine (`teach_rl: true`).

---

## 4. Certified Printable Report (`POST /api/report/verify`) & Multi-Sheet Excel Export (`POST /api/report/excel`)

### `POST /api/report/verify`
Re-validates a complete estimate report payload through the compiled Lean 4 validator and issues a tamper-evident **SHA-256 certificate**:

- Returns `verified: true`, `certificate_sha256`, `verified_at_utc`, `lean_version`, `theorem_name`, and per-invariant check details if the payload is mathematically sound.
- Returns `verified: false` (HTTP `422`) with exact Lean 4 mismatch diagnostics if any line item, subtotal, or grand total has been altered.

### `POST /api/report/excel`
Re-verifies the estimate payload through Lean 4 (failing closed with HTTP `422` if tampered) and returns a **6-sheet Microsoft Excel workbook (`.xlsx`)** (`application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`) with live Excel formulas (`=SUM(...)` and cross-sheet totals), currency number formats, landscape print setup, embedded room-coded floor plan image, and CWE-1236 formula-injection sanitization:
1. `Executive Summary` — Lean 4 certificate, Low/Medium/High comparison, and live cross-sheet Grand Total reconciliation
2. `5-Phase & Benchmark` — Current-year regional benchmark and 5-phase cost rollup with `=SUM` totals
3. `Materials & Permits` — Fully itemized materials, systems, permits, and debris with `=SUM` subtotal
4. `Trade Labor` — Fully itemized burdened trade labor with `=SUM` hours, average rate, and labor subtotal
5. `Room Code Schedule` — Architectural `RM-101`..`RM-2xx` room table with `=SUM` area + embedded floor plan image
6. `Lean 4 & Audit Trail` — Exact integer-cent proofs, SHA-256 digest, and Continuous RL telemetry

---

## 5. SQLite Persistence & Optional Pricing APIs

| Endpoint | Method | Purpose |
| --- | --- | --- |
| `/api/persistence/status` | `GET` | Inspect SQLite WAL database path, size, saved estimates count, cached BLS/FRED macro series count, cached retailer quote count, and cached geocode count |
| `/api/estimates` | `GET` | List recent Lean 4 verified saved estimates persisted in SQLite (`?limit=30`) |
| `/api/estimates/{estimate_id}` | `GET` | Restore a full saved estimate snapshot (including developer price overrides, room codes, 5-phase breakdown, and Lean 4 certificate) |
| `/api/estimates/{estimate_id}` | `DELETE` | Delete a saved estimate from SQLite |

### Optional Free & Paid Pricing, Geocoding, FX & Market Data API Keys (Strictly Blank by Default)
Pass any combination via `backend/.env` or the top-bar **API Keys** Settings drawer (in-memory per request, never persisted to browser storage or SQLite, never logged):
- **100% Free High-Quota APIs (\$0 Forever):**
  - `fred_api_key` — St. Louis Fed FRED API (120 req/min for live construction wages & material PPIs; keyless FRED CSV fallback also runs automatically)
  - `bls_api_key` — US BLS Public API v2 registration key (500 req/day vs 25/day unauthenticated)
  - `census_api_key` — US Census Bureau New Residential Construction API (unlimited)
  - `google_cse_api_key` + `google_cse_cx` — Google Programmable Search JSON API (100 queries/day free)
  - `geoapify_api_key` — Geoapify Global Street Geocoding API (3,000 req/day free)
  - `opencage_api_key` — OpenCage Global Geocoding API (2,500 req/day free)
  - `exchangerate_api_key` — ExchangeRate-API Live FX for 160+ world currencies (1,500 req/mo free)
- **Free-Tier / Paid Retailer & Construction Cost APIs:**
  - `serper_api_key` — Serper.dev Google Shopping + Google Organic Search JSON (2,500 free credits)
  - `serpapi_api_key` — SerpApi direct Home Depot & Google Shopping shelf SKUs (100 free/mo)
  - `tavily_api_key` — Tavily AI Web Pricing Search API (1,000 free/mo)
  - `brave_search_api_key` — Brave Web Search API
  - `exa_api_key` — Exa Semantic Supplier Search API
  - `onebuild_api_key` — 1Build GraphQL construction cost API for county-level US material & labor rates

---

## 6. Continuous Reinforcement Learning Endpoints

| Endpoint | Method | Purpose |
| --- | --- | --- |
| `/api/rl/status` | `GET` | Inspect episode count, average RLVR reward, UCB1 bandit arm counts/means, active experience-replay lessons, and regional TD(0) pricing calibrations |
| `/api/rl/feedback` | `POST` | Submit actual contractor bid / ground-truth cost or missed-component correction for an `episode_id` to immediately update TD(0) regional calibration and experience replay |
| `/api/rl/export` | `GET` | Export anonymized RL trajectories in standard `application/x-ndjson` (JSONL) format for offline fine-tuning |

---

## 6. Standard Error Codes

| HTTP Status | Error Code | Meaning |
| --- | --- | --- |
| `400` | `INVALID_DIAGRAM` | File failed magic-byte, decompression-bomb, or corrupt PDF/image validation |
| `400` | `MISSING_PROVIDER_API_KEY` | A paid provider was selected while its API key was left blank |
| `400` | `INVALID_PROVIDER_BASE_URL` | Custom provider Base URL failed SSRF / scheme / private-network safety validation |
| `502` | `BACKEND_UNAVAILABLE` | Express BFF could not reach the upstream FastAPI server |
| `504` | `BACKEND_TIMEOUT` | Upstream estimation exceeded the 600-second proxy timeout |
