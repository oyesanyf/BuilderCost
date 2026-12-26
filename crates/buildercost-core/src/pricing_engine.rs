//! Live Construction Material & Burdened Labor Pricing Engine.
//! Supports 13 live sources (6 free: BLS Public API, FRED API/CSV, US Census ResConst,
//! Bing RSS / DuckDuckGo Lite, Google CSE, SQLite caches; 7 paid: 1Build GraphQL,
//! SerpApi Home Depot/Shopping, Serper Shopping/Organic, Brave, Tavily, Exa, AI synthesis)
//! with `search_semaphore(12)` bounded parallel scatter-gather, retailer domain consensus,
//! RL TD(0) baseline calibration, and `_LABOR_BURDEN_FACTOR = 1.52`.
//! Mirrors `backend/app/pricing_engine.py` line-by-line.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use regex::Regex;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

use crate::benchmarks::compute_year_escalation_factor;
use crate::config::{Settings, get_settings};
use crate::estimator::{PricedLabor, PricedMaterial, category_tier_spreads, round_dp};
use crate::parallel::search_semaphore;
use crate::persistence::{
    BLS_FRESH_TTL_SECONDS, BLS_STALE_MAX_SECONDS, RETAILER_FRESH_TTL_SECONDS,
    RETAILER_STALE_MAX_SECONDS, get_store,
};
use crate::rl_engine::get_rl_engine;
use crate::schemas::{
    ExtractedComponentSpec, ExtractedLaborHint, LocationResponse, PricingSource, RetailerQuote,
    TierKey,
};

const BLS_ENDPOINT: &str = "https://api.bls.gov/publicAPI/v2/timeseries/data/";
const FRED_CSV_ENDPOINT: &str = "https://fred.stlouisfed.org/graph/fredgraph.csv";
const FRED_API_ENDPOINT: &str = "https://api.stlouisfed.org/fred/series/observations";
const CENSUS_RESCONST_ENDPOINT: &str = "https://api.census.gov/data/timeseries/eits/resconst";
const BING_PROBE_ENDPOINT: &str = "https://www.bing.com/search";
const GOOGLE_CSE_ENDPOINT: &str = "https://www.googleapis.com/customsearch/v1";
const SERPAPI_ENDPOINT: &str = "https://serpapi.com/search.json";
const BRAVE_SEARCH_ENDPOINT: &str = "https://api.search.brave.com/res/v1/web/search";
const SERPER_SEARCH_ENDPOINT: &str = "https://google.serper.dev/search";
const SERPER_SHOPPING_ENDPOINT: &str = "https://google.serper.dev/shopping";
const TAVILY_SEARCH_ENDPOINT: &str = "https://api.tavily.com/search";
const EXA_SEARCH_ENDPOINT: &str = "https://api.exa.ai/search";
const ONEBUILD_GRAPHQL_ENDPOINT: &str = "https://gateway-external.1build.com/";

const BLS_CACHE_TTL_SECONDS: f64 = 3600.0;
const WEB_SEARCH_CACHE_TTL_SECONDS: f64 = 900.0;
const WEB_SEARCH_CACHE_MAX_ENTRIES: usize = 512;
pub const LABOR_BURDEN_FACTOR: f64 = 1.52;

type BlsSeriesEntry = (f64, String);
type BlsCacheState = Option<(Instant, HashMap<String, BlsSeriesEntry>)>;
type WebSearchCacheMap = HashMap<String, (Instant, Vec<HashMap<String, String>>)>;

static BLS_CACHE: OnceLock<Mutex<BlsCacheState>> = OnceLock::new();
static BLS_SOURCE_BY_SERIES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
static WEB_SEARCH_CACHE: OnceLock<Mutex<WebSearchCacheMap>> = OnceLock::new();

fn bls_cache() -> &'static Mutex<BlsCacheState> {
    BLS_CACHE.get_or_init(|| Mutex::new(None))
}

fn bls_source_map() -> &'static Mutex<HashMap<String, String>> {
    BLS_SOURCE_BY_SERIES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn web_search_cache() -> &'static Mutex<WebSearchCacheMap> {
    WEB_SEARCH_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn insert_web_search_cache(key: String, hits: Vec<HashMap<String, String>>) {
    if let Ok(mut guard) = web_search_cache().lock() {
        let now = Instant::now();
        guard.retain(|_, (ts, _)| {
            now.saturating_duration_since(*ts).as_secs_f64() < WEB_SEARCH_CACHE_TTL_SECONDS
        });
        while !guard.contains_key(&key) && guard.len() >= WEB_SEARCH_CACHE_MAX_ENTRIES {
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
        guard.insert(key, (now, hits));
    }
}

const AD_URL_MARKERS: &[&str] = &[
    "bing.com/aclick",
    "googleadservices.com",
    "doubleclick.net",
    "/aclk?",
    "r.search.yahoo.com/cbclk",
];

const RETAILER_DOMAINS: &[(&str, &str)] = &[
    ("homedepot.com", "Home Depot"),
    ("homedepot.ca", "Home Depot Canada"),
    ("lowes.com", "Lowe's"),
    ("menards.com", "Menards"),
    ("84lumber.com", "84 Lumber"),
    ("ferguson.com", "Ferguson"),
    ("supplyhouse.com", "SupplyHouse"),
    ("build.com", "Build.com"),
    ("grainger.com", "Grainger"),
    ("acehardware.com", "Ace Hardware"),
    ("flooranddecor.com", "Floor & Decor"),
    ("diy.com", "B&Q"),
    ("screwfix.com", "Screwfix"),
    ("wickes.co.uk", "Wickes"),
    ("travisperkins.co.uk", "Travis Perkins"),
    ("rona.ca", "RONA"),
    ("bunnings.com.au", "Bunnings"),
    ("leroymerlin.fr", "Leroy Merlin"),
    ("obi.de", "OBI"),
    ("monotaro.com", "MonotaRO"),
    ("builders.co.za", "Builders Warehouse"),
    ("nigerianprice.com", "NigerianPrice"),
    ("nigeriapropertycentre.com", "Nigeria Property Centre"),
    ("structville.com", "Structville"),
    ("jiji.ng", "Jiji Building Materials"),
    ("dangotecement.com", "Dangote Cement"),
    ("dumpsters.com", "Dumpsters.com"),
    ("budgetdumpster.com", "Budget Dumpster"),
    ("rsmeans.com", "RSMeans"),
    ("framing-calculator.com", "Framing Calculator (Retail Index)"),
    ("concretecalculator.pro", "ConcreteCalculator.pro"),
    ("concretecalculate.com", "ConcreteCalculate"),
    ("theroofingbrief.com", "The Roofing Brief"),
];

/// Installed-cost lead-gen / homeowner guide blogs whose prices bundle contractor labor & markup.
/// Excluded from material-only unit pricing so trade labor is never double-counted.
const INSTALLED_COST_BLOG_DOMAINS: &[&str] = &[
    "homeadvisor.com",
    "homeguide.com",
    "fixr.com",
    "angi.com",
    "angieslist.com",
    "modernize.com",
    "forbes.com",
    "bobvila.com",
    "thisoldhouse.com",
    "thumbtack.com",
    "improvenet.com",
    "remodelingcalculator.org",
    "costhelper.com",
    "bankrate.com",
    "nerdwallet.com",
    "architecturaldigest.com",
    "thespruce.com",
    "todayshomeowner.com",
    "checkatrade.com",
];

/// Category baseline: (default_unit_cents, bls_series_id, baseline_ppi_index)
fn category_baseline(category: &str) -> (i64, &'static str, f64) {
    match category {
        "foundation" => (36500, "WPU133", 360.0),
        "masonry_concrete" => (1250, "WPU133", 360.0),
        "framing" => (1650, "WPU0811", 310.0),
        "roofing" => (46000, "WPU1392", 340.0),
        "ceiling" => (440, "WPU137", 335.0),
        "exterior" => (780, "WPU083", 315.0),
        "windows_doors" => (65000, "WPU0721", 295.0),
        "plumbing" => (138000, "WPU0721", 295.0),
        "electrical" => (520, "WPU1178", 240.0),
        "hvac" => (335000, "WPU1017", 350.0),
        "interior_finishes" => (1350, "WPU137", 335.0),
        "insulation" => (240, "WPU137", 335.0),
        "sitework" => (1450, "WPU1322", 345.0),
        "permits_approvals" => (580000, "WPU1322", 345.0),
        "debris_waste" => (62000, "WPU1322", 345.0),
        _ => (2500, "WPU0811", 310.0),
    }
}

const UNIT_KEYWORD_BASELINES: &[(&[&str], i64)] = &[
    (&["partition_sqft"], 350),
    (&["patch_blend_sqft"], 320),
    (&["framing_sqft"], 1450),
    (&["sitework_sqft"], 1250),
    (&["brick_veneer_sqft"], 1750),
    (&["exterior_sqft"], 620),
    (&["interior_sqft"], 1150),
    (&["millwork_sqft", "cabinetry", "countertop"], 1250),
    (&["elec_sqft"], 460),
    (&["sprinkler_sqft"], 320),
    (&["waterproof_pkg"], 480000),
    (&["fixture_assembly"], 115000),
    (&["hvac_ton"], 295000),
    (&["roof_square"], 39000),
    (&["permit_pkg"], 650000),
    (&["utility_tap_pkg"], 820000),
    (&["geotech_pkg"], 480000),
    (&["inspection_pkg"], 460000),
    (&["50kg_bag", "cement bag", "portland cement"], 1250),
    (&["12m_rod", "rebar", "iron rod", "steel reinforcement"], 1850),
    (&["borehole_system", "borehole", "septic"], 520000),
    (&["solar_prewire", "inverter"], 320000),
    (&["inspection_fee", "utility connection"], 285000),
    (&["permit", "plan approval"], 480000),
    (&["debris_load", "dumpster", "debris", "spoil"], 62000),
    (&["sandcrete", "masonry block", "concrete block", "clay structural brick", "block"], 185),
    (&["granite", "gravel", "crushed stone"], 4200),
    (&["sharp concrete sand", "plastering sand", "sand"], 3200),
    (&["cubic yard", "cu yd", "cu_yd", "cy", "yd3"], 29500),
    (&["stud", "2x4", "2x6", "lumber"], 680),
    (&["sheet", "plywood", "osb", "sheathing"], 2650),
    (&["bundle", "shingle"], 4600),
    (&["square", "roofing square"], 39000),
    (&["window"], 58000),
    (&["door"], 48000),
    (&["panel", "breaker", "distribution board"], 285000),
    (&["fixture", "faucet", "toilet", "vanity"], 115000),
    (&["ton", "condenser", "furnace", "heat pump", "air handler"], 295000),
    (&["sqft", "sq ft", "sq_ft", "sf"], 580),
    (&["lf", "linear ft", "pipe", "wire", "duct"], 850),
];

const TRADE_BASE_FACTORS: &[(&[&str], f64, &str, i64)] = &[
    (&["electrical", "electrician"], 1.24, "CES2023800003", 7904),
    (&["plumbing", "plumber", "sprinkler", "fire"], 1.22, "CES2023800003", 7752),
    (&["hvac", "mechanical"], 1.20, "CES2023800003", 7676),
    (&["carpentry", "framing", "framer"], 1.00, "CES2000000003", 6401),
    (&["concrete", "foundation", "masonry", "blockwork", "rebar"], 1.04, "CES2000000003", 6658),
    (&["ceiling", "pop", "suspended"], 0.98, "CES2000000003", 6262),
    (&["roofing", "roofer", "siding"], 0.96, "CES2000000003", 6156),
    (&["drywall", "paint", "finish", "flooring", "interior", "cabinet", "trim"], 0.94, "CES2000000003", 6019),
    (&["site", "excavat", "general", "labor", "debris", "cleanout"], 0.90, "CES2000000003", 5761),
];

pub fn baseline_cents_for_component(comp: &ExtractedComponentSpec) -> (i64, &'static str, f64) {
    let (cat_cents, series_id, ppi_ref) = category_baseline(&comp.category);
    let unit_lower = comp.unit.to_lowercase().trim().to_string();
    let haystack = format!("{} {} {}", comp.name, comp.unit, comp.specification).to_lowercase();

    // Dedicated realistic renovation unit rates (material-only) for selective interior
    // partition framing and patch-and-blend tie-in finishes so they never inherit full-shell rates.
    if unit_lower == "patch_blend_sqft"
        || haystack.contains("patch-and-blend")
        || haystack.contains("patch and blend")
    {
        return (320, "WPU137", 335.0);
    }
    if unit_lower == "partition_sqft"
        || haystack.contains("interior non-structural partition")
        || (comp.category == "framing" && haystack.contains("partition framing"))
    {
        return (350, "WPU0811", 310.0);
    }

    if matches!(
        unit_lower.as_str(),
        "partition_sqft"
            | "patch_blend_sqft"
            | "framing_sqft"
            | "sitework_sqft"
            | "brick_veneer_sqft"
            | "exterior_sqft"
            | "interior_sqft"
            | "millwork_sqft"
            | "elec_sqft"
            | "sprinkler_sqft"
            | "waterproof_pkg"
            | "fixture_assembly"
            | "hvac_ton"
            | "roof_square"
            | "permit_pkg"
            | "utility_tap_pkg"
            | "geotech_pkg"
            | "inspection_pkg"
    ) {
        for &(keywords, unit_cents) in UNIT_KEYWORD_BASELINES {
            if keywords.contains(&unit_lower.as_str()) {
                return (unit_cents, series_id, ppi_ref);
            }
        }
    }

    if ["sq_ft", "sqft", "sq ft", "sf"]
        .iter()
        .any(|u| unit_lower.contains(u))
    {
        match comp.category.as_str() {
            "insulation" => return (240, series_id, ppi_ref),
            "ceiling" => {
                if haystack.contains("suspended") {
                    return (520, series_id, ppi_ref);
                }
                if haystack.contains("pvc") {
                    return (345, series_id, ppi_ref);
                }
                if haystack.contains("pop") || haystack.contains("plaster of paris") {
                    return (490, series_id, ppi_ref);
                }
                return (440, series_id, ppi_ref);
            }
            "roofing" => {
                if haystack.contains("standing seam") {
                    return (920, series_id, ppi_ref);
                }
                if haystack.contains("tile") {
                    return (840, series_id, ppi_ref);
                }
                if haystack.contains("flat") {
                    return (960, series_id, ppi_ref);
                }
                return (640, series_id, ppi_ref);
            }
            "exterior" | "interior_finishes" | "sitework" | "electrical" => {
                return (cat_cents, series_id, ppi_ref);
            }
            "foundation" => return (1650, series_id, ppi_ref),
            "framing" => {
                if haystack.contains("formwork") || haystack.contains("shuttering") {
                    return (420, series_id, ppi_ref);
                }
                if haystack.contains("steel") {
                    return (2250, series_id, ppi_ref);
                }
                return (1650, series_id, ppi_ref);
            }
            _ => return (580, series_id, ppi_ref),
        }
    }

    if unit_lower == "square" || haystack.contains("roofing square") {
        return (46000, series_id, ppi_ref);
    }

    let primary_text = format!("{} {}", comp.name, comp.unit).to_lowercase();
    for &(keywords, unit_cents) in UNIT_KEYWORD_BASELINES {
        if keywords.iter().any(|k| primary_text.contains(k)) {
            return (unit_cents, series_id, ppi_ref);
        }
    }
    for &(keywords, unit_cents) in UNIT_KEYWORD_BASELINES {
        if keywords.iter().any(|k| haystack.contains(k)) {
            return (unit_cents, series_id, ppi_ref);
        }
    }
    (cat_cents, series_id, ppi_ref)
}

pub fn resolve_static_baseline_cents(name: &str, category: &str, unit: &str) -> i64 {
    let dummy = ExtractedComponentSpec {
        name: name.to_string(),
        category: category.to_string(),
        specification: String::new(),
        quantity: 1.0,
        unit: unit.to_string(),
    };
    baseline_cents_for_component(&dummy).0
}

pub fn baseline_for_trade(trade: &str) -> (i64, &'static str, f64) {
    let lower = trade.to_lowercase();
    for &(keywords, factor, series_id, default_cents) in TRADE_BASE_FACTORS {
        if keywords.iter().any(|k| lower.contains(k)) {
            return (default_cents, series_id, factor);
        }
    }
    (6401, "CES2000000003", 1.0)
}

pub fn is_ad_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    AD_URL_MARKERS.iter().any(|m| lower.contains(m))
}

