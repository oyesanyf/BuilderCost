import BuilderCost.Types

namespace BuilderCost

def roundBps (a b : Nat) : Nat :=
  (a * b + 5000) / 10000

def roundMilli (q u : Nat) : Nat :=
  (q * u + 500) / 1000

def roundMicros (a f : Nat) : Nat :=
  (a * f + 500000) / 1000000

def canonicalCategories : List String :=
  [ "foundation"
  , "masonry_concrete"
  , "framing"
  , "roofing"
  , "ceiling"
  , "exterior"
  , "windows_doors"
  , "plumbing"
  , "electrical"
  , "hvac"
  , "interior_finishes"
  , "insulation"
  , "sitework"
  , "permits_approvals"
  , "debris_waste"
  ]

def canonicalExistingStructures : List String :=
  [ "foundation"
  , "structural_frame"
  , "roof_structure"
  , "exterior_shell"
  , "site_utilities"
  , "vertical_hardscape"
  , "windows_doors"
  , "mep_roughin"
  ]

def canonicalProjectScopes : List String :=
  [ "new_build"
  , "renovation"
  ]

def checkedInvariantsList : List String :=
  [ "non_empty_components_and_labor"
  , "positive_dimensions_and_quantities"
  , "valid_component_categories"
  , "dimensional_footprint_story_consistency"
  , "overhead_within_bounds"
  , "exact_material_line_arithmetic"
  , "exact_labor_line_arithmetic"
  , "exact_subtotal_overhead_grand_total_conservation"
  ]

def checkedBundleInvariantsList : List String :=
  checkedInvariantsList ++
  [ "cross_tier_parameter_consistency"
  , "multi_tier_monotonic_ordering"
  , "per_line_tier_monotonic_ordering"
  , "renovation_scope_zero_leakage"
  , "fx_local_currency_exactness"
  , "five_phase_benchmark_conservation"
  ]

def nonEmptyText (s : String) : Bool :=
  s.toList.any (fun ch => !ch.isWhitespace)

def sumMaterialAdjusted (cs : List ComponentItem) : Nat :=
  cs.foldl (fun acc c => acc + c.adjusted_total_cents) 0

def sumLaborAdjusted (ls : List LaborItem) : Nat :=
  ls.foldl (fun acc l => acc + l.adjusted_total_cents) 0

def sumPhaseLow (ps : List PhaseItem) : Nat :=
  ps.foldl (fun acc p => acc + p.low_cents) 0

def sumPhaseMed (ps : List PhaseItem) : Nat :=
  ps.foldl (fun acc p => acc + p.medium_cents) 0

def sumPhaseHigh (ps : List PhaseItem) : Nat :=
  ps.foldl (fun acc p => acc + p.high_cents) 0

def validComponentBool (matMultBps : Nat) (c : ComponentItem) : Bool :=
  nonEmptyText c.name &&
  nonEmptyText c.unit &&
  canonicalCategories.contains c.category &&
  decide (c.qty_milli > 0) &&
  decide (c.base_unit_cost_cents > 0) &&
  decide (c.adjusted_unit_cost_cents = roundBps c.base_unit_cost_cents matMultBps) &&
  decide (c.adjusted_total_cents = roundMilli c.qty_milli c.adjusted_unit_cost_cents)

def validLaborBool (labMultBps : Nat) (l : LaborItem) : Bool :=
  nonEmptyText l.trade &&
  decide (l.hours_milli > 0) &&
  decide (l.base_hourly_rate_cents > 0) &&
  decide (l.adjusted_hourly_rate_cents = roundBps l.base_hourly_rate_cents labMultBps) &&
  decide (l.adjusted_total_cents = roundMilli l.hours_milli l.adjusted_hourly_rate_cents)

def validateEstimateBool (e : EstimateInput) : Bool :=
  decide (e.components.length > 0) &&
  decide (e.labor.length > 0) &&
  decide (e.footprint_sqft_milli > 0) &&
  decide (e.conditioned_sqft_milli > 0) &&
  decide (1 ≤ e.stories) &&
  decide (e.stories ≤ 20) &&
  decide (e.conditioned_sqft_milli ≤ e.footprint_sqft_milli * e.stories * 110 / 100) &&
  decide (e.material_multiplier_bps > 0) &&
  decide (e.labor_multiplier_bps > 0) &&
  decide (e.overhead_bps ≤ 5000) &&
  e.components.all (validComponentBool e.material_multiplier_bps) &&
  e.labor.all (validLaborBool e.labor_multiplier_bps) &&
  decide (e.material_adjusted_total_cents = sumMaterialAdjusted e.components) &&
  decide (e.labor_adjusted_total_cents = sumLaborAdjusted e.labor) &&
  decide (e.subtotal_adjusted_cents = e.material_adjusted_total_cents + e.labor_adjusted_total_cents) &&
  decide (e.overhead_cents = roundBps e.subtotal_adjusted_cents e.overhead_bps) &&
  decide (e.grand_total_cents = e.subtotal_adjusted_cents + e.overhead_cents)

structure ValidComponentProp (matMultBps : Nat) (c : ComponentItem) : Prop where
  name_nonempty : nonEmptyText c.name = true
  unit_nonempty : nonEmptyText c.unit = true
  category_valid : c.category ∈ canonicalCategories
  qty_pos : c.qty_milli > 0
  base_unit_cost_pos : c.base_unit_cost_cents > 0
  adjusted_unit_cost_eq : c.adjusted_unit_cost_cents = roundBps c.base_unit_cost_cents matMultBps
  adjusted_total_eq : c.adjusted_total_cents = roundMilli c.qty_milli c.adjusted_unit_cost_cents

structure ValidLaborProp (labMultBps : Nat) (l : LaborItem) : Prop where
  trade_nonempty : nonEmptyText l.trade = true
  hours_pos : l.hours_milli > 0
  base_hourly_rate_pos : l.base_hourly_rate_cents > 0
  adjusted_hourly_rate_eq : l.adjusted_hourly_rate_cents = roundBps l.base_hourly_rate_cents labMultBps
  adjusted_total_eq : l.adjusted_total_cents = roundMilli l.hours_milli l.adjusted_hourly_rate_cents

