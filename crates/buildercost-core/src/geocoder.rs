//! Regional geocoding waterfall (`Geoapify -> OpenCage -> Nominatim (1 req/s) -> Photon -> Open-Meteo -> built-in gazetteer`),
//! SQLite `geocode_cache` (30-day TTL), 50+ US states + 22+ US metros + 56 countries + 14 intl city overrides,
//! 34 supported currencies, and live FX waterfall (`ExchangeRate-API -> open.er-api -> Frankfurter -> static fallback`).
//! Mirrors `backend/app/geocoder.py` line-by-line.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Settings, get_settings};
use crate::estimator::round_dp;
use crate::persistence::{GEOCODE_TTL_SECONDS, get_store};
use crate::schemas::{CurrencyInfo, LocationResponse};

const FX_TTL_SECONDS: f64 = 3600.0;
const GEOCODE_MEM_CACHE_MAX_ENTRIES: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GeoResult {
    display_name: String,
    country_code: String,
    latitude: f64,
    longitude: f64,
    geocode_source: String,
}

type FxCacheState = Option<(Instant, HashMap<String, f64>)>;
type GeocodeCacheMap = HashMap<String, (Instant, GeoResult)>;

static NOMINATIM_NEXT_SLOT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
static GEOCODE_CACHE: OnceLock<Mutex<GeocodeCacheMap>> = OnceLock::new();
static FX_CACHE: OnceLock<Mutex<FxCacheState>> = OnceLock::new();

fn geocode_mem_cache() -> &'static Mutex<GeocodeCacheMap> {
    GEOCODE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn insert_geocode_mem_cache(key: String, geo: GeoResult) {
    if let Ok(mut guard) = geocode_mem_cache().lock() {
        let now = Instant::now();
        guard.retain(|_, (ts, _)| now.saturating_duration_since(*ts).as_secs_f64() < GEOCODE_TTL_SECONDS);
        while !guard.contains_key(&key) && guard.len() >= GEOCODE_MEM_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, (ts, _))| *ts)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            } else {
                break;
            }
        }
        guard.insert(key, (now, geo));
    }
}

fn fx_mem_cache() -> &'static Mutex<FxCacheState> {
    FX_CACHE.get_or_init(|| Mutex::new(None))
}

/// Built-in gazetteer fallback: (key, display_name, country_code, lat, lon)
const GAZETTEER: &[(&str, &str, &str, f64, f64)] = &[
    ("austin", "Austin, Travis County, Texas, United States", "US", 30.2672, -97.7431),
    ("san francisco", "San Francisco, California, United States", "US", 37.7749, -122.4194),
    ("new york", "New York, New York, United States", "US", 40.7128, -74.0060),
    ("nyc", "New York, New York, United States", "US", 40.7128, -74.0060),
    ("seattle", "Seattle, King County, Washington, United States", "US", 47.6062, -122.3321),
    ("chicago", "Chicago, Cook County, Illinois, United States", "US", 41.8781, -87.6298),
    ("los angeles", "Los Angeles, California, United States", "US", 34.0522, -118.2437),
    ("boston", "Boston, Suffolk County, Massachusetts, United States", "US", 42.3601, -71.0589),
    ("denver", "Denver, Colorado, United States", "US", 39.7392, -104.9903),
    ("miami", "Miami, Miami-Dade County, Florida, United States", "US", 25.7617, -80.1918),
    ("atlanta", "Atlanta, Fulton County, Georgia, United States", "US", 33.7490, -84.3880),
    ("columbus", "Columbus, Franklin County, Ohio, United States", "US", 39.9612, -82.9988),
    ("london", "London, Greater London, United Kingdom", "GB", 51.5074, -0.1278),
    ("toronto", "Toronto, Ontario, Canada", "CA", 43.6532, -79.3832),
    ("vancouver", "Vancouver, British Columbia, Canada", "CA", 49.2827, -123.1207),
    ("tokyo", "Tokyo, Japan", "JP", 35.6762, 139.6503),
    ("berlin", "Berlin, Germany", "DE", 52.5200, 13.4050),
    ("paris", "Paris, France", "FR", 48.8566, 2.3522),
    ("sydney", "Sydney, New South Wales, Australia", "AU", -33.8688, 151.2093),
    ("zurich", "Zurich, Switzerland", "CH", 47.3769, 8.5417),
    ("singapore", "Singapore", "SG", 1.3521, 103.8198),
    ("dubai", "Dubai, United Arab Emirates", "AE", 25.2048, 55.2708),
    ("mumbai", "Mumbai, Maharashtra, India", "IN", 19.0760, 72.8777),
    ("lagos", "Lagos, Nigeria", "NG", 6.5244, 3.3792),
    ("abuja", "Abuja, Federal Capital Territory, Nigeria", "NG", 9.0765, 7.3986),
    ("port harcourt", "Port Harcourt, Rivers State, Nigeria", "NG", 4.8156, 7.0498),
    ("accra", "Accra, Greater Accra, Ghana", "GH", 5.6037, -0.1870),
    ("nairobi", "Nairobi, Kenya", "KE", -1.2921, 36.8219),
    ("johannesburg", "Johannesburg, Gauteng, South Africa", "ZA", -26.2041, 28.0473),
    ("cape town", "Cape Town, Western Cape, South Africa", "ZA", -33.9249, 18.4241),
    ("kigali", "Kigali, Rwanda", "RW", -1.9441, 30.0619),
    ("kingston", "Kingston, Jamaica", "JM", 17.9712, -76.7928),
    ("manila", "Manila, Metro Manila, Philippines", "PH", 14.5995, 120.9842),
    ("sao paulo", "Sao Paulo, Brazil", "BR", -23.5505, -46.6333),
    ("mexico city", "Mexico City, Mexico", "MX", 19.4326, -99.1332),
];

