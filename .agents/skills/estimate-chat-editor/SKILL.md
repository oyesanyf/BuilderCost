---
name: estimate-chat-editor
description: >-
  Extend, test, and verify the Natural-Language Estimate Chat Editor (POST /api/estimate/chat)
  and manual Material/Labor item CRUD (POST /api/estimate/recalculate) while preserving Lean 4
  formal proofs, SQLite persistence, and XSS-safe UI rendering.
---

# Natural-Language Estimate Chat & Item CRUD Skill

Use this skill when modifying natural-language estimate editing, adding new chat intents,
updating manual "+ Add Material" / "+ Add Labor" / Remove item flows, or debugging price overrides.

## Architecture & Invariants

1. **Item CRUD (`backend/app/estimator.py` & `POST /api/estimate/recalculate`)**
   - Supports `material_edits`, `labor_edits`, `add_materials`, `remove_material_ids`,
     `add_labor`, and `remove_labor_ids` in a single atomic recalculation.
   - Normalizes added material categories onto the 15 canonical Lean 4 categories via
     `_normalize_canonical_category`.
   - Auto-prices items when `adjusted_unit_cost_usd` or `adjusted_hourly_rate_usd` is omitted
     using `resolve_static_baseline_cents` / `resolve_static_trade_rate_cents`.
   - Rejects deleting the final material or final labor trade (`ValueError` -> HTTP 400) so Lean 4's
     `components.length > 0` and `labor.length > 0` invariants are never broken.
   - Enforces strict monotonic `Low <= Medium <= High` base unit costs on every item.

2. **Natural-Language Chat Editor (`backend/app/chat_editor.py` & `POST /api/estimate/chat`)**
   - Deterministic multi-clause parser (`parse_nl_estimate_commands`) handles:
     - Adding materials/labor with optional quantities, units, and prices
     - Removing materials/labor by fuzzy name/category match
     - Absolute price/quantity/hours/rate updates and percentage increases/decreases
     - Overhead/contingency `%` edits, active tier switches, area resizes, and renovation scope switches
     - Grounded Q&A over rooms read from the plan, top cost drivers, and regional benchmarks
   - Optional AI-assisted JSON action fallback activates only for unrecognized edit phrasings,
     strictly bounded to canonical categories and Pydantic-validated actions.
   - Every mutation re-proves all 3 tiers in Lean 4, mints a new SHA-256 `ReportCertificate`,
     updates `BenchmarkComparison`, and persists to SQLite (`backend/app/persistence.py`).

3. **Frontend Security & Accessibility (`frontend/public/app.js`, `index.html`)**
   - Render all chat bubbles and action chips via `document.createElement` + `textContent` ONLY
     (never `innerHTML` with user messages).
   - Keep `Enter`-to-submit IME-safe (`event.isComposing || event.keyCode === 229`) with `Shift+Enter`
     newlines and an explicit `<button type="submit">`.
   - Never persist paid provider API keys in browser storage or SQLite.

4. **Verification**
   - Run `pytest tests/test_item_crud_and_chat.py tests/test_lean4_regression.py -v` and `node --check frontend/public/app.js`.
