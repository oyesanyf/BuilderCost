import BuilderCost.Validator

namespace BuilderCost.Regression

-- ---------------------------------------------------------------------------
-- Pure Estimate Mutation Helpers (Mirroring Backend Item CRUD & NL Chat Edits)
-- ---------------------------------------------------------------------------

def appendMaterialEstimate (e : EstimateInput) (c : ComponentItem) : EstimateInput :=
  let newMat := e.material_adjusted_total_cents + c.adjusted_total_cents
  let newSub := newMat + e.labor_adjusted_total_cents
  let newOvh := roundBps newSub e.overhead_bps
  { e with
    components := e.components ++ [c]
    material_adjusted_total_cents := newMat
    subtotal_adjusted_cents := newSub
    overhead_cents := newOvh
    grand_total_cents := newSub + newOvh }

def appendLaborEstimate (e : EstimateInput) (l : LaborItem) : EstimateInput :=
  let newLab := e.labor_adjusted_total_cents + l.adjusted_total_cents
  let newSub := e.material_adjusted_total_cents + newLab
  let newOvh := roundBps newSub e.overhead_bps
  { e with
    labor := e.labor ++ [l]
    labor_adjusted_total_cents := newLab
    subtotal_adjusted_cents := newSub
    overhead_cents := newOvh
    grand_total_cents := newSub + newOvh }

def updateOverheadEstimate (e : EstimateInput) (newOverheadBps : Nat) : EstimateInput :=
  let newOvh := roundBps e.subtotal_adjusted_cents newOverheadBps
  { e with
    overhead_bps := newOverheadBps
    overhead_cents := newOvh
    grand_total_cents := e.subtotal_adjusted_cents + newOvh }

-- ---------------------------------------------------------------------------
-- Universal Algebraic Regression Theorems (Fully Proved in Lean 4 Kernel)
-- ---------------------------------------------------------------------------

theorem roundBps_mono_left {a₁ a₂ b : Nat} (h : a₁ ≤ a₂) :
    roundBps a₁ b ≤ roundBps a₂ b := by
  unfold roundBps
  apply Nat.div_le_div_right
  have hm : a₁ * b ≤ a₂ * b := Nat.mul_le_mul_right b h
  omega

theorem roundMilli_mono_right {q u₁ u₂ : Nat} (h : u₁ ≤ u₂) :
    roundMilli q u₁ ≤ roundMilli q u₂ := by
  unfold roundMilli
  apply Nat.div_le_div_right
  have hm : q * u₁ ≤ q * u₂ := Nat.mul_le_mul_left q h
  omega

private theorem foldl_sumMaterial_shift (cs : List ComponentItem) (init : Nat) :
    cs.foldl (fun acc c => acc + c.adjusted_total_cents) init =
      init + cs.foldl (fun acc c => acc + c.adjusted_total_cents) 0 := by
  induction cs generalizing init with
  | nil => simp
  | cons x xs ih =>
    simp only [List.foldl]
    rw [ih (init + x.adjusted_total_cents), ih (0 + x.adjusted_total_cents)]
    omega

theorem sumMaterialAdjusted_append (cs : List ComponentItem) (c : ComponentItem) :
    sumMaterialAdjusted (cs ++ [c]) = sumMaterialAdjusted cs + c.adjusted_total_cents := by
  unfold sumMaterialAdjusted
  rw [List.foldl_append]
  simp [List.foldl]

theorem sumLaborAdjusted_append (ls : List LaborItem) (l : LaborItem) :
    sumLaborAdjusted (ls ++ [l]) = sumLaborAdjusted ls + l.adjusted_total_cents := by
  unfold sumLaborAdjusted
  rw [List.foldl_append]
  simp [List.foldl]

/-- Universal regression theorem: appending ANY valid material component (via UI "+ Add Material"
    or Natural-Language Chat Editor) preserves ValidEstimateProp. -/