/// US Metro overrides: (metro, material_bps, labor_bps)
const US_METRO_MULTIPLIERS: &[(&str, i64, i64)] = &[
    ("san francisco", 14600, 16500),
    ("san jose", 14400, 16000),
    ("oakland", 14000, 15600),
    ("new york", 14800, 16800),
    ("manhattan", 15400, 17400),
    ("brooklyn", 14600, 16600),
    ("seattle", 12400, 13600),
    ("los angeles", 13200, 14500),
    ("san diego", 12600, 13600),
    ("boston", 12800, 14200),
    ("austin", 9800, 9500),
    ("dallas", 9600, 9400),
    ("houston", 9500, 9300),
    ("chicago", 11400, 12400),
    ("denver", 10800, 10800),
    ("miami", 11000, 10400),
    ("atlanta", 9600, 9300),
    ("phoenix", 9900, 9600),
    ("washington", 11800, 12600),
    ("prince george", 11400, 12000),
    ("lanham", 11400, 12000),
    ("glenarden", 11400, 12000),
    ("bowie", 11400, 12000),
    ("college park", 11400, 12000),
    ("silver spring", 11600, 12300),
    ("bethesda", 11800, 12600),
    ("rockville", 11600, 12300),
    ("montgomery county", 11600, 12300),
    ("baltimore", 11000, 11600),
    ("annapolis", 11200, 11800),
    ("philadelphia", 10900, 11700),
    ("portland", 11100, 11400),
    ("minneapolis", 10500, 11100),
    ("nashville", 9700, 9400),
    ("charlotte", 9500, 9100),
    ("honolulu", 13600, 13200),
    ("anchorage", 12700, 12400),
];

/// All 50 US States + DC: (state_or_abbr, material_bps, labor_bps)
const US_STATE_MULTIPLIERS: &[(&str, i64, i64)] = &[
    ("alabama", 8900, 8400), ("al", 8900, 8400),
    ("alaska", 12600, 12200), ("ak", 12600, 12200),
    ("arizona", 9900, 9500), ("az", 9900, 9500),
    ("arkansas", 8800, 8200), ("ar", 8800, 8200),
    ("california", 11900, 12600), ("ca", 11900, 12600),
    ("colorado", 10500, 10400), ("co", 10500, 10400),
    ("connecticut", 11300, 12000), ("ct", 11300, 12000),
    ("delaware", 10200, 10500), ("de", 10200, 10500),
    ("district of columbia", 11500, 12000), ("dc", 11500, 12000),
    ("florida", 10100, 9400), ("fl", 10100, 9400),
    ("georgia", 9500, 9100), ("ga", 9500, 9100),
    ("hawaii", 13500, 13100), ("hi", 13500, 13100),
    ("idaho", 9700, 9300), ("id", 9700, 9300),
    ("illinois", 10600, 11400), ("il", 10600, 11400),
    ("indiana", 9300, 9200), ("in", 9300, 9200),
    ("iowa", 9200, 9100), ("ia", 9200, 9100),
    ("kansas", 9100, 8900), ("ks", 9100, 8900),
    ("kentucky", 9000, 8800), ("ky", 9000, 8800),
    ("louisiana", 9200, 8700), ("la", 9200, 8700),
    ("maine", 10300, 10100), ("me", 10300, 10100),
    ("maryland", 11000, 11600), ("md", 11000, 11600),
    ("massachusetts", 11800, 12600), ("ma", 11800, 12600),
    ("michigan", 9700, 10100), ("mi", 9700, 10100),
    ("minnesota", 10400, 11000), ("mn", 10400, 11000),
    ("mississippi", 8700, 8100), ("ms", 8700, 8100),
    ("missouri", 9400, 9600), ("mo", 9400, 9600),
    ("montana", 9900, 9600), ("mt", 9900, 9600),
    ("nebraska", 9200, 9000), ("ne", 9200, 9000),
    ("nevada", 10400, 10700), ("nv", 10400, 10700),
    ("new hampshire", 10500, 10600), ("nh", 10500, 10600),
    ("new jersey", 11600, 12500), ("nj", 11600, 12500),
    ("new mexico", 9400, 8900), ("nm", 9400, 8900),
    ("new york", 12100, 13100), ("ny", 12100, 13100),
    ("north carolina", 9400, 8900), ("nc", 9400, 8900),
    ("north dakota", 9500, 9400), ("nd", 9500, 9400),
    ("ohio", 9300, 9100), ("oh", 9300, 9100),
    ("oklahoma", 9000, 8600), ("ok", 9000, 8600),
    ("oregon", 11000, 11300), ("or", 11000, 11300),
    ("pennsylvania", 10300, 10900), ("pa", 10300, 10900),
    ("rhode island", 11100, 11600), ("ri", 11100, 11600),
    ("south carolina", 9200, 8600), ("sc", 9200, 8600),
    ("south dakota", 9100, 8800), ("sd", 9100, 8800),
    ("tennessee", 9300, 8800), ("tn", 9300, 8800),
    ("texas", 9600, 9300), ("tx", 9600, 9300),
    ("utah", 9900, 9700), ("ut", 9900, 9700),
    ("vermont", 10400, 10200), ("vt", 10400, 10200),
    ("virginia", 10100, 10000), ("va", 10100, 10000),
    ("washington", 11300, 11900), ("wa", 11300, 11900),
    ("west virginia", 9100, 8900), ("wv", 9100, 8900),
    ("wisconsin", 9800, 10200), ("wi", 9800, 10200),
    ("wyoming", 9600, 9300), ("wy", 9600, 9300),
];

