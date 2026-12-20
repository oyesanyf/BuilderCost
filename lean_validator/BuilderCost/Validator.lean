import BuilderCost.Types

namespace BuilderCost

def roundBps (a b : Nat) : Nat :=
  (a * b + 5000) / 10000

def roundMilli (q u : Nat) : Nat :=
  (q * u + 500) / 1000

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

def checkedInvariantsList : List String :=
  [ "non_empty_components_and_labor"
  , "positive_dimensions_and_quantities"
  , "valid_component_categories"
  , "dimensional_footprint_story_consistency"
  , "exact_material_line_arithmetic"
  , "exact_labor_line_arithmetic"
  , "exact_subtotal_overhead_grand_total_conservation"
  ]

def nonEmptyText (s : String) : Bool :=
  s.toList.any (fun ch => !ch.isWhitespace)

def sumMaterialAdjusted (cs : List ComponentItem) : Nat :=
  cs.foldl (fun acc c => acc + c.adjusted_total_cents) 0

def sumLaborAdjusted (ls : List LaborItem) : Nat :=
  ls.foldl (fun acc l => acc + l.adjusted_total_cents) 0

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
  decide (e.overhead_bps ≥ 0) &&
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
  overhead_nonneg : e.overhead_bps ≥ 0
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
      overhead_nonneg := h10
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

end BuilderCost
