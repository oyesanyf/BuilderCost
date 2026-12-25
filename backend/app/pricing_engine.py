from __future__ import annotations

import asyncio
import json
import re
import statistics
import time
from dataclasses import dataclass
from typing import Any, Literal, Optional
from urllib.parse import urlparse

import httpx

from app.config import Settings, get_settings
from app.parallel_runner import run_in_search_pool
from app.persistence import (
    BLS_FRESH_TTL_SECONDS,
    BLS_STALE_MAX_SECONDS,
    RETAILER_FRESH_TTL_SECONDS,
    RETAILER_STALE_MAX_SECONDS,
    get_store,
)
from app.schemas import ExtractedComponentSpec, ExtractedLaborHint, LocationResponse, RetailerQuote


_BLS_ENDPOINT = "https://api.bls.gov/publicAPI/v2/timeseries/data/"
_FRED_CSV_ENDPOINT = "https://fred.stlouisfed.org/graph/fredgraph.csv"
_FRED_API_ENDPOINT = "https://api.stlouisfed.org/fred/series/observations"
_CENSUS_RESCONST_ENDPOINT = "https://api.census.gov/data/timeseries/eits/resconst"
_BING_PROBE_ENDPOINT = "https://www.bing.com/search"
_GOOGLE_CSE_ENDPOINT = "https://www.googleapis.com/customsearch/v1"
_SERPAPI_ENDPOINT = "https://serpapi.com/search.json"
_BRAVE_SEARCH_ENDPOINT = "https://api.search.brave.com/res/v1/web/search"
_SERPER_SEARCH_ENDPOINT = "https://google.serper.dev/search"
_SERPER_SHOPPING_ENDPOINT = "https://google.serper.dev/shopping"
_TAVILY_SEARCH_ENDPOINT = "https://api.tavily.com/search"
_EXA_SEARCH_ENDPOINT = "https://api.exa.ai/search"
_ONEBUILD_GRAPHQL_ENDPOINT = "https://gateway-external.1build.com/"

_BLS_CACHE_TTL_SECONDS = 3600.0
_BLS_CACHE: tuple[float, dict[str, tuple[float, str]]] | None = None  # series_id -> (latest_value, period_label)
_BLS_SOURCE_BY_SERIES: dict[str, str] = {}

_WEB_SEARCH_CACHE_TTL_SECONDS = 900.0
_WEB_SEARCH_CACHE: dict[str, tuple[float, list[dict[str, str]]]] = {}

_PRICE_RE = re.compile(r"\$\s*([0-9]{1,5}(?:,[0-9]{3})*(?:\.[0-9]{1,2})?)")

_AD_URL_MARKERS = (
    "bing.com/aclick",
    "googleadservices.com",
    "doubleclick.net",
    "/aclk?",
    "r.search.yahoo.com/cbclk",
)

_RETAILER_DOMAINS: dict[str, str] = {
    "homedepot.com": "Home Depot",
    "homedepot.ca": "Home Depot Canada",
    "lowes.com": "Lowe's",
    "menards.com": "Menards",
    "84lumber.com": "84 Lumber",
    "ferguson.com": "Ferguson",
    "supplyhouse.com": "SupplyHouse",
    "build.com": "Build.com",
    "grainger.com": "Grainger",
    "acehardware.com": "Ace Hardware",
    "flooranddecor.com": "Floor & Decor",
    "diy.com": "B&Q",
    "screwfix.com": "Screwfix",
    "wickes.co.uk": "Wickes",
    "travisperkins.co.uk": "Travis Perkins",
    "rona.ca": "RONA",
    "bunnings.com.au": "Bunnings",
    "leroymerlin.fr": "Leroy Merlin",
    "obi.de": "OBI",
    "monotaro.com": "MonotaRO",
    "builders.co.za": "Builders Warehouse",
    "nigerianprice.com": "NigerianPrice",
    "nigeriapropertycentre.com": "Nigeria Property Centre",
    "structville.com": "Structville",
    "jiji.ng": "Jiji Building Materials",
    "dangotecement.com": "Dangote Cement",
    "homeadvisor.com": "HomeAdvisor",
    "dumpsters.com": "Dumpsters.com",
    "budgetdumpster.com": "Budget Dumpster",
    "homeguide.com": "HomeGuide",
    "fixr.com": "Fixr",
    "angi.com": "Angi",
    "modernize.com": "Modernize",
    "forbes.com": "Forbes Home",
    "rsmeans.com": "RSMeans",
    "framing-calculator.com": "Framing Calculator (Retail Index)",
    "concretecalculator.pro": "ConcreteCalculator.pro",
    "concretecalculate.com": "ConcreteCalculate",
    "theroofingbrief.com": "The Roofing Brief",
}


# Category-calibrated Economy (Low) vs. Premium (High) material quality multipliers
_CATEGORY_TIER_SPREADS: dict[str, tuple[float, float]] = {
    "foundation": (0.88, 1.22),
    "masonry_concrete": (0.84, 1.30),
    "framing": (0.84, 1.28),
    "roofing": (0.76, 1.48),
    "ceiling": (0.74, 1.54),
    "exterior": (0.74, 1.52),
    "windows_doors": (0.72, 1.56),
    "plumbing": (0.75, 1.48),
    "electrical": (0.78, 1.42),
    "hvac": (0.78, 1.46),
    "interior_finishes": (0.68, 1.62),
    "insulation": (0.80, 1.38),
    "sitework": (0.85, 1.26),
    "permits_approvals": (0.82, 1.35),
    "debris_waste": (0.80, 1.38),
}


@dataclass(frozen=True)
class PricedMaterial:
    name: str
    category: str
    specification: str
    quantity: float
    unit: str
    base_unit_cost_cents: int
    pricing_source: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"]
    source_name: str
    source_url: Optional[str]
    fallback_reason: Optional[str]
    low_unit_cost_cents: Optional[int] = None
    high_unit_cost_cents: Optional[int] = None
    retailer_quotes: tuple[RetailerQuote, ...] = ()
    search_model_used: Optional[str] = None
    static_baseline_cents: int = 0

    def resolved_tier_cents(self) -> tuple[int, int, int]:
        """Return strictly ordered (low, medium, high) base unit cost in cents."""
        med = max(1, int(self.base_unit_cost_cents))
        low_f, high_f = _CATEGORY_TIER_SPREADS.get(self.category, (0.80, 1.35))
        low = (
            max(1, int(self.low_unit_cost_cents))
            if self.low_unit_cost_cents is not None and self.low_unit_cost_cents > 0
            else max(1, int(round(med * low_f)))
        )
        high = (
            max(1, int(self.high_unit_cost_cents))
            if self.high_unit_cost_cents is not None and self.high_unit_cost_cents > 0
            else max(med, int(round(med * high_f)))
        )
        low = min(low, med)
        high = max(high, med)
        return low, med, high


@dataclass(frozen=True)
class PricedLabor:
    trade: str
    hours: float
    base_hourly_rate_cents: int
    pricing_source: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"]
    source_name: str
    source_url: Optional[str]
    fallback_reason: Optional[str]


# Category baseline: (default_unit_cents, bls_series_id, baseline_ppi_index)
# Calibrated to 2026 NAHB / RSMeans US National Residential Hard-Cost Averages
_CATEGORY_BASELINES: dict[str, tuple[int, str, float]] = {
    "foundation": (36500, "WPU133", 360.0),         # ~$365/cu yd complete foundation concrete + formwork/waterproofing
    "masonry_concrete": (1250, "WPU133", 360.0),    # ~$12.50/bag cement / rebar / block base
    "framing": (1650, "WPU0811", 310.0),            # ~$16.50/sqft complete lumber+truss+sheathing assembly
    "roofing": (46000, "WPU1392", 340.0),           # ~$460/square complete laminated shingle/underlayment/gutter system
    "ceiling": (440, "WPU137", 335.0),              # ~$4.40/sqft drywall/POP/suspended ceiling assembly
    "exterior": (780, "WPU083", 315.0),             # ~$7.80/sqft siding/cladding/WRB/trim
    "windows_doors": (65000, "WPU0721", 295.0),     # ~$650/unit window/door avg
    "plumbing": (138000, "WPU0721", 295.0),         # ~$1,380/fixture assembly (rough-in + DWV + fixture + heater share)
    "electrical": (520, "WPU1178", 240.0),          # ~$5.20/sqft complete 200A panel + copper wiring + LED fixtures
    "hvac": (335000, "WPU1017", 350.0),             # ~$3,350/ton complete heat pump/furnace + ductwork + controls
    "interior_finishes": (1350, "WPU137", 335.0),   # ~$13.50/sqft drywall/flooring/trim/paint
    "insulation": (240, "WPU137", 335.0),           # ~$2.40/sqft R-21 wall + R-49 attic + air-seal
    "sitework": (1450, "WPU1322", 345.0),           # ~$14.50/sqft excavation, grading, driveway & SWM
    "permits_approvals": (580000, "WPU1322", 345.0),# ~$5,800/pkg county plan review & building permit
    "debris_waste": (62000, "WPU1322", 345.0),      # ~$620/load 30-yd roll-off dumpster & disposal
}

