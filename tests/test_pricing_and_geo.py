"""Black-box tests for online/fallback pricing and US/International geocoding multipliers."""

from __future__ import annotations

import asyncio

import httpx
import pytest

from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client


@pytest.fixture(autouse=True)
def clear_pricing_and_geo_caches() -> None:
    """Reset in-memory BLS, geocode, and FX caches so network/fallback tests are deterministic."""
    import app.geocoder as geocoder
    import app.pricing_engine as pricing_engine

    pricing_engine._BLS_CACHE = None
    pricing_engine._WEB_SEARCH_CACHE.clear()
    geocoder._GEOCODE_CACHE.clear()
    geocoder._FX_CACHE = None


def _post_estimate(
    client,
    *,
    location: str,
    allow_live_pricing: bool,
    mock_url: str,
):
    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with png_path.open("rb") as f:
        return client.post(
            "/api/estimate",
            files={"diagram": ("sample_house_2story.png", f, "image/png")},
            data={
                "location": location,
                "ai_provider": "ollama",
                "auto_pull_ollama": "false",
                "allow_live_pricing": "true" if allow_live_pricing else "false",
            },
        )


def test_pricing_disabled_live_uses_transparent_regional_fallback(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = _post_estimate(
            client,
            location="Austin, TX, USA",
            allow_live_pricing=False,
            mock_url=mock.base_url,
        )
        assert resp.status_code == 200, resp.text
        data = resp.json()

        assert data["lean_validation"]["valid"] is True
        assert data["pricing_summary"]["live_api_count"] == 0
        assert data["pricing_summary"]["live_web_count"] == 0
        assert data["pricing_summary"]["fallback_count"] >= len(data["materials"])

        for mat in data["materials"]:
            assert mat["pricing_source"] == "regional_baseline_fallback"
            assert mat["fallback_reason"]
            assert mat["base_unit_cost_cents"] > 0
            assert mat["adjusted_total_cents"] > 0

        for lab in data["labor"]:
            assert lab["pricing_source"] == "regional_baseline_fallback"
            assert lab["fallback_reason"]
            assert lab["base_hourly_rate_cents"] > 0
            assert lab["adjusted_total_cents"] > 0


def test_pricing_unreachable_bls_and_bing_falls_back_transparently(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    orig_get = httpx.AsyncClient.get
    orig_post = httpx.AsyncClient.post

    async def patched_get(self, url, *args, **kwargs):
        url_str = str(url)
        if "bls.gov" in url_str or "bing.com" in url_str:
            raise httpx.ConnectTimeout("Simulated network block to BLS/Bing")
        return await orig_get(self, url, *args, **kwargs)

    async def patched_post(self, url, *args, **kwargs):
        url_str = str(url)
        if "bls.gov" in url_str or "bing.com" in url_str:
            raise httpx.ConnectTimeout("Simulated network block to BLS/Bing")
        return await orig_post(self, url, *args, **kwargs)

    monkeypatch.setattr(httpx.AsyncClient, "get", patched_get)
    monkeypatch.setattr(httpx.AsyncClient, "post", patched_post)

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = _post_estimate(
            client,
            location="Austin, TX, USA",
            allow_live_pricing=True,
            mock_url=mock.base_url,
        )
        assert resp.status_code == 200, resp.text
        data = resp.json()
        assert data["lean_validation"]["valid"] is True
        assert data["pricing_summary"]["fallback_count"] >= len(data["materials"])
        for mat in data["materials"]:
            assert mat["pricing_source"] == "regional_baseline_fallback"
            assert mat["fallback_reason"]


def test_live_pricing_mode_flags_sources_transparently(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = _post_estimate(
            client,
            location="Austin, TX, USA",
            allow_live_pricing=True,
            mock_url=mock.base_url,
        )
        assert resp.status_code == 200, resp.text
        data = resp.json()
        assert data["lean_validation"]["valid"] is True

        for item in data["materials"] + data["labor"]:
            assert item["pricing_source"] in {"live_api", "live_web", "regional_baseline_fallback"}
            assert item["source_name"]
            if item["pricing_source"] == "regional_baseline_fallback":
                assert item["fallback_reason"]
            else:
                assert item["source_url"]


def test_geocode_endpoint_us_and_international(monkeypatch: pytest.MonkeyPatch) -> None:
    client = make_backend_client(monkeypatch)
    locations = [
        ("Austin, TX, USA", "USD"),
        ("San Francisco, CA, USA", "USD"),
        ("London, UK", "GBP"),
        ("Tokyo, Japan", "JPY"),
    ]
    results = {}
    for loc, expected_ccy in locations:
        resp = client.post("/api/geocode", json={"location": loc})
        assert resp.status_code == 200, f"Geocode failed for {loc}: {resp.text}"
        geo = resp.json()
        assert geo["material_multiplier_bps"] > 0
        assert geo["labor_multiplier_bps"] > 0
        assert geo["currency_code"] == expected_ccy
        assert geo["fx_rate_from_usd"] > 0
        assert geo["geocode_source"]
        results[loc] = geo

    assert results["San Francisco, CA, USA"]["material_multiplier_bps"] > results["Austin, TX, USA"]["material_multiplier_bps"]
    assert results["San Francisco, CA, USA"]["labor_multiplier_bps"] > results["Austin, TX, USA"]["labor_multiplier_bps"]
    assert results["London, UK"]["currency_code"] == "GBP"
    assert results["Tokyo, Japan"]["currency_code"] == "JPY"
    assert results["Tokyo, Japan"]["fx_rate_from_usd"] > 10.0


def test_location_adjusted_material_and_labor_totals_differ_across_regions(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        estimates = {}
        for loc in ("Austin, TX, USA", "San Francisco, CA, USA", "London, UK", "Tokyo, Japan"):
            resp = _post_estimate(
                client,
                location=loc,
                allow_live_pricing=False,
                mock_url=mock.base_url,
            )
            assert resp.status_code == 200, f"Estimate failed for {loc}: {resp.text}"
            data = resp.json()
            assert data["lean_validation"]["valid"] is True
            estimates[loc] = data

    sf = estimates["San Francisco, CA, USA"]
    austin = estimates["Austin, TX, USA"]
    london = estimates["London, UK"]
    tokyo = estimates["Tokyo, Japan"]

    assert sf["totals"]["material_adjusted_total_cents"] > austin["totals"]["material_adjusted_total_cents"]
    assert sf["totals"]["labor_adjusted_total_cents"] > austin["totals"]["labor_adjusted_total_cents"]
    assert sf["totals"]["grand_total_cents"] > austin["totals"]["grand_total_cents"]

    assert london["totals"]["currency_code"] == "GBP"
    assert tokyo["totals"]["currency_code"] == "JPY"
    assert london["totals"]["grand_total_cents"] != austin["totals"]["grand_total_cents"]
    assert tokyo["totals"]["grand_total_cents"] != london["totals"]["grand_total_cents"]
    assert tokyo["totals"]["grand_total_local_currency"] > tokyo["totals"]["grand_total_usd"]


def test_geocode_no_live_network_uses_static_fx_without_outbound_http(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    outbound_calls: list[str] = []

    async def forbid_http(self, url, *args, **kwargs):
        outbound_calls.append(str(url))
        raise AssertionError(f"Unexpected outbound HTTP call when allow_live_network=False: {url}")

    monkeypatch.setattr(httpx.AsyncClient, "get", forbid_http)
    monkeypatch.setattr(httpx.AsyncClient, "post", forbid_http)

    from app.geocoder import geocode_location

    loc = asyncio.run(geocode_location("London, UK", allow_live_network=False))
    assert outbound_calls == []
    assert loc.geocode_source == "built_in_gazetteer"
    assert loc.country_code == "GB"
    assert loc.currency_code == "GBP"
    assert loc.fx_source == "static_fx_fallback"
    assert loc.fx_rate_from_usd > 0.0


def test_multi_tier_low_medium_high_estimates_all_lean_verified(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = _post_estimate(
            client,
            location="San Francisco, CA, USA",
            allow_live_pricing=False,
            mock_url=mock.base_url,
        )
        assert resp.status_code == 200, resp.text
        data = resp.json()

        tiers = data.get("tiers")
        assert tiers is not None
        assert set(tiers.keys()) == {"low", "medium", "high"}

        low = tiers["low"]
        med = tiers["medium"]
        high = tiers["high"]

        assert low["lean_validation"]["valid"] is True
        assert med["lean_validation"]["valid"] is True
        assert high["lean_validation"]["valid"] is True

        assert low["totals"]["grand_total_cents"] < med["totals"]["grand_total_cents"] < high["totals"]["grand_total_cents"]
        assert low["totals"]["material_adjusted_total_cents"] < med["totals"]["material_adjusted_total_cents"] < high["totals"]["material_adjusted_total_cents"]
        # Top-level response remains Medium tier for backward compatibility
        assert data["totals"]["grand_total_cents"] == med["totals"]["grand_total_cents"]

        for mat in data["materials"]:
            assert 0 < mat["low_unit_cost_cents"] <= mat["adjusted_unit_cost_cents"] <= mat["high_unit_cost_cents"]


def test_retailer_snippet_extraction_filters_ads_and_builds_tiers() -> None:
    from app.pricing_engine import (
        _build_retailer_search_query,
        _compute_tier_cents_from_quotes,
        extract_retailer_quotes_from_snippets,
    )
    from app.schemas import ExtractedComponentSpec, LocationResponse

    snippets = [
        {
            "title": "Free Quotes",
            "url": "https://www.bing.com/aclick?ld=abc123",
            "snippet": "Get quote today starting at $0.00 or $0.01",
        },
        {
            "title": "2 in. x 4 in. x 8 ft. Prime Stud - The Home Depot",
            "url": "https://www.homedepot.com/p/2x4-8ft-stud",
            "snippet": "Standard SPF #2 stud $3.85 economy, $5.48 kiln-dried select, $7.95 premium cedar.",
        },
        {
            "title": "2x4x8 Framing Stud - Lowe's",
            "url": "https://www.lowes.com/pd/2x4x8-stud",
            "snippet": "Everyday value at $4.48 per stud.",
        },
    ]
    quotes = extract_retailer_quotes_from_snippets(snippets, baseline_cents=475)
    assert len(quotes) == 4
    assert all("aclick" not in (q.url or "") for q in quotes)
    retailers = {q.retailer for q in quotes}
    assert "Home Depot" in retailers
    assert "Lowe's" in retailers

    lo, med, hi = _compute_tier_cents_from_quotes(quotes, "framing")
    assert lo == 385
    assert hi == 795
    assert lo < med < hi

    comp = ExtractedComponentSpec(name="2x4 SPF Framing Lumber", category="framing", specification="8ft", quantity=400, unit="stud")
    us_loc = LocationResponse(
        query="Miami, FL, USA", display_name="Miami, Florida, USA", country_code="US",
        latitude=25.76, longitude=-80.19, geocode_source="test",
        material_multiplier=1.05, material_multiplier_bps=10500,
        labor_multiplier=1.02, labor_multiplier_bps=10200,
        currency_code="USD", fx_rate_from_usd=1.0, fx_source="usd_base",
    )
    uk_loc = us_loc.model_copy(update={"query": "London, UK", "country_code": "GB", "currency_code": "GBP"})
    ca_loc = us_loc.model_copy(update={"query": "Toronto, Canada", "country_code": "CA", "currency_code": "CAD"})

    q_us = _build_retailer_search_query(comp, us_loc).lower()
    q_uk = _build_retailer_search_query(comp, uk_loc).lower()
    q_ca = _build_retailer_search_query(comp, ca_loc).lower()

    assert "miami" in q_us and "home depot" in q_us and "lowes" in q_us
    assert "london" in q_uk and "screwfix" in q_uk
    assert "toronto" in q_ca and "rona" in q_ca


def test_cross_country_currency_override_and_currencies_catalog(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    client = make_backend_client(monkeypatch)
    ccy_resp = client.get("/api/currencies")
    assert ccy_resp.status_code == 200
    codes = {item["code"] for item in ccy_resp.json()}
    assert {"USD", "NGN", "GBP", "EUR", "CAD", "GHS", "KES", "ZAR", "INR", "JPY"}.issubset(codes)

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        png_path = FIXTURES_DIR / "sample_house_2story.png"

        # Build in Lagos, Nigeria but price/view in USD AND in GBP AND in native NGN
        results = {}
        for display_ccy, expected_code in (("AUTO", "NGN"), ("USD", "USD"), ("GBP", "GBP")):
            with png_path.open("rb") as f:
                r = client.post(
                    "/api/estimate",
                    files={"diagram": ("sample_house_2story.png", f, "image/png")},
                    data={
                        "location": "Lagos, Nigeria",
                        "display_currency": display_ccy,
                        "allow_live_pricing": "false",
                        "auto_pull_ollama": "false",
                    },
                )
            assert r.status_code == 200, r.text
            d = r.json()
            assert d["lean_validation"]["valid"] is True
            assert d["location"]["currency_code"] == expected_code
            assert d["location"]["native_currency_code"] == "NGN"
            assert d["totals"]["currency_code"] == expected_code
            results[expected_code] = d

        # Same property multipliers -> same USD base total, different displayed FX totals
        assert results["NGN"]["totals"]["grand_total_cents"] == results["USD"]["totals"]["grand_total_cents"]
        assert results["NGN"]["totals"]["grand_total_local_currency"] > results["USD"]["totals"]["grand_total_local_currency"] * 100
        assert results["GBP"]["totals"]["grand_total_local_currency"] < results["USD"]["totals"]["grand_total_local_currency"]


def test_cement_rebar_pop_suspended_permits_debris_specs_all_lean_verified(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        png_path = FIXTURES_DIR / "sample_house_2story.png"
        with png_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Lagos, Nigeria",
                    "display_currency": "NGN",
                    "structure_type": "cement_block_rc",
                    "rebar_spec": "heavy_suspended_slab",
                    "ceiling_type": "pop_and_suspended",
                    "roofing_type": "longspan_aluminum",
                    "doors_type": "security_steel_flush",
                    "windows_type": "aluminum_casement",
                    "plumbing_type": "borehole_tank_septic",
                    "electrical_type": "solar_inverter_ready",
                    "permit_scope": "full_permits",
                    "debris_scope": "full_debris_haul",
                    "override_area": "220",
                    "override_area_unit": "sq_m",
                    "override_stories": "2",
                    "allow_live_pricing": "false",
                    "auto_pull_ollama": "false",
                },
            )
        assert resp.status_code == 200, resp.text
        data = resp.json()

        # Verify metric area override (~220 sq m = ~2368 sq ft, 2 stories)
        assert 2300.0 <= data["building_summary"]["conditioned_sqft"] <= 2420.0
        assert data["building_summary"]["stories"] == 2

        # Verify ALL 3 tiers pass Lean 4 formal validation with the 4 new canonical categories
        for tier_key in ("low", "medium", "high"):
            assert data["tiers"][tier_key]["lean_validation"]["valid"] is True
            assert data["tiers"][tier_key]["lean_validation"]["exit_code"] == 0

        assert (
            data["tiers"]["low"]["totals"]["grand_total_cents"]
            < data["tiers"]["medium"]["totals"]["grand_total_cents"]
            < data["tiers"]["high"]["totals"]["grand_total_cents"]
        )

        names_blob = " | ".join(m["name"].lower() for m in data["materials"])
        categories = {m["category"] for m in data["materials"]}
        assert {"masonry_concrete", "ceiling", "roofing", "windows_doors", "plumbing", "electrical", "permits_approvals", "debris_waste"}.issubset(categories)
        assert "cement" in names_blob
        assert "block" in names_blob
        assert "reinforcement rods" in names_blob or "rebar" in names_blob
        assert "gravel" in names_blob or "granite" in names_blob
        assert "sand" in names_blob
        assert "pop" in names_blob
        assert "suspended" in names_blob
        assert "permit" in names_blob
        assert "debris" in names_blob
        assert "borehole" in names_blob
        assert "solar" in names_blob


