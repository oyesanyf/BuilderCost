from __future__ import annotations

import asyncio

from fastapi.testclient import TestClient

from app.build_spec import apply_build_spec_to_extraction
from app.config import get_settings
from app.estimator import TIER_METADATA, build_tiered_estimates
from app.geocoder import geocode_location
from app.lean_bridge import validate_with_lean
from app.main import app
from app.pricing_engine import price_components_and_labor
from app.schemas import (
    BuildSpecOptions,
    BuildingSummary,
    EstimateTiers,
    ExtractedBuildingSummary,
    ExtractedComponentSpec,
    ExtractedDiagramData,
    ExtractedLaborHint,
    TierEstimate,
)


def _make_verified_base_estimate(project_mode: str = "new_build", renovation_scope: str = "auto"):
    cfg = get_settings()
    loc = asyncio.run(geocode_location("Austin, TX, USA", settings=cfg, allow_live_network=False))
    extracted = ExtractedDiagramData(
        building_summary=ExtractedBuildingSummary(
            building_type="Single-Family Residential",
            stories=1,
            footprint_sqft=1400.0,
            conditioned_sqft=1400.0,
            dimensions_ft="40 x 35",
            rooms=["Kitchen", "Living Room", "Primary Bedroom", "Primary Bath", "Bedroom 2"],
            detected_address="1200 Congress Ave, Austin, TX 78701",
        ),
        components=[
            ExtractedComponentSpec(name="Framing", category="framing", specification="Base", quantity=1400.0, unit="framing_sqft")
        ],
        labor_hints=[ExtractedLaborHint(trade="Rough Carpentry", hours=220.0)],
    )
    synth, _ = apply_build_spec_to_extraction(
        extracted,
        BuildSpecOptions(project_mode=project_mode, renovation_scope=renovation_scope, override_area=1400.0),  # type: ignore[arg-type]
        loc,
        reconcile_full_takeoff=True,
    )
    priced_m, priced_l = asyncio.run(
        price_components_and_labor(
            components=synth.components,
            labor_hints=synth.labor_hints,
            allow_live_pricing=False,
            settings=cfg,
            location=loc,
        )
    )
    bs = BuildingSummary(**synth.building_summary.model_dump())
    tiered = build_tiered_estimates(
        building_summary=bs,
        location=loc,
        priced_materials=priced_m,
        priced_labor=priced_l,
        overhead_bps=1500,
    )
    lean_low = asyncio.run(validate_with_lean(tiered["low"].lean_input, settings=cfg))
    lean_med = asyncio.run(validate_with_lean(tiered["medium"].lean_input, settings=cfg))
    lean_high = asyncio.run(validate_with_lean(tiered["high"].lean_input, settings=cfg))
    tiers = EstimateTiers(
        low=TierEstimate(tier="low", label=TIER_METADATA["low"][0], description=TIER_METADATA["low"][1], materials=tiered["low"].materials, labor=tiered["low"].labor, totals=tiered["low"].totals, lean_validation=lean_low),
        medium=TierEstimate(tier="medium", label=TIER_METADATA["medium"][0], description=TIER_METADATA["medium"][1], materials=tiered["medium"].materials, labor=tiered["medium"].labor, totals=tiered["medium"].totals, lean_validation=lean_med),
        high=TierEstimate(tier="high", label=TIER_METADATA["high"][0], description=TIER_METADATA["high"][1], materials=tiered["high"].materials, labor=tiered["high"].labor, totals=tiered["high"].totals, lean_validation=lean_high),
    )
    return bs, loc, tiers


def test_recalculate_add_and_remove_materials_and_labor_lean4_verified():
    client = TestClient(app)
    bs, loc, tiers = _make_verified_base_estimate()
    base_mat_count = len(tiers.medium.materials)
    base_lab_count = len(tiers.medium.labor)
    base_grand = tiers.medium.totals.grand_total_usd

    # 1. Add custom material (explicit price) + auto-priced material + custom labor trade
    resp = client.post(
        "/api/estimate/recalculate",
        json={
            "estimate_id": "crud-test-001",
            "active_tier": "medium",
            "building_summary": bs.model_dump(),
            "location": loc.model_dump(),
            "tiers": tiers.model_dump(),
            "add_materials": [
                {
                    "name": "White Oak Hardwood Flooring",
                    "category": "interior_finishes",
                    "specification": "3/4-in select white oak",
                    "quantity": 450,
                    "unit": "sq_ft",
                    "adjusted_unit_cost_usd": 9.50,
                },
                {
                    "name": "Architectural Roof Skylight",
                    "category": "windows_doors",
                    "specification": "Auto-priced skylight",
                    "quantity": 2,
                    "unit": "skylight_ea",
                },
            ],
            "add_labor": [
                {
                    "trade": "Custom Tile & Stone Installer",
                    "hours": 24,
                    "adjusted_hourly_rate_usd": 85.00,
                }
            ],
            "teach_rl": False,
        },
    )
    assert resp.status_code == 200, resp.text
    out = resp.json()
    assert len(out["materials"]) == base_mat_count + 2
    assert len(out["labor"]) == base_lab_count + 1
    assert out["totals"]["grand_total_usd"] > base_grand
    assert out["lean_validation"]["valid"] is True
    assert out["report_certificate"]["verified"] is True
    assert out["report_certificate"]["all_tiers_verified"] is True
    assert out["report_certificate"]["tier_ordering_verified"] is True

    # 2. Remove the newly added material & labor items
    added_mat_id = out["materials"][-1]["id"]
    added_lab_id = out["labor"][-1]["id"]
    resp2 = client.post(
        "/api/estimate/recalculate",
        json={
            "estimate_id": "crud-test-001",
            "active_tier": "medium",
            "building_summary": bs.model_dump(),
            "location": loc.model_dump(),
            "tiers": out["tiers"],
            "remove_material_ids": [added_mat_id],
            "remove_labor_ids": [added_lab_id],
            "teach_rl": False,
        },
    )
    assert resp2.status_code == 200
    out2 = resp2.json()
    assert len(out2["materials"]) == base_mat_count + 1
    assert len(out2["labor"]) == base_lab_count
    assert out2["totals"]["grand_total_usd"] < out["totals"]["grand_total_usd"]
    assert out2["lean_validation"]["valid"] is True
    assert out2["report_certificate"]["verified"] is True

    # 3. Attempting to remove ALL materials must fail cleanly (protects Lean 4 non-empty invariant)
    all_mat_ids = [m["id"] for m in out2["materials"]]
    resp_err = client.post(
        "/api/estimate/recalculate",
        json={
            "estimate_id": "crud-test-001",
            "active_tier": "medium",
            "building_summary": bs.model_dump(),
            "location": loc.model_dump(),
            "tiers": out2["tiers"],
            "remove_material_ids": all_mat_ids,
            "teach_rl": False,
        },
    )
    assert resp_err.status_code == 400
    assert resp_err.json()["error"] == "INVALID_RECALCULATION_EDIT"


