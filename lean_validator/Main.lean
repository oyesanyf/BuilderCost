import Lean.Data.Json
import BuilderCost.Types
import BuilderCost.Validator

open Lean
open BuilderCost

private def zeroTotals : ComputedTotals :=
  { material_adjusted_total_cents := 0
    labor_adjusted_total_cents := 0
    subtotal_adjusted_cents := 0
    overhead_cents := 0
    grand_total_cents := 0 }

private def emptyFailResult (msg : String) : ValidationResult :=
  { valid := false
    exit_code := 1
    lean_version := "4.36.0"
    theorem_ref := "BuilderCost.validateEstimate_sound"
    checked_invariants := checkedInvariantsList
    errors := [msg]
    computed := zeroTotals }

private def emptyBundleFailResult (msg : String) : BundleValidationResult :=
  let failTier := emptyFailResult msg
  { valid := false
    exit_code := 1
    lean_version := "4.36.0"
    theorem_ref := "BuilderCost.validateBundle_sound"
    checked_invariants := checkedBundleInvariantsList
    errors := [msg]
    low_result := failTier
    medium_result := failTier
    high_result := failTier
    tier_ordering_verified := false
    cross_tier_consistency_verified := false
    renovation_scope_verified := false
    fx_conversion_verified := false
    phase_conservation_verified := false }

private def parseAndValidate (raw : String) : IO UInt32 := do
  match Json.parse raw with
  | Except.error err =>
    IO.println (toJson (emptyFailResult s!"Malformed JSON input: {err}")).compress
    return 1
  | Except.ok json =>
    match (fromJson? json : Except String EstimateInput) with
    | Except.error err =>
      IO.println (toJson (emptyFailResult s!"JSON schema mismatch: {err}")).compress
      return 1
    | Except.ok est =>
      let res := validateEstimate est
      IO.println (toJson res).compress
      return (if res.valid then 0 else 2)

private def parseAndValidateBundle (raw : String) : IO UInt32 := do
  match Json.parse raw with
  | Except.error err =>
    IO.println (toJson (emptyBundleFailResult s!"Malformed Bundle JSON input: {err}")).compress
    return 1
  | Except.ok json =>
    match (fromJson? json : Except String BundleInput) with
    | Except.error err =>
      IO.println (toJson (emptyBundleFailResult s!"Bundle JSON schema mismatch: {err}")).compress
      return 1
    | Except.ok bundle =>
      let res := validateBundle bundle
      IO.println (toJson res).compress
      return (if res.valid then 0 else 2)

def main (args : List String) : IO UInt32 := do
  match args with
  | ["--stdin"] =>
    let stdin ← IO.getStdin
    let raw ← stdin.readToEnd
    parseAndValidate raw
  | ["--bundle-stdin"] =>
    let stdin ← IO.getStdin
    let raw ← stdin.readToEnd
    parseAndValidateBundle raw
  | ["--bundle", filepath] =>
    try
      let raw ← IO.FS.readFile filepath
      parseAndValidateBundle raw
    catch e =>
      IO.eprintln s!"Failed to read bundle file '{filepath}': {e}"
      return 1
  | [filepath] =>
    if filepath.startsWith "--" then
      IO.eprintln "Usage: buildercost_validator [--stdin | --bundle-stdin | --bundle <filepath> | <filepath>]"
      return 1
    try
      let raw ← IO.FS.readFile filepath
      parseAndValidate raw
    catch e =>
      IO.eprintln s!"Failed to read file '{filepath}': {e}"
      return 1
  | _ =>
    IO.eprintln "Usage: buildercost_validator [--stdin | --bundle-stdin | --bundle <filepath> | <filepath>]"
    return 1