pub fn label_retailer(url_str: &str) -> String {
    let host = Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
        .to_lowercase();
    let clean_host = host.strip_prefix("www.").unwrap_or(&host);
    for &(domain, label) in RETAILER_DOMAINS {
        if clean_host == domain || clean_host.ends_with(&format!(".{domain}")) {
            return label.to_string();
        }
    }
    if clean_host.is_empty() {
        "Online Supplier".to_string()
    } else {
        clean_host.to_string()
    }
}

fn human_unit_phrase(unit: &str) -> String {
    let u = unit.to_lowercase().trim().replace('_', " ");
    match u.as_str() {
        "cu yd" | "cy" => "cubic yard".into(),
        "sq ft" | "sqft" | "sf" | "framing sqft" | "partition sqft" | "patch blend sqft"
        | "sitework sqft" | "brick veneer sqft" | "exterior sqft" | "interior sqft"
        | "millwork sqft" | "elec sqft" | "sprinkler sqft" => "square foot".into(),
        "waterproof pkg" => "basement system".into(),
        "fixture assembly" => "plumbing fixture".into(),
        "hvac ton" => "ton unit".into(),
        "roof square" | "square" => "roofing square".into(),
        "permit pkg" | "permit" => "building permit fee".into(),
        "utility tap pkg" => "water sewer tap fee".into(),
        "geotech pkg" => "soil geotechnical testing".into(),
        "inspection pkg" => "building inspection fee".into(),
        "lf" => "linear foot".into(),
        "stud" => "8ft stud".into(),
        "bundle" => "bundle".into(),
        "window" => "window".into(),
        "door" => "door".into(),
        "50kg bag" => "50kg bag".into(),
        "12m rod" => "12mm rebar rod".into(),
        "block" => "concrete block".into(),
        "tonne" => "ton".into(),
        "inspection fee" => "building inspection permit fee".into(),
        "debris load" => "dumpster rental load".into(),
        "borehole system" => "borehole septic system".into(),
        "solar prewire" => "inverter prewire".into(),
        "system" => "complete system".into(),
        other if !other.is_empty() => other.to_string(),
        _ => "unit".into(),
    }
}

fn compact_component_keywords(name: &str) -> String {
    let primary = name
        .split([',', '(', '\u{2014}', '\u{2013}', '/'])
        .next()
        .unwrap_or(name)
        .trim();
    static NON_KW_RE: OnceLock<Regex> = OnceLock::new();
    let re = NON_KW_RE.get_or_init(|| Regex::new(r"[^a-zA-Z0-9\s\-]").unwrap());
    let cleaned = re.replace_all(primary, " ");
    let stop: HashSet<&str> = [
        "complete",
        "mandatory",
        "automatic",
        "licensed",
        "package",
        "system",
        "and",
        "with",
        "for",
        "on",
        "of",
        "in",
    ]
    .into_iter()
    .collect();
    let mut words: Vec<String> = cleaned
        .split_whitespace()
        .filter(|w| !stop.contains(w.to_lowercase().as_str()))
        .map(str::to_string)
        .collect();
    if words.len() < 2 {
        words = re
            .replace_all(name, " ")
            .split_whitespace()
            .map(str::to_string)
            .collect();
    }
    words.into_iter().take(5).collect::<Vec<_>>().join(" ")
}

fn extract_search_location_hint(location: Option<&LocationResponse>) -> String {
    let Some(loc) = location else {
        return String::new();
    };
    let raw_query = if !loc.query.trim().is_empty() {
        loc.query.trim()
    } else {
        loc.display_name.trim()
    };
    if raw_query.is_empty() {
        return String::new();
    }
    static HOUSE_RE: OnceLock<Regex> = OnceLock::new();
    static ZIP_ONLY_RE: OnceLock<Regex> = OnceLock::new();
    static ZIP_WORD_RE: OnceLock<Regex> = OnceLock::new();
    let house_re = HOUSE_RE.get_or_init(|| Regex::new(r"^\d+\s+").unwrap());
    let zip_only_re = ZIP_ONLY_RE.get_or_init(|| Regex::new(r"^\d{5}(?:-\d{4})?$").unwrap());
    let zip_word_re = ZIP_WORD_RE.get_or_init(|| Regex::new(r"\b\d{5}(?:-\d{4})?\b").unwrap());

    let tokens: Vec<&str> = raw_query
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let filtered: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !house_re.is_match(t) && !zip_only_re.is_match(t))
        .collect();
    let chosen: Vec<&str> = if filtered.is_empty() {
        tokens.into_iter().take(2).collect()
    } else {
        filtered.into_iter().take(2).collect()
    };
    chosen
        .into_iter()
        .map(|c| zip_word_re.replace_all(c, "").trim().to_string())
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_retailer_search_query(
    comp: &ExtractedComponentSpec,
    location: Option<&LocationResponse>,
) -> String {
    let unit_phrase = human_unit_phrase(&comp.unit);
    let clean_name = compact_component_keywords(&comp.name);
    let country = location
        .map(|l| l.country_code.to_uppercase())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "US".to_string());
    let loc_hint = extract_search_location_hint(location);

    let retailers = if comp.category == "permits_approvals" {
        "residential permit cost"
    } else if comp.category == "debris_waste" {
        "dumpster rental cost"
    } else {
        match country.as_str() {
            "GB" => "screwfix wickes b&q",
            "CA" => "home depot canada rona",
            "AU" => "bunnings mitre 10",
            "NG" | "GH" | "KE" | "ZA" => "building materials price",
            "US" => match comp.category.as_str() {
                "plumbing" | "hvac" | "electrical" | "foundation" | "sitework"
                | "masonry_concrete" => "home depot lowes cost",
                _ => "home depot lowes menards",
            },
            _ => "building material price usd",
        }
    };

    let mut parts = vec![clean_name, "cost per".to_string(), unit_phrase];
    if !loc_hint.is_empty() {
        parts.push(loc_hint);
    }
    let cur_year = Utc::now().format("%Y").to_string();
    parts.push(retailers.to_string());
    parts.push(cur_year);
    parts.join(" ")
}

fn has_configured_commercial_search(cfg: &Settings) -> bool {
    !cfg.serpapi_api_key.trim().is_empty()
        || !cfg.serper_api_key.trim().is_empty()
        || (!cfg.google_cse_api_key.trim().is_empty() && !cfg.google_cse_cx.trim().is_empty())
        || !cfg.brave_search_api_key.trim().is_empty()
        || !cfg.tavily_api_key.trim().is_empty()
        || !cfg.exa_api_key.trim().is_empty()
}

// ---------------------------------------------------------------------------
// BLS / FRED / Census Macro Series Fetching
// ---------------------------------------------------------------------------

