from __future__ import annotations

import asyncio
import time
from typing import Any, Optional

import httpx

from app.config import Settings, get_settings
from app.schemas import CurrencyInfo, LocationResponse


_NOMINATIM_LOCK = asyncio.Lock()
_LAST_NOMINATIM_TS = 0.0
_GEOCODE_CACHE: dict[str, dict[str, Any]] = {}
_FX_CACHE: tuple[float, dict[str, float]] | None = None
_FX_TTL_SECONDS = 3600.0


# Built-in gazetteer fallback: (display_name, country_code, lat, lon)
_GAZETTEER: dict[str, tuple[str, str, float, float]] = {
    "austin": ("Austin, Travis County, Texas, United States", "US", 30.2672, -97.7431),
    "san francisco": ("San Francisco, California, United States", "US", 37.7749, -122.4194),
    "new york": ("New York, New York, United States", "US", 40.7128, -74.0060),
    "nyc": ("New York, New York, United States", "US", 40.7128, -74.0060),
    "seattle": ("Seattle, King County, Washington, United States", "US", 47.6062, -122.3321),
    "chicago": ("Chicago, Cook County, Illinois, United States", "US", 41.8781, -87.6298),
    "los angeles": ("Los Angeles, California, United States", "US", 34.0522, -118.2437),
    "boston": ("Boston, Suffolk County, Massachusetts, United States", "US", 42.3601, -71.0589),
    "denver": ("Denver, Colorado, United States", "US", 39.7392, -104.9903),
    "miami": ("Miami, Miami-Dade County, Florida, United States", "US", 25.7617, -80.1918),
    "atlanta": ("Atlanta, Fulton County, Georgia, United States", "US", 33.7490, -84.3880),
    "columbus": ("Columbus, Franklin County, Ohio, United States", "US", 39.9612, -82.9988),
    "london": ("London, Greater London, United Kingdom", "GB", 51.5074, -0.1278),
    "toronto": ("Toronto, Ontario, Canada", "CA", 43.6532, -79.3832),
    "vancouver": ("Vancouver, British Columbia, Canada", "CA", 49.2827, -123.1207),
    "tokyo": ("Tokyo, Japan", "JP", 35.6762, 139.6503),
    "berlin": ("Berlin, Germany", "DE", 52.5200, 13.4050),
    "paris": ("Paris, France", "FR", 48.8566, 2.3522),
    "sydney": ("Sydney, New South Wales, Australia", "AU", -33.8688, 151.2093),
    "zurich": ("Zurich, Switzerland", "CH", 47.3769, 8.5417),
    "singapore": ("Singapore", "SG", 1.3521, 103.8198),
    "dubai": ("Dubai, United Arab Emirates", "AE", 25.2048, 55.2708),
    "mumbai": ("Mumbai, Maharashtra, India", "IN", 19.0760, 72.8777),
    "lagos": ("Lagos, Nigeria", "NG", 6.5244, 3.3792),
    "abuja": ("Abuja, Federal Capital Territory, Nigeria", "NG", 9.0765, 7.3986),
    "port harcourt": ("Port Harcourt, Rivers State, Nigeria", "NG", 4.8156, 7.0498),
    "accra": ("Accra, Greater Accra, Ghana", "GH", 5.6037, -0.1870),
    "nairobi": ("Nairobi, Kenya", "KE", -1.2921, 36.8219),
    "johannesburg": ("Johannesburg, Gauteng, South Africa", "ZA", -26.2041, 28.0473),
    "cape town": ("Cape Town, Western Cape, South Africa", "ZA", -33.9249, 18.4241),
    "kigali": ("Kigali, Rwanda", "RW", -1.9441, 30.0619),
    "kingston": ("Kingston, Jamaica", "JM", 17.9712, -76.7928),
    "manila": ("Manila, Metro Manila, Philippines", "PH", 14.5995, 120.9842),
    "sao paulo": ("Sao Paulo, Brazil", "BR", -23.5505, -46.6333),
    "mexico city": ("Mexico City, Mexico", "MX", 19.4326, -99.1332),
}


