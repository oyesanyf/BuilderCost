//! Interactive Estimate Change Chatbox engine.
//! Supports deterministic instant natural-language command parsing (<5ms) PLUS real
//! configured AI provider (local Ollama by default, or optional Gemini/OpenAI/Anthropic)
//! structured JSON patch planning grounded in BOTH the architectural plan AND Scope of Work.
//!
//! Capabilities:
//! - Direct cost updates (unit prices, exact line totals, labor hourly rates, labor hours,
//!   item/category/material/labor/estimate-wide `%` changes, target grand total scaling,
//!   overhead %, regional multipliers, currency, location, active tier).
//! - Removing / deleting / excluding single or multiple materials, labor trades, or categories.
//! - Editing every field (name, category, spec, unit, quantity, area, footprint, stories,
//!   building type, rooms, project scope, individual existing structures, Scope of Work).
//! - Adding new items, lump-sum allowances, new labor trades, AND complete room/feature
//!   packages (bathroom, deck, patio, garage, sunroom, solar, EV charger, fence, pool, etc.).
//! - Every applied change flows through exact integer-cent 3-tier estimation and Lean 4 formal proof.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai_providers::{
    default_paid_model, extract_json_object, normalize_category, redact_secret,
};
use crate::build_spec::{
    apply_project_scope_to_priced_lines, apply_scope_of_work_special_items, resolve_build_spec,
};
use crate::config::Settings;
use crate::diagram_loader::analyze_plan_and_scope_of_work;
use crate::estimator::{
    PricedLabor, PricedMaterial, TieredEstimatesMap, build_tiered_estimates, round_dp,
    solve_base_cents_for_adjusted,
};
use crate::geocoder::{geocode_location, list_supported_currencies};
use crate::ollama_provisioner::{detect_host_hardware_async, inspect_ollama};
use crate::pricing_engine::{baseline_for_trade, resolve_static_baseline_cents};
use crate::schemas::{
    BuildSpecOptions, BuildingSummary, DEFAULT_RENOVATION_EXISTING_STRUCTURES,
    EXISTING_STRUCTURE_KEYS, EstimateTiers, ExtractedComponentSpec, ExtractedLaborHint,
    LocationResponse, PermitSpecsDetected, PricingSource, RENOVATION_OFFSET_CONTINGENCY_BPS,
    RoomCodeItem, ScopeOfWorkAnalysis, TierKey, existing_structure_label,
    normalize_existing_structures,
};

#[derive(Debug, Clone, Default)]
pub struct ChatPlanContext {
    pub scope_of_work: String,
    pub plan_notes: String,
    pub room_schedule: Vec<RoomCodeItem>,
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    pub permit_specs: Option<PermitSpecsDetected>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ChatPatchOp {
    SetProjectScope {
        scope: String,
        #[serde(default)]
        existing_structures: Option<Vec<String>>,
    },
    ToggleExistingStructure {
        structure_key: String,
        in_place: bool,
    },
    UpdateScopeOfWork {
        scope_of_work: String,
        #[serde(default = "default_true_bool")]
        apply_detected_scope: bool,
    },
    SetOverheadPct {
        overhead_pct: f64,
    },
    SetCurrency {
        currency_code: String,
    },
    SetLocation {
        location_query: String,
    },
    SetMultipliers {
        #[serde(default)]
        material_multiplier: Option<f64>,
        #[serde(default)]
        labor_multiplier: Option<f64>,
    },
    SetActiveTier {
        tier: TierKey,
    },
    ScaleAllMaterialsPct {
        delta_pct: f64,
    },
    ScaleAllLaborPct {
        delta_pct: f64,
    },
    ScaleEstimatePct {
        delta_pct: f64,
    },
    SetTargetGrandTotal {
        target_grand_total_usd: f64,
    },
    SetBuildingArea {
        #[serde(default)]
        conditioned_sqft: Option<f64>,
        #[serde(default)]
        footprint_sqft: Option<f64>,
        #[serde(default)]
        stories: Option<i64>,
    },
    SetBuildingInfo {
        #[serde(default)]
        building_type: Option<String>,
        #[serde(default)]
        dimensions_ft: Option<String>,
        #[serde(default)]
        add_rooms: Vec<String>,
        #[serde(default)]
        remove_rooms: Vec<String>,
    },
    AddMaterial {
        name: String,
        #[serde(default)]
        category: String,
        #[serde(default)]
        specification: String,
        quantity: f64,
        #[serde(default)]
        unit: String,
        #[serde(default)]
        unit_cost_usd: Option<f64>,
        #[serde(default)]
        total_cost_usd: Option<f64>,
    },
    UpdateMaterial {
        target: String,
        #[serde(default)]
        new_name: Option<String>,
        #[serde(default)]
        new_category: Option<String>,
        #[serde(default)]
        new_specification: Option<String>,
        #[serde(default)]
        new_unit: Option<String>,
        #[serde(default)]
        quantity: Option<f64>,
        #[serde(default)]
        unit_cost_usd: Option<f64>,
        #[serde(default)]
        total_cost_usd: Option<f64>,
        #[serde(default)]
        delta_pct: Option<f64>,
    },
    RemoveMaterial {
        target: String,
    },
    AddLabor {
        trade: String,
        hours: f64,
        #[serde(default)]
        hourly_rate_usd: Option<f64>,
        #[serde(default)]
        total_cost_usd: Option<f64>,
    },
    UpdateLabor {
        target: String,
        #[serde(default)]
        new_trade: Option<String>,
        #[serde(default)]
        hours: Option<f64>,
        #[serde(default)]
        hourly_rate_usd: Option<f64>,
        #[serde(default)]
        total_cost_usd: Option<f64>,
        #[serde(default)]
        delta_pct: Option<f64>,
    },
    RemoveLabor {
        target: String,
    },
    AddRoomOrFeature {
        feature_name: String,
        #[serde(default)]
        sqft: Option<f64>,
        #[serde(default)]
        budget_usd: Option<f64>,
    },
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct ChatPlanResult {
    pub ops: Vec<ChatPatchOp>,
    pub engine_used: String,
    pub advisory_reply: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AppliedChatUpdate {
    pub tiers: TieredEstimatesMap,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub build_spec_applied: BuildSpecOptions,
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    pub active_tier: TierKey,
    pub overhead_bps: i64,
    pub changes_applied: Vec<String>,
    pub updated: bool,
}

/// Convert existing `EstimateTiers` lines back into `PricedMaterial` and `PricedLabor`
/// preserving low/medium/high unit spreads and developer overrides.
pub fn extract_priced_lines_from_tiers(
    tiers: &EstimateTiers,
) -> (Vec<PricedMaterial>, Vec<PricedLabor>) {
    let low_map: std::collections::HashMap<&str, &crate::schemas::MaterialLineItem> = tiers
        .low
        .materials
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();
    let high_map: std::collections::HashMap<&str, &crate::schemas::MaterialLineItem> = tiers
        .high
        .materials
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();

    let mats = tiers
        .medium
        .materials
        .iter()
        .map(|m| {
            let low_b = low_map
                .get(m.id.as_str())
                .map(|x| x.base_unit_cost_cents.max(1))
                .unwrap_or_else(|| m.base_unit_cost_cents.max(1));
            let med_b = m.base_unit_cost_cents.max(low_b);
            let high_b = high_map
                .get(m.id.as_str())
                .map(|x| x.base_unit_cost_cents.max(med_b))
                .unwrap_or(med_b);
            PricedMaterial {
                name: m.name.clone(),
                category: m.category.clone(),
                specification: m.specification.clone(),
                quantity: m.quantity.max(0.001),
                unit: m.unit.clone(),
                base_unit_cost_cents: med_b,
                pricing_source: m.pricing_source,
                source_name: m.source_name.clone(),
                source_url: m.source_url.clone(),
                fallback_reason: m.fallback_reason.clone(),
                low_unit_cost_cents: Some(low_b),
                high_unit_cost_cents: Some(high_b),
                retailer_quotes: m.retailer_quotes.clone(),
                search_model_used: None,
                static_baseline_cents: med_b,
            }
        })
        .collect();

    let labs = tiers
        .medium
        .labor
        .iter()
        .map(|l| PricedLabor {
            trade: l.trade.clone(),
            hours: l.hours.max(0.1),
            base_hourly_rate_cents: l.base_hourly_rate_cents.max(1),
            pricing_source: l.pricing_source,
            source_name: l.source_name.clone(),
            source_url: l.source_url.clone(),
            fallback_reason: l.fallback_reason.clone(),
        })
        .collect();

    (mats, labs)
}

/// Parse monetary values including `$18,000`, `250k`, `$1.2M`, `8.50`.
fn parse_money_amount(raw: &str) -> Option<f64> {
    let cleaned = raw
        .trim()
        .trim_start_matches('$')
        .replace(',', "")
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        return None;
    }
    if let Some(num) = cleaned.strip_suffix('k') {
        let v: f64 = num.trim().parse().ok()?;
        return (v.is_finite() && v > 0.0).then_some(v * 1_000.0);
    }
    if let Some(num) = cleaned.strip_suffix('m') {
        let v: f64 = num.trim().parse().ok()?;
        return (v.is_finite() && v > 0.0).then_some(v * 1_000_000.0);
    }
    let v: f64 = cleaned.parse().ok()?;
    (v.is_finite() && v > 0.0).then_some(v)
}

fn mentioned_existing_structures(text_low: &str) -> Vec<String> {
    let mut found = Vec::new();
    let checks: &[(&str, &[&str])] = &[
        ("foundation", &["foundation", "footing", "slab", "basement"]),
        (
            "structural_frame",
            &[
                "structural",
                "framing",
                "frame",
                "load-bearing",
                "walls in place",
                "shell",
                "columns",
                "beams",
                "blockwork",
            ],
        ),
        ("roof_structure", &["roof", "truss", "shingle"]),
        (
            "exterior_shell",
            &["exterior", "siding", "brick", "cladding", "facade", "envelope"],
        ),
        (
            "site_utilities",
            &[
                "sitework",
                "site work",
                "excavation",
                "grading",
                "utility tap",
                "utilities",
                "impact fee",
                "septic",
                "borehole",
            ],
        ),
        (
            "vertical_hardscape",
            &[
                "stairs",
                "staircase",
                "chimney",
                "driveway",
                "sidewalk",
                "hardscape",
                "porch",
                "retaining wall",
            ],
        ),
        ("windows_doors", &["window", "door", "openings"]),
        (
            "mep_roughin",
            &[
                "mep",
                "rough-in",
                "rough in",
                "existing plumbing",
                "existing electrical",
                "existing hvac",
            ],
        ),
    ];
    for &(key, kws) in checks {
        if kws.iter().any(|k| text_low.contains(k)) {
            found.push(key.to_string());
        }
    }
    found
}

fn starts_with_action_verb(s: &str) -> Option<&'static str> {
    let low = s.trim_start().to_ascii_lowercase();
    for verb in [
        "remove ",
        "delete ",
        "exclude ",
        "drop ",
        "skip ",
        "omit ",
        "add ",
        "include ",
        "set ",
        "change ",
        "update ",
        "rename ",
        "increase ",
        "raise ",
        "bump ",
        "reduce ",
        "decrease ",
        "lower ",
        "cut ",
        "discount ",
        "switch ",
        "convert ",
        "move ",
        "scale ",
        "target ",
        "cap ",
        "budget ",
        "make ",
        "keep ",
        "retain ",
        "replace ",
        "use ",
        "show ",
        "apply ",
    ] {
        if low.starts_with(verb) {
            return Some(verb.trim());
        }
    }
    None
}

fn is_carry_verb(v: &str) -> bool {
    matches!(
        v,
        "remove" | "delete" | "exclude" | "drop" | "skip" | "omit" | "add" | "include"
    )
}

/// Split compound messages into individual clauses while preserving leading list verbs
/// (e.g., `"remove foundation, framing, and roofing"` -> 3 separate `remove ...` clauses,
/// while keeping `"scope of work: ..."` intact).
fn split_clauses(message: &str) -> Vec<String> {
    let trimmed = message.trim();
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("scope of work:")
        || low.starts_with("update scope of work")
        || low.starts_with("set scope of work")
        || low.starts_with("sow:")
    {
        return vec![trimmed.to_string()];
    }

    // Protect commas inside numbers like $18,000 before splitting
    static NUM_COMMA_RE: OnceLock<Regex> = OnceLock::new();
    let num_re = NUM_COMMA_RE.get_or_init(|| Regex::new(r"(\d),(\d{3})").unwrap());
    let mut protected = trimmed.to_string();
    loop {
        let next = num_re.replace_all(&protected, "$1$2").into_owned();
        if next == protected {
            break;
        }
        protected = next;
    }

    // Protect city/state/country commas like "Miami, FL", "Austin, TX, USA", "London, UK"
    static LOC_STATE_COMMA_RE: OnceLock<Regex> = OnceLock::new();
    let loc_state_re = LOC_STATE_COMMA_RE.get_or_init(|| {
        Regex::new(r",\s*(AL|AK|AZ|AR|CA|CO|CT|DE|DC|FL|GA|HI|ID|IL|IN|IA|KS|KY|LA|ME|MD|MA|MI|MN|MS|MO|MT|NE|NV|NH|NJ|NM|NY|NC|ND|OH|OK|OR|PA|RI|SC|SD|TN|TX|UT|VT|VA|WA|WV|WI|WY|USA|US|UK|UAE|CA)\b")
            .unwrap()
    });
    static LOC_COUNTRY_COMMA_RE: OnceLock<Regex> = OnceLock::new();
    let loc_country_re = LOC_COUNTRY_COMMA_RE.get_or_init(|| {
        Regex::new(r"(?i),\s*(United\s+States|United\s+Kingdom|Canada|Nigeria|Australia|Germany|France|Kenya|Ghana|India)\b")
            .unwrap()
    });
    loop {
        let next = loc_state_re
            .replace_all(&protected, "__BC_COMMA__$1")
            .into_owned();
        let next2 = loc_country_re
            .replace_all(&next, "__BC_COMMA__$1")
            .into_owned();
        if next2 == protected {
            break;
        }
        protected = next2;
    }

    static SPLIT_RE: OnceLock<Regex> = OnceLock::new();
    let re = SPLIT_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:[\r\n;]+|,\s*(?:and\s+|then\s+)?|\s+and\s+(?:also\s+)?|\s+also\s+|\s+then\s+)")
            .expect("clause split regex")
    });

    let raw_parts: Vec<String> = re
        .split(&protected)
        .map(|s| {
            s.replace("__BC_COMMA__", ", ")
                .trim()
                .trim_matches('.')
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect();

    let mut out = Vec::with_capacity(raw_parts.len());
    let mut last_list_verb: Option<&'static str> = None;

    for part in raw_parts {
        if let Some(verb) = starts_with_action_verb(&part) {
            if is_carry_verb(verb) {
                last_list_verb = Some(verb);
            } else {
                last_list_verb = None;
            }
            out.push(part);
        } else if let Some(verb) = last_list_verb {
            let p_low = part.to_ascii_lowercase();
            // Do not carry verb onto standalone global directives like "major structures are in place"
            if p_low.contains("in place")
                || p_low.contains("renovat")
                || p_low.contains("new build")
                || p_low.contains("overhead")
                || p_low.contains("currency")
                || p_low.contains("tier")
            {
                last_list_verb = None;
                out.push(part);
            } else {
                out.push(format!("{verb} {part}"));
            }
        } else {
            out.push(part);
        }
    }
    out
}

fn detect_currency_code(clause: &str) -> Option<String> {
    let up = clause.to_ascii_uppercase();
    let supported: HashSet<String> = list_supported_currencies()
        .into_iter()
        .map(|c| c.code.to_ascii_uppercase())
        .collect();
    let aliases: &[(&str, &str)] = &[
        ("DOLLARS", "USD"),
        ("US DOLLAR", "USD"),
        ("POUNDS", "GBP"),
        ("BRITISH POUND", "GBP"),
        ("EUROS", "EUR"),
        ("EURO", "EUR"),
        ("NAIRA", "NGN"),
        ("CANADIAN", "CAD"),
        ("AUSTRALIAN", "AUD"),
        ("CEDI", "GHS"),
        ("SHILLING", "KES"),
        ("RAND", "ZAR"),
        ("RUPEE", "INR"),
        ("DIRHAM", "AED"),
        ("YEN", "JPY"),
    ];
    for &(alias, code) in aliases {
        if up.contains(alias) && supported.contains(code) {
            return Some(code.to_string());
        }
    }
    static CODE_RE: OnceLock<Regex> = OnceLock::new();
    let re = CODE_RE.get_or_init(|| Regex::new(r"\b([A-Z]{3})\b").unwrap());
    for cap in re.captures_iter(&up) {
        let code = &cap[1];
        if supported.contains(code) {
            return Some(code.to_string());
        }
    }
    None
}

fn parse_signed_pct(clause_low: &str) -> Option<f64> {
    static PCT_RE: OnceLock<Regex> = OnceLock::new();
    let re = PCT_RE.get_or_init(|| Regex::new(r"([+-]?\d+(?:\.\d+)?)\s*%").unwrap());
    let cap = re.captures(clause_low)?;
    let raw: f64 = cap[1].parse().ok()?;
    let is_reduce = clause_low.contains("reduc")
        || clause_low.contains("decreas")
        || clause_low.contains("lower")
        || clause_low.contains("cut")
        || clause_low.contains("discount")
        || clause_low.contains("drop")
        || clause_low.contains("save")
        || clause_low.contains("less");
    let val = if raw > 0.0 && is_reduce { -raw } else { raw };
    Some(val.clamp(-80.0, 200.0))
}

fn matches_room_or_feature_keyword(text_low: &str) -> Option<&'static str> {
    let features: &[(&str, &[&str])] = &[
        ("Bathroom Addition / Remodel", &["new bathroom", "master bathroom", "primary bathroom", "full bathroom", "half bath", "guest bathroom", "bathroom"]),
        ("Kitchen Remodel / Island", &["new kitchen", "kitchen remodel", "kitchen upgrade", "kitchen island", "outdoor kitchen"]),
        ("Bedroom Addition", &["new bedroom", "master bedroom", "guest bedroom", "bedroom"]),
        ("Wood / Composite Deck", &["composite deck", "wood deck", "trex deck", "deck"]),
        ("Covered Porch / Patio", &["screened porch", "covered porch", "front porch", "porch", "paver patio", "concrete patio", "patio", "pergola"]),
        ("Detached Garage / Carport", &["detached garage", "two-car garage", "2-car garage", "new garage", "garage", "carport"]),
        ("Sunroom / Four-Season Room", &["sunroom", "sun room", "four-season room", "conservatory"]),
        ("Finished Basement / Rec Room", &["finished basement", "finish basement", "rec room", "basement apartment"]),
        ("Home Office / Study", &["home office", "office room", "study room"]),
        ("Swimming Pool / Spa", &["swimming pool", "inground pool", "in-ground pool", "hot tub", "pool"]),
        ("Rooftop Solar PV System", &["solar panels", "solar panel", "solar array", "solar pv", "solar system"]),
        ("Level-2 EV Charger", &["ev charger", "tesla charger", "electric vehicle charger", "level 2 charger"]),
        ("Standby Backup Generator", &["standby generator", "backup generator", "whole-house generator", "generac"]),
        ("Perimeter Privacy Fence", &["privacy fence", "wood fence", "vinyl fence", "perimeter fence", "fence"]),
        ("Landscaping & Irrigation", &["landscaping", "lawn irrigation", "sprinkler irrigation", "sod and landscaping"]),
        ("Smart Home Automation", &["smart home", "home automation", "security system"]),
    ];
    for &(label, kws) in features {
        if kws.iter().any(|k| text_low.contains(k)) {
            return Some(label);
        }
    }
    None
}

