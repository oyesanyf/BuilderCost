import Lean.Data.Json
import BuilderCost.Types
import BuilderCost.Validator
import BuilderCost.Regression

open Lean
open BuilderCost

private def parseAndValidate (raw : String) : IO UInt32 := do
  match Json.parse raw with
  | Except.error err =>
    let res : ValidationResult :=
      { valid := false
        exit_code := 1
        lean_version := "4.36.0"
        theorem_ref := "BuilderCost.validateEstimate_sound"
        checked_invariants := checkedInvariantsList
        errors := [s!"Malformed JSON input: {err}"]
        computed :=
          { material_adjusted_total_cents := 0
            labor_adjusted_total_cents := 0
            subtotal_adjusted_cents := 0
            overhead_cents := 0
            grand_total_cents := 0 } }
    IO.println (toJson res).compress
    return 1
  | Except.ok json =>
    match (fromJson? json : Except String EstimateInput) with
    | Except.error err =>
      let res : ValidationResult :=
        { valid := false
          exit_code := 1
          lean_version := "4.36.0"
          theorem_ref := "BuilderCost.validateEstimate_sound"
          checked_invariants := checkedInvariantsList
          errors := [s!"JSON schema mismatch: {err}"]
          computed :=
            { material_adjusted_total_cents := 0
              labor_adjusted_total_cents := 0
              subtotal_adjusted_cents := 0
              overhead_cents := 0
              grand_total_cents := 0 } }
      IO.println (toJson res).compress
      return 1
    | Except.ok est =>
      let res := validateEstimate est
      IO.println (toJson res).compress
      return (if res.valid then 0 else 2)

private def runRegressionMode : IO UInt32 := do
  let results := BuilderCost.Regression.runAllRegressionCases
  let failed := results.filter (fun (_, ok) => !ok)
  let allPassed := failed.isEmpty
  let summaryJson : Json := Json.mkObj
    [ ("passed", Json.bool allPassed)
    , ("total_cases", Json.num results.length)
    , ("passed_cases", Json.num (results.length - failed.length))
    , ("failed_cases", Json.arr (failed.map (fun (n, _) => Json.str n)).toArray)
    , ("theorem_suite", Json.str "BuilderCost.Regression")
    , ("lean_version", Json.str "4.36.0")
    ]
  IO.println summaryJson.compress
  return (if allPassed then 0 else 2)

def main (args : List String) : IO UInt32 := do
  match args with
  | ["--regression"] =>
    runRegressionMode
  | ["--stdin"] =>
    let stdin ← IO.getStdin
    let raw ← stdin.readToEnd
    parseAndValidate raw
  | [filepath] =>
    if filepath.startsWith "--" then
      IO.eprintln "Usage: buildercost_validator [--stdin | --regression | <filepath>]"
      return 1
    try
      let raw ← IO.FS.readFile filepath
      parseAndValidate raw
    catch e =>
      IO.eprintln s!"Failed to read file '{filepath}': {e}"
      return 1
  | _ =>
    IO.eprintln "Usage: buildercost_validator [--stdin | --regression | <filepath>]"
    return 1
