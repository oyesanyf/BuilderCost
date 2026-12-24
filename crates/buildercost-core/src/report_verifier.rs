use std::collections::BTreeMap;

use chrono::Utc;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::Settings;
use crate::estimator::{fx_to_micros, round_micros, to_milli};
use crate::lean_bridge::validate_bundle_with_lean;
use crate::schemas::{
    BenchmarkComparison, BuildSpecOptions, BuildingSummary, EstimateTiers, LeanBundleInput,
    LeanComponentInput, LeanEstimateInput, LeanLaborInput, LeanPhaseInput, LocationResponse,
    ReportCertificate, TierEstimate, ValidationResult, normalize_existing_structures,
};

pub fn tier_to_lean_input(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tier: &TierEstimate,
) -> LeanEstimateInput {
    LeanEstimateInput {
        footprint_sqft_milli: to_milli(building_summary.footprint_sqft),
        conditioned_sqft_milli: to_milli(building_summary.conditioned_sqft),
        stories: building_summary.stories,
        material_multiplier_bps: location.material_multiplier_bps,
        labor_multiplier_bps: location.labor_multiplier_bps,
        overhead_bps: tier.totals.overhead_bps,
        material_adjusted_total_cents: tier.totals.material_adjusted_total_cents,
        labor_adjusted_total_cents: tier.totals.labor_adjusted_total_cents,
        subtotal_adjusted_cents: tier.totals.subtotal_adjusted_cents,
        overhead_cents: tier.totals.overhead_cents,
        grand_total_cents: tier.totals.grand_total_cents,
        components: tier
            .materials
            .iter()
            .map(|m| LeanComponentInput {
                name: m.name.clone(),
                category: m.category.clone(),
                unit: m.unit.clone(),
                qty_milli: m.qty_milli,
                base_unit_cost_cents: m.base_unit_cost_cents,
                adjusted_unit_cost_cents: m.adjusted_unit_cost_cents,
                adjusted_total_cents: m.adjusted_total_cents,
            })
            .collect(),
        labor: tier
            .labor
            .iter()
            .map(|l| LeanLaborInput {
                trade: l.trade.clone(),
                hours_milli: l.hours_milli,
                base_hourly_rate_cents: l.base_hourly_rate_cents,
                adjusted_hourly_rate_cents: l.adjusted_hourly_rate_cents,
                adjusted_total_cents: l.adjusted_total_cents,
            })
            .collect(),
    }
}

fn sort_json_recursively(val: Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, sort_json_recursively(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(sort_json_recursively).collect()),
        other => other,
    }
}

fn write_ensure_ascii_string(s: &str, out: &mut String) {
    use std::fmt::Write as _;
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c if (c as u32) <= 0x7E => out.push(c),
            c if (c as u32) <= 0xFFFF => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => {
                let code = (c as u32) - 0x10000;
                let high = 0xD800 + ((code >> 10) & 0x3FF);
                let low = 0xDC00 + (code & 0x3FF);
                let _ = write!(out, "\\u{high:04x}\\u{low:04x}");
            }
        }
    }
    out.push('"');
}

fn write_canonical_json(val: &Value, out: &mut String) {
    match val {
        Value::Object(map) => {
            out.push('{');
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            for (idx, (k, v)) in entries.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_ensure_ascii_string(k, out);
                out.push(':');
                write_canonical_json(v, out);
            }
            out.push('}');
        }
        Value::Array(arr) => {
            out.push('[');
            for (idx, v) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(v, out);
            }
            out.push(']');
        }
        Value::String(s) => {
            write_ensure_ascii_string(s, out);
        }
        _ => {
            out.push_str(&serde_json::to_string(val).expect("scalar serialization"));
        }
    }
}