async fn fetch_fred_series_fallback(
    missing_ids: &[String],
    cfg: &Settings,
    http: &Client,
) -> HashMap<String, (f64, String, String)> {
    let mut out = HashMap::new();
    if missing_ids.is_empty() {
        return out;
    }
    let api_key = cfg.fred_api_key.trim();
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) BuilderCostStudio/1.0";

    if !api_key.is_empty() {
        let mut set = JoinSet::new();
        for sid in missing_ids {
            let sid_c = sid.clone();
            let key_c = api_key.to_string();
            let client_c = http.clone();
            set.spawn(async move {
                let resp = client_c
                    .get(FRED_API_ENDPOINT)
                    .query(&[
                        ("series_id", sid_c.as_str()),
                        ("api_key", key_c.as_str()),
                        ("file_type", "json"),
                        ("sort_order", "desc"),
                        ("limit", "5"),
                    ])
                    .header("User-Agent", ua)
                    .timeout(Duration::from_secs(6))
                    .send()
                    .await
                    .ok()?;
                if resp.status().as_u16() != 200 {
                    return None;
                }
                let body = resp.json::<Value>().await.ok()?;
                for obs in body.get("observations")?.as_array()? {
                    let val_str = obs.get("value").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if val_str.is_empty() || val_str == "." {
                        continue;
                    }
                    if let Ok(val) = val_str.parse::<f64>() {
                        let date = obs
                            .get("date")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        return Some((sid_c, val, date, "FRED Official API".to_string()));
                    }
                }
                None
            });
        }
        while let Some(res) = set.join_next().await {
            if let Ok(Some((sid, val, dt, src))) = res {
                out.insert(sid, (val, dt, src));
            }
        }
        return out;
    }

    const PRIORITY_ORDER: &[&str] = &[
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
    ];
    let mut ordered: Vec<String> = PRIORITY_ORDER
        .iter()
        .filter(|s| missing_ids.iter().any(|m| m == *s))
        .map(|s| (*s).to_string())
        .collect();
    for m in missing_ids {
        if !ordered.contains(m) {
            ordered.push(m.clone());
        }
    }

    let mut consecutive_403 = 0_usize;
    let deadline = Instant::now() + Duration::from_millis(6500);
    for (idx_s, sid) in ordered.iter().enumerate() {
        let now = Instant::now();
        if now >= deadline || (consecutive_403 >= 3 && !out.is_empty()) {
            break;
        }
        if idx_s > 0 {
            tokio::time::sleep(Duration::from_millis(180)).await;
        }
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64()
            .clamp(1.0, 3.5);
        if let Ok(resp) = http
            .get(FRED_CSV_ENDPOINT)
            .query(&[("id", sid.as_str())])
            .header("User-Agent", ua)
            .timeout(Duration::from_secs_f64(rem))
            .send()
            .await
        {
            let status = resp.status().as_u16();
            if status == 403 {
                consecutive_403 += 1;
                continue;
            }
            if status != 200 {
                continue;
            }
            consecutive_403 = 0;
            if let Ok(text) = resp.text().await {
                let lines: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && l.contains(','))
                    .collect();
                for ln in lines.iter().skip(1).rev() {
                    if let Some((dt_str, val_raw)) = ln.split_once(',') {
                        let val_str = val_raw.trim();
                        if val_str.is_empty() || val_str == "." {
                            continue;
                        }
                        if let Ok(val) = val_str.parse::<f64>() {
                            out.insert(
                                sid.clone(),
                                (val, dt_str.trim().to_string(), "FRED Public Data".to_string()),
                            );
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}

async fn fetch_census_resconst_index(cfg: &Settings, http: &Client) -> Option<(f64, String)> {
    let key = cfg.census_api_key.trim();
    if key.is_empty() {
        return None;
    }
    let resp = http
        .get(CENSUS_RESCONST_ENDPOINT)
        .query(&[
            ("get", "cell_value,time_slot_name"),
            ("category_code", "PERMITS"),
            ("data_type_code", "SINGLE"),
            ("seasonally_adj", "yes"),
            ("time", "from 2025"),
            ("key", key),
        ])
        .timeout(Duration::from_millis(5500))
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let rows = resp.json::<Value>().await.ok()?;
    let arr = rows.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    for row in arr.iter().skip(1).rev() {
        let Some(cols) = row.as_array() else {
            continue;
        };
        if cols.len() < 2 {
            continue;
        }
        let val = cols[0]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| cols[0].as_f64());
        if let Some(v) = val.filter(|&x| x > 0.0) {
            let period = cols[1].as_str().unwrap_or("").trim().to_string();
            return Some((v, period));
        }
    }
    None
}

pub async fn fetch_bls_series(
    settings: Option<&Settings>,
    client: Option<&Client>,
    use_cache: bool,
) -> (HashMap<String, BlsSeriesEntry>, Option<String>) {
    if use_cache {
        if let Ok(guard) = bls_cache().lock() {
            if let Some((ts, ref cached)) = *guard {
                if ts.elapsed().as_secs_f64() < BLS_CACHE_TTL_SECONDS {
                    return (cached.clone(), None);
                }
            }
        }
    }

    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };

    let series_ids: Vec<String> = [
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
    .iter()
    .map(|s| (*s).to_string())
    .collect();

    let store = if use_cache {
        get_store(cfg).ok()
    } else {
        None
    };

    if use_cache {
        if let Some(ref st) = store {
            let fresh_db = st.get_macro_series(&series_ids, BLS_FRESH_TTL_SECONDS);
            if fresh_db.len() >= series_ids.len()
                || (cfg.bls_api_key.trim().is_empty()
                    && cfg.fred_api_key.trim().is_empty()
                    && fresh_db.contains_key("CES2000000003"))
            {
                let mut parsed_db = HashMap::new();
                if let Ok(mut src_guard) = bls_source_map().lock() {
                    for (sid, (val, period, src)) in &fresh_db {
                        parsed_db.insert(sid.clone(), (*val, period.clone()));
                        src_guard.insert(sid.clone(), src.clone());
                    }
                }
                if let Ok(mut c_guard) = bls_cache().lock() {
                    *c_guard = Some((Instant::now(), parsed_db.clone()));
                }
                return (parsed_db, None);
            }
        }
    }

    let owned_client;
    let http = match client {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .timeout(Duration::from_secs(8))
                .build()
                .unwrap_or_else(|_| Client::new());
            &owned_client
        }
    };

    let mut payload = json!({"seriesid": series_ids});
    if !cfg.bls_api_key.trim().is_empty() {
        payload["registrationkey"] = json!(cfg.bls_api_key.trim());
    }

    let mut bls_err: Option<String> = None;
    let mut parsed: HashMap<String, BlsSeriesEntry> = HashMap::new();
    let mut to_persist: HashMap<String, (f64, String, String)> = HashMap::new();
    let mut network_unreachable = false;

    match http.post(BLS_ENDPOINT).json(&payload).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            if status != 200 {
                bls_err = Some(format!("BLS API returned HTTP {status}"));
            } else if let Ok(body) = resp.json::<Value>().await {
                if body.get("status").and_then(|v| v.as_str()) != Some("REQUEST_SUCCEEDED") {
                    let msg = body
                        .get("message")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str())
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            body.get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("UNKNOWN")
                                .to_string()
                        });
                    bls_err = Some(format!(
                        "BLS API status {}: {msg}",
                        body.get("status").and_then(|v| v.as_str()).unwrap_or("")
                    ));
                } else {
                    let results = body
                        .pointer("/Results/series")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for series in results {
                        let sid = series
                            .get("seriesID")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let Some(latest) = series
                            .get("data")
                            .and_then(|v| v.as_array())
                            .and_then(|arr| arr.first())
                        else {
                            continue;
                        };
                        if let Some(val) = latest
                            .get("value")
                            .and_then(|v| v.as_str())
                            .and_then(|s| s.parse::<f64>().ok())
                        {
                            let p_name = latest.get("periodName").and_then(|v| v.as_str()).unwrap_or("");
                            let yr = latest.get("year").and_then(|v| v.as_str()).unwrap_or("");
                            let period = format!("{p_name} {yr}").trim().to_string();
                            parsed.insert(sid.clone(), (val, period.clone()));
                            to_persist.insert(
                                sid.clone(),
                                (val, period, "US BLS Public API".to_string()),
                            );
                            if let Ok(mut src_guard) = bls_source_map().lock() {
                                src_guard.insert(sid, "US BLS Public API".to_string());
                            }
                        }
                    }
                    if parsed.is_empty() {
                        bls_err = Some("BLS API returned empty series data".to_string());
                    }
                }
            }
        }
        Err(exc) => {
            if exc.is_connect() || exc.is_timeout() {
                network_unreachable = true;
            }
            bls_err = Some(format!("BLS API request failed: {exc}"));
        }
    }

    let missing_after_bls: Vec<String> = series_ids
        .iter()
        .filter(|s| !parsed.contains_key(*s))
        .cloned()
        .collect();
    if !missing_after_bls.is_empty() && !network_unreachable {
        let fred_hits = fetch_fred_series_fallback(&missing_after_bls, cfg, http).await;
        for (sid, (val, period, src)) in fred_hits {
            parsed.insert(sid.clone(), (val, period.clone()));
            to_persist.insert(sid.clone(), (val, period, src.clone()));
            if let Ok(mut src_guard) = bls_source_map().lock() {
                src_guard.insert(sid, src);
            }
        }
    }

    if !network_unreachable
        && !cfg.census_api_key.trim().is_empty()
        && !parsed.contains_key("WPU1322")
    {
        if let Some((c_val, c_period)) = fetch_census_resconst_index(cfg, http).await {
            let norm_idx = round_dp(345.0 * (c_val / 1000.0).clamp(0.88, 1.18), 2);
            parsed.insert("WPU1322".to_string(), (norm_idx, c_period.clone()));
            to_persist.insert(
                "WPU1322".to_string(),
                (norm_idx, c_period, "US Census Bureau ResConst API".to_string()),
            );
            if let Ok(mut src_guard) = bls_source_map().lock() {
                src_guard.insert("WPU1322".to_string(), "US Census Bureau ResConst API".to_string());
            }
        }
    }

    if use_cache {
        if let Some(ref st) = store {
            if !to_persist.is_empty() {
                st.save_macro_series(&to_persist);
            }
            if parsed.len() < series_ids.len() {
                let stale_db = st.get_macro_series(&series_ids, BLS_STALE_MAX_SECONDS);
                for (sid, (val, period, src)) in stale_db {
                    if !parsed.contains_key(&sid) {
                        parsed.insert(sid.clone(), (val, period));
                        if let Ok(mut src_guard) = bls_source_map().lock() {
                            src_guard.insert(sid, format!("{src} (SQLite Cache)"));
                        }
                    }
                }
            }
        }
    }

    if !parsed.is_empty() {
        if use_cache {
            if let Ok(mut c_guard) = bls_cache().lock() {
                *c_guard = Some((Instant::now(), parsed.clone()));
            }
        }
        let err_out = if parsed.len() >= series_ids.len() {
            None
        } else {
            bls_err
        };
        return (parsed, err_out);
    }

    (
        HashMap::new(),
        bls_err.or_else(|| Some("Live BLS/FRED series unavailable".to_string())),
    )
}

// ---------------------------------------------------------------------------
// Live Retailer Search (1Build, SerpApi, Serper, Google CSE, Brave, Tavily, Exa, Bing RSS / DDG Lite)
// ---------------------------------------------------------------------------

