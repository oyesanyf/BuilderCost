# HTTP API Reference

BuilderCost Studio exposes a clean REST API from the **embedded native Rust Axum server** (`crates/buildercost-server/src/lib.rs`) compiled directly inside `BuilderCostService.exe`. Both the frontend port (`3000` default) and backend port (`8000` default) handle `/api/*` directly in-process with zero reverse-proxy hop delays and a `600`-second request timeout.

> **Base URL**:
> - Web UI & API listener (recommended): `http://127.0.0.1:<frontend_port>/api/...` (default `3000`, dynamically reassigned if busy unless `--strict-ports` is set)
> - Backend API listener: `http://127.0.0.1:<backend_port>/api/...` (default `8000`, dynamically reassigned if busy)

---

## 1. Health & Runtime Provisioning

### `GET /healthz`
Returns the live bound Web UI port and backend URL.
```json
{
  "status": "ok",
  "port": 3000,
  "backend_url": "http://127.0.0.1:8000"
}
```

### `GET /api/health`
Returns backend health (`status: "ok"`), `lean_validator_ready`, `ollama_reachable`, cached `ollama_runner_healthy`, `ollama_error`, and `default_ai_provider`.

### `GET /api/tools/status`
Inspects all local runtime dependencies without mutating the machine:
- `python_env` & `node_frontend` (native Rust compatibility descriptors reporting `ready: true`)
- `lean4` (`ready`, `elan_installed`, `lean_version`, `validator_binary_built`, `binary_path`)
- `ollama_service` (`ready`, `binary_found`, `reachable`, `runner_healthy`, `runner_error`, `base_url`)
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

### `GET /api/providers/status` & `POST /api/providers/ollama/provision`
- `GET /api/providers/status`: Returns host RAM/VRAM hardware profile, Ollama readiness & selected model roles, and public configuration status for optional paid providers (**Gemini**, **OpenAI**, **Anthropic**) and 13 pricing/geocoding APIs. Never returns API key strings or prefixes.
- `POST /api/providers/ollama/provision`: Starts local Ollama if unreachable and optionally pulls missing vision/reasoning/search models.

---

## 2. Benchmarks, Currencies, Geocoding & Blueprint Pre-Inspection

### `GET /api/currencies`
Returns all 34 supported display currency metadata objects (`code`, `symbol`, `name`).

### `GET /api/benchmarks`
Returns global construction cost benchmark rows (`benchmarks: [...]`) used for regional comparison and calibration.

### `POST /api/geocode`
Geocodes a project location (`{"location": "Austin, TX", "display_currency": "AUTO"}`) and returns regional material/labor multipliers (`bps` + float), coordinates, currency code, and FX rate from USD.

### `POST /api/diagram/inspect` (`multipart/form-data`)
Fast pre-scan of a single image (`PNG`, `JPG`, `WEBP`) or multi-page permit PDF (field `diagram`, up to 50 MB):
- Scores every PDF sheet in parallel (`hayro` + `pdf-extract`) and identifies the primary floor-plan sheet (`selected_page`, `page_count`).
- Detects embedded **residential street address** (`detected_address`) and **permit-driven scope flags** (`permit_specs`).
- Evaluates image sharpness/contrast/resolution (`image_quality`) and returns a base64 PNG preview (`preview_data_url`).

---

## 3. Cost Estimation (`POST /api/estimate` & `POST /api/estimate/recalculate`)

### `POST /api/estimate` (`multipart/form-data`)
Executes the full diagram inspection, parallel geocoding + BLS/FRED fetch, 2-stage AI takeoff, 15-division BuildSpec reconciliation, live retailer pricing, room coding, 3-tier integer-cent calculation, parallel Lean 4 formal verification, SHA-256 certification, Continuous RL recording, and SQLite persistence pipeline.

#### Key Form Fields

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `diagram` | file (required) | — | Floor plan or multi-page permit set (`PNG`, `JPG`, `WEBP`, `PDF`, max 50 MB) |
| `location` | string | `""` | Property street address or city/region/country (auto-applied from diagram if enabled/blank) |
| `display_currency` | string | `"AUTO"` | Display currency code (`AUTO` uses location native currency, or `USD`, `NGN`, `GBP`, `EUR`, etc.) |
| `overhead_bps` | int | `1500` | Overhead & contingency in basis points (`1500` = `15.0%`) |
| `allow_live_pricing` | bool | `true` | Enable live retailer & FX/geocoding network lookups |
| `use_diagram_address` | bool | `true` | Auto-apply street address extracted from the blueprint title block |
| `reconcile_full_takeoff` | bool | `true` | Reconcile AI items into complete 15-division CSI residential assemblies |
| `structure_type`, `rebar_spec`, `ceiling_type`, `roofing_type`, `doors_type`, `windows_type`, `plumbing_type`, `electrical_type`, `permit_scope`, `debris_scope` | string | `"auto"` | International construction methods, finishes, utility systems, permits, and waste scope |
| `override_area`, `override_area_unit`, `override_stories` | string | `""` / `"sq_ft"` | Optional manual building area (`sq_ft` or `sq_m`) and story overrides |
| `ai_provider` | string | `"ollama"` | `"ollama"`, `"gemini"`, `"openai"`, or `"anthropic"` |
| `ai_api_key` | string | `""` | Ephemeral per-request paid API key (blank by default; never stored or logged) |
| `ai_model`, `ai_base_url` | string | `""` | Optional model override and SSRF-validated custom provider base URL |
| `auto_pull_ollama` | bool | `true` | Auto-start/pull missing local Ollama models when local default URL is active |
| 14 optional pricing/geo API keys | string | `""` | `bls_api_key`, `fred_api_key`, `census_api_key`, `google_cse_api_key`, `google_cse_cx`, `geoapify_api_key`, `opencage_api_key`, `exchangerate_api_key`, `serpapi_api_key`, `serper_api_key`, `brave_search_api_key`, `tavily_api_key`, `exa_api_key`, `onebuild_api_key` (in-memory only, never persisted) |

