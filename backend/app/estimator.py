from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

from app.pricing_engine import (
    PricedLabor,
    PricedMaterial,
    resolve_static_baseline_cents,
    resolve_static_trade_rate_cents,
)
from app.schemas import (
    BuildingSummary,
    CANONICAL_CATEGORIES,
    EstimateTotals,
    LaborItemAdd,
    LaborLineItem,
    LeanComponentInput,
    LeanEstimateInput,
    LeanLaborInput,
    LocationResponse,
    MaterialItemAdd,
    MaterialLineItem,
    PricingSummary,
)


TierKey = Literal["low", "medium", "high"]

TIER_METADATA: dict[TierKey, tuple[str, str]] = {
    "low": (
        "Low — Economy / Builder Grade",
        "Value-engineered contractor-grade materials from volume suppliers (Home Depot / Lowe's economy line).",
    ),
    "medium": (
        "Medium — Standard / Mid-Range",
        "National retail standard-spec building materials (mid-tier Home Depot / Lowe's / Menards pricing).",
    ),
    "high": (
        "High — Premium / Custom Architectural",
        "Upgraded architectural-grade finishes, high-efficiency MEP systems, and custom installation craftsmanship.",
    ),
}


def round_milli(qty_milli: int, unit_cost_cents: int) -> int:
    """Exact half-up multiplication: (qty_milli * unit_cost_cents + 500) // 1000."""
    return (qty_milli * unit_cost_cents + 500) // 1000


def round_bps(amount_cents: int, bps: int) -> int:
    """Exact half-up basis-point scaling: (amount_cents * bps + 5000) // 10000."""
    return (amount_cents * bps + 5000) // 10000


def to_milli(val: float) -> int:
    return max(1, int(round(val * 1000.0)))


def solve_base_cents_for_adjusted(target_adjusted_cents: int, multiplier_bps: int) -> int:
    """Find exact integer base_cents >= 1 whose round_bps(base_cents, multiplier_bps) best matches target."""
    target = max(1, int(target_adjusted_cents))
    bps = max(1, int(multiplier_bps))
    approx = max(1, int(round((target * 10000.0) / bps)))
    best_base = approx
    best_err = abs(round_bps(approx, bps) - target)
    for cand in range(max(1, approx - 3), approx + 4):
        err = abs(round_bps(cand, bps) - target)
        if err < best_err:
            best_err = err
            best_base = cand
    return best_base


def _labor_hours_factor_for_tier(trade: str, tier: TierKey) -> float:
    if tier == "medium":
        return 1.0
    lower = trade.lower()
    is_finish = any(k in lower for k in ("drywall", "paint", "finish", "trim", "interior", "floor", "tile"))
    is_mep_or_roof = any(k in lower for k in ("electrical", "plumbing", "hvac", "mechanical", "roof", "siding", "exterior"))
    if tier == "low":
        return 0.94 if is_finish else 1.0
    # tier == "high"
    if is_finish:
        return 1.12
    if is_mep_or_roof:
        return 1.05
    return 1.0


@dataclass(frozen=True)
class ComputedEstimate:
    materials: list[MaterialLineItem]
    labor: list[LaborLineItem]
    totals: EstimateTotals
    pricing_summary: PricingSummary
    lean_input: LeanEstimateInput


