import BuilderCost.Validator

namespace BuilderCost.Tests

def sampleValidEstimate : EstimateInput :=
  { footprint_sqft_milli := 1400000
    conditioned_sqft_milli := 2400000
    stories := 2
    material_multiplier_bps := 9800
    labor_multiplier_bps := 9500
    overhead_bps := 1000
    material_adjusted_total_cents := 200160
    labor_adjusted_total_cents := 1280000
    subtotal_adjusted_cents := 1480160
    overhead_cents := 148016
    grand_total_cents := 1628176
    components :=
      [ { name := "2x4 SPF Framing Lumber"
          category := "framing"
          unit := "stud"
          qty_milli := 480000
          base_unit_cost_cents := 425
          adjusted_unit_cost_cents := 417
          adjusted_total_cents := 200160 }
      ]
    labor :=
      [ { trade := "Rough Carpentry & Framing"
          hours_milli := 320000
          base_hourly_rate_cents := 4211
          adjusted_hourly_rate_cents := 4000
          adjusted_total_cents := 1280000 }
      ] }

def sampleDimensionInconsistent : EstimateInput :=
  { sampleValidEstimate with
    footprint_sqft_milli := 500000
    stories := 1
    conditioned_sqft_milli := 5000000 }

def sampleTamperedGrandTotal : EstimateInput :=
  { sampleValidEstimate with
    grand_total_cents := 1628177 }

def sampleTamperedLineItem : EstimateInput :=
  { sampleValidEstimate with
    components :=
      [ { name := "2x4 SPF Framing Lumber"
          category := "framing"
          unit := "stud"
          qty_milli := 480000
          base_unit_cost_cents := 425
          adjusted_unit_cost_cents := 416
          adjusted_total_cents := 200160 }
      ] }

def sampleZeroCostCategory : EstimateInput :=
  { sampleValidEstimate with
    components :=
      [ { name := "Mystery Material"
          category := "unknown_cat"
          unit := "unit"
          qty_milli := 1000
          base_unit_cost_cents := 0
          adjusted_unit_cost_cents := 0
          adjusted_total_cents := 0 }
      ] }

def sampleEmptyLists : EstimateInput :=
  { sampleValidEstimate with
    components := []
    labor := [] }

def sampleExcessiveOverhead : EstimateInput :=
  { sampleValidEstimate with
    overhead_bps := 5001
    overhead_cents := roundBps 1480160 5001
    grand_total_cents := 1480160 + roundBps 1480160 5001 }

def sampleIntlMasonryEstimate : EstimateInput :=
  { footprint_sqft_milli := 1400000
    conditioned_sqft_milli := 2400000
    stories := 2
    material_multiplier_bps := 10000
    labor_multiplier_bps := 10000
    overhead_bps := 1000
    material_adjusted_total_cents := 380000
    labor_adjusted_total_cents := 300000
    subtotal_adjusted_cents := 680000
    overhead_cents := 68000
    grand_total_cents := 748000
    components :=
      [ { name := "Portland Cement 50kg & Iron Rods"
          category := "masonry_concrete"
          unit := "bag"
          qty_milli := 100000
          base_unit_cost_cents := 1000
          adjusted_unit_cost_cents := 1000
          adjusted_total_cents := 100000 }
      , { name := "POP Decorative Ceiling"
          category := "ceiling"
          unit := "sq_ft"
          qty_milli := 100000
          base_unit_cost_cents := 400
          adjusted_unit_cost_cents := 400
          adjusted_total_cents := 40000 }
      , { name := "Building Plan Approval & Municipal Permit"
          category := "permits_approvals"
          unit := "permit"
          qty_milli := 1000
          base_unit_cost_cents := 150000
          adjusted_unit_cost_cents := 150000
          adjusted_total_cents := 150000 }
      , { name := "Construction Debris Collection & Hauling"
          category := "debris_waste"
          unit := "load"
          qty_milli := 2000
          base_unit_cost_cents := 45000
          adjusted_unit_cost_cents := 45000
          adjusted_total_cents := 90000 }
      ]
    labor :=
      [ { trade := "Masonry, Steel Rebar & POP Ceiling Crew"
          hours_milli := 100000
          base_hourly_rate_cents := 3000
          adjusted_hourly_rate_cents := 3000
          adjusted_total_cents := 300000 }
      ] }

