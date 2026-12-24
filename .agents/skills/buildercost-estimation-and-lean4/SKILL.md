---
name: buildercost-estimation-and-lean4
description: >-
  Use this skill when working on diagram ingestion, AI component takeoff, live
  regional pricing/geocoding/FX, 3-tier LOW/MEDIUM/HIGH calculations, 9-sheet
  Excel reports, Continuous RL, or Lean 4 formal proof validation in BuilderCost Studio.
---

# BuilderCost Studio Estimation Pipeline & Lean 4 Verification Runbook

## Pipeline Stages & Native Rust Module Ownership

1. **Diagram Loading, Scope of Work Analysis, Quality Inspection & Room Coding** (`crates/buildercost-core/src/diagram_loader.rs`, `crates/buildercost-core/src/room_coder.rs`):
   - Validates PNG/JPG/WEBP/PDF uploads (magic bytes, 50 MB size limit, decompression-bomb pixel limit) plus optional Scope of Work documents (`.pdf`, `.txt`, `.md`, `.rtf`, `.csv`, 10 MB limit), parses vector/multi-page PDFs with `hayro` + `pdf-extract`, enhances low-contrast/blurry plans with `image`/`imageproc`, extracts residential street addresses and permit scope drivers, jointly analyzes **both the architectural plan (existing-conditions vs. proposed-work layers) and Scope of Work** (`analyze_plan_and_scope_of_work`) to detect Renovation vs. New Construction, existing-in-place baseline assets, explicit replacements/footprint expansions, and concrete scope deliverables, and stamps architectural room codes (`RM-101`, `RM-102`, `RM-201`, ...).
2. **AI Component Takeoff, Renovation Offset Rule & Build Spec Reconciliation** (`crates/buildercost-core/src/ai_providers.rs`, `crates/buildercost-core/src/build_spec.rs`):
   - Local Ollama runs 2-stage extraction (Stage 1 vision description comparing existing vs. proposed plan layers -> Stage 2 structured JSON with schema validation + repair retry). Paid providers (Gemini, OpenAI, Anthropic) default strictly to `""` and redact secrets from all HTTP errors and logs.
   - Supports **Auto (Plan & Scope)**, **New Construction**, and **Renovation** modes across 8 CSI baseline asset categories (`foundation`, `structural_frame`, `roof_structure`, `exterior_shell`, `site_utilities`, `vertical_hardscape`, `windows_doors`, `mep_roughin`) with 3 presets (**Light Remodel**, **Major Structures In Place**, **Structural Gut**) and enforces the **Renovation Offset Rule** (pairing suppressed new-build categories with selective demolition, dust containment, patch-and-blend finishes, and an 18% unforeseen-condition contingency).
3. **Interactive Estimate Change Chatbox** (`crates/buildercost-core/src/chat_engine.rs`):
   - Hybrid instant deterministic engine + real configured AI provider (Ollama/Gemini/OpenAI/Anthropic) grounded in the full Plan, Scope of Work, Room Schedule, and line items. Supports direct cost/line-total edits, target grand total scaling, single/multi-item removal, renaming/spec/unit/category/location/multiplier/area/overhead/currency/tier edits, adding custom materials/labor/rooms/features, and live Scope of Work updates — every applied change recalculates all 3 tiers, passes Lean 4 proofs, and appends an undoable SQLite revision + chat transcript (`estimate_chat_messages`).
3. **Geocoding, FX & Live Regional Pricing** (`crates/buildercost-core/src/geocoder.rs`, `crates/buildercost-core/src/pricing_engine.rs`, `crates/buildercost-core/src/benchmarks.rs`, `crates/buildercost-core/src/persistence.rs`):
   - Resolves regional material/labor multipliers in integer basis points (`bps`), fetches live macro/retailer pricing via `reqwest` with SQLite WAL caching, and benchmarks against auto-escalating current-year regional cost ranges.
4. **3-Tier Estimation, Lean 4 Formal Proof & 9-Sheet Excel** (`crates/buildercost-core/src/estimator.rs`, `crates/buildercost-core/src/lean_bridge.rs`, `crates/buildercost-core/src/report_verifier.rs`, `crates/buildercost-core/src/excel_report.rs`, `lean_validator/`):
   - Computes exact integer-cent LOW, MEDIUM, and HIGH tiers, verifies every arithmetic and dimensional invariant in parallel through `buildercost_validator` (`BuilderCost.validateEstimate_sound`), stamps canonical SHA-256 report certificates, and exports the 9-sheet certified workbook via `rust_xlsxwriter` with CWE-1236 formula neutralization.
   - Zero `sorry` statements are permitted anywhere in `lean_validator/`.
5. **SQLite WAL Persistence, Revision History, Continuous RL & HTTP Endpoints** (`crates/buildercost-core/src/persistence.rs`, `crates/buildercost-core/src/rl_engine.rs`, `crates/buildercost-server/src/lib.rs`):
   - Persists every saved estimate and immutable revision snapshot in `buildercost.db` (`saved_estimates` + `estimate_revisions` with `ON DELETE CASCADE`, bounded at `MAX_REVISIONS_PER_ESTIMATE = 100` while preserving Rev #1 baseline, automatic legacy baseline backfill, non-destructive revision restore recording a new `restored_revision` entry, and permanent single/bulk estimate deletion via `DELETE /api/estimates/{id}` and `DELETE /api/estimates`).
   - Updates UCB1 strategy bandits, extraction prompt lessons, and TD(0) regional pricing multipliers in `rl_memory.db` and exposes all 27 `/api/*` endpoints (including `/api/history`, `/api/estimates/{id}/revisions`, `/api/estimates/{id}/revisions/{num}`, `/api/estimates/{id}/revisions/{num}/restore`, `DELETE /api/estimates/{id}`, and `DELETE /api/estimates`) via native Axum (`BuilderCostService.exe`).

## Verification Steps

1. Confirm zero `sorry` proofs and build the stripped Lean 4 binary:
   ```powershell
   Select-String -Path 'lean_validator\BuilderCost\*.lean','lean_validator\BuilderCost.lean','lean_validator\Main.lean' -Pattern '\bsorry\b'
   $env:PATH = "$env:USERPROFILE\.elan\bin;$env:PATH"; Push-Location lean_validator; lake build; Pop-Location
   ```
2. Run the native Rust workspace tests (Lean 4 parity, estimation math, HTTP endpoints, pricing, geocoding, 9-sheet Excel, persistence, RL, and regression parity):
   ```powershell
   cargo test --workspace
   ```