/// International Country Multipliers: (country_code, material_bps, labor_bps, currency_code)
const INTL_COUNTRY_TABLE: &[(&str, i64, i64, &str)] = &[
    ("US", 10000, 10000, "USD"),
    ("GB", 12800, 13600, "GBP"),
    ("CA", 11400, 11800, "CAD"),
    ("DE", 13400, 14200, "EUR"),
    ("FR", 12400, 13000, "EUR"),
    ("NL", 12400, 13000, "EUR"),
    ("IE", 12400, 12800, "EUR"),
    ("ES", 10400, 9800, "EUR"),
    ("IT", 10800, 10500, "EUR"),
    ("PT", 9900, 8900, "EUR"),
    ("AT", 11800, 12400, "EUR"),
    ("BE", 11800, 12400, "EUR"),
    ("FI", 12100, 12800, "EUR"),
    ("CH", 16500, 18200, "CHF"),
    ("NO", 13200, 14200, "NOK"),
    ("SE", 12100, 12900, "SEK"),
    ("DK", 12500, 13400, "DKK"),
    ("PL", 9200, 7600, "PLN"),
    ("JP", 11600, 11800, "JPY"),
    ("AU", 11600, 12200, "AUD"),
    ("NZ", 11500, 11400, "NZD"),
    ("SG", 12400, 12600, "SGD"),
    ("KR", 10600, 9900, "KRW"),
    ("CN", 7800, 5200, "CNY"),
    ("IN", 4600, 2200, "INR"),
    ("NG", 6400, 3000, "NGN"),
    ("GH", 6000, 2800, "GHS"),
    ("ZA", 6400, 3800, "ZAR"),
    ("KE", 5400, 2600, "KES"),
    ("TZ", 7300, 3100, "TZS"),
    ("UG", 7300, 3000, "UGX"),
    ("RW", 7500, 3200, "RWF"),
    ("MA", 7900, 4100, "MAD"),
    ("SN", 7500, 3200, "XOF"),
    ("CI", 7600, 3300, "XOF"),
    ("CM", 7400, 3100, "XAF"),
    ("JM", 9100, 5400, "JMD"),
    ("TT", 9300, 5800, "TTD"),
    ("PK", 6400, 2700, "PKR"),
    ("BD", 6600, 2800, "BDT"),
    ("EG", 7200, 3100, "EGP"),
    ("AE", 10900, 7800, "AED"),
    ("SA", 10500, 7400, "SAR"),
    ("BR", 8200, 4800, "BRL"),
    ("MX", 7900, 4500, "MXN"),
    ("AR", 7800, 4300, "ARS"),
    ("CL", 8900, 6100, "CLP"),
    ("CO", 7700, 4200, "COP"),
    ("VN", 7100, 3500, "VND"),
    ("TH", 7800, 4600, "THB"),
    ("ID", 7400, 3800, "IDR"),
    ("MY", 8200, 5200, "MYR"),
    ("PH", 7600, 3900, "PHP"),
    ("TR", 8100, 5100, "TRY"),
    ("IL", 11900, 11500, "ILS"),
];

