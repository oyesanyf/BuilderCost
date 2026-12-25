"""Lean 4 Formal Regression Test Suite.

Combines:
1. Native Lean 4 compiled kernel proof regression checks (`BuilderCost.Regression` + `--regression` CLI).
2. Zero-`sorry` audit across all Lean 4 theorem modules.
3. End-to-end Python -> Lean 4 formal regression matrix across New Construction, Renovation scopes,
   Addition + Remodel, Manual Item CRUD, Natural-Language Chat mutations, and Negative Tamper rejections.
4. Workspace Skills verification (`.agents/skills/*/SKILL.md`).
"""
from __future__ import annotations

import asyncio
import json
from pathlib import Path
import re
import subprocess

from app.build_spec import apply_build_spec_to_extraction
from app.chat_editor import process_estimate_chat
from app.config import get_settings
from app.estimator import TIER_METADATA, build_tiered_estimates, recalculate_tiered_estimates_from_overrides
from app.geocoder import geocode_location
from app.lean_bridge import validate_with_lean
from app.pricing_engine import price_components_and_labor
from app.schemas import (
    BuildSpecOptions,
    BuildingSummary,
    EstimateChatRequest,
    EstimateTiers,
    ExtractedBuildingSummary,
    ExtractedComponentSpec,
    ExtractedDiagramData,
    ExtractedLaborHint,
    LaborItemAdd,
    MaterialItemAdd,
    TierEstimate,
)

REPO_ROOT = Path(__file__).resolve().parents[1]


def test_zero_sorry_in_all_lean4_proofs_including_regression():
    lean_root = REPO_ROOT / "lean_validator"
    lean_files = [
        lean_root / "BuilderCost.lean",
        lean_root / "Main.lean",
        *(lean_root / "BuilderCost").glob("*.lean"),
    ]
    assert len(lean_files) >= 5
    regression_file = lean_root / "BuilderCost" / "Regression.lean"
    assert regression_file.exists(), "BuilderCost/Regression.lean must exist"
    reg_src = regression_file.read_text(encoding="utf-8")
    assert "theorem appendMaterial_preserves_valid" in reg_src
    assert "theorem appendLabor_preserves_valid" in reg_src
    assert "theorem updateOverhead_preserves_valid" in reg_src
    assert "theorem tierMonotone_grandTotal" in reg_src

    for lf in lean_files:
        text = lf.read_text(encoding="utf-8")
        assert not re.search(r"\bsorry\b", text), f"Found forbidden 'sorry' in {lf}"


