from __future__ import annotations

import asyncio
import io
from pathlib import Path

from fastapi.testclient import TestClient
from openpyxl import load_workbook

from app.benchmarks import evaluate_benchmark_alignment
from app.build_spec import apply_build_spec_to_extraction
from app.config import get_settings
from app.diagram_loader import (
    _score_pdf_page_for_floorplan,
    extract_permit_specs_from_text,
    load_diagram_bytes,
)
from app.estimator import build_tiered_estimates
from app.excel_report import build_certified_excel_workbook
from app.geocoder import geocode_location
from app.lean_bridge import validate_with_lean
from app.main import app
from app.pricing_engine import price_components_and_labor
from app.report_verifier import verify_report_with_lean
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


def _make_minimal_text_pdf(pages: list[str]) -> bytes:
    """Create a valid multi-page PDF with real embedded Helvetica text streams readable by pypdfium2."""
    objects: list[bytes] = []
    objects.append(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n")

    page_obj_ids: list[int] = []
    # Object 2 = Pages, Object 3 = Font
    next_id = 4
    page_objs: list[bytes] = []
    for text in pages:
        content_id = next_id
        page_id = next_id + 1
        next_id += 2
        page_obj_ids.append(page_id)

        lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
        stream_cmds = ["BT", "/F1 11 Tf", "50 740 Td", "15 TL"]
        for ln in lines:
            safe = ln.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
            stream_cmds.append(f"({safe}) Tj T*")
        stream_cmds.append("ET")
        stream_bytes = "\n".join(stream_cmds).encode("latin-1", errors="ignore")
        page_objs.append(
            f"{content_id} 0 obj\n<< /Length {len(stream_bytes)} >>\nstream\n".encode("ascii")
            + stream_bytes
            + b"\nendstream\nendobj\n"
        )
        page_objs.append(
            f"{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n".encode("ascii")
        )

    kids = " ".join(f"{pid} 0 R" for pid in page_obj_ids)
    objects.append(f"2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {len(page_obj_ids)} >>\nendobj\n".encode("ascii"))
    objects.append(b"3 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n")
    objects.extend(page_objs)

    buf = io.BytesIO()
    buf.write(b"%PDF-1.4\n")
    offsets: list[int] = [0]
    for obj in objects:
        offsets.append(buf.tell())
        buf.write(obj)
    xref_pos = buf.tell()
    buf.write(f"xref\n0 {len(objects) + 1}\n".encode("ascii"))
    buf.write(b"0000000000 65535 f \n")
    for off in offsets[1:]:
        buf.write(f"{off:010d} 00000 n \n".encode("ascii"))
    buf.write(
        f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("ascii")
    )
    return buf.getvalue()


def test_renovation_pdf_text_auto_detection_kitchen_bath():
    text = """
    SHEET A00 COVER SHEET — RESIDENTIAL INTERIOR ALTERATION PERMIT
    412 MAPLE AVENUE, SILVER SPRING, MD 20910
    SHEET D1.0 DEMOLITION PLAN: REMOVE EXISTING CABINETS AND TILE WALL TO BE REMOVED
    EXISTING TO REMAIN (E.T.R.): EXISTING FOUNDATION AND EXISTING ROOF TO REMAIN
    SHEET A1.1 PROPOSED KITCHEN REMODEL & PRIMARY BATH RENOVATION
    RENOVATED AREA: 650 SQ FT
    ROOMS: KITCHEN, PRIMARY BATH, POWDER ROOM, PANTRY
    NOTES: CUSTOM KITCHEN ISLAND, WALK-IN SHOWER, DIRECT-VENT GAS FIREPLACE, 240V EV CHARGER
    """
    specs = extract_permit_specs_from_text(text)
    assert specs.detected_project_mode == "renovation"
    assert specs.detected_renovation_scope == "kitchen_bath"
    assert specs.has_demolition_plan is True
    assert specs.has_existing_to_remain is True
    assert specs.affected_sqft == 650.0
    assert "Kitchen" in specs.detected_rooms
    assert "Primary Bath" in specs.detected_rooms
    assert "Direct-Vent Gas Fireplace" in specs.plan_extracted_notes
    assert "240V EV Charger Dedicated Circuit" in specs.plan_extracted_notes


def test_addition_remodel_pdf_text_auto_detection():
    text = """
    SHEET A1.0 EXISTING FLOOR PLAN — EXISTING WALLS TO REMAIN
    SHEET D1 DEMOLITION PLAN — REMOVE BEARING WALL FOR OPENING
    SHEET A2.0 PROPOSED REAR ADDITION & REMODEL PLAN
    PROPOSED ADDITION AREA: 480 SQ FT
    TOTAL FINISHED AREA: 1,680 SQ FT
    STRUCTURAL NOTE: INSTALL 3-PLY LVL BEAM FLUSH HEADER
    ROOMS: GREAT ROOM, KITCHEN, PRIMARY BEDROOM, PRIMARY BATH
    """
    specs = extract_permit_specs_from_text(text)
    assert specs.detected_project_mode == "addition_remodel"
    assert specs.has_addition_scope is True
    assert specs.has_demolition_plan is True
    assert specs.addition_detected_sqft == 480.0
    assert specs.detected_sqft == 1680.0


def test_new_build_civil_notes_do_not_false_trigger_renovation():
    # Civil site sheets on ground-up new homes say "existing grade" / "existing water main" — must stay new_build!
    text = """
    NEW SINGLE FAMILY DWELLING — 9114 SHERIDAN STREET, LANHAM, MD 20706
    EXISTING GRADE CONTOURS AND EXISTING WATER MAIN CONNECTION VIA WSSC
    UPPER LEVEL: 1,211 SQ FT  LOWER LEVEL: 1,080 SQ FT  TOTAL FINISHED AREA: 2,291 SQ FT
    MANDATORY NFPA 13D FIRE SPRINKLER SYSTEM  4-INCH BRICK VENEER FRONT
    """
    specs = extract_permit_specs_from_text(text)
    assert specs.detected_project_mode == "new_build"
    assert specs.detected_sqft == 2291.0
    assert specs.has_fire_sprinkler_nfpa13d is True


def test_floorplan_page_scorer_prefers_proposed_remodel_sheet():
    cover = _score_pdf_page_for_floorplan(0, "COVER SHEET A00 GENERAL NOTES CODE NOTES")
    demo = _score_pdf_page_for_floorplan(1, "SHEET D1 DEMOLITION PLAN KITCHEN BATH")
    proposed = _score_pdf_page_for_floorplan(2, "SHEET A1.1 PROPOSED REMODEL FLOOR PLAN KITCHEN BATH LIVING")
    assert proposed > demo > cover


def test_multipage_renovation_pdf_loader_and_inspect_endpoint():
    pdf_bytes = _make_minimal_text_pdf(
        [
            "COVER SHEET A00\nRESIDENTIAL INTERIOR ALTERATION\n412 MAPLE AVE, SILVER SPRING, MD 20910",
            "SHEET D1 DEMOLITION PLAN\nREMOVE EXISTING KITCHEN WALL\nEXISTING TO REMAIN",
            "SHEET A1.1 PROPOSED REMODEL FLOOR PLAN\nKITCHEN REMODEL & PRIMARY BATH\nRENOVATED AREA: 720 SQ FT",
        ]
    )
    loaded = load_diagram_bytes("kitchen_remodel_permit.pdf", pdf_bytes)
    assert loaded.page_count == 3
    assert loaded.selected_page == 3
    assert loaded.detected_address and "412 MAPLE" in loaded.detected_address.upper()
    assert loaded.permit_specs is not None
    assert loaded.permit_specs.detected_project_mode == "renovation"
    assert loaded.permit_specs.detected_renovation_scope == "kitchen_bath"
    assert loaded.permit_specs.affected_sqft == 720.0

    client = TestClient(app)
    resp = client.post(
        "/api/diagram/inspect",
        files={"diagram": ("kitchen_remodel_permit.pdf", pdf_bytes, "application/pdf")},
    )
    assert resp.status_code == 200
    body = resp.json()
    assert body["selected_page"] == 3
    assert body["permit_specs"]["detected_project_mode"] == "renovation"
    assert body["permit_specs"]["detected_renovation_scope"] == "kitchen_bath"


def _run_pipeline_for_mode(
    *,
    project_mode: str,
    renovation_scope: str = "auto",
    sqft: float = 1200.0,
    addition_sqft: float | None = None,
    plan_notes: list[str] | None = None,
):
    cfg = get_settings()
    loc = asyncio.run(geocode_location("Lanham, MD, USA", settings=cfg, allow_live_network=False))
    base_extracted = ExtractedDiagramData(
        building_summary=ExtractedBuildingSummary(
            building_type="Single-Family Residential",
            stories=1,
            footprint_sqft=sqft,
            conditioned_sqft=sqft,
            dimensions_ft="40 x 30",
            rooms=["Kitchen", "Living Room", "Primary Bath", "Primary Bedroom"],
        ),
        components=[
            ExtractedComponentSpec(
                name="Direct-Vent Gas Fireplace Insert",
                category="interior_finishes",
                specification="Plan-specified fireplace",
                quantity=1.0,
                unit="fireplace_ea",
            )
        ]
        if plan_notes
        else [
            ExtractedComponentSpec(
                name="Drywall",
                category="interior_finishes",
                specification="Base",
                quantity=sqft,
                unit="sq_ft",
            )
        ],
        labor_hints=[ExtractedLaborHint(trade="General Carpentry", hours=120.0)],
    )
    spec = BuildSpecOptions(
        project_mode=project_mode,  # type: ignore[arg-type]
        renovation_scope=renovation_scope,  # type: ignore[arg-type]
        addition_sqft=addition_sqft,
        override_area=sqft,
    )
    synth, applied = apply_build_spec_to_extraction(
        base_extracted,
        spec,
        loc,
        reconcile_full_takeoff=True,
        mandatory_fire_sprinkler=False,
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
    lean_res = {}
    for tk in ("low", "medium", "high"):
        lean_res[tk] = asyncio.run(validate_with_lean(tiered[tk].lean_input, settings=cfg))
    return loc, bs, synth, applied, tiered, lean_res


def test_all_renovation_scopes_lean4_verified_and_exclude_untouched_shells():
    _, _, _, _, new_tiers, new_lean = _run_pipeline_for_mode(project_mode="new_build", sqft=1200.0)
    assert all(new_lean[k].valid and new_lean[k].exit_code == 0 for k in ("low", "medium", "high"))
    new_med_total = new_tiers["medium"].totals.grand_total_usd

    scopes_to_check = [
        ("renovation", "cosmetic_refresh", {"foundation", "sitework", "roofing", "exterior", "framing"}),
        ("renovation", "kitchen_bath", {"foundation", "sitework", "roofing", "exterior"}),
        ("renovation", "basement_finish", {"foundation", "sitework", "roofing", "exterior"}),
        ("renovation", "interior_gut", {"foundation", "sitework", "roofing", "exterior"}),
        ("renovation", "structural_remodel", {"foundation", "sitework"}),
        ("addition_remodel", "structural_remodel", set()),
    ]

    totals_by_scope: dict[str, float] = {}
    for pmode, rscope, forbidden_cats in scopes_to_check:
        loc, bs, synth, _, tiered, lean_res = _run_pipeline_for_mode(
            project_mode=pmode,
            renovation_scope=rscope,
            sqft=1200.0,
            addition_sqft=450.0 if pmode == "addition_remodel" else None,
            plan_notes=["Direct-Vent Gas Fireplace"] if rscope == "kitchen_bath" else None,
        )
        assert bs.project_mode == pmode
        assert bs.renovation_scope == rscope

        # Lean 4 formally proves EVERY tier
        for tk in ("low", "medium", "high"):
            assert lean_res[tk].valid is True, f"{pmode}/{rscope}/{tk} failed Lean 4: {lean_res[tk].errors}"
            assert lean_res[tk].exit_code == 0

        # Strict tier ordering
        assert (
            tiered["low"].totals.grand_total_cents
            <= tiered["medium"].totals.grand_total_cents
            <= tiered["high"].totals.grand_total_cents
        )

        # Untouched new-build structural divisions MUST NOT appear
        present_cats = {m.category for m in tiered["medium"].materials}
        for forbidden in forbidden_cats:
            assert forbidden not in present_cats, f"Unexpected category '{forbidden}' in {pmode}/{rscope}"

        # Specialty plan feature preservation check
        if rscope == "kitchen_bath":
            assert any("fireplace" in m.name.lower() for m in tiered["medium"].materials)

        # Benchmark & 5-phase partition sums to 100%
        bc = evaluate_benchmark_alignment(
            location=loc,
            conditioned_sqft=bs.conditioned_sqft,
            totals_low=tiered["low"].totals,
            totals_med=tiered["medium"].totals,
            totals_high=tiered["high"].totals,
            materials_low=tiered["low"].materials,
            materials_med=tiered["medium"].materials,
            materials_high=tiered["high"].materials,
            labor_low=tiered["low"].labor,
            labor_med=tiered["medium"].labor,
            labor_high=tiered["high"].labor,
            project_mode=pmode,
            renovation_scope=rscope,
        )
        assert bc.project_mode == pmode
        assert len(bc.five_phase_breakdown) == 5
        phase_med_sum = round(sum(p.medium_usd for p in bc.five_phase_breakdown), 2)
        assert abs(phase_med_sum - tiered["medium"].totals.grand_total_usd) <= 0.10

        totals_by_scope[f"{pmode}:{rscope}"] = tiered["medium"].totals.grand_total_usd

    # Realistic cost ordering: Cosmetic Refresh < Basement Finish < New Ground-Up Build
    assert totals_by_scope["renovation:cosmetic_refresh"] < totals_by_scope["renovation:basement_finish"]
    assert totals_by_scope["renovation:cosmetic_refresh"] < new_med_total
    assert totals_by_scope["renovation:interior_gut"] < new_med_total


def test_renovation_excel_report_has_9_sheets_and_project_mode():
    cfg = get_settings()
    loc, bs, _, _, tiered, lean_res = _run_pipeline_for_mode(
        project_mode="renovation",
        renovation_scope="kitchen_bath",
        sqft=750.0,
    )
    tiers_obj = EstimateTiers(
        low=TierEstimate(tier="low", label="Low", description="Low", materials=tiered["low"].materials, labor=tiered["low"].labor, totals=tiered["low"].totals, lean_validation=lean_res["low"]),
        medium=TierEstimate(tier="medium", label="Medium", description="Med", materials=tiered["medium"].materials, labor=tiered["medium"].labor, totals=tiered["medium"].totals, lean_validation=lean_res["medium"]),
        high=TierEstimate(tier="high", label="High", description="High", materials=tiered["high"].materials, labor=tiered["high"].labor, totals=tiered["high"].totals, lean_validation=lean_res["high"]),
    )
    cert = asyncio.run(
        verify_report_with_lean(
            estimate_id="reno-xlsx-test",
            building_summary=bs,
            location=loc,
            tiers=tiers_obj,
            precomputed_results=lean_res,
            settings=cfg,
        )
    )
    assert cert.verified is True
    xlsx_bytes = build_certified_excel_workbook(
        estimate_id="reno-xlsx-test",
        active_tier="medium",
        building_summary=bs.model_dump(),
        location=loc.model_dump(),
        tiers=tiers_obj.model_dump(),
        cert=cert,
    )
    wb = load_workbook(io.BytesIO(xlsx_bytes), data_only=False)
    assert len(wb.sheetnames) == 9
    assert "LOW Estimate" in wb.sheetnames
    assert "MEDIUM Estimate" in wb.sheetnames
    assert "HIGH Estimate" in wb.sheetnames
    exec_text = " ".join(
        str(cell.value) for row in wb["Executive Summary"].iter_rows() for cell in row if cell.value is not None
    )
    assert "Renovation" in exec_text
    assert "Kitchen Bath" in exec_text