const INTL_CITY_OVERRIDES: &[(&str, i64, i64)] = &[
    ("london", 12200, 12600),
    ("manchester", 11100, 11200),
    ("toronto", 11400, 11600),
    ("vancouver", 11900, 12000),
    ("montreal", 10900, 11000),
    ("berlin", 11600, 12400),
    ("munich", 12500, 13400),
    ("paris", 12100, 12800),
    ("tokyo", 11800, 11200),
    ("osaka", 11200, 10600),
    ("sydney", 12400, 12900),
    ("melbourne", 12000, 12400),
    ("zurich", 14200, 15800),
    ("geneva", 14400, 16000),
];

const STATIC_FX_RATES: &[(&str, f64)] = &[
    ("USD", 1.0), ("EUR", 0.92), ("GBP", 0.79), ("CAD", 1.38), ("JPY", 152.0),
    ("AUD", 1.53), ("NZD", 1.67), ("CHF", 0.88), ("SEK", 10.65), ("NOK", 10.90),
    ("DKK", 6.86), ("PLN", 4.02), ("SGD", 1.34), ("KRW", 1380.0), ("CNY", 7.22),
    ("INR", 84.4), ("NGN", 1620.0), ("GHS", 15.8), ("ZAR", 18.1), ("KES", 129.0),
    ("TZS", 2650.0), ("UGX", 3700.0), ("RWF", 1370.0), ("MAD", 9.95), ("XOF", 605.0),
    ("XAF", 605.0), ("JMD", 158.0), ("TTD", 6.78), ("PKR", 278.0), ("BDT", 119.5),
    ("EGP", 49.5), ("AED", 3.6725), ("SAR", 3.75), ("BRL", 5.75), ("MXN", 20.1),
    ("ARS", 995.0), ("CLP", 950.0), ("COP", 4350.0), ("VND", 25300.0), ("THB", 34.2),
    ("IDR", 15750.0), ("MYR", 4.42), ("PHP", 58.2), ("TRY", 34.3), ("ILS", 3.72),
];

const CURRENCY_META: &[(&str, &str, &str)] = &[
    ("USD", "US Dollar", "$"),
    ("NGN", "Nigerian Naira", "₦"),
    ("GBP", "British Pound", "£"),
    ("EUR", "Euro", "€"),
    ("CAD", "Canadian Dollar", "CA$"),
    ("AUD", "Australian Dollar", "A$"),
    ("GHS", "Ghanaian Cedi", "₵"),
    ("KES", "Kenyan Shilling", "KSh"),
    ("ZAR", "South African Rand", "R"),
    ("INR", "Indian Rupee", "₹"),
    ("AED", "UAE Dirham", "AED"),
    ("SAR", "Saudi Riyal", "SAR"),
    ("JPY", "Japanese Yen", "¥"),
    ("CNY", "Chinese Yuan", "¥"),
    ("MXN", "Mexican Peso", "MX$"),
    ("BRL", "Brazilian Real", "R$"),
    ("CHF", "Swiss Franc", "CHF"),
    ("SGD", "Singapore Dollar", "S$"),
    ("NZD", "New Zealand Dollar", "NZ$"),
    ("JMD", "Jamaican Dollar", "J$"),
    ("EGP", "Egyptian Pound", "E£"),
    ("XOF", "West African CFA Franc", "CFA"),
    ("PHP", "Philippine Peso", "₱"),
    ("PKR", "Pakistani Rupee", "Rs"),
    ("KRW", "South Korean Won", "₩"),
    ("TRY", "Turkish Lira", "₺"),
    ("PLN", "Polish Zloty", "zł"),
    ("SEK", "Swedish Krona", "kr"),
    ("NOK", "Norwegian Krone", "kr"),
    ("DKK", "Danish Krone", "kr"),
    ("TZS", "Tanzanian Shilling", "TSh"),
    ("UGX", "Ugandan Shilling", "USh"),
    ("MAD", "Moroccan Dirham", "MAD"),
    ("ILS", "Israeli Shekel", "₪"),
];

pub fn static_fx_rate(code: &str) -> Option<f64> {
    let up = code.to_uppercase();
    STATIC_FX_RATES
        .iter()
        .find(|(c, _)| *c == up)
        .map(|(_, r)| *r)
}

pub fn list_supported_currencies() -> Vec<CurrencyInfo> {
    CURRENCY_META
        .iter()
        .map(|(code, name, symbol)| CurrencyInfo {
            code: (*code).to_string(),
            name: (*name).to_string(),
            symbol: (*symbol).to_string(),
            approx_rate_from_usd: static_fx_rate(code).unwrap_or(1.0),
        })
        .collect()
}