def test_natural_language_chat_editor_add_update_remove_and_qa():
    client = TestClient(app)
    bs, loc, tiers = _make_verified_base_estimate()
    cur_bs = bs.model_dump()
    cur_tiers = tiers.model_dump()
    cur_tier_key = "medium"

    # Turn 1: Compound NL command — add white oak flooring + set overhead to 12%
    r1 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "Add 450 sq ft of white oak hardwood flooring at $9.50/sqft and set overhead to 12%",
            "active_tier": cur_tier_key,
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r1.status_code == 200, r1.text
    d1 = r1.json()
    assert d1["mutated"] is True
    assert d1["parser_mode"] == "deterministic"
    assert d1["totals"]["overhead_bps"] == 1200
    assert any("white oak" in m["name"].lower() for m in d1["materials"])
    assert d1["lean_validation"]["valid"] is True
    assert d1["report_certificate"]["verified"] is True
    cur_tiers = d1["tiers"]

    # Turn 2: Add custom labor via natural language
    r2 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "Add 24 hours of custom tile installer labor at $85/hr",
            "active_tier": cur_tier_key,
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r2.status_code == 200
    d2 = r2.json()
    assert d2["mutated"] is True
    assert d2["delta_usd"] > 0
    assert any("tile installer" in l["trade"].lower() for l in d2["labor"])
    assert d2["report_certificate"]["verified"] is True
    cur_tiers = d2["tiers"]

    # Turn 3: Percentage adjustment + remove item
    r3 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "Increase plumbing by 15% and remove white oak hardwood flooring",
            "active_tier": cur_tier_key,
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r3.status_code == 200
    d3 = r3.json()
    assert d3["mutated"] is True
    assert not any("white oak" in m["name"].lower() for m in d3["materials"])
    assert d3["report_certificate"]["verified"] is True
    cur_tiers = d3["tiers"]

    # Turn 4: Switch project mode via natural language to Kitchen & Bath Renovation
    r4 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "Switch this to a 750 sqft kitchen and bath renovation",
            "active_tier": cur_tier_key,
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r4.status_code == 200
    d4 = r4.json()
    assert d4["mutated"] is True
    assert d4["building_summary"]["project_mode"] == "renovation"
    assert d4["building_summary"]["renovation_scope"] == "kitchen_bath"
    assert d4["building_summary"]["conditioned_sqft"] == 750.0
    assert "foundation" not in {m["category"] for m in d4["materials"]}
    assert d4["report_certificate"]["verified"] is True
    cur_bs = d4["building_summary"]
    cur_tiers = d4["tiers"]

    # Turn 5: Switch active tier to HIGH
    r5 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "Switch to high tier",
            "active_tier": cur_tier_key,
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r5.status_code == 200
    d5 = r5.json()
    assert d5["active_tier"] == "high"
    assert d5["totals"]["grand_total_usd"] == cur_tiers["high"]["totals"]["grand_total_usd"]

    # Turn 6: Grounded natural-language Q&A about the plan
    r6 = client.post(
        "/api/estimate/chat",
        json={
            "estimate_id": "chat-test-001",
            "message": "What rooms were read from the plan?",
            "active_tier": "high",
            "building_summary": cur_bs,
            "location": loc.model_dump(),
            "tiers": cur_tiers,
            "teach_rl": False,
        },
    )
    assert r6.status_code == 200
    d6 = r6.json()
    assert d6["mutated"] is False
    assert d6["parser_mode"] == "qa_only"
    assert "Kitchen" in d6["reply"]
    assert "renovation" in d6["reply"].lower()
