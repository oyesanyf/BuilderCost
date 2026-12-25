---
name: lean4-regression-verifier
description: >-
  Run and extend the Lean 4 formal regression proof suite (BuilderCost/Regression.lean,
  buildercost_validator --regression, and tests/test_lean4_regression.py) to mathematically
  prevent regressions in new-build, renovation, item CRUD, and natural-language chat mutations.
---

# Lean 4 Formal Regression Verification Skill

Use this skill whenever verifying mathematical soundness, adding new estimate mutation logic,
or running pre-merge regression gates in BuilderCost Studio.

## Two-Layer Lean 4 Regression Architecture

1. **Layer 1 — Compile-Time Kernel Proofs (`lean_validator/BuilderCost/Regression.lean`)**
   - Zero `sorry` policy (enforced by CI and `test_lean4_regression.py`).
   - Universal algebraic regression theorems proved for ALL inputs:
     - `roundBps_mono_left` & `roundMilli_mono_right` (tier price monotonicity)
     - `sumMaterialAdjusted_append` & `sumLaborAdjusted_append` (exact additive conservation)
     - `appendMaterial_preserves_valid` & `appendMaterial_monotone_grand_total`
     - `appendLabor_preserves_valid`
     - `updateOverhead_preserves_valid`
     - `tierMonotone_grandTotal` (`Low <= Medium <= High` proof)
   - Decidable golden fixtures (`by decide`) proving both valid renovation/addition/chat-mutated
     estimates PASS (`exit_code = 0`) and tampered/invalid estimates FAIL (`exit_code = 2`).

2. **Layer 2 — Compiled Binary & End-to-End Python Regression (`tests/test_lean4_regression.py`)**
   - Executes `buildercost_validator --regression` and asserts `"passed": true` with exit code `0`.
   - Runs end-to-end Python pipeline scenarios (New Construction, Cosmetic Refresh, Kitchen & Bath,
     Basement Finish, Interior Gut, Structural Remodel, Addition + Remodel, Manual Add/Remove Item,
     and Multi-Step Natural-Language Chat Edits) directly through `buildercost_validator` and
     verifies negative tamper cases are rejected with exit code `2`.

## Commands

```powershell
# 1. Verify zero sorry and rebuild Lean 4 proofs + validator binary
cd c:\harfile\buildercost\lean_validator
lake build

# 2. Run native Lean 4 regression runner
.\.lake\build\bin\buildercost_validator.exe --regression

# 3. Run Python Lean 4 regression + unit test suite
cd c:\harfile\buildercost
pytest tests/test_lean4_regression.py tests/test_renovation_mode.py tests/test_item_crud_and_chat.py -v
```