pub fn resolve_multipliers(query: &str, display_name: &str, country_code: &str) -> (i64, i64, String) {
    let cc = if country_code.is_empty() {
        "US".to_string()
    } else {
        country_code.to_uppercase()
    };
    let combined = format!("{query} {display_name}").to_lowercase();

    if cc == "US" {
        for &(metro, m_bps, l_bps) in US_METRO_MULTIPLIERS {
            if combined.contains(metro) {
                return (m_bps, l_bps, "USD".to_string());
            }
        }
        for &(state_key, m_bps, l_bps) in US_STATE_MULTIPLIERS {
            if state_key.len() > 2 && combined.contains(state_key) {
                return (m_bps, l_bps, "USD".to_string());
            }
        }
        for raw_tok in combined.replace(',', " ").split_whitespace() {
            let tok = raw_tok.trim_matches(&[' ', ',', '.'][..]);
            if tok.len() == 2 {
                for &(state_key, m_bps, l_bps) in US_STATE_MULTIPLIERS {
                    if state_key == tok {
                        return (m_bps, l_bps, "USD".to_string());
                    }
                }
            }
        }
        return (10000, 10000, "USD".to_string());
    }

    let country_entry = INTL_COUNTRY_TABLE
        .iter()
        .find(|(c, _, _, _)| *c == cc)
        .copied();

    for &(city, m_bps, l_bps) in INTL_CITY_OVERRIDES {
        if combined.contains(city) {
            let currency = country_entry.map(|(_, _, _, cur)| cur).unwrap_or("USD");
            return (m_bps, l_bps, currency.to_string());
        }
    }

    if let Some((_, m_bps, l_bps, currency)) = country_entry {
        return (m_bps, l_bps, currency.to_string());
    }

    let sum_ord: i64 = cc.chars().map(|ch| ch as i64).sum();
    let tier_offset = (sum_ord % 5) * 200;
    (9000 + tier_offset, 7500 + tier_offset, "USD".to_string())
}

