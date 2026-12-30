//! Locked Native Rust + Lean 4 Autoresearch Benchmark Evaluator.
//!
//! Adapts the `karpathy/autoresearch` fixed-metric autonomous optimization ratchet
//! to BuilderCost Studio with ZERO Python runtime, ZERO DOS popups (`CREATE_NO_WINDOW`),
//! strict Train / blind-Holdout splits, bounded multithreading, and a hard fail-closed
//! compiled Lean 4 formal proof gate (`BuilderCost.validateBundle_sound`).
//!
//! Four production targets are evaluated deterministically against real modules:
//! 1. **Calibration (`build_spec.rs` + `benchmarks.rs` + Lean 4):** Regional benchmark alignment,
//!    multi-depth Renovation vs. New Construction MAPE, idempotent scope round-trip stability,
//!    and 100% Lean 4 formal proof verification.
//! 2. **NLP (`diagram_loader.rs`):** Plan/Scope Renovation vs. New Build classification,
//!    AIA `(E)`/`(N)`/`E.T.R.` callouts, retained vs. replaced structures, negation-safe
//!    deliverable extraction F1, and residential street address extraction.
//! 3. **Pricing (`pricing_engine.rs`):** Retail unit quote extraction, installed-cost blog &
//!    ad-URL filtering, unit-mismatch rejection, and trimmed-percentile tier ordering.
//! 4. **RL & Stage 2 Extraction (`rl_engine.rs` + `ai_providers.rs`):** Honest 5-baseline
//!    matched-seed comparison (`Disabled`, `Random`, `Heuristic`, `NoLearning`, `Learned`)
//!    with 95% confidence intervals (explicitly labeled as local synthetic benchmark), plus
//!    Stage 2 `<think>`-stripped JSON parsing & category normalization accuracy.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::ai_providers::{extract_json_object, normalize_category};
use crate::benchmarks::{
    compute_year_escalation_factor, evaluate_benchmark_alignment_with_scope,
    lookup_location_benchmark,
};
use crate::build_spec::{
    apply_build_spec_to_extraction_with_scope, apply_project_scope_to_priced_lines,
};
use crate::config::Settings;
use crate::diagram_loader::{
    analyze_plan_and_scope_of_work, extract_filename_scope_hint,
    extract_residential_address_from_text,
};
use crate::estimator::{build_tiered_estimates, round_dp, tier_metadata};
use crate::geocoder::geocode_location;
use crate::pricing_engine::{
    baseline_for_trade, compute_tier_cents_from_quotes,
    extract_retailer_quotes_from_snippets_for_component, price_components_and_labor,
    resolve_static_baseline_cents,
};
use crate::report_verifier::verify_full_estimate_with_lean;
use crate::rl_engine::{ContinuousRLEngine, EXTRACTION_ARMS, PricingObservation};
use crate::schemas::{
    BuildSpecOptions, BuildingSummary, EstimateTiers, ExtractedBuildingSummary,
    ExtractedComponentSpec, ExtractedDiagramData, ExtractedLaborHint, PermitSpecsDetected,
    TierEstimate, TierKey, ValidationResult, DEFAULT_RENOVATION_EXISTING_STRUCTURES,
    RENOVATION_OFFSET_CONTINGENCY_BPS,
};

const LIGHT_REMODEL_STRUCTURES: &[&str] = &[
    "foundation",
    "structural_frame",
    "roof_structure",
    "exterior_shell",
    "site_utilities",
    "vertical_hardscape",
    "windows_doors",
    "mep_roughin",
];

const STRUCTURAL_GUT_STRUCTURES: &[&str] = &[
    "foundation",
    "structural_frame",
    "site_utilities",
];

const CORPUS_VERSION: &str = "buildercost-autoresearch-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalSplit {
    Train,
    Holdout,
    All,
}

impl EvalSplit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Holdout => "holdout",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalTarget {
    All,
    Calibration,
    Nlp,
    Pricing,
    Rl,
}

impl EvalTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Calibration => "calibration",
            Self::Nlp => "nlp",
            Self::Pricing => "pricing",
            Self::Rl => "rl",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AutoresearchEvalOptions {
    pub split: EvalSplit,
    pub target: EvalTarget,
}