structure ValidEstimateProp (e : EstimateInput) : Prop where
  components_nonempty : e.components.length > 0
  labor_nonempty : e.labor.length > 0
  footprint_pos : e.footprint_sqft_milli > 0
  conditioned_pos : e.conditioned_sqft_milli > 0
  stories_ge_one : 1 ≤ e.stories
  stories_le_twenty : e.stories ≤ 20
  dimensional_consistent : e.conditioned_sqft_milli ≤ e.footprint_sqft_milli * e.stories * 110 / 100
  material_mult_pos : e.material_multiplier_bps > 0
  labor_mult_pos : e.labor_multiplier_bps > 0
  overhead_bounded : e.overhead_bps ≤ 5000
  components_valid : ∀ c, c ∈ e.components → ValidComponentProp e.material_multiplier_bps c
  labor_valid : ∀ l, l ∈ e.labor → ValidLaborProp e.labor_multiplier_bps l
  material_sum_eq : e.material_adjusted_total_cents = sumMaterialAdjusted e.components
  labor_sum_eq : e.labor_adjusted_total_cents = sumLaborAdjusted e.labor
  subtotal_eq : e.subtotal_adjusted_cents = e.material_adjusted_total_cents + e.labor_adjusted_total_cents
  overhead_eq : e.overhead_cents = roundBps e.subtotal_adjusted_cents e.overhead_bps
  grand_total_eq : e.grand_total_cents = e.subtotal_adjusted_cents + e.overhead_cents

theorem validComponent_iff (matMultBps : Nat) (c : ComponentItem) :
    validComponentBool matMultBps c = true ↔ ValidComponentProp matMultBps c := by
  constructor
  · intro h
    unfold validComponentBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq, List.contains_iff_mem] at h
    rcases h with ⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩
    exact ⟨h1, h2, h3, h4, h5, h6, h7⟩
  · intro h
    rcases h with ⟨h1, h2, h3, h4, h5, h6, h7⟩
    unfold validComponentBool
    simp only [Bool.and_eq_true, decide_eq_true_eq, List.contains_iff_mem]
    exact ⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩

theorem validLabor_iff (labMultBps : Nat) (l : LaborItem) :
    validLaborBool labMultBps l = true ↔ ValidLaborProp labMultBps l := by
  constructor
  · intro h
    unfold validLaborBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq] at h
    rcases h with ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩
    exact ⟨h1, h2, h3, h4, h5⟩
  · intro h
    rcases h with ⟨h1, h2, h3, h4, h5⟩
    unfold validLaborBool
    simp only [Bool.and_eq_true, decide_eq_true_eq]
    exact ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩

theorem validateEstimate_sound (e : EstimateInput) :
    validateEstimateBool e = true → ValidEstimateProp e := by
  intro h
  unfold validateEstimateBool at h
  simp only [Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true] at h
  rcases h with ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩, h11⟩, h12⟩, h13⟩, h14⟩, h15⟩, h16⟩, h17⟩
  exact
    { components_nonempty := h1
      labor_nonempty := h2
      footprint_pos := h3
      conditioned_pos := h4
      stories_ge_one := h5
      stories_le_twenty := h6
      dimensional_consistent := h7
      material_mult_pos := h8
      labor_mult_pos := h9
      overhead_bounded := h10
      components_valid := fun c hc => (validComponent_iff e.material_multiplier_bps c).mp (h11 c hc)
      labor_valid := fun l hl => (validLabor_iff e.labor_multiplier_bps l).mp (h12 l hl)
      material_sum_eq := h13
      labor_sum_eq := h14
      subtotal_eq := h15
      overhead_eq := h16
      grand_total_eq := h17 }

theorem validateEstimate_complete (e : EstimateInput) :
    ValidEstimateProp e → validateEstimateBool e = true := by
  intro h
  rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16, h17⟩
  unfold validateEstimateBool
  simp only [Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true]
  refine ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩, ?_⟩, ?_⟩, h13⟩, h14⟩, h15⟩, h16⟩, h17⟩
  · intro c hc
    exact (validComponent_iff e.material_multiplier_bps c).mpr (h11 c hc)
  · intro l hl
    exact (validLabor_iff e.labor_multiplier_bps l).mpr (h12 l hl)

theorem grand_total_ge_subtotal (e : EstimateInput) :
    ValidEstimateProp e → e.grand_total_cents ≥ e.subtotal_adjusted_cents := by
  intro h
  have hgt := h.grand_total_eq
  omega

-- ============================================================================
-- Multi-Tier Bundle, Renovation Zero-Leakage, FX, and 5-Phase Conservation
-- ============================================================================

def componentsMonotonicBool : List ComponentItem → List ComponentItem → List ComponentItem → Bool
  | [], [], [] => true
  | a :: as, b :: bs, c :: cs =>
      decide (a.adjusted_total_cents ≤ b.adjusted_total_cents) &&
      decide (b.adjusted_total_cents ≤ c.adjusted_total_cents) &&
      componentsMonotonicBool as bs cs
  | _, _, _ => false

def ComponentsMonotonicProp : List ComponentItem → List ComponentItem → List ComponentItem → Prop
  | [], [], [] => True
  | a :: as, b :: bs, c :: cs =>
      a.adjusted_total_cents ≤ b.adjusted_total_cents ∧
      b.adjusted_total_cents ≤ c.adjusted_total_cents ∧
      ComponentsMonotonicProp as bs cs
  | _, _, _ => False

theorem componentsMonotonic_iff :
    ∀ (xs ys zs : List ComponentItem),
      componentsMonotonicBool xs ys zs = true ↔ ComponentsMonotonicProp xs ys zs
  | [], [], [] => by simp [componentsMonotonicBool, ComponentsMonotonicProp]
  | a :: as, b :: bs, c :: cs => by
      simp only [componentsMonotonicBool, ComponentsMonotonicProp, Bool.and_eq_true, decide_eq_true_eq]
      rw [componentsMonotonic_iff as bs cs]
      constructor
      · rintro ⟨⟨h1, h2⟩, h3⟩; exact ⟨h1, h2, h3⟩
      · rintro ⟨h1, h2, h3⟩; exact ⟨⟨h1, h2⟩, h3⟩
  | [], _ :: _, _ => by simp [componentsMonotonicBool, ComponentsMonotonicProp]
  | [], [], _ :: _ => by simp [componentsMonotonicBool, ComponentsMonotonicProp]
  | _ :: _, [], _ => by simp [componentsMonotonicBool, ComponentsMonotonicProp]
  | _ :: _, _ :: _, [] => by simp [componentsMonotonicBool, ComponentsMonotonicProp]