# US Metro overrides: (material_bps, labor_bps)
_US_METRO_MULTIPLIERS: dict[str, tuple[int, int]] = {
    "san francisco": (14600, 16500),
    "san jose": (14400, 16000),
    "oakland": (14000, 15600),
    "new york": (14800, 16800),
    "manhattan": (15400, 17400),
    "brooklyn": (14600, 16600),
    "seattle": (12400, 13600),
    "los angeles": (13200, 14500),
    "san diego": (12600, 13600),
    "boston": (12800, 14200),
    "austin": (9800, 9500),
    "dallas": (9600, 9400),
    "houston": (9500, 9300),
    "chicago": (11400, 12400),
    "denver": (10800, 10800),
    "miami": (11000, 10400),
    "atlanta": (9600, 9300),
    "phoenix": (9900, 9600),
    "washington": (11800, 12600),
    "prince george": (11400, 12000),
    "lanham": (11400, 12000),
    "glenarden": (11400, 12000),
    "bowie": (11400, 12000),
    "college park": (11400, 12000),
    "silver spring": (11600, 12300),
    "bethesda": (11800, 12600),
    "rockville": (11600, 12300),
    "montgomery county": (11600, 12300),
    "baltimore": (11000, 11600),
    "annapolis": (11200, 11800),
    "philadelphia": (10900, 11700),
    "portland": (11100, 11400),
    "minneapolis": (10500, 11100),
    "nashville": (9700, 9400),
    "charlotte": (9500, 9100),
    "honolulu": (13600, 13200),
    "anchorage": (12700, 12400),
}


# All 50 US States + DC: (material_bps, labor_bps)
_US_STATE_MULTIPLIERS: dict[str, tuple[int, int]] = {
    "alabama": (8900, 8400), "al": (8900, 8400),
    "alaska": (12600, 12200), "ak": (12600, 12200),
    "arizona": (9900, 9500), "az": (9900, 9500),
    "arkansas": (8800, 8200), "ar": (8800, 8200),
    "california": (11900, 12600), "ca": (11900, 12600),
    "colorado": (10500, 10400), "co": (10500, 10400),
    "connecticut": (11300, 12000), "ct": (11300, 12000),
    "delaware": (10200, 10500), "de": (10200, 10500),
    "district of columbia": (11500, 12000), "dc": (11500, 12000),
    "florida": (10100, 9400), "fl": (10100, 9400),
    "georgia": (9500, 9100), "ga": (9500, 9100),
    "hawaii": (13500, 13100), "hi": (13500, 13100),
    "idaho": (9700, 9300), "id": (9700, 9300),
    "illinois": (10600, 11400), "il": (10600, 11400),
    "indiana": (9300, 9200), "in": (9300, 9200),
    "iowa": (9200, 9100), "ia": (9200, 9100),
    "kansas": (9100, 8900), "ks": (9100, 8900),
    "kentucky": (9000, 8800), "ky": (9000, 8800),
    "louisiana": (9200, 8700), "la": (9200, 8700),
    "maine": (10300, 10100), "me": (10300, 10100),
    "maryland": (11000, 11600), "md": (11000, 11600),
    "massachusetts": (11800, 12600), "ma": (11800, 12600),
    "michigan": (9700, 10100), "mi": (9700, 10100),
    "minnesota": (10400, 11000), "mn": (10400, 11000),
    "mississippi": (8700, 8100), "ms": (8700, 8100),
    "missouri": (9400, 9600), "mo": (9400, 9600),
    "montana": (9900, 9600), "mt": (9900, 9600),
    "nebraska": (9200, 9000), "ne": (9200, 9000),
    "nevada": (10400, 10700), "nv": (10400, 10700),
    "new hampshire": (10500, 10600), "nh": (10500, 10600),
    "new jersey": (11600, 12500), "nj": (11600, 12500),
    "new mexico": (9400, 8900), "nm": (9400, 8900),
    "new york": (12100, 13100), "ny": (12100, 13100),
    "north carolina": (9400, 8900), "nc": (9400, 8900),
    "north dakota": (9500, 9400), "nd": (9500, 9400),
    "ohio": (9300, 9100), "oh": (9300, 9100),
    "oklahoma": (9000, 8600), "ok": (9000, 8600),
    "oregon": (11000, 11300), "or": (11000, 11300),
    "pennsylvania": (10300, 10900), "pa": (10300, 10900),
    "rhode island": (11100, 11600), "ri": (11100, 11600),
    "south carolina": (9200, 8600), "sc": (9200, 8600),
    "south dakota": (9100, 8800), "sd": (9100, 8800),
    "tennessee": (9300, 8800), "tn": (9300, 8800),
    "texas": (9600, 9300), "tx": (9600, 9300),
    "utah": (9900, 9700), "ut": (9900, 9700),
    "vermont": (10400, 10200), "vt": (10400, 10200),
    "virginia": (10100, 10000), "va": (10100, 10000),
    "washington": (11300, 11900), "wa": (11300, 11900),
    "west virginia": (9100, 8900), "wv": (9100, 8900),
    "wisconsin": (9800, 10200), "wi": (9800, 10200),
    "wyoming": (9600, 9300), "wy": (9600, 9300),
}