# Unit-specific refined baseline cents when component name/unit matches common construction units
_UNIT_KEYWORD_BASELINES: list[tuple[tuple[str, ...], int]] = [
    (("demo_sqft",), 680),
    (("protection_sqft",), 185),
    (("patch_drywall_sqft",), 540),
    (("remodel_flooring_sqft",), 920),
    (("remodel_kitchen_sqft",), 2450),
    (("remodel_bath_sqft",), 1950),
    (("remodel_ceiling_sqft",), 460),
    (("remodel_framing_sqft",), 780),
    (("lvl_beam_lf",), 14500),
    (("remodel_elec_sqft",), 410),
    (("remodel_plumb_fixture",), 98000),
    (("remodel_hvac_sqft",), 380),
    (("alteration_permit_ls",), 285000),
    (("structural_alteration_permit_ls",), 495000),
    (("fireplace_ea",), 465000),
    (("deck_sqft",), 3600),
    (("skylight_ea",), 145000),
    (("radiant_sqft",), 1850),
    (("solar_kw",), 285000),
    (("ev_charger_ea",), 135000),
    (("generator_ea",), 680000),
    (("framing_sqft",), 1450),
    (("sitework_sqft",), 1250),
    (("brick_veneer_sqft",), 1750),
    (("exterior_sqft",), 620),
    (("interior_sqft",), 1150),
    (("millwork_sqft", "cabinetry", "countertop"), 1250),
    (("elec_sqft",), 460),
    (("sprinkler_sqft",), 320),
    (("waterproof_pkg",), 480000),
    (("fixture_assembly",), 115000),
    (("hvac_ton",), 295000),
    (("roof_square",), 39000),
    (("permit_pkg",), 650000),
    (("utility_tap_pkg",), 820000),
    (("geotech_pkg",), 480000),
    (("inspection_pkg",), 460000),
    (("50kg_bag", "cement bag", "portland cement"), 1250),
    (("12m_rod", "rebar", "iron rod", "steel reinforcement"), 1850),
    (("borehole_system", "borehole", "septic"), 520000),
    (("solar_prewire", "inverter"), 320000),
    (("inspection_fee", "utility connection"), 285000),
    (("permit", "plan approval"), 480000),
    (("debris_load", "dumpster", "debris", "spoil"), 62000),
    (("sandcrete", "masonry block", "concrete block", "clay structural brick", "block"), 185),
    (("granite", "gravel", "crushed stone"), 4200),
    (("sharp concrete sand", "plastering sand", "sand"), 3200),
    (("cubic yard", "cu yd", "cu_yd", "cy", "yd3"), 29500),
    (("stud", "2x4", "2x6", "lumber"), 680),
    (("sheet", "plywood", "osb", "sheathing"), 2650),
    (("bundle", "shingle"), 4600),
    (("square", "roofing square"), 39000),
    (("window",), 58000),
    (("door",), 48000),
    (("panel", "breaker", "distribution board"), 285000),
    (("fixture", "faucet", "toilet", "vanity"), 115000),
    (("ton", "condenser", "furnace", "heat pump", "air handler"), 295000),
    (("sqft", "sq ft", "sq_ft", "sf"), 580),
    (("lf", "linear ft", "pipe", "wire", "duct"), 850),
]

# Burdened subcontractor billing multiplier over raw BLS hourly wages
# (covers FICA/FUTA payroll tax, workers' comp, general liability, tools, supervision & sub overhead)
_LABOR_BURDEN_FACTOR = 1.52

# Labor trade skill multiplier relative to BLS CES2000000003 (~$42.11/hr raw -> ~$64.01/hr burdened US base)
_TRADE_BASE_FACTORS: list[tuple[tuple[str, ...], float, str, int]] = [
    (("electrical", "electrician"), 1.24, "CES2023800003", 7904),
    (("plumbing", "plumber", "sprinkler", "fire"), 1.22, "CES2023800003", 7752),
    (("hvac", "mechanical"), 1.20, "CES2023800003", 7676),
    (("carpentry", "framing", "framer"), 1.00, "CES2000000003", 6401),
    (("concrete", "foundation", "masonry", "blockwork", "rebar"), 1.04, "CES2000000003", 6658),
    (("ceiling", "pop", "suspended"), 0.98, "CES2000000003", 6262),
    (("roofing", "roofer", "siding"), 0.96, "CES2000000003", 6156),
    (("drywall", "paint", "finish", "flooring", "interior", "cabinet", "trim", "tile"), 0.94, "CES2000000003", 6019),
    (("demolition", "demo", "containment", "protection", "tear-out"), 0.91, "CES2000000003", 5825),
    (("site", "excavat", "general", "labor", "debris", "cleanout"), 0.90, "CES2000000003", 5761),
]


def _baseline_cents_for_component(comp: ExtractedComponentSpec) -> tuple[int, str, float]:
    cat_cents, series_id, ppi_ref = _CATEGORY_BASELINES.get(comp.category, (2500, "WPU0811", 310.0))
    unit_lower = comp.unit.lower().strip()
    haystack = f"{comp.name} {comp.unit} {comp.specification}".lower()

    # Check explicit custom assembly units first before generic sq_ft matching
    if unit_lower in (
        "demo_sqft", "protection_sqft", "patch_drywall_sqft", "remodel_flooring_sqft",
        "remodel_kitchen_sqft", "remodel_bath_sqft", "remodel_ceiling_sqft",
        "remodel_framing_sqft", "lvl_beam_lf", "remodel_elec_sqft", "remodel_plumb_fixture",
        "remodel_hvac_sqft", "alteration_permit_ls", "structural_alteration_permit_ls",
        "fireplace_ea", "deck_sqft", "skylight_ea", "radiant_sqft", "solar_kw",
        "ev_charger_ea", "generator_ea",
        "framing_sqft", "sitework_sqft", "brick_veneer_sqft", "exterior_sqft", "interior_sqft",
        "millwork_sqft", "elec_sqft", "sprinkler_sqft", "waterproof_pkg", "fixture_assembly",
        "hvac_ton", "roof_square", "permit_pkg", "utility_tap_pkg", "geotech_pkg", "inspection_pkg",
    ):
        for keywords, unit_cents in _UNIT_KEYWORD_BASELINES:
            if unit_lower in keywords:
                return unit_cents, series_id, ppi_ref

    # Check explicit unit first so "sq_ft" ceilings/roofs/drywall match realistic sq_ft costs
    if any(u in unit_lower for u in ("sq_ft", "sqft", "sq ft", "sf")):
        if comp.category == "insulation":
            return 240, series_id, ppi_ref
        if comp.category == "ceiling":
            if "suspended" in haystack:
                return 520, series_id, ppi_ref
            if "pvc" in haystack:
                return 345, series_id, ppi_ref
            if "pop" in haystack or "plaster of paris" in haystack:
                return 490, series_id, ppi_ref
            return 440, series_id, ppi_ref
        if comp.category == "roofing":
            if "standing seam" in haystack:
                return 920, series_id, ppi_ref
            if "tile" in haystack:
                return 840, series_id, ppi_ref
            if "flat" in haystack:
                return 960, series_id, ppi_ref
            return 640, series_id, ppi_ref
        if comp.category in ("exterior", "interior_finishes", "sitework", "electrical"):
            return cat_cents, series_id, ppi_ref
        if comp.category == "foundation":
            return 1650, series_id, ppi_ref
        if comp.category == "framing":
            if "formwork" in haystack or "shuttering" in haystack:
                return 420, series_id, ppi_ref
            if "steel" in haystack:
                return 2250, series_id, ppi_ref
            return 1650, series_id, ppi_ref
        return 580, series_id, ppi_ref

    if unit_lower == "square" or "roofing square" in haystack:
        return 46000, series_id, ppi_ref

    # Match component name + unit first so words inside specification (e.g. "block mortar" on sand) never hijack unit cost
    primary_text = f"{comp.name} {comp.unit}".lower()
    for keywords, unit_cents in _UNIT_KEYWORD_BASELINES:
        if any(k in primary_text for k in keywords):
            return unit_cents, series_id, ppi_ref

    for keywords, unit_cents in _UNIT_KEYWORD_BASELINES:
        if any(k in haystack for k in keywords):
            return unit_cents, series_id, ppi_ref
    return cat_cents, series_id, ppi_ref


def resolve_static_baseline_cents(name: str, category: str, unit: str) -> int:
    """Public helper so RL feedback & diagnostics share the exact static unit baseline."""
    dummy = ExtractedComponentSpec(name=name, category=category, specification="", quantity=1.0, unit=unit)
    cents, _, _ = _baseline_cents_for_component(dummy)
    return cents


def resolve_static_trade_rate_cents(trade: str) -> int:
    """Public helper so user-added / chat-added labor trades get calibrated burdened base rates."""
    cents, _, _ = _baseline_for_trade(trade)
    return cents


def _baseline_for_trade(trade: str) -> tuple[int, str, float]:
    lower = trade.lower()
    for keywords, factor, series_id, default_cents in _TRADE_BASE_FACTORS:
        if any(k in lower for k in keywords):
            return default_cents, series_id, factor
    return 6401, "CES2000000003", 1.0


def _is_ad_url(url: str) -> bool:
    lower = (url or "").lower()
    return any(marker in lower for marker in _AD_URL_MARKERS)