def laborMonotonicBool : List LaborItem → List LaborItem → List LaborItem → Bool
  | [], [], [] => true
  | a :: as, b :: bs, c :: cs =>
      decide (a.adjusted_total_cents ≤ b.adjusted_total_cents) &&
      decide (b.adjusted_total_cents ≤ c.adjusted_total_cents) &&
      laborMonotonicBool as bs cs
  | _, _, _ => false

def LaborMonotonicProp : List LaborItem → List LaborItem → List LaborItem → Prop
  | [], [], [] => True
  | a :: as, b :: bs, c :: cs =>
      a.adjusted_total_cents ≤ b.adjusted_total_cents ∧
      b.adjusted_total_cents ≤ c.adjusted_total_cents ∧
      LaborMonotonicProp as bs cs
  | _, _, _ => False

theorem laborMonotonic_iff :
    ∀ (xs ys zs : List LaborItem),
      laborMonotonicBool xs ys zs = true ↔ LaborMonotonicProp xs ys zs
  | [], [], [] => by simp [laborMonotonicBool, LaborMonotonicProp]
  | a :: as, b :: bs, c :: cs => by
      simp only [laborMonotonicBool, LaborMonotonicProp, Bool.and_eq_true, decide_eq_true_eq]
      rw [laborMonotonic_iff as bs cs]
      constructor
      · rintro ⟨⟨h1, h2⟩, h3⟩; exact ⟨h1, h2, h3⟩
      · rintro ⟨h1, h2, h3⟩; exact ⟨⟨h1, h2⟩, h3⟩
  | [], _ :: _, _ => by simp [laborMonotonicBool, LaborMonotonicProp]
  | [], [], _ :: _ => by simp [laborMonotonicBool, LaborMonotonicProp]
  | _ :: _, [], _ => by simp [laborMonotonicBool, LaborMonotonicProp]
  | _ :: _, _ :: _, [] => by simp [laborMonotonicBool, LaborMonotonicProp]

def crossTierConsistentBool (b : BundleInput) : Bool :=
  decide (b.low.footprint_sqft_milli = b.medium.footprint_sqft_milli) &&
  decide (b.medium.footprint_sqft_milli = b.high.footprint_sqft_milli) &&
  decide (b.low.conditioned_sqft_milli = b.medium.conditioned_sqft_milli) &&
  decide (b.medium.conditioned_sqft_milli = b.high.conditioned_sqft_milli) &&
  decide (b.low.stories = b.medium.stories) &&
  decide (b.medium.stories = b.high.stories) &&
  decide (b.low.material_multiplier_bps = b.medium.material_multiplier_bps) &&
  decide (b.medium.material_multiplier_bps = b.high.material_multiplier_bps) &&
  decide (b.low.labor_multiplier_bps = b.medium.labor_multiplier_bps) &&
  decide (b.medium.labor_multiplier_bps = b.high.labor_multiplier_bps) &&
  decide (b.low.overhead_bps = b.medium.overhead_bps) &&
  decide (b.medium.overhead_bps = b.high.overhead_bps) &&
  decide (b.low.components.length = b.medium.components.length) &&
  decide (b.medium.components.length = b.high.components.length) &&
  decide (b.low.labor.length = b.medium.labor.length) &&
  decide (b.medium.labor.length = b.high.labor.length)

structure CrossTierConsistentProp (b : BundleInput) : Prop where
  footprint_lm : b.low.footprint_sqft_milli = b.medium.footprint_sqft_milli
  footprint_mh : b.medium.footprint_sqft_milli = b.high.footprint_sqft_milli
  conditioned_lm : b.low.conditioned_sqft_milli = b.medium.conditioned_sqft_milli
  conditioned_mh : b.medium.conditioned_sqft_milli = b.high.conditioned_sqft_milli
  stories_lm : b.low.stories = b.medium.stories
  stories_mh : b.medium.stories = b.high.stories
  mat_mult_lm : b.low.material_multiplier_bps = b.medium.material_multiplier_bps
  mat_mult_mh : b.medium.material_multiplier_bps = b.high.material_multiplier_bps
  lab_mult_lm : b.low.labor_multiplier_bps = b.medium.labor_multiplier_bps
  lab_mult_mh : b.medium.labor_multiplier_bps = b.high.labor_multiplier_bps
  overhead_lm : b.low.overhead_bps = b.medium.overhead_bps
  overhead_mh : b.medium.overhead_bps = b.high.overhead_bps
  comp_len_lm : b.low.components.length = b.medium.components.length
  comp_len_mh : b.medium.components.length = b.high.components.length
  lab_len_lm : b.low.labor.length = b.medium.labor.length
  lab_len_mh : b.medium.labor.length = b.high.labor.length

theorem crossTierConsistent_iff (b : BundleInput) :
    crossTierConsistentBool b = true ↔ CrossTierConsistentProp b := by
  constructor
  · intro h
    unfold crossTierConsistentBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq] at h
    rcases h with ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩, h11⟩, h12⟩, h13⟩, h14⟩, h15⟩, h16⟩
    exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16⟩
  · intro h
    rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16⟩
    unfold crossTierConsistentBool
    simp only [Bool.and_eq_true, decide_eq_true_eq]
    exact ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩, h11⟩, h12⟩, h13⟩, h14⟩, h15⟩, h16⟩

def tierMonotonicBool (b : BundleInput) : Bool :=
  decide (b.low.material_adjusted_total_cents ≤ b.medium.material_adjusted_total_cents) &&
  decide (b.medium.material_adjusted_total_cents ≤ b.high.material_adjusted_total_cents) &&
  decide (b.low.labor_adjusted_total_cents ≤ b.medium.labor_adjusted_total_cents) &&
  decide (b.medium.labor_adjusted_total_cents ≤ b.high.labor_adjusted_total_cents) &&
  decide (b.low.subtotal_adjusted_cents ≤ b.medium.subtotal_adjusted_cents) &&
  decide (b.medium.subtotal_adjusted_cents ≤ b.high.subtotal_adjusted_cents) &&
  decide (b.low.overhead_cents ≤ b.medium.overhead_cents) &&
  decide (b.medium.overhead_cents ≤ b.high.overhead_cents) &&
  decide (b.low.grand_total_cents ≤ b.medium.grand_total_cents) &&
  decide (b.medium.grand_total_cents ≤ b.high.grand_total_cents) &&
  componentsMonotonicBool b.low.components b.medium.components b.high.components &&
  laborMonotonicBool b.low.labor b.medium.labor b.high.labor