# International Country Multipliers: (material_bps, labor_bps, currency_code)
_INTL_COUNTRY_TABLE: dict[str, tuple[int, int, str]] = {
    "US": (10000, 10000, "USD"),
    "GB": (12800, 13600, "GBP"),
    "CA": (11400, 11800, "CAD"),
    "DE": (13400, 14200, "EUR"),
    "FR": (12400, 13000, "EUR"),
    "NL": (12400, 13000, "EUR"),
    "IE": (12400, 12800, "EUR"),
    "ES": (10400, 9800, "EUR"),
    "IT": (10800, 10500, "EUR"),
    "PT": (9900, 8900, "EUR"),
    "AT": (11800, 12400, "EUR"),
    "BE": (11800, 12400, "EUR"),
    "FI": (12100, 12800, "EUR"),
    "CH": (16500, 18200, "CHF"),
    "NO": (13200, 14200, "NOK"),
    "SE": (12100, 12900, "SEK"),
    "DK": (12500, 13400, "DKK"),
    "PL": (9200, 7600, "PLN"),
    "JP": (11600, 11800, "JPY"),
    "AU": (11600, 12200, "AUD"),
    "NZ": (11500, 11400, "NZD"),
    "SG": (12400, 12600, "SGD"),
    "KR": (10600, 9900, "KRW"),
    "CN": (7800, 5200, "CNY"),
    "IN": (4600, 2200, "INR"),
    "NG": (6400, 3000, "NGN"),
    "GH": (6000, 2800, "GHS"),
    "ZA": (6400, 3800, "ZAR"),
    "KE": (5400, 2600, "KES"),
    "TZ": (7300, 3100, "TZS"),
    "UG": (7300, 3000, "UGX"),
    "RW": (7500, 3200, "RWF"),
    "MA": (7900, 4100, "MAD"),
    "SN": (7500, 3200, "XOF"),
    "CI": (7600, 3300, "XOF"),
    "CM": (7400, 3100, "XAF"),
    "JM": (9100, 5400, "JMD"),
    "TT": (9300, 5800, "TTD"),
    "PK": (6400, 2700, "PKR"),
    "BD": (6600, 2800, "BDT"),
    "EG": (7200, 3100, "EGP"),
    "AE": (10900, 7800, "AED"),
    "SA": (10500, 7400, "SAR"),
    "BR": (8200, 4800, "BRL"),
    "MX": (7900, 4500, "MXN"),
    "AR": (7800, 4300, "ARS"),
    "CL": (8900, 6100, "CLP"),
    "CO": (7700, 4200, "COP"),
    "VN": (7100, 3500, "VND"),
    "TH": (7800, 4600, "THB"),
    "ID": (7400, 3800, "IDR"),
    "MY": (8200, 5200, "MYR"),
    "PH": (7600, 3900, "PHP"),
    "TR": (8100, 5100, "TRY"),
    "IL": (11900, 11500, "ILS"),
}

_INTL_CITY_OVERRIDES: dict[str, tuple[int, int]] = {
    "london": (12200, 12600),
    "manchester": (11100, 11200),
    "toronto": (11400, 11600),
    "vancouver": (11900, 12000),
    "montreal": (10900, 11000),
    "berlin": (11600, 12400),
    "munich": (12500, 13400),
    "paris": (12100, 12800),
    "tokyo": (11800, 11200),
    "osaka": (11200, 10600),
    "sydney": (12400, 12900),
    "melbourne": (12000, 12400),
    "zurich": (14200, 15800),
    "geneva": (14400, 16000),
}