theorem appendMaterial_preserves_valid (e : EstimateInput) (c : ComponentItem)
    (he : ValidEstimateProp e)
    (hc : ValidComponentProp e.material_multiplier_bps c) :
    ValidEstimateProp (appendMaterialEstimate e c) := by
  refine
    { components_nonempty := by
        simp [appendMaterialEstimate]
      labor_nonempty := he.labor_nonempty
      footprint_pos := he.footprint_pos
      conditioned_pos := he.conditioned_pos
      stories_ge_one := he.stories_ge_one
      stories_le_twenty := he.stories_le_twenty
      dimensional_consistent := he.dimensional_consistent
      material_mult_pos := he.material_mult_pos
      labor_mult_pos := he.labor_mult_pos
      overhead_nonneg := he.overhead_nonneg
      components_valid := by
        intro item hmem
        simp only [appendMaterialEstimate, List.mem_append, List.mem_singleton] at hmem
        rcases hmem with hOld | hNew
        · exact he.components_valid item hOld
        · subst hNew; exact hc
      labor_valid := he.labor_valid
      material_sum_eq := by
        simp only [appendMaterialEstimate]
        rw [sumMaterialAdjusted_append, he.material_sum_eq]
      labor_sum_eq := he.labor_sum_eq
      subtotal_eq := rfl
      overhead_eq := rfl
      grand_total_eq := rfl }

/-- Universal regression theorem: adding a material item never decreases grand_total_cents. -/
theorem appendMaterial_monotone_grand_total (e : EstimateInput) (c : ComponentItem)
    (he : ValidEstimateProp e) :
    (appendMaterialEstimate e c).grand_total_cents ≥ e.grand_total_cents := by
  simp only [appendMaterialEstimate]
  have hsub : e.subtotal_adjusted_cents ≤ e.material_adjusted_total_cents + c.adjusted_total_cents + e.labor_adjusted_total_cents := by
    have := he.subtotal_eq
    omega
  have hovh : e.overhead_cents ≤ roundBps (e.material_adjusted_total_cents + c.adjusted_total_cents + e.labor_adjusted_total_cents) e.overhead_bps := by
    rw [he.overhead_eq]
    exact roundBps_mono_left hsub
  have hgt := he.grand_total_eq
  omega

/-- Universal regression theorem: appending ANY valid labor trade preserves ValidEstimateProp. -/
theorem appendLabor_preserves_valid (e : EstimateInput) (l : LaborItem)
    (he : ValidEstimateProp e)
    (hl : ValidLaborProp e.labor_multiplier_bps l) :
    ValidEstimateProp (appendLaborEstimate e l) := by
  refine
    { components_nonempty := he.components_nonempty
      labor_nonempty := by
        simp [appendLaborEstimate]
      footprint_pos := he.footprint_pos
      conditioned_pos := he.conditioned_pos
      stories_ge_one := he.stories_ge_one
      stories_le_twenty := he.stories_le_twenty
      dimensional_consistent := he.dimensional_consistent
      material_mult_pos := he.material_mult_pos
      labor_mult_pos := he.labor_mult_pos
      overhead_nonneg := he.overhead_nonneg
      components_valid := he.components_valid
      labor_valid := by
        intro item hmem
        simp only [appendLaborEstimate, List.mem_append, List.mem_singleton] at hmem
        rcases hmem with hOld | hNew
        · exact he.labor_valid item hOld
        · subst hNew; exact hl
      material_sum_eq := he.material_sum_eq
      labor_sum_eq := by
        simp only [appendLaborEstimate]
        rw [sumLaborAdjusted_append, he.labor_sum_eq]
      subtotal_eq := rfl
      overhead_eq := rfl
      grand_total_eq := rfl }