structure TierMonotonicProp (b : BundleInput) : Prop where
  mat_low_le_med : b.low.material_adjusted_total_cents ≤ b.medium.material_adjusted_total_cents
  mat_med_le_high : b.medium.material_adjusted_total_cents ≤ b.high.material_adjusted_total_cents
  lab_low_le_med : b.low.labor_adjusted_total_cents ≤ b.medium.labor_adjusted_total_cents
  lab_med_le_high : b.medium.labor_adjusted_total_cents ≤ b.high.labor_adjusted_total_cents
  sub_low_le_med : b.low.subtotal_adjusted_cents ≤ b.medium.subtotal_adjusted_cents
  sub_med_le_high : b.medium.subtotal_adjusted_cents ≤ b.high.subtotal_adjusted_cents
  ovh_low_le_med : b.low.overhead_cents ≤ b.medium.overhead_cents
  ovh_med_le_high : b.medium.overhead_cents ≤ b.high.overhead_cents
  grand_low_le_med : b.low.grand_total_cents ≤ b.medium.grand_total_cents
  grand_med_le_high : b.medium.grand_total_cents ≤ b.high.grand_total_cents
  components_mono : ComponentsMonotonicProp b.low.components b.medium.components b.high.components
  labor_mono : LaborMonotonicProp b.low.labor b.medium.labor b.high.labor

theorem tierMonotonic_iff (b : BundleInput) :
    tierMonotonicBool b = true ↔ TierMonotonicProp b := by
  constructor
  · intro h
    unfold tierMonotonicBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq] at h
    rcases h with ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩, h11⟩, h12⟩
    exact
      { mat_low_le_med := h1
        mat_med_le_high := h2
        lab_low_le_med := h3
        lab_med_le_high := h4
        sub_low_le_med := h5
        sub_med_le_high := h6
        ovh_low_le_med := h7
        ovh_med_le_high := h8
        grand_low_le_med := h9
        grand_med_le_high := h10
        components_mono := (componentsMonotonic_iff _ _ _).mp h11
        labor_mono := (laborMonotonic_iff _ _ _).mp h12 }
  · intro h
    rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12⟩
    unfold tierMonotonicBool
    simp only [Bool.and_eq_true, decide_eq_true_eq]
    exact ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩, h10⟩,
      (componentsMonotonic_iff _ _ _).mpr h11⟩,
      (laborMonotonic_iff _ _ _).mpr h12⟩

def componentAllowedUnderScopeBool (scope : String) (existing : List String) (c : ComponentItem) : Bool :=
  if scope = "renovation" then
    decide (!existing.contains "foundation" ∨ c.category ≠ "foundation") &&
    decide (!existing.contains "roof_structure" ∨ c.category ≠ "roofing") &&
    decide (!existing.contains "exterior_shell" ∨ c.category ≠ "exterior") &&
    decide (!existing.contains "windows_doors" ∨ c.category ≠ "windows_doors") &&
    decide (!existing.contains "site_utilities" ∨ c.category ≠ "sitework") &&
    decide (!(existing.contains "foundation" && existing.contains "structural_frame") ∨ c.category ≠ "masonry_concrete")
  else
    true

def ComponentAllowedUnderScopeProp (scope : String) (existing : List String) (c : ComponentItem) : Prop :=
  scope = "renovation" →
    ("foundation" ∈ existing → c.category ≠ "foundation") ∧
    ("roof_structure" ∈ existing → c.category ≠ "roofing") ∧
    ("exterior_shell" ∈ existing → c.category ≠ "exterior") ∧
    ("windows_doors" ∈ existing → c.category ≠ "windows_doors") ∧
    ("site_utilities" ∈ existing → c.category ≠ "sitework") ∧
    ("foundation" ∈ existing ∧ "structural_frame" ∈ existing → c.category ≠ "masonry_concrete")

private theorem not_contains_or_ne_iff (xs : List String) (k cat target : String) :
    ((!xs.contains k) = true ∨ cat ≠ target) ↔ (k ∈ xs → cat ≠ target) := by
  constructor
  · intro h hk
    rcases h with hnc | hne
    · have hc : xs.contains k = true := List.contains_iff_mem.mpr hk
      rw [hc] at hnc
      cases hnc
    · exact hne
  · intro h
    by_cases hk : k ∈ xs
    · exact Or.inr (h hk)
    · exact Or.inl (by simp [hk])

private theorem not_both_contains_or_ne_iff (xs : List String) (k1 k2 cat target : String) :
    ((!(xs.contains k1 && xs.contains k2)) = true ∨ cat ≠ target) ↔
      (k1 ∈ xs ∧ k2 ∈ xs → cat ≠ target) := by
  constructor
  · intro h hk
    rcases hk with ⟨hk1, hk2⟩
    rcases h with hnc | hne
    · have hc1 : xs.contains k1 = true := List.contains_iff_mem.mpr hk1
      have hc2 : xs.contains k2 = true := List.contains_iff_mem.mpr hk2
      rw [hc1, hc2] at hnc
      cases hnc
    · exact hne
  · intro h
    by_cases hk1 : k1 ∈ xs
    · by_cases hk2 : k2 ∈ xs
      · exact Or.inr (h ⟨hk1, hk2⟩)
      · exact Or.inl (by simp [hk1, hk2])
    · exact Or.inl (by simp [hk1])

theorem componentAllowedUnderScope_iff (scope : String) (existing : List String) (c : ComponentItem) :
    componentAllowedUnderScopeBool scope existing c = true ↔
      ComponentAllowedUnderScopeProp scope existing c := by
  unfold componentAllowedUnderScopeBool ComponentAllowedUnderScopeProp
  by_cases hs : scope = "renovation"
  · simp only [hs, ↓reduceIte, Bool.and_eq_true, decide_eq_true_eq, true_implies]
    rw [not_contains_or_ne_iff, not_contains_or_ne_iff, not_contains_or_ne_iff,
      not_contains_or_ne_iff, not_contains_or_ne_iff, not_both_contains_or_ne_iff]
    constructor
    · rintro ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩; exact ⟨h1, h2, h3, h4, h5, h6⟩
    · rintro ⟨h1, h2, h3, h4, h5, h6⟩; exact ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩
  · simp [hs]

