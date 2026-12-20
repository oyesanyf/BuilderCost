from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

from app.pricing_engine import PricedLabor, PricedMaterial
from app.schemas import (
    BuildingSummary,
    EstimateTotals,
    LaborLineItem,
    LeanComponentInput,
    LeanEstimateInput,
    LeanLaborInput,
    LocationResponse,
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