_STATIC_FX_RATES: dict[str, float] = {
    "USD": 1.0,
    "EUR": 0.92,
    "GBP": 0.79,
    "CAD": 1.38,
    "JPY": 152.0,
    "AUD": 1.53,
    "NZD": 1.67,
    "CHF": 0.88,
    "SEK": 10.65,
    "NOK": 10.90,
    "DKK": 6.86,
    "PLN": 4.02,
    "SGD": 1.34,
    "KRW": 1380.0,
    "CNY": 7.22,
    "INR": 84.4,
    "NGN": 1620.0,
    "GHS": 15.8,
    "ZAR": 18.1,
    "KES": 129.0,
    "TZS": 2650.0,
    "UGX": 3700.0,
    "RWF": 1370.0,
    "MAD": 9.95,
    "XOF": 605.0,
    "XAF": 605.0,
    "JMD": 158.0,
    "TTD": 6.78,
    "PKR": 278.0,
    "BDT": 119.5,
    "EGP": 49.5,
    "AED": 3.6725,
    "SAR": 3.75,
    "BRL": 5.75,
    "MXN": 20.1,
    "ARS": 995.0,
    "CLP": 950.0,
    "COP": 4350.0,
    "VND": 25300.0,
    "THB": 34.2,
    "IDR": 15750.0,
    "MYR": 4.42,
    "PHP": 58.2,
    "TRY": 34.3,
    "ILS": 3.72,
}


def _resolve_multipliers(query: str, display_name: str, country_code: str) -> tuple[int, int, str]:
    cc = (country_code or "US").upper()
    combined = f"{query} {display_name}".lower()

    if cc == "US":
        for metro, mults in _US_METRO_MULTIPLIERS.items():
            if metro in combined:
                return mults[0], mults[1], "USD"
        tokens = [t.strip(" ,.") for t in combined.replace(",", " ").split()]
        # Check full state names first, then 2-letter abbreviations as whole tokens
        for state_key, mults in _US_STATE_MULTIPLIERS.items():
            if len(state_key) > 2 and state_key in combined:
                return mults[0], mults[1], "USD"
        for tok in tokens:
            if len(tok) == 2 and tok in _US_STATE_MULTIPLIERS:
                m_bps, l_bps = _US_STATE_MULTIPLIERS[tok]
                return m_bps, l_bps, "USD"
        return 10000, 10000, "USD"

    for city, mults in _INTL_CITY_OVERRIDES.items():
        if city in combined:
            currency = _INTL_COUNTRY_TABLE.get(cc, (10000, 10000, "USD"))[2]
            return mults[0], mults[1], currency

    if cc in _INTL_COUNTRY_TABLE:
        m_bps, l_bps, currency = _INTL_COUNTRY_TABLE[cc]
        return m_bps, l_bps, currency

    # Deterministic fallback tier for unlisted international country codes
    tier_offset = (sum(ord(ch) for ch in cc) % 5) * 200
    return 9000 + tier_offset, 7500 + tier_offset, "USD"


_CURRENCY_META: dict[str, tuple[str, str]] = {
    "USD": ("US Dollar", "$"),
    "NGN": ("Nigerian Naira", "₦"),
    "GBP": ("British Pound", "£"),
    "EUR": ("Euro", "€"),
    "CAD": ("Canadian Dollar", "CA$"),
    "AUD": ("Australian Dollar", "A$"),
    "GHS": ("Ghanaian Cedi", "₵"),
    "KES": ("Kenyan Shilling", "KSh"),
    "ZAR": ("South African Rand", "R"),
    "INR": ("Indian Rupee", "₹"),
    "AED": ("UAE Dirham", "AED"),
    "SAR": ("Saudi Riyal", "SAR"),
    "JPY": ("Japanese Yen", "¥"),
    "CNY": ("Chinese Yuan", "¥"),
    "MXN": ("Mexican Peso", "MX$"),
    "BRL": ("Brazilian Real", "R$"),
    "CHF": ("Swiss Franc", "CHF"),
    "SGD": ("Singapore Dollar", "S$"),
    "NZD": ("New Zealand Dollar", "NZ$"),
    "JMD": ("Jamaican Dollar", "J$"),
    "EGP": ("Egyptian Pound", "E£"),
    "XOF": ("West African CFA Franc", "CFA"),
    "PHP": ("Philippine Peso", "₱"),
    "PKR": ("Pakistani Rupee", "Rs"),
    "KRW": ("South Korean Won", "₩"),
    "TRY": ("Turkish Lira", "₺"),
    "PLN": ("Polish Zloty", "zł"),
    "SEK": ("Swedish Krona", "kr"),
    "NOK": ("Norwegian Krone", "kr"),
    "DKK": ("Danish Krone", "kr"),
    "TZS": ("Tanzanian Shilling", "TSh"),
    "UGX": ("Ugandan Shilling", "USh"),
    "MAD": ("Moroccan Dirham", "MAD"),
    "ILS": ("Israeli Shekel", "₪"),
}