fn parse_single_clause(
    clause: &str,
    current_spec: Option<&BuildSpecOptions>,
) -> Vec<ChatPatchOp> {
    let trimmed = clause.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let low = trimmed.to_ascii_lowercase();

    // 0. Explicit Scope of Work Update ("scope of work: ...", "update scope of work: ...")
    static SOW_RE: OnceLock<Regex> = OnceLock::new();
    let sow_re = SOW_RE.get_or_init(|| {
        Regex::new(r"(?is)^(?:(?:update|set|use|apply)\s+)?(?:scope\s+of\s+work|sow)\s*[:\-]\s*(.+)$")
            .unwrap()
    });
    if let Some(cap) = sow_re.captures(trimmed) {
        let sow_text = cap[1].trim().to_string();
        if !sow_text.is_empty() {
            return vec![ChatPatchOp::UpdateScopeOfWork {
                scope_of_work: sow_text,
                apply_detected_scope: true,
            }];
        }
    }

    // 1. Project Scope: Switch to New Build
    if low.contains("new build")
        || low.contains("new construction")
        || low.contains("ground up")
        || low.contains("ground-up")
        || low.contains("from scratch")
        || low.contains("disable renovation")
        || low.contains("turn off renovation")
    {
        return vec![ChatPatchOp::SetProjectScope {
            scope: "new_build".to_string(),
            existing_structures: Some(Vec::new()),
        }];
    }

    // 2. Project Scope: Renovation / Major Structures In Place / Keep Existing Structures
    let mentions_reno = low.contains("renovat")
        || low.contains("remodel")
        || low.contains("retrofit")
        || low.contains("major structures")
        || low.contains("structures are in place")
        || low.contains("structure is in place")
        || low.contains("already in place")
        || low.contains("already built")
        || ((low.contains("keep") || low.contains("retain")) && low.contains("existing"));

    if mentions_reno {
        let mentioned = mentioned_existing_structures(&low);
        let wants_replace_specific = low.contains("need a new ")
            || low.contains("replace the ")
            || low.contains("include new ");
        let existing = if low.contains("light remodel")
            || low.contains("light interior remodel")
            || low.contains("cosmetic remodel")
            || low.contains("cosmetic renovation")
        {
            EXISTING_STRUCTURE_KEYS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else if low.contains("structural gut") || low.contains("full gut") || low.contains("gut to studs") {
            vec![
                "foundation".to_string(),
                "structural_frame".to_string(),
                "site_utilities".to_string(),
            ]
        } else if low.contains("major structures")
            || low.contains("structures are in place")
            || (low.contains("already in place") && mentioned.is_empty())
            || mentioned.is_empty()
        {
            DEFAULT_RENOVATION_EXISTING_STRUCTURES
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else if wants_replace_specific {
            let mut base = current_spec
                .filter(|s| s.project_scope == "renovation")
                .map(|s| normalize_existing_structures("renovation", &s.existing_structures))
                .unwrap_or_else(|| {
                    DEFAULT_RENOVATION_EXISTING_STRUCTURES
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect()
                });
            base.retain(|k| !mentioned.contains(k));
            base
        } else if current_spec.is_some_and(|s| s.project_scope == "renovation")
            && (low.contains("also keep")
                || low.contains("keep existing")
                || low.contains("retain existing")
                || low.contains("already in place"))
        {
            let mut base = normalize_existing_structures(
                "renovation",
                &current_spec
                    .map(|s| s.existing_structures.clone())
                    .unwrap_or_default(),
            );
            for k in mentioned {
                if !base.contains(&k) {
                    base.push(k);
                }
            }
            base
        } else {
            mentioned
        };
        return vec![ChatPatchOp::SetProjectScope {
            scope: "renovation".to_string(),
            existing_structures: Some(existing),
        }];
    }

    // 2b. Toggle individual existing structures ("keep existing roof", "replace windows", "we need a new roof")
    if (low.starts_with("keep ") || low.starts_with("retain ")) && !low.contains("to ") {
        let mentioned = mentioned_existing_structures(&low);
        if !mentioned.is_empty() {
            return mentioned
                .into_iter()
                .map(|k| ChatPatchOp::ToggleExistingStructure {
                    structure_key: k,
                    in_place: true,
                })
                .collect();
        }
    }
    if current_spec.is_some_and(|s| s.project_scope == "renovation")
        && (low.contains("need a new ")
            || low.contains("need new ")
            || low.starts_with("replace ")
            || low.contains("include new ")
            || low.contains("add back "))
    {
        let mentioned = mentioned_existing_structures(&low);
        if !mentioned.is_empty() {
            return mentioned
                .into_iter()
                .map(|k| ChatPatchOp::ToggleExistingStructure {
                    structure_key: k,
                    in_place: false,
                })
                .collect();
        }
    }

    // 3. Target Grand Total / Overall Budget Cap ("target grand total $300k", "set total estimate to $250,000")
    static TARGET_TOTAL_RE: OnceLock<Regex> = OnceLock::new();
    let target_total_re = TARGET_TOTAL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:target|set|cap|make|scale|adjust)\s+(?:the\s+)?(?:grand\s+total|total\s+estimate|overall\s+(?:cost|budget|total)|entire\s+estimate|project\s+(?:budget|total))\s*(?:to|at|around|=)?\s*\$?\s*(\d+(?:\.\d+)?[km]?)\b",
        )
        .unwrap()
    });
    if let Some(cap) = target_total_re.captures(trimmed) {
        if let Some(target_usd) = parse_money_amount(&cap[1]) {
            if (500.0..=50_000_000.0).contains(&target_usd) {
                return vec![ChatPatchOp::SetTargetGrandTotal {
                    target_grand_total_usd: target_usd,
                }];
            }
        }
    }

    // 4. Overhead / Contingency %
    if low.contains("overhead")
        || low.contains("contingency")
        || low.contains("builder fee")
        || low.contains("margin")
    {
        static OH_RE: OnceLock<Regex> = OnceLock::new();
        let re = OH_RE.get_or_init(|| Regex::new(r"(\d+(?:\.\d+)?)\s*%?").unwrap());
        if let Some(cap) = re.captures(&low) {
            if let Ok(pct) = cap[1].parse::<f64>() {
                if (0.0..=50.0).contains(&pct) {
                    return vec![ChatPatchOp::SetOverheadPct { overhead_pct: pct }];
                }
            }
        }
    }

    // 5. Location Change ("change location to Miami, FL", "move project to London, UK")
    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let loc_re = LOC_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:change|set|update|move|relocate)\s+(?:the\s+)?(?:property\s+)?(?:location|city|address|project(?:\s+location)?)\s+to\s+(.+)$")
            .unwrap()
    });
    if let Some(cap) = loc_re.captures(trimmed) {
        let loc_q = cap[1].trim().to_string();
        if loc_q.len() >= 2 {
            return vec![ChatPatchOp::SetLocation {
                location_query: loc_q,
            }];
        }
    }

    // 6. Direct Regional Multipliers ("set material multiplier to 1.15", "set labor multiplier to 0.90")
    static MULT_RE: OnceLock<Regex> = OnceLock::new();
    let mult_re = MULT_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:set|change|update)\s+(?:the\s+)?(material|labor)\s+(?:cost\s+)?multiplier\s+(?:to\s+)?(\d+(?:\.\d+)?)$")
            .unwrap()
    });
    if let Some(cap) = mult_re.captures(trimmed) {
        if let Ok(m) = cap[2].parse::<f64>() {
            if (0.20..=4.0).contains(&m) {
                let kind = cap[1].to_ascii_lowercase();
                return vec![ChatPatchOp::SetMultipliers {
                    material_multiplier: (kind == "material").then_some(m),
                    labor_multiplier: (kind == "labor").then_some(m),
                }];
            }
        }
    }

    // 7. Currency Switch
    if low.contains("currency")
        || low.contains("convert to")
        || low.contains("show in")
        || low.contains("display in")
        || low.contains("prices in")
        || low.contains("switch to ")
    {
        if let Some(code) = detect_currency_code(trimmed) {
            if !(code == "LOW" || code == "MAX" || code == "ALL") {
                return vec![ChatPatchOp::SetCurrency {
                    currency_code: code,
                }];
            }
        }
    }

    // 8. Tier Switch
    if low.contains("tier")
        || low.starts_with("use low")
        || low.starts_with("use medium")
        || low.starts_with("use high")
        || low.starts_with("switch to low")
        || low.starts_with("switch to medium")
        || low.starts_with("switch to high")
        || low.contains("economy grade")
        || low.contains("premium grade")
    {
        if low.contains("low") || low.contains("economy") || low.contains("budget") {
            return vec![ChatPatchOp::SetActiveTier { tier: TierKey::Low }];
        }
        if low.contains("high") || low.contains("premium") || low.contains("luxury") {
            return vec![ChatPatchOp::SetActiveTier {
                tier: TierKey::High,
            }];
        }
        if low.contains("medium") || low.contains("standard") || low.contains("mid-range") {
            return vec![ChatPatchOp::SetActiveTier {
                tier: TierKey::Medium,
            }];
        }
    }

    // 9. Scale Entire Estimate, All Materials, or All Labor by Percentage
    if let Some(pct) = parse_signed_pct(&low) {
        let mentions_whole = low.contains("entire estimate")
            || low.contains("whole estimate")
            || low.contains("overall estimate")
            || low.contains("overall cost")
            || low.contains("overall budget")
            || low.contains("total estimate")
            || low.contains("grand total")
            || low.contains("everything");
        if mentions_whole {
            return vec![ChatPatchOp::ScaleEstimatePct { delta_pct: pct }];
        }
        let mentions_all_mats = (low.contains("material") || low.contains("prices"))
            && (low.contains("all")
                || low.starts_with('-')
                || low.starts_with('+')
                || low.contains("reduce material")
                || low.contains("increase material")
                || low.contains("discount material")
                || low.contains("lower material")
                || low.contains("raise material")
                || low.contains("scale material"));
        let mentions_all_labor = (low.contains("labor") || low.contains("wage") || low.contains("trade"))
            && (low.contains("all")
                || low.starts_with('-')
                || low.starts_with('+')
                || low.contains("reduce labor")
                || low.contains("increase labor")
                || low.contains("discount labor")
                || low.contains("lower labor")
                || low.contains("raise labor")
                || low.contains("scale labor"));
        if mentions_all_mats && mentions_all_labor {
            return vec![ChatPatchOp::ScaleEstimatePct { delta_pct: pct }];
        }
        if mentions_all_mats {
            return vec![ChatPatchOp::ScaleAllMaterialsPct { delta_pct: pct }];
        }
        if mentions_all_labor {
            return vec![ChatPatchOp::ScaleAllLaborPct { delta_pct: pct }];
        }
    }

    // 10. Building Type / Dimensions / Stories / Area
    static BTYPE_RE: OnceLock<Regex> = OnceLock::new();
    let btype_re = BTYPE_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:set|change|update)\s+(?:the\s+)?building\s+type\s+to\s+(.+)$").unwrap()
    });
    if let Some(cap) = btype_re.captures(trimmed) {
        let bt = cap[1].trim().to_string();
        if !bt.is_empty() {
            return vec![ChatPatchOp::SetBuildingInfo {
                building_type: Some(title_case_clean(&bt)),
                dimensions_ft: None,
                add_rooms: Vec::new(),
                remove_rooms: Vec::new(),
            }];
        }
    }

    static FOOTPRINT_RE: OnceLock<Regex> = OnceLock::new();
    let fp_re = FOOTPRINT_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:set|change|update)\s+(?:the\s+)?footprint\s+(?:area\s+)?(?:to\s+)?(\d+(?:\.\d+)?)\s*(sq\s*m|sqm|m2|sq\s*ft|sqft|sf)?")
            .unwrap()
    });
    if let Some(cap) = fp_re.captures(trimmed) {
        if let Ok(raw_fp) = cap[1].parse::<f64>() {
            let unit = cap.get(2).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_default();
            let fp = if unit.contains('m') { raw_fp * 10.7639 } else { raw_fp };
            if (100.0..=100_000.0).contains(&fp) {
                return vec![ChatPatchOp::SetBuildingArea {
                    conditioned_sqft: None,
                    footprint_sqft: Some(round_dp(fp, 1)),
                    stories: None,
                }];
            }
        }
    }

    static AREA_RE: OnceLock<Regex> = OnceLock::new();
    let area_re = AREA_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:area|size|sqft|sq\s*ft|square\s*feet|make\s+it|set\s+(?:house|building)\s+to|change\s+(?:size|area)\s+to)[^\d]{0,18}(\d+(?:\.\d+)?)\s*(sq\s*m|sqm|m2|sq\s*ft|sqft|sf)?")
            .unwrap()
    });
    if !low.starts_with("add ") && !low.starts_with("include ") {
        if let Some(cap) = area_re.captures(trimmed) {
            if let Ok(raw_area) = cap[1].parse::<f64>() {
                let unit = cap.get(2).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_default();
                let sqft = if unit.contains('m') {
                    raw_area * 10.7639
                } else {
                    raw_area
                };
                if (120.0..=100_000.0).contains(&sqft) {
                    static STORIES_RE: OnceLock<Regex> = OnceLock::new();
                    let st_re = STORIES_RE
                        .get_or_init(|| Regex::new(r"(?i)(\d+)\s*(?:stor(?:y|ies)|floors?)").unwrap());
                    let stories = st_re
                        .captures(trimmed)
                        .and_then(|c| c[1].parse::<i64>().ok())
                        .filter(|s| (1..=20).contains(s));
                    return vec![ChatPatchOp::SetBuildingArea {
                        conditioned_sqft: Some(round_dp(sqft, 1)),
                        footprint_sqft: None,
                        stories,
                    }];
                }
            }
        }
        static STORIES_ONLY_RE: OnceLock<Regex> = OnceLock::new();
        let sto_re = STORIES_ONLY_RE.get_or_init(|| {
            Regex::new(r"(?i)^(?:set|change|update|make\s+it)\s+(?:to\s+)?(\d+)\s*(?:stor(?:y|ies)|floors?)$")
                .unwrap()
        });
        if let Some(cap) = sto_re.captures(trimmed) {
            if let Ok(st) = cap[1].parse::<i64>() {
                if (1..=20).contains(&st) {
                    return vec![ChatPatchOp::SetBuildingArea {
                        conditioned_sqft: None,
                        footprint_sqft: None,
                        stories: Some(st),
                    }];
                }
            }
        }
    }

    // 11. Rename or Update Item Specification / Unit / Category
    static RENAME_RE: OnceLock<Regex> = OnceLock::new();
    let rename_re = RENAME_RE.get_or_init(|| {
        Regex::new(r"(?i)^rename\s+(?:the\s+)?(.+?)\s+to\s+(.+)$").unwrap()
    });
    if let Some(cap) = rename_re.captures(trimmed) {
        let target = cap[1].trim().to_string();
        let new_val = cap[2].trim().to_string();
        if !target.is_empty() && !new_val.is_empty() {
            if target.to_ascii_lowercase().starts_with("lab-")
                || target.to_ascii_lowercase().contains("labor")
                || target.to_ascii_lowercase().contains("trade")
            {
                return vec![ChatPatchOp::UpdateLabor {
                    target: target
                        .replace("labor", "")
                        .replace("Labor", "")
                        .trim()
                        .to_string(),
                    new_trade: Some(new_val),
                    hours: None,
                    hourly_rate_usd: None,
                    total_cost_usd: None,
                    delta_pct: None,
                }];
            }
            return vec![ChatPatchOp::UpdateMaterial {
                target,
                new_name: Some(new_val),
                new_category: None,
                new_specification: None,
                new_unit: None,
                quantity: None,
                unit_cost_usd: None,
                total_cost_usd: None,
                delta_pct: None,
            }];
        }
    }

    static SPEC_UPD_RE: OnceLock<Regex> = OnceLock::new();
    let spec_upd_re = SPEC_UPD_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:set|change|update)\s+(?:the\s+)?(.+?)\s+(?:spec|specification|description)\s+to\s+(.+)$")
            .unwrap()
    });
    if let Some(cap) = spec_upd_re.captures(trimmed) {
        return vec![ChatPatchOp::UpdateMaterial {
            target: cap[1].trim().to_string(),
            new_name: None,
            new_category: None,
            new_specification: Some(cap[2].trim().to_string()),
            new_unit: None,
            quantity: None,
            unit_cost_usd: None,
            total_cost_usd: None,
            delta_pct: None,
        }];
    }

    static UNIT_UPD_RE: OnceLock<Regex> = OnceLock::new();
    let unit_upd_re = UNIT_UPD_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:set|change|update)\s+(?:the\s+)?(.+?)\s+unit\s+to\s+([A-Za-z0-9_\-\s]+)$")
            .unwrap()
    });
    if let Some(cap) = unit_upd_re.captures(trimmed) {
        return vec![ChatPatchOp::UpdateMaterial {
            target: cap[1].trim().to_string(),
            new_name: None,
            new_category: None,
            new_specification: None,
            new_unit: Some(cap[2].trim().to_ascii_lowercase().replace(' ', "_")),
            quantity: None,
            unit_cost_usd: None,
            total_cost_usd: None,
            delta_pct: None,
        }];
    }

    static CAT_UPD_RE: OnceLock<Regex> = OnceLock::new();
    let cat_upd_re = CAT_UPD_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:set|change|update|move)\s+(?:the\s+)?(.+?)\s+category\s+to\s+([A-Za-z0-9_\-\s]+)$")
            .unwrap()
    });
    if let Some(cap) = cat_upd_re.captures(trimmed) {
        let norm_cat = normalize_category(cap[2].trim(), cap[1].trim());
        return vec![ChatPatchOp::UpdateMaterial {
            target: cap[1].trim().to_string(),
            new_name: None,
            new_category: Some(norm_cat),
            new_specification: None,
            new_unit: None,
            quantity: None,
            unit_cost_usd: None,
            total_cost_usd: None,
            delta_pct: None,
        }];
    }

    // 12. Add Labor Line Item (hours + optional rate OR lump-sum labor budget)
    static ADD_LAB_RE: OnceLock<Regex> = OnceLock::new();
    let add_lab_re = ADD_LAB_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:add|include)\s+(\d+(?:\.\d+)?)\s*(?:hrs?|hours?)\s+(?:of\s+)?(.+?)(?:\s+(?:at|@|for)\s*\$?\s*(\d+(?:\.\d+)?[km]?)\s*(?:/\s*hr|per\s*hour)?)?$",
        )
        .unwrap()
    });
    if let Some(cap) = add_lab_re.captures(trimmed) {
        if let Ok(hours) = cap[1].parse::<f64>() {
            let trade_raw = cap[2].trim();
            let rate = cap.get(3).and_then(|m| parse_money_amount(m.as_str()));
            if hours > 0.0 && !trade_raw.is_empty() {
                return vec![ChatPatchOp::AddLabor {
                    trade: title_case_clean(trade_raw),
                    hours,
                    hourly_rate_usd: rate,
                    total_cost_usd: None,
                }];
            }
        }
    }

    static ADD_LAB_LUMP_RE: OnceLock<Regex> = OnceLock::new();
    let add_lab_lump_re = ADD_LAB_LUMP_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:add|include)\s+(.+?\s+(?:labor|crew|subcontractor|installer|trade))\s*(?:for|at|@|:)?\s*\$\s*(\d+(?:\.\d+)?[km]?)$",
        )
        .unwrap()
    });
    if let Some(cap) = add_lab_lump_re.captures(trimmed) {
        if let Some(total_usd) = parse_money_amount(&cap[2]) {
            let trade_raw = cap[1].trim();
            if !trade_raw.is_empty() {
                let default_rate = (baseline_for_trade(trade_raw).0 as f64 / 100.0).max(55.0);
                let est_hours = round_dp((total_usd / default_rate).clamp(4.0, 600.0), 1);
                return vec![ChatPatchOp::AddLabor {
                    trade: title_case_clean(trade_raw),
                    hours: est_hours,
                    hourly_rate_usd: None,
                    total_cost_usd: Some(total_usd),
                }];
            }
        }
    }

    // 13. Add Room / Feature / Material
    if low.starts_with("add ") || low.starts_with("include ") {
        // Explicit "add room <Name>"
        static ADD_ROOM_RE: OnceLock<Regex> = OnceLock::new();
        let add_room_re = ADD_ROOM_RE.get_or_init(|| {
            Regex::new(r"(?i)^(?:add|include)\s+room\s+(.+)$").unwrap()
        });
        if let Some(cap) = add_room_re.captures(trimmed) {
            let room_name = title_case_clean(cap[1].trim());
            if !room_name.is_empty() {
                return vec![ChatPatchOp::SetBuildingInfo {
                    building_type: None,
                    dimensions_ft: None,
                    add_rooms: vec![room_name],
                    remove_rooms: Vec::new(),
                }];
            }
        }

        // Pattern A: "add 400 sqft of hardwood flooring at $8.50" OR "add 200 sqft deck for $9000 total"
        static ADD_MAT_QTY_RE: OnceLock<Regex> = OnceLock::new();
        let add_mat_qty_re = ADD_MAT_QTY_RE.get_or_init(|| {
            Regex::new(
                r"(?i)^(?:add|include)\s+(\d+(?:\.\d+)?)\s*(sq\s*ft|sqft|sf|sq\s*m|sqm|cu\s*yd|yd3|lf|linear\s*ft|bags?|blocks?|sheets?|bundles?|squares?|windows?|doors?|fixtures?|lights?|tons?|loads?|units?|ea|each|pcs?|pieces?)?\s*(?:of\s+)?(.+?)(?:\s+(?:at|@|for)\s*\$?\s*(\d+(?:\.\d+)?[km]?)(?:\s*(total|lump\s*sum|each|per\s+\w+|/\w+))?)?$",
            )
            .unwrap()
        });
        if let Some(cap) = add_mat_qty_re.captures(trimmed) {
            if let Ok(qty) = cap[1].parse::<f64>() {
                let unit_raw = cap
                    .get(2)
                    .map(|m| m.as_str().trim().to_ascii_lowercase().replace(' ', "_"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unit".to_string());
                let name_raw = cap[3].trim();
                let money = cap.get(4).and_then(|m| parse_money_amount(m.as_str()));
                let price_qual = cap
                    .get(5)
                    .map(|m| m.as_str().to_ascii_lowercase())
                    .unwrap_or_default();
                let is_total = price_qual.contains("total") || price_qual.contains("lump");

                if qty > 0.0 && !name_raw.is_empty() {
                    // Check if user said "add a 300 sqft deck" without a unit price -> AddRoomOrFeature for deck/patio/etc.
                    if money.is_none()
                        && (unit_raw.contains("sq") || unit_raw == "sf")
                        && matches_room_or_feature_keyword(&name_raw.to_ascii_lowercase()).is_some()
                    {
                        return vec![ChatPatchOp::AddRoomOrFeature {
                            feature_name: title_case_clean(name_raw),
                            sqft: Some(qty),
                            budget_usd: None,
                        }];
                    }
                    let cat = normalize_category("", name_raw);
                    return vec![ChatPatchOp::AddMaterial {
                        name: title_case_clean(name_raw),
                        category: cat,
                        specification: "Added via Estimate Change Chatbox".to_string(),
                        quantity: qty,
                        unit: unit_raw,
                        unit_cost_usd: (!is_total).then_some(money).flatten(),
                        total_cost_usd: is_total.then_some(money).flatten(),
                    }];
                }
            }
        }

        // Pattern B: "add selective demolition $4500" or "add swimming pool for $45k"
        static ADD_MAT_LUMP_RE: OnceLock<Regex> = OnceLock::new();
        let add_lump_re = ADD_MAT_LUMP_RE.get_or_init(|| {
            Regex::new(
                r"(?i)^(?:add|include)\s+(?:a\s+|an\s+|new\s+)?(.+?)\s*(?:for|at|@|:)?\s*\$\s*(\d+(?:\.\d+)?[km]?)(?:\s*total)?$",
            )
            .unwrap()
        });
        if let Some(cap) = add_lump_re.captures(trimmed) {
            let name_raw = cap[1].trim().trim_end_matches("for").trim();
            if let Some(cost) = parse_money_amount(&cap[2]) {
                if !name_raw.is_empty() {
                    let cat = normalize_category("", name_raw);
                    return vec![ChatPatchOp::AddMaterial {
                        name: title_case_clean(name_raw),
                        category: cat,
                        specification: "Lump-sum allowance added via Estimate Change Chatbox"
                            .to_string(),
                        quantity: 1.0,
                        unit: "allowance".to_string(),
                        unit_cost_usd: Some(cost),
                        total_cost_usd: None,
                    }];
                }
            }
        }

        // Pattern C: "add a new master bathroom", "add a deck", "add EV charger", "add selective demolition"
        static ADD_FREE_RE: OnceLock<Regex> = OnceLock::new();
        let add_free_re = ADD_FREE_RE.get_or_init(|| {
            Regex::new(r"(?i)^(?:add|include)\s+(?:a\s+|an\s+|the\s+)?(.+)$").unwrap()
        });
        if let Some(cap) = add_free_re.captures(trimmed) {
            let clean = cap[1].trim();
            let c_low = clean.to_ascii_lowercase();
            if clean.len() >= 3 && clean.split_whitespace().count() <= 10 {
                if let Some(feat) = matches_room_or_feature_keyword(&c_low) {
                    return vec![ChatPatchOp::AddRoomOrFeature {
                        feature_name: feat.to_string(),
                        sqft: None,
                        budget_usd: None,
                    }];
                }
                let cat = normalize_category("", clean);
                let unit = if c_low.contains("demolition") || c_low.contains("debris") {
                    "debris_load"
                } else {
                    "allowance"
                };
                return vec![ChatPatchOp::AddMaterial {
                    name: title_case_clean(clean),
                    category: cat,
                    specification: "Added via Estimate Change Chatbox (regional baseline priced)"
                        .to_string(),
                    quantity: if unit == "debris_load" { 3.0 } else { 1.0 },
                    unit: unit.to_string(),
                    unit_cost_usd: None,
                    total_cost_usd: None,
                }];
            }
        }
    }

    // 14. Remove / Delete / Exclude / Drop / Skip Material, Labor, or Room
    static REMOVE_ROOM_RE: OnceLock<Regex> = OnceLock::new();
    let rem_room_re = REMOVE_ROOM_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:remove|delete)\s+room\s+(.+)$").unwrap()
    });
    if let Some(cap) = rem_room_re.captures(trimmed) {
        let rname = cap[1].trim().to_string();
        if !rname.is_empty() {
            return vec![ChatPatchOp::SetBuildingInfo {
                building_type: None,
                dimensions_ft: None,
                add_rooms: Vec::new(),
                remove_rooms: vec![rname],
            }];
        }
    }

    static REMOVE_RE: OnceLock<Regex> = OnceLock::new();
    let remove_re = REMOVE_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:remove|delete|exclude|drop|skip|omit|no|don't\s+need|do\s+not\s+need|already\s+have)\s+(?:the\s+)?(?:all\s+)?(.+)$",
        )
        .unwrap()
    });
    if let Some(cap) = remove_re.captures(trimmed) {
        let mut target = cap[1].trim().to_string();
        let completely = target.to_ascii_lowercase().contains("completely")
            || target.to_ascii_lowercase().contains("entirely")
            || low.contains("all ");
        target = target
            .replace("completely", "")
            .replace("entirely", "")
            .trim()
            .to_string();
        if !target.is_empty() {
            let t_low = target.to_ascii_lowercase();
            if t_low.starts_with("lab-") || t_low.contains("labor") || t_low.contains("trade") {
                return vec![ChatPatchOp::RemoveLabor {
                    target: target
                        .replace("labor", "")
                        .replace("Labor", "")
                        .replace("trade", "")
                        .replace("Trade", "")
                        .trim()
                        .to_string(),
                }];
            }
            if completely {
                return vec![
                    ChatPatchOp::RemoveMaterial {
                        target: target.clone(),
                    },
                    ChatPatchOp::RemoveLabor { target },
                ];
            }
            return vec![ChatPatchOp::RemoveMaterial { target }];
        }
    }

    // 15. Update Specific Labor Total / Hourly Rate / Hours
    static UPD_LAB_TOTAL_RE: OnceLock<Regex> = OnceLock::new();
    let upd_lab_tot_re = UPD_LAB_TOTAL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update|cap|budget|make)\s+(?:the\s+)?(.+?\s+(?:labor|trade))\s+(?:total|cost|budget)?\s*(?:to|at|=)\s*\$?\s*(\d+(?:\.\d+)?[km]?)$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_lab_tot_re.captures(trimmed) {
        if let Some(total_usd) = parse_money_amount(&cap[2]) {
            let target = cap[1]
                .replace("labor", "")
                .replace("Labor", "")
                .replace("trade", "")
                .replace("Trade", "")
                .trim()
                .to_string();
            if !target.is_empty() {
                return vec![ChatPatchOp::UpdateLabor {
                    target,
                    new_trade: None,
                    hours: None,
                    hourly_rate_usd: None,
                    total_cost_usd: Some(total_usd),
                    delta_pct: None,
                }];
            }
        }
    }

    static UPD_LAB_RATE_RE: OnceLock<Regex> = OnceLock::new();
    let upd_lab_rate_re = UPD_LAB_RATE_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update)\s+(?:the\s+)?(.+?)\s+(?:hourly\s+)?rate\s+(?:to\s+)?\$?\s*(\d+(?:\.\d+)?)(?:/hr)?$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_lab_rate_re.captures(trimmed) {
        if let Some(rate) = parse_money_amount(&cap[2]) {
            return vec![ChatPatchOp::UpdateLabor {
                target: cap[1]
                    .replace("labor", "")
                    .replace("Labor", "")
                    .trim()
                    .to_string(),
                new_trade: None,
                hours: None,
                hourly_rate_usd: Some(rate),
                total_cost_usd: None,
                delta_pct: None,
            }];
        }
    }

    static UPD_LAB_HRS_RE: OnceLock<Regex> = OnceLock::new();
    let upd_lab_hrs_re = UPD_LAB_HRS_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update)\s+(?:the\s+)?(.+?)\s+(?:labor\s+)?hours?\s+(?:to\s+)?(\d+(?:\.\d+)?)$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_lab_hrs_re.captures(trimmed) {
        if let Ok(hrs) = cap[2].parse::<f64>() {
            if hrs > 0.0 {
                return vec![ChatPatchOp::UpdateLabor {
                    target: cap[1].trim().to_string(),
                    new_trade: None,
                    hours: Some(hrs),
                    hourly_rate_usd: None,
                    total_cost_usd: None,
                    delta_pct: None,
                }];
            }
        }
    }

    // 16. Update Specific Item Percentage ("reduce electrical labor by 20%", "increase roofing by 15%")
    static UPD_PCT_RE: OnceLock<Regex> = OnceLock::new();
    let upd_pct_re = UPD_PCT_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:increase|raise|bump|reduce|decrease|lower|cut|discount)\s+(?:the\s+)?(.+?)\s+by\s+(\d+(?:\.\d+)?)\s*%$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_pct_re.captures(trimmed) {
        if let Some(pct) = parse_signed_pct(&low) {
            let target = cap[1].trim().to_string();
            let t_low = target.to_ascii_lowercase();
            if t_low.contains("labor") || t_low.contains("trade") || t_low.contains("hours") {
                return vec![ChatPatchOp::UpdateLabor {
                    target: target
                        .replace("labor", "")
                        .replace("Labor", "")
                        .replace("hours", "")
                        .trim()
                        .to_string(),
                    new_trade: None,
                    hours: None,
                    hourly_rate_usd: None,
                    total_cost_usd: None,
                    delta_pct: Some(pct),
                }];
            }
            return vec![ChatPatchOp::UpdateMaterial {
                target,
                new_name: None,
                new_category: None,
                new_specification: None,
                new_unit: None,
                quantity: None,
                unit_cost_usd: None,
                total_cost_usd: None,
                delta_pct: Some(pct),
            }];
        }
    }

    // 17. Direct Line-Total Cost Edit ("set kitchen cabinets total to $18,000", "budget $12k for plumbing", "make roofing cost $14,500 total")
    static UPD_MAT_TOTAL_RE: OnceLock<Regex> = OnceLock::new();
    let upd_mat_tot_re = UPD_MAT_TOTAL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update|cap|make)\s+(?:the\s+)?(.+?)\s+(?:line\s+)?(?:total|budget|allowance)\s*(?:to|at|=)\s*\$?\s*(\d+(?:\.\d+)?[km]?)$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_mat_tot_re.captures(trimmed) {
        if let Some(total_usd) = parse_money_amount(&cap[2]) {
            return vec![ChatPatchOp::UpdateMaterial {
                target: cap[1].trim().to_string(),
                new_name: None,
                new_category: None,
                new_specification: None,
                new_unit: None,
                quantity: None,
                unit_cost_usd: None,
                total_cost_usd: Some(total_usd),
                delta_pct: None,
            }];
        }
    }

    static BUDGET_FOR_RE: OnceLock<Regex> = OnceLock::new();
    let budget_for_re = BUDGET_FOR_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:budget|allocate)\s+\$?\s*(\d+(?:\.\d+)?[km]?)\s+(?:for|on|to)\s+(?:the\s+)?(.+)$")
            .unwrap()
    });
    if let Some(cap) = budget_for_re.captures(trimmed) {
        if let Some(total_usd) = parse_money_amount(&cap[1]) {
            let target = cap[2].trim().to_string();
            if !target.is_empty() {
                return vec![ChatPatchOp::UpdateMaterial {
                    target,
                    new_name: None,
                    new_category: None,
                    new_specification: None,
                    new_unit: None,
                    quantity: None,
                    unit_cost_usd: None,
                    total_cost_usd: Some(total_usd),
                    delta_pct: None,
                }];
            }
        }
    }

    // 18. Update Specific Material Unit Price or Quantity
    static UPD_MAT_PRICE_RE: OnceLock<Regex> = OnceLock::new();
    let upd_mat_price_re = UPD_MAT_PRICE_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update|make)\s+(?:the\s+)?(.+?)\s+(?:unit\s+)?(?:price|cost)\s+(?:to\s+)?\$?\s*(\d+(?:\.\d+)?[km]?)(?:\s*(total|each|per\s+\w+|/\w+))?$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_mat_price_re.captures(trimmed) {
        if let Some(price) = parse_money_amount(&cap[2]) {
            let is_total = cap
                .get(3)
                .is_some_and(|m| m.as_str().to_ascii_lowercase().contains("total"));
            return vec![ChatPatchOp::UpdateMaterial {
                target: cap[1].trim().to_string(),
                new_name: None,
                new_category: None,
                new_specification: None,
                new_unit: None,
                quantity: None,
                unit_cost_usd: (!is_total).then_some(price),
                total_cost_usd: is_total.then_some(price),
                delta_pct: None,
            }];
        }
    }

    static UPD_MAT_QTY_RE: OnceLock<Regex> = OnceLock::new();
    let upd_mat_qty_re = UPD_MAT_QTY_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:set|change|update)\s+(?:the\s+)?(.+?)(?:\s+quantity|\s+qty|\s+count)?\s+to\s+(\$?)(\d+(?:\.\d+)?[km]?)$",
        )
        .unwrap()
    });
    if let Some(cap) = upd_mat_qty_re.captures(trimmed) {
        let target = cap[1].trim().to_string();
        let has_dollar = !cap[2].is_empty();
        if let Some(val) = parse_money_amount(&cap[3]) {
            if !target.is_empty() {
                if has_dollar {
                    return vec![ChatPatchOp::UpdateMaterial {
                        target,
                        new_name: None,
                        new_category: None,
                        new_specification: None,
                        new_unit: None,
                        quantity: None,
                        unit_cost_usd: Some(val),
                        total_cost_usd: None,
                        delta_pct: None,
                    }];
                }
                return vec![ChatPatchOp::UpdateMaterial {
                    target,
                    new_name: None,
                    new_category: None,
                    new_specification: None,
                    new_unit: None,
                    quantity: Some(val),
                    unit_cost_usd: None,
                    total_cost_usd: None,
                    delta_pct: None,
                }];
            }
        }
    }

    Vec::new()
}

