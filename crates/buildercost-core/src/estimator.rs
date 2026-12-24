use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::schemas::{
    BuildingSummary, EstimateTotals, LaborLineItem, LeanComponentInput, LeanEstimateInput,
    LeanLaborInput, LocationResponse, MaterialLineItem, PricingSource, PricingSummary,
    RetailerQuote, TierKey,
};

pub fn round_ties_even(val: f64) -> f64 {
    val.round_ties_even()
}

pub fn round_dp(val: f64, decimals: u32) -> f64 {
    let factor = 10_f64.powi(decimals as i32);
    let scaled = (val * factor).round_ties_even();
    let res = scaled / factor;
    if res == 0.0 { 0.0 } else { res }
}

pub fn tier_metadata(tier: TierKey) -> (&'static str, &'static str) {
    match tier {
        TierKey::Low => (
            "Low — Economy / Builder Grade",
            "Value-engineered contractor-grade materials from volume suppliers (Home Depot / Lowe's economy line).",
        ),
        TierKey::Medium => (
            "Medium — Standard / Mid-Range",
            "National retail standard-spec building materials (mid-tier Home Depot / Lowe's / Menards pricing).",
        ),
        TierKey::High => (
            "High — Premium / Custom Architectural",
            "Upgraded architectural-grade finishes, high-efficiency MEP systems, and custom installation craftsmanship.",
        ),
    }
}