async fn lookup_onebuild_unit_cost(
    comp: &ExtractedComponentSpec,
    location: Option<&LocationResponse>,
    cfg: &Settings,
    http: &Client,
    baseline_cents: i64,
) -> Option<(i64, String, String)> {
    let api_key = cfg.onebuild_api_key.trim();
    if api_key.is_empty() {
        return None;
    }
    let loc_hint = extract_search_location_hint(location);
    let loc_text = if loc_hint.is_empty() {
        "United States"
    } else {
        &loc_hint
    };
    let search_term = compact_component_keywords(&comp.name);
    let gql_query = "query SearchCostItems($term: String!, $state: String) { \
        sources(input: { searchTerm: $term, state: $state, page: { limit: 5 } }) { \
        nodes { id name unit calculatedUnitRateUsd materialRateUsd laborRateUsd } } }";
    static STATE_ABBR_RE: OnceLock<Regex> = OnceLock::new();
    let re = STATE_ABBR_RE.get_or_init(|| Regex::new(r"\b([A-Z]{2})\b").unwrap());
    let state_code = location
        .and_then(|l| re.captures(&l.query))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());

    let resp = http
        .post(ONEBUILD_GRAPHQL_ENDPOINT)
        .header("1build-api-key", api_key)
        .header("Content-Type", "application/json")
        .json(&json!({
            "query": gql_query,
            "variables": {"term": search_term, "state": state_code}
        }))
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let body = resp.json::<Value>().await.ok()?;
    let nodes = body.pointer("/data/sources/nodes")?.as_array()?;
    let lo_bound = ((baseline_cents as f64) * 0.25).round_ties_even().max(50.0) as i64;
    let hi_bound = ((baseline_cents as f64) * 4.5).round_ties_even().max((lo_bound + 200) as f64) as i64;
    for node in nodes {
        let rate = node
            .get("materialRateUsd")
            .or_else(|| node.get("calculatedUnitRateUsd"))
            .and_then(|v| v.as_f64())?;
        let cents = (rate * 100.0).round_ties_even() as i64;
        if cents >= lo_bound && cents <= hi_bound {
            let item_name: String = node
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&search_term)
                .chars()
                .take(64)
                .collect();
            return Some((
                cents,
                format!("1Build Construction Cost API ({item_name}, {loc_text})"),
                "https://www.1build.com/api".to_string(),
            ));
        }
    }
    None
}

fn snippet_entry(title: String, url: String, snippet: String) -> HashMap<String, String> {
    let mut m = HashMap::with_capacity(3);
    m.insert("title".to_string(), title);
    m.insert("url".to_string(), url);
    m.insert("snippet".to_string(), snippet);
    m
}

async fn search_via_configured_api(
    query: &str,
    cfg: &Settings,
    http: &Client,
    comp: Option<&ExtractedComponentSpec>,
    location: Option<&LocationResponse>,
) -> Vec<HashMap<String, String>> {
    let country = location
        .map(|l| l.country_code.to_uppercase())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "US".to_string());

    if !cfg.serpapi_api_key.trim().is_empty() {
        let serp_key = cfg.serpapi_api_key.trim();
        let short_q = comp
            .map(|c| compact_component_keywords(&c.name))
            .unwrap_or_else(|| query.to_string());
        let use_hd = country == "US"
            && comp.is_some_and(|c| {
                !matches!(
                    c.category.as_str(),
                    "permits_approvals" | "debris_waste" | "sitework"
                )
            });
        let gl = if country.len() == 2 {
            country.to_lowercase()
        } else {
            "us".to_string()
        };
        let mut req = http
            .get(SERPAPI_ENDPOINT)
            .query(&[
                ("api_key", serp_key),
                ("engine", if use_hd { "home_depot" } else { "google_shopping" }),
                ("q", if use_hd { &short_q } else { query }),
            ])
            .timeout(Duration::from_secs(7));
        if !use_hd {
            req = req.query(&[("gl", gl.as_str()), ("hl", "en")]);
        }
        if let Ok(resp) = req.send().await {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    let mut hits = Vec::new();
                    if use_hd {
                        if let Some(prods) = body.get("products").and_then(|v| v.as_array()) {
                            for item in prods.iter().take(8) {
                                let price_val = item.get("price").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
                                let link = item
                                    .get("link")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("https://www.homedepot.com/")
                                    .trim();
                                let brand = item.get("brand").and_then(|v| v.as_str()).unwrap_or("Home Depot").trim();
                                if !title.is_empty() && price_val > 0.0 {
                                    let unit_p = comp.map(|c| human_unit_phrase(&c.unit)).unwrap_or_else(|| "unit".into());
                                    hits.push(snippet_entry(
                                        title.to_string(),
                                        link.to_string(),
                                        format!("{brand} Home Depot retail price ${price_val:.2} per {unit_p}"),
                                    ));
                                }
                            }
                        }
                    }
                    if let Some(shop) = body.get("shopping_results").and_then(|v| v.as_array()) {
                        for item in shop.iter().take(8) {
                            let mut price_str = item.get("price").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                            if price_str.is_empty() {
                                if let Some(ep) = item.get("extracted_price").and_then(|v| v.as_f64()) {
                                    price_str = format!("${ep:.2}");
                                }
                            }
                            let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
                            let link = item
                                .get("product_link")
                                .or_else(|| item.get("link"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim();
                            let src = item.get("source").and_then(|v| v.as_str()).unwrap_or("Online Retailer").trim();
                            if !title.is_empty() && !price_str.is_empty() && !link.is_empty() {
                                hits.push(snippet_entry(
                                    format!("{title} - {src}"),
                                    link.to_string(),
                                    format!("{src} live shopping price {price_str}"),
                                ));
                            }
                        }
                    }
                    if !hits.is_empty() {
                        return hits;
                    }
                }
            }
        }
    }

    if !cfg.serper_api_key.trim().is_empty() {
        let serper_key = cfg.serper_api_key.trim();
        let mut combined_hits = Vec::new();
        let gl = if country.len() == 2 {
            country.to_lowercase()
        } else {
            "us".to_string()
        };
        let shop_q = comp
            .filter(|c| !matches!(c.category.as_str(), "permits_approvals" | "debris_waste"))
            .map(|c| format!("{} {}", compact_component_keywords(&c.name), human_unit_phrase(&c.unit)))
            .unwrap_or_else(|| query.to_string());
        if let Ok(shop_resp) = http
            .post(SERPER_SHOPPING_ENDPOINT)
            .header("X-API-KEY", serper_key)
            .json(&json!({"q": shop_q, "num": 6, "gl": gl}))
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if shop_resp.status().as_u16() == 200 {
                if let Ok(body) = shop_resp.json::<Value>().await {
                    if let Some(items) = body.get("shopping").and_then(|v| v.as_array()) {
                        for item in items.iter().take(6) {
                            let price_str = item.get("price").and_then(|v| v.as_str()).unwrap_or("").trim();
                            let link = item.get("link").and_then(|v| v.as_str()).unwrap_or("").trim();
                            let src = item.get("source").and_then(|v| v.as_str()).unwrap_or("Retailer").trim();
                            let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
                            if !price_str.is_empty() && !link.is_empty() {
                                combined_hits.push(snippet_entry(
                                    format!("{title} - {src}"),
                                    link.to_string(),
                                    format!("{src} price {price_str}"),
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Ok(resp) = http
            .post(SERPER_SEARCH_ENDPOINT)
            .header("X-API-KEY", serper_key)
            .json(&json!({"q": query, "num": 8}))
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(org) = body.get("organic").and_then(|v| v.as_array()) {
                        for item in org {
                            combined_hits.push(snippet_entry(
                                item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                item.get("link").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                item.get("snippet").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                            ));
                        }
                    }
                }
            }
        }
        if !combined_hits.is_empty() {
            return combined_hits;
        }
    }

    if !cfg.google_cse_api_key.trim().is_empty() && !cfg.google_cse_cx.trim().is_empty() {
        if let Ok(resp) = http
            .get(GOOGLE_CSE_ENDPOINT)
            .query(&[
                ("key", cfg.google_cse_api_key.trim()),
                ("cx", cfg.google_cse_cx.trim()),
                ("q", query),
                ("num", "8"),
            ])
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(items) = body.get("items").and_then(|v| v.as_array()) {
                        let hits: Vec<_> = items
                            .iter()
                            .filter_map(|item| {
                                let link = item.get("link").and_then(|v| v.as_str())?;
                                Some(snippet_entry(
                                    item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    link.to_string(),
                                    item.get("snippet").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                ))
                            })
                            .collect();
                        if !hits.is_empty() {
                            return hits;
                        }
                    }
                }
            }
        }
    }

    if !cfg.brave_search_api_key.trim().is_empty() {
        if let Ok(resp) = http
            .get(BRAVE_SEARCH_ENDPOINT)
            .query(&[("q", query), ("count", "8")])
            .header("Accept", "application/json")
            .header("X-Subscription-Token", cfg.brave_search_api_key.trim())
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(items) = body.pointer("/web/results").and_then(|v| v.as_array()) {
                        return items
                            .iter()
                            .map(|item| {
                                snippet_entry(
                                    item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    item.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    item.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                )
                            })
                            .collect();
                    }
                }
            }
        }
    }

    if !cfg.tavily_api_key.trim().is_empty() {
        if let Ok(resp) = http
            .post(TAVILY_SEARCH_ENDPOINT)
            .json(&json!({"api_key": cfg.tavily_api_key.trim(), "query": query, "max_results": 8}))
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(items) = body.get("results").and_then(|v| v.as_array()) {
                        return items
                            .iter()
                            .map(|item| {
                                snippet_entry(
                                    item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    item.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    item.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                )
                            })
                            .collect();
                    }
                }
            }
        }
    }

    if !cfg.exa_api_key.trim().is_empty() {
        if let Ok(resp) = http
            .post(EXA_SEARCH_ENDPOINT)
            .header("x-api-key", cfg.exa_api_key.trim())
            .json(&json!({"query": query, "numResults": 8, "contents": {"highlights": {"numSentences": 3}}}))
            .timeout(Duration::from_millis(6500))
            .send()
            .await
        {
            if resp.status().as_u16() == 200 {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(items) = body.get("results").and_then(|v| v.as_array()) {
                        let hits: Vec<_> = items
                            .iter()
                            .map(|item| {
                                let snippet: String = item
                                    .get("highlights")
                                    .and_then(|v| v.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|x| x.as_str())
                                            .collect::<Vec<_>>()
                                            .join(" ")
                                    })
                                    .unwrap_or_else(|| {
                                        item.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string()
                                    })
                                    .chars()
                                    .take(320)
                                    .collect();
                                snippet_entry(
                                    item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    item.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    snippet,
                                )
                            })
                            .collect();
                        if !hits.is_empty() {
                            return hits;
                        }
                    }
                }
            }
        }
    }

    Vec::new()
}

fn parse_bing_rss_items(xml_text: &str) -> Vec<HashMap<String, String>> {
    static ITEM_RE: OnceLock<Regex> = OnceLock::new();
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static DESC_RE: OnceLock<Regex> = OnceLock::new();
    let item_re = ITEM_RE.get_or_init(|| Regex::new(r"(?s)<item>(.*?)</item>").unwrap());
    let title_re = TITLE_RE.get_or_init(|| Regex::new(r"(?s)<title>(.*?)</title>").unwrap());
    let link_re = LINK_RE.get_or_init(|| Regex::new(r"(?s)<link>(.*?)</link>").unwrap());
    let desc_re = DESC_RE.get_or_init(|| Regex::new(r"(?s)<description>(.*?)</description>").unwrap());

    let mut out = Vec::new();
    for caps in item_re.captures_iter(xml_text).take(8) {
        let block = &caps[1];
        let title = title_re
            .captures(block)
            .map(|c| c[1].trim().to_string())
            .unwrap_or_default();
        let url = link_re
            .captures(block)
            .map(|c| c[1].trim().to_string())
            .unwrap_or_default();
        let desc = desc_re
            .captures(block)
            .map(|c| c[1].trim().to_string())
            .unwrap_or_default();
        if !url.is_empty() && !is_ad_url(&url) {
            out.push(snippet_entry(title, url, desc));
        }
    }
    out
}