fn title_case_clean(raw: &str) -> String {
    raw.split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    if w.chars().all(|c| c.is_ascii_uppercase()) && w.len() <= 5 {
                        w.to_string()
                    } else {
                        format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse deterministic natural-language estimate modification commands from user message.
pub fn parse_deterministic_chat_ops(
    message: &str,
    current_spec: Option<&BuildSpecOptions>,
) -> Vec<ChatPatchOp> {
    let clauses = split_clauses(message);
    let mut ops = Vec::new();
    let mut sim_spec = current_spec.cloned();
    for clause in clauses {
        let parsed = parse_single_clause(&clause, sim_spec.as_ref());
        for op in parsed {
            if let ChatPatchOp::SetProjectScope {
                ref scope,
                ref existing_structures,
            } = op
            {
                let mut next = sim_spec.clone().unwrap_or_default();
                next.project_scope = scope.clone();
                next.existing_structures = existing_structures.clone().unwrap_or_default();
                sim_spec = Some(next);
            }
            ops.push(op);
        }
    }
    ops
}

fn build_read_only_summary_reply(
    message: &str,
    building_summary: &BuildingSummary,
    tiers: &EstimateTiers,
    active_tier: TierKey,
    location: &LocationResponse,
    spec: Option<&BuildSpecOptions>,
    ctx: &ChatPlanContext,
) -> Option<String> {
    let low = message.trim().to_ascii_lowercase();
    let is_question = low.ends_with('?')
        || low.starts_with("what ")
        || low.starts_with("which ")
        || low.starts_with("how ")
        || low.starts_with("summary")
        || low.starts_with("summarize")
        || low.starts_with("help")
        || low.starts_with("list ")
        || low.starts_with("show me ");
    if !is_question {
        return None;
    }

    let tier_obj = match active_tier {
        TierKey::Low => &tiers.low,
        TierKey::Medium => &tiers.medium,
        TierKey::High => &tiers.high,
    };

    // Specific Q&A: Plan & Scope of Work inspection
    if low.contains("scope of work") || low.contains("plan") || low.contains("existing structure") {
        let scope_desc = match spec {
            Some(s) if s.project_scope == "renovation" => {
                let labels: Vec<&str> =
                    normalize_existing_structures("renovation", &s.existing_structures)
                        .into_iter()
                        .map(|k| existing_structure_label(&k))
                        .collect();
                format!("Renovation (Existing in place: {})", labels.join(", "))
            }
            _ => "New Construction (Full Ground-Up)".to_string(),
        };
        let mut lines = vec![format!(
            "Plan & Scope of Work Summary: {} | {} ({:.0} sq ft, {} stories) | Rooms: {}.",
            scope_desc,
            building_summary.building_type,
            building_summary.conditioned_sqft,
            building_summary.stories,
            building_summary.rooms.join(", ")
        )];
        if let Some(ref sa) = ctx.scope_analysis {
            if !sa.detected_scope_cues.is_empty() {
                lines.push(format!(
                    "Detected Plan/Scope Cues: {}.",
                    sa.detected_scope_cues
                        .iter()
                        .take(5)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            if !sa.detected_work_items.is_empty() {
                lines.push(format!(
                    "Scope Deliverables: {}.",
                    sa.detected_work_items.join(", ")
                ));
            }
        }
        let sow = if !ctx.scope_of_work.trim().is_empty() {
            ctx.scope_of_work.trim()
        } else {
            spec.map(|s| s.scope_of_work.trim()).unwrap_or("")
        };
        if !sow.is_empty() {
            let clip: String = sow.chars().take(360).collect();
            lines.push(format!("Written Scope of Work: {clip}"));
        }
        if !ctx.plan_notes.trim().is_empty() {
            let clip: String = ctx.plan_notes.trim().chars().take(360).collect();
            lines.push(format!("Plan Notes: {clip}"));
        }
        return Some(lines.join("\n"));
    }

    // Specific Q&A: Top / Biggest cost drivers
    if low.contains("expensive") || low.contains("biggest") || low.contains("highest") || low.contains("top cost") {
        let mut sorted_mats = tier_obj.materials.clone();
        sorted_mats.sort_by_key(|a| std::cmp::Reverse(a.adjusted_total_cents));
        let top_mats: Vec<String> = sorted_mats
            .iter()
            .take(5)
            .map(|m| format!("{} ({}): ${:.2}", m.id, m.name, m.adjusted_total_usd))
            .collect();
        let mut sorted_labs = tier_obj.labor.clone();
        sorted_labs.sort_by_key(|a| std::cmp::Reverse(a.adjusted_total_cents));
        let top_lab = sorted_labs
            .first()
            .map(|l| format!("{} ({}): ${:.2}", l.id, l.trade, l.adjusted_total_usd))
            .unwrap_or_else(|| "None".to_string());
        return Some(format!(
            "Top cost drivers ({} tier, Grand Total ${:.2} USD):\nMaterials: {}\nTop Labor Trade: {}",
            active_tier.as_str().to_uppercase(),
            tier_obj.totals.grand_total_usd,
            top_mats.join(" | "),
            top_lab
        ));
    }

    // Specific Q&A: List items
    if low.starts_with("list ") {
        let mat_summary: Vec<String> = tier_obj
            .materials
            .iter()
            .take(15)
            .map(|m| format!("{}: {} (${:.2})", m.id, m.name, m.adjusted_total_usd))
            .collect();
        let lab_summary: Vec<String> = tier_obj
            .labor
            .iter()
            .take(10)
            .map(|l| format!("{}: {} ({:.1}h, ${:.2})", l.id, l.trade, l.hours, l.adjusted_total_usd))
            .collect();
        return Some(format!(
            "Materials ({}): {}\nLabor ({}): {}",
            tier_obj.materials.len(),
            mat_summary.join("; "),
            tier_obj.labor.len(),
            lab_summary.join("; ")
        ));
    }

    let scope_desc = match spec {
        Some(s) if s.project_scope == "renovation" => {
            let labels: Vec<&str> =
                normalize_existing_structures("renovation", &s.existing_structures)
                    .into_iter()
                    .map(|k| existing_structure_label(&k))
                    .collect();
            format!("Renovation (Major Structures In Place: {})", labels.join(", "))
        }
        _ => "New Construction (Full Ground-Up)".to_string(),
    };
    Some(format!(
        "Current {} tier summary ({}, {}): Materials ${:.2} ({} items), Labor ${:.2} ({} trades), Overhead {:.2}% (${:.2}), Grand Total ${:.2} USD. Scope: {}. You can ask me to update any cost/total, remove or add any item/room/feature, toggle Renovation mode, change location/area/overhead/currency, or inspect the Plan & Scope of Work.",
        active_tier.as_str().to_uppercase(),
        location.display_name,
        location.currency_code,
        tier_obj.totals.material_adjusted_total_usd,
        tier_obj.materials.len(),
        tier_obj.totals.labor_adjusted_total_usd,
        tier_obj.labor.len(),
        tier_obj.totals.overhead_bps as f64 / 100.0,
        tier_obj.totals.overhead_usd,
        tier_obj.totals.grand_total_usd,
        scope_desc,
    ))
}

/// Optional real AI provider planner (Ollama local by default, or Gemini/OpenAI/Anthropic)
/// grounded in BOTH the architectural plan AND Scope of Work, used whenever a free-form
/// natural-language request goes beyond deterministic command patterns.
#[allow(clippy::too_many_arguments)]
pub async fn plan_chat_ops_hybrid(
    message: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    active_tier: TierKey,
    current_spec: Option<&BuildSpecOptions>,
    plan_ctx: &ChatPlanContext,
    ai_provider: &str,
    ai_api_key: &str,
    ai_model: &str,
    ai_base_url: &str,
    settings: &Settings,
) -> ChatPlanResult {
    // 1. Instant deterministic parsing for unambiguous estimator commands
    let det_ops = parse_deterministic_chat_ops(message, current_spec);
    if !det_ops.is_empty() {
        return ChatPlanResult {
            ops: det_ops,
            engine_used: "deterministic_engine".to_string(),
            advisory_reply: None,
        };
    }

    // 2. Read-only summary/plan/scope/help questions
    if let Some(reply) = build_read_only_summary_reply(
        message,
        building_summary,
        tiers,
        active_tier,
        location,
        current_spec,
        plan_ctx,
    ) {
        return ChatPlanResult {
            ops: Vec::new(),
            engine_used: "deterministic_engine".to_string(),
            advisory_reply: Some(reply),
        };
    }

    // 3. Real AI provider structured JSON patch planning (Ollama local default or configured cloud API)
    if let Some(ai_plan) = plan_chat_ops_with_ai_provider(
        message,
        building_summary,
        location,
        tiers,
        active_tier,
        current_spec,
        plan_ctx,
        ai_provider,
        ai_api_key,
        ai_model,
        ai_base_url,
        settings,
    )
    .await
    {
        return ai_plan;
    }

    // 4. Honest fallback guidance when neither deterministic rules nor AI provider produced an edit
    ChatPlanResult {
        ops: Vec::new(),
        engine_used: "deterministic_engine".to_string(),
        advisory_reply: Some(
            "I couldn't map that message to a specific estimate edit yet. Try concrete instructions such as:\n\
            • \"Switch to renovation mode (major structures in place)\" or \"Keep existing roof\"\n\
            • \"Remove foundation, framing, and roofing\" or \"Remove excavation labor\"\n\
            • \"Set kitchen cabinets total to $18,000\" or \"Set drywall price to $16\"\n\
            • \"Add 400 sqft hardwood flooring at $8.50\", \"Add a new bathroom\", or \"Add solar panels $18k\"\n\
            • \"Target grand total $280k\", \"Reduce electrical labor by 20%\", or \"Set overhead to 12%\"\n\
            • \"Change location to Miami, FL\", \"Switch currency to GBP\", or \"What does the scope of work say?\""
                .to_string(),
        ),
    }
}

/// Strict compile-time allowlist for Gemini model identifiers interpolated into the
/// Google Generative Language URL path segment, preventing path-traversal / SSRF injection.
fn resolve_safe_gemini_chat_model(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gemini-2.5-flash" => "gemini-2.5-flash",
        "gemini-2.5-pro" => "gemini-2.5-pro",
        "gemini-2.5-flash-lite" => "gemini-2.5-flash-lite",
        "gemini-2.0-flash" => "gemini-2.0-flash",
        "gemini-2.0-flash-lite" => "gemini-2.0-flash-lite",
        "gemini-1.5-pro" => "gemini-1.5-pro",
        "gemini-1.5-flash" => "gemini-1.5-flash",
        _ => default_paid_model("gemini"),
    }
}

#[allow(clippy::too_many_arguments)]
async fn plan_chat_ops_with_ai_provider(
    message: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    active_tier: TierKey,
    current_spec: Option<&BuildSpecOptions>,
    plan_ctx: &ChatPlanContext,
    ai_provider: &str,
    ai_api_key: &str,
    ai_model: &str,
    _ai_base_url: &str,
    settings: &Settings,
) -> Option<ChatPlanResult> {
    let provider = {
        let p = ai_provider.trim().to_ascii_lowercase();
        if p.is_empty() {
            "ollama".to_string()
        } else {
            p
        }
    };
    let tier_obj = match active_tier {
        TierKey::Low => &tiers.low,
        TierKey::Medium => &tiers.medium,
        TierKey::High => &tiers.high,
    };
    let mat_lines: Vec<String> = tier_obj
        .materials
        .iter()
        .take(40)
        .map(|m| {
            format!(
                "{} | {} | cat={} | qty={} {} | adj=${:.2} | total=${:.2}",
                m.id,
                m.name,
                m.category,
                m.quantity,
                m.unit,
                m.adjusted_unit_cost_usd,
                m.adjusted_total_usd
            )
        })
        .collect();
    let lab_lines: Vec<String> = tier_obj
        .labor
        .iter()
        .take(25)
        .map(|l| {
            format!(
                "{} | {} | {} hrs | adj=${:.2}/hr | total=${:.2}",
                l.id, l.trade, l.hours, l.adjusted_hourly_rate_usd, l.adjusted_total_usd
            )
        })
        .collect();

    let scope_str = current_spec
        .map(|s| s.project_scope.as_str())
        .unwrap_or("new_build");
    let existing_str = current_spec
        .map(|s| s.existing_structures.join(", "))
        .unwrap_or_default();
    let sow_text: String = if !plan_ctx.scope_of_work.trim().is_empty() {
        plan_ctx.scope_of_work.trim().chars().take(1200).collect()
    } else {
        current_spec
            .map(|s| s.scope_of_work.trim().chars().take(1200).collect())
            .unwrap_or_default()
    };
    let plan_notes_clip: String = plan_ctx.plan_notes.trim().chars().take(1200).collect();
    let room_list = if !plan_ctx.room_schedule.is_empty() {
        plan_ctx
            .room_schedule
            .iter()
            .take(16)
            .map(|r| format!("{} {} ({:.0} sf)", r.code, r.name, r.approx_sqft))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        building_summary.rooms.join(", ")
    };

    let system_prompt = "You are BuilderCost Studio's full-control construction estimate editor grounded in the Architectural Plan and Scope of Work. Convert the user's request into strict JSON.\n\
Return ONLY a single JSON object: {\"ops\": [...], \"reply\": \"short plain-English summary\"}.\n\
Allowed op objects inside \"ops\":\n\
- {\"op\":\"set_project_scope\",\"scope\":\"renovation\"|\"new_build\",\"existing_structures\":[\"foundation\",\"structural_frame\",\"roof_structure\",\"exterior_shell\",\"site_utilities\",\"windows_doors\",\"mep_roughin\"]}\n\
- {\"op\":\"toggle_existing_structure\",\"structure_key\":\"roof_structure\",\"in_place\":true}\n\
- {\"op\":\"update_scope_of_work\",\"scope_of_work\":\"...\",\"apply_detected_scope\":true}\n\
- {\"op\":\"set_overhead_pct\",\"overhead_pct\":12.0}\n\
- {\"op\":\"set_currency\",\"currency_code\":\"USD\"|\"GBP\"|\"EUR\"|\"CAD\"|\"NGN\"|...}\n\
- {\"op\":\"set_location\",\"location_query\":\"Miami, FL\"}\n\
- {\"op\":\"set_multipliers\",\"material_multiplier\":1.05,\"labor_multiplier\":0.95}\n\
- {\"op\":\"set_active_tier\",\"tier\":\"low\"|\"medium\"|\"high\"}\n\
- {\"op\":\"scale_all_materials_pct\",\"delta_pct\":-10.0}\n\
- {\"op\":\"scale_all_labor_pct\",\"delta_pct\":10.0}\n\
- {\"op\":\"scale_estimate_pct\",\"delta_pct\":-8.0}\n\
- {\"op\":\"set_target_grand_total\",\"target_grand_total_usd\":280000.0}\n\
- {\"op\":\"set_building_area\",\"conditioned_sqft\":2400.0,\"footprint_sqft\":1200.0,\"stories\":2}\n\
- {\"op\":\"set_building_info\",\"building_type\":\"...\",\"dimensions_ft\":\"...\",\"add_rooms\":[...],\"remove_rooms\":[...]}\n\
- {\"op\":\"add_material\",\"name\":\"...\",\"category\":\"interior_finishes\",\"specification\":\"...\",\"quantity\":400.0,\"unit\":\"sq_ft\",\"unit_cost_usd\":8.5,\"total_cost_usd\":null}\n\
- {\"op\":\"update_material\",\"target\":\"mat-1 or keyword\",\"new_name\":null,\"new_category\":null,\"new_specification\":null,\"new_unit\":null,\"quantity\":null,\"unit_cost_usd\":null,\"total_cost_usd\":18000.0,\"delta_pct\":null}\n\
- {\"op\":\"remove_material\",\"target\":\"mat-1 or keyword\"}\n\
- {\"op\":\"add_labor\",\"trade\":\"...\",\"hours\":24.0,\"hourly_rate_usd\":65.0,\"total_cost_usd\":null}\n\
- {\"op\":\"update_labor\",\"target\":\"lab-1 or keyword\",\"new_trade\":null,\"hours\":null,\"hourly_rate_usd\":null,\"total_cost_usd\":null,\"delta_pct\":-15.0}\n\
- {\"op\":\"remove_labor\",\"target\":\"lab-1 or keyword\"}\n\
- {\"op\":\"add_room_or_feature\",\"feature_name\":\"Wood / Composite Deck\",\"sqft\":300.0,\"budget_usd\":null}\n\
Only include fields that apply. Use realistic positive numbers and match existing mat-N / lab-N IDs when editing or removing.";

    let user_prompt = format!(
        "Current estimate context:\n\
Location: {} ({}, currency={}, mat_mult={:.2}x, lab_mult={:.2}x)\n\
Project Scope: {} | Existing In Place: [{}]\n\
Building: {} | Area: {:.0} sqft (Footprint {:.0} sqft, {} stories) | Rooms: {}\n\
Overhead: {:.2}% | Active Tier: {} | Grand Total: ${:.2} USD\n\
Scope of Work: {}\n\
Plan Notes / Vision: {}\n\
Materials:\n{}\n\
Labor:\n{}\n\n\
User change request: {}",
        location.display_name,
        location.country_code,
        location.currency_code,
        location.material_multiplier,
        location.labor_multiplier,
        scope_str,
        existing_str,
        building_summary.building_type,
        building_summary.conditioned_sqft,
        building_summary.footprint_sqft,
        building_summary.stories,
        room_list,
        tier_obj.totals.overhead_bps as f64 / 100.0,
        active_tier.as_str(),
        tier_obj.totals.grand_total_usd,
        if sow_text.is_empty() { "None provided" } else { &sow_text },
        if plan_notes_clip.is_empty() {
            building_summary.vision_notes.as_str()
        } else {
            &plan_notes_clip
        },
        mat_lines.join("\n"),
        lab_lines.join("\n"),
        message.trim()
    );

    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .ok()?;

    let raw_text: String = if provider == "ollama" {
        // Strictly bind local chat requests to server-configured Ollama URL (never untrusted request URL)
        let base_url = settings.ollama_base_url.trim_end_matches('/');
        let model = if !ai_model.trim().is_empty() {
            ai_model.trim().to_string()
        } else {
            let (hw, _, _) = detect_host_hardware_async(None, None, None).await;
            let (info, _) = inspect_ollama(Some(settings), Some(&hw), None, false, false).await;
            if !info.reachable || !info.runner_healthy {
                return None;
            }
            info.selected_reasoning_model
                .or(info.selected_search_model)
                .or_else(|| info.installed_models.first().map(|m| m.name.clone()))?
        };
        let resp = client
            .post(format!("{base_url}/api/chat"))
            .json(&json!({
                "model": model,
                "stream": false,
                "format": "json",
                "options": { "temperature": 0.1, "num_predict": 900 },
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            }))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        body.get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else if provider == "openai" {
        let key = if !ai_api_key.trim().is_empty() {
            ai_api_key.trim()
        } else if !settings.openai_api_key.trim().is_empty() {
            settings.openai_api_key.trim()
        } else {
            return None;
        };
        let model = if !ai_model.trim().is_empty() {
            ai_model.trim().to_string()
        } else {
            default_paid_model("openai").to_string()
        };
        let resp = client
            .post("https://api.openai.com/v1/chat/completions")
            .bearer_auth(key)
            .json(&json!({
                "model": model,
                "temperature": 0.1,
                "response_format": { "type": "json_object" },
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            }))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        body.get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else if provider == "gemini" {
        let key = if !ai_api_key.trim().is_empty() {
            ai_api_key.trim()
        } else if !settings.gemini_api_key.trim().is_empty() {
            settings.gemini_api_key.trim()
        } else {
            return None;
        };
        let safe_model = resolve_safe_gemini_chat_model(ai_model);
        let gemini_url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{safe_model}:generateContent"
        );
        let resp = client
            .post(gemini_url)
            .header("x-goog-api-key", key)
            .json(&json!({
                "contents": [{
                    "parts": [{ "text": format!("{system_prompt}\n\n{user_prompt}") }]
                }],
                "generationConfig": {
                    "temperature": 0.1,
                    "responseMimeType": "application/json"
                }
            }))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        body.get("candidates")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("content"))
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.get(0))
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else if provider == "anthropic" {
        let key = if !ai_api_key.trim().is_empty() {
            ai_api_key.trim()
        } else if !settings.anthropic_api_key.trim().is_empty() {
            settings.anthropic_api_key.trim()
        } else {
            return None;
        };
        let model = if !ai_model.trim().is_empty() {
            ai_model.trim().to_string()
        } else {
            default_paid_model("anthropic").to_string()
        };
        let resp = client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&json!({
                "model": model,
                "max_tokens": 1200,
                "temperature": 0.1,
                "system": system_prompt,
                "messages": [{ "role": "user", "content": user_prompt }]
            }))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: Value = resp.json().await.ok()?;
        body.get("content")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else {
        return None;
    };

    let safe_text = redact_secret(&raw_text, ai_api_key);
    let parsed = extract_json_object(&safe_text).ok()?;
    let ops_val = parsed.get("ops").and_then(Value::as_array);
    let mut ops = Vec::new();
    if let Some(arr) = ops_val {
        for item in arr {
            if let Ok(op) = serde_json::from_value::<ChatPatchOp>(item.clone()) {
                ops.push(op);
            }
        }
    }
    let reply = parsed
        .get("reply")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if ops.is_empty() && reply.is_none() {
        return None;
    }

    Some(ChatPlanResult {
        ops,
        engine_used: provider,
        advisory_reply: reply,
    })
}

fn material_matches_target(idx_1based: usize, m: &PricedMaterial, target: &str) -> bool {
    let t = target.trim().to_ascii_lowercase();
    if t.is_empty() {
        return false;
    }
    let id = format!("mat-{idx_1based}");
    if t == id {
        return true;
    }
    let name_low = m.name.to_ascii_lowercase();
    let cat_low = m.category.to_ascii_lowercase();
    let unit_low = m.unit.to_ascii_lowercase();
    if name_low.contains(&t) || cat_low == t || cat_low.replace('_', " ") == t {
        return true;
    }
    let tokens: Vec<&str> = t
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| {
            tok.len() >= 3
                && !matches!(
                    *tok,
                    "the" | "and" | "all" | "for" | "with" | "cost" | "price" | "total" | "item"
                )
        })
        .collect();
    if tokens.is_empty() {
        return false;
    }
    tokens.iter().all(|tok| {
        let stem = tok.trim_end_matches('s');
        name_low.contains(stem) || cat_low.contains(stem) || unit_low.contains(stem)
    })
}

fn labor_matches_target(idx_1based: usize, l: &PricedLabor, target: &str) -> bool {
    let t = target.trim().to_ascii_lowercase();
    if t.is_empty() {
        return false;
    }
    let id = format!("lab-{idx_1based}");
    if t == id {
        return true;
    }
    let trade_low = l.trade.to_ascii_lowercase();
    if trade_low.contains(&t) {
        return true;
    }
    let tokens: Vec<&str> = t
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| {
            tok.len() >= 3
                && !matches!(
                    *tok,
                    "the" | "and" | "all" | "labor" | "trade" | "hours" | "rate" | "cost"
                )
        })
        .collect();
    if tokens.is_empty() {
        return false;
    }
    tokens.iter().all(|tok| {
        let stem = tok.trim_end_matches('s');
        trade_low.contains(stem)
    })
}

fn scale_material_prices(pm: &mut PricedMaterial, factor: f64, source_label: &str) {
    let (lo, md, hi) = pm.resolved_tier_cents();
    let new_md = ((md as f64 * factor).round_ties_even() as i64).max(1);
    let new_lo = ((lo as f64 * factor).round_ties_even() as i64)
        .min(new_md)
        .max(1);
    let new_hi = ((hi as f64 * factor).round_ties_even() as i64).max(new_md);
    pm.base_unit_cost_cents = new_md;
    pm.low_unit_cost_cents = Some(new_lo);
    pm.high_unit_cost_cents = Some(new_hi);
    pm.pricing_source = PricingSource::DeveloperOverride;
    pm.source_name = source_label.to_string();
}

fn set_material_adjusted_unit_usd(pm: &mut PricedMaterial, target_adj_usd: f64, mat_bps: i64) {
    let target_adj_cents = ((target_adj_usd * 100.0).round_ties_even() as i64).max(1);
    let solved = solve_base_cents_for_adjusted(target_adj_cents, mat_bps);
    let (lo, md, hi) = pm.resolved_tier_cents();
    let lo_r = if md > 0 { lo as f64 / md as f64 } else { 0.85 };
    let hi_r = if md > 0 { hi as f64 / md as f64 } else { 1.25 };
    pm.base_unit_cost_cents = solved;
    pm.low_unit_cost_cents = Some(
        ((solved as f64 * lo_r).round_ties_even() as i64)
            .min(solved)
            .max(1),
    );
    pm.high_unit_cost_cents = Some(((solved as f64 * hi_r).round_ties_even() as i64).max(solved));
}

fn synthesize_feature_package(
    feature_name: &str,
    sqft_opt: Option<f64>,
    budget_opt: Option<f64>,
    mat_bps: i64,
    lab_bps: i64,
) -> (Vec<PricedMaterial>, Vec<PricedLabor>, Option<String>) {
    let low = feature_name.to_ascii_lowercase();
    let make_mat = |name: &str, cat: &str, spec: &str, qty: f64, unit: &str, adj_unit_usd: f64| {
        let adj_cents = ((adj_unit_usd * 100.0).round_ties_even() as i64).max(100);
        let base_c = solve_base_cents_for_adjusted(adj_cents, mat_bps);
        PricedMaterial {
            name: name.to_string(),
            category: cat.to_string(),
            specification: spec.to_string(),
            quantity: round_dp(qty, 2).max(0.01),
            unit: unit.to_string(),
            base_unit_cost_cents: base_c,
            pricing_source: PricingSource::DeveloperOverride,
            source_name: "Added via Chat (Package)".to_string(),
            source_url: None,
            fallback_reason: None,
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: Vec::new(),
            search_model_used: None,
            static_baseline_cents: base_c,
        }
    };
    let make_lab = |trade: &str, hours: f64| {
        let base_rate = baseline_for_trade(trade).0.max(3500);
        let _ = lab_bps;
        PricedLabor {
            trade: trade.to_string(),
            hours: round_dp(hours, 1).max(2.0),
            base_hourly_rate_cents: base_rate,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "Added via Chat (Package)".to_string(),
            source_url: None,
            fallback_reason: None,
        }
    };

    if low.contains("bath") {
        let total = budget_opt.unwrap_or(14_500.0);
        return (
            vec![
                make_mat(
                    "New Bathroom Fixtures, Tile Shower, Vanity & Waterproofing Package",
                    "plumbing",
                    "Porcelain tile surround, waterproof membrane, double/single vanity, WC, faucet & glass enclosure",
                    1.0,
                    "allowance",
                    total * 0.62,
                ),
                make_mat(
                    "Bathroom Plumbing & Exhaust/Lighting Rough-In Materials",
                    "interior_finishes",
                    "PEX/DWV tie-in, moisture-resistant drywall, GFCI circuits & LED bath vanity lighting",
                    1.0,
                    "allowance",
                    total * 0.18,
                ),
            ],
            vec![make_lab("Bathroom Remodel Plumbing, Tile & Finish Labor", 52.0)],
            Some("New Bathroom".to_string()),
        );
    }
    if low.contains("deck") {
        let area = sqft_opt.unwrap_or(280.0).clamp(60.0, 2500.0);
        let unit_usd = budget_opt.map(|b| (b * 0.65) / area).unwrap_or(32.0);
        return (
            vec![make_mat(
                "Exterior Composite / Treated Wood Deck & Guardrail Package",
                "framing",
                "Concrete piers, treated ledger/joists, composite deck boards, fasteners & railings",
                area,
                "sq_ft",
                unit_usd,
            )],
            vec![make_lab("Exterior Deck & Railing Carpentry", (area * 0.16).max(24.0))],
            None,
        );
    }
    if low.contains("patio") || low.contains("porch") || low.contains("pergola") {
        let area = sqft_opt.unwrap_or(260.0).clamp(60.0, 2500.0);
        let unit_usd = budget_opt.map(|b| (b * 0.65) / area).unwrap_or(24.0);
        return (
            vec![make_mat(
                &format!("{} Hardscape & Structure Package", title_case_clean(feature_name)),
                "sitework",
                "Compacted stone base, architectural pavers/concrete slab & perimeter trim",
                area,
                "sq_ft",
                unit_usd,
            )],
            vec![make_lab("Patio / Porch Masonry & Carpentry", (area * 0.12).max(20.0))],
            None,
        );
    }
    if low.contains("garage") || low.contains("carport") {
        let area = sqft_opt.unwrap_or(440.0).clamp(180.0, 2400.0);
        let unit_usd = budget_opt.map(|b| (b * 0.62) / area).unwrap_or(58.0);
        return (
            vec![make_mat(
                "Garage Shell, Slab, Framing, Roof & Overhead Door Package",
                "framing",
                "Concrete slab, wall framing, trusses, roofing, siding, insulated garage door & opener",
                area,
                "sq_ft",
                unit_usd,
            )],
            vec![make_lab("Garage Framing, Concrete & Door Installation", (area * 0.25).max(80.0))],
            Some("Garage".to_string()),
        );
    }
    if low.contains("sunroom") || low.contains("bedroom") || low.contains("office") {
        let area = sqft_opt.unwrap_or(220.0).clamp(80.0, 1500.0);
        let unit_usd = budget_opt.map(|b| (b * 0.62) / area).unwrap_or(82.0);
        let room_title = title_case_clean(feature_name);
        return (
            vec![make_mat(
                &format!("{room_title} Build-Out Materials Package"),
                "interior_finishes",
                "Framing, insulation, glazing/doors, drywall, flooring, electrical & HVAC extension",
                area,
                "sq_ft",
                unit_usd,
            )],
            vec![make_lab(&format!("{room_title} Build-Out Labor"), (area * 0.28).max(40.0))],
            Some(room_title),
        );
    }
    if low.contains("pool") {
        let total = budget_opt.unwrap_or(52_000.0);
        return (
            vec![make_mat(
                "In-Ground Swimming Pool, Filtration Equipment & Coping Allowance",
                "sitework",
                "Excavation, gunite/fiberglass shell, pump/filter/heater, coping & code safety barrier",
                1.0,
                "allowance",
                total * 0.72,
            )],
            vec![make_lab("Pool Excavation, Plumbing & Electrical Hookup", 120.0)],
            None,
        );
    }
    if low.contains("solar") {
        let total = budget_opt.unwrap_or(18_500.0);
        return (
            vec![make_mat(
                "Rooftop Solar PV Array, Hybrid Inverter & Racking Package",
                "electrical",
                "8 kW monocrystalline solar panels, roof racking, inverter & utility net-meter tie-in",
                1.0,
                "solar_prewire",
                total * 0.75,
            )],
            vec![make_lab("Solar PV Mounting & Electrical Interconnection", 36.0)],
            None,
        );
    }
    if low.contains("ev charger") {
        let total = budget_opt.unwrap_or(1_650.0);
        return (
            vec![make_mat(
                "Level-2 EV Charger 240V/50A Circuit & Wall Connector",
                "electrical",
                "50A breaker, 6 AWG copper wire, conduit & Level-2 smart wall charger",
                1.0,
                "unit",
                total * 0.68,
            )],
            vec![make_lab("EV Charger Dedicated Circuit Electrical Labor", 6.0)],
            None,
        );
    }
    if low.contains("generator") {
        let total = budget_opt.unwrap_or(11_500.0);
        return (
            vec![make_mat(
                "Whole-House Standby Backup Generator & Automatic Transfer Switch",
                "electrical",
                "20 kW standby generator, pad, 200A ATS & gas line connection materials",
                1.0,
                "allowance",
                total * 0.75,
            )],
            vec![make_lab("Standby Generator Electrical & Gas Hookup", 28.0)],
            None,
        );
    }
    if low.contains("fence") {
        let lf = sqft_opt.unwrap_or(160.0).clamp(20.0, 2000.0);
        let unit_usd = budget_opt.map(|b| (b * 0.65) / lf).unwrap_or(28.0);
        return (
            vec![make_mat(
                "Perimeter Privacy Fence & Gate Package",
                "sitework",
                "6-ft wood/vinyl privacy panels, concrete-set posts & framed entry gate",
                lf,
                "lf",
                unit_usd,
            )],
            vec![make_lab("Fence Post Setting & Installation Labor", (lf * 0.14).max(16.0))],
            None,
        );
    }
    if low.contains("landscap") || low.contains("irrigation") {
        let total = budget_opt.unwrap_or(6_500.0);
        return (
            vec![make_mat(
                "Landscaping, Topsoil, Turf Sod, Plantings & Irrigation Package",
                "sitework",
                "Finish soil grading, sod, shrubs, mulch beds & lawn irrigation zones",
                1.0,
                "allowance",
                total * 0.68,
            )],
            vec![make_lab("Landscaping Grading & Planting Crew", 32.0)],
            None,
        );
    }
    if low.contains("kitchen") {
        let total = budget_opt.unwrap_or(24_000.0);
        return (
            vec![make_mat(
                "Kitchen Remodel Upgrade — Custom Cabinetry, Quartz Countertops & Appliances",
                "interior_finishes",
                "Plywood-box cabinetry, quartz slab countertops, tile backsplash, sink & stainless appliances",
                1.0,
                "allowance",
                total * 0.70,
            )],
            vec![make_lab("Kitchen Cabinetry, Countertop & MEP Trim Labor", 64.0)],
            None,
        );
    }

    // Generic new feature / allowance fallback
    let total = budget_opt.unwrap_or(4_500.0);
    let cat = normalize_category("", feature_name);
    (
        vec![make_mat(
            &title_case_clean(feature_name),
            &cat,
            "Custom scope addition created via Estimate Change Chatbox",
            1.0,
            "allowance",
            total,
        )],
        Vec::new(),
        None,
    )
}

/// Apply structured `ChatPatchOp`s to the estimate state and rebuild all 3 Lean-4-ready tiers.
#[allow(clippy::too_many_arguments)]
pub async fn apply_chat_ops_to_estimate(
    ops: &[ChatPatchOp],
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiers: &EstimateTiers,
    active_tier: TierKey,
    build_spec_applied: Option<&BuildSpecOptions>,
    plan_ctx: &ChatPlanContext,
    mandatory_fire_sprinkler: bool,
    settings: &Settings,
) -> AppliedChatUpdate {
    let (mut mats, mut labs) = extract_priced_lines_from_tiers(tiers);
    let mut bsum = building_summary.clone();
    let mut loc = location.clone();
    let mut spec = resolve_build_spec(
        build_spec_applied.unwrap_or(&BuildSpecOptions::default()),
        &loc,
    );
    let mut scope_analysis = plan_ctx.scope_analysis.clone();
    let mut cur_tier = active_tier;
    let mut overhead_bps = tiers.medium.totals.overhead_bps.clamp(0, 5000);
    let mut changes: Vec<String> = Vec::new();
    let mut updated = false;

    for op in ops {
        match op {
            ChatPatchOp::SetProjectScope {
                scope,
                existing_structures,
            } => {
                let norm_scope = if scope == "renovation" {
                    "renovation"
                } else {
                    "new_build"
                };
                let mut target_spec = spec.clone();
                target_spec.project_scope = norm_scope.to_string();
                let raw_existing = existing_structures.clone().unwrap_or_default();
                target_spec.existing_structures =
                    normalize_existing_structures(norm_scope, &raw_existing);
                let (next_mats, next_labs, next_spec, scope_changes) =
                    apply_project_scope_to_priced_lines(
                        &mats,
                        &labs,
                        &bsum,
                        &loc,
                        &target_spec,
                        plan_ctx.permit_specs.as_ref(),
                        mandatory_fire_sprinkler,
                        resolve_static_baseline_cents,
                        |trade| baseline_for_trade(trade).0,
                    );
                let was_new_build = spec.project_scope != "renovation";
                mats = next_mats;
                labs = next_labs;
                spec = next_spec;
                changes.extend(scope_changes);
                // Renovation Offset Rule: raise unforeseen-condition contingency to 18% (15-20% band)
                // when entering Renovation Mode from New Construction unless overridden explicitly.
                let has_explicit_overhead_op = ops
                    .iter()
                    .any(|o| matches!(o, ChatPatchOp::SetOverheadPct { .. }));
                if norm_scope == "renovation"
                    && was_new_build
                    && !has_explicit_overhead_op
                    && overhead_bps < RENOVATION_OFFSET_CONTINGENCY_BPS
                {
                    overhead_bps = RENOVATION_OFFSET_CONTINGENCY_BPS;
                    changes.push(
                        "Renovation Offset Rule: Raised unforeseen-condition contingency to 18.00% (15–20% renovation standard)"
                            .to_string(),
                    );
                } else if norm_scope != "renovation"
                    && !was_new_build
                    && !has_explicit_overhead_op
                    && overhead_bps == RENOVATION_OFFSET_CONTINGENCY_BPS
                {
                    overhead_bps = 1500;
                    changes.push(
                        "Restored baseline GC overhead to 15.00% for New Construction".to_string(),
                    );
                }
                updated = true;
            }
            ChatPatchOp::ToggleExistingStructure {
                structure_key,
                in_place,
            } => {
                let norm_key = structure_key.trim().to_ascii_lowercase();
                if EXISTING_STRUCTURE_KEYS.contains(&norm_key.as_str()) {
                    let was_renovation = spec.project_scope == "renovation";
                    let mut list = if was_renovation {
                        normalize_existing_structures("renovation", &spec.existing_structures)
                    } else {
                        Vec::new()
                    };
                    if *in_place {
                        if !list.contains(&norm_key) {
                            list.push(norm_key.clone());
                        }
                    } else {
                        list.retain(|k| k != &norm_key);
                    }
                    let next_scope = if list.is_empty() {
                        "new_build"
                    } else {
                        "renovation"
                    };
                    let mut target_spec = spec.clone();
                    target_spec.project_scope = next_scope.to_string();
                    target_spec.existing_structures = list;
                    let (next_mats, next_labs, next_spec, scope_changes) =
                        apply_project_scope_to_priced_lines(
                            &mats,
                            &labs,
                            &bsum,
                            &loc,
                            &target_spec,
                            plan_ctx.permit_specs.as_ref(),
                            mandatory_fire_sprinkler,
                            resolve_static_baseline_cents,
                            |trade| baseline_for_trade(trade).0,
                        );
                    mats = next_mats;
                    labs = next_labs;
                    spec = next_spec;
                    let has_explicit_overhead_op = ops
                        .iter()
                        .any(|o| matches!(o, ChatPatchOp::SetOverheadPct { .. }));
                    if next_scope == "new_build"
                        && was_renovation
                        && !has_explicit_overhead_op
                        && overhead_bps == RENOVATION_OFFSET_CONTINGENCY_BPS
                    {
                        overhead_bps = 1500;
                        changes.push(
                            "Restored baseline GC overhead to 15.00% for New Construction"
                                .to_string(),
                        );
                    }
                    changes.push(format!(
                        "{}: {}",
                        existing_structure_label(&norm_key),
                        if *in_place {
                            "marked existing in place (excluded from new cost)"
                        } else {
                            "included as new / replacement work"
                        }
                    ));
                    changes.extend(scope_changes);
                    updated = true;
                }
            }
            ChatPatchOp::UpdateScopeOfWork {
                scope_of_work,
                apply_detected_scope,
            } => {
                let clean_sow = scope_of_work.trim().to_string();
                if !clean_sow.is_empty() {
                    spec.scope_of_work = clean_sow.clone();
                    let plan_blob = if !plan_ctx.plan_notes.is_empty() {
                        plan_ctx.plan_notes.as_str()
                    } else {
                        bsum.vision_notes.as_str()
                    };
                    let mut analyzed =
                        analyze_plan_and_scope_of_work(plan_blob, &clean_sow, &bsum.vision_notes);
                    if *apply_detected_scope && analyzed.detected_project_scope == "renovation" {
                        analyzed.scope_auto_applied = true;
                        let mut target_spec = spec.clone();
                        target_spec.project_scope = "renovation".to_string();
                        target_spec.existing_structures =
                            analyzed.detected_existing_structures.clone();
                        let (next_mats, next_labs, next_spec, scope_changes) =
                            apply_project_scope_to_priced_lines(
                                &mats,
                                &labs,
                                &bsum,
                                &loc,
                                &target_spec,
                                plan_ctx.permit_specs.as_ref(),
                                mandatory_fire_sprinkler,
                                resolve_static_baseline_cents,
                                |trade| baseline_for_trade(trade).0,
                            );
                        mats = next_mats;
                        labs = next_labs;
                        spec = next_spec;
                        changes.extend(scope_changes);
                    }
                    // Also add any specialty items explicitly called out in the new Scope of Work
                    let mut extra_comps: Vec<ExtractedComponentSpec> = Vec::new();
                    let mut extra_labs: Vec<ExtractedLaborHint> = Vec::new();
                    apply_scope_of_work_special_items(
                        &clean_sow,
                        bsum.conditioned_sqft,
                        &mut extra_comps,
                        &mut extra_labs,
                    );
                    for ec in extra_comps {
                        let already = mats
                            .iter()
                            .any(|m| m.name.eq_ignore_ascii_case(&ec.name));
                        if !already {
                            let base_c =
                                resolve_static_baseline_cents(&ec.name, &ec.category, &ec.unit)
                                    .max(100);
                            changes.push(format!("Added per Scope of Work: {}", ec.name));
                            mats.push(PricedMaterial {
                                name: ec.name,
                                category: ec.category,
                                specification: ec.specification,
                                quantity: ec.quantity.max(0.01),
                                unit: ec.unit,
                                base_unit_cost_cents: base_c,
                                pricing_source: PricingSource::RegionalBaselineFallback,
                                source_name: "Scope of Work Addition".to_string(),
                                source_url: None,
                                fallback_reason: None,
                                low_unit_cost_cents: None,
                                high_unit_cost_cents: None,
                                retailer_quotes: Vec::new(),
                                search_model_used: None,
                                static_baseline_cents: base_c,
                            });
                        }
                    }
                    for el in extra_labs {
                        let already = labs
                            .iter()
                            .any(|l| l.trade.eq_ignore_ascii_case(&el.trade));
                        if !already {
                            let rate_c = baseline_for_trade(&el.trade).0.max(2000);
                            labs.push(PricedLabor {
                                trade: el.trade,
                                hours: el.hours.max(1.0),
                                base_hourly_rate_cents: rate_c,
                                pricing_source: PricingSource::RegionalBaselineFallback,
                                source_name: "Scope of Work Addition".to_string(),
                                source_url: None,
                                fallback_reason: None,
                            });
                        }
                    }
                    scope_analysis = Some(analyzed);
                    changes.push("Updated Scope of Work & reconciled against architectural plan".to_string());
                    updated = true;
                }
            }
            ChatPatchOp::SetOverheadPct { overhead_pct } => {
                let clamped = overhead_pct.clamp(0.0, 50.0);
                let next_bps = (clamped * 100.0).round() as i64;
                if next_bps != overhead_bps {
                    overhead_bps = next_bps;
                    changes.push(format!("Updated GC Overhead & Contingency to {clamped:.2}%"));
                    updated = true;
                }
            }
            ChatPatchOp::SetCurrency { currency_code } => {
                let code = currency_code.trim().to_ascii_uppercase();
                let supported = list_supported_currencies();
                if supported.iter().any(|c| c.code == code) {
                    let regeo =
                        geocode_location(&loc.display_name, &code, Some(settings), None, false)
                            .await;
                    loc.currency_code = regeo.currency_code.clone();
                    loc.fx_rate_from_usd = regeo.fx_rate_from_usd;
                    loc.fx_source = regeo.fx_source;
                    spec.display_currency = loc.currency_code.clone();
                    changes.push(format!(
                        "Switched display currency to {} (1 USD = {:.4} {})",
                        loc.currency_code, loc.fx_rate_from_usd, loc.currency_code
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::SetLocation { location_query } => {
                let q = location_query.trim();
                if !q.is_empty() {
                    let regeo =
                        geocode_location(q, &spec.display_currency, Some(settings), None, false)
                            .await;
                    loc = regeo;
                    spec.display_currency = loc.currency_code.clone();
                    changes.push(format!(
                        "Updated property location to {} (Mat {:.2}x, Lab {:.2}x, {})",
                        loc.display_name,
                        loc.material_multiplier,
                        loc.labor_multiplier,
                        loc.currency_code
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::SetMultipliers {
                material_multiplier,
                labor_multiplier,
            } => {
                if let Some(m) = material_multiplier {
                    if m.is_finite() && (0.20..=4.0).contains(m) {
                        loc.material_multiplier = round_dp(*m, 4);
                        loc.material_multiplier_bps = (*m * 10_000.0).round() as i64;
                        changes.push(format!("Set regional material multiplier to {:.2}x", *m));
                        updated = true;
                    }
                }
                if let Some(l) = labor_multiplier {
                    if l.is_finite() && (0.20..=4.0).contains(l) {
                        loc.labor_multiplier = round_dp(*l, 4);
                        loc.labor_multiplier_bps = (*l * 10_000.0).round() as i64;
                        changes.push(format!("Set regional labor multiplier to {:.2}x", *l));
                        updated = true;
                    }
                }
            }
            ChatPatchOp::SetActiveTier { tier } => {
                cur_tier = *tier;
                changes.push(format!(
                    "Switched active tier to {}",
                    tier.as_str().to_uppercase()
                ));
                updated = true;
            }
            ChatPatchOp::ScaleAllMaterialsPct { delta_pct } => {
                let clamped = delta_pct.clamp(-80.0, 200.0);
                let factor = (1.0 + clamped / 100.0).max(0.10);
                let lbl = format!("Chat Adjusted ({clamped:+.1}%)");
                for pm in &mut mats {
                    scale_material_prices(pm, factor, &lbl);
                }
                changes.push(format!(
                    "Adjusted all {} material unit prices by {clamped:+.1}%",
                    mats.len()
                ));
                updated = true;
            }
            ChatPatchOp::ScaleAllLaborPct { delta_pct } => {
                let clamped = delta_pct.clamp(-80.0, 200.0);
                let factor = (1.0 + clamped / 100.0).max(0.10);
                for pl in &mut labs {
                    pl.base_hourly_rate_cents =
                        ((pl.base_hourly_rate_cents as f64 * factor).round_ties_even() as i64)
                            .max(100);
                    pl.pricing_source = PricingSource::DeveloperOverride;
                    pl.source_name = format!("Chat Adjusted ({clamped:+.1}%)");
                }
                changes.push(format!(
                    "Adjusted all {} trade labor rates by {clamped:+.1}%",
                    labs.len()
                ));
                updated = true;
            }
            ChatPatchOp::ScaleEstimatePct { delta_pct } => {
                let clamped = delta_pct.clamp(-80.0, 200.0);
                let factor = (1.0 + clamped / 100.0).max(0.10);
                let lbl = format!("Chat Scaled Estimate ({clamped:+.1}%)");
                for pm in &mut mats {
                    scale_material_prices(pm, factor, &lbl);
                }
                for pl in &mut labs {
                    pl.base_hourly_rate_cents =
                        ((pl.base_hourly_rate_cents as f64 * factor).round_ties_even() as i64)
                            .max(100);
                    pl.pricing_source = PricingSource::DeveloperOverride;
                    pl.source_name = lbl.clone();
                }
                changes.push(format!(
                    "Scaled entire estimate (materials & labor) by {clamped:+.1}%"
                ));
                updated = true;
            }
            ChatPatchOp::SetTargetGrandTotal {
                target_grand_total_usd,
            } => {
                if target_grand_total_usd.is_finite() && *target_grand_total_usd >= 500.0 {
                    let preview = build_tiered_estimates(&bsum, &loc, &mats, &labs, overhead_bps);
                    let cur_grand = match cur_tier {
                        TierKey::Low => preview.low.totals.grand_total_usd,
                        TierKey::Medium => preview.medium.totals.grand_total_usd,
                        TierKey::High => preview.high.totals.grand_total_usd,
                    };
                    if cur_grand > 1.0 {
                        let factor = (*target_grand_total_usd / cur_grand).clamp(0.10, 10.0);
                        let lbl = format!("Chat Target Total (${:.0})", target_grand_total_usd);
                        for pm in &mut mats {
                            scale_material_prices(pm, factor, &lbl);
                        }
                        for pl in &mut labs {
                            pl.base_hourly_rate_cents = ((pl.base_hourly_rate_cents as f64
                                * factor)
                                .round_ties_even()
                                as i64)
                                .max(100);
                            pl.pricing_source = PricingSource::DeveloperOverride;
                            pl.source_name = lbl.clone();
                        }
                        changes.push(format!(
                            "Scaled estimate proportionally ({:.2}x) toward target grand total ${:.2} USD",
                            factor, target_grand_total_usd
                        ));
                        updated = true;
                    }
                }
            }
            ChatPatchOp::SetBuildingArea {
                conditioned_sqft,
                footprint_sqft,
                stories,
            } => {
                let old_area = bsum.conditioned_sqft.max(100.0);
                if let Some(st) = stories {
                    bsum.stories = (*st).clamp(1, 20);
                }
                if let Some(cond) = conditioned_sqft {
                    let new_area = round_dp(cond.clamp(120.0, 100_000.0), 1);
                    bsum.conditioned_sqft = new_area;
                    let ratio = (new_area / old_area).clamp(0.15, 8.0);
                    for pm in &mut mats {
                        if !matches!(
                            pm.unit.as_str(),
                            "waterproof_pkg" | "borehole_system" | "solar_prewire" | "allowance"
                        ) {
                            pm.quantity = round_dp((pm.quantity * ratio).max(1.0), 2);
                        }
                    }
                    for pl in &mut labs {
                        pl.hours = round_dp((pl.hours * ratio).max(8.0), 1);
                    }
                }
                if let Some(fp) = footprint_sqft {
                    bsum.footprint_sqft = round_dp(fp.clamp(100.0, 100_000.0), 1);
                } else {
                    bsum.footprint_sqft =
                        round_dp((bsum.conditioned_sqft / (bsum.stories.max(1) as f64)).max(100.0), 1);
                }
                // Maintain Lean 4 dimensional invariant: conditioned <= footprint * stories * 1.10
                let max_cond = bsum.footprint_sqft * (bsum.stories as f64) * 1.10;
                if bsum.conditioned_sqft > max_cond {
                    bsum.footprint_sqft =
                        round_dp((bsum.conditioned_sqft / (bsum.stories.max(1) as f64)).max(100.0), 1);
                }
                changes.push(format!(
                    "Updated building geometry: {:.0} sq ft conditioned, {:.0} sq ft footprint, {} {}",
                    bsum.conditioned_sqft,
                    bsum.footprint_sqft,
                    bsum.stories,
                    if bsum.stories == 1 { "story" } else { "stories" }
                ));
                updated = true;
            }
            ChatPatchOp::SetBuildingInfo {
                building_type,
                dimensions_ft,
                add_rooms,
                remove_rooms,
            } => {
                if let Some(bt) = building_type {
                    if !bt.trim().is_empty() {
                        bsum.building_type = bt.trim().to_string();
                        changes.push(format!("Updated building type to {}", bsum.building_type));
                        updated = true;
                    }
                }
                if let Some(dim) = dimensions_ft {
                    if !dim.trim().is_empty() {
                        bsum.dimensions_ft = dim.trim().to_string();
                        changes.push(format!("Updated dimensions to {}", bsum.dimensions_ft));
                        updated = true;
                    }
                }
                for rm in add_rooms {
                    let clean = rm.trim();
                    if !clean.is_empty()
                        && !bsum.rooms.iter().any(|r| r.eq_ignore_ascii_case(clean))
                    {
                        bsum.rooms.push(clean.to_string());
                        changes.push(format!("Added room to plan schedule: {clean}"));
                        updated = true;
                    }
                }
                for rm in remove_rooms {
                    let needle = rm.trim().to_ascii_lowercase();
                    if !needle.is_empty() && bsum.rooms.len() > 1 {
                        let before = bsum.rooms.len();
                        bsum.rooms
                            .retain(|r| !r.to_ascii_lowercase().contains(&needle));
                        if bsum.rooms.len() < before {
                            changes.push(format!("Removed room matching \"{rm}\""));
                            updated = true;
                        }
                    }
                }
            }
            ChatPatchOp::AddMaterial {
                name,
                category,
                specification,
                quantity,
                unit,
                unit_cost_usd,
                total_cost_usd,
            } => {
                if !name.trim().is_empty() && quantity.is_finite() && *quantity > 0.0 {
                    let canon_cat = normalize_category(category, name);
                    let clean_unit = if unit.trim().is_empty() {
                        "unit".to_string()
                    } else {
                        unit.trim().to_string()
                    };
                    let qty = round_dp(*quantity, 2).max(0.01);
                    let mat_bps = loc.material_multiplier_bps.max(1);
                    let effective_unit_usd = unit_cost_usd
                        .filter(|u| u.is_finite() && *u > 0.0)
                        .or_else(|| {
                            total_cost_usd
                                .filter(|t| t.is_finite() && *t > 0.0)
                                .map(|t| t / qty)
                        });
                    let base_cents = match effective_unit_usd {
                        Some(usd) => {
                            let target_adj_cents =
                                ((usd * 100.0).round_ties_even() as i64).max(1);
                            solve_base_cents_for_adjusted(target_adj_cents, mat_bps)
                        }
                        None => resolve_static_baseline_cents(name, &canon_cat, &clean_unit).max(100),
                    };
                    let clean_name = name.trim().to_string();
                    mats.push(PricedMaterial {
                        name: clean_name.clone(),
                        category: canon_cat,
                        specification: if specification.trim().is_empty() {
                            "Added via Estimate Change Chatbox".to_string()
                        } else {
                            specification.trim().to_string()
                        },
                        quantity: qty,
                        unit: clean_unit.clone(),
                        base_unit_cost_cents: base_cents,
                        pricing_source: if effective_unit_usd.is_some() {
                            PricingSource::DeveloperOverride
                        } else {
                            PricingSource::RegionalBaselineFallback
                        },
                        source_name: if effective_unit_usd.is_some() {
                            "Added via Chat".to_string()
                        } else {
                            "Added via Chat (Regional Baseline)".to_string()
                        },
                        source_url: None,
                        fallback_reason: None,
                        low_unit_cost_cents: None,
                        high_unit_cost_cents: None,
                        retailer_quotes: Vec::new(),
                        search_model_used: None,
                        static_baseline_cents: base_cents,
                    });
                    changes.push(format!("Added material: {clean_name} ({qty} {clean_unit})"));
                    updated = true;
                }
            }
            ChatPatchOp::UpdateMaterial {
                target,
                new_name,
                new_category,
                new_specification,
                new_unit,
                quantity,
                unit_cost_usd,
                total_cost_usd,
                delta_pct,
            } => {
                let mat_bps = loc.material_multiplier_bps.max(1);
                let mut hit_count = 0usize;
                for (i, pm) in mats.iter_mut().enumerate() {
                    if !material_matches_target(i + 1, pm, target) {
                        continue;
                    }
                    let mut touched = false;
                    if let Some(nn) = new_name {
                        if !nn.trim().is_empty() {
                            pm.name = nn.trim().to_string();
                            touched = true;
                        }
                    }
                    if let Some(nc) = new_category {
                        if !nc.trim().is_empty() {
                            pm.category = normalize_category(nc, &pm.name);
                            touched = true;
                        }
                    }
                    if let Some(ns) = new_specification {
                        if !ns.trim().is_empty() {
                            pm.specification = ns.trim().to_string();
                            touched = true;
                        }
                    }
                    if let Some(nu) = new_unit {
                        if !nu.trim().is_empty() {
                            pm.unit = nu.trim().to_string();
                            touched = true;
                        }
                    }
                    if let Some(q) = quantity {
                        if q.is_finite() && *q > 0.0 {
                            pm.quantity = round_dp(*q, 2).max(0.01);
                            touched = true;
                        }
                    }
                    if let Some(tot_usd) = total_cost_usd {
                        if tot_usd.is_finite() && *tot_usd > 0.0 {
                            let target_unit = (*tot_usd / pm.quantity.max(0.01)).max(0.01);
                            set_material_adjusted_unit_usd(pm, target_unit, mat_bps);
                            touched = true;
                        }
                    } else if let Some(usd) = unit_cost_usd {
                        if usd.is_finite() && *usd > 0.0 {
                            set_material_adjusted_unit_usd(pm, *usd, mat_bps);
                            touched = true;
                        }
                    }
                    if let Some(pct) = delta_pct {
                        let factor = (1.0 + pct.clamp(-80.0, 200.0) / 100.0).max(0.10);
                        scale_material_prices(pm, factor, "Updated via Chat");
                        touched = true;
                    }
                    if touched {
                        pm.pricing_source = PricingSource::DeveloperOverride;
                        pm.source_name = "Updated via Chat".to_string();
                        hit_count += 1;
                    }
                }
                if hit_count > 0 {
                    changes.push(format!(
                        "Updated {hit_count} material line(s) matching \"{target}\""
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::RemoveMaterial { target } => {
                let before = mats.len();
                let mut kept = Vec::with_capacity(mats.len());
                let mut removed_names = Vec::new();
                for (i, pm) in mats.into_iter().enumerate() {
                    if material_matches_target(i + 1, &pm, target) {
                        removed_names.push(pm.name);
                    } else {
                        kept.push(pm);
                    }
                }
                if kept.is_empty() && before > 0 {
                    kept.push(PricedMaterial {
                        name: "General Renovation / Misc Construction Allowance".to_string(),
                        category: "interior_finishes".to_string(),
                        specification: "Minimum retained line item for Lean 4 verification"
                            .to_string(),
                        quantity: 1.0,
                        unit: "allowance".to_string(),
                        base_unit_cost_cents: 100_000,
                        pricing_source: PricingSource::RegionalBaselineFallback,
                        source_name: "Minimum Scope Allowance".to_string(),
                        source_url: None,
                        fallback_reason: None,
                        low_unit_cost_cents: None,
                        high_unit_cost_cents: None,
                        retailer_quotes: Vec::new(),
                        search_model_used: None,
                        static_baseline_cents: 100_000,
                    });
                }
                mats = kept;
                if !removed_names.is_empty() {
                    changes.push(format!(
                        "Removed {} material item(s) matching \"{}\"",
                        removed_names.len(),
                        target
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::AddLabor {
                trade,
                hours,
                hourly_rate_usd,
                total_cost_usd,
            } => {
                if !trade.trim().is_empty() && hours.is_finite() && *hours > 0.0 {
                    let hrs = round_dp(*hours, 1).max(0.5);
                    let lab_bps = loc.labor_multiplier_bps.max(1);
                    let eff_rate = hourly_rate_usd
                        .filter(|r| r.is_finite() && *r > 0.0)
                        .or_else(|| {
                            total_cost_usd
                                .filter(|t| t.is_finite() && *t > 0.0)
                                .map(|t| t / hrs)
                        });
                    let base_rate = match eff_rate {
                        Some(usd) => {
                            let target_adj_cents =
                                ((usd * 100.0).round_ties_even() as i64).max(100);
                            solve_base_cents_for_adjusted(target_adj_cents, lab_bps)
                        }
                        None => baseline_for_trade(trade).0.max(2000),
                    };
                    let clean_trade = trade.trim().to_string();
                    labs.push(PricedLabor {
                        trade: clean_trade.clone(),
                        hours: hrs,
                        base_hourly_rate_cents: base_rate,
                        pricing_source: if eff_rate.is_some() {
                            PricingSource::DeveloperOverride
                        } else {
                            PricingSource::RegionalBaselineFallback
                        },
                        source_name: if eff_rate.is_some() {
                            "Added via Chat".to_string()
                        } else {
                            "Added via Chat (Regional Wage Baseline)".to_string()
                        },
                        source_url: None,
                        fallback_reason: None,
                    });
                    changes.push(format!("Added trade labor: {clean_trade} ({hrs:.1} hrs)"));
                    updated = true;
                }
            }
            ChatPatchOp::UpdateLabor {
                target,
                new_trade,
                hours,
                hourly_rate_usd,
                total_cost_usd,
                delta_pct,
            } => {
                let lab_bps = loc.labor_multiplier_bps.max(1);
                let mut hit_count = 0usize;
                for (i, pl) in labs.iter_mut().enumerate() {
                    if !labor_matches_target(i + 1, pl, target) {
                        continue;
                    }
                    let mut touched = false;
                    if let Some(nt) = new_trade {
                        if !nt.trim().is_empty() {
                            pl.trade = nt.trim().to_string();
                            touched = true;
                        }
                    }
                    if let Some(h) = hours {
                        if h.is_finite() && *h > 0.0 {
                            pl.hours = round_dp(*h, 1).max(0.5);
                            touched = true;
                        }
                    }
                    if let Some(tot_usd) = total_cost_usd {
                        if tot_usd.is_finite() && *tot_usd > 0.0 {
                            let target_rate = (*tot_usd / pl.hours.max(0.5)).max(1.0);
                            let target_adj_cents =
                                ((target_rate * 100.0).round_ties_even() as i64).max(100);
                            pl.base_hourly_rate_cents =
                                solve_base_cents_for_adjusted(target_adj_cents, lab_bps);
                            touched = true;
                        }
                    } else if let Some(usd) = hourly_rate_usd {
                        if usd.is_finite() && *usd > 0.0 {
                            let target_adj_cents =
                                ((usd * 100.0).round_ties_even() as i64).max(100);
                            pl.base_hourly_rate_cents =
                                solve_base_cents_for_adjusted(target_adj_cents, lab_bps);
                            touched = true;
                        }
                    }
                    if let Some(pct) = delta_pct {
                        let factor = (1.0 + pct.clamp(-80.0, 200.0) / 100.0).max(0.10);
                        pl.hours = round_dp((pl.hours * factor).max(1.0), 1);
                        touched = true;
                    }
                    if touched {
                        pl.pricing_source = PricingSource::DeveloperOverride;
                        pl.source_name = "Updated via Chat".to_string();
                        hit_count += 1;
                    }
                }
                if hit_count > 0 {
                    changes.push(format!(
                        "Updated {hit_count} labor trade(s) matching \"{target}\""
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::RemoveLabor { target } => {
                let before = labs.len();
                let mut kept = Vec::with_capacity(labs.len());
                let mut removed_count = 0usize;
                for (i, pl) in labs.into_iter().enumerate() {
                    if labor_matches_target(i + 1, &pl, target) {
                        removed_count += 1;
                    } else {
                        kept.push(pl);
                    }
                }
                if kept.is_empty() && before > 0 {
                    kept.push(PricedLabor {
                        trade: "General Renovation Labor".to_string(),
                        hours: 16.0,
                        base_hourly_rate_cents: 5800,
                        pricing_source: PricingSource::RegionalBaselineFallback,
                        source_name: "Minimum Trade Allowance".to_string(),
                        source_url: None,
                        fallback_reason: None,
                    });
                }
                labs = kept;
                if removed_count > 0 {
                    changes.push(format!(
                        "Removed {removed_count} labor trade(s) matching \"{target}\""
                    ));
                    updated = true;
                }
            }
            ChatPatchOp::AddRoomOrFeature {
                feature_name,
                sqft,
                budget_usd,
            } => {
                let (pkg_mats, pkg_labs, maybe_room) = synthesize_feature_package(
                    feature_name,
                    *sqft,
                    *budget_usd,
                    loc.material_multiplier_bps.max(1),
                    loc.labor_multiplier_bps.max(1),
                );
                let mat_cnt = pkg_mats.len();
                let lab_cnt = pkg_labs.len();
                mats.extend(pkg_mats);
                labs.extend(pkg_labs);
                if let Some(rm) = maybe_room {
                    if !bsum.rooms.iter().any(|r| r.eq_ignore_ascii_case(&rm)) {
                        bsum.rooms.push(rm);
                    }
                }
                changes.push(format!(
                    "Added {} package ({} material{}, {} labor trade{})",
                    feature_name,
                    mat_cnt,
                    if mat_cnt == 1 { "" } else { "s" },
                    lab_cnt,
                    if lab_cnt == 1 { "" } else { "s" }
                ));
                updated = true;
            }
        }
    }

    // Reconcile Renovation Scope exclusions against final material categories so Lean 4's
    // renovation_scope_zero_leakage theorem holds truthfully whenever a user explicitly adds
    // new work in a previously excluded category (e.g., adding roofing, sitework, or masonry via chat).
    if spec.project_scope == "renovation" {
        let present_cats: HashSet<&str> = mats.iter().map(|m| m.category.as_str()).collect();
        spec.existing_structures.retain(|k| match k.as_str() {
            "foundation" => !present_cats.contains("foundation"),
            "roof_structure" => !present_cats.contains("roofing"),
            "exterior_shell" => !present_cats.contains("exterior"),
            "windows_doors" => !present_cats.contains("windows_doors"),
            "site_utilities" => !present_cats.contains("sitework"),
            _ => true,
        });
        if present_cats.contains("masonry_concrete")
            && spec.existing_structures.iter().any(|k| k == "foundation")
            && spec
                .existing_structures
                .iter()
                .any(|k| k == "structural_frame")
        {
            spec.existing_structures
                .retain(|k| k != "structural_frame");
        }
        if spec.existing_structures.is_empty() {
            spec.project_scope = "new_build".to_string();
        }
    }

    let recomputed = build_tiered_estimates(&bsum, &loc, &mats, &labs, overhead_bps);
    AppliedChatUpdate {
        tiers: recomputed,
        building_summary: bsum,
        location: loc,
        build_spec_applied: spec,
        scope_analysis,
        active_tier: cur_tier,
        overhead_bps,
        changes_applied: changes,
        updated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_gemini_chat_model_blocks_ssrf_path_traversal() {
        assert_eq!(resolve_safe_gemini_chat_model("gemini-2.5-pro"), "gemini-2.5-pro");
        assert_eq!(
            resolve_safe_gemini_chat_model("../../evil?x=1"),
            default_paid_model("gemini")
        );
        assert_eq!(
            resolve_safe_gemini_chat_model("gemini-2.5-flash@attacker.invalid/pwn"),
            default_paid_model("gemini")
        );
    }

    #[test]
    fn deterministic_parser_handles_renovation_compound_and_item_edits() {
        let ops = parse_deterministic_chat_ops(
            "Switch to renovation mode, set overhead to 10%, and add 400 sqft of hardwood flooring at $8.50",
            None,
        );
        assert_eq!(ops.len(), 3);
        assert!(matches!(
            &ops[0],
            ChatPatchOp::SetProjectScope { scope, existing_structures: Some(es) }
            if scope == "renovation" && es.len() == DEFAULT_RENOVATION_EXISTING_STRUCTURES.len()
        ));
        assert!(matches!(
            &ops[1],
            ChatPatchOp::SetOverheadPct { overhead_pct } if (*overhead_pct - 10.0).abs() < 0.01
        ));
        assert!(matches!(
            &ops[2],
            ChatPatchOp::AddMaterial { quantity, unit_cost_usd: Some(8.5), .. }
            if (*quantity - 400.0).abs() < 0.01
        ));

        let ops2 = parse_deterministic_chat_ops(
            "remove roofing; reduce electrical labor by 20%; switch currency to GBP",
            None,
        );
        assert_eq!(ops2.len(), 3);
        assert!(matches!(&ops2[0], ChatPatchOp::RemoveMaterial { target } if target == "roofing"));
        assert!(matches!(
            &ops2[1],
            ChatPatchOp::UpdateLabor { delta_pct: Some(p), .. } if (*p + 20.0).abs() < 0.01
        ));
        assert!(matches!(&ops2[2], ChatPatchOp::SetCurrency { currency_code } if currency_code == "GBP"));
    }

    #[test]
    fn deterministic_parser_handles_multi_remove_direct_totals_features_and_scope_of_work() {
        // Multi-item remove list carries leading verb across commas & 'and'
        let multi = parse_deterministic_chat_ops("remove foundation, framing, and roofing", None);
        assert_eq!(multi.len(), 3);
        assert!(matches!(&multi[0], ChatPatchOp::RemoveMaterial { target } if target == "foundation"));
        assert!(matches!(&multi[1], ChatPatchOp::RemoveMaterial { target } if target == "framing"));
        assert!(matches!(&multi[2], ChatPatchOp::RemoveMaterial { target } if target == "roofing"));

        // Direct line total + target grand total + room/feature addition + rename + location
        let edits = parse_deterministic_chat_ops(
            "set kitchen cabinets total to $18,000; rename mat-1 to Custom Quartz; add a new bathroom; target grand total $280k; change location to Miami, FL",
            None,
        );
        assert_eq!(edits.len(), 5);
        assert!(matches!(
            &edits[0],
            ChatPatchOp::UpdateMaterial { target, total_cost_usd: Some(t), .. }
            if target == "kitchen cabinets" && (*t - 18_000.0).abs() < 0.01
        ));
        assert!(matches!(
            &edits[1],
            ChatPatchOp::UpdateMaterial { target, new_name: Some(n), .. }
            if target == "mat-1" && n == "Custom Quartz"
        ));
        assert!(matches!(
            &edits[2],
            ChatPatchOp::AddRoomOrFeature { feature_name, .. }
            if feature_name.contains("Bathroom")
        ));
        assert!(matches!(
            &edits[3],
            ChatPatchOp::SetTargetGrandTotal { target_grand_total_usd }
            if (*target_grand_total_usd - 280_000.0).abs() < 0.01
        ));
        assert!(matches!(
            &edits[4],
            ChatPatchOp::SetLocation { location_query }
            if location_query == "Miami, FL"
        ));

        // Scope of Work update via chat
        let sow = parse_deterministic_chat_ops(
            "Scope of Work: Interior kitchen and 2 bath remodel, keep existing foundation, framing, roof and siding, add 250 sqft deck",
            None,
        );
        assert_eq!(sow.len(), 1);
        assert!(matches!(
            &sow[0],
            ChatPatchOp::UpdateScopeOfWork { apply_detected_scope: true, .. }
        ));
    }

    #[tokio::test]
    async fn apply_chat_ops_covers_direct_totals_removals_additions_scope_and_lean_invariants() {
        use crate::schemas::{TierEstimate, ValidationResult};

        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "gazetteer".into(),
            material_multiplier: 1.0,
            material_multiplier_bps: 10000,
            labor_multiplier: 1.0,
            labor_multiplier_bps: 10000,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1200.0,
            conditioned_sqft: 2200.0,
            dimensions_ft: "40 x 30".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: "Existing 2-story house".into(),
            detected_address: None,
        };
        let mats = vec![
            PricedMaterial {
                name: "Concrete Foundation & Slab".into(),
                category: "foundation".into(),
                specification: "4000 PSI".into(),
                quantity: 50.0,
                unit: "cu_yd".into(),
                base_unit_cost_cents: 18_000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: Vec::new(),
                search_model_used: None,
                static_baseline_cents: 18_000,
            },
            PricedMaterial {
                name: "Kitchen Cabinetry & Quartz Countertops".into(),
                category: "interior_finishes".into(),
                specification: "Shaker".into(),
                quantity: 10.0,
                unit: "unit".into(),
                base_unit_cost_cents: 120_000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: Vec::new(),
                search_model_used: None,
                static_baseline_cents: 120_000,
            },
            PricedMaterial {
                name: "Architectural Asphalt Shingle Roof".into(),
                category: "roofing".into(),
                specification: "30-yr".into(),
                quantity: 22.0,
                unit: "roof_square".into(),
                base_unit_cost_cents: 35_000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: Vec::new(),
                search_model_used: None,
                static_baseline_cents: 35_000,
            },
        ];
        let labs = vec![
            PricedLabor {
                trade: "Electrical Rough-In & Trim".into(),
                hours: 100.0,
                base_hourly_rate_cents: 7500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
            },
            PricedLabor {
                trade: "Interior Cabinetry & Trim".into(),
                hours: 120.0,
                base_hourly_rate_cents: 6500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
            },
        ];
        let calc = build_tiered_estimates(&bs, &loc, &mats, &labs, 1500);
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
                description: String::new(),
                materials: calc.low.materials,
                labor: calc.low.labor,
                totals: calc.low.totals,
                lean_validation: dummy_val.clone(),
            },
            medium: TierEstimate {
                tier: TierKey::Medium,
                label: "Medium".into(),
                description: String::new(),
                materials: calc.medium.materials,
                labor: calc.medium.labor,
                totals: calc.medium.totals,
                lean_validation: dummy_val.clone(),
            },
            high: TierEstimate {
                tier: TierKey::High,
                label: "High".into(),
                description: String::new(),
                materials: calc.high.materials,
                labor: calc.high.labor,
                totals: calc.high.totals,
                lean_validation: dummy_val,
            },
        };

        let settings = Settings::from_env();
        let ctx = ChatPlanContext::default();
        let ops = parse_deterministic_chat_ops(
            "remove foundation and roofing; set kitchen cabinetry total to $18,000; add a new bathroom; add 15 recessed lights at $125; set electrical rate to $90/hr",
            None,
        );
        let res = apply_chat_ops_to_estimate(
            &ops,
            &bs,
            &loc,
            &tiers,
            TierKey::Medium,
            None,
            &ctx,
            false,
            &settings,
        )
        .await;
        assert!(res.updated);
        // Foundation and roofing removed
        assert!(!res.tiers.medium.materials.iter().any(|m| m.category == "foundation"));
        assert!(!res.tiers.medium.materials.iter().any(|m| m.category == "roofing"));
        // Kitchen cabinetry total updated to ~$18,000
        let cab = res
            .tiers
            .medium
            .materials
            .iter()
            .find(|m| m.name.contains("Kitchen Cabinetry"))
            .expect("kitchen cabinetry retained");
        assert!((cab.adjusted_total_usd - 18_000.0).abs() < 2.0);
        // New bathroom + recessed lights added
        assert!(res.tiers.medium.materials.iter().any(|m| m.name.contains("Bathroom")));
        assert!(res.tiers.medium.materials.iter().any(|m| m.name.contains("Recessed Lights")));
        assert!(res.building_summary.rooms.iter().any(|r| r.contains("Bathroom")));
        // Electrical rate updated to $90/hr
        let elec = res
            .tiers
            .medium
            .labor
            .iter()
            .find(|l| l.trade.contains("Electrical"))
            .expect("electrical trade");
        assert!((elec.adjusted_hourly_rate_usd - 90.0).abs() < 0.05);
        // Strict Low <= Medium <= High ordering preserved for Lean 4
        assert!(res.tiers.low.totals.grand_total_cents <= res.tiers.medium.totals.grand_total_cents);
        assert!(res.tiers.medium.totals.grand_total_cents <= res.tiers.high.totals.grand_total_cents);
    }
}
