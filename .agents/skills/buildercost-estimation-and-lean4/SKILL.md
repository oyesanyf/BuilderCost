---
name: buildercost-estimation-and-lean4
description: >-
  Use this skill when working on diagram ingestion, AI component takeoff, live
  regional pricing/geocoding/FX, 3-tier LOW/MEDIUM/HIGH calculations, 9-sheet
  Excel reports, Continuous RL, or Lean 4 formal proof validation in BuilderCost Studio.
---

# BuilderCost Studio Estimation Pipeline & Lean 4 Verification Runbook

## Pipeline Stages & Module Ownership

1. **Diagram Loading & Quality Inspection** (`backend/app/diagram_loader.py`, `backend/app/room_coder.py`):
   - Validates PNG/JPG/WEBP/PDF uploads, enhances low-contrast/blurry plans, extracts CAD vector text and residential street addresses, and stamps architectural room codes.
2. **AI Component Takeoff** (`backend/app/ai_providers.py`, `backend/app/build_spec.py`):
   - Local Ollama runs 2-stage extraction (Stage 1 vision description -> Stage 2 structured JSON with schema + repair retry). Paid providers (Gemini, OpenAI, Anthropic) remain strictly blank by default and redact secrets from all errors/logs.
3. **Geocoding, FX & Live Regional Pricing** (`backend/app/geocoder.py`, `backend/app/pricing_engine.py`, `backend/app/benchmarks.py`):
   - Resolves regional material/labor multipliers in integer basis points (`bps`), fetches live macro/retailer pricing with SQLite caching (`backend/app/persistence.py`), and benchmarks against 2026 regional cost ranges.
4. **3-Tier Estimation, Lean 4 Formal Proof & 9-Sheet Excel** (`backend/app/estimator.py`, `backend/app/lean_bridge.py`, `backend/app/report_verifier.py`, `backend/app/excel_report.py`, `lean_validator/`):
   - Computes exact integer-cent LOW, MEDIUM, and HIGH tiers, verifies every arithmetic and dimensional invariant through `buildercost_validator` (`BuilderCost.validateEstimate_sound`), and exports the 9-sheet certified workbook.
   - Zero `sorry` statements are permitted anywhere in `lean_validator/`.
5. **Continuous RL Calibration** (`backend/app/rl_engine.py`):
   - Updates regional pricing multipliers and extraction lessons from user review/overrides stored in SQLite.

## Verification Steps

1. Confirm zero `sorry` proofs and build the stripped Lean 4 binary:
   ```powershell
   Select-String -Path 'lean_validator\BuilderCost\*.lean','lean_validator\BuilderCost.lean','lean_validator\Main.lean' -Pattern '\bsorry\b'
   $env:PATH = "$env:USERPROFILE\.elan\bin;$env:PATH"; Push-Location lean_validator; lake build; Pop-Location
   ```
2. Run the full estimation, Lean 4, pricing, persistence, and RL verification suites:
   ```powershell
   pytest tests/test_lean_validator.py tests/test_backend_api.py tests/test_pricing_and_geo.py tests/test_persistence_and_pricing_apis.py tests/test_rl_benchmarks_and_rooms.py tests/test_challenger_regressions.py -v
   ```