def _label_retailer(url: str) -> str:
    host = (urlparse(url).netloc or "").lower().removeprefix("www.")
    for domain, label in _RETAILER_DOMAINS.items():
        if host == domain or host.endswith(f".{domain}"):
            return label
    return host or "Online Supplier"


def _human_unit_phrase(unit: str) -> str:
    u = unit.lower().strip().replace("_", " ")
    mapping = {
        "demo sqft": "interior demolition per square foot",
        "protection sqft": "floor protection containment per square foot",
        "patch drywall sqft": "drywall patch paint per square foot",
        "remodel flooring sqft": "lvp hardwood flooring per square foot",
        "remodel kitchen sqft": "kitchen cabinets quartz countertop per square foot",
        "remodel bath sqft": "bathroom tile vanity remodel per square foot",
        "remodel ceiling sqft": "drywall ceiling repair per square foot",
        "remodel framing sqft": "interior framing partition per square foot",
        "lvl beam lf": "lvl structural beam per linear foot",
        "remodel elec sqft": "residential electrical remodel per square foot",
        "remodel plumb fixture": "plumbing fixture rough in remodel",
        "remodel hvac sqft": "hvac ductwork extension per square foot",
        "alteration permit ls": "residential remodel alteration permit fee",
        "structural alteration permit ls": "structural remodel permit engineering fee",
        "fireplace ea": "direct vent gas fireplace",
        "deck sqft": "composite deck per square foot",
        "skylight ea": "roof skylight window",
        "radiant sqft": "heated floor mat per square foot",
        "solar kw": "residential solar panels per kw",
        "ev charger ea": "level 2 ev charger installation",
        "generator ea": "standby home generator",
        "cu yd": "cubic yard",
        "cy": "cubic yard",
        "sq ft": "square foot",
        "sqft": "square foot",
        "sf": "square foot",
        "framing sqft": "square foot",
        "sitework sqft": "square foot",
        "brick veneer sqft": "square foot",
        "exterior sqft": "square foot",
        "interior sqft": "square foot",
        "millwork sqft": "square foot",
        "elec sqft": "square foot",
        "sprinkler sqft": "square foot",
        "waterproof pkg": "basement system",
        "fixture assembly": "plumbing fixture",
        "hvac ton": "ton installed",
        "roof square": "roofing square",
        "permit pkg": "building permit fee",
        "utility tap pkg": "water sewer tap fee",
        "geotech pkg": "soil geotechnical testing",
        "inspection pkg": "building inspection fee",
        "lf": "linear foot",
        "stud": "8ft stud",
        "square": "roofing square",
        "bundle": "bundle",
        "window": "window",
        "door": "door",
        "50kg bag": "50kg bag",
        "12m rod": "12mm rebar rod",
        "block": "concrete block",
        "tonne": "ton",
        "permit": "building permit fee",
        "inspection fee": "building inspection permit fee",
        "debris load": "dumpster rental load",
        "borehole system": "borehole septic system",
        "solar prewire": "inverter prewire",
        "system": "complete system",
    }
    return mapping.get(u, u or "unit")


def _compact_component_keywords(name: str) -> str:
    """Distill verbose multi-clause takeoff titles into concise 4-6 word retail search terms."""
    primary = re.split(r"[,(\u2014\u2013—–/]", name or "")[0].strip()
    cleaned = re.sub(r"[^a-zA-Z0-9\s\-]", " ", primary)
    words = [w for w in cleaned.split() if w.lower() not in {"complete", "mandatory", "automatic", "licensed", "package", "system", "and", "with", "for", "on", "of", "in"}]
    if len(words) < 2:
        words = re.sub(r"[^a-zA-Z0-9\s\-]", " ", name or "").split()
    return " ".join(words[:5]).strip()


def _extract_search_location_hint(location: Optional[LocationResponse]) -> str:
    """Keep city/state/country for regional retail pricing while stripping exact house numbers."""
    if not location:
        return ""
    raw_query = (location.query or location.display_name or "").strip()
    if not raw_query:
        return ""
    tokens = [tok.strip() for tok in raw_query.split(",") if tok.strip()]
    # Skip leading street address tokens starting with a house number (e.g. "9114 Sheridan Street")
    filtered = [
        tok for tok in tokens
        if not re.match(r"^\d+\s+", tok) and not re.match(r"^\d{5}(-\d{4})?$", tok)
    ]
    chosen = filtered[:2] if filtered else tokens[:2]
    # Remove trailing zip codes attached to state names (e.g. "Maryland 20706" -> "Maryland")
    cleaned = [re.sub(r"\b\d{5}(?:-\d{4})?\b", "", c).strip() for c in chosen]
    return " ".join(c for c in cleaned if c)


def _build_retailer_search_query(
    comp: ExtractedComponentSpec,
    location: Optional[LocationResponse] = None,
) -> str:
    unit_phrase = _human_unit_phrase(comp.unit)
    clean_name = _compact_component_keywords(comp.name)
    country = (location.country_code if location else "US").upper()
    loc_hint = _extract_search_location_hint(location)

    if comp.category == "permits_approvals":
        retailers = "residential permit cost"
    elif comp.category == "debris_waste":
        retailers = "dumpster rental cost"
    elif country == "GB":
        retailers = "screwfix wickes b&q"
    elif country == "CA":
        retailers = "home depot canada rona"
    elif country == "AU":
        retailers = "bunnings mitre 10"
    elif country in ("NG", "GH", "KE", "ZA"):
        retailers = "building materials price"
    elif country in ("US", ""):
        if comp.category in ("plumbing", "hvac", "electrical"):
            retailers = "home depot lowes cost"
        elif comp.category in ("foundation", "sitework", "masonry_concrete"):
            retailers = "home depot lowes cost"
        else:
            retailers = "home depot lowes menards"
    else:
        retailers = "building material price usd"

    parts = [clean_name, "cost per", unit_phrase]
    if loc_hint:
        parts.append(loc_hint)
    from datetime import datetime, timezone

    cur_year = str(datetime.now(timezone.utc).year)
    parts.extend([retailers, cur_year])
    return " ".join(parts)


async def _fetch_fred_series_fallback(
    missing_ids: list[str],
    *,
    cfg: Settings,
    http: httpx.AsyncClient,
) -> dict[str, tuple[float, str, str]]:
    """Fetch missing BLS construction wage/PPI series from free FRED API or keyless FRED CSV."""
    if not missing_ids:
        return {}
    out: dict[str, tuple[float, str, str]] = {}
    api_key = cfg.fred_api_key.strip()
    headers = {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) BuilderCostStudio/1.0"}

    if api_key:
        # Official free FRED JSON API (120 requests/min)
        async def _fetch_api_one(sid: str) -> None:
            try:
                resp = await http.get(
                    _FRED_API_ENDPOINT,
                    params={
                        "series_id": sid,
                        "api_key": api_key,
                        "file_type": "json",
                        "sort_order": "desc",
                        "limit": 5,
                    },
                    headers=headers,
                    timeout=6.0,
                )
                if resp.status_code != 200:
                    return
                for obs in (resp.json().get("observations") or []):
                    val_str = str(obs.get("value") or "").strip()
                    if not val_str or val_str == ".":
                        continue
                    out[sid] = (float(val_str), str(obs.get("date") or "").strip(), "FRED Official API")
                    return
            except Exception:
                return

        await asyncio.gather(*(_fetch_api_one(s) for s in missing_ids), return_exceptions=True)
        return out

    # Polite, paced keyless FRED public CSV fallback (prioritize core wage & primary material PPIs)
    priority_order = [
        "CES2000000003",
        "CES2023800003",
        "WPU0811",
        "WPU133",
        "WPU137",
        "WPU1017",
        "WPU1392",
        "WPU083",
        "WPU1178",
        "WPU0721",
        "WPU1322",
    ]
    ordered = [s for s in priority_order if s in missing_ids] + [s for s in missing_ids if s not in priority_order]
    consecutive_403 = 0
    fred_deadline = time.monotonic() + 6.5
    for idx_s, sid in enumerate(ordered):
        if time.monotonic() >= fred_deadline:
            break
        if consecutive_403 >= 3 and out:
            break
        if idx_s > 0:
            await asyncio.sleep(0.18)
        remaining = max(1.0, min(3.5, fred_deadline - time.monotonic()))
        try:
            resp = await http.get(
                _FRED_CSV_ENDPOINT,
                params={"id": sid},
                headers=headers,
                timeout=remaining,
            )
            if resp.status_code == 403:
                consecutive_403 += 1
                continue
            if resp.status_code != 200:
                continue
            consecutive_403 = 0
            lines = [ln.strip() for ln in resp.text.splitlines() if ln.strip() and "," in ln]
            for ln in reversed(lines[1:]):
                dt_str, val_str = ln.split(",", 1)
                val_str = val_str.strip()
                if not val_str or val_str == ".":
                    continue
                out[sid] = (float(val_str), dt_str.strip(), "FRED Public Data")
                break
        except Exception:
            continue
    return out