### `POST /api/estimate/recalculate` (`application/json`)
Accepts developer-edited material quantities / unit prices (`material_edits`), labor hours / hourly rates (`labor_edits`), and `overhead_bps`, recomputes Low / Medium / High tiers preserving `Low <= Medium <= High` ordering, re-proves all 3 tiers in parallel via **Lean 4**, mints a fresh **SHA-256 Report Certificate**, refreshes the 5-phase benchmark rollup, persists to SQLite, and optionally teaches the **Continuous RL** TD(0) engine (`teach_rl: true`).

---

## 4. Lean 4 Validation, Report Verification & 9-Sheet Excel Export

### `POST /api/validate-lean` (`application/json`)
Directly validates a single `LeanEstimateInput` payload via `buildercost_validator`. Returns `200 OK` (`valid: true`) or `422 Unprocessable Entity` (`valid: false`, `errors`).

### `POST /api/report/verify` (`application/json`)
Re-validates all 3 tiers (`low`, `medium`, `high`) plus tier ordering via Lean 4 and issues a tamper-evident **SHA-256 certificate**:
- Returns `200 OK` with `verified: true`, `certificate_id` (`L4-...`), `report_sha256`, `all_tiers_verified: true`, `tier_ordering_verified: true`, and `verified_at_utc` when sound.
- Returns `422 Unprocessable Entity` with `verified: false` and mismatch diagnostics if any value has been altered.

### `POST /api/report/excel` (`application/json`)
Re-verifies the estimate payload through Lean 4 (failing closed with HTTP `422` `LEAN4_REPORT_VERIFICATION_FAILED` and `"certificate"` if tampered) and streams a **9-sheet Microsoft Excel workbook (`.xlsx`)** built in native Rust (`rust_xlsxwriter`) with live Excel formulas (`=SUM(...)`, `ROUND`, cross-sheet reconciliation), `X-Lean4-Verified`, `X-Lean4-Certificate-Id`, and `X-Report-SHA256` headers, embedded room-coded floor-plan PNG, and CWE-1236 formula-injection sanitization:
1. `Executive Summary`
2. `LOW Estimate`
3. `MEDIUM Estimate`
4. `HIGH Estimate`
5. `5-Phase & Benchmark`
6. `Materials & Permits`
7. `Trade Labor`
8. `Room Code Schedule`
9. `Lean 4 & Audit Trail`

---

## 5. SQLite Persistence & Continuous Reinforcement Learning

| Endpoint | Method | Purpose |
| --- | --- | --- |
| `/api/persistence/status` | `GET` | Inspect SQLite WAL database path, size, saved estimates count, and cached BLS/FRED/retailer/geocode counts |
| `/api/estimates` | `GET` | List recent Lean 4 verified saved estimates persisted in SQLite (`?limit=30`) |
| `/api/estimates/{estimate_id}` | `GET` | Restore a saved estimate snapshot (`400 INVALID_ESTIMATE_ID` or `404 ESTIMATE_NOT_FOUND` on invalid/missing ID) |
| `/api/estimates/{estimate_id}/agreements` | `PATCH` | Save agreed material and labor line-item selections for a saved estimate |
| `/api/estimates/{estimate_id}` | `DELETE` | Delete a saved estimate from SQLite |
| `/api/rl/status` | `GET` | Inspect RL episodes, UCB1 bandit arm stats, active experience-replay lessons, and TD(0) regional calibrations |
| `/api/rl/feedback` | `POST` | Submit contractor rating, extraction note, and price corrections to update TD(0) calibration & lessons |
| `/api/rl/export` | `GET` | Export verified RL trajectories in `application/x-ndjson` (`?min_reward=0.25`) |

---

## 6. Standard Error Envelopes

All JSON errors return `{"error": "<CODE>", "message": "<human-readable detail>"}`:

| HTTP Status | Error Code | Meaning |
| --- | --- | --- |
| `400` | `INVALID_DIAGRAM_FILE` / `MISSING_DIAGRAM_FILE` | File failed magic-byte, decompression-bomb, corrupt PDF/image validation, or missing `diagram` field |
| `400` | `INVALID_ESTIMATE_ID` | Estimate ID failed strict safe-identifier validation |
| `400` | `MISSING_PROVIDER_API_KEY` | A paid provider was selected while its API key was left blank |
| `400` | `INVALID_PROVIDER_BASE_URL` | Custom provider Base URL failed SSRF / scheme / private-network safety validation |
| `404` | `ESTIMATE_NOT_FOUND` | Requested estimate ID does not exist in SQLite |
| `413` | `DIAGRAM_TOO_LARGE` | Uploaded diagram exceeded the 50 MB limit |
| `422` | `VALIDATION_ERROR` / `LEAN_VALIDATION_FAILED` / `LEAN4_REPORT_VERIFICATION_FAILED` | Schema validation or Lean 4 formal proof check failed |
| `502` | `PROVIDER_UPSTREAM_ERROR` | Local Ollama or upstream AI provider failed |
| `504` | `BACKEND_TIMEOUT` | Request exceeded the 600-second timeout |
