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

-- Kernel-checked decidable assertions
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

-- Kernel proof application on concrete valid estimate
theorem sampleValid_prop : ValidEstimateProp sampleValidEstimate :=
  validateEstimate_sound sampleValidEstimate (by decide)

theorem sampleValid_grand_ge_sub :
    sampleValidEstimate.grand_total_cents ≥ sampleValidEstimate.subtotal_adjusted_cents :=
  grand_total_ge_subtotal sampleValidEstimate sampleValid_prop

#eval validateEstimate sampleValidEstimate
#eval validateEstimate sampleDimensionInconsistent
#eval validateEstimate sampleTamperedGrandTotal

#print axioms BuilderCost.validateEstimate_sound
#print axioms BuilderCost.validateEstimate_complete
#print axioms BuilderCost.grand_total_ge_subtotal

end BuilderCost.Tests