def validRenovationScopeBool (b : BundleInput) : Bool :=
  canonicalProjectScopes.contains b.project_scope &&
  b.existing_structures.all (fun k => canonicalExistingStructures.contains k) &&
  decide (b.project_scope = "new_build" → b.existing_structures = []) &&
  b.low.components.all (componentAllowedUnderScopeBool b.project_scope b.existing_structures) &&
  b.medium.components.all (componentAllowedUnderScopeBool b.project_scope b.existing_structures) &&
  b.high.components.all (componentAllowedUnderScopeBool b.project_scope b.existing_structures)

structure ValidRenovationScopeProp (b : BundleInput) : Prop where
  scope_valid : b.project_scope ∈ canonicalProjectScopes
  existing_keys_valid : ∀ k, k ∈ b.existing_structures → k ∈ canonicalExistingStructures
  new_build_no_exclusions : b.project_scope = "new_build" → b.existing_structures = []
  low_no_leakage : ∀ c, c ∈ b.low.components → ComponentAllowedUnderScopeProp b.project_scope b.existing_structures c
  med_no_leakage : ∀ c, c ∈ b.medium.components → ComponentAllowedUnderScopeProp b.project_scope b.existing_structures c
  high_no_leakage : ∀ c, c ∈ b.high.components → ComponentAllowedUnderScopeProp b.project_scope b.existing_structures c

theorem validRenovationScope_iff (b : BundleInput) :
    validRenovationScopeBool b = true ↔ ValidRenovationScopeProp b := by
  constructor
  · intro h
    unfold validRenovationScopeBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq, List.contains_iff_mem, List.all_eq_true] at h
    rcases h with ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩
    exact
      { scope_valid := h1
        existing_keys_valid := h2
        new_build_no_exclusions := h3
        low_no_leakage := fun c hc => (componentAllowedUnderScope_iff _ _ c).mp (h4 c hc)
        med_no_leakage := fun c hc => (componentAllowedUnderScope_iff _ _ c).mp (h5 c hc)
        high_no_leakage := fun c hc => (componentAllowedUnderScope_iff _ _ c).mp (h6 c hc) }
  · intro h
    rcases h with ⟨h1, h2, h3, h4, h5, h6⟩
    unfold validRenovationScopeBool
    simp only [Bool.and_eq_true, decide_eq_true_eq, List.contains_iff_mem, List.all_eq_true]
    refine ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, ?_⟩, ?_⟩, ?_⟩
    · intro c hc; exact (componentAllowedUnderScope_iff _ _ c).mpr (h4 c hc)
    · intro c hc; exact (componentAllowedUnderScope_iff _ _ c).mpr (h5 c hc)
    · intro c hc; exact (componentAllowedUnderScope_iff _ _ c).mpr (h6 c hc)

def validFxConversionBool (b : BundleInput) : Bool :=
  decide (b.fx_rate_micros > 0) &&
  decide (b.low_local_cents = roundMicros b.low.grand_total_cents b.fx_rate_micros) &&
  decide (b.medium_local_cents = roundMicros b.medium.grand_total_cents b.fx_rate_micros) &&
  decide (b.high_local_cents = roundMicros b.high.grand_total_cents b.fx_rate_micros)

structure ValidFxConversionProp (b : BundleInput) : Prop where
  fx_pos : b.fx_rate_micros > 0
  low_local_eq : b.low_local_cents = roundMicros b.low.grand_total_cents b.fx_rate_micros
  med_local_eq : b.medium_local_cents = roundMicros b.medium.grand_total_cents b.fx_rate_micros
  high_local_eq : b.high_local_cents = roundMicros b.high.grand_total_cents b.fx_rate_micros

theorem validFxConversion_iff (b : BundleInput) :
    validFxConversionBool b = true ↔ ValidFxConversionProp b := by
  constructor
  · intro h
    unfold validFxConversionBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq] at h
    rcases h with ⟨⟨⟨h1, h2⟩, h3⟩, h4⟩
    exact ⟨h1, h2, h3, h4⟩
  · intro h
    rcases h with ⟨h1, h2, h3, h4⟩
    unfold validFxConversionBool
    simp only [Bool.and_eq_true, decide_eq_true_eq]
    exact ⟨⟨⟨h1, h2⟩, h3⟩, h4⟩

def validPhaseBool (p : PhaseItem) : Bool :=
  nonEmptyText p.phase &&
  decide (p.low_cents ≤ p.medium_cents) &&
  decide (p.medium_cents ≤ p.high_cents)

structure ValidPhaseProp (p : PhaseItem) : Prop where
  phase_nonempty : nonEmptyText p.phase = true
  low_le_med : p.low_cents ≤ p.medium_cents
  med_le_high : p.medium_cents ≤ p.high_cents

theorem validPhase_iff (p : PhaseItem) :
    validPhaseBool p = true ↔ ValidPhaseProp p := by
  constructor
  · intro h
    unfold validPhaseBool at h
    simp only [Bool.and_eq_true, decide_eq_true_eq] at h
    rcases h with ⟨⟨h1, h2⟩, h3⟩
    exact ⟨h1, h2, h3⟩
  · intro h
    rcases h with ⟨h1, h2, h3⟩
    unfold validPhaseBool
    simp only [Bool.and_eq_true, decide_eq_true_eq]
    exact ⟨⟨h1, h2⟩, h3⟩

def validPhasesConservationBool (b : BundleInput) : Bool :=
  if b.phases.isEmpty then true
  else
    b.phases.all validPhaseBool &&
    decide (sumPhaseLow b.phases = b.low.grand_total_cents) &&
    decide (sumPhaseMed b.phases = b.medium.grand_total_cents) &&
    decide (sumPhaseHigh b.phases = b.high.grand_total_cents)

def ValidPhasesConservationProp (b : BundleInput) : Prop :=
  b.phases ≠ [] →
    (∀ p, p ∈ b.phases → ValidPhaseProp p) ∧
    sumPhaseLow b.phases = b.low.grand_total_cents ∧
    sumPhaseMed b.phases = b.medium.grand_total_cents ∧
    sumPhaseHigh b.phases = b.high.grand_total_cents

theorem validPhasesConservation_iff (b : BundleInput) :
    validPhasesConservationBool b = true ↔ ValidPhasesConservationProp b := by
  unfold validPhasesConservationBool ValidPhasesConservationProp
  cases hps : b.phases with
  | nil =>
      simp
  | cons p ps =>
      simp only [List.isEmpty_cons, Bool.false_eq_true, ↓reduceIte, ne_eq, reduceCtorEq,
        not_false_eq_true, true_implies, Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true]
      constructor
      · rintro ⟨⟨⟨h1, h2⟩, h3⟩, h4⟩
        exact ⟨fun x hx => (validPhase_iff x).mp (h1 x hx), h2, h3, h4⟩
      · rintro ⟨h1, h2, h3, h4⟩
        exact ⟨⟨⟨fun x hx => (validPhase_iff x).mpr (h1 x hx), h2⟩, h3⟩, h4⟩

