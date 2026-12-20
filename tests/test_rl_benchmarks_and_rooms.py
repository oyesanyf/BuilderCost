"""Tests for Continuous RL, Current-Year Global Benchmarks, Poor-Image Auto-Enhancement,
Architectural Room Coding, and Blueprint Residential Address Auto-Detection.
"""
from __future__ import annotations

import io
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter
import pytest

from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client


def test_benchmarks_adapt_dynamically_to_current_and_future_years() -> None:
    from app.benchmarks import compute_year_escalation_factor, list_global_benchmarks, lookup_location_benchmark
    from app.schemas import LocationResponse

    md_loc = LocationResponse(
        query="9114 Sheridan St, Lanham, MD 20706",
        display_name="9114 Sheridan Street, Lanham, Prince George's County, Maryland, 20706, United States",
        country_code="US",
        latitude=38.9759,
        longitude=-76.8533,
        geocode_source="nominatim",
        material_multiplier=1.14,
        material_multiplier_bps=11400,
        labor_multiplier=1.20,
        labor_multiplier_bps=12000,
        currency_code="USD",
        fx_rate_from_usd=1.0,
        fx_source="usd_base",
    )

    b2026 = lookup_location_benchmark(md_loc, target_year=2026)
    b2029 = lookup_location_benchmark(md_loc, target_year=2029)
    assert b2026.mandatory_fire_sprinkler is True
    assert 185.0 <= b2026.hard_low_psf <= 200.0
    assert 240.0 <= b2026.hard_high_psf <= 265.0
    assert b2029.hard_mid_psf > b2026.hard_mid_psf * 1.10
    assert "2029" in b2029.benchmark_source

    yr, factor_ng = compute_year_escalation_factor("NG", target_year=2028)
    assert yr == 2028 and factor_ng > 1.10

    catalog = list_global_benchmarks(target_year=2027)
    assert len(catalog) >= 25
    assert all(row["benchmark_year"] == 2027 for row in catalog)


def test_poor_quality_blurry_low_contrast_image_is_auto_enhanced() -> None:
    from app.diagram_loader import load_diagram_bytes

    # Synthesize a deliberately small, faint, blurry blueprint image
    img = Image.new("RGB", (480, 320), (222, 224, 226))
    draw = ImageDraw.Draw(img)
    draw.rectangle([40, 40, 440, 280], outline=(165, 168, 170), width=2)
    draw.line([(240, 40), (240, 280)], fill=(170, 170, 170), width=2)
    draw.line([(40, 160), (440, 160)], fill=(170, 170, 170), width=2)
    img = img.filter(ImageFilter.GaussianBlur(radius=1.8))

    buf = io.BytesIO()
    img.save(buf, format="PNG")
    loaded = load_diagram_bytes("blurry_plan.png", buf.getvalue())

    assert loaded.image_quality is not None
    assert loaded.image_quality.was_enhanced is True
    assert loaded.image_quality.quality_score_after > loaded.image_quality.quality_score_before
    assert any("upscaled" in e for e in loaded.image_quality.enhancements_applied)
    assert any("auto_contrast" in e for e in loaded.image_quality.enhancements_applied)