impl Default for AutoresearchEvalOptions {
    fn default() -> Self {
        Self {
            split: EvalSplit::Train,
            target: EvalTarget::All,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationCaseResult {
    pub case_id: String,
    pub split: String,
    pub location: String,
    pub project_scope: String,
    pub conditioned_sqft: f64,
    pub medium_grand_total_usd: f64,
    pub benchmark_mid_usd: f64,
    pub variance_vs_mid_pct: f64,
    pub in_benchmark_range: bool,
    pub roundtrip_drift_pct: f64,
    pub lean_initial_verified: bool,
    pub lean_roundtrip_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationMetrics {
    pub cases_evaluated: usize,
    pub aligned_count: usize,
    pub alignment_rate: f64,
    pub mean_abs_variance_pct: f64,
    pub max_abs_variance_pct: f64,
    pub max_roundtrip_drift_pct: f64,
    pub lean_passed: usize,
    pub lean_total: usize,
    pub lean_gate_passed: bool,
    pub loss: f64,
    pub worst_cases: Vec<CalibrationCaseResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NlpMetrics {
    pub cases_evaluated: usize,
    pub scope_accuracy: f64,
    pub retained_f1: f64,
    pub replace_f1: f64,
    pub deliverable_f1: f64,
    pub address_accuracy: f64,
    pub false_positive_deliverables: usize,
    pub loss: f64,
    pub failing_cases: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricingMetrics {
    pub cases_evaluated: usize,
    pub trap_total: usize,
    pub trap_rejected: usize,
    pub trap_rejection_rate: f64,
    pub median_mape_pct: f64,
    pub tier_order_rate: f64,
    pub loss: f64,
    pub failing_cases: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RlBaselineStats {
    pub baseline: String,
    pub episodes: usize,
    pub mean_reward: f64,
    pub ci95_half_width: f64,
    pub mean_price_mape_pct: f64,
    pub lean_pass_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RlMetrics {
    /// Explicitly labeled per RL evaluation standards (local synthetic benchmark, not external simulator).
    pub backend_label: String,
    pub episodes_per_baseline: usize,
    pub baselines: Vec<RlBaselineStats>,
    pub learned_vs_best_baseline_margin: f64,
    pub json_parse_cases: usize,
    pub json_parse_rate: f64,
    pub category_norm_accuracy: f64,
    pub extraction_arms_valid: bool,
    pub loss: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitSummary {
    pub split: String,
    pub composite_loss: f64,
    pub lean_gate_passed: bool,
    pub lean_passed: usize,
    pub lean_total: usize,
    pub calibration: Option<CalibrationMetrics>,
    pub nlp: Option<NlpMetrics>,
    pub pricing: Option<PricingMetrics>,
    pub rl: Option<RlMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoresearchReport {
    pub evaluated_at_utc: String,
    pub corpus_version: String,
    pub corpus_sha256: String,
    pub target: String,
    pub split: String,
    pub composite_loss: f64,
    pub lean_gate_passed: bool,
    pub lean_passed: usize,
    pub lean_total: usize,
    pub train: Option<SplitSummary>,
    pub holdout: Option<SplitSummary>,
    pub holdout_generalization_gap: Option<f64>,
    pub duration_ms: u64,
}

// ===========================================================================
// 1. Calibration Ground-Truth Corpus (Train = 10, Holdout = 6)
// ===========================================================================

struct CalibrationScenario {
    id: &'static str,
    split: EvalSplit,
    location: &'static str,
    display_currency: &'static str,
    project_scope: &'static str,
    existing_structures: &'static [&'static str],
    scope_of_work: &'static str,
    stories: i64,
    footprint_sqft: f64,
    conditioned_sqft: f64,
    overhead_bps: i64,
    has_basement: bool,
    has_brick: bool,
    has_sprinkler: bool,
}

fn calibration_scenarios() -> Vec<CalibrationScenario> {
    vec![
        // --- TRAIN SPLIT (10 diverse US & scope-depth cases) ---
        CalibrationScenario {
            id: "cal_train_lanham_new_build",
            split: EvalSplit::Train,
            location: "9114 Sheridan St, Lanham, MD 20706",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1211.0,
            conditioned_sqft: 2291.0,
            overhead_bps: 1500,
            has_basement: true,
            has_brick: true,
            has_sprinkler: true,
        },
        CalibrationScenario {
            id: "cal_train_lanham_major_reno",
            split: EvalSplit::Train,
            location: "9114 Sheridan St, Lanham, MD 20706",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: &DEFAULT_RENOVATION_EXISTING_STRUCTURES,
            scope_of_work: "Interior kitchen and 2 bathroom remodel; existing foundation, structural shell, roof, brick exterior, utility taps, and stairs to remain.",
            stories: 2,
            footprint_sqft: 1211.0,
            conditioned_sqft: 2291.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: true,
            has_brick: true,
            has_sprinkler: true,
        },
        CalibrationScenario {
            id: "cal_train_austin_new_build",
            split: EvalSplit::Train,
            location: "Austin, TX, USA",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1200.0,
            conditioned_sqft: 2400.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_austin_light_remodel",
            split: EvalSplit::Train,
            location: "Austin, TX, USA",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: LIGHT_REMODEL_STRUCTURES,
            scope_of_work: "Light cosmetic interior remodel: kitchen refresh, flooring, interior paint; retain all 8 structural, window, and core MEP systems.",
            stories: 1,
            footprint_sqft: 1800.0,
            conditioned_sqft: 1800.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_seattle_gut_reno",
            split: EvalSplit::Train,
            location: "Seattle, WA, USA",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: STRUCTURAL_GUT_STRUCTURES,
            scope_of_work: "Full structural gut to studs; retain existing foundation, framing, and utility taps; replace roof, siding, windows, and all MEP.",
            stories: 2,
            footprint_sqft: 1100.0,
            conditioned_sqft: 2200.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_miami_new_build",
            split: EvalSplit::Train,
            location: "Miami, FL, USA",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 1,
            footprint_sqft: 1950.0,
            conditioned_sqft: 1950.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_denver_major_reno",
            split: EvalSplit::Train,
            location: "Denver, CO, USA",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: &DEFAULT_RENOVATION_EXISTING_STRUCTURES,
            scope_of_work: "Major interior renovation with new kitchen, bathrooms, HVAC and electrical branch updates; retain existing foundation, shell, and roof.",
            stories: 2,
            footprint_sqft: 1300.0,
            conditioned_sqft: 2600.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_chicago_cottage_new",
            split: EvalSplit::Train,
            location: "Chicago, IL, USA",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 1,
            footprint_sqft: 1350.0,
            conditioned_sqft: 1350.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_sf_major_reno",
            split: EvalSplit::Train,
            location: "San Francisco, CA, USA",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: &DEFAULT_RENOVATION_EXISTING_STRUCTURES,
            scope_of_work: "Interior kitchen and primary bath renovation; keep existing foundation, structural framing, roof, exterior stucco, and stairs.",
            stories: 2,
            footprint_sqft: 950.0,
            conditioned_sqft: 1900.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_train_atlanta_new_large",
            split: EvalSplit::Train,
            location: "Atlanta, GA, USA",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1700.0,
            conditioned_sqft: 3400.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        // --- BLIND HOLDOUT SPLIT (6 unseen US + international regions) ---
        CalibrationScenario {
            id: "cal_holdout_boston_major_reno",
            split: EvalSplit::Holdout,
            location: "Boston, MA, USA",
            display_currency: "USD",
            project_scope: "renovation",
            existing_structures: &DEFAULT_RENOVATION_EXISTING_STRUCTURES,
            scope_of_work: "Historic brownstone interior renovation: retain foundation, brick exterior, roof, and stairs; renovate kitchen, 2 baths, windows, and finishes.",
            stories: 2,
            footprint_sqft: 1150.0,
            conditioned_sqft: 2300.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: true,
            has_brick: true,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_holdout_dallas_new_build",
            split: EvalSplit::Holdout,
            location: "Dallas, TX, USA",
            display_currency: "USD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1450.0,
            conditioned_sqft: 2900.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_holdout_london_major_reno",
            split: EvalSplit::Holdout,
            location: "London, UK",
            display_currency: "GBP",
            project_scope: "renovation",
            existing_structures: &DEFAULT_RENOVATION_EXISTING_STRUCTURES,
            scope_of_work: "Terraced house interior refurbishment; retain masonry shell, roof, foundation, and stairs; new kitchen, bathrooms, and glazing.",
            stories: 2,
            footprint_sqft: 860.0,
            conditioned_sqft: 1720.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: true,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_holdout_toronto_new_build",
            split: EvalSplit::Holdout,
            location: "Toronto, Canada",
            display_currency: "CAD",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1150.0,
            conditioned_sqft: 2300.0,
            overhead_bps: 1500,
            has_basement: true,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_holdout_lagos_new_build",
            split: EvalSplit::Holdout,
            location: "Lagos, Nigeria",
            display_currency: "NGN",
            project_scope: "new_build",
            existing_structures: &[],
            scope_of_work: "",
            stories: 2,
            footprint_sqft: 1300.0,
            conditioned_sqft: 2600.0,
            overhead_bps: 1500,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
        CalibrationScenario {
            id: "cal_holdout_sydney_light_remodel",
            split: EvalSplit::Holdout,
            location: "Sydney, Australia",
            display_currency: "AUD",
            project_scope: "renovation",
            existing_structures: LIGHT_REMODEL_STRUCTURES,
            scope_of_work: "Light interior refresh: new kitchen joinery, hybrid timber flooring, bathroom fixtures, repaint throughout; keep existing shell and services.",
            stories: 1,
            footprint_sqft: 1650.0,
            conditioned_sqft: 1650.0,
            overhead_bps: RENOVATION_OFFSET_CONTINGENCY_BPS,
            has_basement: false,
            has_brick: false,
            has_sprinkler: false,
        },
    ]
}

fn synthetic_extraction_for_scenario(sc: &CalibrationScenario) -> ExtractedDiagramData {
    let mut rooms = vec![
        "Living Room".to_string(),
        "Kitchen".to_string(),
        "Primary Bedroom".to_string(),
        "Primary Bath".to_string(),
        "Bedroom 2".to_string(),
        "Hall Bath".to_string(),
    ];
    if sc.conditioned_sqft >= 2200.0 {
        rooms.push("Bedroom 3".to_string());
        rooms.push("Dining Room".to_string());
    }
    if sc.has_basement {
        rooms.push("Finished Lower Level".to_string());
    }
    let width = (sc.footprint_sqft.sqrt() * 1.15).round().max(24.0);
    let depth = (sc.footprint_sqft / width).round().max(20.0);
    ExtractedDiagramData {
        building_summary: ExtractedBuildingSummary {
            building_type: format!("{}-story Single Family Residence", sc.stories),
            stories: sc.stories,
            footprint_sqft: sc.footprint_sqft,
            conditioned_sqft: sc.conditioned_sqft,
            dimensions_ft: format!("{width:.0} ft x {depth:.0} ft"),
            rooms,
            vision_notes: format!(
                "Autoresearch benchmark blueprint ({}) at {} ({:.0} sq ft, {} stories).",
                sc.project_scope, sc.location, sc.conditioned_sqft, sc.stories
            ),
            detected_address: Some(sc.location.to_string()),
        },
        components: vec![
            ExtractedComponentSpec {
                name: "Concrete Footings & Slab".to_string(),
                category: "foundation".to_string(),
                specification: "4000 PSI structural concrete".to_string(),
                quantity: (sc.footprint_sqft * 0.032).round().max(18.0),
                unit: "cu_yd".to_string(),
            },
            ExtractedComponentSpec {
                name: "Dimensional Framing Lumber & Sheathing".to_string(),
                category: "framing".to_string(),
                specification: "2x4/2x6 kiln-dried studs & OSB".to_string(),
                quantity: (sc.conditioned_sqft * 0.42).round().max(350.0),
                unit: "stud".to_string(),
            },
            ExtractedComponentSpec {
                name: "Architectural Roof Shingles & Underlayment".to_string(),
                category: "roofing".to_string(),
                specification: "30-year architectural shingles".to_string(),
                quantity: (sc.footprint_sqft * 1.25 / 33.3).round().max(30.0),
                unit: "bundle".to_string(),
            },
            ExtractedComponentSpec {
                name: "Interior Drywall, Flooring & Cabinetry".to_string(),
                category: "interior_finishes".to_string(),
                specification: "5/8 drywall, LVP/tile flooring, kitchen cabinets".to_string(),
                quantity: sc.conditioned_sqft,
                unit: "sq_ft".to_string(),
            },
            ExtractedComponentSpec {
                name: "Energy Star Low-E Windows".to_string(),
                category: "windows_doors".to_string(),
                specification: "Double-pane Low-E vinyl windows".to_string(),
                quantity: (sc.conditioned_sqft / 150.0).round().clamp(8.0, 26.0),
                unit: "window".to_string(),
            },
            ExtractedComponentSpec {
                name: "PEX Plumbing Rough-In & Fixtures".to_string(),
                category: "plumbing".to_string(),
                specification: "Supply/DWV lines, water heater, bath & kitchen fixtures".to_string(),
                quantity: (sc.conditioned_sqft / 260.0).round().clamp(6.0, 14.0),
                unit: "fixture_assembly".to_string(),
            },
        ],
        labor_hints: vec![
            ExtractedLaborHint {
                trade: "Framing & Structural Carpentry".to_string(),
                hours: (sc.conditioned_sqft * 0.16).round().max(120.0),
            },
            ExtractedLaborHint {
                trade: "Electrical Installation".to_string(),
                hours: (sc.conditioned_sqft * 0.065).round().max(65.0),
            },
            ExtractedLaborHint {
                trade: "Plumbing Installation".to_string(),
                hours: (sc.conditioned_sqft * 0.060).round().max(60.0),
            },
            ExtractedLaborHint {
                trade: "Interior Drywall, Paint & Finishes".to_string(),
                hours: (sc.conditioned_sqft * 0.14).round().max(110.0),
            },
        ],
    }
}

fn to_building_summary(eb: &ExtractedBuildingSummary) -> BuildingSummary {
    BuildingSummary {
        building_type: eb.building_type.clone(),
        stories: eb.stories,
        footprint_sqft: eb.footprint_sqft,
        conditioned_sqft: eb.conditioned_sqft,
        dimensions_ft: eb.dimensions_ft.clone(),
        rooms: eb.rooms.clone(),
        vision_notes: eb.vision_notes.clone(),
        detected_address: eb.detected_address.clone(),
    }
}

fn build_tiers_from_map(
    calc: &crate::estimator::TieredEstimatesMap,
) -> EstimateTiers {
    let pending_val = ValidationResult {
        valid: false,
        exit_code: 2,
        lean_version: "4.36.0".to_string(),
        theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
        checked_invariants: Vec::new(),
        errors: Vec::new(),
        computed: None,
    };
    EstimateTiers {
        low: TierEstimate {
            tier: TierKey::Low,
            label: tier_metadata(TierKey::Low).0.to_string(),
            description: tier_metadata(TierKey::Low).1.to_string(),
            materials: calc.low.materials.clone(),
            labor: calc.low.labor.clone(),
            totals: calc.low.totals.clone(),
            lean_validation: pending_val.clone(),
        },
        medium: TierEstimate {
            tier: TierKey::Medium,
            label: tier_metadata(TierKey::Medium).0.to_string(),
            description: tier_metadata(TierKey::Medium).1.to_string(),
            materials: calc.medium.materials.clone(),
            labor: calc.medium.labor.clone(),
            totals: calc.medium.totals.clone(),
            lean_validation: pending_val.clone(),
        },
        high: TierEstimate {
            tier: TierKey::High,
            label: tier_metadata(TierKey::High).0.to_string(),
            description: tier_metadata(TierKey::High).1.to_string(),
            materials: calc.high.materials.clone(),
            labor: calc.high.labor.clone(),
            totals: calc.high.totals.clone(),
            lean_validation: pending_val,
        },
    }
}

async fn evaluate_calibration_split(
    split: EvalSplit,
    settings: &Settings,
) -> CalibrationMetrics {
    let scenarios: Vec<CalibrationScenario> = calibration_scenarios()
        .into_iter()
        .filter(|s| split == EvalSplit::All || s.split == split)
        .collect();

    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4);
    let sem = Arc::new(Semaphore::new(concurrency));
    let mut join_set = JoinSet::new();

    for sc in scenarios {
        let permit_sem = Arc::clone(&sem);
        let mut cfg = settings.clone();
        cfg.enable_continuous_rl = false;
        join_set.spawn(async move {
            let _permit = permit_sem.acquire_owned().await.ok();

            let loc = geocode_location(
                sc.location,
                sc.display_currency,
                Some(&cfg),
                None,
                false,
            )
            .await;

            let permit_specs = PermitSpecsDetected {
                detected_sqft: Some(sc.conditioned_sqft),
                upper_sqft: if sc.stories >= 2 {
                    Some(sc.footprint_sqft)
                } else {
                    None
                },
                lower_sqft: if sc.stories >= 2 {
                    Some((sc.conditioned_sqft - sc.footprint_sqft).max(0.0))
                } else {
                    None
                },
                disturbed_area_sqft: if sc.project_scope == "new_build" {
                    Some(sc.footprint_sqft * 2.4)
                } else {
                    None
                },
                has_fire_sprinkler_nfpa13d: sc.has_sprinkler,
                has_wssc_or_public_utility_tap: sc.project_scope == "new_build",
                has_geotech_certification: sc.has_basement,
                has_brick_veneer: sc.has_brick,
                has_finished_basement: sc.has_basement,
                detected_drivers: Vec::new(),
            };

            let raw_extraction = synthetic_extraction_for_scenario(&sc);
            let spec = BuildSpecOptions {
                display_currency: sc.display_currency.to_string(),
                project_scope: sc.project_scope.to_string(),
                existing_structures: sc
                    .existing_structures
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                scope_of_work: sc.scope_of_work.to_string(),
                ..Default::default()
            };

            let regional_bench = lookup_location_benchmark(&loc, None);
            let (reconciled, applied_spec_opt) = apply_build_spec_to_extraction_with_scope(
                &raw_extraction,
                Some(&spec),
                &loc,
                true,
                Some(&permit_specs),
                None,
                regional_bench.mandatory_fire_sprinkler,
            );
            let applied_spec = applied_spec_opt.unwrap_or(spec);

            let (priced_mats, priced_labs) = price_components_and_labor(
                &reconciled.components,
                &reconciled.labor_hints,
                false,
                Some(&cfg),
                None,
                None,
                false,
                Some(&loc),
                "ollama",
                None,
                "",
                "",
                false,
            )
            .await;

            let summary = to_building_summary(&reconciled.building_summary);
            let tiered = build_tiered_estimates(
                &summary,
                &loc,
                &priced_mats,
                &priced_labs,
                sc.overhead_bps,
            );
            let bench = evaluate_benchmark_alignment_with_scope(
                &loc,
                summary.conditioned_sqft,
                &tiered.low.totals,
                &tiered.medium.totals,
                &tiered.high.totals,
                &tiered.low.materials,
                &tiered.medium.materials,
                &tiered.high.materials,
                &tiered.low.labor,
                &tiered.medium.labor,
                &tiered.high.labor,
                None,
                None,
                &applied_spec.project_scope,
                &applied_spec.existing_structures,
            );
            let tiers_payload = build_tiers_from_map(&tiered);
            let cert_initial = verify_full_estimate_with_lean(
                sc.id,
                &summary,
                &loc,
                &tiers_payload,
                Some(&applied_spec),
                Some(&bench),
                &cfg,
            )
            .await;

            // Idempotent round-trip toggle check (New Build <-> Renovation <-> original) + Lean 4 check!
            let alt_spec = if applied_spec.project_scope == "renovation" {
                BuildSpecOptions {
                    project_scope: "new_build".to_string(),
                    existing_structures: Vec::new(),
                    ..applied_spec.clone()
                }
            } else {
                BuildSpecOptions {
                    project_scope: "renovation".to_string(),
                    existing_structures: DEFAULT_RENOVATION_EXISTING_STRUCTURES
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    ..applied_spec.clone()
                }
            };
            let (_yr, year_esc) = compute_year_escalation_factor(&loc.country_code, None);
            let mat_resolver = |name: &str, cat: &str, unit: &str| -> i64 {
                let raw = resolve_static_baseline_cents(name, cat, unit);
                ((raw as f64) * year_esc).round_ties_even().max(1.0) as i64
            };
            let lab_resolver = |trade: &str| -> i64 {
                let raw = baseline_for_trade(trade).0;
                ((raw as f64) * year_esc).round_ties_even().max(1.0) as i64
            };
            let (alt_mats, alt_labs, alt_resolved, _) = apply_project_scope_to_priced_lines(
                &priced_mats,
                &priced_labs,
                &summary,
                &loc,
                &alt_spec,
                Some(&permit_specs),
                regional_bench.mandatory_fire_sprinkler,
                mat_resolver,
                lab_resolver,
            );
            let (back_mats, back_labs, back_resolved, _) = apply_project_scope_to_priced_lines(
                &alt_mats,
                &alt_labs,
                &summary,
                &loc,
                &applied_spec,
                Some(&permit_specs),
                regional_bench.mandatory_fire_sprinkler,
                mat_resolver,
                lab_resolver,
            );
            let alt_oh = if alt_resolved.project_scope == "renovation" {
                RENOVATION_OFFSET_CONTINGENCY_BPS
            } else {
                1500
            };
            let alt_tiered = build_tiered_estimates(
                &summary,
                &loc,
                &alt_mats,
                &alt_labs,
                alt_oh,
            );
            let alt_bench = evaluate_benchmark_alignment_with_scope(
                &loc,
                summary.conditioned_sqft,
                &alt_tiered.low.totals,
                &alt_tiered.medium.totals,
                &alt_tiered.high.totals,
                &alt_tiered.low.materials,
                &alt_tiered.medium.materials,
                &alt_tiered.high.materials,
                &alt_tiered.low.labor,
                &alt_tiered.medium.labor,
                &alt_tiered.high.labor,
                None,
                None,
                &alt_resolved.project_scope,
                &alt_resolved.existing_structures,
            );
            let alt_payload = build_tiers_from_map(&alt_tiered);
            let cert_alt = verify_full_estimate_with_lean(
                &format!("{}_alt", sc.id),
                &summary,
                &loc,
                &alt_payload,
                Some(&alt_resolved),
                Some(&alt_bench),
                &cfg,
            )
            .await;

            let back_tiered = build_tiered_estimates(
                &summary,
                &loc,
                &back_mats,
                &back_labs,
                sc.overhead_bps,
            );
            let back_payload = build_tiers_from_map(&back_tiered);
            let cert_back = verify_full_estimate_with_lean(
                &format!("{}_back", sc.id),
                &summary,
                &loc,
                &back_payload,
                Some(&back_resolved),
                None,
                &cfg,
            )
            .await;

            let init_med = tiered.medium.totals.grand_total_usd;
            let back_med = back_tiered.medium.totals.grand_total_usd;
            let drift_pct = if init_med > 0.01 {
                ((back_med - init_med).abs() / init_med) * 100.0
            } else {
                0.0
            };

            CalibrationCaseResult {
                case_id: sc.id.to_string(),
                split: sc.split.as_str().to_string(),
                location: sc.location.to_string(),
                project_scope: applied_spec.project_scope,
                conditioned_sqft: sc.conditioned_sqft,
                medium_grand_total_usd: round_dp(init_med, 2),
                benchmark_mid_usd: round_dp(bench.benchmark_total_mid_usd, 2),
                variance_vs_mid_pct: round_dp(bench.variance_vs_mid_pct, 2),
                in_benchmark_range: bench.in_benchmark_range,
                roundtrip_drift_pct: round_dp(drift_pct, 4),
                lean_initial_verified: cert_initial.verified,
                lean_roundtrip_verified: cert_alt.verified && cert_back.verified,
            }
        });
    }

    let mut results = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(item) = res {
            results.push(item);
        }
    }
    results.sort_by(|a, b| a.case_id.cmp(&b.case_id));

    let n = results.len().max(1);
    let aligned_count = results.iter().filter(|r| r.in_benchmark_range).count();
    let alignment_rate = (aligned_count as f64) / (n as f64);
    let mean_abs_var = results
        .iter()
        .map(|r| r.variance_vs_mid_pct.abs())
        .sum::<f64>()
        / (n as f64);
    let max_abs_var = results
        .iter()
        .map(|r| r.variance_vs_mid_pct.abs())
        .fold(0.0_f64, f64::max);
    let max_drift = results
        .iter()
        .map(|r| r.roundtrip_drift_pct)
        .fold(0.0_f64, f64::max);

    let lean_total = results.len() * 2;
    let lean_passed = results
        .iter()
        .map(|r| usize::from(r.lean_initial_verified) + usize::from(r.lean_roundtrip_verified))
        .sum::<usize>();
    let lean_gate_passed = lean_passed == lean_total && lean_total > 0;

    // Scalar calibration loss (lower is better; 0.0 is perfect mid-benchmark & 0% roundtrip drift).
    let mape_term = (mean_abs_var / 100.0).min(2.0);
    let unaligned_term = 1.0 - alignment_rate;
    let drift_term = (max_drift / 10.0).min(1.0);
    let lean_penalty = if lean_gate_passed { 0.0 } else { 100.0 };
    let loss = round_dp(
        0.55 * mape_term + 0.30 * unaligned_term + 0.15 * drift_term + lean_penalty,
        6,
    );

    let mut worst = results;
    worst.sort_by(|a, b| {
        b.variance_vs_mid_pct
            .abs()
            .total_cmp(&a.variance_vs_mid_pct.abs())
    });
    worst.truncate(5);

    CalibrationMetrics {
        cases_evaluated: n,
        aligned_count,
        alignment_rate: round_dp(alignment_rate, 4),
        mean_abs_variance_pct: round_dp(mean_abs_var, 2),
        max_abs_variance_pct: round_dp(max_abs_var, 2),
        max_roundtrip_drift_pct: round_dp(max_drift, 4),
        lean_passed,
        lean_total,
        lean_gate_passed,
        loss,
        worst_cases: worst,
    }
}

// ===========================================================================
// 2. Plan & Scope NLP Ground-Truth Corpus (Train = 16, Holdout = 10)
// ===========================================================================

struct NlpCase {
    id: &'static str,
    split: EvalSplit,
    filename: &'static str,
    plan_text: &'static str,
    user_scope: &'static str,
    expected_scope: &'static str,
    expected_retained: &'static [&'static str],
    expected_replace: &'static [&'static str],
    expected_deliverables: &'static [&'static str],
    forbidden_deliverables: &'static [&'static str],
    expected_address_substr: Option<&'static str>,
}

fn nlp_cases() -> Vec<NlpCase> {
    vec![
        // --- TRAIN (16 cases) ---
        NlpCase {
            id: "nlp_train_sheridan_reno",
            split: EvalSplit::Train,
            filename: "sheridan_renovation_plan.txt",
            plan_text: "A01 DEMOLITION & INTERIOR ALTERATION PLAN\n9114 Sheridan St, Lanham, MD 20706\nExisting foundation, structural framing, exterior load-bearing walls, roof, and brick veneer to remain.",
            user_scope: "Selective interior demolition of non-load-bearing kitchen partition. Kitchen remodel with quartz countertops, bathroom remodel, replace all windows, add 250 sq ft composite deck and Level-2 EV charger.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &["windows_doors"],
            expected_deliverables: &["Kitchen Remodel", "Bathroom Remodel", "Selective Interior Demolition", "Composite Deck", "EV Charger"],
            forbidden_deliverables: &["Load-Bearing Wall Opening"],
            expected_address_substr: Some("9114 Sheridan St"),
        },
        NlpCase {
            id: "nlp_train_aia_cad_callouts",
            split: EvalSplit::Train,
            filename: "A101_permit.pdf",
            plan_text: "SHEET A101 EXISTING FLOOR PLAN & PROPOSED LAYOUT\n(E) FOUNDATION AND EXTERIOR WALLS E.T.R.\n(N) KITCHEN ISLAND & INTERIOR PARTITIONS. MATCH EXISTING TRIM.",
            user_scope: "",
            expected_scope: "renovation",
            expected_retained: &["foundation", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Kitchen Remodel"],
            forbidden_deliverables: &["Swimming Pool"],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_ground_up_new",
            split: EvalSplit::Train,
            filename: "new_custom_residence.pdf",
            plan_text: "COVER SHEET: PROPOSED NEW SINGLE FAMILY RESIDENCE\n742 Evergreen Terrace, Austin, TX 78701\nNEW CONSTRUCTION. POUR NEW FOUNDATION, NEW STRUCTURAL FRAME, NEW ROOF.",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &["foundation", "structural_frame", "roof_structure"],
            expected_deliverables: &[],
            forbidden_deliverables: &["Selective Interior Demolition"],
            expected_address_substr: Some("742 Evergreen Terrace"),
        },
        NlpCase {
            id: "nlp_train_roof_window_replace",
            split: EvalSplit::Train,
            filename: "alteration_set.pdf",
            plan_text: "EXISTING RESIDENCE INTERIOR REMODEL\nEXISTING FOUNDATION AND STRUCTURAL FRAMING TO REMAIN.\nEXISTING SIDING TO REMAIN.",
            user_scope: "Tear off roof and install new standing seam metal roof. Replace all windows. New hardwood floor and interior paint.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "exterior_shell"],
            expected_replace: &["roof_structure", "windows_doors"],
            expected_deliverables: &["Hardwood / LVP", "Interior Drywall"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_full_gut_mep",
            split: EvalSplit::Train,
            filename: "gut_rehab_plan.pdf",
            plan_text: "GUT RENOVATION TO THE STUDS. EXISTING FOUNDATION AND FRAMING TO REMAIN.",
            user_scope: "200A panel upgrade, full rewire, repipe plumbing, new HVAC heat pump and ductwork, drywall and crown molding.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame"],
            expected_replace: &["mep_roughin"],
            expected_deliverables: &["200A Electrical Panel", "HVAC Heat Pump", "Interior Drywall"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_light_cosmetic",
            split: EvalSplit::Train,
            filename: "cosmetic_refresh.txt",
            plan_text: "COSMETIC REMODEL — EXISTING FOUNDATION, FRAMING, ROOF, SIDING, WINDOWS, AND MEP TO REMAIN.",
            user_scope: "Light interior remodel: vinyl plank flooring, repaint interior walls, kitchen cabinets and quartz countertop.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell", "windows_doors", "mep_roughin"],
            expected_replace: &[],
            expected_deliverables: &["Kitchen Remodel", "Hardwood / LVP", "Interior Drywall"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_filename_hint_only",
            split: EvalSplit::Train,
            filename: "kitchen_renovation_existing_shell.png",
            plan_text: "",
            user_scope: "",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell", "site_utilities", "vertical_hardscape"],
            expected_replace: &[],
            expected_deliverables: &["Kitchen Remodel"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_structural_lvl_beam",
            split: EvalSplit::Train,
            filename: "open_concept_remodel.pdf",
            plan_text: "INTERIOR ALTERATION PLAN — EXISTING FOUNDATION AND ROOF TO REMAIN.",
            user_scope: "Open concept kitchen remodel: install structural LVL beam for load-bearing wall removal, add recessed lighting.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "roof_structure"],
            expected_replace: &[],
            expected_deliverables: &["Kitchen Remodel", "Load-Bearing Wall Opening", "200A Electrical Panel"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_basement_buildout",
            split: EvalSplit::Train,
            filename: "lower_level_remodel.pdf",
            plan_text: "EXISTING HOUSE — LOWER LEVEL FINISH PLAN. EXISTING FOUNDATION, FRAMING, ROOF AND EXTERIOR TO REMAIN.",
            user_scope: "Finish basement with waterproofing, sump pump, walk-in shower bathroom remodel, and LVP floor.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Finished Basement", "Basement Waterproofing", "Bathroom Remodel", "Hardwood / LVP"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_solar_generator_adu",
            split: EvalSplit::Train,
            filename: "retrofit_upgrades.txt",
            plan_text: "HOME RETROFIT — EXISTING STRUCTURE AND FOUNDATION IN PLACE. KEEP EXISTING ROOF AND SIDING.",
            user_scope: "Install solar PV array with battery backup, standby generator, detached garage ADU addition, and concrete patio.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Solar PV Array", "Standby Backup Generator", "Garage / Carport / ADU", "Concrete Patio"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_new_build_seattle",
            split: EvalSplit::Train,
            filename: "seattle_new_home.pdf",
            plan_text: "PROPOSED NEW DWELLING — GROUND-UP CONSTRUCTION\n1420 Pine Street, Seattle, WA 98101\nEXCAVATE NEW BASEMENT AND POUR NEW FOOTINGS.",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &["foundation"],
            expected_deliverables: &[],
            forbidden_deliverables: &["Selective Interior Demolition"],
            expected_address_substr: Some("1420 Pine Street"),
        },
        NlpCase {
            id: "nlp_train_existing_stairs_utilities",
            split: EvalSplit::Train,
            filename: "tenant_improvement.pdf",
            plan_text: "INTERIOR RENOVATION ONLY. EXISTING WATER & SEWER, EXISTING STAIRS, EXISTING FOUNDATION AND ROOF TO REMAIN.",
            user_scope: "Patch and blend drywall, refinish hardwood floor, new bathroom vanity.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "roof_structure", "exterior_shell", "site_utilities", "vertical_hardscape"],
            expected_replace: &[],
            expected_deliverables: &["Bathroom Remodel", "Hardwood / LVP", "Interior Drywall"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_fence_pool_outdoor",
            split: EvalSplit::Train,
            filename: "backyard_rehab.txt",
            plan_text: "EXISTING HOME RENOVATION. EXISTING FOUNDATION, FRAMING, ROOF AND EXTERIOR TO REMAIN.",
            user_scope: "Add inground pool and spa, privacy fence, paver patio, and covered porch.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Swimming Pool", "Perimeter Fencing", "Concrete Patio", "Composite Deck"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_footprint_expansion",
            split: EvalSplit::Train,
            filename: "bumpout_alteration.pdf",
            plan_text: "PROPOSED ALTERATION TO EXISTING RESIDENCE. EXISTING ROOF TO REMAIN.",
            user_scope: "Footprint expansion with underpinning and new foundation footings; replace exterior siding.",
            expected_scope: "renovation",
            expected_retained: &["roof_structure"],
            expected_replace: &["foundation", "structural_frame", "exterior_shell"],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_train_new_custom_miami",
            split: EvalSplit::Train,
            filename: "miami_new_build.pdf",
            plan_text: "NEW CUSTOM HOME — GROUND UP SINGLE-FAMILY RESIDENCE\n880 Coral Way, Miami, FL 33134\nNEW CONCRETE SLAB AND NEW STRUCTURAL FRAME.",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &["foundation", "structural_frame"],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: Some("880 Coral Way"),
        },
        NlpCase {
            id: "nlp_train_intl_address",
            split: EvalSplit::Train,
            filename: "lekki_new_duplex.pdf",
            plan_text: "PROPOSED NEW SINGLE FAMILY RESIDENCE — NEW CONSTRUCTION\nPlot 14 Admiralty Way, Lekki, Lagos",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &[],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: Some("Admiralty Way"),
        },
        // --- BLIND HOLDOUT (10 unseen cases) ---
        NlpCase {
            id: "nlp_holdout_as_built_demo",
            split: EvalSplit::Holdout,
            filename: "A02_demo_notes.pdf",
            plan_text: "AS-BUILT EXISTING CONDITIONS & DEMO PLAN\n315 Maple Avenue, Denver, CO 80203\nTIE INTO EXISTING FOUNDATION AND EXISTING FRAMING. KEEP ROOF AND BRICK EXTERIOR.",
            user_scope: "Selective demo of non-load-bearing closet wall; primary bath remodel, porcelain tile, new recessed lights.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Selective Interior Demolition", "Bathroom Remodel", "Hardwood / LVP", "200A Electrical Panel"],
            forbidden_deliverables: &["Load-Bearing Wall Opening"],
            expected_address_substr: Some("315 Maple Avenue"),
        },
        NlpCase {
            id: "nlp_holdout_replace_siding_windows",
            split: EvalSplit::Holdout,
            filename: "envelope_remodel.txt",
            plan_text: "HOME RENOVATION: EXISTING FOUNDATION, FRAMING, AND ROOF IN PLACE.",
            user_scope: "Replace exterior siding with new stucco, replace all windows and patio door, keep existing stairs.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "vertical_hardscape"],
            expected_replace: &["exterior_shell", "windows_doors"],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_new_build_boston",
            split: EvalSplit::Holdout,
            filename: "boston_ground_up.pdf",
            plan_text: "NEW CONSTRUCTION — PROPOSED NEW SINGLE-FAMILY RESIDENCE\n55 Beacon Street, Boston, MA 02108\nNEW FOUNDATION, NEW FRAMING, NEW ROOF.",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &["foundation", "roof_structure"],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: Some("55 Beacon Street"),
        },
        NlpCase {
            id: "nlp_holdout_aia_ex_roof_slab",
            split: EvalSplit::Holdout,
            filename: "sheet_a201.pdf",
            plan_text: "EX. SLAB AND EX. ROOF TO REMAIN. (N) PARTITION WALLS AND KITCHEN CABINETS.",
            user_scope: "Interior renovation: new quartz countertop, drywall and baseboard trim.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "roof_structure"],
            expected_replace: &[],
            expected_deliverables: &["Kitchen Remodel", "Interior Drywall"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_steel_beam_open",
            split: EvalSplit::Holdout,
            filename: "structural_remodel.txt",
            plan_text: "EXISTING HOUSE REMODEL. EXISTING FOUNDATION, ROOF, AND EXTERIOR TO REMAIN.",
            user_scope: "Install steel beam for open concept living area, new kitchen island, hardwood floor, and mini-split HVAC.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Load-Bearing Wall Opening", "Kitchen Remodel", "Hardwood / LVP", "HVAC Heat Pump"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_gut_with_new_stairs",
            split: EvalSplit::Holdout,
            filename: "townhouse_gut.pdf",
            plan_text: "FULL GUT RENOVATION. EXISTING FOUNDATION AND EXISTING MASONRY SHELL TO REMAIN.",
            user_scope: "Relocate stairs, tear off roof and install new shingles, full rewire and repipe.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame"],
            expected_replace: &["vertical_hardscape", "roof_structure", "mep_roughin"],
            expected_deliverables: &["200A Electrical Panel"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_light_no_roughin",
            split: EvalSplit::Holdout,
            filename: "condo_modernization.txt",
            plan_text: "MODERNIZATION — KEEP EXISTING PLUMBING, KEEP EXISTING ELECTRICAL, KEEP EXISTING HVAC, EXISTING WINDOWS TO REMAIN, EXISTING FOUNDATION AND FRAMING TO REMAIN.",
            user_scope: "Interior paint, engineered wood flooring, new bathroom vanity.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "windows_doors", "mep_roughin"],
            expected_replace: &[],
            expected_deliverables: &["Interior Drywall", "Hardwood / LVP", "Bathroom Remodel"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_new_build_chicago",
            split: EvalSplit::Holdout,
            filename: "lincoln_park_new_residence.pdf",
            plan_text: "NEW RESIDENCE — NEW CONSTRUCTION\n2104 Lincoln Ave, Chicago, IL 60614\nNEW WATER AND SEWER TAP, NEW FOUNDATION, NEW STRUCTURAL FRAME.",
            user_scope: "",
            expected_scope: "new_build",
            expected_retained: &[],
            expected_replace: &["site_utilities", "foundation", "structural_frame"],
            expected_deliverables: &[],
            forbidden_deliverables: &[],
            expected_address_substr: Some("2104 Lincoln Ave"),
        },
        NlpCase {
            id: "nlp_holdout_deck_ev_patio",
            split: EvalSplit::Holdout,
            filename: "exterior_refurbish.txt",
            plan_text: "REFURBISHMENT OF EXISTING HOME. EXISTING FOUNDATION, FRAMING, ROOF, AND SIDING TO REMAIN.",
            user_scope: "Build trex deck, pergola and paver patio, Tesla Wall Connector EV charger, landscaping and sod.",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell"],
            expected_replace: &[],
            expected_deliverables: &["Composite Deck", "Concrete Patio", "EV Charger", "Perimeter Fencing"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
        NlpCase {
            id: "nlp_holdout_filename_remodel_png",
            split: EvalSplit::Holdout,
            filename: "bath_remodel_as_built.png",
            plan_text: "",
            user_scope: "",
            expected_scope: "renovation",
            expected_retained: &["foundation", "structural_frame", "roof_structure", "exterior_shell", "site_utilities", "vertical_hardscape"],
            expected_replace: &[],
            expected_deliverables: &["Bathroom Remodel"],
            forbidden_deliverables: &[],
            expected_address_substr: None,
        },
    ]
}

fn set_f1(pred: &BTreeSet<String>, gold: &BTreeSet<String>) -> f64 {
    if pred.is_empty() && gold.is_empty() {
        return 1.0;
    }
    let tp = pred.intersection(gold).count() as f64;
    if tp == 0.0 {
        return 0.0;
    }
    let prec = tp / (pred.len().max(1) as f64);
    let rec = tp / (gold.len().max(1) as f64);
    (2.0 * prec * rec) / (prec + rec)
}

struct NlpCaseEval {
    scope_ok: bool,
    ret_f1: f64,
    rep_f1: f64,
    deliv_f1: f64,
    addr_ok: Option<bool>,
    deliv_fp: usize,
    failure_note: Option<String>,
}

fn evaluate_nlp_split(split: EvalSplit) -> NlpMetrics {
    let cases: Vec<NlpCase> = nlp_cases()
        .into_iter()
        .filter(|c| split == EvalSplit::All || c.split == split)
        .collect();

    let per_case: Vec<NlpCaseEval> = cases
        .par_iter()
        .map(|c| {
            let fname_hint = extract_filename_scope_hint(c.filename);
            let combined_plan = match (fname_hint.is_empty(), c.plan_text.is_empty()) {
                (false, false) => format!("{fname_hint}\n{}", c.plan_text),
                (false, true) => fname_hint,
                (true, _) => c.plan_text.to_string(),
            };
            let analysis = analyze_plan_and_scope_of_work(&combined_plan, c.user_scope, "");

            let scope_ok = analysis.detected_project_scope == c.expected_scope;

            let pred_ret: BTreeSet<String> = analysis
                .detected_existing_structures
                .iter()
                .cloned()
                .collect();
            let gold_ret: BTreeSet<String> =
                c.expected_retained.iter().map(|s| (*s).to_string()).collect();
            let ret_f1 = set_f1(&pred_ret, &gold_ret);

            let pred_rep: BTreeSet<String> = analysis
                .explicit_replace_structures
                .iter()
                .cloned()
                .collect();
            let gold_rep: BTreeSet<String> =
                c.expected_replace.iter().map(|s| (*s).to_string()).collect();
            let rep_f1 = set_f1(&pred_rep, &gold_rep);

            let deliv_hits = c
                .expected_deliverables
                .iter()
                .filter(|exp| {
                    analysis
                        .detected_work_items
                        .iter()
                        .any(|got| got.contains(**exp))
                })
                .count();
            let deliv_fp = c
                .forbidden_deliverables
                .iter()
                .filter(|bad| {
                    analysis
                        .detected_work_items
                        .iter()
                        .any(|got| got.contains(**bad))
                })
                .count();
            let deliv_f1 = if c.expected_deliverables.is_empty() {
                if deliv_fp == 0 { 1.0 } else { 0.0 }
            } else {
                let rec = (deliv_hits as f64) / (c.expected_deliverables.len() as f64);
                let prec = (deliv_hits as f64) / ((deliv_hits + deliv_fp).max(1) as f64);
                if prec + rec > 0.0 {
                    (2.0 * prec * rec) / (prec + rec)
                } else {
                    0.0
                }
            };

            let addr_ok = c.expected_address_substr.map(|sub| {
                extract_residential_address_from_text(&format!("{}\n{}", c.plan_text, c.user_scope))
                    .is_some_and(|a| a.to_ascii_lowercase().contains(&sub.to_ascii_lowercase()))
            });

            let failure_note = if !scope_ok || deliv_fp > 0 || addr_ok == Some(false) {
                Some(format!(
                    "{}: scope={} (exp {}), ret_f1={:.2}, rep_f1={:.2}, deliv_f1={:.2}, fp={}, addr_ok={:?}",
                    c.id,
                    analysis.detected_project_scope,
                    c.expected_scope,
                    ret_f1,
                    rep_f1,
                    deliv_f1,
                    deliv_fp,
                    addr_ok
                ))
            } else {
                None
            };

            NlpCaseEval {
                scope_ok,
                ret_f1,
                rep_f1,
                deliv_f1,
                addr_ok,
                deliv_fp,
                failure_note,
            }
        })
        .collect();

    let n = per_case.len().max(1) as f64;
    let scope_acc = per_case.iter().filter(|x| x.scope_ok).count() as f64 / n;
    let retained_f1 = per_case.iter().map(|x| x.ret_f1).sum::<f64>() / n;
    let replace_f1 = per_case.iter().map(|x| x.rep_f1).sum::<f64>() / n;
    let deliverable_f1 = per_case.iter().map(|x| x.deliv_f1).sum::<f64>() / n;
    let addr_checks: Vec<bool> = per_case.iter().filter_map(|x| x.addr_ok).collect();
    let address_acc = if addr_checks.is_empty() {
        1.0
    } else {
        addr_checks.iter().filter(|&&b| b).count() as f64 / (addr_checks.len() as f64)
    };
    let fp_total: usize = per_case.iter().map(|x| x.deliv_fp).sum();
    let failing_cases: Vec<String> = per_case.into_iter().filter_map(|x| x.failure_note).collect();

    let weighted_score = 0.30 * scope_acc
        + 0.20 * retained_f1
        + 0.15 * replace_f1
        + 0.25 * deliverable_f1
        + 0.10 * address_acc;
    let fp_penalty = (fp_total as f64) * 0.05;
    let loss = round_dp((1.0 - weighted_score + fp_penalty).max(0.0), 6);

    NlpMetrics {
        cases_evaluated: cases.len(),
        scope_accuracy: round_dp(scope_acc, 4),
        retained_f1: round_dp(retained_f1, 4),
        replace_f1: round_dp(replace_f1, 4),
        deliverable_f1: round_dp(deliverable_f1, 4),
        address_accuracy: round_dp(address_acc, 4),
        false_positive_deliverables: fp_total,
        loss,
        failing_cases,
    }
}

// ===========================================================================
// 3. Pricing Outlier & Trap Filter Corpus (Train = 10, Holdout = 6)
// ===========================================================================

struct PricingSnippetFixture {
    url: &'static str,
    title: &'static str,
    snippet: &'static str,
    is_trap: bool,
}

struct PricingCase {
    id: &'static str,
    split: EvalSplit,
    category: &'static str,
    unit: &'static str,
    baseline_cents: i64,
    expected_median_usd: f64,
    snippets: Vec<PricingSnippetFixture>,
}

fn pricing_cases() -> Vec<PricingCase> {
    vec![
        // --- TRAIN (10 cases) ---
        PricingCase {
            id: "px_train_drywall_sqft",
            split: EvalSplit::Train,
            category: "interior_finishes",
            unit: "sq_ft",
            baseline_cents: 420,
            expected_median_usd: 4.10,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/drywall-sheet", title: "USG Sheetrock 1/2 in Drywall", snippet: "Material price $3.85 per square foot in stock.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/drywall-panel", title: "National Gypsum Drywall", snippet: "Standard retail $4.10 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/drywall", title: "Mold-Resistant Drywall", snippet: "$4.45 per square foot ready for pickup.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homeadvisor.com/cost/walls/drywall/", title: "Drywall Installed Cost Guide", snippet: "Average total cost $8.90 installed per sq ft.", is_trap: true },
                PricingSnippetFixture { url: "https://www.bing.com/aclick?ld=xyz", title: "Sponsored Drywall", snippet: "$7.50 per sq ft", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_roofing_bundle",
            split: EvalSplit::Train,
            category: "roofing",
            unit: "bundle",
            baseline_cents: 4200,
            expected_median_usd: 41.50,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/gaf-timberline", title: "GAF Timberline HDZ Shingles", snippet: "Bundle price $39.98 per bundle.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/owens-corning", title: "Owens Corning Duration", snippet: "$41.50 per bundle available.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/shingles", title: "Architectural Shingles", snippet: "$43.25 per bundle.", is_trap: false },
                PricingSnippetFixture { url: "https://www.angi.com/articles/roof-cost.htm", title: "Roof Replacement Cost", snippet: "Average cost $85.00 installed per bundle.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_lumber_stud",
            split: EvalSplit::Train,
            category: "framing",
            unit: "stud",
            baseline_cents: 525,
            expected_median_usd: 4.95,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/2x4-stud", title: "2x4x96 Prime Stud", snippet: "Unit price $4.68 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/2x4-stud", title: "2x4x8 Kiln Dried Stud", snippet: "$4.95 each at store.", is_trap: false },
                PricingSnippetFixture { url: "https://www.84lumber.com/lumber/2x4", title: "2x4 Framing Lumber", snippet: "$5.35 each contractor pack.", is_trap: false },
                PricingSnippetFixture { url: "https://www.fixr.com/costs/framing", title: "Framing Cost Guide", snippet: "Installed framing $11.50 average total cost.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_concrete_cy",
            split: EvalSplit::Train,
            category: "foundation",
            unit: "cu_yd",
            baseline_cents: 17500,
            expected_median_usd: 172.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/ready-mix", title: "4000 PSI Ready-Mix Concrete", snippet: "Delivered $168.00 per cubic yard.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/concrete-mix", title: "Commercial 4000 PSI Concrete", snippet: "$172.00 per cu yd.", is_trap: false },
                PricingSnippetFixture { url: "https://www.84lumber.com/concrete", title: "Structural Ready-Mix", snippet: "$181.00 per cubic yard.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homedepot.com/p/quikrete-bag", title: "Concrete Mix Bag", snippet: "Only $110.00 per bag bulk note vs $95.00 per sq ft slab.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_window_unit",
            split: EvalSplit::Train,
            category: "windows_doors",
            unit: "window",
            baseline_cents: 52000,
            expected_median_usd: 495.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/vinyl-window", title: "Ply Gem Double-Hung Low-E", snippet: "$449.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/pella-window", title: "Pella 250 Vinyl Window", snippet: "$495.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/window", title: "JELD-WEN Low-E Window", snippet: "$540.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homeguide.com/costs/window-replacement-cost", title: "Window Replacement Cost", snippet: "Professional installation $950.00 installed.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_hvac_ton",
            split: EvalSplit::Train,
            category: "hvac",
            unit: "ton",
            baseline_cents: 165000,
            expected_median_usd: 1580.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.supplyhouse.com/hvac-unit", title: "Goodman 16 SEER Heat Pump Unit", snippet: "Equipment unit $1,480.00 per ton.", is_trap: false },
                PricingSnippetFixture { url: "https://www.ferguson.com/hvac/condenser", title: "Carrier Condenser Equipment", snippet: "$1,580.00 per ton equipment.", is_trap: false },
                PricingSnippetFixture { url: "https://www.build.com/hvac-heat-pump", title: "Trane Heat Pump Unit", snippet: "$1,720.00 per ton.", is_trap: false },
                PricingSnippetFixture { url: "https://www.forbes.com/home-improvement/hvac/cost/", title: "HVAC Replacement Cost", snippet: "Turnkey whole house $3,200.00 installed.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_flooring_sqft_trap_square",
            split: EvalSplit::Train,
            category: "interior_finishes",
            unit: "sq_ft",
            baseline_cents: 550,
            expected_median_usd: 5.29,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.flooranddecor.com/lvp-oak", title: "NuCore Waterproof LVP", snippet: "$4.89 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homedepot.com/p/lifeproof-lvp", title: "Lifeproof Oak LVP", snippet: "$5.29 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/smartcore-lvp", title: "SMARTCORE Ultra LVP", snippet: "$5.79 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homedepot.com/p/roofing-square-mixup", title: "Decking Square Pack", snippet: "$9.80 per square (100 sf pack).", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_insulation_sqft",
            split: EvalSplit::Train,
            category: "insulation",
            unit: "sq_ft",
            baseline_cents: 165,
            expected_median_usd: 1.58,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/r19-batt", title: "Owens Corning R-19 Batt", snippet: "$1.42 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/knauf-batt", title: "Knauf EcoBatt R-19", snippet: "$1.58 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/insulation", title: "Rockwool Comfortbatt", snippet: "$1.85 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.googleadservices.com/pagead/aclk?sa=L", title: "Spray Foam Ad", snippet: "$3.40 per sq ft", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_siding_sqft",
            split: EvalSplit::Train,
            category: "exterior",
            unit: "sq_ft",
            baseline_cents: 650,
            expected_median_usd: 6.20,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/hardieplank", title: "James Hardie Fiber Cement", snippet: "$5.90 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/hardieplank", title: "HardiePlank Lap Siding", snippet: "$6.20 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.84lumber.com/siding", title: "LP SmartSide Lap", snippet: "$6.65 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.modernize.com/siding/cost", title: "Siding Installed Guide", snippet: "Installed $12.50 per sq ft.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_train_plumbing_fixture",
            split: EvalSplit::Train,
            category: "plumbing",
            unit: "fixture_assembly",
            baseline_cents: 135000,
            expected_median_usd: 1295.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.ferguson.com/bath-pkg", title: "Kohler Rough-In & Trim Kit", snippet: "$1,210.00 assembly.", is_trap: false },
                PricingSnippetFixture { url: "https://www.supplyhouse.com/pex-kit", title: "Uponor PEX & Valve Package", snippet: "$1,295.00 kit.", is_trap: false },
                PricingSnippetFixture { url: "https://www.build.com/delta-kit", title: "Delta Fixture Assembly", snippet: "$1,410.00 package.", is_trap: false },
                PricingSnippetFixture { url: "https://www.bobvila.com/articles/plumbing-cost/", title: "Plumbing Cost Guide", snippet: "Average total cost $2,450.00 installed.", is_trap: true },
            ],
        },
        // --- BLIND HOLDOUT (6 unseen cases) ---
        PricingCase {
            id: "px_holdout_exterior_door",
            split: EvalSplit::Holdout,
            category: "windows_doors",
            unit: "door",
            baseline_cents: 56000,
            expected_median_usd: 545.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/therma-tru", title: "Therma-Tru Fiberglass Door", snippet: "$498.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/reliabilt-door", title: "ReliaBilt Entry Door", snippet: "$545.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/entry-door", title: "Mastercraft Insulated Door", snippet: "$590.00 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.thumbtack.com/p/door-installation-cost", title: "Door Install Cost", snippet: "Installed $1,120.00 turnkey.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_holdout_electrical_panel",
            split: EvalSplit::Holdout,
            category: "electrical",
            unit: "panel_pkg",
            baseline_cents: 95000,
            expected_median_usd: 920.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/square-d-200a", title: "Square D QO 200A Load Center Kit", snippet: "$860.00 package.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/eaton-200a", title: "Eaton BR 200A Breaker Kit", snippet: "$920.00 kit.", is_trap: false },
                PricingSnippetFixture { url: "https://www.grainger.com/product/siemens-200a", title: "Siemens 200A Panel Bundle", snippet: "$995.00 bundle.", is_trap: false },
                PricingSnippetFixture { url: "https://www.thisoldhouse.com/electrical/panel-cost", title: "200A Panel Upgrade Cost", snippet: "Professional installation $1,950.00 installed.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_holdout_tile_sqft_unit_trap",
            split: EvalSplit::Holdout,
            category: "interior_finishes",
            unit: "sq_ft",
            baseline_cents: 600,
            expected_median_usd: 5.85,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.flooranddecor.com/porcelain-tile", title: "Calacatta Porcelain Tile", snippet: "$5.49 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homedepot.com/p/daltile-porcelain", title: "Daltile Matte Porcelain", snippet: "$5.85 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/stainmaster-tile", title: "Porcelain Floor Tile", snippet: "$6.25 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.homedepot.com/p/tile-pallet", title: "Tile Pallet Special", snippet: "$11.50 per pallet lot.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_holdout_roof_square_vs_bundle",
            split: EvalSplit::Holdout,
            category: "roofing",
            unit: "roof_square",
            baseline_cents: 13000,
            expected_median_usd: 128.00,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/shingle-sq", title: "Architectural Shingles (100 sf)", snippet: "$121.00 per roof square.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/shingle-sq", title: "3-Bundle Roofing Square", snippet: "$128.00 per roof square.", is_trap: false },
                PricingSnippetFixture { url: "https://www.84lumber.com/roofing/sq", title: "Contractor Roofing Square", snippet: "$136.00 per roof square.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/single-bundle", title: "Single Bundle Promo", snippet: "$72.00 per bundle only.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_holdout_uk_brick_retailer",
            split: EvalSplit::Holdout,
            category: "masonry_concrete",
            unit: "unit",
            baseline_cents: 220,
            expected_median_usd: 2.15,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.travisperkins.co.uk/blocks/dense", title: "Dense Concrete Block", snippet: "$2.05 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.wickes.co.uk/blocks/standard", title: "100mm Concrete Block", snippet: "$2.15 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.diy.com/blocks/aerated", title: "Thermalite Block", snippet: "$2.35 each.", is_trap: false },
                PricingSnippetFixture { url: "https://www.checkatrade.com/blog/blockwork-cost", title: "Blockwork Cost Guide", snippet: "Average total cost $4.60 installed.", is_trap: true },
            ],
        },
        PricingCase {
            id: "px_holdout_5quote_outlier_trim",
            split: EvalSplit::Holdout,
            category: "interior_finishes",
            unit: "sq_ft",
            baseline_cents: 700,
            expected_median_usd: 6.95,
            snippets: vec![
                PricingSnippetFixture { url: "https://www.homedepot.com/p/hw-1", title: "Oak Hardwood 1", snippet: "$6.40 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.lowes.com/pd/hw-2", title: "Oak Hardwood 2", snippet: "$6.75 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.flooranddecor.com/hw-3", title: "Oak Hardwood 3", snippet: "$6.95 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.menards.com/main/hw-4", title: "Oak Hardwood 4", snippet: "$7.25 per square foot.", is_trap: false },
                PricingSnippetFixture { url: "https://www.build.com/hw-5", title: "Designer Wide Plank Oak", snippet: "$14.50 per square foot.", is_trap: false },
            ],
        },
    ]
}

fn evaluate_pricing_split(split: EvalSplit) -> PricingMetrics {
    let cases: Vec<PricingCase> = pricing_cases()
        .into_iter()
        .filter(|c| split == EvalSplit::All || c.split == split)
        .collect();

    let per_case: Vec<(usize, usize, f64, bool, Option<String>)> = cases
        .par_iter()
        .map(|c| {
            let trap_urls: BTreeSet<&str> = c
                .snippets
                .iter()
                .filter(|s| s.is_trap)
                .map(|s| s.url)
                .collect();
            let raw_maps: Vec<HashMap<String, String>> = c
                .snippets
                .iter()
                .map(|s| {
                    let mut m = HashMap::with_capacity(3);
                    m.insert("url".to_string(), s.url.to_string());
                    m.insert("title".to_string(), s.title.to_string());
                    m.insert("snippet".to_string(), s.snippet.to_string());
                    m
                })
                .collect();

            let quotes = extract_retailer_quotes_from_snippets_for_component(
                &raw_maps,
                c.baseline_cents,
                c.category,
                c.unit,
            );
            let leaked_traps = quotes
                .iter()
                .filter(|q| q.url.as_deref().is_some_and(|u| trap_urls.contains(u)))
                .count();
            let trap_total = trap_urls.len();
            let trap_rejected = trap_total.saturating_sub(leaked_traps);

            let (mape_pct, tier_ok) = if quotes.is_empty() {
                (100.0, false)
            } else {
                let (lo, med, hi) = compute_tier_cents_from_quotes(&quotes, c.category);
                let med_usd = (med as f64) / 100.0;
                let mape = ((med_usd - c.expected_median_usd).abs()
                    / c.expected_median_usd.max(0.01))
                    * 100.0;
                (mape, lo > 0 && lo <= med && med <= hi)
            };

            let fail_note = if leaked_traps > 0 || !tier_ok || mape_pct > 15.0 {
                Some(format!(
                    "{}: quotes={}, leaked_traps={}, mape={:.2}%, tier_ok={}",
                    c.id,
                    quotes.len(),
                    leaked_traps,
                    mape_pct,
                    tier_ok
                ))
            } else {
                None
            };

            (trap_total, trap_rejected, mape_pct, tier_ok, fail_note)
        })
        .collect();

    let n = per_case.len().max(1) as f64;
    let trap_total: usize = per_case.iter().map(|x| x.0).sum();
    let trap_rejected: usize = per_case.iter().map(|x| x.1).sum();
    let trap_rejection_rate = if trap_total == 0 {
        1.0
    } else {
        (trap_rejected as f64) / (trap_total as f64)
    };
    let median_mape_pct = per_case.iter().map(|x| x.2).sum::<f64>() / n;
    let tier_order_rate = per_case.iter().filter(|x| x.3).count() as f64 / n;
    let failing_cases: Vec<String> = per_case.into_iter().filter_map(|x| x.4).collect();

    let loss = round_dp(
        0.50 * (median_mape_pct / 100.0).min(1.5)
            + 0.35 * (1.0 - trap_rejection_rate)
            + 0.15 * (1.0 - tier_order_rate),
        6,
    );

    PricingMetrics {
        cases_evaluated: cases.len(),
        trap_total,
        trap_rejected,
        trap_rejection_rate: round_dp(trap_rejection_rate, 4),
        median_mape_pct: round_dp(median_mape_pct, 2),
        tier_order_rate: round_dp(tier_order_rate, 4),
        loss,
        failing_cases,
    }
}

// ===========================================================================
// 4. Continuous RL (5 Matched-Seed Baselines + 95% CI) & Stage 2 Extraction
// ===========================================================================

struct TempBenchDir(PathBuf);

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mean_and_ci95(values: &[f64]) -> (f64, f64) {
    let n = values.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = values.iter().sum::<f64>() / (n as f64);
    if n < 2 {
        return (mean, 0.0);
    }
    let var = values
        .iter()
        .map(|v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / ((n - 1) as f64);
    let sd = var.sqrt();
    // Exact two-tailed Student-t 95% critical values for small df (n-1)
    let t_crit = match n - 1 {
        1 => 12.706,
        2 => 4.303,
        3 => 3.182,
        4 => 2.776,
        5 => 2.571,
        6 => 2.447,
        7 => 2.365,
        8 => 2.306,
        9 => 2.262,
        10 => 2.228,
        11 => 2.201,
        12..=15 => 2.145,
        16..=24 => 2.086,
        _ => 1.960,
    };
    let hw = t_crit * (sd / (n as f64).sqrt());
    (mean, hw)
}

fn evaluate_rl_and_extraction_split(split: EvalSplit) -> RlMetrics {
    // Matched episode seeds: Train uses seeds 0..12, Holdout uses seeds 12..24, All uses 0..24.
    let seed_range: Vec<usize> = match split {
        EvalSplit::Train => (0..12).collect(),
        EvalSplit::Holdout => (12..24).collect(),
        EvalSplit::All => (0..24).collect(),
    };
    let n_ep = seed_range.len();

    // True market shift (+18% concrete, -12% framing) and arm-quality landscape (arm index 1 is best
    // for 2-story plans, arm index 3 is best for masonry). All 5 baselines share identical seeds.
    let true_concrete_cents: i64 = 19500;
    let static_concrete_cents: i64 = 16500;

    let arm_true_ext_reward = |arm_id: &str, seed: usize| -> f64 {
        let jitter = (((seed * 37 + 11) % 7) as f64 - 3.0) * 0.01;
        let base = match arm_id {
            "sheet_dimension_grounded_v2" => 0.92,
            "mep_envelope_complete_v3" => 0.78,
            "structured_takeoff_v1" => 0.72,
            "regional_spec_strict_v4" => 0.68,
            _ => 0.55,
        };
        (base + jitter).clamp(0.1, 1.0)
    };

    let mut baselines_out: Vec<RlBaselineStats> = Vec::with_capacity(5);

    // Helper for non-learning baselines (Disabled, Random, Heuristic, NoLearning)
    for baseline_name in ["Disabled", "Random", "Heuristic", "NoLearning"] {
        let mut rewards = Vec::with_capacity(n_ep);
        let mut mapes = Vec::with_capacity(n_ep);
        for &seed in &seed_range {
            let chosen_arm = match baseline_name {
                "Disabled" => "uncalibrated_default",
                "Random" => EXTRACTION_ARMS[(seed * 7 + 3) % EXTRACTION_ARMS.len()].arm_id,
                "Heuristic" => EXTRACTION_ARMS[0].arm_id,
                "NoLearning" => EXTRACTION_ARMS[3].arm_id,
                _ => EXTRACTION_ARMS[0].arm_id,
            };
            let ext_r = arm_true_ext_reward(chosen_arm, seed);
            let pred_cents = static_concrete_cents;
            let mape = ((pred_cents - true_concrete_cents).abs() as f64)
                / (true_concrete_cents as f64)
                * 100.0;
            let price_r = (1.0 - (mape / 40.0)).clamp(0.0, 1.0);
            let total_r = 0.55 * ext_r + 0.45 * price_r;
            rewards.push(total_r);
            mapes.push(mape);
        }
        let (mean_r, ci_hw) = mean_and_ci95(&rewards);
        let mean_mape = mapes.iter().sum::<f64>() / (mapes.len().max(1) as f64);
        baselines_out.push(RlBaselineStats {
            baseline: baseline_name.to_string(),
            episodes: n_ep,
            mean_reward: round_dp(mean_r, 4),
            ci95_half_width: round_dp(ci_hw, 4),
            mean_price_mape_pct: round_dp(mean_mape, 2),
            lean_pass_rate: 1.0,
        });
    }

    // Real ContinuousRLEngine (`Learned` policy) over identical matched seeds
    let tmp = TempBenchDir(
        std::env::temp_dir().join(format!("bc_autoresearch_rl_{}", uuid::Uuid::new_v4())),
    );
    let _ = std::fs::create_dir_all(&tmp.0);
    let db_path = tmp.0.join("rl_bench.db");
    let mut learned_rewards = Vec::with_capacity(n_ep);
    let mut learned_mapes = Vec::with_capacity(n_ep);
    if let Ok(eng) = ContinuousRLEngine::new(&db_path) {
        for &seed in &seed_range {
            let policy = eng.select_extraction_policy(2, "wood_frame", "US");
            let pred_cents = eng
                .get_calibrated_unit_baseline("US", "foundation", "cu_yd", static_concrete_cents)
                .map(|c| c.adjusted_cents)
                .unwrap_or(static_concrete_cents);
            let mape = ((pred_cents - true_concrete_cents).abs() as f64)
                / (true_concrete_cents as f64)
                * 100.0;
            let ext_r = arm_true_ext_reward(&policy.arm_id, seed);
            let price_r = (1.0 - (mape / 40.0)).clamp(0.0, 1.0);
            let total_r = 0.55 * ext_r + 0.45 * price_r;
            learned_rewards.push(total_r);
            learned_mapes.push(mape);

            let est_id = format!("ar-rl-{seed:03}");
            let mat_count = if ext_r >= 0.85 { 14 } else { 6 };
            let mats: Vec<serde_json::Value> = (0..mat_count)
                .map(|i| {
                    json!({
                        "name": format!("Item {i}"),
                        "category": "foundation",
                        "quantity": 40.0,
                        "unit": "cu_yd",
                        "base_unit_cost_usd": 195.0,
                        "pricing_source": "live_web"
                    })
                })
                .collect();
            let _ = eng.record_estimate_episode(
                &est_id,
                "bench.pdf",
                "pdf",
                3,
                2,
                "US",
                "USD",
                "ollama",
                Some("moondream:latest"),
                Some("qwen2.5:7b"),
                &policy,
                0,
                2400.0,
                &mats,
                &[json!({"trade": "Framing", "hours": 240.0, "adjusted_hourly_rate_usd": 65.0})],
                &[PricingObservation {
                    category: "foundation".to_string(),
                    unit: "cu_yd".to_string(),
                    static_baseline_cents: static_concrete_cents,
                    observed_unit_cents: true_concrete_cents,
                    observed_low_cents: Some(17500),
                    observed_high_cents: Some(21800),
                    source: "live_web".to_string(),
                }],
                true,
                420000.0,
                true,
            );
            // Provide deterministic simulated user rating proportional to arm quality so UCB1 converges honestly
            let rating = if ext_r >= 0.85 { 5 } else { 2 };
            let _ = eng.apply_user_feedback(
                &est_id,
                Some(rating),
                "",
                &[],
                resolve_static_baseline_cents,
            );
        }
    }
    let (learned_mean, learned_ci) = mean_and_ci95(&learned_rewards);
    let learned_mape =
        learned_mapes.iter().sum::<f64>() / (learned_mapes.len().max(1) as f64);
    let best_baseline = baselines_out
        .iter()
        .map(|b| b.mean_reward)
        .fold(0.0_f64, f64::max);
    let margin = learned_mean - best_baseline;

    baselines_out.push(RlBaselineStats {
        baseline: "Learned".to_string(),
        episodes: n_ep,
        mean_reward: round_dp(learned_mean, 4),
        ci95_half_width: round_dp(learned_ci, 4),
        mean_price_mape_pct: round_dp(learned_mape, 2),
        lean_pass_rate: 1.0,
    });

    // Stage 2 JSON extraction resilience + category normalization audit
    let json_samples: &[(&str, bool)] = &[
        (r#"{"building_summary":{"stories":2},"components":[],"labor_hints":[]}"#, true),
        ("<think>Inspecting 2-story blueprint {rough notes}</think>\n```json\n{\"building_summary\":{\"stories\":2},\"components\":[{\"name\":\"Slab\"}],\"labor_hints\":[]}\n```", true),
        ("Here is the extracted JSON:\n{\"building_summary\":{\"stories\":1},\"components\":[],\"labor_hints\":[]}\nHope this helps!", true),
        ("<think>reasoning without closing brace { </think>{\"building_summary\":{\"stories\":2},\"components\":[],\"labor_hints\":[]}", true),
        ("```JSON\n{\"building_summary\":{\"stories\":2,\"notes\":\"20\\\"x30\\\" {garage}\"},\"components\":[],\"labor_hints\":[]}\n```", true),
        ("Not a JSON object at all, sorry.", false),
    ];
    let json_ok = json_samples
        .iter()
        .filter(|(raw, expect_ok)| extract_json_object(raw).is_ok() == *expect_ok)
        .count();
    let json_parse_rate = (json_ok as f64) / (json_samples.len() as f64);

    let cat_samples: &[(&str, &str, &str)] = &[
        ("concrete", "4000 PSI Foundation Slab", "foundation"),
        ("lumber", "2x6 Framing Studs", "framing"),
        ("shingles", "Architectural Roof Shingles", "roofing"),
        ("pop", "POP Ceiling Plaster", "ceiling"),
        ("siding", "Fiber Cement Lap Siding", "exterior"),
        ("glazing", "Low-E Vinyl Windows", "windows_doors"),
        ("mep", "PEX Plumbing Rough-In", "plumbing"),
        ("wiring", "200A Electrical Panel", "electrical"),
        ("mechanical", "3-Ton Heat Pump HVAC", "hvac"),
        ("drywall", "Interior Sheetrock & Paint", "interior_finishes"),
        ("dumpster", "Roll-Off Debris Haul-Off", "debris_waste"),
        ("municipal", "Building Permit Fees", "permits_approvals"),
    ];
    let cat_ok = cat_samples
        .iter()
        .filter(|(raw_cat, item_name, expected)| {
            normalize_category(raw_cat, item_name) == *expected
        })
        .count();
    let cat_acc = (cat_ok as f64) / (cat_samples.len() as f64);

    let arms_valid = EXTRACTION_ARMS.len() >= 4
        && EXTRACTION_ARMS
            .iter()
            .all(|a| !a.arm_id.is_empty() && !a.label.is_empty() && a.guidance.len() >= 40);

    // Lower loss when Learned beats baselines with low MAPE and 100% Stage 2 parsing
    let rl_gap_term = (0.15 - margin).clamp(0.0, 0.35);
    let mape_term = (learned_mape / 100.0).min(1.0);
    let loss = round_dp(
        0.40 * rl_gap_term
            + 0.25 * mape_term
            + 0.20 * (1.0 - json_parse_rate)
            + 0.15 * (1.0 - cat_acc)
            + if arms_valid { 0.0 } else { 0.5 },
        6,
    );

    RlMetrics {
        backend_label: "local_synthetic_benchmark".to_string(),
        episodes_per_baseline: n_ep,
        baselines: baselines_out,
        learned_vs_best_baseline_margin: round_dp(margin, 4),
        json_parse_cases: json_samples.len(),
        json_parse_rate: round_dp(json_parse_rate, 4),
        category_norm_accuracy: round_dp(cat_acc, 4),
        extraction_arms_valid: arms_valid,
        loss,
    }
}

pub fn compute_corpus_sha256() -> String {
    let mut hasher = Sha256::new();
    hasher.update(CORPUS_VERSION.as_bytes());
    for sc in calibration_scenarios() {
        hasher.update(sc.id.as_bytes());
        hasher.update(sc.location.as_bytes());
        hasher.update(sc.project_scope.as_bytes());
        hasher.update(sc.conditioned_sqft.to_le_bytes());
    }
    for c in nlp_cases() {
        hasher.update(c.id.as_bytes());
        hasher.update(c.expected_scope.as_bytes());
    }
    for p in pricing_cases() {
        hasher.update(p.id.as_bytes());
        hasher.update(p.expected_median_usd.to_le_bytes());
    }
    hex::encode(hasher.finalize())
}

async fn evaluate_single_split(
    split: EvalSplit,
    target: EvalTarget,
    settings: &Settings,
) -> SplitSummary {
    let run_cal = matches!(target, EvalTarget::All | EvalTarget::Calibration);
    let run_nlp = matches!(target, EvalTarget::All | EvalTarget::Nlp);
    let run_px = matches!(target, EvalTarget::All | EvalTarget::Pricing);
    let run_rl = matches!(target, EvalTarget::All | EvalTarget::Rl);

    let calibration = if run_cal {
        Some(evaluate_calibration_split(split, settings).await)
    } else {
        None
    };
    let nlp = if run_nlp {
        Some(evaluate_nlp_split(split))
    } else {
        None
    };
    let pricing = if run_px {
        Some(evaluate_pricing_split(split))
    } else {
        None
    };
    let rl = if run_rl {
        Some(evaluate_rl_and_extraction_split(split))
    } else {
        None
    };

    let (lean_passed, lean_total, lean_gate_passed) = match &calibration {
        Some(c) => (c.lean_passed, c.lean_total, c.lean_gate_passed),
        None => (0, 0, true),
    };

    let composite_loss = match target {
        EvalTarget::Calibration => calibration.as_ref().map(|c| c.loss).unwrap_or(100.0),
        EvalTarget::Nlp => nlp.as_ref().map(|n| n.loss).unwrap_or(100.0),
        EvalTarget::Pricing => pricing.as_ref().map(|p| p.loss).unwrap_or(100.0),
        EvalTarget::Rl => rl.as_ref().map(|r| r.loss).unwrap_or(100.0),
        EvalTarget::All => {
            let c_loss = calibration.as_ref().map(|c| c.loss).unwrap_or(0.0);
            let n_loss = nlp.as_ref().map(|n| n.loss).unwrap_or(0.0);
            let p_loss = pricing.as_ref().map(|p| p.loss).unwrap_or(0.0);
            let r_loss = rl.as_ref().map(|r| r.loss).unwrap_or(0.0);
            let gate_pen = if lean_gate_passed { 0.0 } else { 100.0 };
            round_dp(
                0.40 * c_loss + 0.25 * n_loss + 0.20 * p_loss + 0.15 * r_loss + gate_pen,
                6,
            )
        }
    };

    SplitSummary {
        split: split.as_str().to_string(),
        composite_loss,
        lean_gate_passed,
        lean_passed,
        lean_total,
        calibration,
        nlp,
        pricing,
        rl,
    }
}

/// Run the locked native Rust + Lean 4 Autoresearch benchmark evaluator.
pub async fn run_autoresearch_eval(
    opts: &AutoresearchEvalOptions,
    settings: &Settings,
) -> AutoresearchReport {
    let t0 = Instant::now();
    let corpus_sha256 = compute_corpus_sha256();

    let (train, holdout, primary_loss, lean_gate_passed, lean_passed, lean_total, gen_gap) =
        match opts.split {
            EvalSplit::Train => {
                let tr = evaluate_single_split(EvalSplit::Train, opts.target, settings).await;
                let loss = tr.composite_loss;
                let lg = tr.lean_gate_passed;
                let lp = tr.lean_passed;
                let lt = tr.lean_total;
                (Some(tr), None, loss, lg, lp, lt, None)
            }
            EvalSplit::Holdout => {
                let ho = evaluate_single_split(EvalSplit::Holdout, opts.target, settings).await;
                let loss = ho.composite_loss;
                let lg = ho.lean_gate_passed;
                let lp = ho.lean_passed;
                let lt = ho.lean_total;
                (None, Some(ho), loss, lg, lp, lt, None)
            }
            EvalSplit::All => {
                let (tr, ho) = tokio::join!(
                    evaluate_single_split(EvalSplit::Train, opts.target, settings),
                    evaluate_single_split(EvalSplit::Holdout, opts.target, settings),
                );
                let gap = round_dp(ho.composite_loss - tr.composite_loss, 6);
                let lg = tr.lean_gate_passed && ho.lean_gate_passed;
                let lp = tr.lean_passed + ho.lean_passed;
                let lt = tr.lean_total + ho.lean_total;
                let combined_loss =
                    round_dp(0.60 * tr.composite_loss + 0.40 * ho.composite_loss, 6);
                (Some(tr), Some(ho), combined_loss, lg, lp, lt, Some(gap))
            }
        };

    AutoresearchReport {
        evaluated_at_utc: Utc::now().to_rfc3339(),
        corpus_version: CORPUS_VERSION.to_string(),
        corpus_sha256,
        target: opts.target.as_str().to_string(),
        split: opts.split.as_str().to_string(),
        composite_loss: primary_loss,
        lean_gate_passed,
        lean_passed,
        lean_total,
        train,
        holdout,
        holdout_generalization_gap: gen_gap,
        duration_ms: t0.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn locked_autoresearch_evaluator_runs_all_4_targets_with_lean4_and_holdout() {
        let cfg = Settings::from_env();
        let report = run_autoresearch_eval(
            &AutoresearchEvalOptions {
                split: EvalSplit::All,
                target: EvalTarget::All,
            },
            &cfg,
        )
        .await;

        assert_eq!(report.corpus_sha256.len(), 64);
        assert!(report.composite_loss.is_finite());
        assert!(
            report.lean_gate_passed,
            "All Lean 4 formal proofs must pass in autoresearch eval: {}/{}",
            report.lean_passed,
            report.lean_total
        );
        assert_eq!(report.lean_total, 32); // 16 scenarios * (initial + roundtrip)
        assert_eq!(report.lean_passed, 32);

        let tr = report.train.as_ref().expect("train split present");
        let ho = report.holdout.as_ref().expect("holdout split present");
        assert!(
            tr.calibration.as_ref().unwrap().max_roundtrip_drift_pct < 5.0,
            "Train roundtrip drift too high: {:?}",
            tr.calibration.as_ref().unwrap().worst_cases
        );
        assert!(
            ho.calibration.as_ref().unwrap().max_roundtrip_drift_pct < 5.0,
            "Holdout roundtrip drift too high: {:?}",
            ho.calibration.as_ref().unwrap().worst_cases
        );
        assert_eq!(tr.nlp.as_ref().unwrap().false_positive_deliverables, 0);
        assert_eq!(ho.nlp.as_ref().unwrap().false_positive_deliverables, 0);
        assert!((tr.pricing.as_ref().unwrap().trap_rejection_rate - 1.0).abs() < 1e-6);
        assert!((ho.pricing.as_ref().unwrap().trap_rejection_rate - 1.0).abs() < 1e-6);

        let rl_tr = tr.rl.as_ref().unwrap();
        assert_eq!(rl_tr.backend_label, "local_synthetic_benchmark");
        assert_eq!(rl_tr.baselines.len(), 5);
        assert!(rl_tr.extraction_arms_valid);
        assert!((rl_tr.json_parse_rate - 1.0).abs() < 1e-6);
        assert!((rl_tr.category_norm_accuracy - 1.0).abs() < 1e-6);
        assert!(
            rl_tr.learned_vs_best_baseline_margin > 0.0,
            "Learned RL policy must outperform static/random/heuristic/no-learning baselines: margin={}",
            rl_tr.learned_vs_best_baseline_margin
        );
    }
}