def build_estimate_calculation(
    *,
    building_summary: BuildingSummary,
    location: LocationResponse,
    priced_materials: list[PricedMaterial],
    priced_labor: list[PricedLabor],
    overhead_bps: int = 1000,
    tier: TierKey = "medium",
) -> ComputedEstimate:
    mat_bps = location.material_multiplier_bps
    lab_bps = location.labor_multiplier_bps
    safe_overhead_bps = max(0, int(overhead_bps))

    material_items: list[MaterialLineItem] = []
    lean_components: list[LeanComponentInput] = []
    material_base_total_cents = 0
    material_adjusted_total_cents = 0

    live_api_count = 0
    live_web_count = 0
    fallback_count = 0
    retailer_quotes_count = 0
    search_model_used: str | None = None

    for idx, pm in enumerate(priced_materials, start=1):
        qty_milli = to_milli(pm.quantity)
        low_base_cents, med_base_cents, high_base_cents = pm.resolved_tier_cents()

        if tier == "low":
            base_unit_cents = low_base_cents
        elif tier == "high":
            base_unit_cents = high_base_cents
        else:
            base_unit_cents = med_base_cents

        adj_unit_cents = round_bps(base_unit_cents, mat_bps)
        line_base_cents = round_milli(qty_milli, base_unit_cents)
        line_adj_cents = round_milli(qty_milli, adj_unit_cents)

        low_adj_unit_cents = round_bps(low_base_cents, mat_bps)
        high_adj_unit_cents = round_bps(high_base_cents, mat_bps)
        low_line_adj_cents = round_milli(qty_milli, low_adj_unit_cents)
        high_line_adj_cents = round_milli(qty_milli, high_adj_unit_cents)

        material_base_total_cents += line_base_cents
        material_adjusted_total_cents += line_adj_cents

        if pm.pricing_source == "live_api":
            live_api_count += 1
        elif pm.pricing_source == "live_web":
            live_web_count += 1
        else:
            fallback_count += 1

        retailer_quotes_count += len(pm.retailer_quotes)
        if pm.search_model_used and not search_model_used:
            search_model_used = pm.search_model_used

        material_items.append(
            MaterialLineItem(
                id=f"mat-{idx}",
                name=pm.name,
                category=pm.category,
                specification=pm.specification,
                quantity=round(qty_milli / 1000.0, 3),
                qty_milli=qty_milli,
                unit=pm.unit,
                base_unit_cost_usd=round(base_unit_cents / 100.0, 2),
                base_unit_cost_cents=base_unit_cents,
                adjusted_unit_cost_usd=round(adj_unit_cents / 100.0, 2),
                adjusted_unit_cost_cents=adj_unit_cents,
                adjusted_total_usd=round(line_adj_cents / 100.0, 2),
                adjusted_total_cents=line_adj_cents,
                low_unit_cost_usd=round(low_adj_unit_cents / 100.0, 2),
                low_unit_cost_cents=low_adj_unit_cents,
                high_unit_cost_usd=round(high_adj_unit_cents / 100.0, 2),
                high_unit_cost_cents=high_adj_unit_cents,
                low_total_usd=round(low_line_adj_cents / 100.0, 2),
                low_total_cents=low_line_adj_cents,
                high_total_usd=round(high_line_adj_cents / 100.0, 2),
                high_total_cents=high_line_adj_cents,
                retailer_quotes=list(pm.retailer_quotes),
                pricing_source=pm.pricing_source,
                source_name=pm.source_name,
                source_url=pm.source_url,
                fallback_reason=pm.fallback_reason,
            )
        )
        lean_components.append(
            LeanComponentInput(
                name=pm.name,
                category=pm.category,
                unit=pm.unit,
                qty_milli=qty_milli,
                base_unit_cost_cents=base_unit_cents,
                adjusted_unit_cost_cents=adj_unit_cents,
                adjusted_total_cents=line_adj_cents,
            )
        )

    labor_items: list[LaborLineItem] = []
    lean_labor: list[LeanLaborInput] = []
    labor_base_total_cents = 0
    labor_adjusted_total_cents = 0

    for idx, pl in enumerate(priced_labor, start=1):
        hours_scaled = pl.hours * _labor_hours_factor_for_tier(pl.trade, tier)
        hours_milli = to_milli(hours_scaled)
        base_rate_cents = max(1, int(pl.base_hourly_rate_cents))
        adj_rate_cents = round_bps(base_rate_cents, lab_bps)
        line_base_cents = round_milli(hours_milli, base_rate_cents)
        line_adj_cents = round_milli(hours_milli, adj_rate_cents)

        labor_base_total_cents += line_base_cents
        labor_adjusted_total_cents += line_adj_cents

        if pl.pricing_source == "live_api":
            live_api_count += 1
        elif pl.pricing_source == "live_web":
            live_web_count += 1
        else:
            fallback_count += 1

        labor_items.append(
            LaborLineItem(
                id=f"lab-{idx}",
                trade=pl.trade,
                hours=round(hours_milli / 1000.0, 3),
                hours_milli=hours_milli,
                base_hourly_rate_usd=round(base_rate_cents / 100.0, 2),
                base_hourly_rate_cents=base_rate_cents,
                adjusted_hourly_rate_usd=round(adj_rate_cents / 100.0, 2),
                adjusted_hourly_rate_cents=adj_rate_cents,
                adjusted_total_usd=round(line_adj_cents / 100.0, 2),
                adjusted_total_cents=line_adj_cents,
                pricing_source=pl.pricing_source,
                source_name=pl.source_name,
                source_url=pl.source_url,
                fallback_reason=pl.fallback_reason,
            )
        )
        lean_labor.append(
            LeanLaborInput(
                trade=pl.trade,
                hours_milli=hours_milli,
                base_hourly_rate_cents=base_rate_cents,
                adjusted_hourly_rate_cents=adj_rate_cents,
                adjusted_total_cents=line_adj_cents,
            )
        )

    subtotal_adjusted_cents = material_adjusted_total_cents + labor_adjusted_total_cents
    overhead_cents = round_bps(subtotal_adjusted_cents, safe_overhead_bps)
    grand_total_cents = subtotal_adjusted_cents + overhead_cents
    grand_total_usd = round(grand_total_cents / 100.0, 2)
    grand_total_local = round(grand_total_usd * location.fx_rate_from_usd, 2)

    totals = EstimateTotals(
        material_base_total_cents=material_base_total_cents,
        material_adjusted_total_cents=material_adjusted_total_cents,
        labor_base_total_cents=labor_base_total_cents,
        labor_adjusted_total_cents=labor_adjusted_total_cents,
        subtotal_adjusted_cents=subtotal_adjusted_cents,
        overhead_bps=safe_overhead_bps,
        overhead_cents=overhead_cents,
        grand_total_cents=grand_total_cents,
        material_adjusted_total_usd=round(material_adjusted_total_cents / 100.0, 2),
        labor_adjusted_total_usd=round(labor_adjusted_total_cents / 100.0, 2),
        subtotal_adjusted_usd=round(subtotal_adjusted_cents / 100.0, 2),
        overhead_usd=round(overhead_cents / 100.0, 2),
        grand_total_usd=grand_total_usd,
        grand_total_local_currency=grand_total_local,
        currency_code=location.currency_code,
    )

    pricing_summary = PricingSummary(
        live_api_count=live_api_count,
        live_web_count=live_web_count,
        fallback_count=fallback_count,
        retailer_quotes_count=retailer_quotes_count,
        search_model_used=search_model_used,
    )

    footprint_milli = to_milli(building_summary.footprint_sqft)
    conditioned_milli = to_milli(building_summary.conditioned_sqft)

    lean_input = LeanEstimateInput(
        footprint_sqft_milli=footprint_milli,
        conditioned_sqft_milli=conditioned_milli,
        stories=building_summary.stories,
        material_multiplier_bps=mat_bps,
        labor_multiplier_bps=lab_bps,
        overhead_bps=safe_overhead_bps,
        material_adjusted_total_cents=material_adjusted_total_cents,
        labor_adjusted_total_cents=labor_adjusted_total_cents,
        subtotal_adjusted_cents=subtotal_adjusted_cents,
        overhead_cents=overhead_cents,
        grand_total_cents=grand_total_cents,
        components=lean_components,
        labor=lean_labor,
    )

    return ComputedEstimate(
        materials=material_items,
        labor=labor_items,
        totals=totals,
        pricing_summary=pricing_summary,
        lean_input=lean_input,
    )