async def fetch_bls_series(
    *,
    settings: Optional[Settings] = None,
    client: Optional[httpx.AsyncClient] = None,
    use_cache: bool = True,
) -> tuple[dict[str, tuple[float, str]], Optional[str]]:
    global _BLS_CACHE
    now = time.monotonic()
    if use_cache and _BLS_CACHE is not None and (now - _BLS_CACHE[0]) < _BLS_CACHE_TTL_SECONDS:
        return _BLS_CACHE[1], None

    cfg = settings or get_settings()
    series_ids = [
        "CES2000000003",
        "CES2023800003",
        "WPU0811",
        "WPU083",
        "WPU1322",
        "WPU133",
        "WPU137",
        "WPU1017",
        "WPU1392",
        "WPU1178",
        "WPU0721",
    ]

    store = None
    if use_cache:
        try:
            store = get_store(cfg)
            fresh_db = store.get_macro_series(series_ids, max_age_seconds=BLS_FRESH_TTL_SECONDS)
            # Serve immediately from SQLite when all series are cached OR when keyless mode already has live construction wages cached.
            if len(fresh_db) >= len(series_ids) or (
                not cfg.bls_api_key.strip()
                and not cfg.fred_api_key.strip()
                and "CES2000000003" in fresh_db
            ):
                parsed_db = {sid: (val, period) for sid, (val, period, _src) in fresh_db.items()}
                for sid, (_val, _period, src) in fresh_db.items():
                    _BLS_SOURCE_BY_SERIES[sid] = src
                _BLS_CACHE = (now, parsed_db)
                return parsed_db, None
        except Exception:
            store = None

    payload: dict[str, Any] = {"seriesid": series_ids}
    if cfg.bls_api_key.strip():
        payload["registrationkey"] = cfg.bls_api_key.strip()

    owns_client = client is None
    http = client or httpx.AsyncClient(timeout=8.0, follow_redirects=True)
    bls_err: Optional[str] = None
    parsed: dict[str, tuple[float, str]] = {}
    to_persist: dict[str, tuple[float, str, str]] = {}
    network_unreachable = False

    try:
        try:
            resp = await http.post(_BLS_ENDPOINT, json=payload)
            if resp.status_code != 200:
                bls_err = f"BLS API returned HTTP {resp.status_code}"
            else:
                body = resp.json()
                if body.get("status") != "REQUEST_SUCCEEDED":
                    msg = "; ".join(str(m) for m in (body.get("message") or [])) or str(body.get("status"))
                    bls_err = f"BLS API status {body.get('status')}: {msg}"
                else:
                    results = (body.get("Results") or {}).get("series") or []
                    for series in results:
                        sid = str(series.get("seriesID") or "").strip()
                        data_rows = series.get("data") or []
                        if not sid or not data_rows:
                            continue
                        latest = data_rows[0]
                        try:
                            val = float(latest["value"])
                            period = f"{latest.get('periodName', '')} {latest.get('year', '')}".strip()
                            parsed[sid] = (val, period)
                            to_persist[sid] = (val, period, "US BLS Public API")
                            _BLS_SOURCE_BY_SERIES[sid] = "US BLS Public API"
                        except (KeyError, ValueError, TypeError):
                            continue
                    if not parsed:
                        bls_err = "BLS API returned empty series data"
        except (httpx.ConnectTimeout, httpx.ConnectError, httpx.NetworkError) as exc:
            network_unreachable = True
            bls_err = f"BLS API request failed: {exc}"
        except Exception as exc:
            bls_err = f"BLS API request failed: {exc}"

        # When BLS hits its 25/day unauthenticated cap (while network IS reachable),
        # automatically supplement from free FRED construction wage & PPI data!
        missing_after_bls = [s for s in series_ids if s not in parsed]
        if missing_after_bls and not network_unreachable:
            fred_hits = await _fetch_fred_series_fallback(missing_after_bls, cfg=cfg, http=http)
            for sid, (val, period, src) in fred_hits.items():
                parsed[sid] = (val, period)
                to_persist[sid] = (val, period, src)
                _BLS_SOURCE_BY_SERIES[sid] = src

        # Optional free US Census Bureau New Residential Construction permit index when CENSUS_API_KEY exists
        if not network_unreachable and cfg.census_api_key.strip() and "WPU1322" not in parsed:
            census_hit = await _fetch_census_resconst_index(cfg, http)
            if census_hit is not None:
                c_val, c_period = census_hit
                # Normalize permit activity around 1,000k SAAR baseline into WPU1322-compatible scale
                norm_idx = round(345.0 * max(0.88, min(1.18, c_val / 1000.0)), 2)
                parsed["WPU1322"] = (norm_idx, c_period)
                to_persist["WPU1322"] = (norm_idx, c_period, "US Census Bureau ResConst API")
                _BLS_SOURCE_BY_SERIES["WPU1322"] = "US Census Bureau ResConst API"

        if use_cache and store is not None and to_persist:
            try:
                store.save_macro_series(to_persist)
            except Exception:
                pass

        # Backfill any still-missing series from SQLite stale cache (up to 7 days)
        if use_cache and store is not None and len(parsed) < len(series_ids):
            try:
                stale_db = store.get_macro_series(series_ids, max_age_seconds=BLS_STALE_MAX_SECONDS)
                for sid, (val, period, src) in stale_db.items():
                    if sid not in parsed:
                        parsed[sid] = (val, period)
                        _BLS_SOURCE_BY_SERIES[sid] = f"{src} (SQLite Cache)"
            except Exception:
                pass

        if parsed:
            if use_cache:
                _BLS_CACHE = (now, parsed)
            return parsed, (None if len(parsed) >= len(series_ids) else bls_err)
        return {}, bls_err or "Live BLS/FRED series unavailable"
    finally:
        if owns_client:
            await http.aclose()


def _has_configured_commercial_search(cfg: Settings) -> bool:
    return bool(
        cfg.serpapi_api_key.strip()
        or cfg.serper_api_key.strip()
        or (cfg.google_cse_api_key.strip() and cfg.google_cse_cx.strip())
        or cfg.brave_search_api_key.strip()
        or cfg.tavily_api_key.strip()
        or cfg.exa_api_key.strip()
    )


async def _fetch_census_resconst_index(
    cfg: Settings,
    http: httpx.AsyncClient,
) -> Optional[tuple[float, str]]:
    """Query free US Census Bureau New Residential Construction API when CENSUS_API_KEY is configured."""
    key = cfg.census_api_key.strip()
    if not key:
        return None
    try:
        resp = await http.get(
            _CENSUS_RESCONST_ENDPOINT,
            params={
                "get": "cell_value,time_slot_name",
                "category_code": "PERMITS",
                "data_type_code": "SINGLE",
                "seasonally_adj": "yes",
                "time": "from 2025",
                "key": key,
            },
            timeout=5.5,
        )
        if resp.status_code != 200:
            return None
        rows = resp.json()
        if not isinstance(rows, list) or len(rows) < 2:
            return None
        for row in reversed(rows[1:]):
            if not isinstance(row, list) or len(row) < 2:
                continue
            try:
                val = float(row[0])
                period = str(row[1]).strip()
                if val > 0:
                    return val, period
            except (ValueError, TypeError):
                continue
    except Exception:
        return None
    return None


async def _lookup_onebuild_unit_cost(
    comp: ExtractedComponentSpec,
    location: Optional[LocationResponse],
    cfg: Settings,
    http: httpx.AsyncClient,
    baseline_cents: int,
) -> Optional[tuple[int, str, str]]:
    """Query optional 1Build GraphQL construction cost API when ONEBUILD_API_KEY is configured."""
    api_key = cfg.onebuild_api_key.strip()
    if not api_key:
        return None

    loc_text = _extract_search_location_hint(location) or "United States"
    search_term = _compact_component_keywords(comp.name)
    gql_query = (
        "query SearchCostItems($term: String!, $state: String) { "
        "sources(input: { searchTerm: $term, state: $state, page: { limit: 5 } }) { "
        "nodes { id name unit calculatedUnitRateUsd materialRateUsd laborRateUsd } } }"
    )
    # Extract 2-letter US state abbreviation if present in location
    state_match = re.search(r"\b([A-Z]{2})\b", (location.query if location else "") or "")
    state_code = state_match.group(1) if state_match else None
    try:
        resp = await http.post(
            _ONEBUILD_GRAPHQL_ENDPOINT,
            headers={
                "1build-api-key": api_key,
                "Content-Type": "application/json",
            },
            json={
                "query": gql_query,
                "variables": {"term": search_term, "state": state_code},
            },
            timeout=6.0,
        )
        if resp.status_code != 200:
            return None
        nodes = (((resp.json().get("data") or {}).get("sources") or {}).get("nodes")) or []
        lo_bound = max(50, int(baseline_cents * 0.25))
        hi_bound = max(lo_bound + 200, int(baseline_cents * 4.5))
        for node in nodes:
            if not isinstance(node, dict):
                continue
            rate = node.get("materialRateUsd") or node.get("calculatedUnitRateUsd")
            if rate is None:
                continue
            cents = int(round(float(rate) * 100))
            if lo_bound <= cents <= hi_bound:
                item_name = str(node.get("name") or search_term)[:64]
                return cents, f"1Build Construction Cost API ({item_name}, {loc_text})", "https://www.1build.com/api"
    except Exception:
        return None
    return None