async fn get_fx_rate(
    currency_code: &str,
    client: Option<&Client>,
    allow_live_network: bool,
    settings: &Settings,
) -> (f64, String) {
    let code = currency_code.to_uppercase();
    if code == "USD" {
        return (1.0, "usd_base".to_string());
    }
    if !allow_live_network {
        return (
            static_fx_rate(&code).unwrap_or(1.0),
            "static_fx_fallback".to_string(),
        );
    }

    let ex_key = settings.exchangerate_api_key.trim();
    if ex_key.is_empty() {
        if let Ok(guard) = fx_mem_cache().lock() {
            if let Some((ts, ref rates)) = *guard {
                if ts.elapsed().as_secs_f64() < FX_TTL_SECONDS {
                    if let Some(&rate) = rates.get(&code) {
                        return (round_dp(rate, 4), "live_fx".to_string());
                    }
                }
            }
        }
    }

    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap_or_else(|_| Client::new());
            &owned_client
        }
    };

    let parse_rates = |obj: &serde_json::Map<String, Value>| -> HashMap<String, f64> {
        obj.iter()
            .filter_map(|(k, v)| v.as_f64().map(|r| (k.to_uppercase(), r)))
            .collect()
    };

    if !ex_key.is_empty() {
        if let Ok(resp) = http
            .get("https://v6.exchangerate-api.com/v6/latest/USD")
            .header("Authorization", format!("Bearer {ex_key}"))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(payload) = resp.json::<Value>().await {
                    if let Some(rates_obj) = payload
                        .get("conversion_rates")
                        .or_else(|| payload.get("rates"))
                        .and_then(|v| v.as_object())
                    {
                        let parsed = parse_rates(rates_obj);
                        if !parsed.is_empty() {
                            if let Ok(mut guard) = fx_mem_cache().lock() {
                                *guard = Some((Instant::now(), parsed.clone()));
                            }
                            if let Some(&r) = parsed.get(&code) {
                                return (round_dp(r, 4), "exchangerate_api_live".to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(resp) = http.get("https://open.er-api.com/v6/latest/USD").send().await {
        if resp.status().as_u16() == 200 {
            if let Ok(payload) = resp.json::<Value>().await {
                if let Some(rates_obj) = payload.get("rates").and_then(|v| v.as_object()) {
                    let parsed = parse_rates(rates_obj);
                    if !parsed.is_empty() {
                        if let Ok(mut guard) = fx_mem_cache().lock() {
                            *guard = Some((Instant::now(), parsed.clone()));
                        }
                        if let Some(&r) = parsed.get(&code) {
                            return (round_dp(r, 4), "open_er_api_live".to_string());
                        }
                    }
                }
            }
        }
    }

    if let Ok(resp) = http
        .get("https://api.frankfurter.app/latest")
        .query(&[("from", "USD")])
        .send()
        .await
    {
        if resp.status().as_u16() == 200 {
            if let Ok(payload) = resp.json::<Value>().await {
                if let Some(rates_obj) = payload.get("rates").and_then(|v| v.as_object()) {
                    let parsed = parse_rates(rates_obj);
                    if !parsed.is_empty() {
                        if let Ok(mut guard) = fx_mem_cache().lock() {
                            *guard = Some((Instant::now(), parsed.clone()));
                        }
                        if let Some(&r) = parsed.get(&code) {
                            return (round_dp(r, 4), "frankfurter_live".to_string());
                        }
                    }
                }
            }
        }
    }

    (
        static_fx_rate(&code).unwrap_or(1.0),
        "static_fx_fallback".to_string(),
    )
}

async fn query_geoapify(query: &str, api_key: &str, client: &Client) -> Option<GeoResult> {
    if api_key.is_empty() {
        return None;
    }
    let resp = client
        .get("https://api.geoapify.com/v1/geocode/search")
        .query(&[
            ("text", query),
            ("limit", "1"),
            ("format", "json"),
            ("apiKey", api_key),
        ])
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let payload = resp.json::<Value>().await.ok()?;
    let top = payload.get("results")?.as_array()?.first()?;
    Some(GeoResult {
        display_name: top
            .get("formatted")
            .and_then(|v| v.as_str())
            .unwrap_or(query)
            .to_string(),
        country_code: top
            .get("country_code")
            .and_then(|v| v.as_str())
            .unwrap_or("us")
            .to_uppercase(),
        latitude: top.get("lat")?.as_f64()?,
        longitude: top.get("lon")?.as_f64()?,
        geocode_source: "geoapify".to_string(),
    })
}

async fn query_opencage(query: &str, api_key: &str, client: &Client) -> Option<GeoResult> {
    if api_key.is_empty() {
        return None;
    }
    let resp = client
        .get("https://api.opencagedata.com/geocode/v1/json")
        .query(&[
            ("q", query),
            ("limit", "1"),
            ("no_annotations", "1"),
            ("key", api_key),
        ])
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let payload = resp.json::<Value>().await.ok()?;
    let top = payload.get("results")?.as_array()?.first()?;
    let geom = top.get("geometry")?;
    let comp = top.get("components");
    Some(GeoResult {
        display_name: top
            .get("formatted")
            .and_then(|v| v.as_str())
            .unwrap_or(query)
            .to_string(),
        country_code: comp
            .and_then(|c| c.get("country_code"))
            .and_then(|v| v.as_str())
            .unwrap_or("us")
            .to_uppercase(),
        latitude: geom.get("lat")?.as_f64()?,
        longitude: geom.get("lng")?.as_f64()?,
        geocode_source: "opencage".to_string(),
    })
}

/// Enforces Nominatim's 1 req/sec policy using a short slot reservation lock (never held across `.await`).
pub async fn reserve_nominatim_slot() -> Duration {
    let lock = NOMINATIM_NEXT_SLOT.get_or_init(|| Mutex::new(None));
    let wait = {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let target = match *guard {
            Some(prev) if prev > now => prev,
            _ => now,
        };
        *guard = Some(target + Duration::from_secs(1));
        target.saturating_duration_since(now)
    };
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    wait
}

async fn query_nominatim(query: &str, user_agent: &str, client: &Client) -> Option<GeoResult> {
    let _ = reserve_nominatim_slot().await;
    let resp = client
        .get("https://nominatim.openstreetmap.org/search")
        .query(&[
            ("q", query),
            ("format", "jsonv2"),
            ("limit", "1"),
            ("addressdetails", "1"),
        ])
        .header("User-Agent", user_agent)
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let items = resp.json::<Value>().await.ok()?;
    let top = items.as_array()?.first()?;
    let cc = top
        .pointer("/address/country_code")
        .and_then(|v| v.as_str())
        .unwrap_or("us")
        .to_uppercase();
    let lat = top
        .get("lat")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()))?;
    let lon = top
        .get("lon")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()))?;
    Some(GeoResult {
        display_name: top
            .get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or(query)
            .to_string(),
        country_code: cc,
        latitude: lat,
        longitude: lon,
        geocode_source: "nominatim".to_string(),
    })
}

async fn query_photon(query: &str, client: &Client) -> Option<GeoResult> {
    let resp = client
        .get("https://photon.komoot.io/api/")
        .query(&[("q", query), ("limit", "1")])
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let data = resp.json::<Value>().await.ok()?;
    let feat = data.get("features")?.as_array()?.first()?;
    let props = feat.get("properties");
    let coords = feat.pointer("/geometry/coordinates").and_then(|v| v.as_array())?;
    let lon = coords.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let lat = coords.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let parts: Vec<&str> = ["name", "city", "state", "country"]
        .iter()
        .filter_map(|k| props.and_then(|p| p.get(*k)).and_then(|v| v.as_str()))
        .collect();
    let display = if parts.is_empty() {
        query.to_string()
    } else {
        parts.join(", ")
    };
    let cc = props
        .and_then(|p| p.get("countrycode"))
        .and_then(|v| v.as_str())
        .unwrap_or("US")
        .to_uppercase();
    Some(GeoResult {
        display_name: display,
        country_code: cc,
        latitude: lat,
        longitude: lon,
        geocode_source: "photon".to_string(),
    })
}

async fn query_open_meteo(query: &str, client: &Client) -> Option<GeoResult> {
    let first_token = query.split(',').next().unwrap_or(query).trim();
    let resp = client
        .get("https://geocoding-api.open-meteo.com/v1/search")
        .query(&[
            ("name", first_token),
            ("count", "1"),
            ("language", "en"),
            ("format", "json"),
        ])
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let data = resp.json::<Value>().await.ok()?;
    let top = data.get("results")?.as_array()?.first()?;
    let parts: Vec<&str> = ["name", "admin1", "country"]
        .iter()
        .filter_map(|k| top.get(*k).and_then(|v| v.as_str()))
        .collect();
    let display = if parts.is_empty() {
        query.to_string()
    } else {
        parts.join(", ")
    };
    let cc = top
        .get("country_code")
        .and_then(|v| v.as_str())
        .unwrap_or("US")
        .to_uppercase();
    Some(GeoResult {
        display_name: display,
        country_code: cc,
        latitude: top.get("latitude")?.as_f64()?,
        longitude: top.get("longitude")?.as_f64()?,
        geocode_source: "open_meteo".to_string(),
    })
}

pub fn query_gazetteer(query: &str) -> LocationResponse {
    let geo = query_gazetteer_raw(query);
    let (mat_bps, lab_bps, native_ccy) =
        resolve_multipliers(query, &geo.display_name, &geo.country_code);
    let fx_rate = static_fx_rate(&native_ccy).unwrap_or(1.0);
    LocationResponse {
        query: query.to_string(),
        display_name: geo.display_name,
        country_code: geo.country_code,
        latitude: geo.latitude,
        longitude: geo.longitude,
        geocode_source: geo.geocode_source,
        material_multiplier: round_dp((mat_bps as f64) / 10000.0, 4),
        material_multiplier_bps: mat_bps,
        labor_multiplier: round_dp((lab_bps as f64) / 10000.0, 4),
        labor_multiplier_bps: lab_bps,
        currency_code: native_ccy.clone(),
        native_currency_code: native_ccy,
        fx_rate_from_usd: fx_rate,
        fx_source: "static_fx_fallback".to_string(),
    }
}

fn query_gazetteer_raw(query: &str) -> GeoResult {
    let lower = query.to_lowercase();
    for &(key, display, cc, lat, lon) in GAZETTEER {
        if lower.contains(key) {
            return GeoResult {
                display_name: display.to_string(),
                country_code: cc.to_string(),
                latitude: lat,
                longitude: lon,
                geocode_source: "built_in_gazetteer".to_string(),
            };
        }
    }
    let cc = if ["uk", "united kingdom", "england", "scotland"]
        .iter()
        .any(|t| lower.contains(t))
    {
        "GB"
    } else if ["canada", "ontario", "british columbia"]
        .iter()
        .any(|t| lower.contains(t))
    {
        "CA"
    } else if lower.contains("japan") {
        "JP"
    } else if lower.contains("germany") {
        "DE"
    } else if lower.contains("australia") {
        "AU"
    } else if lower.contains("nigeria") {
        "NG"
    } else if lower.contains("ghana") {
        "GH"
    } else if lower.contains("kenya") {
        "KE"
    } else if lower.contains("south africa") {
        "ZA"
    } else if lower.contains("india") {
        "IN"
    } else if lower.contains("jamaica") {
        "JM"
    } else {
        "US"
    };
    let display = if query.trim().is_empty() {
        "United States Baseline".to_string()
    } else {
        query.trim().to_string()
    };
    GeoResult {
        display_name: display,
        country_code: cc.to_string(),
        latitude: 39.8283,
        longitude: -98.5795,
        geocode_source: "built_in_gazetteer".to_string(),
    }
}

pub async fn geocode_location(
    location: &str,
    display_currency: &str,
    settings: Option<&Settings>,
    client: Option<&Client>,
    allow_live_network: bool,
) -> LocationResponse {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let cleaned = if location.trim().is_empty() {
        "Austin, TX, USA"
    } else {
        location.trim()
    };
    let cache_key = cleaned.to_lowercase();

    let mut geo_data = geocode_mem_cache().lock().ok().and_then(|g| {
        g.get(&cache_key).and_then(|(ts, val)| {
            if ts.elapsed().as_secs_f64() < GEOCODE_TTL_SECONDS {
                Some(val.clone())
            } else {
                None
            }
        })
    });

    if geo_data.is_none() && allow_live_network {
        if let Ok(store) = get_store(cfg) {
            if let Some(val) = store.get_geocode(&cache_key, GEOCODE_TTL_SECONDS) {
                if let Ok(parsed) = serde_json::from_value::<GeoResult>(val) {
                    insert_geocode_mem_cache(cache_key.clone(), parsed.clone());
                    geo_data = Some(parsed);
                }
            }
        }
    }

    if geo_data.is_none() {
        if allow_live_network {
            let owned_client;
            let http = match client {
                Some(c) => c,
                None => {
                    owned_client = Client::builder()
                        .timeout(Duration::from_secs(6))
                        .build()
                        .unwrap_or_else(|_| Client::new());
                    &owned_client
                }
            };

            let mut found: Option<GeoResult> = None;
            if !cfg.geoapify_api_key.trim().is_empty() {
                found = query_geoapify(cleaned, cfg.geoapify_api_key.trim(), http).await;
            }
            if found.is_none() && !cfg.opencage_api_key.trim().is_empty() {
                found = query_opencage(cleaned, cfg.opencage_api_key.trim(), http).await;
            }
            if found.is_none() {
                found = query_nominatim(cleaned, &cfg.nominatim_user_agent, http).await;
            }
            if found.is_none() {
                found = query_photon(cleaned, http).await;
            }
            if found.is_none() {
                found = query_open_meteo(cleaned, http).await;
            }
            geo_data = found;
        }

        let resolved = geo_data.unwrap_or_else(|| query_gazetteer_raw(cleaned));
        insert_geocode_mem_cache(cache_key.clone(), resolved.clone());
        if resolved.geocode_source != "built_in_gazetteer" {
            if let Ok(store) = get_store(cfg) {
                if let Ok(val) = serde_json::to_value(&resolved) {
                    store.save_geocode(&cache_key, &val);
                }
            }
        }
        geo_data = Some(resolved);
    }

    let geo = geo_data.unwrap();
    let (mat_bps, lab_bps, native_currency_code) =
        resolve_multipliers(cleaned, &geo.display_name, &geo.country_code);
    let req_ccy = display_currency.trim().to_uppercase();
    let effective_currency = if !req_ccy.is_empty() && req_ccy != "AUTO" && static_fx_rate(&req_ccy).is_some() {
        req_ccy
    } else {
        native_currency_code.clone()
    };

    let (fx_rate, fx_source) = get_fx_rate(
        &effective_currency,
        if allow_live_network { client } else { None },
        allow_live_network,
        cfg,
    )
    .await;

    LocationResponse {
        query: cleaned.to_string(),
        display_name: geo.display_name,
        country_code: geo.country_code,
        latitude: geo.latitude,
        longitude: geo.longitude,
        geocode_source: geo.geocode_source,
        material_multiplier: round_dp((mat_bps as f64) / 10000.0, 4),
        material_multiplier_bps: mat_bps,
        labor_multiplier: round_dp((lab_bps as f64) / 10000.0, 4),
        labor_multiplier_bps: lab_bps,
        currency_code: effective_currency,
        native_currency_code,
        fx_rate_from_usd: fx_rate,
        fx_source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offline_geocode_and_currencies_match_golden() {
        let austin = geocode_location("Austin, TX", "AUTO", None, None, false).await;
        assert_eq!(austin.country_code, "US");
        assert_eq!(austin.material_multiplier_bps, 9800);
        assert_eq!(austin.labor_multiplier_bps, 9500);
        assert_eq!(austin.currency_code, "USD");

        let london = geocode_location("London, UK", "AUTO", None, None, false).await;
        assert_eq!(london.country_code, "GB");
        assert_eq!(london.currency_code, "GBP");
        assert_eq!(london.material_multiplier_bps, 12200);
        assert_eq!(london.labor_multiplier_bps, 12600);

        let currencies = list_supported_currencies();
        assert_eq!(currencies.len(), 34);
        assert_eq!(currencies[0].code, "USD");
        assert_eq!(currencies[1].code, "NGN");
    }

    #[tokio::test]
    async fn nominatim_slot_enforces_rate_limit() {
        let w1 = reserve_nominatim_slot().await;
        assert_eq!(w1, Duration::ZERO);
        let start = Instant::now();
        let _w2 = reserve_nominatim_slot().await;
        assert!(start.elapsed() >= Duration::from_millis(850));
    }

    #[test]
    fn geocode_cache_is_bounded_and_evicts_oldest() {
        if let Ok(mut guard) = geocode_mem_cache().lock() {
            guard.clear();
        }
        for i in 0..(GEOCODE_MEM_CACHE_MAX_ENTRIES + 40) {
            insert_geocode_mem_cache(
                format!("city_{i}"),
                GeoResult {
                    display_name: format!("City {i}"),
                    country_code: "US".into(),
                    latitude: 30.0,
                    longitude: -97.0,
                    geocode_source: "gazetteer".into(),
                },
            );
        }
        let len = geocode_mem_cache().lock().unwrap().len();
        assert_eq!(len, GEOCODE_MEM_CACHE_MAX_ENTRIES);
        if let Ok(mut guard) = geocode_mem_cache().lock() {
            guard.clear();
        }
    }
}