def list_supported_currencies() -> list[CurrencyInfo]:
    out: list[CurrencyInfo] = []
    for code, (name, symbol) in _CURRENCY_META.items():
        out.append(
            CurrencyInfo(
                code=code,
                name=name,
                symbol=symbol,
                approx_rate_from_usd=_STATIC_FX_RATES.get(code, 1.0),
            )
        )
    return out


async def _get_fx_rate(
    currency_code: str,
    client: Optional[httpx.AsyncClient] = None,
    allow_live_network: bool = True,
    settings: Optional[Settings] = None,
) -> tuple[float, str]:
    global _FX_CACHE
    code = currency_code.upper()
    if code == "USD":
        return 1.0, "usd_base"

    if not allow_live_network:
        return _STATIC_FX_RATES.get(code, 1.0), "static_fx_fallback"

    cfg = settings or get_settings()
    ex_key = cfg.exchangerate_api_key.strip()

    now = time.monotonic()
    if not ex_key and _FX_CACHE is not None and (now - _FX_CACHE[0]) < _FX_TTL_SECONDS:
        rates = _FX_CACHE[1]
        if code in rates:
            return round(float(rates[code]), 4), "live_fx"

    owns_client = client is None
    http = client or httpx.AsyncClient(timeout=5.0)
    try:
        # 0. Try optional free ExchangeRate-API key (1,500 req/mo, Bearer auth header) when configured
        if ex_key:
            try:
                resp = await http.get(
                    "https://v6.exchangerate-api.com/v6/latest/USD",
                    headers={"Authorization": f"Bearer {ex_key}"},
                )
                if resp.status_code == 200:
                    payload = resp.json()
                    rates = payload.get("conversion_rates") or payload.get("rates") or {}
                    if isinstance(rates, dict) and rates:
                        parsed = {str(k).upper(): float(v) for k, v in rates.items() if isinstance(v, (int, float))}
                        _FX_CACHE = (now, parsed)
                        if code in parsed:
                            return round(parsed[code], 4), "exchangerate_api_live"
            except Exception:
                pass

        # 1. Try keyless open.er-api.com (covers 160+ world currencies including NGN, GHS, KES, AED, ZAR)
        try:
            resp = await http.get("https://open.er-api.com/v6/latest/USD")
            if resp.status_code == 200:
                payload = resp.json()
                rates = payload.get("rates") or {}
                if isinstance(rates, dict) and rates:
                    parsed = {str(k).upper(): float(v) for k, v in rates.items() if isinstance(v, (int, float))}
                    _FX_CACHE = (now, parsed)
                    if code in parsed:
                        return round(parsed[code], 4), "open_er_api_live"
        except Exception:
            pass

        # 2. Fallback to ECB Frankfurter for major currencies
        resp = await http.get("https://api.frankfurter.app/latest", params={"from": "USD"})
        if resp.status_code == 200:
            payload = resp.json()
            rates = payload.get("rates") or {}
            if isinstance(rates, dict) and rates:
                parsed = {str(k).upper(): float(v) for k, v in rates.items() if isinstance(v, (int, float))}
                _FX_CACHE = (now, parsed)
                if code in parsed:
                    return round(parsed[code], 4), "frankfurter_live"
    except Exception:
        pass
    finally:
        if owns_client:
            await http.aclose()

    return _STATIC_FX_RATES.get(code, 1.0), "static_fx_fallback"


async def _query_geoapify(query: str, api_key: str, client: httpx.AsyncClient) -> Optional[dict[str, Any]]:
    """Free Geoapify Geocoding API (3,000 req/day) when GEOAPIFY_API_KEY is configured."""
    if not api_key:
        return None
    resp = await client.get(
        "https://api.geoapify.com/v1/geocode/search",
        params={"text": query, "limit": 1, "format": "json", "apiKey": api_key},
    )
    if resp.status_code != 200:
        return None
    results = resp.json().get("results") or []
    if not isinstance(results, list) or not results:
        return None
    top = results[0]
    cc = str(top.get("country_code") or "us").upper()
    return {
        "display_name": str(top.get("formatted") or query),
        "country_code": cc,
        "latitude": float(top["lat"]),
        "longitude": float(top["lon"]),
        "geocode_source": "geoapify",
    }