async def _search_via_configured_api(
    query: str,
    cfg: Settings,
    http: httpx.AsyncClient,
    *,
    comp: Optional[ExtractedComponentSpec] = None,
    location: Optional[LocationResponse] = None,
) -> list[dict[str, str]]:
    """Query optional user-configured SerpApi / Serper / Brave / Tavily / Exa search APIs when keys exist."""
    country = (location.country_code if location else "US").upper()

    # 1. SerpApi (Direct Home Depot shelf SKU engine + Google Shopping)
    if cfg.serpapi_api_key.strip():
        serp_key = cfg.serpapi_api_key.strip()
        short_q = _compact_component_keywords(comp.name) if comp else query
        try:
            # Prefer Home Depot direct engine for US physical materials, else Google Shopping
            use_hd = (
                country in ("US", "")
                and comp is not None
                and comp.category not in ("permits_approvals", "debris_waste", "sitework")
            )
            params: dict[str, Any] = {
                "api_key": serp_key,
                "engine": "home_depot" if use_hd else "google_shopping",
                "q": short_q if use_hd else query,
            }
            if not use_hd:
                params["gl"] = country.lower() if len(country) == 2 else "us"
                params["hl"] = "en"
            resp = await http.get(_SERPAPI_ENDPOINT, params=params, timeout=7.0)
            if resp.status_code == 200:
                body = resp.json()
                hits: list[dict[str, str]] = []
                if use_hd:
                    for item in (body.get("products") or [])[:8]:
                        if not isinstance(item, dict):
                            continue
                        price_val = item.get("price")
                        price_str = f"${float(price_val):,.2f}" if isinstance(price_val, (int, float)) and price_val > 0 else ""
                        title = str(item.get("title") or "").strip()
                        link = str(item.get("link") or "https://www.homedepot.com/").strip()
                        brand = str(item.get("brand") or "Home Depot").strip()
                        if title and price_str:
                            hits.append({
                                "title": title,
                                "url": link,
                                "snippet": f"{brand} Home Depot retail price {price_str} per {_human_unit_phrase(comp.unit) if comp else 'unit'}",
                            })
                for item in (body.get("shopping_results") or [])[:8]:
                    if not isinstance(item, dict):
                        continue
                    price_str = str(item.get("price") or "").strip()
                    if not price_str and isinstance(item.get("extracted_price"), (int, float)):
                        price_str = f"${float(item['extracted_price']):,.2f}"
                    title = str(item.get("title") or "").strip()
                    link = str(item.get("product_link") or item.get("link") or "").strip()
                    source = str(item.get("source") or "Online Retailer").strip()
                    if title and price_str and link:
                        hits.append({
                            "title": f"{title} - {source}",
                            "url": link,
                            "snippet": f"{source} live shopping price {price_str}",
                        })
                if hits:
                    return hits
        except Exception:
            pass

    # 2. Serper.dev (Google Shopping + Google Organic Search JSON)
    if cfg.serper_api_key.strip():
        serper_key = cfg.serper_api_key.strip()
        serper_headers = {"X-API-KEY": serper_key, "Content-Type": "application/json"}
        combined_hits: list[dict[str, str]] = []
        try:
            shop_q = (
                f"{_compact_component_keywords(comp.name)} {_human_unit_phrase(comp.unit)}"
                if comp and comp.category not in ("permits_approvals", "debris_waste")
                else query
            )
            shop_resp = await http.post(
                _SERPER_SHOPPING_ENDPOINT,
                json={"q": shop_q, "num": 6, "gl": country.lower() if len(country) == 2 else "us"},
                headers=serper_headers,
                timeout=6.0,
            )
            if shop_resp.status_code == 200:
                for item in (shop_resp.json().get("shopping") or [])[:6]:
                    if not isinstance(item, dict):
                        continue
                    price_str = str(item.get("price") or "").strip()
                    link = str(item.get("link") or "").strip()
                    src = str(item.get("source") or "Retailer").strip()
                    title = str(item.get("title") or "").strip()
                    if price_str and link:
                        combined_hits.append({
                            "title": f"{title} - {src}",
                            "url": link,
                            "snippet": f"{src} price {price_str}",
                        })
        except Exception:
            pass
        try:
            resp = await http.post(
                _SERPER_SEARCH_ENDPOINT,
                json={"q": query, "num": 8},
                headers=serper_headers,
                timeout=6.0,
            )
            if resp.status_code == 200:
                organic = resp.json().get("organic") or []
                for item in organic:
                    if isinstance(item, dict):
                        combined_hits.append({
                            "title": str(item.get("title") or ""),
                            "url": str(item.get("link") or ""),
                            "snippet": str(item.get("snippet") or ""),
                        })
        except Exception:
            pass
        if combined_hits:
            return combined_hits

    # 2b. Google Custom Search JSON API (FREE 100 queries/day forever when key + cx exist)
    if cfg.google_cse_api_key.strip() and cfg.google_cse_cx.strip():
        try:
            resp = await http.get(
                _GOOGLE_CSE_ENDPOINT,
                params={
                    "key": cfg.google_cse_api_key.strip(),
                    "cx": cfg.google_cse_cx.strip(),
                    "q": query,
                    "num": 8,
                },
                timeout=6.0,
            )
            if resp.status_code == 200:
                items = resp.json().get("items") or []
                out_gcse = [
                    {
                        "title": str(item.get("title") or ""),
                        "url": str(item.get("link") or ""),
                        "snippet": str(item.get("snippet") or ""),
                    }
                    for item in items
                    if isinstance(item, dict) and item.get("link")
                ]
                if out_gcse:
                    return out_gcse
        except Exception:
            pass

    # 3. Brave Search API
    if cfg.brave_search_api_key.strip():
        try:
            resp = await http.get(
                _BRAVE_SEARCH_ENDPOINT,
                params={"q": query, "count": 8},
                headers={
                    "Accept": "application/json",
                    "X-Subscription-Token": cfg.brave_search_api_key.strip(),
                },
                timeout=6.0,
            )
            if resp.status_code == 200:
                web_items = ((resp.json().get("web") or {}).get("results")) or []
                return [
                    {
                        "title": str(item.get("title") or ""),
                        "url": str(item.get("url") or ""),
                        "snippet": str(item.get("description") or ""),
                    }
                    for item in web_items
                    if isinstance(item, dict)
                ]
        except Exception:
            pass

    # 4. Tavily Search API
    if cfg.tavily_api_key.strip():
        try:
            resp = await http.post(
                _TAVILY_SEARCH_ENDPOINT,
                json={"api_key": cfg.tavily_api_key.strip(), "query": query, "max_results": 8},
                timeout=6.0,
            )
            if resp.status_code == 200:
                results = resp.json().get("results") or []
                return [
                    {
                        "title": str(item.get("title") or ""),
                        "url": str(item.get("url") or ""),
                        "snippet": str(item.get("content") or ""),
                    }
                    for item in results
                    if isinstance(item, dict)
                ]
        except Exception:
            pass

    # 5. Exa Semantic Search API
    if cfg.exa_api_key.strip():
        try:
            resp = await http.post(
                _EXA_SEARCH_ENDPOINT,
                headers={
                    "x-api-key": cfg.exa_api_key.strip(),
                    "Content-Type": "application/json",
                },
                json={
                    "query": query,
                    "numResults": 8,
                    "contents": {"highlights": {"numSentences": 3}},
                },
                timeout=6.5,
            )
            if resp.status_code == 200:
                results = resp.json().get("results") or []
                out_exa: list[dict[str, str]] = []
                for item in results:
                    if not isinstance(item, dict):
                        continue
                    hl = item.get("highlights")
                    snippet = " ".join(str(x) for x in hl) if isinstance(hl, list) else str(item.get("text") or "")
                    out_exa.append({
                        "title": str(item.get("title") or ""),
                        "url": str(item.get("url") or ""),
                        "snippet": snippet[:320],
                    })
                if out_exa:
                    return out_exa
        except Exception:
            pass

    return []


def _ddgs_search_sync(query: str, max_results: int = 8) -> list[dict[str, str]]:
    from ddgs import DDGS  # lazy import so graceful fallback works if not installed

    with DDGS(timeout=4.5) as ddgs:
        raw = list(ddgs.text(query, max_results=max_results))
    out: list[dict[str, str]] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        url = str(item.get("href") or item.get("link") or "").strip()
        if not url or _is_ad_url(url):
            continue
        out.append(
            {
                "title": str(item.get("title") or "").strip(),
                "url": url,
                "snippet": str(item.get("body") or item.get("snippet") or "").strip(),
            }
        )
    return out