-- Full Multi-Tier Renovation Bundle (Low <= Medium <= High, 18% contingency, FX, 5-Phase Conservation)
def sampleRenoLow : EstimateInput :=
  { footprint_sqft_milli := 1200000
    conditioned_sqft_milli := 2200000
    stories := 2
    material_multiplier_bps := 10000
    labor_multiplier_bps := 10000
    overhead_bps := 1800
    material_adjusted_total_cents := 1000000
    labor_adjusted_total_cents := 500000
    subtotal_adjusted_cents := 1500000
    overhead_cents := 270000
    grand_total_cents := 1770000
    components :=
      [ { name := "Kitchen Cabinetry & Countertops"
          category := "interior_finishes"
          unit := "allowance"
          qty_milli := 1000
          base_unit_cost_cents := 800000
          adjusted_unit_cost_cents := 800000
          adjusted_total_cents := 800000 }
      , { name := "Renovation Offset: Selective Demolition & Dust Containment"
          category := "debris_waste"
          unit := "debris_load"
          qty_milli := 2000
          base_unit_cost_cents := 100000
          adjusted_unit_cost_cents := 100000
          adjusted_total_cents := 200000 }
      ]
    labor :=
      [ { trade := "Interior Remodel & Trim Carpentry"
          hours_milli := 100000
          base_hourly_rate_cents := 5000
          adjusted_hourly_rate_cents := 5000
          adjusted_total_cents := 500000 }
      ] }

def sampleRenoMed : EstimateInput :=
  { sampleRenoLow with
    material_adjusted_total_cents := 1250000
    labor_adjusted_total_cents := 600000
    subtotal_adjusted_cents := 1850000
    overhead_cents := 333000
    grand_total_cents := 2183000
    components :=
      [ { name := "Kitchen Cabinetry & Countertops"
          category := "interior_finishes"
          unit := "allowance"
          qty_milli := 1000
          base_unit_cost_cents := 1000000
          adjusted_unit_cost_cents := 1000000
          adjusted_total_cents := 1000000 }
      , { name := "Renovation Offset: Selective Demolition & Dust Containment"
          category := "debris_waste"
          unit := "debris_load"
          qty_milli := 2000
          base_unit_cost_cents := 125000
          adjusted_unit_cost_cents := 125000
          adjusted_total_cents := 250000 }
      ]
    labor :=
      [ { trade := "Interior Remodel & Trim Carpentry"
          hours_milli := 120000
          base_hourly_rate_cents := 5000
          adjusted_hourly_rate_cents := 5000
          adjusted_total_cents := 600000 }
      ] }

def sampleRenoHigh : EstimateInput :=
  { sampleRenoLow with
    material_adjusted_total_cents := 1600000
    labor_adjusted_total_cents := 700000
    subtotal_adjusted_cents := 2300000
    overhead_cents := 414000
    grand_total_cents := 2714000
    components :=
      [ { name := "Kitchen Cabinetry & Countertops"
          category := "interior_finishes"
          unit := "allowance"
          qty_milli := 1000
          base_unit_cost_cents := 1300000
          adjusted_unit_cost_cents := 1300000
          adjusted_total_cents := 1300000 }
      , { name := "Renovation Offset: Selective Demolition & Dust Containment"
          category := "debris_waste"
          unit := "debris_load"
          qty_milli := 2000
          base_unit_cost_cents := 150000
          adjusted_unit_cost_cents := 150000
          adjusted_total_cents := 300000 }
      ]
    labor :=
      [ { trade := "Interior Remodel & Trim Carpentry"
          hours_milli := 140000
          base_hourly_rate_cents := 5000
          adjusted_hourly_rate_cents := 5000
          adjusted_total_cents := 700000 }
      ] }