/-- Universal regression theorem: updating overhead_bps via chat/UI preserves ValidEstimateProp. -/
theorem updateOverhead_preserves_valid (e : EstimateInput) (newOverheadBps : Nat)
    (he : ValidEstimateProp e) :
    ValidEstimateProp (updateOverheadEstimate e newOverheadBps) := by
  refine
    { components_nonempty := he.components_nonempty
      labor_nonempty := he.labor_nonempty
      footprint_pos := he.footprint_pos
      conditioned_pos := he.conditioned_pos
      stories_ge_one := he.stories_ge_one
      stories_le_twenty := he.stories_le_twenty
      dimensional_consistent := he.dimensional_consistent
      material_mult_pos := he.material_mult_pos
      labor_mult_pos := he.labor_mult_pos
      overhead_nonneg := Nat.zero_le newOverheadBps
      components_valid := he.components_valid
      labor_valid := he.labor_valid
      material_sum_eq := he.material_sum_eq
      labor_sum_eq := he.labor_sum_eq
      subtotal_eq := he.subtotal_eq
      overhead_eq := rfl
      grand_total_eq := rfl }

/-- Universal tier-ordering theorem: with matching overhead_bps, subtotal monotonicity implies
    grand_total monotonicity (Low <= Medium <= High conservation). -/
theorem tierMonotone_grandTotal (e₁ e₂ : EstimateInput)
    (h₁ : ValidEstimateProp e₁)
    (h₂ : ValidEstimateProp e₂)
    (hovh : e₁.overhead_bps = e₂.overhead_bps)
    (hsub : e₁.subtotal_adjusted_cents ≤ e₂.subtotal_adjusted_cents) :
    e₁.grand_total_cents ≤ e₂.grand_total_cents := by
  have h1g := h₁.grand_total_eq
  have h2g := h₂.grand_total_eq
  have h1o := h₁.overhead_eq
  have h2o := h₂.overhead_eq
  have hom : roundBps e₁.subtotal_adjusted_cents e₁.overhead_bps ≤
             roundBps e₂.subtotal_adjusted_cents e₂.overhead_bps := by
    rw [hovh]
    exact roundBps_mono_left hsub
  omega

-- ---------------------------------------------------------------------------
-- Golden Renovation, Addition, Item-Add & Chat Mutation Regression Fixtures
-- ---------------------------------------------------------------------------

def sampleKitchenBathRenovation : EstimateInput :=
  { footprint_sqft_milli := 650000
    conditioned_sqft_milli := 650000
    stories := 1
    material_multiplier_bps := 10500
    labor_multiplier_bps := 11000
    overhead_bps := 1500
    material_adjusted_total_cents := 2472250
    labor_adjusted_total_cents := 1320000
    subtotal_adjusted_cents := 3792250
    overhead_cents := 568838
    grand_total_cents := 4361088
    components :=
      [ { name := "Selective Kitchen & Bath Demolition"
          category := "debris_waste"
          unit := "demo_sqft"
          qty_milli := 650000
          base_unit_cost_cents := 680
          adjusted_unit_cost_cents := 714
          adjusted_total_cents := 464100 }
      , { name := "Kitchen Cabinetry, Quartz Countertops & Backsplash"
          category := "interior_finishes"
          unit := "remodel_kitchen_sqft"
          qty_milli := 350000
          base_unit_cost_cents := 2450
          adjusted_unit_cost_cents := 2573
          adjusted_total_cents := 900550 }
      , { name := "Kitchen & Bath Plumbing Relocation & Fixtures"
          category := "plumbing"
          unit := "remodel_plumb_fixture"
          qty_milli := 6000
          base_unit_cost_cents := 98000
          adjusted_unit_cost_cents := 102900
          adjusted_total_cents := 617400 }
      , { name := "Dedicated Kitchen/Bath GFCI Circuits & LEDs"
          category := "electrical"
          unit := "remodel_elec_sqft"
          qty_milli := 650000
          base_unit_cost_cents := 410
          adjusted_unit_cost_cents := 431
          adjusted_total_cents := 280150 }
      , { name := "Residential Alteration & Trade Permits"
          category := "permits_approvals"
          unit := "alteration_permit_ls"
          qty_milli := 1000
          base_unit_cost_cents := 200048
          adjusted_unit_cost_cents := 210050
          adjusted_total_cents := 210050 }
      ]
    labor :=
      [ { trade := "Selective Demolition & Containment"
          hours_milli := 60000
          base_hourly_rate_cents := 6000
          adjusted_hourly_rate_cents := 6600
          adjusted_total_cents := 396000 }
      , { trade := "Kitchen/Bath Cabinetry, Tile & MEP Trim"
          hours_milli := 140000
          base_hourly_rate_cents := 6000
          adjusted_hourly_rate_cents := 6600
          adjusted_total_cents := 924000 }
      ] }