async def _search_web_snippets(
    query: str,
    *,
    cfg: Settings,
    semaphore: asyncio.Semaphore,
    http: httpx.AsyncClient,
    use_cache: bool = True,
    country_code: str = "US",
    comp: Optional[ExtractedComponentSpec] = None,
    location: Optional[LocationResponse] = None,
    stage_deadline: Optional[float] = None,
) -> tuple[list[dict[str, str]], Optional[str]]:
    now = time.monotonic()
    has_comm = _has_configured_commercial_search(cfg)
    cache_key = f"{'api' if has_comm else 'free'}::{query.lower().strip()}"
    if use_cache and cache_key in _WEB_SEARCH_CACHE:
        ts, cached = _WEB_SEARCH_CACHE[cache_key]
        if (now - ts) < _WEB_SEARCH_CACHE_TTL_SECONDS:
            return cached, None

    store = None
    if use_cache:
        try:
            store = get_store(cfg)
            db_hits = store.get_retailer_snippets(cache_key, max_age_seconds=RETAILER_FRESH_TTL_SECONDS)
            if db_hits:
                _WEB_SEARCH_CACHE[cache_key] = (now, db_hits)
                return db_hits, None
        except Exception:
            store = None

    async with semaphore:
        if stage_deadline is not None and (stage_deadline - time.monotonic()) < 1.5:
            # Stage budget nearly elapsed; fall back to stale SQLite cache instead of spawning late threads
            if use_cache and store is not None:
                try:
                    stale_hits = store.get_retailer_snippets(cache_key, max_age_seconds=RETAILER_STALE_MAX_SECONDS)
                    if stale_hits:
                        return stale_hits, None
                except Exception:
                    pass
            return [], "Online retailer search stage budget reached"

        api_hits = await _search_via_configured_api(query, cfg, http, comp=comp, location=location)
        if api_hits:
            filtered = [h for h in api_hits if h.get("url") and not _is_ad_url(h["url"])]
            if use_cache and filtered:
                _WEB_SEARCH_CACHE[cache_key] = (now, filtered)
                if store is not None:
                    try:
                        store.save_retailer_snippets(cache_key, query, country_code, filtered)
                    except Exception:
                        pass
            return filtered, None

        ddgs_err: Optional[str] = None
        ddgs_hits: list[dict[str, str]] = []
        remaining = (stage_deadline - time.monotonic()) if stage_deadline is not None else 5.0
        if remaining >= 2.2:
            try:
                ddgs_hits = await asyncio.wait_for(
                    run_in_search_pool(_ddgs_search_sync, query, 6),
                    timeout=min(5.0, max(2.0, remaining - 0.3)),
                )
            except Exception as exc:
                ddgs_err = f"Online retailer search error: {type(exc).__name__}: {exc}"
        else:
            ddgs_err = "Online retailer search stage budget reached"

        if ddgs_hits:
            if use_cache:
                _WEB_SEARCH_CACHE[cache_key] = (now, ddgs_hits)
                if store is not None:
                    try:
                        store.save_retailer_snippets(cache_key, query, country_code, ddgs_hits)
                    except Exception:
                        pass
            return ddgs_hits, None

        # Graceful SQLite stale fallback (up to 72h) when live web search temporarily throttles
        if use_cache and store is not None:
            try:
                stale_hits = store.get_retailer_snippets(cache_key, max_age_seconds=RETAILER_STALE_MAX_SECONDS)
                if stale_hits:
                    _WEB_SEARCH_CACHE[cache_key] = (now, stale_hits)
                    return stale_hits, None
            except Exception:
                pass

        return [], ddgs_err


def extract_retailer_quotes_from_snippets(
    snippets: list[dict[str, str]],
    baseline_cents: int,
) -> list[RetailerQuote]:
    """Extract all sane, non-ad USD unit prices from online retailer search snippets."""
    low_bound = max(50, int(baseline_cents * 0.25))
    high_bound = max(low_bound + 200, int(baseline_cents * 4.5))

    raw_hits: list[tuple[int, str, str, str]] = []
    seen_keys: set[tuple[int, str]] = set()

    for entry in snippets:
        url = entry.get("url") or ""
        if _is_ad_url(url):
            continue
        title = entry.get("title") or ""
        snippet = entry.get("snippet") or ""
        retailer = _label_retailer(url)
        blob = f"{title} {snippet}"

        for match in _PRICE_RE.finditer(blob):
            raw_num = match.group(1).replace(",", "")
            try:
                usd_val = float(raw_num)
            except ValueError:
                continue
            cents = int(round(usd_val * 100))
            if not (low_bound <= cents <= high_bound):
                continue
            dedup_key = (cents, retailer)
            if dedup_key in seen_keys:
                continue
            seen_keys.add(dedup_key)
            raw_hits.append((cents, retailer, title[:110] or retailer, url))

    if not raw_hits:
        return []

    raw_hits.sort(key=lambda h: h[0])
    median_cents = int(round(statistics.median([h[0] for h in raw_hits])))

    quotes: list[RetailerQuote] = []
    for cents, retailer, title, url in raw_hits[:8]:
        if cents < int(median_cents * 0.92):
            tier: Literal["low", "medium", "high"] = "low"
        elif cents > int(median_cents * 1.08):
            tier = "high"
        else:
            tier = "medium"
        quotes.append(
            RetailerQuote(
                retailer=retailer,
                title=title,
                price_usd=round(cents / 100.0, 2),
                url=url or None,
                tier=tier,
            )
        )
    return quotes


def _compute_tier_cents_from_quotes(
    quotes: list[RetailerQuote],
    category: str,
) -> tuple[int, int, int]:
    """Compute ordered (low, medium, high) unit cents from extracted live retailer quotes."""
    prices = sorted(max(1, int(round(q.price_usd * 100))) for q in quotes)
    low_f, high_f = _CATEGORY_TIER_SPREADS.get(category, (0.80, 1.35))

    if len(prices) >= 3:
        med = int(round(statistics.median(prices)))
        low = min(prices[0], int(round(med * 0.94)))
        high = max(prices[-1], int(round(med * 1.08)))
    elif len(prices) == 2:
        low, high = prices[0], prices[1]
        med = max(low, int(round((low + high) / 2.0)))
    else:
        med = prices[0]
        low = max(1, int(round(med * low_f)))
        high = max(med, int(round(med * high_f)))

    # Ensure realistic spread when quotes are nearly identical
    if low == med:
        low = max(1, int(round(med * low_f)))
    if high == med:
        high = max(med, int(round(med * high_f)))
    return min(low, med), med, max(high, med)