def validateBundleBool (b : BundleInput) : Bool :=
  validateEstimateBool b.low &&
  validateEstimateBool b.medium &&
  validateEstimateBool b.high &&
  crossTierConsistentBool b &&
  tierMonotonicBool b &&
  validRenovationScopeBool b &&
  validFxConversionBool b &&
  validPhasesConservationBool b

structure ValidBundleProp (b : BundleInput) : Prop where
  low_valid : ValidEstimateProp b.low
  medium_valid : ValidEstimateProp b.medium
  high_valid : ValidEstimateProp b.high
  cross_tier_consistent : CrossTierConsistentProp b
  tier_monotonic : TierMonotonicProp b
  renovation_scope_valid : ValidRenovationScopeProp b
  fx_valid : ValidFxConversionProp b
  phases_conserved : ValidPhasesConservationProp b

theorem validateBundle_sound (b : BundleInput) :
    validateBundleBool b = true → ValidBundleProp b := by
  intro h
  unfold validateBundleBool at h
  simp only [Bool.and_eq_true] at h
  rcases h with ⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩
  exact
    { low_valid := validateEstimate_sound b.low h1
      medium_valid := validateEstimate_sound b.medium h2
      high_valid := validateEstimate_sound b.high h3
      cross_tier_consistent := (crossTierConsistent_iff b).mp h4
      tier_monotonic := (tierMonotonic_iff b).mp h5
      renovation_scope_valid := (validRenovationScope_iff b).mp h6
      fx_valid := (validFxConversion_iff b).mp h7
      phases_conserved := (validPhasesConservation_iff b).mp h8 }

theorem validateBundle_complete (b : BundleInput) :
    ValidBundleProp b → validateBundleBool b = true := by
  intro h
  rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩
  unfold validateBundleBool
  simp only [Bool.and_eq_true]
  exact ⟨⟨⟨⟨⟨⟨⟨validateEstimate_complete b.low h1,
    validateEstimate_complete b.medium h2⟩,
    validateEstimate_complete b.high h3⟩,
    (crossTierConsistent_iff b).mpr h4⟩,
    (tierMonotonic_iff b).mpr h5⟩,
    (validRenovationScope_iff b).mpr h6⟩,
    (validFxConversion_iff b).mpr h7⟩,
    (validPhasesConservation_iff b).mpr h8⟩

theorem roundMicros_mono {a b f : Nat} (h : a ≤ b) :
    roundMicros a f ≤ roundMicros b f := by
  unfold roundMicros
  apply Nat.div_le_div_right
  have hm : a * f ≤ b * f := Nat.mul_le_mul_right f h
  omega

theorem bundle_grand_total_monotonic (b : BundleInput) (h : ValidBundleProp b) :
    b.low.grand_total_cents ≤ b.medium.grand_total_cents ∧
      b.medium.grand_total_cents ≤ b.high.grand_total_cents :=
  ⟨h.tier_monotonic.grand_low_le_med, h.tier_monotonic.grand_med_le_high⟩

theorem bundle_local_currency_monotonic (b : BundleInput) (h : ValidBundleProp b) :
    b.low_local_cents ≤ b.medium_local_cents ∧ b.medium_local_cents ≤ b.high_local_cents := by
  constructor
  · rw [h.fx_valid.low_local_eq, h.fx_valid.med_local_eq]
    exact roundMicros_mono h.tier_monotonic.grand_low_le_med
  · rw [h.fx_valid.med_local_eq, h.fx_valid.high_local_eq]
    exact roundMicros_mono h.tier_monotonic.grand_med_le_high

theorem renovation_no_foundation_leakage (b : BundleInput) (h : ValidBundleProp b)
    (hscope : b.project_scope = "renovation")
    (hexist : "foundation" ∈ b.existing_structures) :
    ∀ c, c ∈ b.medium.components → c.category ≠ "foundation" := by
  intro c hc
  exact (h.renovation_scope_valid.med_no_leakage c hc hscope).1 hexist

theorem renovation_no_roofing_leakage (b : BundleInput) (h : ValidBundleProp b)
    (hscope : b.project_scope = "renovation")
    (hexist : "roof_structure" ∈ b.existing_structures) :
    ∀ c, c ∈ b.medium.components → c.category ≠ "roofing" := by
  intro c hc
  exact (h.renovation_scope_valid.med_no_leakage c hc hscope).2.1 hexist

theorem renovation_no_sitework_leakage (b : BundleInput) (h : ValidBundleProp b)
    (hscope : b.project_scope = "renovation")
    (hexist : "site_utilities" ∈ b.existing_structures) :
    ∀ c, c ∈ b.medium.components → c.category ≠ "sitework" := by
  intro c hc
  exact (h.renovation_scope_valid.med_no_leakage c hc hscope).2.2.2.2.1 hexist

theorem renovation_no_structural_masonry_leakage (b : BundleInput) (h : ValidBundleProp b)
    (hscope : b.project_scope = "renovation")
    (hfound : "foundation" ∈ b.existing_structures)
    (hframe : "structural_frame" ∈ b.existing_structures) :
    ∀ c, c ∈ b.medium.components → c.category ≠ "masonry_concrete" := by
  intro c hc
  exact (h.renovation_scope_valid.med_no_leakage c hc hscope).2.2.2.2.2 ⟨hfound, hframe⟩

theorem bundle_phase_sum_exact (b : BundleInput) (h : ValidBundleProp b)
    (hne : b.phases ≠ []) :
    sumPhaseLow b.phases = b.low.grand_total_cents ∧
      sumPhaseMed b.phases = b.medium.grand_total_cents ∧
      sumPhaseHigh b.phases = b.high.grand_total_cents :=
  let ⟨_, hl, hm, hh⟩ := h.phases_conserved hne
  ⟨hl, hm, hh⟩

-- ============================================================================
-- Detailed Diagnostic Error Collectors & Executable Validators
-- ============================================================================

