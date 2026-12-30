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
   - Validates PNG/JPG/WEBP/PDF uploads (magic bytes, 50 MB size limit, decompression-bomb pixel limit) plus optional Scope of Work documents (`.pdf`, `.txt`, `.md`, `.rtf`, `.csv`, 10 MB limit), parses vector/multi-page PDFs with `hayro` + `pdf-extract` while preserving full multi-page text in `LoadedDiagram::full_plan_text` (never truncating late-page renovation signals during scope reanalysis), enhances low-contrast/blurry plans with `image`/`imageproc`, extracts residential street addresses and permit scope drivers, jointly analyzes **both the architectural plan (existing-conditions vs. proposed-work layers, AIA `(E)`/`(N)`/`E.T.R.` callouts, filename cues) and Scope of Work** (`analyze_plan_and_scope_of_work`) to detect Renovation vs. New Construction, and stamps architectural room codes (`RM-101`, `RM-102`, `RM-201`, ...).
2. **AI Component Takeoff, Renovation Offset Rule & Build Spec Reconciliation** (`crates/buildercost-core/src/ai_providers.rs`, `crates/buildercost-core/src/build_spec.rs`):
   - Local Ollama runs 2-stage extraction (Stage 1 vision description comparing existing vs. proposed plan layers -> Stage 2 structured JSON with schema validation + repair retry). Paid providers (Gemini, OpenAI, Anthropic) default strictly to `""` and redact secrets from all HTTP errors and logs.
   - Supports **Auto (Plan & Scope)**, **New Construction**, and **Renovation** modes across 8 CSI baseline asset categories (`foundation`, `structural_frame`, `roof_structure`, `exterior_shell`, `site_utilities`, `vertical_hardscape`, `windows_doors`, `mep_roughin`) with 3 presets (**Light Remodel**, **Major Structures In Place**, **Structural Gut**) and enforces the calibrated **Renovation Offset Rule**: replaces (never stacks on top of) greenfield dumpsters with a single selective demolition line, prices interior non-structural partitions (`partition_sqft`) & patch-and-blend finishes (`patch_blend_sqft`) at realistic remodel unit rates, scales retained thermal-envelope insulation & finish-trade labor proportionally, excludes new-build NFPA 13D fire sprinklers by default on existing-structure renovations unless explicitly in Scope of Work, and guarantees idempotent round-trip toggling (`New Construction <-> Light <-> Major <-> Gut`) with baseline 15% <-> 18% overhead restoration.
3. **Interactive Estimate Change & Plan Import Chatbox** (`crates/buildercost-core/src/chat_engine.rs`, `POST /api/estimate/chat/import-plan`):
   - Hybrid instant deterministic engine + real configured AI provider grounded in the full Plan, Scope of Work, Room Schedule, and line items, plus direct native plan import in chat (`POST /api/estimate/chat/import-plan`) that guards read-only question phrasing (`is_plan_scope_query_phrasing`) against false-positive scope contamination. Every applied change recalculates all 3 tiers, passes Lean 4 proofs, and appends an undoable SQLite revision + chat transcript (`estimate_chat_messages`).
4. **Geocoding, FX & Live Regional Pricing** (`crates/buildercost-core/src/geocoder.rs`, `crates/buildercost-core/src/pricing_engine.rs`, `crates/buildercost-core/src/benchmarks.rs`, `crates/buildercost-core/src/persistence.rs`):
   - Resolves regional material/labor multipliers in integer basis points (`bps`), fetches live macro/retailer pricing via `reqwest` with SQLite WAL caching, rejects installed-cost lead-gen blogs and unit-mismatched snippets, computes Low/High tiers via trimmed P20/P80 percentiles with category spread guardrails, and benchmarks against auto-escalating current-year regional cost ranges.