/// Category-calibrated Economy (Low) vs. Premium (High) material quality multipliers.
pub fn category_tier_spreads(category: &str) -> (f64, f64) {
    match category {
        "foundation" => (0.88, 1.22),
        "masonry_concrete" => (0.84, 1.30),
        "framing" => (0.84, 1.28),
        "roofing" => (0.76, 1.48),
        "ceiling" => (0.74, 1.54),
        "exterior" => (0.74, 1.52),
        "windows_doors" => (0.72, 1.56),
        "plumbing" => (0.75, 1.48),
        "electrical" => (0.78, 1.42),
        "hvac" => (0.78, 1.46),
        "interior_finishes" => (0.68, 1.62),
        "insulation" => (0.80, 1.38),
        "sitework" => (0.85, 1.26),
        "permits_approvals" => (0.82, 1.35),
        "debris_waste" => (0.80, 1.38),
        _ => (0.80, 1.35),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PricedMaterial {
    pub name: String,
    pub category: String,
    pub specification: String,
    pub quantity: f64,
    pub unit: String,
    pub base_unit_cost_cents: i64,
    pub pricing_source: PricingSource,
    pub source_name: String,
    pub source_url: Option<String>,
    pub fallback_reason: Option<String>,
    pub low_unit_cost_cents: Option<i64>,
    pub high_unit_cost_cents: Option<i64>,
    pub retailer_quotes: Vec<RetailerQuote>,
    pub search_model_used: Option<String>,
    pub static_baseline_cents: i64,
}

impl PricedMaterial {
    /// Return strictly ordered (low, medium, high) base unit cost in cents.
    pub fn resolved_tier_cents(&self) -> (i64, i64, i64) {
        let med = self.base_unit_cost_cents.max(1);
        let (low_f, high_f) = category_tier_spreads(&self.category);
        let mut low = match self.low_unit_cost_cents {
            Some(v) if v > 0 => v.max(1),
            _ => ((med as f64 * low_f).round_ties_even() as i64).max(1),
        };
        let mut high = match self.high_unit_cost_cents {
            Some(v) if v > 0 => v.max(1),
            _ => ((med as f64 * high_f).round_ties_even() as i64).max(med),
        };
        low = low.min(med);
        high = high.max(med);
        (low, med, high)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PricedLabor {
    pub trade: String,
    pub hours: f64,
    pub base_hourly_rate_cents: i64,
    pub pricing_source: PricingSource,
    pub source_name: String,
    pub source_url: Option<String>,
    pub fallback_reason: Option<String>,
}

/// Exact half-up multiplication: (qty_milli * unit_cost_cents + 500) // 1000.
pub fn round_milli(qty_milli: i64, unit_cost_cents: i64) -> i64 {
    let q = qty_milli as i128;
    let u = unit_cost_cents as i128;
    ((q * u + 500) / 1000) as i64
}

/// Exact half-up basis-point scaling: (amount_cents * bps + 5000) // 10000.
pub fn round_bps(amount_cents: i64, bps: i64) -> i64 {
    let a = amount_cents as i128;
    let b = bps as i128;
    ((a * b + 5000) / 10000) as i64
}

/// Convert a positive FX rate (local per 1 USD) into exact integer micros for Lean 4 verification.
pub fn fx_to_micros(fx_rate: f64) -> i64 {
    let clean = if fx_rate.is_finite() && fx_rate > 0.0 {
        fx_rate
    } else {
        1.0
    };
    ((clean * 1_000_000.0).round_ties_even() as i64).max(1)
}

/// Exact half-up micro-unit FX conversion matching Lean 4 `BuilderCost.roundMicros`:
/// `(amount_cents * fx_micros + 500000) / 1000000`.
pub fn round_micros(amount_cents: i64, fx_micros: i64) -> i64 {
    let a = amount_cents as i128;
    let f = fx_micros.max(1) as i128;
    ((a * f + 500_000) / 1_000_000) as i64
}

pub fn to_milli(val: f64) -> i64 {
    ((val * 1000.0).round_ties_even() as i64).max(1)
}

/// Find exact integer base_cents >= 1 whose round_bps(base_cents, multiplier_bps) best matches target.
pub fn solve_base_cents_for_adjusted(target_adjusted_cents: i64, multiplier_bps: i64) -> i64 {
    let target = target_adjusted_cents.max(1);
    let bps = multiplier_bps.max(1);
    let approx = (((target as f64) * 10000.0) / (bps as f64)).round_ties_even() as i64;
    let approx = approx.max(1);
    let mut best_base = approx;
    let mut best_err = (round_bps(approx, bps) - target).abs();
    let lo = (approx - 3).max(1);
    let hi = approx + 3;
    for cand in lo..=hi {
        let err = (round_bps(cand, bps) - target).abs();
        if err < best_err {
            best_err = err;
            best_base = cand;
        }
    }
    best_base
}

pub fn labor_hours_factor_for_tier(trade: &str, tier: TierKey) -> f64 {
    if tier == TierKey::Medium {
        return 1.0;
    }
    let lower = trade.to_ascii_lowercase();
    let is_finish = ["drywall", "paint", "finish", "trim", "interior", "floor", "tile"]
        .iter()
        .any(|k| lower.contains(k));
    let is_mep_or_roof = [
        "electrical",
        "plumbing",
        "hvac",
        "mechanical",
        "roof",
        "siding",
        "exterior",
    ]
    .iter()
    .any(|k| lower.contains(k));

    if tier == TierKey::Low {
        if is_finish { 0.94 } else { 1.0 }
    } else if is_finish {
        1.12
    } else if is_mep_or_roof {
        1.05
    } else {
        1.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ComputedEstimate {
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub pricing_summary: PricingSummary,
    pub lean_input: LeanEstimateInput,
}

pub fn try_build_estimate_calculation(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    priced_materials: &[PricedMaterial],
    priced_labor: &[PricedLabor],
    overhead_bps: i64,
    tier: TierKey,
) -> Result<ComputedEstimate, String> {
    if !(0..=5000).contains(&overhead_bps) {
        return Err(format!("overhead_bps must be in 0..=5000, got {overhead_bps}"));
    }
    let mat_bps = location.material_multiplier_bps;
    let lab_bps = location.labor_multiplier_bps;

    let mut material_items = Vec::with_capacity(priced_materials.len());
    let mut lean_components = Vec::with_capacity(priced_materials.len());
    let mut material_base_total_cents: i64 = 0;
    let mut material_adjusted_total_cents: i64 = 0;

    let mut live_api_count: usize = 0;
    let mut live_web_count: usize = 0;
    let mut fallback_count: usize = 0;
    let mut retailer_quotes_count: usize = 0;
    let mut search_model_used: Option<String> = None;

    for (i, pm) in priced_materials.iter().enumerate() {
        let idx = i + 1;
        let qty_milli = to_milli(pm.quantity);
        let (low_base_cents, med_base_cents, high_base_cents) = pm.resolved_tier_cents();

        let base_unit_cents = match tier {
            TierKey::Low => low_base_cents,
            TierKey::High => high_base_cents,
            TierKey::Medium => med_base_cents,
        };

        let adj_unit_cents = round_bps(base_unit_cents, mat_bps);
        let line_base_cents = round_milli(qty_milli, base_unit_cents);
        let line_adj_cents = round_milli(qty_milli, adj_unit_cents);

        let low_adj_unit_cents = round_bps(low_base_cents, mat_bps);
        let high_adj_unit_cents = round_bps(high_base_cents, mat_bps);
        let low_line_adj_cents = round_milli(qty_milli, low_adj_unit_cents);
        let high_line_adj_cents = round_milli(qty_milli, high_adj_unit_cents);

        material_base_total_cents += line_base_cents;
        material_adjusted_total_cents += line_adj_cents;

        match pm.pricing_source {
            PricingSource::LiveApi => live_api_count += 1,
            PricingSource::LiveWeb => live_web_count += 1,
            PricingSource::RegionalBaselineFallback | PricingSource::DeveloperOverride => {
                fallback_count += 1;
            }
        }

        retailer_quotes_count += pm.retailer_quotes.len();
        if search_model_used.is_none() {
            if let Some(ref m) = pm.search_model_used {
                if !m.is_empty() {
                    search_model_used = Some(m.clone());
                }
            }
        }

        material_items.push(MaterialLineItem {
            id: format!("mat-{idx}"),
            name: pm.name.clone(),
            category: pm.category.clone(),
            specification: pm.specification.clone(),
            quantity: round_dp(qty_milli as f64 / 1000.0, 3),
            qty_milli,
            unit: pm.unit.clone(),
            base_unit_cost_usd: round_dp(base_unit_cents as f64 / 100.0, 2),
            base_unit_cost_cents: base_unit_cents,
            adjusted_unit_cost_usd: round_dp(adj_unit_cents as f64 / 100.0, 2),
            adjusted_unit_cost_cents: adj_unit_cents,
            adjusted_total_usd: round_dp(line_adj_cents as f64 / 100.0, 2),
            adjusted_total_cents: line_adj_cents,
            low_unit_cost_usd: round_dp(low_adj_unit_cents as f64 / 100.0, 2),
            low_unit_cost_cents: low_adj_unit_cents,
            high_unit_cost_usd: round_dp(high_adj_unit_cents as f64 / 100.0, 2),
            high_unit_cost_cents: high_adj_unit_cents,
            low_total_usd: round_dp(low_line_adj_cents as f64 / 100.0, 2),
            low_total_cents: low_line_adj_cents,
            high_total_usd: round_dp(high_line_adj_cents as f64 / 100.0, 2),
            high_total_cents: high_line_adj_cents,
            retailer_quotes: pm.retailer_quotes.clone(),
            pricing_source: pm.pricing_source,
            source_name: pm.source_name.clone(),
            source_url: pm.source_url.clone(),
            fallback_reason: pm.fallback_reason.clone(),
        });

        lean_components.push(LeanComponentInput {
            name: pm.name.clone(),
            category: pm.category.clone(),
            unit: pm.unit.clone(),
            qty_milli,
            base_unit_cost_cents: base_unit_cents,
            adjusted_unit_cost_cents: adj_unit_cents,
            adjusted_total_cents: line_adj_cents,
        });
    }

    let mut labor_items = Vec::with_capacity(priced_labor.len());
    let mut lean_labor = Vec::with_capacity(priced_labor.len());
    let mut labor_base_total_cents: i64 = 0;
    let mut labor_adjusted_total_cents: i64 = 0;

    for (i, pl) in priced_labor.iter().enumerate() {
        let idx = i + 1;
        let hours_scaled = pl.hours * labor_hours_factor_for_tier(&pl.trade, tier);
        let hours_milli = to_milli(hours_scaled);
        let base_rate_cents = pl.base_hourly_rate_cents.max(1);
        let adj_rate_cents = round_bps(base_rate_cents, lab_bps);
        let line_base_cents = round_milli(hours_milli, base_rate_cents);
        let line_adj_cents = round_milli(hours_milli, adj_rate_cents);

        labor_base_total_cents += line_base_cents;
        labor_adjusted_total_cents += line_adj_cents;

        match pl.pricing_source {
            PricingSource::LiveApi => live_api_count += 1,
            PricingSource::LiveWeb => live_web_count += 1,
            PricingSource::RegionalBaselineFallback | PricingSource::DeveloperOverride => {
                fallback_count += 1;
            }
        }

        labor_items.push(LaborLineItem {
            id: format!("lab-{idx}"),
            trade: pl.trade.clone(),
            hours: round_dp(hours_milli as f64 / 1000.0, 3),
            hours_milli,
            base_hourly_rate_usd: round_dp(base_rate_cents as f64 / 100.0, 2),
            base_hourly_rate_cents: base_rate_cents,
            adjusted_hourly_rate_usd: round_dp(adj_rate_cents as f64 / 100.0, 2),
            adjusted_hourly_rate_cents: adj_rate_cents,
            adjusted_total_usd: round_dp(line_adj_cents as f64 / 100.0, 2),
            adjusted_total_cents: line_adj_cents,
            pricing_source: pl.pricing_source,
            source_name: pl.source_name.clone(),
            source_url: pl.source_url.clone(),
            fallback_reason: pl.fallback_reason.clone(),
        });

        lean_labor.push(LeanLaborInput {
            trade: pl.trade.clone(),
            hours_milli,
            base_hourly_rate_cents: base_rate_cents,
            adjusted_hourly_rate_cents: adj_rate_cents,
            adjusted_total_cents: line_adj_cents,
        });
    }

    let subtotal_adjusted_cents = material_adjusted_total_cents + labor_adjusted_total_cents;
    let overhead_cents = round_bps(subtotal_adjusted_cents, overhead_bps);
    let grand_total_cents = subtotal_adjusted_cents + overhead_cents;
    let grand_total_usd = round_dp(grand_total_cents as f64 / 100.0, 2);
    let fx_micros = fx_to_micros(location.fx_rate_from_usd);
    let grand_total_local_cents = round_micros(grand_total_cents, fx_micros);
    let grand_total_local = round_dp(grand_total_local_cents as f64 / 100.0, 2);

    let totals = EstimateTotals {
        material_base_total_cents,
        material_adjusted_total_cents,
        labor_base_total_cents,
        labor_adjusted_total_cents,
        subtotal_adjusted_cents,
        overhead_bps,
        overhead_cents,
        grand_total_cents,
        material_adjusted_total_usd: round_dp(material_adjusted_total_cents as f64 / 100.0, 2),
        labor_adjusted_total_usd: round_dp(labor_adjusted_total_cents as f64 / 100.0, 2),
        subtotal_adjusted_usd: round_dp(subtotal_adjusted_cents as f64 / 100.0, 2),
        overhead_usd: round_dp(overhead_cents as f64 / 100.0, 2),
        grand_total_usd,
        grand_total_local_currency: grand_total_local,
        currency_code: location.currency_code.clone(),
    };

    let pricing_summary = PricingSummary {
        live_api_count,
        live_web_count,
        fallback_count,
        retailer_quotes_count,
        search_model_used,
    };

    let footprint_milli = to_milli(building_summary.footprint_sqft);
    let conditioned_milli = to_milli(building_summary.conditioned_sqft);

    let lean_input = LeanEstimateInput {
        footprint_sqft_milli: footprint_milli,
        conditioned_sqft_milli: conditioned_milli,
        stories: building_summary.stories,
        material_multiplier_bps: mat_bps,
        labor_multiplier_bps: lab_bps,
        overhead_bps,
        material_adjusted_total_cents,
        labor_adjusted_total_cents,
        subtotal_adjusted_cents,
        overhead_cents,
        grand_total_cents,
        components: lean_components,
        labor: lean_labor,
    };

    Ok(ComputedEstimate {
        materials: material_items,
        labor: labor_items,
        totals,
        pricing_summary,
        lean_input,
    })
}

pub fn build_estimate_calculation(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    priced_materials: &[PricedMaterial],
    priced_labor: &[PricedLabor],
    overhead_bps: i64,
    tier: TierKey,
) -> ComputedEstimate {
    try_build_estimate_calculation(
        building_summary,
        location,
        priced_materials,
        priced_labor,
        overhead_bps,
        tier,
    )
    .unwrap_or_else(|msg| panic!("{msg}"))
}

pub fn build_tiered_estimates(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    priced_materials: &[PricedMaterial],
    priced_labor: &[PricedLabor],
    overhead_bps: i64,
) -> TieredEstimatesMap {
    TieredEstimatesMap {
        low: build_estimate_calculation(
            building_summary,
            location,
            priced_materials,
            priced_labor,
            overhead_bps,
            TierKey::Low,
        ),
        medium: build_estimate_calculation(
            building_summary,
            location,
            priced_materials,
            priced_labor,
            overhead_bps,
            TierKey::Medium,
        ),
        high: build_estimate_calculation(
            building_summary,
            location,
            priced_materials,
            priced_labor,
            overhead_bps,
            TierKey::High,
        ),
    }
}

#[derive(Debug, Clone)]
pub struct TieredEstimatesMap {
    pub low: ComputedEstimate,
    pub medium: ComputedEstimate,
    pub high: ComputedEstimate,
}

impl TieredEstimatesMap {
    pub fn get(&self, tier: TierKey) -> &ComputedEstimate {
        match tier {
            TierKey::Low => &self.low,
            TierKey::Medium => &self.medium,
            TierKey::High => &self.high,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RlPriceCorrection {
    pub name: String,
    pub category: String,
    pub unit: String,
    pub country_code: String,
    pub actual_unit_usd: f64,
    pub static_baseline_usd: f64,
}

#[derive(Debug, Clone)]
pub struct RecalculatedTiersResult {
    pub tiers: TieredEstimatesMap,
    pub overrides_applied: usize,
    pub rl_corrections: Vec<RlPriceCorrection>,
}

pub struct ExistingTierLines<'a> {
    pub low_materials: &'a [MaterialLineItem],
    pub low_labor: &'a [LaborLineItem],
    pub medium_materials: &'a [MaterialLineItem],
    pub medium_labor: &'a [LaborLineItem],
    pub high_materials: &'a [MaterialLineItem],
    pub high_labor: &'a [LaborLineItem],
}

/// Apply developer price/quantity edits cleanly across Low/Medium/High tiers with exact integer-cent Lean 4 math.
pub fn recalculate_tiered_estimates_from_overrides(
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    existing_tiers: &ExistingTierLines<'_>,
    active_tier: TierKey,
    overhead_bps: i64,
    material_overrides: &HashMap<String, (Option<f64>, Option<f64>)>,
    labor_overrides: &HashMap<String, (Option<f64>, Option<f64>)>,
) -> RecalculatedTiersResult {
    let mat_bps = location.material_multiplier_bps.max(1);
    let lab_bps = location.labor_multiplier_bps.max(1);

    let low_mats: HashMap<&str, &MaterialLineItem> = existing_tiers
        .low_materials
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();
    let high_mats: HashMap<&str, &MaterialLineItem> = existing_tiers
        .high_materials
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();

    let mut overrides_applied: usize = 0;
    let mut rl_corrections: Vec<RlPriceCorrection> = Vec::new();
    let mut priced_materials: Vec<PricedMaterial> =
        Vec::with_capacity(existing_tiers.medium_materials.len());

    for m_med in existing_tiers.medium_materials {
        let m_low = low_mats.get(m_med.id.as_str()).copied().unwrap_or(m_med);
        let m_high = high_mats.get(m_med.id.as_str()).copied().unwrap_or(m_med);

        let mut low_b = m_low.base_unit_cost_cents.max(1);
        let mut med_b = m_med.base_unit_cost_cents.max(1);
        let mut high_b = m_high.base_unit_cost_cents.max(1);
        let mut qty = m_med.quantity;
        let mut pricing_source = m_med.pricing_source;
        let mut source_name = m_med.source_name.clone();
        let mut source_url = m_med.source_url.clone();
        let mut fallback_reason = m_med.fallback_reason.clone();

        if let Some(&(new_qty_opt, new_adj_usd_opt)) = material_overrides.get(&m_med.id) {
            let mut changed = false;
            if let Some(new_qty) = new_qty_opt {
                if (new_qty - qty).abs() > 1e-6 {
                    qty = new_qty.max(0.001);
                    changed = true;
                }
            }
            if let Some(new_adj_usd) = new_adj_usd_opt {
                if new_adj_usd > 0.0 {
                    let target_adj_cents = ((new_adj_usd * 100.0).round_ties_even() as i64).max(1);
                    let solved_base = solve_base_cents_for_adjusted(target_adj_cents, mat_bps);
                    let cur_active_adj = match active_tier {
                        TierKey::Low => m_low.adjusted_unit_cost_cents,
                        TierKey::High => m_high.adjusted_unit_cost_cents,
                        TierKey::Medium => m_med.adjusted_unit_cost_cents,
                    };
                    if (target_adj_cents - cur_active_adj).abs() >= 1 {
                        match active_tier {
                            TierKey::Medium => {
                                let low_ratio = if med_b > 0 {
                                    low_b as f64 / med_b as f64
                                } else {
                                    0.85
                                };
                                let high_ratio = if med_b > 0 {
                                    high_b as f64 / med_b as f64
                                } else {
                                    1.25
                                };
                                med_b = solved_base;
                                low_b = ((med_b as f64 * low_ratio).round_ties_even() as i64)
                                    .min(med_b)
                                    .max(1);
                                high_b = ((med_b as f64 * high_ratio).round_ties_even() as i64)
                                    .max(med_b);
                            }
                            TierKey::Low => {
                                low_b = solved_base;
                                med_b = med_b.max(low_b);
                                high_b = high_b.max(med_b);
                            }
                            TierKey::High => {
                                high_b = solved_base;
                                med_b = med_b.min(high_b);
                                low_b = low_b.min(med_b);
                            }
                        }
                        changed = true;
                        rl_corrections.push(RlPriceCorrection {
                            name: m_med.name.clone(),
                            category: m_med.category.clone(),
                            unit: m_med.unit.clone(),
                            country_code: location.country_code.clone(),
                            actual_unit_usd: round_dp(solved_base as f64 / 100.0, 2),
                            static_baseline_usd: round_dp(
                                m_med.base_unit_cost_cents.max(1) as f64 / 100.0,
                                2,
                            ),
                        });
                    }
                }
            }
            if changed {
                overrides_applied += 1;
                pricing_source = PricingSource::DeveloperOverride;
                source_name = "Developer Edited Price".to_string();
                source_url = None;
                fallback_reason = None;
            }
        }

        // Ensure strict monotonic Low <= Medium <= High ordering for Lean 4 tier ordering theorem
        low_b = low_b.max(1);
        med_b = med_b.max(low_b);
        high_b = high_b.max(med_b);

        priced_materials.push(PricedMaterial {
            name: m_med.name.clone(),
            category: m_med.category.clone(),
            specification: m_med.specification.clone(),
            quantity: qty,
            unit: m_med.unit.clone(),
            base_unit_cost_cents: med_b,
            pricing_source,
            source_name,
            source_url,
            fallback_reason,
            low_unit_cost_cents: Some(low_b),
            high_unit_cost_cents: Some(high_b),
            retailer_quotes: m_med.retailer_quotes.clone(),
            search_model_used: None,
            static_baseline_cents: 0,
        });
    }

    let low_labs: HashMap<&str, &LaborLineItem> = existing_tiers
        .low_labor
        .iter()
        .map(|l| (l.id.as_str(), l))
        .collect();
    let high_labs: HashMap<&str, &LaborLineItem> = existing_tiers
        .high_labor
        .iter()
        .map(|l| (l.id.as_str(), l))
        .collect();

    let mut priced_labor: Vec<PricedLabor> = Vec::with_capacity(existing_tiers.medium_labor.len());
    for l_med in existing_tiers.medium_labor {
        let l_cur = match active_tier {
            TierKey::Low => low_labs.get(l_med.id.as_str()).copied().unwrap_or(l_med),
            TierKey::High => high_labs.get(l_med.id.as_str()).copied().unwrap_or(l_med),
            TierKey::Medium => l_med,
        };
        let mut base_rate_cents = l_med.base_hourly_rate_cents.max(1);
        let mut base_hours = l_med.hours;
        let mut pricing_source = l_med.pricing_source;
        let mut source_name = l_med.source_name.clone();
        let mut source_url = l_med.source_url.clone();
        let mut fallback_reason = l_med.fallback_reason.clone();

        if let Some(&(new_hours_opt, new_adj_rate_opt)) = labor_overrides.get(&l_med.id) {
            let mut changed = false;
            if let Some(new_hours) = new_hours_opt {
                if (new_hours - l_cur.hours).abs() > 1e-4 {
                    let mut factor = labor_hours_factor_for_tier(&l_med.trade, active_tier);
                    if factor == 0.0 {
                        factor = 1.0;
                    }
                    base_hours = (new_hours / factor).max(0.1);
                    changed = true;
                }
            }
            if let Some(new_adj_rate_usd) = new_adj_rate_opt {
                if new_adj_rate_usd > 0.0 {
                    let target_rate_cents =
                        ((new_adj_rate_usd * 100.0).round_ties_even() as i64).max(1);
                    if (target_rate_cents - l_cur.adjusted_hourly_rate_cents).abs() >= 1 {
                        base_rate_cents = solve_base_cents_for_adjusted(target_rate_cents, lab_bps);
                        changed = true;
                    }
                }
            }
            if changed {
                overrides_applied += 1;
                pricing_source = PricingSource::DeveloperOverride;
                source_name = "Developer Edited Rate".to_string();
                source_url = None;
                fallback_reason = None;
            }
        }

        priced_labor.push(PricedLabor {
            trade: l_med.trade.clone(),
            hours: base_hours,
            base_hourly_rate_cents: base_rate_cents,
            pricing_source,
            source_name,
            source_url,
            fallback_reason,
        });
    }

    let recomputed = build_tiered_estimates(
        building_summary,
        location,
        &priced_materials,
        &priced_labor,
        overhead_bps,
    );

    RecalculatedTiersResult {
        tiers: recomputed,
        overrides_applied,
        rl_corrections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_location() -> LocationResponse {
        LocationResponse {
            query: "Test".into(),
            display_name: "Test".into(),
            country_code: "US".into(),
            latitude: 30.0,
            longitude: -97.0,
            geocode_source: "test".into(),
            material_multiplier: 0.5,
            material_multiplier_bps: 5000,
            labor_multiplier: 0.5,
            labor_multiplier_bps: 5000,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        }
    }

    #[test]
    fn integer_cent_half_up_parity_matches_challenger_and_lean4() {
        let loc = test_location();
        let bs = BuildingSummary {
            building_type: "Single-Family".into(),
            stories: 1,
            footprint_sqft: 100.0,
            conditioned_sqft: 110.0,
            dimensions_ft: "10 x 10".into(),
            rooms: vec!["Room".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![
            PricedMaterial {
                name: "HalfUp 3c".into(),
                category: "framing".into(),
                specification: String::new(),
                quantity: 1.234,
                unit: "stud".into(),
                base_unit_cost_cents: 3,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "test".into(),
                source_url: None,
                fallback_reason: Some("test".into()),
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
            PricedMaterial {
                name: "HalfUp 1c".into(),
                category: "roofing".into(),
                specification: String::new(),
                quantity: 1.500,
                unit: "bundle".into(),
                base_unit_cost_cents: 1,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "test".into(),
                source_url: None,
                fallback_reason: Some("test".into()),
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
        ];
        let labs = vec![PricedLabor {
            trade: "Fractional Labor".into(),
            hours: 0.375,
            base_hourly_rate_cents: 5,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "test".into(),
            source_url: None,
            fallback_reason: Some("test".into()),
        }];

        let computed = build_estimate_calculation(&bs, &loc, &mats, &labs, 0, TierKey::Medium);
        let p = &computed.lean_input;
        assert_eq!(p.components[0].qty_milli, 1234);
        assert_eq!(p.components[0].adjusted_unit_cost_cents, 2);
        assert_eq!(p.components[0].adjusted_total_cents, 2);
        assert_eq!(p.components[1].adjusted_unit_cost_cents, 1);
        assert_eq!(p.components[1].adjusted_total_cents, 2);
        assert_eq!(p.labor[0].hours_milli, 375);
        assert_eq!(p.labor[0].adjusted_hourly_rate_cents, 3);
        assert_eq!(p.labor[0].adjusted_total_cents, 1);
        assert_eq!(p.overhead_bps, 0);
        assert_eq!(p.overhead_cents, 0);
        assert_eq!(p.grand_total_cents, 5);
    }

    #[test]
    fn tests_lean_sample_valid_estimate_math_matches_bit_for_bit() {
        // Matches lean_validator/BuilderCost/Tests.lean `sampleValidEstimate`:
        // qty_milli=480000, base=425, mat_bps=9800 -> adj_unit=417, adj_total=200160
        // hours_milli=320000, base_rate=4211, lab_bps=9500 -> adj_rate=4000, adj_total=1280000
        // subtotal=1480160, overhead_bps=1000 -> overhead=148016, grand_total=1628176
        assert_eq!(round_bps(425, 9800), 417);
        assert_eq!(round_milli(480_000, 417), 200_160);
        assert_eq!(round_bps(4211, 9500), 4000);
        assert_eq!(round_milli(320_000, 4000), 1_280_000);
        assert_eq!(round_bps(1_480_160, 1000), 148_016);
        assert_eq!(1_480_160 + 148_016, 1_628_176);
    }

    #[test]
    fn tiered_recalculation_enforces_low_le_med_le_high_and_overrides() {
        let mut loc = test_location();
        loc.material_multiplier = 1.0;
        loc.material_multiplier_bps = 10_000;
        loc.labor_multiplier = 1.0;
        loc.labor_multiplier_bps = 10_000;
        let bs = BuildingSummary {
            building_type: "Single-Family".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![PricedMaterial {
            name: "2x4 SPF Framing Lumber".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 480.0,
            unit: "stud".into(),
            base_unit_cost_cents: 500,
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
            hours: 100.0,
            base_hourly_rate_cents: 4500,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "baseline".into(),
            source_url: None,
            fallback_reason: None,
        }];

        let base_tiers = build_tiered_estimates(&bs, &loc, &mats, &labs, 1000);
        assert!(base_tiers.low.totals.grand_total_cents <= base_tiers.medium.totals.grand_total_cents);
        assert!(base_tiers.medium.totals.grand_total_cents <= base_tiers.high.totals.grand_total_cents);

        let mut mat_ov = HashMap::new();
        mat_ov.insert("mat-1".to_string(), (Some(500.0), Some(8.00)));
        let mut lab_ov = HashMap::new();
        lab_ov.insert("lab-1".to_string(), (Some(120.0), Some(55.00)));

        let existing = ExistingTierLines {
            low_materials: &base_tiers.low.materials,
            low_labor: &base_tiers.low.labor,
            medium_materials: &base_tiers.medium.materials,
            medium_labor: &base_tiers.medium.labor,
            high_materials: &base_tiers.high.materials,
            high_labor: &base_tiers.high.labor,
        };
        let rec = recalculate_tiered_estimates_from_overrides(
            &bs,
            &loc,
            &existing,
            TierKey::Medium,
            1000,
            &mat_ov,
            &lab_ov,
        );
        assert_eq!(rec.overrides_applied, 2);
        assert_eq!(rec.rl_corrections.len(), 1);
        assert_eq!(
            rec.tiers.medium.materials[0].pricing_source,
            PricingSource::DeveloperOverride
        );
        assert_eq!(
            rec.tiers.medium.labor[0].pricing_source,
            PricingSource::DeveloperOverride
        );
        assert!(rec.tiers.low.totals.grand_total_cents <= rec.tiers.medium.totals.grand_total_cents);
        assert!(rec.tiers.medium.totals.grand_total_cents <= rec.tiers.high.totals.grand_total_cents);
    }

    #[test]
    fn negative_or_excessive_overhead_bps_rejected_without_clamping() {
        let loc = test_location();
        let bs = BuildingSummary {
            building_type: "Single-Family".into(),
            stories: 1,
            footprint_sqft: 100.0,
            conditioned_sqft: 110.0,
            dimensions_ft: "10 x 10".into(),
            rooms: vec!["Room".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![PricedMaterial {
            name: "2x4 SPF".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 10.0,
            unit: "stud".into(),
            base_unit_cost_cents: 400,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "test".into(),
            source_url: None,
            fallback_reason: None,
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: vec![],
            search_model_used: None,
            static_baseline_cents: 0,
        }];
        let labs = vec![PricedLabor {
            trade: "Framing".into(),
            hours: 8.0,
            base_hourly_rate_cents: 4000,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "test".into(),
            source_url: None,
            fallback_reason: None,
        }];

        assert!(try_build_estimate_calculation(&bs, &loc, &mats, &labs, -1, TierKey::Medium).is_err());
        assert!(try_build_estimate_calculation(&bs, &loc, &mats, &labs, 5001, TierKey::Medium).is_err());
        assert!(try_build_estimate_calculation(&bs, &loc, &mats, &labs, 5000, TierKey::Medium).is_ok());
    }
}