async fn free_keyless_web_search(
    query: &str,
    http: &Client,
    timeout_secs: f64,
) -> Result<Vec<HashMap<String, String>>, String> {
    let _permit = search_semaphore()
        .acquire_owned()
        .await
        .map_err(|e| format!("Search semaphore error: {e}"))?;
    let resp = http
        .get(BING_PROBE_ENDPOINT)
        .query(&[("q", query), ("format", "rss")])
        .timeout(Duration::from_secs_f64(timeout_secs.max(1.5)))
        .send()
        .await
        .map_err(|e| format!("Online retailer search error: {e}"))?;
    if resp.status().as_u16() != 200 {
        return Err(format!("Online retailer search returned HTTP {}", resp.status().as_u16()));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| format!("Online retailer search read error: {e}"))?;
    Ok(parse_bing_rss_items(&body))
}

#[allow(clippy::too_many_arguments)]
async fn search_web_snippets(
    query: &str,
    cfg: &Settings,
    semaphore: &Arc<Semaphore>,
    http: &Client,
    use_cache: bool,
    country_code: &str,
    comp: &ExtractedComponentSpec,
    location: Option<&LocationResponse>,
    stage_deadline: Instant,
) -> (Vec<HashMap<String, String>>, Option<String>) {
    let has_comm = has_configured_commercial_search(cfg);
    let cache_key = format!(
        "{}::{}",
        if has_comm { "api" } else { "free" },
        query.to_lowercase().trim()
    );

    if use_cache {
        if let Ok(guard) = web_search_cache().lock() {
            if let Some((ts, ref cached)) = guard.get(&cache_key) {
                if ts.elapsed().as_secs_f64() < WEB_SEARCH_CACHE_TTL_SECONDS {
                    return (cached.clone(), None);
                }
            }
        }
    }

    let store = if use_cache {
        get_store(cfg).ok()
    } else {
        None
    };

    if use_cache {
        if let Some(ref st) = store {
            if let Some(db_hits) = st.get_retailer_snippets(&cache_key, RETAILER_FRESH_TTL_SECONDS) {
                if !db_hits.is_empty() {
                    insert_web_search_cache(cache_key.clone(), db_hits.clone());
                    return (db_hits, None);
                }
            }
        }
    }

    let Ok(_permit) = semaphore.clone().acquire_owned().await else {
        return (Vec::new(), Some("Search semaphore closed".to_string()));
    };

    let rem = stage_deadline.saturating_duration_since(Instant::now()).as_secs_f64();
    if rem < 1.5 {
        if use_cache {
            if let Some(ref st) = store {
                if let Some(stale) = st.get_retailer_snippets(&cache_key, RETAILER_STALE_MAX_SECONDS) {
                    if !stale.is_empty() {
                        return (stale, None);
                    }
                }
            }
        }
        return (
            Vec::new(),
            Some("Online retailer search stage budget reached".to_string()),
        );
    }

    let api_hits = search_via_configured_api(query, cfg, http, Some(comp), location).await;
    if !api_hits.is_empty() {
        let filtered: Vec<_> = api_hits
            .into_iter()
            .filter(|h| h.get("url").is_some_and(|u| !u.is_empty() && !is_ad_url(u)))
            .collect();
        if use_cache && !filtered.is_empty() {
            insert_web_search_cache(cache_key.clone(), filtered.clone());
            if let Some(ref st) = store {
                st.save_retailer_snippets(&cache_key, query, country_code, &filtered);
            }
        }
        return (filtered, None);
    }

    let mut free_err = None;
    let mut free_hits = Vec::new();
    if rem >= 2.2 {
        match free_keyless_web_search(query, http, (rem - 0.3).clamp(2.0, 5.0)).await {
            Ok(h) => free_hits = h,
            Err(e) => free_err = Some(e),
        }
    } else {
        free_err = Some("Online retailer search stage budget reached".to_string());
    }

    if !free_hits.is_empty() {
        if use_cache {
            insert_web_search_cache(cache_key.clone(), free_hits.clone());
            if let Some(ref st) = store {
                st.save_retailer_snippets(&cache_key, query, country_code, &free_hits);
            }
        }
        return (free_hits, None);
    }

    if use_cache {
        if let Some(ref st) = store {
            if let Some(stale) = st.get_retailer_snippets(&cache_key, RETAILER_STALE_MAX_SECONDS) {
                if !stale.is_empty() {
                    insert_web_search_cache(cache_key.clone(), stale.clone());
                    return (stale, None);
                }
            }
        }
    }

    (Vec::new(), free_err)
}

fn median_i64(sorted: &[i64]) -> i64 {
    let n = sorted.len();
    if n == 0 {
        return 0;
    }
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        ((sorted[n / 2 - 1] + sorted[n / 2]) as f64 / 2.0).round_ties_even() as i64
    }
}

fn is_installed_cost_blog_url(url_str: &str) -> bool {
    let host = Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
        .to_lowercase();
    let clean_host = host.strip_prefix("www.").unwrap_or(&host);
    INSTALLED_COST_BLOG_DOMAINS
        .iter()
        .any(|d| clean_host == *d || clean_host.ends_with(&format!(".{d}")))
}

fn is_installed_or_unit_mismatch_context(
    local_ctx_low: &str,
    category: &str,
    unit: &str,
) -> bool {
    let allow_installed_service = matches!(category, "permits_approvals" | "debris_waste");
    if !allow_installed_service {
        let installed_markers = [
            "installed",
            "including labor",
            "with labor",
            "labor and material",
            "labor & material",
            "professional installation",
            "average total cost",
            "whole house",
            "total project cost",
            "turnkey",
        ];
        if installed_markers.iter().any(|k| local_ctx_low.contains(k)) {
            return true;
        }
    }

    let u = unit.trim().to_ascii_lowercase();
    let is_per_sqft_unit = u.contains("sqft") || u == "sq_ft" || u == "sf";
    if is_per_sqft_unit {
        let mismatch_units = [
            "per roofing square",
            "per ton",
            "per cubic yard",
            "per cu yd",
            "per pallet",
            "per truckload",
            "per project",
            "per room",
            "total cost",
        ];
        if mismatch_units.iter().any(|k| local_ctx_low.contains(k)) {
            return true;
        }
        // Reject roofing-square quotes ("per square" = 100 sq ft) without rejecting
        // valid "per square foot" / "per square feet" / "per square meter" quotes.
        let mut search_from = 0usize;
        while let Some(rel) = local_ctx_low[search_from..].find("per square") {
            let after_idx = search_from + rel + "per square".len();
            let rest = local_ctx_low[after_idx..].trim_start();
            let is_area_unit_phrase = rest.starts_with("foot")
                || rest.starts_with("feet")
                || rest.starts_with("ft")
                || rest.starts_with("meter")
                || rest.starts_with("metre")
                || rest.starts_with("yard")
                || rest.starts_with("yd")
                || rest.starts_with("m ")
                || rest == "m";
            if !is_area_unit_phrase {
                return true;
            }
            search_from = after_idx;
        }
    } else if matches!(u.as_str(), "cu_yd" | "cy" | "yd3") {
        if local_ctx_low.contains("per sq ft")
            || local_ctx_low.contains("per square foot")
            || local_ctx_low.contains("/sq ft")
            || local_ctx_low.contains("per bag")
        {
            return true;
        }
    } else if u == "roof_square"
        && (local_ctx_low.contains("per sq ft")
            || local_ctx_low.contains("per square foot")
            || local_ctx_low.contains("/sq ft")
            || local_ctx_low.contains("per bundle"))
    {
        return true;
    }

    false
}

pub fn extract_retailer_quotes_from_snippets(
    snippets: &[HashMap<String, String>],
    baseline_cents: i64,
) -> Vec<RetailerQuote> {
    extract_retailer_quotes_from_snippets_for_component(snippets, baseline_cents, "", "")
}

pub fn extract_retailer_quotes_from_snippets_for_component(
    snippets: &[HashMap<String, String>],
    baseline_cents: i64,
    category: &str,
    unit: &str,
) -> Vec<RetailerQuote> {
    static PRICE_RE: OnceLock<Regex> = OnceLock::new();
    let price_re = PRICE_RE.get_or_init(|| Regex::new(r"\$\s*([0-9]{1,5}(?:,[0-9]{3})*(?:\.[0-9]{1,2})?)").unwrap());

    let low_bound = ((baseline_cents as f64) * 0.45).round_ties_even().max(50.0) as i64;
    let high_bound = ((baseline_cents as f64) * 2.25).round_ties_even().max((low_bound + 200) as f64) as i64;
    let allow_blog_guides = matches!(category, "permits_approvals" | "debris_waste");

    let mut raw_hits: Vec<(i64, String, String, String)> = Vec::new();
    let mut seen_keys: HashSet<(i64, String)> = HashSet::new();

    for entry in snippets {
        let url = entry.get("url").map(String::as_str).unwrap_or("");
        if is_ad_url(url) {
            continue;
        }
        if !allow_blog_guides && is_installed_cost_blog_url(url) {
            continue;
        }
        let title = entry.get("title").map(String::as_str).unwrap_or("");
        let snippet = entry.get("snippet").map(String::as_str).unwrap_or("");
        let retailer = label_retailer(url);
        let blob = format!("{title} {snippet}");
        let blob_low = blob.to_ascii_lowercase();

        for caps in price_re.captures_iter(&blob) {
            let Some(full_match) = caps.get(0) else {
                continue;
            };
            let raw_num = caps[1].replace(',', "");
            let Ok(usd_val) = raw_num.parse::<f64>() else {
                continue;
            };
            let cents = (usd_val * 100.0).round_ties_even() as i64;
            if cents < low_bound || cents > high_bound {
                continue;
            }
            let ctx_start = blob_low
                .floor_char_boundary(full_match.start().saturating_sub(45));
            let ctx_end = blob_low
                .ceil_char_boundary((full_match.end() + 45).min(blob_low.len()));
            let local_ctx = &blob_low[ctx_start..ctx_end];
            if is_installed_or_unit_mismatch_context(local_ctx, category, unit) {
                continue;
            }
            if seen_keys.insert((cents, retailer.clone())) {
                let title_clip: String = if title.is_empty() {
                    retailer.clone()
                } else {
                    title.chars().take(110).collect()
                };
                raw_hits.push((cents, retailer.clone(), title_clip, url.to_string()));
            }
        }
    }

    if raw_hits.is_empty() {
        return Vec::new();
    }

    raw_hits.sort_by_key(|h| h.0);
    let all_cents: Vec<i64> = raw_hits.iter().map(|h| h.0).collect();
    let median_cents = median_i64(&all_cents);
    let lo_thresh = ((median_cents as f64) * 0.92) as i64;
    let hi_thresh = ((median_cents as f64) * 1.08) as i64;

    raw_hits
        .into_iter()
        .take(8)
        .map(|(cents, retailer, title, url)| {
            let tier = if cents < lo_thresh {
                TierKey::Low
            } else if cents > hi_thresh {
                TierKey::High
            } else {
                TierKey::Medium
            };
            RetailerQuote {
                retailer,
                title,
                price_usd: round_dp((cents as f64) / 100.0, 2),
                url: if url.is_empty() { None } else { Some(url) },
                tier,
            }
        })
        .collect()
}