def sampleWhiteOakAddedItem : ComponentItem :=
  { name := "White Oak Hardwood Flooring (Chat Added)"
    category := "interior_finishes"
    unit := "sq_ft"
    qty_milli := 450000
    base_unit_cost_cents := 905
    adjusted_unit_cost_cents := 950
    adjusted_total_cents := 427500 }

def sampleCustomTileLaborAdded : LaborItem :=
  { trade := "Custom Tile & Stone Installer (Chat Added)"
    hours_milli := 24000
    base_hourly_rate_cents := 7727
    adjusted_hourly_rate_cents := 8500
    adjusted_total_cents := 204000 }

def sampleRenovationAfterChatAdd : EstimateInput :=
  appendLaborEstimate
    (appendMaterialEstimate sampleKitchenBathRenovation sampleWhiteOakAddedItem)
    sampleCustomTileLaborAdded

def sampleRenovationAfterOverheadEdit : EstimateInput :=
  updateOverheadEstimate sampleRenovationAfterChatAdd 1200

def sampleAdditionRemodel : EstimateInput :=
  { footprint_sqft_milli := 1200000
    conditioned_sqft_milli := 1200000
    stories := 1
    material_multiplier_bps := 10000
    labor_multiplier_bps := 10000
    overhead_bps := 1500
    material_adjusted_total_cents := 2418000
    labor_adjusted_total_cents := 1400000
    subtotal_adjusted_cents := 3818000
    overhead_cents := 572700
    grand_total_cents := 4390700
    components :=
      [ { name := "Addition Concrete Footings & Slab"
          category := "foundation"
          unit := "cu_yd"
          qty_milli := 20000
          base_unit_cost_cents := 30000
          adjusted_unit_cost_cents := 30000
          adjusted_total_cents := 600000 }
      , { name := "Structural Tie-In LVL Flush Beam"
          category := "framing"
          unit := "lvl_beam_lf"
          qty_milli := 24000
          base_unit_cost_cents := 14500
          adjusted_unit_cost_cents := 14500
          adjusted_total_cents := 348000 }
      , { name := "Selective Tie-In Demolition"
          category := "debris_waste"
          unit := "demo_sqft"
          qty_milli := 700000
          base_unit_cost_cents := 680
          adjusted_unit_cost_cents := 680
          adjusted_total_cents := 476000 }
      , { name := "Addition + Remodel Interior Finishes"
          category := "interior_finishes"
          unit := "interior_sqft"
          qty_milli := 500000
          base_unit_cost_cents := 1000
          adjusted_unit_cost_cents := 1000
          adjusted_total_cents := 500000 }
      , { name := "Addition & Structural Alteration Permits"
          category := "permits_approvals"
          unit := "structural_alteration_permit_ls"
          qty_milli := 1000
          base_unit_cost_cents := 494000
          adjusted_unit_cost_cents := 494000
          adjusted_total_cents := 494000 }
      ]
    labor :=
      [ { trade := "Addition Shell, LVL Tie-In & Remodel Crew"
          hours_milli := 200000
          base_hourly_rate_cents := 7000
          adjusted_hourly_rate_cents := 7000
          adjusted_total_cents := 1400000 }
      ] }

-- Negative Regression Fixtures (MUST ALWAYS BE REJECTED BY LEAN 4)
def sampleRejectRemovedLastMaterial : EstimateInput :=
  { sampleKitchenBathRenovation with components := [] }

def sampleRejectInvalidAddedCategory : EstimateInput :=
  appendMaterialEstimate sampleKitchenBathRenovation
    { sampleWhiteOakAddedItem with category := "bogus_custom_category" }