def sampleValidRenovationBundle : BundleInput :=
  { low := sampleRenoLow
    medium := sampleRenoMed
    high := sampleRenoHigh
    project_scope := "renovation"
    existing_structures := ["foundation", "structural_frame", "roof_structure", "exterior_shell", "site_utilities"]
    fx_rate_micros := 785400
    low_local_cents := roundMicros 1770000 785400
    medium_local_cents := roundMicros 2183000 785400
    high_local_cents := roundMicros 2714000 785400
    phases :=
      [ { phase := "Site Work, Foundation & Structural Shell", low_cents := 0, medium_cents := 0, high_cents := 0 }
      , { phase := "Exterior Envelope, Roofing & Openings", low_cents := 0, medium_cents := 0, high_cents := 0 }
      , { phase := "MEP Rough-Ins & Fire Protection", low_cents := 0, medium_cents := 0, high_cents := 0 }
      , { phase := "Insulation, Ceilings & Interior Finishes", low_cents := 1300000, medium_cents := 1600000, high_cents := 2000000 }
      , { phase := "Soft Costs, County/Utility Fees, Debris & Contingency", low_cents := 470000, medium_cents := 583000, high_cents := 714000 }
      ] }

def sampleLeakingRenovationBundle : BundleInput :=
  let leakyTier : EstimateInput :=
    { sampleRenoMed with
      components :=
        [ { name := "Leaked Foundation Slab"
            category := "foundation"
            unit := "cu_yd"
            qty_milli := 1000
            base_unit_cost_cents := 1000000
            adjusted_unit_cost_cents := 1000000
            adjusted_total_cents := 1000000 }
        , { name := "Renovation Offset: Selective Demolition & Dust Containment"
            category := "debris_waste"
            unit := "debris_load"
            qty_milli := 2000
            base_unit_cost_cents := 125000
            adjusted_unit_cost_cents := 125000
            adjusted_total_cents := 250000 }
        ] }
  { sampleValidRenovationBundle with medium := leakyTier }

def sampleLeakingSiteworkBundle : BundleInput :=
  let leakyTier : EstimateInput :=
    { sampleRenoMed with
      components :=
        [ { name := "Leaked Greenfield Sitework Grading"
            category := "sitework"
            unit := "sitework_sqft"
            qty_milli := 1000
            base_unit_cost_cents := 1000000
            adjusted_unit_cost_cents := 1000000
            adjusted_total_cents := 1000000 }
        , { name := "Renovation Offset: Selective Demolition & Dust Containment"
            category := "debris_waste"
            unit := "debris_load"
            qty_milli := 2000
            base_unit_cost_cents := 125000
            adjusted_unit_cost_cents := 125000
            adjusted_total_cents := 250000 }
        ] }
  { sampleValidRenovationBundle with medium := leakyTier }

def sampleLeakingMasonryBundle : BundleInput :=
  let leakyTier : EstimateInput :=
    { sampleRenoMed with
      components :=
        [ { name := "Leaked Structural Rebar & Concrete Masonry"
            category := "masonry_concrete"
            unit := "12m_rod"
            qty_milli := 1000
            base_unit_cost_cents := 1000000
            adjusted_unit_cost_cents := 1000000
            adjusted_total_cents := 1000000 }
        , { name := "Renovation Offset: Selective Demolition & Dust Containment"
            category := "debris_waste"
            unit := "debris_load"
            qty_milli := 2000
            base_unit_cost_cents := 125000
            adjusted_unit_cost_cents := 125000
            adjusted_total_cents := 250000 }
        ] }
  { sampleValidRenovationBundle with medium := leakyTier }

def sampleInvertedTierBundle : BundleInput :=
  { sampleValidRenovationBundle with
    low := sampleRenoHigh
    high := sampleRenoLow }

def sampleDriftedPhaseBundle : BundleInput :=
  { sampleValidRenovationBundle with
    phases :=
      [ { phase := "Insulation, Ceilings & Interior Finishes", low_cents := 1300000, medium_cents := 1600001, high_cents := 2000000 }
      , { phase := "Soft Costs, County/Utility Fees, Debris & Contingency", low_cents := 470000, medium_cents := 583000, high_cents := 714000 }
      ] }

def sampleBadFxBundle : BundleInput :=
  { sampleValidRenovationBundle with
    medium_local_cents := sampleValidRenovationBundle.medium_local_cents + 1 }

-- Kernel-checked decidable assertions (single-tier)
example : validateEstimateBool sampleValidEstimate = true := by decide
example : validateEstimateBool sampleIntlMasonryEstimate = true := by decide
example : (validateEstimate sampleIntlMasonryEstimate).valid = true := by decide
example : (validateEstimate sampleValidEstimate).valid = true := by decide
example : (validateEstimate sampleValidEstimate).exit_code = 0 := by decide
example : (validateEstimate sampleValidEstimate).errors = [] := by decide