fn percentile_i64(sorted: &[i64], pct: f64) -> i64 {
    let n = sorted.len();
    if n == 0 {
        return 0;
    }
    if n == 1 {
        return sorted[0];
    }
    let pos = pct.clamp(0.0, 1.0) * ((n - 1) as f64);
    let lo_idx = pos.floor() as usize;
    let hi_idx = pos.ceil() as usize;
    if lo_idx == hi_idx {
        sorted[lo_idx]
    } else {
        let frac = pos - (lo_idx as f64);
        let interp = (sorted[lo_idx] as f64) * (1.0 - frac) + (sorted[hi_idx] as f64) * frac;
        interp.round_ties_even() as i64
    }
}

pub fn compute_tier_cents_from_quotes(quotes: &[RetailerQuote], category: &str) -> (i64, i64, i64) {
    let mut prices: Vec<i64> = quotes
        .iter()
        .map(|q| (q.price_usd * 100.0).round_ties_even().max(1.0) as i64)
        .collect();
    prices.sort_unstable();
    let (low_f, high_f) = category_tier_spreads(category);

    let (mut low, med, mut high) = if prices.len() >= 5 {
        // Use trimmed 20th/80th percentiles instead of raw untrimmed min/max when 5+ quotes
        // exist so extreme outliers never blow out Economy (Low) or Premium (High) tiers.
        let m = median_i64(&prices);
        let p20 = percentile_i64(&prices, 0.20);
        let p80 = percentile_i64(&prices, 0.80);
        let lo = p20.min(((m as f64) * 0.94).round_ties_even() as i64);
        let hi = p80.max(((m as f64) * 1.08).round_ties_even() as i64);
        (lo, m, hi)
    } else if prices.len() >= 3 {
        let m = median_i64(&prices);
        let lo = prices[0].min(((m as f64) * 0.94).round_ties_even() as i64);
        let hi = (*prices.last().unwrap_or(&m)).max(((m as f64) * 1.08).round_ties_even() as i64);
        (lo, m, hi)
    } else if prices.len() == 2 {
        let lo = prices[0];
        let hi = prices[1];
        let m = (((lo + hi) as f64) / 2.0).round_ties_even().max(lo as f64) as i64;
        (lo, m, hi)
    } else {
        let m = prices[0];
        let lo = ((m as f64) * low_f).round_ties_even().max(1.0) as i64;
        let hi = ((m as f64) * high_f).round_ties_even().max(m as f64) as i64;
        (lo, m, hi)
    };

    // Guardrail clamps relative to median using calibrated category spreads so a noisy web
    // snippet can never inflate High tier beyond realistic architectural-grade bounds, while
    // preserving legitimate small-sample retailer low/high spreads (e.g. economy vs. premium cedar).
    let (low_guard_mult, high_guard_mult) = if prices.len() >= 5 {
        (0.80, 1.18)
    } else {
        (0.78, 1.25)
    };
    let min_allowed_low = ((med as f64) * (low_f * low_guard_mult)).round_ties_even().max(1.0) as i64;
    let max_allowed_high = ((med as f64) * (high_f * high_guard_mult)).round_ties_even().max(med as f64) as i64;
    low = low.max(min_allowed_low);
    high = high.min(max_allowed_high);

    if low >= med {
        low = ((med as f64) * low_f).round_ties_even().max(1.0) as i64;
    }
    if high <= med {
        high = ((med as f64) * high_f).round_ties_even().max(med as f64) as i64;
    }
    (low.min(med), med, high.max(med))
}

#[allow(clippy::too_many_arguments)]
async fn synthesize_tier_prices_with_ai(
    components: &[ExtractedComponentSpec],
    snippets_by_idx: &HashMap<usize, Vec<HashMap<String, String>>>,
    baselines_by_idx: &HashMap<usize, i64>,
    ai_provider: &str,
    search_model: &str,
    ai_api_key: &str,
    ai_base_url: &str,
    settings: &Settings,
    location: Option<&LocationResponse>,
) -> HashMap<usize, (i64, i64, i64, Option<String>)> {
    if snippets_by_idx.is_empty() || search_model.is_empty() {
        return HashMap::new();
    }

    let mut batch_items = Vec::new();
    for (idx, snippets) in snippets_by_idx {
        if snippets.is_empty() {
            continue;
        }
        let comp = &components[*idx];
        let compact_snippets: Vec<Value> = snippets
            .iter()
            .take(4)
            .map(|s| {
                json!({
                    "retailer": label_retailer(s.get("url").map(String::as_str).unwrap_or("")),
                    "title": s.get("title").map(String::as_str).unwrap_or("").chars().take(95).collect::<String>(),
                    "snippet": s.get("snippet").map(String::as_str).unwrap_or("").chars().take(190).collect::<String>(),
                })
            })
            .collect();
        batch_items.push(json!({
            "index": idx,
            "component": comp.name,
            "unit": comp.unit,
            "category": comp.category,
            "snippets": compact_snippets,
        }));
    }
    if batch_items.is_empty() {
        return HashMap::new();
    }
    batch_items.truncate(8);

    let loc_context = location
        .map(|l| {
            format!(
                "Property Location: {} ({}, currency {}). Convert any regional material quotes to equivalent USD base unit prices.\n",
                l.display_name, l.country_code, l.currency_code
            )
        })
        .unwrap_or_default();
    let prompt = format!(
        "You are a construction estimator extracting unit material prices from Home Depot, Lowe's, Menards, and regional supplier web search snippets.\n\
         {loc_context}\
         For each item below, inspect its snippets and return strict JSON:\n\
         {{\"prices\": [{{\"index\": 0, \"low_unit_usd\": 3.85, \"medium_unit_usd\": 5.48, \"high_unit_usd\": 7.95, \"retailer\": \"Home Depot / Lowe's\"}}]}}\n\
         Rules:\n\
         - Prices MUST be per the exact requested unit (never pallet/bulk/installed totals unless unit is system).\n\
         - low_unit_usd = economy/builder-grade, medium_unit_usd = standard retail, high_unit_usd = premium/architectural.\n\
         - Require 0 < low_unit_usd <= medium_unit_usd <= high_unit_usd.\n\
         - Omit items whose snippets contain no credible unit price.\n\nItems:\n{}",
        serde_json::to_string(&batch_items).unwrap_or_default()
    );

    let provider = if ai_provider.trim().is_empty() {
        "ollama".to_string()
    } else {
        ai_provider.trim().to_lowercase()
    };

    let Ok(http) = Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(18))
        .build()
    else {
        return HashMap::new();
    };

    let cpu_threads = (std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        / 2)
    .max(2);

    let raw_text = match provider.as_str() {
        "ollama" => {
            let base = if ai_base_url.trim().is_empty() {
                settings.ollama_base_url.trim_end_matches('/')
            } else {
                ai_base_url.trim_end_matches('/')
            };
            let mut payload = json!({
                "model": search_model,
                "stream": false,
                "keep_alive": "2m",
                "format": "json",
                "think": false,
                "options": {
                    "num_ctx": 2048,
                    "num_predict": 320,
                    "num_thread": cpu_threads,
                    "temperature": 0.05
                },
                "messages": [{"role": "user", "content": prompt}]
            });
            let mut resp = http.post(format!("{base}/api/chat")).json(&payload).send().await;
            if let Ok(ref r) = resp {
                if r.status().as_u16() == 400 {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.remove("think");
                    }
                    resp = http.post(format!("{base}/api/chat")).json(&payload).send().await;
                }
            }
            match resp {
                Ok(r) if r.status().as_u16() == 200 => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v.pointer("/message/content").and_then(|c| c.as_str()).map(str::to_string))
                    .unwrap_or_default(),
                _ => String::new(),
            }
        }
        "openai" if !ai_api_key.trim().is_empty() => {
            let base = if ai_base_url.trim().is_empty() {
                "https://api.openai.com"
            } else {
                ai_base_url.trim_end_matches('/')
            };
            match http
                .post(format!("{base}/v1/chat/completions"))
                .header("Authorization", format!("Bearer {}", ai_api_key.trim()))
                .json(&json!({
                    "model": search_model,
                    "response_format": {"type": "json_object"},
                    "messages": [{"role": "user", "content": prompt}]
                }))
                .send()
                .await
            {
                Ok(r) if r.status().as_u16() == 200 => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v.pointer("/choices/0/message/content").and_then(|c| c.as_str()).map(str::to_string))
                    .unwrap_or_default(),
                _ => String::new(),
            }
        }
        "gemini" if !ai_api_key.trim().is_empty() => {
            let base = if ai_base_url.trim().is_empty() {
                "https://generativelanguage.googleapis.com"
            } else {
                ai_base_url.trim_end_matches('/')
            };
            match http
                .post(format!("{base}/v1beta/models/{search_model}:generateContent"))
                .header("x-goog-api-key", ai_api_key.trim())
                .json(&json!({
                    "contents": [{"parts": [{"text": prompt}]}],
                    "generationConfig": {"responseMimeType": "application/json"}
                }))
                .send()
                .await
            {
                Ok(r) if r.status().as_u16() == 200 => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| {
                        v.pointer("/candidates/0/content/parts")
                            .and_then(|p| p.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                    })
                    .unwrap_or_default(),
                _ => String::new(),
            }
        }
        "anthropic" if !ai_api_key.trim().is_empty() => {
            let base = if ai_base_url.trim().is_empty() {
                "https://api.anthropic.com"
            } else {
                ai_base_url.trim_end_matches('/')
            };
            match http
                .post(format!("{base}/v1/messages"))
                .header("x-api-key", ai_api_key.trim())
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": search_model,
                    "max_tokens": 1024,
                    "messages": [{"role": "user", "content": prompt}]
                }))
                .send()
                .await
            {
                Ok(r) if r.status().as_u16() == 200 => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| {
                        v.get("content")
                            .and_then(|c| c.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                                    .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                    })
                    .unwrap_or_default(),
                _ => String::new(),
            }
        }
        _ => String::new(),
    };

    let (Some(start), Some(end)) = (raw_text.find('{'), raw_text.rfind('}')) else {
        return HashMap::new();
    };
    if end <= start {
        return HashMap::new();
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_text[start..=end]) else {
        return HashMap::new();
    };
    let Some(rows) = parsed.get("prices").and_then(|v| v.as_array()) else {
        return HashMap::new();
    };

    let mut validated = HashMap::new();
    for row in rows {
        let Some(idx) = row.get("index").and_then(|v| v.as_u64()).map(|v| v as usize) else {
            continue;
        };
        let Some(&baseline) = baselines_by_idx.get(&idx) else {
            continue;
        };
        let (Some(lo_f), Some(med_f), Some(hi_f)) = (
            row.get("low_unit_usd").and_then(|v| v.as_f64()),
            row.get("medium_unit_usd").and_then(|v| v.as_f64()),
            row.get("high_unit_usd").and_then(|v| v.as_f64()),
        ) else {
            continue;
        };
        let lo_bound = ((baseline as f64) * 0.45).round_ties_even().max(50.0) as i64;
        let hi_bound = ((baseline as f64) * 2.25).round_ties_even().max((lo_bound + 200) as f64) as i64;
        let mut lo_c = (lo_f * 100.0).round_ties_even() as i64;
        let med_c = (med_f * 100.0).round_ties_even() as i64;
        let mut hi_c = (hi_f * 100.0).round_ties_even() as i64;
        if med_c < lo_bound || med_c > hi_bound {
            continue;
        }
        lo_c = lo_c.min(med_c).max(lo_bound);
        hi_c = hi_c.max(med_c).min(hi_bound);
        let note = row
            .get("retailer")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        validated.insert(idx, (lo_c, med_c, hi_c, note));
    }
    validated
}

