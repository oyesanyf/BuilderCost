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

structure PhaseItem where
  phase : String
  low_cents : Nat
  medium_cents : Nat
  high_cents : Nat
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure BundleInput where
  low : EstimateInput
  medium : EstimateInput
  high : EstimateInput
  project_scope : String
  existing_structures : List String
  fx_rate_micros : Nat
  low_local_cents : Nat
  medium_local_cents : Nat
  high_local_cents : Nat
  phases : List PhaseItem
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

structure BundleValidationResult where
  valid : Bool
  exit_code : Nat
  lean_version : String
  theorem_ref : String
  checked_invariants : List String
  errors : List String
  low_result : ValidationResult
  medium_result : ValidationResult
  high_result : ValidationResult
  tier_ordering_verified : Bool
  cross_tier_consistency_verified : Bool
  renovation_scope_verified : Bool
  fx_conversion_verified : Bool
  phase_conservation_verified : Bool
  deriving Repr, BEq, DecidableEq, FromJson, ToJson

end BuilderCost
