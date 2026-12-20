# Lean 4 Formal Verification Architecture

BuilderCost Studio uses **Lean 4 (`leanprover/lean4:v4.36.0`)** as an independent, mathematically proven verification oracle for every construction cost estimate and every printed report.

Unlike unit tests or floating-point sanity checks, Lean 4 compiles our validation predicates and soundness theorems through the Lean trusted type-checking kernel with **zero `sorry` statements**.

---

## 1. Why Formal Verification for Construction Estimates?

AI-assisted estimating systems commonly suffer from three silent failure classes:
1. **Floating-point rounding drift** across hundreds of fractional quantities, regional multipliers, and overhead percentages, causing line items not to sum to subtotals or grand totals.
2. **Hallucinated or physically impossible takeoffs** — zero/negative quantities, unknown trade categories, conditioned area wildly inconsistent with footprint × stories, or extreme out-of-bounds regional multipliers.
3. **Post-estimation report tampering or UI/backend mismatch** where a displayed or printed report diverges from the verified numbers.

BuilderCost Studio eliminates all three by translating every estimate tier into an exact fixed-point integer structure and verifying it in the compiled Lean 4 binary (`lean_validator/.lake/build/bin/buildercost_validator[.exe]`).

---

## 2. Exact Fixed-Point Integer Representation

All floating-point numbers are eliminated before formal verification using deterministic half-up integer rounding:

| Quantity | Fixed-Point Scale | Formula |
| --- | --- | --- |
| **Currency amounts** (unit costs, line totals, subtotals, overhead, grand total) | **Cents (`× 100`)** | `cents = round(usd * 100)` |
| **Material quantities & labor hours** | **Milli-units (`× 1,000`)** | `qty_milli = round(qty * 1000)` |
| **Location multipliers & overhead rate** | **Basis points (`× 10,000`)** | `bps = round(multiplier * 10000)` |

### Exact Rounding Definitions (Mirrored in Python & Lean 4)

```lean
def roundBps (value bps : Nat) : Nat :=
  (value * bps + 5000) / 10000

def roundMilli (qtyMilli unitCents : Nat) : Nat :=
  (qtyMilli * unitCents + 500) / 1000
```

- **Adjusted Unit Cost**: `adjusted_unit_cost_cents == roundBps(base_unit_cost_cents, material_multiplier_bps)`
- **Adjusted Line Total**: `adjusted_total_cents == roundMilli(qty_milli, adjusted_unit_cost_cents)`
- **Adjusted Labor Rate**: `adjusted_hourly_rate_cents == roundBps(base_hourly_rate_cents, labor_multiplier_bps)`
- **Adjusted Labor Line Total**: `adjusted_total_cents == roundMilli(hours_milli, adjusted_hourly_rate_cents)`
- **Subtotal**: `subtotal_adjusted_cents == material_adjusted_total_cents + labor_adjusted_total_cents`
- **Overhead & Contingency**: `overhead_cents == roundBps(subtotal_adjusted_cents, overhead_bps)`
- **Grand Total**: `grand_total_cents == subtotal_adjusted_cents + overhead_cents`

---

## 3. Formally Verified Invariants

The Lean 4 validator (`lean_validator/BuilderCost/Validator.lean`) enforces **both structural extraction validity and exact financial integrity**:

### Diagram & Structural Takeoff Invariants
1. **Non-empty takeoff**: At least one valid material component and one valid labor trade are present.
2. **Canonical 15-Category Membership**: Every component belongs to one of the 15 canonical construction divisions:
   `site_work`, `foundation`, `masonry_concrete`, `framing`, `roofing`, `exterior`, `windows_doors`, `insulation`, `ceiling`, `electrical`, `plumbing`, `hvac`, `interior_finishes`, `permits_approvals`, `debris_waste`.
3. **Physical Bounds**: Positive `stories`, positive `footprint_sqft_milli`, positive `conditioned_sqft_milli`, and geometric consistency between footprint, stories, and conditioned living area.
4. **Positive Quantities & Rates**: Every component has `qty_milli > 0` and `base_unit_cost_cents > 0`; every labor trade has `hours_milli > 0` and `base_hourly_rate_cents > 0`.
5. **Multiplier & Overhead Bounds**: Regional material/labor basis-point multipliers and overhead/contingency rates fall within formally valid engineering ranges.

### Financial & Arithmetic Soundness Invariants
6. **Per-Component Exactness**: Every component's adjusted unit price and adjusted line total equal `roundBps` and `roundMilli` to the exact cent.
7. **Material Sum Exactness**: `material_adjusted_total_cents` equals the exact `List.foldl` sum of all component `adjusted_total_cents`.
8. **Per-Labor Exactness & Sum**: Every labor trade's adjusted hourly rate and line total match `roundBps` and `roundMilli`, and `labor_adjusted_total_cents` equals their exact sum.
9. **Roll-Up Exactness**: `subtotal_adjusted_cents`, `overhead_cents`, and `grand_total_cents` match the exact integer-cent identities with zero tolerance drift.

---

## 4. Kernel-Checked Soundness Theorem

In `lean_validator/BuilderCost/Validator.lean`, the soundness theorem:

```lean
theorem validateEstimate_sound (e : EstimateInput)
    (h : (validateEstimate e).valid = true) :
    ValidEstimateProp e
```

is proved constructively with **zero `sorry`** and verified automatically in CI (`raptor-security-ci.yml` fails immediately if any `sorry` appears anywhere in `lean_validator/`).

Whenever the executable returns `{"valid": true, ...}`, the boolean decision procedure is **mathematically proven** to imply every propositional invariant in `ValidEstimateProp e`.

---

## 5. Tamper-Evident SHA-256 Report Certification (`POST /api/report/verify`)

When the user opens or prints the **Certified Executive Report**:

1. The frontend sends the exact displayed report payload (project metadata, room codes, selected tier components, labor lines, totals, currency conversion metadata, and Lean 4 input payload) to `POST /api/report/verify`.
2. The backend re-executes the compiled Lean 4 binary (`buildercost_validator --stdin`) against the payload — rejecting any tampered line item, altered subtotal, or modified grand total with HTTP `200`/`verified: false` and exact diagnostic error codes.
3. If and only if Lean 4 returns `valid = true`, `report_verifier.py` canonicalizes the verified JSON payload (sorted keys, UTF-8) and computes a **SHA-256 digest** (`certificate_sha256`), printing the **Lean 4 Certified Accurate** stamp, theorem name, Lean version, UTC verification timestamp, and certificate hash onto the printed report header/footer.

---

## 6. Rebuilding & Testing the Lean 4 Validator

```powershell
# Verify zero 'sorry' and compile the native binary
cd lean_validator
lake build

# Run the Lean 4 formal & tamper-rejection test suite
..\backend\.venv\Scripts\python.exe -m pytest ..\tests\test_lean_validator.py -v
```

> **Windows MSI Note**: The pre-compiled standalone `buildercost_validator.exe` is bundled directly inside `BuilderCostStudio-1.0.0-x64.msi` and executes with zero dependency on `elan` or `lake` being installed on the user's machine.