def computeTotals (e : EstimateInput) : ComputedTotals :=
  let matTotal := e.components.foldl
    (fun acc c => acc + roundMilli c.qty_milli (roundBps c.base_unit_cost_cents e.material_multiplier_bps)) 0
  let labTotal := e.labor.foldl
    (fun acc l => acc + roundMilli l.hours_milli (roundBps l.base_hourly_rate_cents e.labor_multiplier_bps)) 0
  let subtotal := matTotal + labTotal
  let overhead := roundBps subtotal e.overhead_bps
  let grandTotal := subtotal + overhead
  { material_adjusted_total_cents := matTotal
    labor_adjusted_total_cents := labTotal
    subtotal_adjusted_cents := subtotal
    overhead_cents := overhead
    grand_total_cents := grandTotal }

private def collectComponentErrors (matMultBps : Nat) (idx : Nat) (c : ComponentItem) : List String :=
  let errs : List String := []
  let errs := if !nonEmptyText c.name then
    errs ++ [s!"Component[{idx}]: name must not be empty"] else errs
  let errs := if !nonEmptyText c.unit then
    errs ++ [s!"Component[{idx}] ({c.name}): unit must not be empty"] else errs
  let errs := if !canonicalCategories.contains c.category then
    errs ++ [s!"Component[{idx}] ({c.name}): invalid category '{c.category}' (expected one of canonical categories)"] else errs
  let errs := if c.qty_milli == 0 then
    errs ++ [s!"Component[{idx}] ({c.name}): qty_milli must be > 0"] else errs
  let errs := if c.base_unit_cost_cents == 0 then
    errs ++ [s!"Component[{idx}] ({c.name}): base_unit_cost_cents must be > 0"] else errs
  let expectedAdjUnit := roundBps c.base_unit_cost_cents matMultBps
  let errs := if c.adjusted_unit_cost_cents != expectedAdjUnit then
    errs ++ [s!"Component[{idx}] ({c.name}): adjusted_unit_cost_cents ({c.adjusted_unit_cost_cents}) != roundBps({c.base_unit_cost_cents}, {matMultBps}) ({expectedAdjUnit})"] else errs
  let expectedTotal := roundMilli c.qty_milli c.adjusted_unit_cost_cents
  let errs := if c.adjusted_total_cents != expectedTotal then
    errs ++ [s!"Component[{idx}] ({c.name}): adjusted_total_cents ({c.adjusted_total_cents}) != roundMilli({c.qty_milli}, {c.adjusted_unit_cost_cents}) ({expectedTotal})"] else errs
  errs

private def collectLaborErrors (labMultBps : Nat) (idx : Nat) (l : LaborItem) : List String :=
  let errs : List String := []
  let errs := if !nonEmptyText l.trade then
    errs ++ [s!"Labor[{idx}]: trade must not be empty"] else errs
  let errs := if l.hours_milli == 0 then
    errs ++ [s!"Labor[{idx}] ({l.trade}): hours_milli must be > 0"] else errs
  let errs := if l.base_hourly_rate_cents == 0 then
    errs ++ [s!"Labor[{idx}] ({l.trade}): base_hourly_rate_cents must be > 0"] else errs
  let expectedAdjRate := roundBps l.base_hourly_rate_cents labMultBps
  let errs := if l.adjusted_hourly_rate_cents != expectedAdjRate then
    errs ++ [s!"Labor[{idx}] ({l.trade}): adjusted_hourly_rate_cents ({l.adjusted_hourly_rate_cents}) != roundBps({l.base_hourly_rate_cents}, {labMultBps}) ({expectedAdjRate})"] else errs
  let expectedTotal := roundMilli l.hours_milli l.adjusted_hourly_rate_cents
  let errs := if l.adjusted_total_cents != expectedTotal then
    errs ++ [s!"Labor[{idx}] ({l.trade}): adjusted_total_cents ({l.adjusted_total_cents}) != roundMilli({l.hours_milli}, {l.adjusted_hourly_rate_cents}) ({expectedTotal})"] else errs
  errs

private def collectIndexed {α : Type} (f : Nat → α → List String) (xs : List α) : List String :=
  let rec go (i : Nat) : List α → List String
    | [] => []
    | x :: rest => f i x ++ go (i + 1) rest
  go 0 xs

def collectErrors (e : EstimateInput) : List String :=
  let errs : List String := []
  let errs := if e.components.isEmpty then
    errs ++ ["Extraction error: components list must not be empty"] else errs
  let errs := if e.labor.isEmpty then
    errs ++ ["Extraction error: labor list must not be empty"] else errs
  let errs := if e.footprint_sqft_milli == 0 then
    errs ++ ["Extraction error: footprint_sqft_milli must be > 0"] else errs
  let errs := if e.conditioned_sqft_milli == 0 then
    errs ++ ["Extraction error: conditioned_sqft_milli must be > 0"] else errs
  let errs := if e.stories < 1 || e.stories > 20 then
    errs ++ [s!"Extraction error: stories must be between 1 and 20 (got {e.stories})"] else errs
  let maxConditioned := e.footprint_sqft_milli * e.stories * 110 / 100
  let errs := if e.conditioned_sqft_milli > maxConditioned then
    errs ++ [s!"Dimensional inconsistency: conditioned_sqft_milli ({e.conditioned_sqft_milli}) exceeds footprint_sqft_milli * stories * 110 / 100 ({maxConditioned})"] else errs
  let errs := if e.material_multiplier_bps == 0 then
    errs ++ ["Multiplier error: material_multiplier_bps must be > 0"] else errs
  let errs := if e.labor_multiplier_bps == 0 then
    errs ++ ["Multiplier error: labor_multiplier_bps must be > 0"] else errs
  let errs := if e.overhead_bps > 5000 then
    errs ++ [s!"Overhead error: overhead_bps ({e.overhead_bps}) exceeds maximum 5000 (50.00%)"] else errs
  let errs := errs ++ collectIndexed (collectComponentErrors e.material_multiplier_bps) e.components
  let errs := errs ++ collectIndexed (collectLaborErrors e.labor_multiplier_bps) e.labor
  let matSum := sumMaterialAdjusted e.components
  let errs := if e.material_adjusted_total_cents != matSum then
    errs ++ [s!"Arithmetic error: material_adjusted_total_cents ({e.material_adjusted_total_cents}) != sum of component adjusted totals ({matSum})"] else errs
  let labSum := sumLaborAdjusted e.labor
  let errs := if e.labor_adjusted_total_cents != labSum then
    errs ++ [s!"Arithmetic error: labor_adjusted_total_cents ({e.labor_adjusted_total_cents}) != sum of labor adjusted totals ({labSum})"] else errs
  let expectedSubtotal := e.material_adjusted_total_cents + e.labor_adjusted_total_cents
  let errs := if e.subtotal_adjusted_cents != expectedSubtotal then
    errs ++ [s!"Arithmetic error: subtotal_adjusted_cents ({e.subtotal_adjusted_cents}) != material + labor ({expectedSubtotal})"] else errs
  let expectedOverhead := roundBps e.subtotal_adjusted_cents e.overhead_bps
  let errs := if e.overhead_cents != expectedOverhead then
    errs ++ [s!"Arithmetic error: overhead_cents ({e.overhead_cents}) != roundBps({e.subtotal_adjusted_cents}, {e.overhead_bps}) ({expectedOverhead})"] else errs
  let expectedGrandTotal := e.subtotal_adjusted_cents + e.overhead_cents
  let errs := if e.grand_total_cents != expectedGrandTotal then
    errs ++ [s!"Arithmetic error: grand_total_cents ({e.grand_total_cents}) != subtotal + overhead ({expectedGrandTotal})"] else errs
  errs