pub fn compute_report_sha256(
    estimate_id: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    lean_inputs: &BTreeMap<String, LeanEstimateInput>,
) -> String {
    let canonical = serde_json::json!({
        "estimate_id": estimate_id,
        "location": {
            "display_name": location.display_name,
            "country_code": location.country_code,
            "currency_code": location.currency_code,
            "fx_rate_from_usd": location.fx_rate_from_usd,
            "material_multiplier_bps": location.material_multiplier_bps,
            "labor_multiplier_bps": location.labor_multiplier_bps,
        },
        "building_summary": {
            "building_type": building_summary.building_type,
            "stories": building_summary.stories,
            "footprint_sqft": building_summary.footprint_sqft,
            "conditioned_sqft": building_summary.conditioned_sqft,
        },
        "tiers": lean_inputs,
    });
    let sorted = sort_json_recursively(canonical);
    let mut encoded = String::new();
    write_canonical_json(&sorted, &mut encoded);
    let mut hasher = Sha256::new();
    hasher.update(encoded.as_bytes());
    hex::encode(hasher.finalize())
}

/// Build a complete `LeanBundleInput` covering all 3 tiers, Renovation Scope exclusions,
/// exact integer FX conversion, and 5-phase benchmark cent conservation.
pub fn build_lean_bundle_input(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    build_spec: Option<&BuildSpecOptions>,
    benchmark_comparison: Option<&BenchmarkComparison>,
) -> (BTreeMap<String, LeanEstimateInput>, LeanBundleInput) {
    let low_in = tier_to_lean_input(building_summary, location, &tiers.low);
    let med_in = tier_to_lean_input(building_summary, location, &tiers.medium);
    let high_in = tier_to_lean_input(building_summary, location, &tiers.high);

    let mut lean_inputs = BTreeMap::new();
    lean_inputs.insert("low".to_string(), low_in.clone());
    lean_inputs.insert("medium".to_string(), med_in.clone());
    lean_inputs.insert("high".to_string(), high_in.clone());

    let raw_scope = build_spec
        .map(|s| s.project_scope.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "new_build".to_string());
    let project_scope = if raw_scope == "renovation" {
        "renovation".to_string()
    } else {
        "new_build".to_string()
    };
    let existing_structures = if project_scope == "renovation" {
        normalize_existing_structures(
            "renovation",
            build_spec
                .map(|s| s.existing_structures.as_slice())
                .unwrap_or(&[]),
        )
    } else {
        Vec::new()
    };

    let fx_rate_micros = fx_to_micros(location.fx_rate_from_usd);
    let expected_low_local = round_micros(tiers.low.totals.grand_total_cents, fx_rate_micros);
    let expected_med_local = round_micros(tiers.medium.totals.grand_total_cents, fx_rate_micros);
    let expected_high_local = round_micros(tiers.high.totals.grand_total_cents, fx_rate_micros);

    // Use reported grand_total_local_currency when positive & finite so Lean 4 actively checks
    // that the emitted local-currency figure matches roundMicros(grand_total_cents, fx_rate_micros).
    let local_from_tier = |t: &TierEstimate, fallback: i64| -> i64 {
        let v = t.totals.grand_total_local_currency;
        if v.is_finite() && v > 0.0 {
            (v * 100.0).round_ties_even() as i64
        } else {
            fallback
        }
    };
    let low_local_cents = local_from_tier(&tiers.low, expected_low_local);
    let medium_local_cents = local_from_tier(&tiers.medium, expected_med_local);
    let high_local_cents = local_from_tier(&tiers.high, expected_high_local);

    let phases: Vec<LeanPhaseInput> = benchmark_comparison
        .map(|bc| {
            bc.five_phase_breakdown
                .iter()
                .map(|p| {
                    let lo_c = if p.low_cents > 0 || p.low_usd == 0.0 {
                        p.low_cents
                    } else {
                        (p.low_usd * 100.0).round_ties_even() as i64
                    };
                    let md_c = if p.medium_cents > 0 || p.medium_usd == 0.0 {
                        p.medium_cents
                    } else {
                        (p.medium_usd * 100.0).round_ties_even() as i64
                    };
                    let hi_c = if p.high_cents > 0 || p.high_usd == 0.0 {
                        p.high_cents
                    } else {
                        (p.high_usd * 100.0).round_ties_even() as i64
                    };
                    LeanPhaseInput {
                        phase: p.phase.clone(),
                        low_cents: lo_c.max(0),
                        medium_cents: md_c.max(0),
                        high_cents: hi_c.max(0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let bundle = LeanBundleInput {
        low: low_in,
        medium: med_in,
        high: high_in,
        project_scope,
        existing_structures,
        fx_rate_micros,
        low_local_cents,
        medium_local_cents,
        high_local_cents,
        phases,
    };

    (lean_inputs, bundle)
}

/// Formally verify EVERY accuracy invariant of a complete 3-tier estimate via Lean 4
/// (`BuilderCost.validateBundle_sound`) and issue a SHA-256 report certificate.
pub async fn verify_full_estimate_with_lean(
    estimate_id: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    build_spec: Option<&BuildSpecOptions>,
    benchmark_comparison: Option<&BenchmarkComparison>,
    settings: &Settings,
) -> ReportCertificate {
    let (lean_inputs, bundle) = build_lean_bundle_input(
        building_summary,
        location,
        tiers,
        build_spec,
        benchmark_comparison,
    );

    let bundle_res = validate_bundle_with_lean(&bundle, settings).await;

    let mut tier_results = BTreeMap::new();
    tier_results.insert("low".to_string(), bundle_res.low_result.clone());
    tier_results.insert("medium".to_string(), bundle_res.medium_result.clone());
    tier_results.insert("high".to_string(), bundle_res.high_result.clone());

    let all_tiers_ok = bundle_res.low_result.valid
        && bundle_res.low_result.exit_code == 0
        && bundle_res.medium_result.valid
        && bundle_res.medium_result.exit_code == 0
        && bundle_res.high_result.valid
        && bundle_res.high_result.exit_code == 0;

    let verified = bundle_res.valid
        && bundle_res.exit_code == 0
        && all_tiers_ok
        && bundle_res.tier_ordering_verified
        && bundle_res.cross_tier_consistency_verified
        && bundle_res.renovation_scope_verified
        && bundle_res.fx_conversion_verified
        && bundle_res.phase_conservation_verified
        && bundle_res.errors.is_empty();

    let digest = compute_report_sha256(estimate_id, building_summary, location, &lean_inputs);
    let cert_id = format!(
        "L4-{}",
        hex::encode(Uuid::new_v4().as_bytes())[..12].to_ascii_uppercase()
    );

    let lean_version = if bundle_res.lean_version.is_empty() {
        "4.36.0".to_string()
    } else {
        bundle_res.lean_version.clone()
    };
    let theorem_ref = if bundle_res.theorem_ref.is_empty() {
        "BuilderCost.validateBundle_sound".to_string()
    } else {
        bundle_res.theorem_ref.clone()
    };

    ReportCertificate {
        certificate_id: cert_id,
        verified,
        verified_at_utc: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        report_sha256: digest,
        lean_version,
        theorem_ref,
        all_tiers_verified: all_tiers_ok,
        tier_ordering_verified: bundle_res.tier_ordering_verified,
        cross_tier_consistency_verified: bundle_res.cross_tier_consistency_verified,
        renovation_scope_verified: bundle_res.renovation_scope_verified,
        fx_conversion_verified: bundle_res.fx_conversion_verified,
        phase_conservation_verified: bundle_res.phase_conservation_verified,
        checked_invariants: bundle_res.checked_invariants,
        tier_results,
        errors: bundle_res.errors,
    }
}

/// Re-verify every tier of a printable report via the Lean 4 bundle theorem prover and issue a SHA-256 certificate.
pub async fn verify_report_with_lean(
    estimate_id: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    _precomputed_results: Option<&BTreeMap<String, ValidationResult>>,
    settings: &Settings,
) -> ReportCertificate {
    verify_full_estimate_with_lean(
        estimate_id,
        building_summary,
        location,
        tiers,
        None,
        None,
        settings,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimator::{build_tiered_estimates, PricedLabor, PricedMaterial};
    use crate::schemas::{PricingSource, TierKey};

    #[tokio::test]
    async fn report_sha256_is_deterministic_and_verify_issues_uppercase_l4_cert() {
        let settings = Settings::from_env();
        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![PricedMaterial {
            name: "2x4 SPF Framing Lumber".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 480.0,
            unit: "stud".into(),
            base_unit_cost_cents: 425,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "baseline".into(),
            source_url: None,
            fallback_reason: None,
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: vec![],
            search_model_used: None,
            static_baseline_cents: 0,
        }];
        let labs = vec![PricedLabor {
            trade: "Rough Carpentry & Framing".into(),
            hours: 320.0,
            base_hourly_rate_cents: 4211,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "baseline".into(),
            source_url: None,
            fallback_reason: None,
        }];

        let computed = build_tiered_estimates(&bs, &loc, &mats, &labs, 1000);
        let dummy_val = ValidationResult {
            valid: true,
            exit_code: 0,
            lean_version: "4.36.0".into(),
            theorem_ref: "BuilderCost.validateEstimate_sound".into(),
            checked_invariants: vec![],
            errors: vec![],
            computed: None,
        };
        let tiers = EstimateTiers {
            low: TierEstimate {
                tier: TierKey::Low,
                label: "Low".into(),
                description: "Low".into(),
                materials: computed.low.materials.clone(),
                labor: computed.low.labor.clone(),
                totals: computed.low.totals.clone(),
                lean_validation: dummy_val.clone(),
            },
            medium: TierEstimate {
                tier: TierKey::Medium,
                label: "Medium".into(),
                description: "Medium".into(),
                materials: computed.medium.materials.clone(),
                labor: computed.medium.labor.clone(),
                totals: computed.medium.totals.clone(),
                lean_validation: dummy_val.clone(),
            },
            high: TierEstimate {
                tier: TierKey::High,
                label: "High".into(),
                description: "High".into(),
                materials: computed.high.materials.clone(),
                labor: computed.high.labor.clone(),
                totals: computed.high.totals.clone(),
                lean_validation: dummy_val,
            },
        };

        let cert1 = verify_report_with_lean("est-123", &bs, &loc, &tiers, None, &settings).await;
        let cert2 = verify_report_with_lean("est-123", &bs, &loc, &tiers, None, &settings).await;
        assert!(cert1.verified, "Expected verified cert, errors={:?}", cert1.errors);
        assert!(cert1.all_tiers_verified);
        assert!(cert1.tier_ordering_verified);
        assert_eq!(cert1.report_sha256.len(), 64);
        assert_eq!(cert1.report_sha256, cert2.report_sha256);
        assert!(cert1.certificate_id.starts_with("L4-"));
        assert_eq!(cert1.certificate_id.len(), 15);
        assert!(cert1.certificate_id[3..].chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));

        // Tamper 1 cent -> must fail
        let mut tampered = tiers.clone();
        tampered.medium.totals.grand_total_cents += 1;
        let bad_cert =
            verify_report_with_lean("est-123", &bs, &loc, &tampered, None, &settings).await;
        assert!(!bad_cert.verified);
        assert!(!bad_cert.all_tiers_verified);
        assert!(!bad_cert.errors.is_empty());
    }

    #[test]
    fn compute_report_sha256_matches_python_bit_for_bit() {
        use crate::schemas::{LeanComponentInput, LeanLaborInput};

        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mut lean_inputs = BTreeMap::new();
        lean_inputs.insert(
            "low".to_string(),
            LeanEstimateInput {
                footprint_sqft_milli: 1_400_000,
                conditioned_sqft_milli: 2_400_000,
                stories: 2,
                material_multiplier_bps: 9800,
                labor_multiplier_bps: 9500,
                overhead_bps: 1000,
                material_adjusted_total_cents: 168_000,
                labor_adjusted_total_cents: 1_280_000,
                subtotal_adjusted_cents: 1_448_000,
                overhead_cents: 144_800,
                grand_total_cents: 1_592_800,
                components: vec![LeanComponentInput {
                    name: "2x4 SPF Framing Lumber".into(),
                    category: "framing".into(),
                    unit: "stud".into(),
                    qty_milli: 480_000,
                    base_unit_cost_cents: 357,
                    adjusted_unit_cost_cents: 350,
                    adjusted_total_cents: 168_000,
                }],
                labor: vec![LeanLaborInput {
                    trade: "Rough Carpentry & Framing".into(),
                    hours_milli: 320_000,
                    base_hourly_rate_cents: 4211,
                    adjusted_hourly_rate_cents: 4000,
                    adjusted_total_cents: 1_280_000,
                }],
            },
        );
        let digest = compute_report_sha256("est-123", &bs, &loc, &lean_inputs);
        assert_eq!(
            digest,
            "cf7f95c904d5d07b22d13ee6fd5a9560802f2fef9c90f8913d3934f068daf166"
        );
    }

    #[test]
    fn write_ensure_ascii_string_matches_python_json_dumps() {
        let mut out = String::new();
        write_ensure_ascii_string("a\"b\\c\x08\x0c\n\r\t\x01\x7f–🏠", &mut out);
        assert_eq!(
            out,
            "\"a\\\"b\\\\c\\b\\f\\n\\r\\t\\u0001\\u007f\\u2013\\ud83c\\udfe0\""
        );
    }

    #[test]
    fn compute_report_sha256_non_ascii_and_surrogate_matches_python() {
        use crate::schemas::{LeanComponentInput, LeanLaborInput};

        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, TX — Central 🏠".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mut lean_inputs = BTreeMap::new();
        lean_inputs.insert(
            "low".to_string(),
            LeanEstimateInput {
                footprint_sqft_milli: 1_400_000,
                conditioned_sqft_milli: 2_400_000,
                stories: 2,
                material_multiplier_bps: 9800,
                labor_multiplier_bps: 9500,
                overhead_bps: 1000,
                material_adjusted_total_cents: 132_501,
                labor_adjusted_total_cents: 1_280_000,
                subtotal_adjusted_cents: 1_412_501,
                overhead_cents: 141_250,
                grand_total_cents: 1_553_751,
                components: vec![LeanComponentInput {
                    name: "Steel Rebar Rods (#4/#5 / 12mm–16mm)".into(),
                    category: "masonry_concrete".into(),
                    unit: "12m_rod".into(),
                    qty_milli: 87_000,
                    base_unit_cost_cents: 1554,
                    adjusted_unit_cost_cents: 1523,
                    adjusted_total_cents: 132_501,
                }],
                labor: vec![LeanLaborInput {
                    trade: "Rough Carpentry & Framing".into(),
                    hours_milli: 320_000,
                    base_hourly_rate_cents: 4211,
                    adjusted_hourly_rate_cents: 4000,
                    adjusted_total_cents: 1_280_000,
                }],
            },
        );
        let digest = compute_report_sha256("est-nonascii-1", &bs, &loc, &lean_inputs);
        assert_eq!(
            digest,
            "fe2c33376dd9ff1477788633aa67cba58185e87a8cc41553640b0b7c1868fca4"
        );
    }

    #[test]
    fn compute_report_sha256_matches_python_golden_report_verify_fixture() {
        use crate::schemas::{
            LaborLineItem, MaterialLineItem, ReportVerifyRequest, TierKey,
        };

        let build_tier = |tier: TierKey,
                          label: &str,
                          base_u_cents: i64,
                          adj_u_cents: i64,
                          mat_tot_cents: i64,
                          ovh_cents: i64,
                          gt_cents: i64| TierEstimate {
            tier,
            label: label.into(),
            description: "Golden tier".into(),
            materials: vec![MaterialLineItem {
                id: "mat-3".into(),
                name: "Steel Rebar Rods (#4/#5 / 12mm–16mm)".into(),
                category: "masonry_concrete".into(),
                specification: String::new(),
                quantity: 87.0,
                qty_milli: 87_000,
                unit: "12m_rod".into(),
                base_unit_cost_usd: base_u_cents as f64 / 100.0,
                base_unit_cost_cents: base_u_cents,
                adjusted_unit_cost_usd: adj_u_cents as f64 / 100.0,
                adjusted_unit_cost_cents: adj_u_cents,
                adjusted_total_usd: mat_tot_cents as f64 / 100.0,
                adjusted_total_cents: mat_tot_cents,
                low_unit_cost_usd: 15.23,
                low_unit_cost_cents: 1523,
                high_unit_cost_usd: 23.57,
                high_unit_cost_cents: 2357,
                low_total_usd: 1325.01,
                low_total_cents: 132_501,
                high_total_usd: 2050.59,
                high_total_cents: 205_059,
                retailer_quotes: vec![],
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "BuilderCost Calibrated Baseline".into(),
                source_url: None,
                fallback_reason: None,
            }],
            labor: vec![LaborLineItem {
                id: "lab-1".into(),
                trade: "Rough Carpentry & Framing".into(),
                hours: 320.0,
                hours_milli: 320_000,
                base_hourly_rate_usd: 42.11,
                base_hourly_rate_cents: 4211,
                adjusted_hourly_rate_usd: 40.0,
                adjusted_hourly_rate_cents: 4000,
                adjusted_total_usd: 12800.0,
                adjusted_total_cents: 1_280_000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "BuilderCost Burdened Trade Labor Baseline".into(),
                source_url: None,
                fallback_reason: None,
            }],
            totals: crate::schemas::EstimateTotals {
                material_base_total_cents: base_u_cents * 87,
                material_adjusted_total_cents: mat_tot_cents,
                labor_base_total_cents: 1_347_520,
                labor_adjusted_total_cents: 1_280_000,
                subtotal_adjusted_cents: mat_tot_cents + 1_280_000,
                overhead_bps: 1000,
                overhead_cents: ovh_cents,
                grand_total_cents: gt_cents,
                material_adjusted_total_usd: mat_tot_cents as f64 / 100.0,
                labor_adjusted_total_usd: 12800.0,
                subtotal_adjusted_usd: (mat_tot_cents + 1_280_000) as f64 / 100.0,
                overhead_usd: ovh_cents as f64 / 100.0,
                grand_total_usd: gt_cents as f64 / 100.0,
                grand_total_local_currency: gt_cents as f64 / 100.0,
                currency_code: "USD".into(),
            },
            lean_validation: ValidationResult {
                valid: true,
                exit_code: 0,
                lean_version: "4.36.0".into(),
                theorem_ref: "BuilderCost.validateEstimate_sound".into(),
                checked_invariants: vec![],
                errors: vec![],
                computed: None,
            },
        };

        let req = ReportVerifyRequest {
            estimate_id: "golden-inline-001".into(),
            building_summary: BuildingSummary {
                building_type: "Single-Family Residential".into(),
                stories: 2,
                footprint_sqft: 1400.0,
                conditioned_sqft: 2400.0,
                dimensions_ft: "40 x 35".into(),
                rooms: vec!["Living Room".into(), "Kitchen".into()],
                vision_notes: String::new(),
                detected_address: None,
            },
            location: LocationResponse {
                query: "Austin, TX".into(),
                display_name: "Austin, TX — Central 🏠".into(),
                country_code: "US".into(),
                latitude: 30.2672,
                longitude: -97.7431,
                geocode_source: "gazetteer".into(),
                material_multiplier: 0.98,
                material_multiplier_bps: 9800,
                labor_multiplier: 0.95,
                labor_multiplier_bps: 9500,
                currency_code: "USD".into(),
                native_currency_code: "USD".into(),
                fx_rate_from_usd: 1.0,
                fx_source: "usd_base".into(),
            },
            tiers: EstimateTiers {
                low: build_tier(
                    TierKey::Low,
                    "Low — Economy / Builder Grade",
                    1554,
                    1523,
                    132_501,
                    141_250,
                    1_553_751,
                ),
                medium: build_tier(
                    TierKey::Medium,
                    "Medium — Standard / Mid-Range",
                    1850,
                    1813,
                    157_731,
                    143_773,
                    1_581_504,
                ),
                high: build_tier(
                    TierKey::High,
                    "High — Premium / Custom Architectural",
                    2405,
                    2357,
                    205_059,
                    148_506,
                    1_633_565,
                ),
            },
            build_spec_applied: None,
            benchmark_comparison: None,
        };

        let mut lean_inputs = BTreeMap::new();
        lean_inputs.insert(
            "low".to_string(),
            tier_to_lean_input(&req.building_summary, &req.location, &req.tiers.low),
        );
        lean_inputs.insert(
            "medium".to_string(),
            tier_to_lean_input(&req.building_summary, &req.location, &req.tiers.medium),
        );
        lean_inputs.insert(
            "high".to_string(),
            tier_to_lean_input(&req.building_summary, &req.location, &req.tiers.high),
        );
        let digest =
            compute_report_sha256(&req.estimate_id, &req.building_summary, &req.location, &lean_inputs);
        assert_eq!(
            digest,
            "01feb543282c6f583bedb7d310cc4c98449232cbb97993c27de221e7b1160993"
        );
    }
}
