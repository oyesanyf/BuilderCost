"""Tests for SQLite persistence (estimates, BLS/FRED cache, retailer cache, geocodes),
all 8 optional pricing/search APIs (blank by default, wired when keys exist),
and Excel Executive Summary overhead percentage rendering."""

from __future__ import annotations

import asyncio
import io
import json
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import httpx
import openpyxl
import pytest

from conftest import BACKEND_DIR, FIXTURES_DIR, MockAIHTTPServer, make_backend_client


def test_all_eight_pricing_apis_blank_by_default_and_never_leaked(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    for env_var in (
        "BLS_API_KEY",
        "FRED_API_KEY",
        "CENSUS_API_KEY",
        "GOOGLE_CSE_API_KEY",
        "GOOGLE_CSE_CX",
        "GEOAPIFY_API_KEY",
        "OPENCAGE_API_KEY",
        "EXCHANGERATE_API_KEY",
        "SERPAPI_API_KEY",
        "SERPER_API_KEY",
        "BRAVE_SEARCH_API_KEY",
        "TAVILY_API_KEY",
        "EXA_API_KEY",
        "ONEBUILD_API_KEY",
    ):
        monkeypatch.delenv(env_var, raising=False)

    env_example = (BACKEND_DIR / ".env.example").read_text(encoding="utf-8")
    for env_var in (
        "BLS_API_KEY",
        "FRED_API_KEY",
        "CENSUS_API_KEY",
        "GOOGLE_CSE_API_KEY",
        "GOOGLE_CSE_CX",
        "GEOAPIFY_API_KEY",
        "OPENCAGE_API_KEY",
        "EXCHANGERATE_API_KEY",
        "SERPAPI_API_KEY",
        "SERPER_API_KEY",
        "BRAVE_SEARCH_API_KEY",
        "TAVILY_API_KEY",
        "EXA_API_KEY",
        "ONEBUILD_API_KEY",
    ):
        assert f"{env_var}=" in env_example

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.get("/api/providers/status")
        assert resp.status_code == 200, resp.text
        data = resp.json()
        pricing_apis = data.get("pricing_apis") or {}
        expected = {
            "serpapi", "serper", "brave_search", "tavily", "exa",
            "bls", "fred", "census", "google_cse", "geoapify",
            "opencage", "exchangerate", "onebuild",
        }
        assert expected.issubset(set(pricing_apis.keys()))
        for name in expected:
            assert pricing_apis[name]["configured"] is False
            assert pricing_apis[name]["signup_url"].startswith("https://")
            assert "api_key" not in pricing_apis[name]


def test_sqlite_persistence_estimate_lifecycle_and_recalculate(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        st0 = client.get("/api/persistence/status")
        assert st0.status_code == 200
        assert st0.json()["saved_estimates_count"] == 0

        png_path = FIXTURES_DIR / "sample_house_2story.png"
        with png_path.open("rb") as fh:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", fh, "image/png")},
                data={
                    "location": "9114 Sheridan Street, Lanham, Maryland 20706",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                    "overhead_bps": "1500",
                },
            )
        assert resp.status_code == 200, resp.text
        est = resp.json()
        est_id = est["estimate_id"]

        # Verify persisted in SQLite list & detail endpoints
        lst = client.get("/api/estimates")
        assert lst.status_code == 200
        items = lst.json()["estimates"]
        assert len(items) == 1
        assert items[0]["estimate_id"] == est_id
        assert items[0]["lean_verified"] is True
        assert items[0]["overrides_applied"] == 0

        fetched = client.get(f"/api/estimates/{est_id}")
        assert fetched.status_code == 200
        assert fetched.json()["estimate_id"] == est_id
        assert fetched.json()["totals"]["grand_total_cents"] == est["totals"]["grand_total_cents"]

        # Invalid estimate_id rejected with 400 (no SQLi)
        bad = client.get("/api/estimates/bad;DROP TABLE saved_estimates")
        assert bad.status_code == 400

        # Developer edit + recalculation updates the persisted SQLite estimate
        first_mat = est["tiers"]["medium"]["materials"][0]
        new_unit = round(float(first_mat["adjusted_unit_cost_usd"]) * 1.15, 2)
        recalc = client.post(
            "/api/estimate/recalculate",
            json={
                "estimate_id": est_id,
                "active_tier": "medium",
                "building_summary": est["building_summary"],
                "location": est["location"],
                "tiers": est["tiers"],
                "overhead_bps": 1500,
                "material_edits": [
                    {
                        "id": first_mat["id"],
                        "quantity": first_mat["quantity"],
                        "adjusted_unit_cost_usd": new_unit,
                        "agreed": True,
                    }
                ],
                "labor_edits": [],
                "teach_rl": True,
            },
        )
        assert recalc.status_code == 200, recalc.text
        recalc_data = recalc.json()
        assert recalc_data["overrides_applied"] == 1

        fetched_after = client.get(f"/api/estimates/{est_id}").json()
        assert fetched_after["totals"]["grand_total_cents"] == recalc_data["totals"]["grand_total_cents"]

        lst_after = client.get("/api/estimates").json()["estimates"]
        assert lst_after[0]["overrides_applied"] == 1

        # Verify Excel report Executive Summary prints 15.00% overhead (NOT 0.00%)
        xls_resp = client.post(
            "/api/report/excel",
            json={
                "estimate_id": est_id,
                "active_tier": "medium",
                "building_summary": est["building_summary"],
                "location": est["location"],
                "tiers": recalc_data["tiers"],
                "diagram": est.get("diagram"),
                "benchmark_comparison": recalc_data.get("benchmark_comparison"),
            },
        )
        assert xls_resp.status_code == 200
        wb = openpyxl.load_workbook(io.BytesIO(xls_resp.content), data_only=False)
        ws_exec = wb["Executive Summary"]
        exec_texts = [
            str(cell)
            for row in ws_exec.iter_rows(values_only=True)
            for cell in row
            if cell is not None
        ]
        assert any("15.00%" in t for t in exec_texts), f"Expected 15.00% overhead label, got: {exec_texts}"
        assert not any("Overhead, Builder Fee & Contingency (0.00%)" in t for t in exec_texts)

        # Autosave individual Agree checkmarks to SQLite and verify restoration
        patch_resp = client.patch(
            f"/api/estimates/{est_id}/agreements",
            json={"agreed_materials": [first_mat["id"]], "agreed_labor": ["lab-1"]},
        )
        assert patch_resp.status_code == 200, patch_resp.text
        assert patch_resp.json()["saved"] is True
        fetched_agreed = client.get(f"/api/estimates/{est_id}").json()
        assert fetched_agreed["developer_agreements"]["materials"] == [first_mat["id"]]
        assert fetched_agreed["developer_agreements"]["labor"] == ["lab-1"]

        # Delete from SQLite cleanly
        d = client.delete(f"/api/estimates/{est_id}")
        assert d.status_code == 200
        assert d.json()["deleted"] is True
        assert client.get(f"/api/estimates/{est_id}").status_code == 404


def test_sqlite_macro_cache_and_fred_fallback_when_bls_quota_exhausted(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import app.pricing_engine as pe
    from app.config import Settings

    pe._BLS_CACHE = None
    pe._BLS_SOURCE_BY_SERIES.clear()

    db_file = tmp_path / "macro_test.db"
    cfg = Settings(app_db_path=str(db_file), fred_api_key="test-fred-key")

    calls: list[str] = []

    class FakeResp:
        def __init__(self, status_code: int, payload: Any = None, text: str = ""):
            self.status_code = status_code
            self._payload = payload
            self.text = text

        def json(self):
            return self._payload

    class FakeClient:
        async def post(self, url: str, **kwargs: Any):
            calls.append(f"POST:{url}")
            # Simulate BLS daily unauthenticated threshold reached
            return FakeResp(
                200,
                {
                    "status": "REQUEST_NOT_PROCESSED",
                    "message": ["daily threshold reached"],
                },
            )

        async def get(self, url: str, params: dict[str, Any] | None = None, **kwargs: Any):
            sid = (params or {}).get("series_id", "")
            calls.append(f"GET:{url}:{sid}")
            val = "42.11" if sid.startswith("CES") else "345.2"
            return FakeResp(
                200,
                {"observations": [{"date": "2026-11-01", "value": val}]},
            )

    # First call: BLS hits quota -> falls back to FRED API -> persists all 11 series to SQLite
    data1, err1 = asyncio.run(pe.fetch_bls_series(settings=cfg, client=FakeClient(), use_cache=True))  # type: ignore[arg-type]
    assert err1 is None
    assert "CES2000000003" in data1
    assert data1["CES2000000003"][0] == pytest.approx(42.11)
    assert len(data1) == 11

    # Simulate process restart: wipe in-memory cache and forbid all network calls!
    pe._BLS_CACHE = None
    pe._BLS_SOURCE_BY_SERIES.clear()

    class ForbidClient:
        async def post(self, *args: Any, **kwargs: Any):
            raise AssertionError("Should have served fresh macro series from SQLite without hitting network")

        async def get(self, *args: Any, **kwargs: Any):
            raise AssertionError("Should have served fresh macro series from SQLite without hitting network")

    data2, err2 = asyncio.run(pe.fetch_bls_series(settings=cfg, client=ForbidClient(), use_cache=True))  # type: ignore[arg-type]
    assert err2 is None
    assert data2["CES2000000003"][0] == pytest.approx(42.11)
    assert len(data2) == 11


@pytest.mark.parametrize(
    "provider_field,expected_url_substr,mock_response,expected_retailer",
    [
        (
            "serpapi_api_key",
            "serpapi.com",
            {
                "products": [
                    {
                        "title": "2x6x8 Prime Framing Lumber",
                        "price": 14.50,
                        "brand": "Home Depot",
                        "link": "https://www.homedepot.com/p/2x6-lumber",
                    }
                ]
            },
            "Home Depot",
        ),
        (
            "serper_api_key",
            "google.serper.dev",
            {
                "shopping": [
                    {
                        "title": "2x6 Framing Lumber Pack",
                        "price": "$15.25",
                        "source": "Lowe's",
                        "link": "https://www.lowes.com/pd/2x6-lumber",
                    }
                ],
                "organic": [],
            },
            "Lowe's",
        ),
        (
            "brave_search_api_key",
            "api.search.brave.com",
            {
                "web": {
                    "results": [
                        {
                            "title": "Framing Lumber Price - Home Depot",
                            "url": "https://www.homedepot.com/p/lumber",
                            "description": "Average framing lumber cost $14.75 per sq ft",
                        }
                    ]
                }
            },
            "Home Depot",
        ),
        (
            "tavily_api_key",
            "api.tavily.com",
            {
                "results": [
                    {
                        "title": "Framing Cost Guide - Menards",
                        "url": "https://www.menards.com/main/lumber",
                        "content": "Standard framing assembly $13.90 per sq ft",
                    }
                ]
            },
            "Menards",
        ),
        (
            "exa_api_key",
            "api.exa.ai",
            {
                "results": [
                    {
                        "title": "84 Lumber Framing Costs",
                        "url": "https://www.84lumber.com/framing",
                        "highlights": ["Builder framing lumber package averages $15.10 per sq ft"],
                    }
                ]
            },
            "84 Lumber",
        ),
    ],
)
def test_wired_commercial_search_apis_power_live_pricing_when_key_exists(
    tmp_path: Path,
    provider_field: str,
    expected_url_substr: str,
    mock_response: dict[str, Any],
    expected_retailer: str,
) -> None:
    import app.pricing_engine as pe
    from app.config import Settings
    from app.schemas import ExtractedComponentSpec, LocationResponse

    pe._WEB_SEARCH_CACHE.clear()
    cfg = Settings(app_db_path=str(tmp_path / f"{provider_field}.db"), **{provider_field: "live-test-token"})
    seen_urls: list[str] = []

    class FakeResp:
        status_code = 200

        def json(self):
            return mock_response

    class FakeHttp:
        async def get(self, url: str, **kwargs: Any):
            seen_urls.append(url)
            return FakeResp()

        async def post(self, url: str, **kwargs: Any):
            seen_urls.append(url)
            return FakeResp()

    comp = ExtractedComponentSpec(
        name="Complete 2x6 Wood Framing Lumber, Engineered Floor Joists & Sheathing",
        category="framing",
        specification="2x6 SPF framing",
        quantity=2291.0,
        unit="framing_sqft",
    )
    loc = LocationResponse(
        query="9114 Sheridan Street, Lanham, Maryland 20706",
        display_name="Lanham, Prince George's County, Maryland, United States",
        country_code="US",
        latitude=38.96,
        longitude=-76.86,
        geocode_source="test",
        material_multiplier=1.14,
        material_multiplier_bps=11400,
        labor_multiplier=1.20,
        labor_multiplier_bps=12000,
        currency_code="USD",
        fx_rate_from_usd=1.0,
        fx_source="usd_base",
    )

    q = pe._build_retailer_search_query(comp, loc)
    assert "9114" not in q
    assert "Lanham" in q or "Maryland" in q
    assert "square foot" in q

    mats, _ = asyncio.run(
        pe.price_components_and_labor(
            components=[comp],
            labor_hints=[],
            allow_live_pricing=True,
            settings=cfg,
            web_client=FakeHttp(),  # type: ignore[arg-type]
            bls_client=FakeHttp(),  # type: ignore[arg-type]
            use_bls_cache=True,
            location=loc,
            enable_ai_price_synthesis=False,
        )
    )
    assert any(expected_url_substr in u for u in seen_urls)
    assert mats[0].pricing_source == "live_web"
    assert expected_retailer in mats[0].source_name


def test_wired_onebuild_api_powers_live_api_pricing_when_key_exists(tmp_path: Path) -> None:
    import app.pricing_engine as pe
    from app.config import Settings
    from app.schemas import ExtractedComponentSpec, LocationResponse

    cfg = Settings(app_db_path=str(tmp_path / "onebuild.db"), onebuild_api_key="test-1build-token")
    seen_headers: list[dict[str, str]] = []

    class FakeResp:
        status_code = 200

        def json(self):
            return {
                "data": {
                    "sources": {
                        "nodes": [
                            {
                                "id": "src-1",
                                "name": "2x6 Exterior Wall Framing Assembly",
                                "unit": "SF",
                                "materialRateUsd": 14.20,
                                "calculatedUnitRateUsd": 22.50,
                            }
                        ]
                    }
                }
            }

    class FakeHttp:
        async def post(self, url: str, headers: dict[str, str] | None = None, **kwargs: Any):
            if urlparse(url).hostname == "gateway-external.1build.com":
                seen_headers.append(headers or {})
                return FakeResp()
            # BLS mock returning empty so only 1Build triggers
            r = FakeResp()
            r.json = lambda: {"status": "REQUEST_NOT_PROCESSED"}  # type: ignore[method-assign]
            return r

        async def get(self, url: str, **kwargs: Any):
            r = FakeResp()
            r.status_code = 403
            r.text = ""
            return r

    comp = ExtractedComponentSpec(
        name="2x6 Wood Framing Lumber",
        category="framing",
        specification="2x6",
        quantity=2000.0,
        unit="framing_sqft",
    )
    loc = LocationResponse(
        query="Lanham, MD",
        display_name="Lanham, Maryland, United States",
        country_code="US",
        latitude=38.96,
        longitude=-76.86,
        geocode_source="test",
        material_multiplier=1.14,
        material_multiplier_bps=11400,
        labor_multiplier=1.20,
        labor_multiplier_bps=12000,
        currency_code="USD",
        fx_rate_from_usd=1.0,
        fx_source="usd_base",
    )
    mats, _ = asyncio.run(
        pe.price_components_and_labor(
            components=[comp],
            labor_hints=[],
            allow_live_pricing=True,
            settings=cfg,
            web_client=FakeHttp(),  # type: ignore[arg-type]
            bls_client=FakeHttp(),  # type: ignore[arg-type]
            use_bls_cache=True,
            location=loc,
            enable_ai_price_synthesis=False,
        )
    )
    assert len(seen_headers) == 1
    assert seen_headers[0].get("1build-api-key") == "test-1build-token"
    assert mats[0].pricing_source == "live_api"
    assert "1Build" in mats[0].source_name
    assert mats[0].base_unit_cost_cents == 1420


def test_wired_free_apis_google_cse_census_geoapify_opencage_exchangerate(
    tmp_path: Path,
) -> None:
    import app.geocoder as geo
    import app.pricing_engine as pe
    from app.config import Settings
    from app.schemas import ExtractedComponentSpec

    geo._GEOCODE_CACHE.clear()
    geo._FX_CACHE = None
    pe._WEB_SEARCH_CACHE.clear()
    pe._BLS_CACHE = None

    # 1. Geoapify + ExchangeRate-API wired in geocoder
    cfg_geo = Settings(
        app_db_path=str(tmp_path / "free_geo.db"),
        geoapify_api_key="free-geoapify-key",
        exchangerate_api_key="free-exchangerate-key",
    )
    geo_urls: list[str] = []

    class FakeGeoHttp:
        async def get(self, url: str, headers: dict[str, str] | None = None, **kwargs: Any):
            host = urlparse(url).hostname or ""
            geo_urls.append(host)
            r = type("R", (), {"status_code": 200})()
            if host == "api.geoapify.com":
                r.json = lambda: {
                    "results": [{
                        "formatted": "Lanham, Maryland, United States",
                        "country_code": "us",
                        "lat": 38.967,
                        "lon": -76.862,
                    }]
                }
            elif host == "v6.exchangerate-api.com":
                assert (headers or {}).get("Authorization") == "Bearer free-exchangerate-key"
                r.json = lambda: {"conversion_rates": {"GBP": 0.79, "NGN": 1520.0}}
            else:
                r.status_code = 404
                r.json = lambda: {}
            return r

    loc = asyncio.run(
        geo.geocode_location(
            "Lanham, MD",
            display_currency="GBP",
            settings=cfg_geo,
            client=FakeGeoHttp(),  # type: ignore[arg-type]
            allow_live_network=True,
        )
    )
    assert "api.geoapify.com" in geo_urls
    assert "v6.exchangerate-api.com" in geo_urls
    assert loc.geocode_source == "geoapify"
    assert loc.fx_source == "exchangerate_api_live"
    assert loc.fx_rate_from_usd == pytest.approx(0.79)

    # 2. Google Custom Search JSON + US Census Bureau wired in pricing_engine
    cfg_search = Settings(
        app_db_path=str(tmp_path / "free_search.db"),
        google_cse_api_key="free-gcse-key",
        google_cse_cx="cx-12345",
        census_api_key="free-census-key",
    )
    search_hosts: list[str] = []

    class FakeSearchHttp:
        async def post(self, url: str, **kwargs: Any):
            search_hosts.append(urlparse(url).hostname or "")
            r = type("R", (), {"status_code": 200})()
            r.json = lambda: {"status": "REQUEST_NOT_PROCESSED"}
            return r

        async def get(self, url: str, **kwargs: Any):
            host = urlparse(url).hostname or ""
            search_hosts.append(host)
            r = type("R", (), {"status_code": 200, "text": ""})()
            if host == "www.googleapis.com":
                r.json = lambda: {
                    "items": [{
                        "title": "2x6 Framing Lumber - Home Depot",
                        "link": "https://www.homedepot.com/p/2x6",
                        "snippet": "Kiln-dried framing cost $14.60 per sq ft",
                    }]
                }
            elif host == "api.census.gov":
                r.json = lambda: [
                    ["cell_value", "time_slot_name"],
                    ["1025.0", "2026-10"],
                ]
            else:
                r.status_code = 403
                r.json = lambda: {}
            return r

    comp = ExtractedComponentSpec(
        name="2x6 Framing Lumber",
        category="framing",
        specification="2x6",
        quantity=1500.0,
        unit="framing_sqft",
    )
    mats, _ = asyncio.run(
        pe.price_components_and_labor(
            components=[comp],
            labor_hints=[],
            allow_live_pricing=True,
            settings=cfg_search,
            web_client=FakeSearchHttp(),  # type: ignore[arg-type]
            bls_client=FakeSearchHttp(),  # type: ignore[arg-type]
            use_bls_cache=True,
            location=loc,
            enable_ai_price_synthesis=False,
        )
    )
    assert "www.googleapis.com" in search_hosts
    assert "api.census.gov" in search_hosts
    assert mats[0].pricing_source == "live_web"
    assert "Home Depot" in mats[0].source_name