def validateEstimate (e : EstimateInput) : ValidationResult :=
  let errs := collectErrors e
  let isValid := validateEstimateBool e && errs.isEmpty
  { valid := isValid
    exit_code := if isValid then 0 else 2
    lean_version := "4.36.0"
    theorem_ref := "BuilderCost.validateEstimate_sound"
    checked_invariants := checkedInvariantsList
    errors := errs
    computed := computeTotals e }

private def collectScopeLeakErrors (tierLabel scope : String) (existing : List String)
    (cs : List ComponentItem) : List String :=
  if scope != "renovation" then []
  else
    collectIndexed
      (fun idx c =>
        if componentAllowedUnderScopeBool scope existing c then []
        else
          [s!"Renovation scope leakage in {tierLabel}[{idx}] ({c.name}): category '{c.category}' is marked existing in place"])
      cs

def collectBundleErrors (b : BundleInput) (lowRes medRes highRes : ValidationResult) : List String :=
  let errs : List String := []
  let errs := errs ++ lowRes.errors.map (fun e => s!"LOW tier: {e}")
  let errs := errs ++ medRes.errors.map (fun e => s!"MEDIUM tier: {e}")
  let errs := errs ++ highRes.errors.map (fun e => s!"HIGH tier: {e}")
  let errs := if !crossTierConsistentBool b then
    errs ++ ["Cross-tier consistency violation: Low, Medium, and High tiers must share identical geometry, multipliers, overhead_bps, and line counts"]
    else errs
  let errs := if !(b.low.grand_total_cents ≤ b.medium.grand_total_cents && b.medium.grand_total_cents ≤ b.high.grand_total_cents) then
    errs ++ [s!"Tier ordering violation: low ({b.low.grand_total_cents}) <= medium ({b.medium.grand_total_cents}) <= high ({b.high.grand_total_cents}) failed"]
    else errs
  let errs := if !tierMonotonicBool b && (b.low.grand_total_cents ≤ b.medium.grand_total_cents && b.medium.grand_total_cents ≤ b.high.grand_total_cents) then
    errs ++ ["Per-line or component/labor subtotal tier monotonicity violated across Low <= Medium <= High"]
    else errs
  let errs := if !canonicalProjectScopes.contains b.project_scope then
    errs ++ [s!"Invalid project_scope '{b.project_scope}' (expected 'new_build' or 'renovation')"]
    else errs
  let errs := if !b.existing_structures.all (fun k => canonicalExistingStructures.contains k) then
    errs ++ ["Renovation scope contains non-canonical existing_structures key"]
    else errs
  let errs := if b.project_scope == "new_build" && !b.existing_structures.isEmpty then
    errs ++ ["Scope inconsistency: project_scope 'new_build' must not specify existing_structures exclusions"]
    else errs
  let errs := errs ++ collectScopeLeakErrors "LOW" b.project_scope b.existing_structures b.low.components
  let errs := errs ++ collectScopeLeakErrors "MEDIUM" b.project_scope b.existing_structures b.medium.components
  let errs := errs ++ collectScopeLeakErrors "HIGH" b.project_scope b.existing_structures b.high.components
  let errs := if b.fx_rate_micros == 0 then
    errs ++ ["FX error: fx_rate_micros must be > 0"]
    else errs
  let expLowLocal := roundMicros b.low.grand_total_cents b.fx_rate_micros
  let expMedLocal := roundMicros b.medium.grand_total_cents b.fx_rate_micros
  let expHighLocal := roundMicros b.high.grand_total_cents b.fx_rate_micros
  let errs := if b.low_local_cents != expLowLocal || b.medium_local_cents != expMedLocal || b.high_local_cents != expHighLocal then
    errs ++ [s!"FX conversion mismatch: expected local cents ({expLowLocal}, {expMedLocal}, {expHighLocal}), got ({b.low_local_cents}, {b.medium_local_cents}, {b.high_local_cents})"]
    else errs
  let errs := if !validPhasesConservationBool b then
    errs ++ [s!"5-phase conservation violation: phase sums ({sumPhaseLow b.phases}, {sumPhaseMed b.phases}, {sumPhaseHigh b.phases}) != tier grand totals ({b.low.grand_total_cents}, {b.medium.grand_total_cents}, {b.high.grand_total_cents}) or phase ordering failed"]
    else errs
  errs

def validateBundle (b : BundleInput) : BundleValidationResult :=
  let lowRes := validateEstimate b.low
  let medRes := validateEstimate b.medium
  let highRes := validateEstimate b.high
  let crossOk := crossTierConsistentBool b
  let monoOk := tierMonotonicBool b
  let scopeOk := validRenovationScopeBool b
  let fxOk := validFxConversionBool b
  let phaseOk := validPhasesConservationBool b
  let errs := collectBundleErrors b lowRes medRes highRes
  let isValid := validateBundleBool b && errs.isEmpty
  { valid := isValid
    exit_code := if isValid then 0 else 2
    lean_version := "4.36.0"
    theorem_ref := "BuilderCost.validateBundle_sound"
    checked_invariants := checkedBundleInvariantsList
    errors := errs
    low_result := lowRes
    medium_result := medRes
    high_result := highRes
    tier_ordering_verified := monoOk
    cross_tier_consistency_verified := crossOk
    renovation_scope_verified := scopeOk
    fx_conversion_verified := fxOk
    phase_conservation_verified := phaseOk }

end BuilderCost