def test_blueprint_address_detection_and_room_coding_and_md_benchmark_estimate(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from app.diagram_loader import extract_residential_address_from_text

    sample_title = "KADY GROUP INC.\n9114 SHERIDAN ST.,\nLANHAM, MD\n20706\nA03 LOWER LEVEL PLAN"
    detected = extract_residential_address_from_text(sample_title)
    assert detected is not None
    assert "9114 SHERIDAN ST" in detected.upper()
    assert "20706" in detected

    with MockAIHTTPServer() as mock:
        # Simulate Vision AI detecting a Maryland street address directly from an uploaded image
        mock.state.extraction_payload["building_summary"]["detected_address"] = "9114 Sheridan St, Lanham, MD 20706"
        mock.state.extraction_payload["building_summary"]["conditioned_sqft"] = 2291.0
        mock.state.extraction_payload["building_summary"]["footprint_sqft"] = 1211.0
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        png_path = FIXTURES_DIR / "sample_house_2story.png"
        with png_path.open("rb") as f:
            insp = client.post("/api/diagram/inspect", files={"diagram": ("sample_house_2story.png", f, "image/png")})
        assert insp.status_code == 200, insp.text
        insp_data = insp.json()
        assert insp_data["image_quality"]["quality_score_after"] > 0

        with png_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",  # default placeholder -> should auto-apply detected MD address!
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                    "use_diagram_address": "true",
                    "overhead_bps": "1500",
                },
            )
        assert resp.status_code == 200, resp.text
        data = resp.json()

        # 1. Blueprint address auto-applied & Maryland benchmark hit!
        assert data["diagram"]["address_auto_applied"] is True
        assert "9114 Sheridan St" in data["diagram"]["detected_address"]
        assert "maryland" in data["location"]["display_name"].lower() or "lanham" in data["location"]["query"].lower()
        assert data["lean_validation"]["valid"] is True
        assert data["report_certificate"]["verified"] is True

        # 2. Realistic MD total ($465k-$615k range for 2,291 sf) & itemized NFPA 13D sprinkler + permits
        med_total = data["totals"]["grand_total_usd"]
        assert 450_000 <= med_total <= 620_000, f"Expected realistic MD total, got ${med_total:,.2f}"
        mat_names = " | ".join(m["name"].lower() for m in data["materials"])
        assert "nfpa 13d" in mat_names or "sprinkler" in mat_names
        assert "permit" in mat_names
        assert "debris" in mat_names

        # 3. Every room coded & stamped onto annotated image
        schedule = data["diagram"]["room_schedule"]
        assert len(schedule) >= 6
        codes = [r["code"] for r in schedule]
        assert len(set(codes)) == len(codes), "Room codes must be unique!"
        assert all(c.startswith("RM-") for c in codes)
        assert data["diagram"]["annotated_preview_data_url"].startswith("data:image/png;base64,")

        # 4. 5-phase benchmark rollup present and aligned
        bc = data["benchmark_comparison"]
        assert bc is not None
        assert bc["in_benchmark_range"] is True
        assert len(bc["five_phase_breakdown"]) == 5


def test_continuous_rl_bandit_td0_pricing_feedback_and_jsonl_export(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    rl_db = tmp_path / "rl_continuous_test.db"
    monkeypatch.setenv("RL_DB_PATH", str(rl_db))

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        png_path = FIXTURES_DIR / "sample_house_2story.png"

        # Episode 1
        with png_path.open("rb") as f:
            r1 = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                },
            )
        assert r1.status_code == 200, r1.text
        d1 = r1.json()
        assert d1["rl_step"]["episode_recorded"] is True
        assert d1["rl_step"]["total_episodes"] == 1
        assert d1["rl_step"]["lean_reward"] > 0

        # Submit human-in-the-loop RL feedback: rating + actual unit price + extraction lesson
        framing_item = next(m for m in d1["materials"] if m["category"] == "framing")
        orig_unit_usd = framing_item["base_unit_cost_usd"]
        target_unit_usd = round(orig_unit_usd * 1.45, 2)

        fb = client.post(
            "/api/rl/feedback",
            json={
                "estimate_id": d1["estimate_id"],
                "rating": 5,
                "extraction_note": "Always verify detached garage roof framing and slab footings.",
                "price_corrections": [
                    {
                        "name": framing_item["name"],
                        "category": framing_item["category"],
                        "unit": framing_item["unit"],
                        "actual_unit_usd": target_unit_usd,
                        "static_baseline_usd": orig_unit_usd,
                        "country_code": "US",
                    }
                ],
            },
        )
        assert fb.status_code == 200, fb.text
        fb_data = fb.json()
        assert fb_data["pricing_updates_applied"] == 1
        assert fb_data["extraction_lesson_stored"] is True
        assert fb_data["rl_status"]["learned_pricing_entries"] >= 1
        assert fb_data["rl_status"]["learned_extraction_lessons"] >= 1

        # Episode 2 should automatically apply the TD(0) learned price calibration & move closer to target!
        with png_path.open("rb") as f:
            r2 = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                },
            )
        assert r2.status_code == 200, r2.text
        d2 = r2.json()
        assert d2["rl_step"]["total_episodes"] == 2
        assert any("detached garage" in l.lower() for l in d2["rl_step"]["lessons_applied"])
        framing_after = next(m for m in d2["materials"] if m["category"] == "framing")
        assert framing_after["base_unit_cost_usd"] > orig_unit_usd, (
            f"Expected RL TD(0) to calibrate framing price upward from {orig_unit_usd}, got {framing_after['base_unit_cost_usd']}"
        )
        assert "RL-Calibrated" in framing_after["source_name"]

        # Verify /api/rl/status and /api/rl/export JSONL
        st = client.get("/api/rl/status")
        assert st.status_code == 200
        assert st.json()["total_episodes"] == 2

        exp = client.get("/api/rl/export")
        assert exp.status_code == 200
        lines = [ln for ln in exp.text.splitlines() if ln.strip()]
        assert len(lines) == 2
