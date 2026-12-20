import Lean.Data.Json

namespace BuilderCost

open Lean

structure ComponentItem where
  name : String
  category : String
  unit : String
  qty_milli : Nat
  base_unit_cost_cents : Nat
  adjusted_unit_cost_cents : Nat
  adjusted_total_cents : Nat
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure LaborItem where
  trade : String
  hours_milli : Nat
  base_hourly_rate_cents : Nat
  adjusted_hourly_rate_cents : Nat
  adjusted_total_cents : Nat
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure EstimateInput where
  footprint_sqft_milli : Nat
  conditioned_sqft_milli : Nat
  stories : Nat
  material_multiplier_bps : Nat
  labor_multiplier_bps : Nat
  overhead_bps : Nat
  material_adjusted_total_cents : Nat
  labor_adjusted_total_cents : Nat
  subtotal_adjusted_cents : Nat
  overhead_cents : Nat
  grand_total_cents : Nat
  components : List ComponentItem
  labor : List LaborItem
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure ComputedTotals where
  material_adjusted_total_cents : Nat
  labor_adjusted_total_cents : Nat
  subtotal_adjusted_cents : Nat
  overhead_cents : Nat
  grand_total_cents : Nat
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure ValidationResult where
  valid : Bool
  exit_code : Nat
  lean_version : String
  theorem_ref : String
  checked_invariants : List String
  errors : List String
  computed : ComputedTotals
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

end BuilderCost