async fn probe_live_web_reachable(http: &Client) -> (bool, Option<String>) {
    match http
        .get(BING_PROBE_ENDPOINT)
        .query(&[("q", "construction"), ("format", "rss")])
        .timeout(Duration::from_secs(3))
        .send()
        .await
    {
        Ok(resp) => (resp.status().as_u16() < 500, None),
        Err(exc) => (false, Some(format!("Outbound web search blocked/unreachable: {exc}"))),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn price_components_and_labor(
    components: &[ExtractedComponentSpec],
    labor_hints: &[ExtractedLaborHint],
    allow_live_pricing: bool,
    settings: Option<&Settings>,
    bls_client: Option<&Client>,
    web_client: Option<&Client>,
    use_bls_cache: bool,
    location: Option<&LocationResponse>,
    ai_provider: &str,
    search_model: Option<&str>,
    ai_api_key: &str,
    ai_base_url: &str,
    enable_ai_price_synthesis: bool,
) -> (Vec<PricedMaterial>, Vec<PricedLabor>) {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };

    let mut bls_data = HashMap::new();
    let mut bls_err = Some("Live pricing disabled by request".to_string());
    if allow_live_pricing {
        let (bd, be) = fetch_bls_series(Some(cfg), bls_client, use_bls_cache).await;
        bls_data = bd;
        bls_err = be;
    }

    let cc = location.map(|l| l.country_code.as_str()).unwrap_or("US");
    let (_cur_year, year_esc) = compute_year_escalation_factor(cc, None);

    let mut baselines_by_idx = HashMap::with_capacity(components.len());
    let mut meta_by_idx = HashMap::with_capacity(components.len());
    for (idx, comp) in components.iter().enumerate() {
        let (raw_base_c, sid, ppi) = baseline_cents_for_component(comp);
        let base_c = ((raw_base_c as f64) * year_esc).round_ties_even().max(1.0) as i64;
        baselines_by_idx.insert(idx, base_c);
        meta_by_idx.insert(idx, (base_c, sid, ppi));
    }

    let mut snippets_by_idx: HashMap<usize, Vec<HashMap<String, String>>> = HashMap::new();
    let mut quotes_by_idx: HashMap<usize, Vec<RetailerQuote>> = HashMap::new();
    let mut onebuild_by_idx: HashMap<usize, (i64, String, String)> = HashMap::new();
    let mut web_err_by_idx: HashMap<usize, Option<String>> = HashMap::new();
    let mut ai_prices_by_idx: HashMap<usize, (i64, i64, i64, Option<String>)> = HashMap::new();

    if allow_live_pricing && !components.is_empty() {
        let owned_web;
        let http_web = match web_client {
            Some(c) => c,
            None => {
                owned_web = Client::builder()
                    .timeout(Duration::from_secs(5))
                    .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) BuilderCostEstimator/1.0")
                    .build()
                    .unwrap_or_else(|_| Client::new());
                &owned_web
            }
        };

        let has_paid_pricing_api =
            has_configured_commercial_search(cfg) || !cfg.onebuild_api_key.trim().is_empty();
        let (web_ok, probe_err) = if has_paid_pricing_api {
            (true, None)
        } else {
            probe_live_web_reachable(http_web).await
        };

        if !web_ok {
            for idx in 0..components.len() {
                web_err_by_idx.insert(idx, probe_err.clone());
            }
        } else {
            let budget_secs = if has_paid_pricing_api { 18.0 } else { 14.0 };
            let stage_deadline = Instant::now() + Duration::from_secs_f64(budget_secs);
            let sem = Arc::new(Semaphore::new(if has_paid_pricing_api { 8 } else { 6 }));

            let mut set = JoinSet::new();
            for (idx, comp) in components.iter().enumerate() {
                let comp_c = comp.clone();
                let loc_c = location.cloned();
                let cfg_c = cfg.clone();
                let http_c = http_web.clone();
                let sem_c = sem.clone();
                let baseline_c = baselines_by_idx[&idx];
                set.spawn(async move {
                    if !cfg_c.onebuild_api_key.trim().is_empty() {
                        if let Some(ob_hit) = lookup_onebuild_unit_cost(
                            &comp_c,
                            loc_c.as_ref(),
                            &cfg_c,
                            &http_c,
                            baseline_c,
                        )
                        .await
                        {
                            return (idx, Some(ob_hit), Vec::new(), Vec::new(), None);
                        }
                    }
                    let query = build_retailer_search_query(&comp_c, loc_c.as_ref());
                    let country_code = loc_c
                        .as_ref()
                        .map(|l| l.country_code.as_str())
                        .unwrap_or("US");
                    let (snippets, err) = search_web_snippets(
                        &query,
                        &cfg_c,
                        &sem_c,
                        &http_c,
                        use_bls_cache,
                        country_code,
                        &comp_c,
                        loc_c.as_ref(),
                        stage_deadline,
                    )
                    .await;
                    let quotes = extract_retailer_quotes_from_snippets_for_component(
                        &snippets,
                        baseline_c,
                        &comp_c.category,
                        &comp_c.unit,
                    );
                    (idx, None, snippets, quotes, err)
                });
            }

            let wait_dur = stage_deadline.saturating_duration_since(Instant::now())
                + Duration::from_millis(500);
            let _ = tokio::time::timeout(wait_dur, async {
                while let Some(res) = set.join_next().await {
                    if let Ok((idx, ob_hit, snippets, quotes, err)) = res {
                        if let Some(hit) = ob_hit {
                            onebuild_by_idx.insert(idx, hit);
                        } else {
                            snippets_by_idx.insert(idx, snippets);
                            web_err_by_idx.insert(idx, err);
                            quotes_by_idx.insert(idx, quotes);
                        }
                    }
                }
            })
            .await;

            let det_live_hits = quotes_by_idx.values().filter(|q| !q.is_empty()).count();
            let should_run_ai_synth = enable_ai_price_synthesis
                && search_model.is_some_and(|m| !m.is_empty())
                && snippets_by_idx.values().any(|s| !s.is_empty())
                && (ai_provider != "ollama" || det_live_hits < 2);

            if should_run_ai_synth {
                if let Some(s_model) = search_model {
                    ai_prices_by_idx = synthesize_tier_prices_with_ai(
                        components,
                        &snippets_by_idx,
                        &baselines_by_idx,
                        ai_provider,
                        s_model,
                        ai_api_key,
                        ai_base_url,
                        cfg,
                        location,
                    )
                    .await;
                }
            }
        }
    }

    let source_lookup = bls_source_map()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    let mut priced_materials = Vec::with_capacity(components.len());
    for (idx, comp) in components.iter().enumerate() {
        let (baseline_cents, series_id, ppi_ref) = meta_by_idx[&idx];
        let (low_f, high_f) = category_tier_spreads(&comp.category);
        let quotes = quotes_by_idx.get(&idx).cloned().unwrap_or_default();
        let onebuild_hit = onebuild_by_idx.get(&idx).cloned();
        let ai_hit = ai_prices_by_idx.get(&idx).cloned();
        let snippets = snippets_by_idx.get(&idx).cloned().unwrap_or_default();

        if allow_live_pricing {
            if let Some((ob_cents, ob_src, ob_url)) = onebuild_hit {
                priced_materials.push(PricedMaterial {
                    name: comp.name.clone(),
                    category: comp.category.clone(),
                    specification: comp.specification.clone(),
                    quantity: comp.quantity,
                    unit: comp.unit.clone(),
                    base_unit_cost_cents: ob_cents.max(1),
                    pricing_source: PricingSource::LiveApi,
                    source_name: ob_src,
                    source_url: Some(ob_url),
                    fallback_reason: None,
                    low_unit_cost_cents: Some(((ob_cents as f64) * low_f).round_ties_even().max(1.0) as i64),
                    high_unit_cost_cents: Some(
                        ((ob_cents as f64) * high_f).round_ties_even().max(ob_cents as f64) as i64,
                    ),
                    retailer_quotes: Vec::new(),
                    search_model_used: None,
                    static_baseline_cents: baseline_cents,
                });
                continue;
            }

            if !quotes.is_empty() || ai_hit.is_some() {
                if let Some((mut lo_c, mut med_c, mut hi_c, retailer_note)) = ai_hit {
                    if !quotes.is_empty() {
                        let (q_lo, q_med, q_hi) =
                            compute_tier_cents_from_quotes(&quotes, &comp.category);
                        lo_c = lo_c.min(q_lo);
                        hi_c = hi_c.max(q_hi);
                        med_c = (((med_c + q_med) as f64) / 2.0)
                            .round_ties_even()
                            .clamp(lo_c as f64, hi_c as f64) as i64;
                    }
                    let primary_url = quotes
                        .first()
                        .and_then(|q| q.url.clone())
                        .or_else(|| snippets.first().and_then(|s| s.get("url").cloned()));
                    let names: BTreeSet<&str> =
                        quotes.iter().map(|q| q.retailer.as_str()).collect();
                    let label = retailer_note.unwrap_or_else(|| {
                        let joined: Vec<&str> = names.into_iter().take(3).collect();
                        if joined.is_empty() {
                            "Online Retailers".to_string()
                        } else {
                            joined.join(", ")
                        }
                    });
                    priced_materials.push(PricedMaterial {
                        name: comp.name.clone(),
                        category: comp.category.clone(),
                        specification: comp.specification.clone(),
                        quantity: comp.quantity,
                        unit: comp.unit.clone(),
                        base_unit_cost_cents: med_c.max(1),
                        pricing_source: PricingSource::LiveWeb,
                        source_name: format!("Live Retailer Search ({label})"),
                        source_url: primary_url,
                        fallback_reason: None,
                        low_unit_cost_cents: Some(lo_c.max(1)),
                        high_unit_cost_cents: Some(hi_c.max(med_c)),
                        retailer_quotes: quotes,
                        search_model_used: search_model.map(str::to_string),
                        static_baseline_cents: baseline_cents,
                    });
                    continue;
                }

                let (lo_c, med_c, hi_c) = compute_tier_cents_from_quotes(&quotes, &comp.category);
                let names: BTreeSet<&str> = quotes.iter().map(|q| q.retailer.as_str()).collect();
                let joined: Vec<&str> = names.into_iter().take(3).collect();
                let label = if joined.is_empty() {
                    "Online Retailers".to_string()
                } else {
                    joined.join(", ")
                };
                let primary_url = quotes
                    .first()
                    .and_then(|q| q.url.clone())
                    .or_else(|| snippets.first().and_then(|s| s.get("url").cloned()));
                priced_materials.push(PricedMaterial {
                    name: comp.name.clone(),
                    category: comp.category.clone(),
                    specification: comp.specification.clone(),
                    quantity: comp.quantity,
                    unit: comp.unit.clone(),
                    base_unit_cost_cents: med_c.max(1),
                    pricing_source: PricingSource::LiveWeb,
                    source_name: format!("Live Retailer Search ({label})"),
                    source_url: primary_url,
                    fallback_reason: None,
                    low_unit_cost_cents: Some(lo_c.max(1)),
                    high_unit_cost_cents: Some(hi_c.max(med_c)),
                    retailer_quotes: quotes,
                    search_model_used: if !ai_prices_by_idx.is_empty() {
                        search_model.map(str::to_string)
                    } else {
                        None
                    },
                    static_baseline_cents: baseline_cents,
                });
                continue;
            }

            if let Some((latest_ppi, period_label)) = bls_data.get(series_id) {
                let ratio = (latest_ppi / ppi_ref.max(1.0)).clamp(0.65, 1.85);
                let adj_cents = ((baseline_cents as f64) * ratio).round_ties_even().max(1.0) as i64;
                let macro_src = source_lookup
                    .get(series_id)
                    .map(String::as_str)
                    .unwrap_or("US BLS Public API");
                let macro_url = if macro_src.contains("FRED") {
                    format!("https://fred.stlouisfed.org/series/{series_id}")
                } else if macro_src.contains("Census") {
                    "https://www.census.gov/construction/nrc/".to_string()
                } else {
                    format!("{BLS_ENDPOINT}{series_id}")
                };
                priced_materials.push(PricedMaterial {
                    name: comp.name.clone(),
                    category: comp.category.clone(),
                    specification: comp.specification.clone(),
                    quantity: comp.quantity,
                    unit: comp.unit.clone(),
                    base_unit_cost_cents: adj_cents,
                    pricing_source: PricingSource::LiveApi,
                    source_name: format!("{macro_src} ({series_id}, {period_label})").trim().to_string(),
                    source_url: Some(macro_url),
                    fallback_reason: None,
                    low_unit_cost_cents: Some(((adj_cents as f64) * low_f).round_ties_even().max(1.0) as i64),
                    high_unit_cost_cents: Some(
                        ((adj_cents as f64) * high_f).round_ties_even().max(adj_cents as f64) as i64,
                    ),
                    retailer_quotes: Vec::new(),
                    search_model_used: if !ai_prices_by_idx.is_empty() {
                        search_model.map(str::to_string)
                    } else {
                        None
                    },
                    static_baseline_cents: baseline_cents,
                });
                continue;
            }
        }

        let mut effective_baseline = baseline_cents;
        let mut effective_low_f = low_f;
        let mut effective_high_f = high_f;
        let mut source_label = "BuilderCost Calibrated Baseline".to_string();
        if cfg.enable_continuous_rl {
            if let Ok(rl) = get_rl_engine(Some(cfg)) {
                if let Some(rl_cal) =
                    rl.get_calibrated_unit_baseline(cc, &comp.category, &comp.unit, baseline_cents)
                {
                    effective_baseline = rl_cal.adjusted_cents;
                    if let Some(lf) = rl_cal.low_factor {
                        effective_low_f = lf;
                    }
                    if let Some(hf) = rl_cal.high_factor {
                        effective_high_f = hf;
                    }
                    source_label = format!(
                        "BuilderCost RL-Calibrated Baseline ({}, n={})",
                        rl_cal.source_scope, rl_cal.sample_count
                    );
                }
            }
        }

        let web_note = web_err_by_idx.get(&idx).and_then(|o| o.clone()).or_else(|| {
            if allow_live_pricing {
                Some("No in-bounds retail unit price found in Home Depot/Lowe's search snippets".to_string())
            } else {
                None
            }
        });
        let reason_parts: Vec<String> = [bls_err.clone(), web_note]
            .into_iter()
            .flatten()
            .collect();
        let reason = if reason_parts.is_empty() {
            "Live lookup unavailable".to_string()
        } else {
            reason_parts.join("; ")
        };

        priced_materials.push(PricedMaterial {
            name: comp.name.clone(),
            category: comp.category.clone(),
            specification: comp.specification.clone(),
            quantity: comp.quantity,
            unit: comp.unit.clone(),
            base_unit_cost_cents: effective_baseline.max(1),
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: source_label,
            source_url: None,
            fallback_reason: Some(reason),
            low_unit_cost_cents: Some(
                ((effective_baseline as f64) * effective_low_f)
                    .round_ties_even()
                    .max(1.0) as i64,
            ),
            high_unit_cost_cents: Some(
                ((effective_baseline as f64) * effective_high_f)
                    .round_ties_even()
                    .max(effective_baseline as f64) as i64,
            ),
            retailer_quotes: Vec::new(),
            search_model_used: None,
            static_baseline_cents: baseline_cents,
        });
    }

    let mut priced_labor = Vec::with_capacity(labor_hints.len());
    for hint in labor_hints {
        let (raw_default_cents, series_id, factor) = baseline_for_trade(&hint.trade);
        let default_cents = ((raw_default_cents as f64) * year_esc).round_ties_even().max(1.0) as i64;
        let resolved_sid = if bls_data.contains_key(series_id) {
            Some(series_id)
        } else if bls_data.contains_key("CES2000000003") {
            Some("CES2000000003")
        } else {
            None
        };

        if allow_live_pricing {
            if let Some(rsid) = resolved_sid {
                if let Some((hourly_usd, period_label)) = bls_data.get(rsid) {
                    let base_cents = (hourly_usd * 100.0 * LABOR_BURDEN_FACTOR * factor)
                        .round_ties_even()
                        .max(1.0) as i64;
                    let macro_src = source_lookup
                        .get(rsid)
                        .map(String::as_str)
                        .unwrap_or("US BLS Public API");
                    let macro_url = if macro_src.contains("FRED") {
                        format!("https://fred.stlouisfed.org/series/{rsid}")
                    } else {
                        format!("{BLS_ENDPOINT}{rsid}")
                    };
                    priced_labor.push(PricedLabor {
                        trade: hint.trade.clone(),
                        hours: hint.hours,
                        base_hourly_rate_cents: base_cents,
                        pricing_source: PricingSource::LiveApi,
                        source_name: format!("{macro_src} Burdened Rate ({rsid}, {period_label})")
                            .trim()
                            .to_string(),
                        source_url: Some(macro_url),
                        fallback_reason: None,
                    });
                    continue;
                }
            }
        }

        priced_labor.push(PricedLabor {
            trade: hint.trade.clone(),
            hours: hint.hours,
            base_hourly_rate_cents: default_cents.max(1),
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "BuilderCost Burdened Trade Labor Baseline".to_string(),
            source_url: None,
            fallback_reason: Some(
                bls_err
                    .clone()
                    .unwrap_or_else(|| "Live BLS/FRED wage lookup unavailable".to_string()),
            ),
        });
    }

    (priced_materials, priced_labor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_extraction_and_consensus_exclude_ads_and_outliers() {
        let mut s1 = HashMap::new();
        s1.insert("url".into(), "https://www.homedepot.com/p/concrete".into());
        s1.insert("title".into(), "Ready Mix Concrete".into());
        s1.insert("snippet".into(), "Price $165.00 per cubic yard".into());

        let mut s2 = HashMap::new();
        s2.insert("url".into(), "https://www.lowes.com/pd/concrete".into());
        s2.insert("title".into(), "Lowe's Concrete".into());
        s2.insert("snippet".into(), "Current cost $195.00 and outlier $9999.00".into());

        let mut ad = HashMap::new();
        ad.insert("url".into(), "https://www.bing.com/aclick?u=spam".into());
        ad.insert("title".into(), "Ad".into());
        ad.insert("snippet".into(), "$150.00".into());

        let quotes = extract_retailer_quotes_from_snippets(&[s1, s2, ad], 18000);
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].retailer, "Home Depot");
        assert_eq!(quotes[1].retailer, "Lowe's");

        let (lo, med, hi) = compute_tier_cents_from_quotes(&quotes, "foundation");
        assert!(lo <= med && med <= hi);
    }

    #[test]
    fn quote_extraction_rejects_installed_blogs_unit_mismatches_and_trims_high_outliers() {
        let mut blog = HashMap::new();
        blog.insert("url".into(), "https://www.homeadvisor.com/cost/insulation".into());
        blog.insert("title".into(), "Insulation Cost".into());
        blog.insert("snippet".into(), "Homeowners spend $4.80 per sq ft".into());

        let mut installed_ctx = HashMap::new();
        installed_ctx.insert("url".into(), "https://www.homedepot.com/c/ab/insulation".into());
        installed_ctx.insert("title".into(), "Insulation Guide".into());
        installed_ctx.insert("snippet".into(), "Average $4.50 per sq ft installed with labor".into());

        let mut mismatch_unit = HashMap::new();
        mismatch_unit.insert("url".into(), "https://www.lowes.com/pd/insulation".into());
        mismatch_unit.insert("title".into(), "Insulation Bulk".into());
        mismatch_unit.insert("snippet".into(), "Bulk price $4.20 per pallet".into());

        let mut clean_retail = HashMap::new();
        clean_retail.insert("url".into(), "https://www.homedepot.com/p/r30-batts".into());
        clean_retail.insert("title".into(), "Owens Corning R-30 Batts".into());
        clean_retail.insert("snippet".into(), "Material retail price $2.35 per square foot".into());

        let mut roofing_sq_mismatch = HashMap::new();
        roofing_sq_mismatch.insert("url".into(), "https://www.menards.com/p/roof-bundle".into());
        roofing_sq_mismatch.insert("title".into(), "Bulk Roofing Square".into());
        roofing_sq_mismatch.insert("snippet".into(), "Material price $4.10 per square (100 sq ft bundle)".into());

        let quotes = extract_retailer_quotes_from_snippets_for_component(
            &[blog, installed_ctx, mismatch_unit, roofing_sq_mismatch, clean_retail],
            240,
            "insulation",
            "sq_ft",
        );
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].retailer, "Home Depot");
        assert!((quotes[0].price_usd - 2.35).abs() < 0.01);

        // Trimmed percentiles + spread guardrail clamp extreme High quote
        let noisy_quotes: Vec<RetailerQuote> = [2.10, 2.30, 2.40, 2.55, 5.20]
            .into_iter()
            .map(|p| RetailerQuote {
                retailer: "Retailer".into(),
                title: "Item".into(),
                price_usd: p,
                url: None,
                tier: TierKey::Medium,
            })
            .collect();
        let (lo, med, hi) = compute_tier_cents_from_quotes(&noisy_quotes, "insulation");
        assert!(lo <= med && med <= hi);
        assert_eq!(med, 240);
        // Must NOT jump to the raw $5.20 outlier (520 cents); clamped near category spread (~1.38*1.12 = 1.54x -> <= 375c)
        assert!(hi <= 380, "High tier should be trimmed/clamped, got {hi}");

        // Dedicated renovation unit baselines for partition framing & patch-and-blend finishes
        assert_eq!(
            resolve_static_baseline_cents(
                "Interior Non-Structural Partition Framing & Structural Patching",
                "framing",
                "partition_sqft"
            ),
            350
        );
        assert_eq!(
            resolve_static_baseline_cents(
                "Renovation Offset: Patch-and-Blend Finishes",
                "interior_finishes",
                "patch_blend_sqft"
            ),
            320
        );
    }

    #[tokio::test]
    async fn offline_pricing_produces_calibrated_baselines_and_burdened_labor() {
        let comps = vec![
            ExtractedComponentSpec {
                name: "Concrete Slab".into(),
                category: "foundation".into(),
                specification: "4000 PSI".into(),
                quantity: 40.0,
                unit: "cu_yd".into(),
            },
            ExtractedComponentSpec {
                name: "Framing Lumber".into(),
                category: "framing".into(),
                specification: "2x6".into(),
                quantity: 1200.0,
                unit: "framing_sqft".into(),
            },
        ];
        let hints = vec![ExtractedLaborHint {
            trade: "Electrical Rough-In".into(),
            hours: 100.0,
        }];
        let (mats, labs) = price_components_and_labor(
            &comps, &hints, false, None, None, None, false, None, "ollama", None, "", "", false,
        )
        .await;
        assert_eq!(mats.len(), 2);
        assert_eq!(labs.len(), 1);
        assert!(mats[0].base_unit_cost_cents > 0);
        assert!(labs[0].base_hourly_rate_cents >= 7000);
    }

    #[test]
    fn web_search_cache_is_bounded_and_evicts_oldest() {
        if let Ok(mut guard) = web_search_cache().lock() {
            guard.clear();
        }
        for i in 0..(WEB_SEARCH_CACHE_MAX_ENTRIES + 40) {
            insert_web_search_cache(format!("free::item_{i}"), Vec::new());
        }
        let len = web_search_cache().lock().unwrap().len();
        assert_eq!(len, WEB_SEARCH_CACHE_MAX_ENTRIES);
        if let Ok(mut guard) = web_search_cache().lock() {
            guard.clear();
        }
    }
}