def sampleRejectZeroQtyAdded : EstimateInput :=
  appendMaterialEstimate sampleKitchenBathRenovation
    { sampleWhiteOakAddedItem with qty_milli := 0, adjusted_total_cents := 0 }

def sampleRejectStaleOverhead : EstimateInput :=
  { sampleKitchenBathRenovation with overhead_bps := 1200 }

-- ---------------------------------------------------------------------------
-- Kernel-Checked Regression Proofs (Compiled & Verified on Every `lake build`)
-- ---------------------------------------------------------------------------

theorem regression_kitchen_bath_valid : ValidEstimateProp sampleKitchenBathRenovation :=
  validateEstimate_sound sampleKitchenBathRenovation (by decide)

theorem regression_addition_remodel_valid : ValidEstimateProp sampleAdditionRemodel :=
  validateEstimate_sound sampleAdditionRemodel (by decide)

theorem regression_chat_add_valid : ValidEstimateProp sampleRenovationAfterChatAdd := by
  have h1 : ValidEstimateProp (appendMaterialEstimate sampleKitchenBathRenovation sampleWhiteOakAddedItem) :=
    appendMaterial_preserves_valid
      sampleKitchenBathRenovation
      sampleWhiteOakAddedItem
      regression_kitchen_bath_valid
      ((validComponent_iff 10500 sampleWhiteOakAddedItem).mp (by decide))
  exact appendLabor_preserves_valid
    (appendMaterialEstimate sampleKitchenBathRenovation sampleWhiteOakAddedItem)
    sampleCustomTileLaborAdded
    h1
    ((validLabor_iff 11000 sampleCustomTileLaborAdded).mp (by decide))

theorem regression_chat_overhead_valid : ValidEstimateProp sampleRenovationAfterOverheadEdit :=
  updateOverhead_preserves_valid sampleRenovationAfterChatAdd 1200 regression_chat_add_valid

example : (validateEstimate sampleKitchenBathRenovation).valid = true := by decide
example : (validateEstimate sampleAdditionRemodel).valid = true := by decide
example : (validateEstimate sampleRenovationAfterChatAdd).valid = true := by decide
example : (validateEstimate sampleRenovationAfterOverheadEdit).valid = true := by decide
example : sampleRenovationAfterChatAdd.grand_total_cents > sampleKitchenBathRenovation.grand_total_cents := by decide
example : sampleRenovationAfterOverheadEdit.grand_total_cents < sampleRenovationAfterChatAdd.grand_total_cents := by decide

-- Negative Anti-Regression Kernel Proofs (Guarantee Tampering Always Fails!)
example : (validateEstimate sampleRejectRemovedLastMaterial).valid = false := by decide
example : (validateEstimate sampleRejectInvalidAddedCategory).valid = false := by decide
example : (validateEstimate sampleRejectZeroQtyAdded).valid = false := by decide
example : (validateEstimate sampleRejectStaleOverhead).valid = false := by decide

-- Runtime Regression Runner (Invoked via `buildercost_validator --regression`)
def regressionCases : List (String × EstimateInput × Bool) :=
  [ ("kitchen_bath_renovation_valid", sampleKitchenBathRenovation, true)
  , ("addition_remodel_valid", sampleAdditionRemodel, true)
  , ("chat_add_material_and_labor_valid", sampleRenovationAfterChatAdd, true)
  , ("chat_update_overhead_valid", sampleRenovationAfterOverheadEdit, true)
  , ("reject_removed_last_material", sampleRejectRemovedLastMaterial, false)
  , ("reject_invalid_added_category", sampleRejectInvalidAddedCategory, false)
  , ("reject_zero_qty_added", sampleRejectZeroQtyAdded, false)
  , ("reject_stale_overhead_without_recalc", sampleRejectStaleOverhead, false)
  ]

def runAllRegressionCases : List (String × Bool) :=
  regressionCases.map fun (name, est, expectedValid) =>
    let res := validateEstimate est
    let ok := (res.valid == expectedValid) && (if expectedValid then res.exit_code == 0 else res.exit_code == 2)
    (name, ok)

end BuilderCost.Regression