5. **3-Tier Estimation, Lean 4 Full-Accuracy Bundle Proofs & 9-Sheet Excel** (`crates/buildercost-core/src/estimator.rs`, `crates/buildercost-core/src/lean_bridge.rs`, `crates/buildercost-core/src/report_verifier.rs`, `crates/buildercost-core/src/excel_report.rs`, `lean_validator/`):
   - Computes exact integer-cent LOW, MEDIUM, and HIGH tiers, exact integer-micros FX local-currency conversion (`round_micros`), deterministic `L4-<SHA256[..12]>` certificate IDs, and exact integer-cent 5-phase benchmark partitions (`partition_tier_cents`).
   - Formally proves EVERY accuracy invariant in a single fail-closed Lean 4 kernel pass (`buildercost_validator --bundle-stdin`, theorem `BuilderCost.validateBundle_sound`): all 3 tiers exact cent arithmetic & overhead bounds (`<= 5000 bps`), cross-tier parameter invariance, multi-tier & per-line monotonicity (`Low <= Medium <= High`), Renovation Scope zero-cost-leakage (`renovation_no_foundation_leakage`, `renovation_no_roofing_leakage`, `renovation_no_sitework_leakage`, `renovation_no_structural_masonry_leakage`), FX local-currency exactness (`bundle_local_currency_monotonic`), and 5-phase benchmark cent conservation (`bundle_phase_sum_exact`).
   - Fails closed (HTTP 422 `LEAN_VALIDATION_FAILED`) on every estimate creation, recalculation, scope toggle, chat edit, SQLite revision restore, report verification, and Excel export if any Lean 4 theorem fails.
   - Zero `sorry` statements and zero non-standard axioms are permitted anywhere in `lean_validator/`.
6. **SQLite WAL Persistence, Revision History, Continuous RL & HTTP Endpoints** (`crates/buildercost-core/src/persistence.rs`, `crates/buildercost-core/src/rl_engine.rs`, `crates/buildercost-server/src/lib.rs`):
   - Persists every saved estimate and immutable revision snapshot in `buildercost.db` (`saved_estimates` + `estimate_revisions` with `ON DELETE CASCADE`, bounded at `MAX_REVISIONS_PER_ESTIMATE = 100` while preserving Rev #1 baseline, automatic legacy baseline backfill, non-destructive revision restore recording a new `restored_revision` entry, and permanent single/bulk estimate deletion via `DELETE /api/estimates/{id}` and `DELETE /api/estimates`).
   - Updates UCB1 strategy bandits, extraction prompt lessons, and TD(0) regional pricing multipliers in `rl_memory.db` and exposes all 27 `/api/*` endpoints (including `/api/history`, `/api/estimates/{id}/revisions`, `/api/estimates/{id}/revisions/{num}`, `/api/estimates/{id}/revisions/{num}/restore`, `DELETE /api/estimates/{id}`, and `DELETE /api/estimates`) via native Axum (`BuilderCostService.exe`).
7. **Native Rust + Lean 4 Autoresearch Benchmark & Keep/Discard Ratchet** (`crates/buildercost-core/src/autoresearch.rs`, `crates/buildercost-cli/src/autoresearch_cmd.rs`, `autoresearch/program.md`):
   - Locked 4-target deterministic benchmark suite (`calibration` + 32 compiled Lean 4 proofs, `nlp`, `pricing`, `rl` 5-baseline matched-seed benchmark with 95% CIs + Stage 2 JSON repair) split into `train` and blind `holdout` corpora fingerprinted by `corpus_sha256`.
   - Fail-closed CLI ratchet (`buildercost-cli autoresearch-eval` and `buildercost-cli autoresearch-ratchet`) strictly enforcing dedicated `research/*` branches, single-file allowlist edits (tamper-locked evaluator, Lean 4 proofs, CI, and test suite), blank-secret verification, zero-warning Clippy, full workspace tests, Lean 4 proof gate, `CREATE_NO_WINDOW` subprocess execution (zero DOS windows), and untracked `results.tsv` logging.

## Verification Steps

1. Confirm zero `sorry` proofs and build the stripped Lean 4 binary:
   ```powershell
   Select-String -Path 'lean_validator\BuilderCost\*.lean','lean_validator\BuilderCost.lean','lean_validator\Main.lean' -Pattern '\bsorry\b'
   $env:PATH = "$env:USERPROFILE\.elan\bin;$env:PATH"; Push-Location lean_validator; lake build; Pop-Location
   ```
2. Run the native Rust workspace tests (Lean 4 parity, estimation math, HTTP endpoints, pricing, geocoding, 9-sheet Excel, persistence, RL, autoresearch evaluator/ratchet, and regression parity):
   ```powershell
   cargo test --workspace
   ```
3. Run the locked 4-target Train + blind-Holdout Autoresearch evaluation (zero Python, zero DOS windows):
   ```powershell
   cargo run -q -p buildercost-cli -- autoresearch-eval --split all --target all
   ```