example : validateEstimateBool sampleDimensionInconsistent = false := by decide
example : (validateEstimate sampleDimensionInconsistent).valid = false := by decide
example : (validateEstimate sampleDimensionInconsistent).exit_code = 2 := by decide

example : validateEstimateBool sampleTamperedGrandTotal = false := by decide
example : (validateEstimate sampleTamperedGrandTotal).valid = false := by decide
example : (validateEstimate sampleTamperedGrandTotal).exit_code = 2 := by decide

example : validateEstimateBool sampleTamperedLineItem = false := by decide
example : validateEstimateBool sampleZeroCostCategory = false := by decide
example : validateEstimateBool sampleEmptyLists = false := by decide
example : validateEstimateBool sampleExcessiveOverhead = false := by decide

-- Kernel-checked decidable assertions (full accuracy bundle)
example : validateBundleBool sampleValidRenovationBundle = true := by decide
example : (validateBundle sampleValidRenovationBundle).valid = true := by decide
example : (validateBundle sampleValidRenovationBundle).exit_code = 0 := by decide
example : (validateBundle sampleValidRenovationBundle).errors = [] := by decide

example : validateBundleBool sampleLeakingRenovationBundle = false := by decide
example : (validateBundle sampleLeakingRenovationBundle).renovation_scope_verified = false := by decide
example : validateBundleBool sampleLeakingSiteworkBundle = false := by decide
example : (validateBundle sampleLeakingSiteworkBundle).renovation_scope_verified = false := by decide
example : validateBundleBool sampleLeakingMasonryBundle = false := by decide
example : (validateBundle sampleLeakingMasonryBundle).renovation_scope_verified = false := by decide
example : validateBundleBool sampleInvertedTierBundle = false := by decide
example : (validateBundle sampleInvertedTierBundle).tier_ordering_verified = false := by decide
example : validateBundleBool sampleDriftedPhaseBundle = false := by decide
example : (validateBundle sampleDriftedPhaseBundle).phase_conservation_verified = false := by decide
example : validateBundleBool sampleBadFxBundle = false := by decide
example : (validateBundle sampleBadFxBundle).fx_conversion_verified = false := by decide

-- Kernel proof applications on concrete valid estimate & full bundle
theorem sampleValid_prop : ValidEstimateProp sampleValidEstimate :=
  validateEstimate_sound sampleValidEstimate (by decide)

theorem sampleValid_grand_ge_sub :
    sampleValidEstimate.grand_total_cents ≥ sampleValidEstimate.subtotal_adjusted_cents :=
  grand_total_ge_subtotal sampleValidEstimate sampleValid_prop

theorem sampleRenoBundle_prop : ValidBundleProp sampleValidRenovationBundle :=
  validateBundle_sound sampleValidRenovationBundle (by decide)

theorem sampleRenoBundle_local_mono :
    sampleValidRenovationBundle.low_local_cents ≤ sampleValidRenovationBundle.medium_local_cents ∧
      sampleValidRenovationBundle.medium_local_cents ≤ sampleValidRenovationBundle.high_local_cents :=
  bundle_local_currency_monotonic sampleValidRenovationBundle sampleRenoBundle_prop

#eval validateEstimate sampleValidEstimate
#eval validateBundle sampleValidRenovationBundle
#eval validateBundle sampleLeakingRenovationBundle

#print axioms BuilderCost.validateEstimate_sound
#print axioms BuilderCost.validateEstimate_complete
#print axioms BuilderCost.grand_total_ge_subtotal
#print axioms BuilderCost.validateBundle_sound
#print axioms BuilderCost.validateBundle_complete
#print axioms BuilderCost.bundle_grand_total_monotonic
#print axioms BuilderCost.bundle_local_currency_monotonic
#print axioms BuilderCost.renovation_no_foundation_leakage
#print axioms BuilderCost.renovation_no_roofing_leakage
#print axioms BuilderCost.renovation_no_sitework_leakage
#print axioms BuilderCost.renovation_no_structural_masonry_leakage
#print axioms BuilderCost.bundle_phase_sum_exact

end BuilderCost.Tests