async def _query_opencage(query: str, api_key: str, client: httpx.AsyncClient) -> Optional[dict[str, Any]]:
    """Free OpenCage Geocoding API (2,500 req/day) when OPENCAGE_API_KEY is configured."""
    if not api_key:
        return None
    resp = await client.get(
        "https://api.opencagedata.com/geocode/v1/json",
        params={"q": query, "limit": 1, "no_annotations": 1, "key": api_key},
    )
    if resp.status_code != 200:
        return None
    results = resp.json().get("results") or []
    if not isinstance(results, list) or not results:
        return None
    top = results[0]
    geom = top.get("geometry") or {}
    comp = top.get("components") or {}
    cc = str(comp.get("country_code") or "us").upper()
    return {
        "display_name": str(top.get("formatted") or query),
        "country_code": cc,
        "latitude": float(geom["lat"]),
        "longitude": float(geom["lng"]),
        "geocode_source": "opencage",
    }


async def _query_nominatim(query: str, user_agent: str, client: httpx.AsyncClient) -> Optional[dict[str, Any]]:
    global _LAST_NOMINATIM_TS
    async with _NOMINATIM_LOCK:
        elapsed = time.monotonic() - _LAST_NOMINATIM_TS
        if elapsed < 1.0:
            await asyncio.sleep(1.0 - elapsed)
        _LAST_NOMINATIM_TS = time.monotonic()
        resp = await client.get(
            "https://nominatim.openstreetmap.org/search",
            params={"q": query, "format": "jsonv2", "limit": 1, "addressdetails": 1},
            headers={"User-Agent": user_agent},
        )
    if resp.status_code != 200:
        return None
    items = resp.json()
    if not isinstance(items, list) or not items:
        return None
    top = items[0]
    addr = top.get("address") or {}
    cc = str(addr.get("country_code") or "us").upper()
    return {
        "display_name": str(top.get("display_name") or query),
        "country_code": cc,
        "latitude": float(top["lat"]),
        "longitude": float(top["lon"]),
        "geocode_source": "nominatim",
    }


async def _query_photon(query: str, client: httpx.AsyncClient) -> Optional[dict[str, Any]]:
    resp = await client.get("https://photon.komoot.io/api/", params={"q": query, "limit": 1})
    if resp.status_code != 200:
        return None
    data = resp.json()
    features = data.get("features") or []
    if not features:
        return None
    feat = features[0]
    props = feat.get("properties") or {}
    coords = (feat.get("geometry") or {}).get("coordinates") or [0.0, 0.0]
    parts = [props.get("name"), props.get("city"), props.get("state"), props.get("country")]
    display = ", ".join([str(p) for p in parts if p]) or query
    cc = str(props.get("countrycode") or "US").upper()
    return {
        "display_name": display,
        "country_code": cc,
        "latitude": float(coords[1]),
        "longitude": float(coords[0]),
        "geocode_source": "photon",
    }


async def _query_open_meteo(query: str, client: httpx.AsyncClient) -> Optional[dict[str, Any]]:
    # Open-Meteo works best with the city/first token
    first_token = query.split(",")[0].strip()
    resp = await client.get(
        "https://geocoding-api.open-meteo.com/v1/search",
        params={"name": first_token, "count": 1, "language": "en", "format": "json"},
    )
    if resp.status_code != 200:
        return None
    data = resp.json()
    results = data.get("results") or []
    if not results:
        return None
    top = results[0]
    parts = [top.get("name"), top.get("admin1"), top.get("country")]
    display = ", ".join([str(p) for p in parts if p]) or query
    cc = str(top.get("country_code") or "US").upper()
    return {
        "display_name": display,
        "country_code": cc,
        "latitude": float(top["latitude"]),
        "longitude": float(top["longitude"]),
        "geocode_source": "open_meteo",
    }


