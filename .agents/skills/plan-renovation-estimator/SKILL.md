---
name: plan-renovation-estimator
description: >-
  Read single-page or multi-page architectural plans (new construction, renovation/remodel,
  or addition+remodel), distinguish Existing-to-Remain vs. Demolition vs. Proposed New Work,
  preserve plan-specific specialty callouts, and produce a Lean 4 verified 3-tier cost estimate.
---

# Plan Reading & Renovation Estimation Skill

Use this skill whenever adding, debugging, or verifying architectural plan reading or
renovation/remodel/addition cost estimating in BuilderCost Studio.

## Workflow

1. **Plan Ingestion & Sheet Classification (`backend/app/diagram_loader.py`)**
   - Scan all PDF pages (up to `MAX_PDF_SCAN_PAGES`) and score sheets so `PROPOSED FLOOR PLAN`
     / `REMODEL PLAN` / `ADDITION PLAN` takes primary preview priority while `EXISTING` and
     `DEMOLITION` sheets remain in the extracted text corpus.
   - Extract:
     - `detected_project_mode` (`new_build`, `renovation`, `addition_remodel`) — never trigger
       false-positive renovations from civil site phrases like `"existing grade"` or `"existing water main"`.
     - `detected_renovation_scope` (`cosmetic_refresh`, `kitchen_bath`, `basement_finish`,
       `interior_gut`, `structural_remodel`).
     - `detected_rooms`, `affected_sqft`, `addition_detected_sqft`, `plan_extracted_notes`,
       and `detected_address`.
   - Enhance low-contrast or blurry raster blueprints automatically via `assess_and_enhance_diagram`.

2. **Prompting & Specialty Preservation (`backend/app/ai_providers.py`, `backend/app/build_spec.py`)**
   - Route renovation/addition plans through `_VISION_PROMPT_RENOVATION` and
     `_JSON_SCHEMA_PROMPT_RENOVATION` so AI models distinguish Existing vs. Demo vs. New Work.
   - Preserve specialty plan callouts (fireplaces, decks, skylights, radiant floors, EV chargers,
     solar arrays, generators) via `_extract_plan_specialty_components` instead of overwriting them.
   - Map every renovation line item strictly onto the **15 Lean 4 canonical CSI categories**
     (`CANONICAL_CATEGORIES` in `backend/app/schemas.py`).

3. **Renovation Scopes & Benchmarks (`backend/app/build_spec.py`, `backend/app/benchmarks.py`)**
   - Exclude untouched new-build structural divisions (`sitework`, `foundation`, `roofing`, `exterior`)
     on interior/cosmetic/kitchen-bath/basement renovations.
   - Include Selective Demolition (`demo_sqft`), Dust/Floor Protection (`protection_sqft`),
     Dumpster Haul-Off (`debris_load`), Alteration Permits (`alteration_permit_ls`), and LVL/Steel
     Beams (`lvl_beam_lf`) only when structurally applicable.
   - Scale regional current-year benchmarks using `_RENOVATION_SCOPE_BENCHMARK_MULTIPLIERS` and
     keep the 5-phase partition summing to exactly 100.0%.

4. **Verification**
   - Every Low / Medium / High tier MUST pass `buildercost_validator.exe` (exit code `0`) and
     reconcile penny-for-penny in the 9-sheet Excel workbook (`backend/app/excel_report.py`).
   - Run `pytest tests/test_renovation_mode.py tests/test_lean4_regression.py -v`.
