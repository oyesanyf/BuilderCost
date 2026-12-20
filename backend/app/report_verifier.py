from __future__ import annotations

import asyncio
import hashlib
import json
import uuid
from datetime import datetime, timezone
from typing import Optional

from app.config import Settings, get_settings
from app.estimator import to_milli
from app.lean_bridge import validate_with_lean
from app.schemas import (
    BuildingSummary,
    EstimateTiers,
    LeanComponentInput,
    LeanEstimateInput,
    LeanLaborInput,
    LocationResponse,
    ReportCertificate,
    TierEstimate,
    ValidationResult,
)


def _tier_to_lean_input(
    building_summary: BuildingSummary,
    location: LocationResponse,
    tier: TierEstimate,
) -> LeanEstimateInput:
    return LeanEstimateInput(
        footprint_sqft_milli=to_milli(building_summary.footprint_sqft),
        conditioned_sqft_milli=to_milli(building_summary.conditioned_sqft),
        stories=int(building_summary.stories),
        material_multiplier_bps=int(location.material_multiplier_bps),
        labor_multiplier_bps=int(location.labor_multiplier_bps),
        overhead_bps=int(tier.totals.overhead_bps),
        material_adjusted_total_cents=int(tier.totals.material_adjusted_total_cents),
        labor_adjusted_total_cents=int(tier.totals.labor_adjusted_total_cents),
        subtotal_adjusted_cents=int(tier.totals.subtotal_adjusted_cents),
        overhead_cents=int(tier.totals.overhead_cents),
        grand_total_cents=int(tier.totals.grand_total_cents),
        components=[
            LeanComponentInput(
                name=m.name,
                category=m.category,
                unit=m.unit,
                qty_milli=int(m.qty_milli),
                base_unit_cost_cents=int(m.base_unit_cost_cents),
                adjusted_unit_cost_cents=int(m.adjusted_unit_cost_cents),
                adjusted_total_cents=int(m.adjusted_total_cents),
            )
            for m in tier.materials
        ],
        labor=[
            LeanLaborInput(
                trade=l.trade,
                hours_milli=int(l.hours_milli),
                base_hourly_rate_cents=int(l.base_hourly_rate_cents),
                adjusted_hourly_rate_cents=int(l.adjusted_hourly_rate_cents),
                adjusted_total_cents=int(l.adjusted_total_cents),
            )
            for l in tier.labor
        ],
    )


def compute_report_sha256(
    *,
    estimate_id: str,
    building_summary: BuildingSummary,
    location: LocationResponse,
    lean_inputs: dict[str, LeanEstimateInput],
) -> str:
    canonical = {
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
        "tiers": {k: v.model_dump() for k, v in lean_inputs.items()},
    }
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


async def verify_report_with_lean(
    *,
    estimate_id: str,
    building_summary: BuildingSummary,
    location: LocationResponse,
    tiers: EstimateTiers,
    precomputed_results: Optional[dict[str, ValidationResult]] = None,
    settings: Optional[Settings] = None,
) -> ReportCertificate:
    """Re-verify every tier of a printable report via parallel Lean 4 processes and issue a SHA-256 certificate."""
    cfg = settings or get_settings()
    lean_inputs = {
        "low": _tier_to_lean_input(building_summary, location, tiers.low),
        "medium": _tier_to_lean_input(building_summary, location, tiers.medium),
        "high": _tier_to_lean_input(building_summary, location, tiers.high),
    }

    if precomputed_results and set(precomputed_results.keys()) == {"low", "medium", "high"}:
        tier_results = dict(precomputed_results)
    else:
        res_low, res_med, res_high = await asyncio.gather(
            validate_with_lean(lean_inputs["low"], settings=cfg),
            validate_with_lean(lean_inputs["medium"], settings=cfg),
            validate_with_lean(lean_inputs["high"], settings=cfg),
        )
        tier_results = {"low": res_low, "medium": res_med, "high": res_high}

    errors: list[str] = []
    for key in ("low", "medium", "high"):
        r = tier_results[key]
        if not r.valid or r.exit_code != 0:
            errs = "; ".join(r.errors) if r.errors else f"exit_code={r.exit_code}"
            errors.append(f"{key.upper()} tier failed Lean 4 proof: {errs}")

    low_gt = tiers.low.totals.grand_total_cents
    med_gt = tiers.medium.totals.grand_total_cents
    high_gt = tiers.high.totals.grand_total_cents
    tier_ordering_ok = low_gt <= med_gt <= high_gt
    if not tier_ordering_ok:
        errors.append(
            f"Tier ordering invariant violated: low ({low_gt}) <= medium ({med_gt}) <= high ({high_gt}) failed."
        )

    all_tiers_ok = all(tier_results[k].valid and tier_results[k].exit_code == 0 for k in ("low", "medium", "high"))
    verified = all_tiers_ok and tier_ordering_ok and len(errors) == 0

    digest = compute_report_sha256(
        estimate_id=estimate_id,
        building_summary=building_summary,
        location=location,
        lean_inputs=lean_inputs,
    )

    return ReportCertificate(
        certificate_id=f"L4-{uuid.uuid4().hex[:12].upper()}",
        verified=verified,
        verified_at_utc=datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        report_sha256=digest,
        lean_version=tier_results["medium"].lean_version or "4.36.0",
        theorem_ref=tier_results["medium"].theorem_ref or "BuilderCost.validateEstimate_sound",
        all_tiers_verified=all_tiers_ok,
        tier_ordering_verified=tier_ordering_ok,
        tier_results=tier_results,
        errors=errors,
    )