async def _synthesize_tier_prices_with_ai(
    *,
    components: list[ExtractedComponentSpec],
    snippets_by_idx: dict[int, list[dict[str, str]]],
    baselines_by_idx: dict[int, int],
    ai_provider: str,
    search_model: Optional[str],
    ai_api_key: str,
    ai_base_url: str,
    settings: Settings,
    location: Optional[LocationResponse] = None,
) -> dict[int, tuple[int, int, int, Optional[str]]]:
    """Use the capable search/reasoning AI model in ONE fast batch call to extract Low/Med/High prices from retailer snippets."""
    if not snippets_by_idx or not search_model:
        return {}

    batch_items: list[dict[str, Any]] = []
    for idx, snippets in snippets_by_idx.items():
        if not snippets:
            continue
        comp = components[idx]
        compact_snippets = [
            {
                "retailer": _label_retailer(s.get("url") or ""),
                "title": (s.get("title") or "")[:95],
                "snippet": (s.get("snippet") or "")[:190],
            }
            for s in snippets[:4]
        ]
        batch_items.append(
            {
                "index": idx,
                "component": comp.name,
                "unit": comp.unit,
                "category": comp.category,
                "snippets": compact_snippets,
            }
        )

    if not batch_items:
        return {}

    loc_context = (
        f"Property Location: {location.display_name} ({location.country_code}, currency {location.currency_code}). "
        "Convert any regional material quotes to equivalent USD base unit prices.\n"
        if location
        else ""
    )
    # Keep prompt compact so CPU-only Ollama synthesis finishes in seconds, never timing out
    compact_batch = batch_items[:8]
    prompt = (
        "You are a construction estimator extracting unit material prices from Home Depot, Lowe's, Menards, and regional supplier web search snippets.\n"
        f"{loc_context}"
        "For each item below, inspect its snippets and return strict JSON:\n"
        '{"prices": [{"index": 0, "low_unit_usd": 3.85, "medium_unit_usd": 5.48, "high_unit_usd": 7.95, "retailer": "Home Depot / Lowe\'s"}]}\n'
        "Rules:\n"
        "- Prices MUST be per the exact requested unit (never pallet/bulk/installed totals unless unit is system).\n"
        "- low_unit_usd = economy/builder-grade, medium_unit_usd = standard retail, high_unit_usd = premium/architectural.\n"
        "- Require 0 < low_unit_usd <= medium_unit_usd <= high_unit_usd.\n"
        "- Omit items whose snippets contain no credible unit price.\n\n"
        f"Items:\n{json.dumps(compact_batch)}"
    )

    provider = (ai_provider or "ollama").strip().lower()
    raw_text = ""

    try:
        import os as _os
        cpu_threads = max(2, (_os.cpu_count() or 4) // 2)
        async with httpx.AsyncClient(timeout=httpx.Timeout(connect=5.0, read=18.0, write=10.0, pool=5.0)) as http:
            if provider == "ollama":
                base = (ai_base_url or settings.ollama_base_url).rstrip("/")
                payload: dict[str, Any] = {
                    "model": search_model,
                    "stream": False,
                    "keep_alive": "2m",
                    "format": "json",
                    "think": False,
                    "options": {
                        "num_ctx": 2048,
                        "num_predict": 320,
                        "num_thread": cpu_threads,
                        "temperature": 0.05,
                    },
                    "messages": [{"role": "user", "content": prompt}],
                }
                resp = await http.post(f"{base}/api/chat", json=payload)
                if resp.status_code == 400:
                    payload.pop("think", None)
                    resp = await http.post(f"{base}/api/chat", json=payload)
                if resp.status_code != 200:
                    return {}
                raw_text = str(((resp.json().get("message") or {}).get("content")) or "")
            elif provider == "openai" and ai_api_key.strip():
                base = (ai_base_url or "https://api.openai.com").rstrip("/")
                resp = await http.post(
                    f"{base}/v1/chat/completions",
                    headers={"Authorization": f"Bearer {ai_api_key.strip()}", "Content-Type": "application/json"},
                    json={
                        "model": search_model,
                        "response_format": {"type": "json_object"},
                        "messages": [{"role": "user", "content": prompt}],
                    },
                )
                if resp.status_code != 200:
                    return {}
                choices = resp.json().get("choices") or []
                raw_text = str(((choices[0].get("message") or {}).get("content")) or "") if choices else ""
            elif provider == "gemini" and ai_api_key.strip():
                base = (ai_base_url or "https://generativelanguage.googleapis.com").rstrip("/")
                resp = await http.post(
                    f"{base}/v1beta/models/{search_model}:generateContent",
                    headers={"x-goog-api-key": ai_api_key.strip(), "Content-Type": "application/json"},
                    json={
                        "contents": [{"parts": [{"text": prompt}]}],
                        "generationConfig": {"responseMimeType": "application/json"},
                    },
                )
                if resp.status_code != 200:
                    return {}
                cands = resp.json().get("candidates") or []
                parts = ((cands[0].get("content") or {}).get("parts") or []) if cands else []
                raw_text = "\n".join(str(p.get("text") or "") for p in parts if isinstance(p, dict))
            elif provider == "anthropic" and ai_api_key.strip():
                base = (ai_base_url or "https://api.anthropic.com").rstrip("/")
                resp = await http.post(
                    f"{base}/v1/messages",
                    headers={
                        "x-api-key": ai_api_key.strip(),
                        "anthropic-version": "2023-06-01",
                        "Content-Type": "application/json",
                    },
                    json={
                        "model": search_model,
                        "max_tokens": 1024,
                        "messages": [{"role": "user", "content": prompt}],
                    },
                )
                if resp.status_code != 200:
                    return {}
                blocks = resp.json().get("content") or []
                raw_text = "\n".join(str(b.get("text") or "") for b in blocks if isinstance(b, dict) and b.get("type") == "text")
            else:
                return {}
    except Exception:
        return {}

    # Parse and strictly sanity-bound every AI-extracted price
    try:
        start = raw_text.find("{")
        end = raw_text.rfind("}")
        if start == -1 or end <= start:
            return {}
        parsed = json.loads(raw_text[start : end + 1])
        rows = parsed.get("prices")
        if not isinstance(rows, list):
            return {}
    except Exception:
        return {}

    validated: dict[int, tuple[int, int, int, Optional[str]]] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        try:
            idx = int(row["index"])
            if idx not in baselines_by_idx:
                continue
            baseline = baselines_by_idx[idx]
            lo_bound = max(50, int(baseline * 0.25))
            hi_bound = max(lo_bound + 200, int(baseline * 4.5))

            lo_c = int(round(float(row["low_unit_usd"]) * 100))
            med_c = int(round(float(row["medium_unit_usd"]) * 100))
            hi_c = int(round(float(row["high_unit_usd"]) * 100))
            if not (lo_bound <= med_c <= hi_bound):
                continue
            lo_c = max(lo_bound, min(lo_c, med_c))
            hi_c = min(hi_bound, max(hi_c, med_c))
            retailer_note = str(row.get("retailer") or "").strip() or None
            validated[idx] = (lo_c, med_c, hi_c, retailer_note)
        except Exception:
            continue

    return validated


async def _probe_live_web_reachable(http: httpx.AsyncClient) -> tuple[bool, Optional[str]]:
    """Lightweight reachability check so offline/blocked environments fall back cleanly without hanging."""
    try:
        resp = await http.get(_BING_PROBE_ENDPOINT, params={"q": "construction", "format": "rss"}, timeout=3.0)
        return resp.status_code < 500, None
    except Exception as exc:
        return False, f"Outbound web search blocked/unreachable: {exc}"


async def price_components_and_labor(
    *,
    components: list[ExtractedComponentSpec],
    labor_hints: list[ExtractedLaborHint],
    allow_live_pricing: bool = True,
    settings: Optional[Settings] = None,
    bls_client: Optional[httpx.AsyncClient] = None,
    web_client: Optional[httpx.AsyncClient] = None,
    use_bls_cache: bool = True,
    location: Optional[LocationResponse] = None,
    ai_provider: str = "ollama",
    search_model: Optional[str] = None,
    ai_api_key: str = "",
    ai_base_url: str = "",
    enable_ai_price_synthesis: bool = True,
) -> tuple[list[PricedMaterial], list[PricedLabor]]:
    cfg = settings or get_settings()
    bls_data: dict[str, tuple[float, str]] = {}
    bls_err: Optional[str] = "Live pricing disabled by request"

    if allow_live_pricing:
        bls_data, bls_err = await fetch_bls_series(
            settings=cfg,
            client=bls_client,
            use_cache=use_bls_cache,
        )

    semaphore = asyncio.Semaphore(6)
    owns_web = web_client is None
    http_web = web_client or httpx.AsyncClient(
        timeout=5.0,
        headers={"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) BuilderCostEstimator/1.0"},
        follow_redirects=True,
    )

    from app.benchmarks import compute_year_escalation_factor

    cur_year, year_esc = compute_year_escalation_factor(location.country_code if location else "US")

    baselines_by_idx: dict[int, int] = {}
    meta_by_idx: dict[int, tuple[int, str, float]] = {}
    for idx, comp in enumerate(components):
        raw_base_c, sid, ppi = _baseline_cents_for_component(comp)
        base_c = max(1, int(round(raw_base_c * year_esc)))
        baselines_by_idx[idx] = base_c
        meta_by_idx[idx] = (base_c, sid, ppi)

    snippets_by_idx: dict[int, list[dict[str, str]]] = {}
    quotes_by_idx: dict[int, list[RetailerQuote]] = {}
    onebuild_by_idx: dict[int, tuple[int, str, str]] = {}
    web_err_by_idx: dict[int, Optional[str]] = {}
    ai_prices_by_idx: dict[int, tuple[int, int, int, Optional[str]]] = {}

    try:
        if allow_live_pricing:
            # Commercial search API keys or 1Build API bypass Bing reachability probe
            has_paid_pricing_api = _has_configured_commercial_search(cfg) or bool(cfg.onebuild_api_key.strip())
            web_ok, probe_err = (True, None) if has_paid_pricing_api else await _probe_live_web_reachable(http_web)
            if not web_ok:
                for idx in range(len(components)):
                    web_err_by_idx[idx] = probe_err
            else:
                stage_deadline = time.monotonic() + (18.0 if has_paid_pricing_api else 14.0)

                async def _search_one(idx: int, comp: ExtractedComponentSpec) -> None:
                    if cfg.onebuild_api_key.strip():
                        ob_hit = await _lookup_onebuild_unit_cost(comp, location, cfg, http_web, baselines_by_idx[idx])
                        if ob_hit is not None:
                            onebuild_by_idx[idx] = ob_hit
                            return
                    query = _build_retailer_search_query(comp, location=location)
                    snippets, err = await _search_web_snippets(
                        query,
                        cfg=cfg,
                        semaphore=semaphore,
                        http=http_web,
                        use_cache=use_bls_cache,
                        country_code=(location.country_code if location else "US"),
                        comp=comp,
                        location=location,
                        stage_deadline=stage_deadline,
                    )
                    snippets_by_idx[idx] = snippets
                    web_err_by_idx[idx] = err
                    quotes_by_idx[idx] = extract_retailer_quotes_from_snippets(snippets, baselines_by_idx[idx])

                # Higher throughput when commercial search keys are active, balanced 6-worker pacing when keyless
                if has_paid_pricing_api:
                    semaphore = asyncio.Semaphore(8)
                tasks = [asyncio.create_task(_search_one(i, c)) for i, c in enumerate(components)]
                done, pending = await asyncio.wait(tasks, timeout=max(2.0, stage_deadline - time.monotonic() + 0.5))
                for task in pending:
                    task.cancel()
                if pending:
                    await asyncio.wait(pending, timeout=1.0)

                # Run capable AI search-model synthesis when fast paid provider is active, OR on local Ollama
                # only when fewer than 2 deterministic live quotes were extracted (avoids slow extra CPU LLM pass).
                deterministic_live_hits = sum(1 for q in quotes_by_idx.values() if q)
                should_run_ai_synth = (
                    enable_ai_price_synthesis
                    and bool(search_model)
                    and any(snippets_by_idx.values())
                    and (ai_provider != "ollama" or deterministic_live_hits < 2)
                )
                if should_run_ai_synth:
                    ai_prices_by_idx = await _synthesize_tier_prices_with_ai(
                        components=components,
                        snippets_by_idx=snippets_by_idx,
                        baselines_by_idx=baselines_by_idx,
                        ai_provider=ai_provider,
                        search_model=search_model,
                        ai_api_key=ai_api_key,
                        ai_base_url=ai_base_url,
                        settings=cfg,
                        location=location,
                    )
    finally:
        if owns_web:
            await http_web.aclose()

    priced_materials: list[PricedMaterial] = []
    for idx, comp in enumerate(components):
        baseline_cents, series_id, ppi_ref = meta_by_idx[idx]
        low_f, high_f = _CATEGORY_TIER_SPREADS.get(comp.category, (0.80, 1.35))
        quotes = quotes_by_idx.get(idx) or []
        onebuild_hit = onebuild_by_idx.get(idx)
        ai_hit = ai_prices_by_idx.get(idx)
        snippets = snippets_by_idx.get(idx) or []

        if allow_live_pricing and onebuild_hit is not None:
            ob_cents, ob_src, ob_url = onebuild_hit
            priced_materials.append(
                PricedMaterial(
                    name=comp.name,
                    category=comp.category,
                    specification=comp.specification,
                    quantity=comp.quantity,
                    unit=comp.unit,
                    base_unit_cost_cents=max(1, ob_cents),
                    pricing_source="live_api",
                    source_name=ob_src,
                    source_url=ob_url,
                    fallback_reason=None,
                    low_unit_cost_cents=max(1, int(round(ob_cents * low_f))),
                    high_unit_cost_cents=max(ob_cents, int(round(ob_cents * high_f))),
                    retailer_quotes=(),
                    search_model_used=None,
                    static_baseline_cents=baseline_cents,
                )
            )
            continue

        if allow_live_pricing and (quotes or ai_hit):
            if ai_hit is not None:
                lo_c, med_c, hi_c, retailer_note = ai_hit
                if quotes:
                    # Blend deterministic retailer quotes with AI-synthesized unit prices
                    q_lo, q_med, q_hi = _compute_tier_cents_from_quotes(quotes, comp.category)
                    lo_c = min(lo_c, q_lo)
                    hi_c = max(hi_c, q_hi)
                    med_c = max(lo_c, min(hi_c, int(round((med_c + q_med) / 2.0))))
                primary_url = (quotes[0].url if quotes else None) or (snippets[0].get("url") if snippets else None)
                retailer_names = sorted({q.retailer for q in quotes})
                retailer_label = retailer_note or (", ".join(retailer_names[:3]) if retailer_names else "Online Retailers")
                priced_materials.append(
                    PricedMaterial(
                        name=comp.name,
                        category=comp.category,
                        specification=comp.specification,
                        quantity=comp.quantity,
                        unit=comp.unit,
                        base_unit_cost_cents=max(1, med_c),
                        pricing_source="live_web",
                        source_name=f"Live Retailer Search ({retailer_label})",
                        source_url=primary_url,
                        fallback_reason=None,
                        low_unit_cost_cents=max(1, lo_c),
                        high_unit_cost_cents=max(med_c, hi_c),
                        retailer_quotes=tuple(quotes),
                        search_model_used=search_model,
                        static_baseline_cents=baseline_cents,
                    )
                )
                continue

            # Deterministic multi-retailer live web quotes found
            lo_c, med_c, hi_c = _compute_tier_cents_from_quotes(quotes, comp.category)
            retailer_names = sorted({q.retailer for q in quotes})
            retailer_label = ", ".join(retailer_names[:3]) if retailer_names else "Online Retailers"
            primary_url = quotes[0].url or (snippets[0].get("url") if snippets else None)
            priced_materials.append(
                PricedMaterial(
                    name=comp.name,
                    category=comp.category,
                    specification=comp.specification,
                    quantity=comp.quantity,
                    unit=comp.unit,
                    base_unit_cost_cents=max(1, med_c),
                    pricing_source="live_web",
                    source_name=f"Live Retailer Search ({retailer_label})",
                    source_url=primary_url,
                    fallback_reason=None,
                    low_unit_cost_cents=max(1, lo_c),
                    high_unit_cost_cents=max(med_c, hi_c),
                    retailer_quotes=tuple(quotes),
                    search_model_used=search_model if ai_prices_by_idx else None,
                    static_baseline_cents=baseline_cents,
                )
            )
            continue

        if allow_live_pricing and series_id in bls_data:
            latest_ppi, period_label = bls_data[series_id]
            ratio = max(0.65, min(1.85, latest_ppi / max(1.0, ppi_ref)))
            adj_cents = max(1, int(round(baseline_cents * ratio)))
            macro_src = _BLS_SOURCE_BY_SERIES.get(series_id, "US BLS Public API")
            if "FRED" in macro_src:
                macro_url = f"https://fred.stlouisfed.org/series/{series_id}"
            elif "Census" in macro_src:
                macro_url = "https://www.census.gov/construction/nrc/"
            else:
                macro_url = f"{_BLS_ENDPOINT}{series_id}"
            priced_materials.append(
                PricedMaterial(
                    name=comp.name,
                    category=comp.category,
                    specification=comp.specification,
                    quantity=comp.quantity,
                    unit=comp.unit,
                    base_unit_cost_cents=adj_cents,
                    pricing_source="live_api",
                    source_name=f"{macro_src} ({series_id}, {period_label})".strip(),
                    source_url=macro_url,
                    fallback_reason=None,
                    low_unit_cost_cents=max(1, int(round(adj_cents * low_f))),
                    high_unit_cost_cents=max(adj_cents, int(round(adj_cents * high_f))),
                    retailer_quotes=(),
                    search_model_used=search_model if ai_prices_by_idx else None,
                    static_baseline_cents=baseline_cents,
                )
            )
            continue

        # Apply Continuous RL TD(0) learned calibration when live search is unavailable/timed out
        effective_baseline = baseline_cents
        effective_low_f = low_f
        effective_high_f = high_f
        source_label = "BuilderCost Calibrated Baseline"
        if cfg.enable_continuous_rl:
            try:
                from app.rl_engine import get_rl_engine

                rl_cal = get_rl_engine(cfg).get_calibrated_unit_baseline(
                    country_code=(location.country_code if location else "US"),
                    category=comp.category,
                    unit=comp.unit,
                    static_baseline_cents=baseline_cents,
                )
                if rl_cal is not None:
                    effective_baseline = rl_cal.adjusted_cents
                    if rl_cal.low_factor is not None:
                        effective_low_f = rl_cal.low_factor
                    if rl_cal.high_factor is not None:
                        effective_high_f = rl_cal.high_factor
                    source_label = f"BuilderCost RL-Calibrated Baseline ({rl_cal.source_scope}, n={rl_cal.sample_count})"
            except Exception:
                pass

        web_note = web_err_by_idx.get(idx) or (
            "No in-bounds retail unit price found in Home Depot/Lowe's search snippets"
            if allow_live_pricing
            else None
        )
        reason_parts = [r for r in (bls_err, web_note) if r]
        reason = "; ".join(reason_parts) if reason_parts else "Live lookup unavailable"
        priced_materials.append(
            PricedMaterial(
                name=comp.name,
                category=comp.category,
                specification=comp.specification,
                quantity=comp.quantity,
                unit=comp.unit,
                base_unit_cost_cents=max(1, effective_baseline),
                pricing_source="regional_baseline_fallback",
                source_name=source_label,
                source_url=None,
                fallback_reason=reason,
                low_unit_cost_cents=max(1, int(round(effective_baseline * effective_low_f))),
                high_unit_cost_cents=max(effective_baseline, int(round(effective_baseline * effective_high_f))),
                retailer_quotes=(),
                search_model_used=None,
                static_baseline_cents=baseline_cents,
            )
        )

    priced_labor: list[PricedLabor] = []
    for hint in labor_hints:
        raw_default_cents, series_id, factor = _baseline_for_trade(hint.trade)
        default_cents = max(1, int(round(raw_default_cents * year_esc)))
        resolved_sid = series_id if series_id in bls_data else ("CES2000000003" if "CES2000000003" in bls_data else None)
        if allow_live_pricing and resolved_sid is not None:
            hourly_usd, period_label = bls_data[resolved_sid]
            base_cents = max(1, int(round(hourly_usd * 100.0 * _LABOR_BURDEN_FACTOR * factor)))
            macro_src = _BLS_SOURCE_BY_SERIES.get(resolved_sid, "US BLS Public API")
            macro_url = (
                f"https://fred.stlouisfed.org/series/{resolved_sid}"
                if "FRED" in macro_src
                else f"{_BLS_ENDPOINT}{resolved_sid}"
            )
            priced_labor.append(
                PricedLabor(
                    trade=hint.trade,
                    hours=hint.hours,
                    base_hourly_rate_cents=base_cents,
                    pricing_source="live_api",
                    source_name=f"{macro_src} Burdened Rate ({resolved_sid}, {period_label})".strip(),
                    source_url=macro_url,
                    fallback_reason=None,
                )
            )
        else:
            priced_labor.append(
                PricedLabor(
                    trade=hint.trade,
                    hours=hint.hours,
                    base_hourly_rate_cents=max(1, default_cents),
                    pricing_source="regional_baseline_fallback",
                    source_name="BuilderCost Burdened Trade Labor Baseline",
                    source_url=None,
                    fallback_reason=bls_err or "Live BLS/FRED wage lookup unavailable",
                )
            )

    return priced_materials, priced_labor