def build_tiered_estimates(
    *,
    building_summary: BuildingSummary,
    location: LocationResponse,
    priced_materials: list[PricedMaterial],
    priced_labor: list[PricedLabor],
    overhead_bps: int = 1000,
) -> dict[TierKey, ComputedEstimate]:
    """Compute exact integer-cent estimates for Low, Medium, and High material tiers."""
    return {
        tier_key: build_estimate_calculation(
            building_summary=building_summary,
            location=location,
            priced_materials=priced_materials,
            priced_labor=priced_labor,
            overhead_bps=overhead_bps,
            tier=tier_key,
        )
        for tier_key in ("low", "medium", "high")
    }


def _normalize_canonical_category(raw_cat: str, item_name: str = "") -> str:
    cleaned = (raw_cat or "").strip().lower().replace("-", "_").replace(" ", "_")
    if cleaned in CANONICAL_CATEGORIES:
        return cleaned
    hay = f"{cleaned} {(item_name or '').lower()}"
    keyword_map = (
        (("demo", "demolition", "dumpster", "debris", "haul", "containment", "protection", "abatement"), "debris_waste"),
        (("permit", "inspection", "engineering", "geotech", "approval", "wssc", "tap fee"), "permits_approvals"),
        (("excavat", "grading", "driveway", "sitework", "silt", "clearing"), "sitework"),
        (("foundation", "footing", "slab", "basement wall", "waterproof", "sump"), "foundation"),
        (("cement", "block", "rebar", "rod", "gravel", "sand", "masonry", "concrete"), "masonry_concrete"),
        (("framing", "lumber", "stud", "joist", "truss", "lvl", "beam", "header", "shoring", "sheathing"), "framing"),
        (("roof", "shingle", "gutter", "flashing", "underlayment"), "roofing"),
        (("ceiling", "pop ", "suspended", "acoustic"), "ceiling"),
        (("siding", "brick", "stucco", "exterior", "deck", "porch", "fascia", "soffit"), "exterior"),
        (("window", "door", "skylight", "glazing"), "windows_doors"),
        (("plumb", "pipe", "pex", "toilet", "faucet", "sink", "shower", "tub", "water heater", "sprinkler", "borehole", "septic"), "plumbing"),
        (("electr", "wire", "wiring", "panel", "breaker", "light", "led", "solar", "inverter", "generator", "ev charger", "radiant"), "electrical"),
        (("hvac", "heat pump", "furnace", "air condition", "duct", "mini split", "thermostat"), "hvac"),
        (("insulation", "spray foam", "batt", "r-19", "r-20", "r-49"), "insulation"),
    )
    for keywords, canonical in keyword_map:
        if any(k in hay for k in keywords):
            return canonical
    return "interior_finishes"