def test_lean4_native_regression_cli_passes_all_cases():
    cfg = get_settings()
    exe = cfg.resolved_lean_exe()
    assert exe.exists(), f"Compiled Lean 4 validator binary not found at {exe}"

    proc = subprocess.run(
        [str(exe), "--regression"],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, f"Lean 4 --regression failed: stdout={proc.stdout} stderr={proc.stderr}"
    payload = json.loads(proc.stdout.strip())
    assert payload["passed"] is True
    assert payload["theorem_suite"] == "BuilderCost.Regression"
    assert payload["total_cases"] >= 8
    assert payload["passed_cases"] == payload["total_cases"]
    assert payload["failed_cases"] == []


def test_workspace_skills_present_with_valid_frontmatter():
    expected_skills = (
        "plan-renovation-estimator",
        "estimate-chat-editor",
        "lean4-regression-verifier",
    )
    for skill_name in expected_skills:
        skill_md = REPO_ROOT / ".agents" / "skills" / skill_name / "SKILL.md"
        assert skill_md.exists(), f"Missing workspace skill: {skill_md}"
        content = skill_md.read_text(encoding="utf-8")
        assert content.startswith("---\n"), f"{skill_md} missing YAML frontmatter"
        assert f"name: {skill_name}" in content
        assert "description:" in content


def test_lean4_end_to_end_regression_across_mutations_and_tamper_matrix():
    """End-to-end Lean 4 regression verifying that every valid workflow step passes Lean 4
    and every arithmetic/schema corruption is caught and rejected with exit code 2."""
    cfg = get_settings()
    loc = asyncio.run(geocode_location("Lanham, MD, USA", settings=cfg, allow_live_network=False))

    # 1. Start from a Renovation Kitchen & Bath baseline
    extracted = ExtractedDiagramData(
        building_summary=ExtractedBuildingSummary(
            building_type="Residential Renovation",
            project_mode="renovation",
            renovation_scope="kitchen_bath",
            stories=1,
            footprint_sqft=700.0,
            conditioned_sqft=700.0,
            dimensions_ft="28 x 25",
            rooms=["Kitchen", "Primary Bath", "Hall Bath"],
        ),
        components=[
            ExtractedComponentSpec(name="Kitchen Remodel", category="interior_finishes", specification="Base", quantity=700.0, unit="sq_ft")
        ],
        labor_hints=[ExtractedLaborHint(trade="Remodel Carpentry", hours=110.0)],
    )
    synth, _ = apply_build_spec_to_extraction(
        extracted,
        BuildSpecOptions(project_mode="renovation", renovation_scope="kitchen_bath", override_area=700.0),
        loc,
        reconcile_full_takeoff=True,
    )
    pm, pl = asyncio.run(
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
        priced_materials=pm,
        priced_labor=pl,
        overhead_bps=1500,
    )

    # Every tier MUST pass Lean 4
    lean_map = {k: asyncio.run(validate_with_lean(tiered[k].lean_input, settings=cfg)) for k in ("low", "medium", "high")}
    assert all(r.valid and r.exit_code == 0 for r in lean_map.values())

    # 2. Manual Item CRUD regression: add material + add labor -> Lean 4 proves all 3 tiers & monotonicity
    recomputed, overrides_cnt, _ = recalculate_tiered_estimates_from_overrides(
        building_summary=bs,
        location=loc,
        existing_tiers={k: (tiered[k].materials, tiered[k].labor) for k in ("low", "medium", "high")},
        active_tier="medium",
        overhead_bps=1500,
        material_overrides={},
        labor_overrides={},
        add_materials=[
            MaterialItemAdd(
                name="Custom Quartz Waterfall Island",
                category="interior_finishes",
                quantity=1.0,
                unit="unit",
                adjusted_unit_cost_usd=5200.00,
            )
        ],
        add_labor=[
            LaborItemAdd(
                trade="Stone Fabrication & Setting Crew",
                hours=16.0,
                adjusted_hourly_rate_usd=95.00,
            )
        ],
    )
    assert overrides_cnt == 2
    for tk in ("low", "medium", "high"):
        lres = asyncio.run(validate_with_lean(recomputed[tk].lean_input, settings=cfg))
        assert lres.valid and lres.exit_code == 0
        assert recomputed[tk].totals.grand_total_cents > tiered[tk].totals.grand_total_cents
    assert (
        recomputed["low"].totals.grand_total_cents
        <= recomputed["medium"].totals.grand_total_cents
        <= recomputed["high"].totals.grand_total_cents
    )

    # 3. Multi-turn Natural-Language Chat mutation regression verified by Lean 4 at every step
    tiers_obj = EstimateTiers(
        low=TierEstimate(tier="low", label=TIER_METADATA["low"][0], description=TIER_METADATA["low"][1], materials=recomputed["low"].materials, labor=recomputed["low"].labor, totals=recomputed["low"].totals, lean_validation=asyncio.run(validate_with_lean(recomputed["low"].lean_input, settings=cfg))),
        medium=TierEstimate(tier="medium", label=TIER_METADATA["medium"][0], description=TIER_METADATA["medium"][1], materials=recomputed["medium"].materials, labor=recomputed["medium"].labor, totals=recomputed["medium"].totals, lean_validation=asyncio.run(validate_with_lean(recomputed["medium"].lean_input, settings=cfg))),
        high=TierEstimate(tier="high", label=TIER_METADATA["high"][0], description=TIER_METADATA["high"][1], materials=recomputed["high"].materials, labor=recomputed["high"].labor, totals=recomputed["high"].totals, lean_validation=asyncio.run(validate_with_lean(recomputed["high"].lean_input, settings=cfg))),
    )
    chat_steps = [
        "Add 300 sq ft heated porcelain bath tile at $18/sqft and set overhead to 12%",
        "Increase plumbing by 10%",
        "Remove Custom Quartz Waterfall Island",
    ]
    cur_bs = bs
    cur_tiers = tiers_obj
    for msg in chat_steps:
        res = asyncio.run(
            process_estimate_chat(
                EstimateChatRequest(
                    estimate_id="lean4-reg-chat",
                    message=msg,
                    active_tier="medium",
                    building_summary=cur_bs,
                    location=loc,
                    tiers=cur_tiers,
                    teach_rl=False,
                ),
                cfg=cfg,
                allow_ai_fallback=False,
            )
        )
        assert res.mutated is True
        assert res.lean_validation.valid is True
        assert res.report_certificate.verified is True
        assert res.report_certificate.all_tiers_verified is True
        assert res.report_certificate.tier_ordering_verified is True
        cur_bs = res.building_summary
        cur_tiers = res.tiers

    # 4. Negative Tamper Anti-Regression Matrix (Lean 4 MUST REJECT every corruption with exit_code=2!)
    valid_lean_input = recomputed["medium"].lean_input

    tampered_cases = [
        ("grand_total_plus_1_cent", valid_lean_input.model_copy(update={"grand_total_cents": valid_lean_input.grand_total_cents + 1})),
        ("stale_overhead_bps", valid_lean_input.model_copy(update={"overhead_bps": 1200})),
        ("empty_components", valid_lean_input.model_copy(update={"components": []})),
        ("empty_labor", valid_lean_input.model_copy(update={"labor": []})),
        ("oversized_conditioned_sqft", valid_lean_input.model_copy(update={"conditioned_sqft_milli": valid_lean_input.footprint_sqft_milli * 3})),
        (
            "non_canonical_category",
            valid_lean_input.model_copy(
                update={
                    "components": [
                        valid_lean_input.components[0].model_copy(update={"category": "invalid_custom_cat"}),
                        *valid_lean_input.components[1:],
                    ]
                }
            ),
        ),
    ]
    for label, bad_input in tampered_cases:
        bad_res = asyncio.run(validate_with_lean(bad_input, settings=cfg))
        assert bad_res.valid is False, f"Tampered regression case '{label}' unexpectedly passed Lean 4!"
        assert bad_res.exit_code == 2
        assert len(bad_res.errors) >= 1