def _query_gazetteer(query: str) -> dict[str, Any]:
    lower = query.lower()
    for key, (display, cc, lat, lon) in _GAZETTEER.items():
        if key in lower:
            return {
                "display_name": display,
                "country_code": cc,
                "latitude": lat,
                "longitude": lon,
                "geocode_source": "built_in_gazetteer",
            }
    # Check if query ends with a country hint
    cc = "US"
    if any(tok in lower for tok in ("uk", "united kingdom", "england", "scotland")):
        cc = "GB"
    elif any(tok in lower for tok in ("canada", "ontario", "british columbia")):
        cc = "CA"
    elif "japan" in lower:
        cc = "JP"
    elif "germany" in lower:
        cc = "DE"
    elif "australia" in lower:
        cc = "AU"
    elif "nigeria" in lower:
        cc = "NG"
    elif "ghana" in lower:
        cc = "GH"
    elif "kenya" in lower:
        cc = "KE"
    elif "south africa" in lower:
        cc = "ZA"
    elif "india" in lower:
        cc = "IN"
    elif "jamaica" in lower:
        cc = "JM"
    return {
        "display_name": query.strip() or "United States Baseline",
        "country_code": cc,
        "latitude": 39.8283,
        "longitude": -98.5795,
        "geocode_source": "built_in_gazetteer",
    }


async def geocode_location(
    location: str,
    *,
    display_currency: str = "AUTO",
    settings: Optional[Settings] = None,
    client: Optional[httpx.AsyncClient] = None,
    allow_live_network: bool = True,
) -> LocationResponse:
    cfg = settings or get_settings()
    cleaned = (location or "").strip() or "Austin, TX, USA"
    cache_key = cleaned.lower()

    geo_data = _GEOCODE_CACHE.get(cache_key)
    if geo_data is None and allow_live_network:
        try:
            from app.persistence import get_store

            db_geo = get_store(cfg).get_geocode(cache_key)
            if db_geo is not None:
                geo_data = db_geo
                _GEOCODE_CACHE[cache_key] = db_geo
        except Exception:
            pass

    if geo_data is None:
        if allow_live_network:
            owns_client = client is None
            http = client or httpx.AsyncClient(timeout=6.0)
            try:
                providers = []
                if cfg.geoapify_api_key.strip():
                    providers.append(lambda: _query_geoapify(cleaned, cfg.geoapify_api_key.strip(), http))
                if cfg.opencage_api_key.strip():
                    providers.append(lambda: _query_opencage(cleaned, cfg.opencage_api_key.strip(), http))
                providers.extend(
                    [
                        lambda: _query_nominatim(cleaned, cfg.nominatim_user_agent, http),
                        lambda: _query_photon(cleaned, http),
                        lambda: _query_open_meteo(cleaned, http),
                    ]
                )
                for fn in providers:
                    try:
                        geo_data = await fn()
                        if geo_data is not None:
                            break
                    except Exception:
                        continue
            finally:
                if owns_client:
                    await http.aclose()

        if geo_data is None:
            geo_data = _query_gazetteer(cleaned)

        _GEOCODE_CACHE[cache_key] = geo_data
        if geo_data.get("geocode_source") != "built_in_gazetteer":
            try:
                from app.persistence import get_store

                get_store(cfg).save_geocode(cache_key, geo_data)
            except Exception:
                pass

    mat_bps, lab_bps, native_currency_code = _resolve_multipliers(
        cleaned,
        str(geo_data["display_name"]),
        str(geo_data["country_code"]),
    )
    requested_ccy = (display_currency or "AUTO").strip().upper()
    if requested_ccy and requested_ccy != "AUTO" and requested_ccy in _STATIC_FX_RATES:
        effective_currency = requested_ccy
    else:
        effective_currency = native_currency_code

    fx_rate, fx_source = await _get_fx_rate(
        effective_currency,
        client=client if allow_live_network else None,
        allow_live_network=allow_live_network,
        settings=cfg,
    )

    return LocationResponse(
        query=cleaned,
        display_name=str(geo_data["display_name"]),
        country_code=str(geo_data["country_code"]),
        latitude=float(geo_data["latitude"]),
        longitude=float(geo_data["longitude"]),
        geocode_source=str(geo_data["geocode_source"]),
        material_multiplier=round(mat_bps / 10000.0, 4),
        material_multiplier_bps=mat_bps,
        labor_multiplier=round(lab_bps / 10000.0, 4),
        labor_multiplier_bps=lab_bps,
        currency_code=effective_currency,
        native_currency_code=native_currency_code,
        fx_rate_from_usd=fx_rate,
        fx_source=fx_source,
    )