def recalculate_tiered_estimates_from_overrides(
    *,
    building_summary: BuildingSummary,
    location: LocationResponse,
    existing_tiers: dict[TierKey, tuple[list[MaterialLineItem], list[LaborLineItem]]],
    active_tier: TierKey,
    overhead_bps: int,
    material_overrides: dict[str, tuple[float | None, float | None]],
    labor_overrides: dict[str, tuple[float | None, float | None]],
    add_materials: list[MaterialItemAdd] | None = None,
    remove_material_ids: set[str] | None = None,
    add_labor: list[LaborItemAdd] | None = None,
    remove_labor_ids: set[str] | None = None,
) -> tuple[dict[TierKey, ComputedEstimate], int, list[dict[str, object]]]:
    """Apply developer price/quantity edits, additions, and removals cleanly across Low/Medium/High tiers
    with exact integer-cent Lean 4 math.

    Returns (recomputed_tiers, overrides_applied_count, rl_price_corrections).
    """
    mat_bps = max(1, int(location.material_multiplier_bps))
    lab_bps = max(1, int(location.labor_multiplier_bps))
    rm_mat_ids = set(remove_material_ids or set())
    rm_lab_ids = set(remove_labor_ids or set())

    low_mats = {m.id: m for m in existing_tiers["low"][0]}
    med_mats = existing_tiers["medium"][0]
    high_mats = {m.id: m for m in existing_tiers["high"][0]}

    overrides_applied = 0
    rl_corrections: list[dict[str, object]] = []
    priced_materials: list[PricedMaterial] = []

    for m_med in med_mats:
        if m_med.id in rm_mat_ids:
            overrides_applied += 1
            continue
        m_low = low_mats.get(m_med.id, m_med)
        m_high = high_mats.get(m_med.id, m_med)

        low_b = max(1, int(m_low.base_unit_cost_cents))
        med_b = max(1, int(m_med.base_unit_cost_cents))
        high_b = max(1, int(m_high.base_unit_cost_cents))
        qty = float(m_med.quantity)
        pricing_source = m_med.pricing_source
        source_name = m_med.source_name
        source_url = m_med.source_url
        fallback_reason = m_med.fallback_reason

        ov = material_overrides.get(m_med.id)
        if ov is not None:
            new_qty, new_adj_usd = ov
            changed = False
            if new_qty is not None and abs(new_qty - qty) > 1e-6:
                qty = max(0.001, float(new_qty))
                changed = True
            if new_adj_usd is not None and new_adj_usd > 0:
                target_adj_cents = max(1, int(round(new_adj_usd * 100.0)))
                solved_base = solve_base_cents_for_adjusted(target_adj_cents, mat_bps)
                cur_active_adj = (
                    m_low.adjusted_unit_cost_cents
                    if active_tier == "low"
                    else m_high.adjusted_unit_cost_cents
                    if active_tier == "high"
                    else m_med.adjusted_unit_cost_cents
                )
                if abs(target_adj_cents - cur_active_adj) >= 1:
                    if active_tier == "medium":
                        low_ratio = (low_b / med_b) if med_b > 0 else 0.85
                        high_ratio = (high_b / med_b) if med_b > 0 else 1.25
                        med_b = solved_base
                        low_b = max(1, min(med_b, int(round(med_b * low_ratio))))
                        high_b = max(med_b, int(round(med_b * high_ratio)))
                    elif active_tier == "low":
                        low_b = solved_base
                        med_b = max(low_b, med_b)
                        high_b = max(med_b, high_b)
                    else:
                        high_b = solved_base
                        med_b = min(high_b, med_b)
                        low_b = min(med_b, low_b)
                    changed = True
                    rl_corrections.append(
                        {
                            "name": m_med.name,
                            "category": m_med.category,
                            "unit": m_med.unit,
                            "country_code": location.country_code,
                            "actual_unit_usd": round(solved_base / 100.0, 2),
                            "static_baseline_usd": round(max(1, int(m_med.base_unit_cost_cents)) / 100.0, 2),
                        }
                    )
            if changed:
                overrides_applied += 1
                pricing_source = "developer_override"
                source_name = "Developer Edited Price"
                source_url = None
                fallback_reason = None

        # Ensure strict monotonic Low <= Medium <= High ordering for Lean 4 tier ordering theorem
        low_b = max(1, low_b)
        med_b = max(low_b, med_b)
        high_b = max(med_b, high_b)

        priced_materials.append(
            PricedMaterial(
                name=m_med.name,
                category=m_med.category,
                specification=m_med.specification,
                quantity=qty,
                unit=m_med.unit,
                base_unit_cost_cents=med_b,
                low_unit_cost_cents=low_b,
                high_unit_cost_cents=high_b,
                retailer_quotes=tuple(m_med.retailer_quotes),
                pricing_source=pricing_source,
                source_name=source_name,
                source_url=source_url,
                fallback_reason=fallback_reason,
            )
        )

    # Append developer / chat added material line items
    for new_m in (add_materials or []):
        clean_name = new_m.name.strip()
        if not clean_name:
            continue
        clean_unit = (new_m.unit or "unit").strip() or "unit"
        canonical_cat = _normalize_canonical_category(new_m.category, clean_name)
        if new_m.adjusted_unit_cost_usd is not None and new_m.adjusted_unit_cost_usd > 0:
            target_adj_cents = max(1, int(round(float(new_m.adjusted_unit_cost_usd) * 100.0)))
            base_cents = solve_base_cents_for_adjusted(target_adj_cents, mat_bps)
            p_src: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"] = "developer_override"
            s_name = "User Added Item (Custom Price)"
        else:
            base_cents = resolve_static_baseline_cents(clean_name, canonical_cat, clean_unit)
            p_src = "regional_baseline_fallback"
            s_name = "User Added Item (Auto-Priced Regional Baseline)"
        overrides_applied += 1
        priced_materials.append(
            PricedMaterial(
                name=clean_name,
                category=canonical_cat,
                specification=(new_m.specification or "Added by user").strip(),
                quantity=max(0.001, float(new_m.quantity)),
                unit=clean_unit,
                base_unit_cost_cents=max(1, int(base_cents)),
                pricing_source=p_src,
                source_name=s_name,
                source_url=None,
                fallback_reason=None,
            )
        )

    if not priced_materials:
        raise ValueError("Cannot remove all material line items — Lean 4 requires at least one material component.")

    med_labs = existing_tiers["medium"][1]
    low_labs = {l.id: l for l in existing_tiers["low"][1]}
    high_labs = {l.id: l for l in existing_tiers["high"][1]}

    priced_labor: list[PricedLabor] = []
    for l_med in med_labs:
        if l_med.id in rm_lab_ids:
            overrides_applied += 1
            continue
        l_cur = (
            low_labs.get(l_med.id, l_med)
            if active_tier == "low"
            else high_labs.get(l_med.id, l_med)
            if active_tier == "high"
            else l_med
        )
        base_rate_cents = max(1, int(l_med.base_hourly_rate_cents))
        base_hours = float(l_med.hours)
        pricing_source = l_med.pricing_source
        source_name = l_med.source_name
        source_url = l_med.source_url
        fallback_reason = l_med.fallback_reason

        ov = labor_overrides.get(l_med.id)
        if ov is not None:
            new_hours, new_adj_rate_usd = ov
            changed = False
            if new_hours is not None and abs(new_hours - float(l_cur.hours)) > 1e-4:
                factor = _labor_hours_factor_for_tier(l_med.trade, active_tier) or 1.0
                base_hours = max(0.1, float(new_hours) / factor)
                changed = True
            if new_adj_rate_usd is not None and new_adj_rate_usd > 0:
                target_rate_cents = max(1, int(round(new_adj_rate_usd * 100.0)))
                if abs(target_rate_cents - int(l_cur.adjusted_hourly_rate_cents)) >= 1:
                    base_rate_cents = solve_base_cents_for_adjusted(target_rate_cents, lab_bps)
                    changed = True
            if changed:
                overrides_applied += 1
                pricing_source = "developer_override"
                source_name = "Developer Edited Rate"
                source_url = None
                fallback_reason = None

        priced_labor.append(
            PricedLabor(
                trade=l_med.trade,
                hours=base_hours,
                base_hourly_rate_cents=base_rate_cents,
                pricing_source=pricing_source,
                source_name=source_name,
                source_url=source_url,
                fallback_reason=fallback_reason,
            )
        )

    # Append developer / chat added labor trades
    for new_l in (add_labor or []):
        clean_trade = new_l.trade.strip()
        if not clean_trade:
            continue
        if new_l.adjusted_hourly_rate_usd is not None and new_l.adjusted_hourly_rate_usd > 0:
            target_rate_cents = max(1, int(round(float(new_l.adjusted_hourly_rate_usd) * 100.0)))
            base_rate_cents = solve_base_cents_for_adjusted(target_rate_cents, lab_bps)
            l_src: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"] = "developer_override"
            l_name = "User Added Trade (Custom Rate)"
        else:
            base_rate_cents = resolve_static_trade_rate_cents(clean_trade)
            l_src = "regional_baseline_fallback"
            l_name = "User Added Trade (Auto-Priced Regional Wage)"
        overrides_applied += 1
        priced_labor.append(
            PricedLabor(
                trade=clean_trade,
                hours=max(0.1, float(new_l.hours)),
                base_hourly_rate_cents=max(1, int(base_rate_cents)),
                pricing_source=l_src,
                source_name=l_name,
                source_url=None,
                fallback_reason=None,
            )
        )

    if not priced_labor:
        raise ValueError("Cannot remove all labor trades — Lean 4 requires at least one labor trade.")

    recomputed = build_tiered_estimates(
        building_summary=building_summary,
        location=location,
        priced_materials=priced_materials,
        priced_labor=priced_labor,
        overhead_bps=overhead_bps,
    )
    return recomputed, overrides_applied, rl_corrections
