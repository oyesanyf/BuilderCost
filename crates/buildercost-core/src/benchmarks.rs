use chrono::{Datelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::estimator::round_dp;
use crate::schemas::{
    BenchmarkComparison, BenchmarkPhaseBreakdown, EstimateTotals, LaborLineItem, LocationResponse,
    MaterialLineItem, existing_structure_label, normalize_existing_structures,
};

pub const BENCHMARK_ANCHOR_YEAR: i32 = 2026;
const SQM_TO_SQFT: f64 = 10.7639;
const US_NATIONAL_BASE_LOW_PSF: f64 = 160.0;
const US_NATIONAL_BASE_MID_PSF: f64 = 192.0;
const US_NATIONAL_BASE_HIGH_PSF: f64 = 240.0;

fn annual_escalation_rate(country_code: &str) -> f64 {
    match country_code.to_ascii_uppercase().as_str() {
        "US" => 0.038,
        "CA" => 0.036,
        "GB" => 0.034,
        "AU" => 0.042,
        "DE" => 0.028,
        "FR" => 0.028,
        "CH" => 0.024,
        "JP" => 0.026,
        "SG" => 0.038,
        "AE" => 0.042,
        "NG" => 0.055,
        "GH" => 0.052,
        "KE" => 0.048,
        "ZA" => 0.045,
        "IN" => 0.050,
        "MX" => 0.046,
        "BR" => 0.048,
        "PH" => 0.045,
        "JM" => 0.045,
        _ => 0.038,
    }
}

pub fn get_current_year(year_override: Option<i32>) -> i32 {
    year_override.unwrap_or_else(|| Utc::now().year())
}

pub fn compute_year_escalation_factor(
    country_code: &str,
    target_year: Option<i32>,
) -> (i32, f64) {
    let yr = get_current_year(target_year);
    let cc = if country_code.trim().is_empty() {
        "US"
    } else {
        country_code
    };
    let rate = annual_escalation_rate(cc);
    let delta_years = (yr - BENCHMARK_ANCHOR_YEAR).clamp(-10, 25);
    let factor = round_dp((1.0 + rate).powi(delta_years), 4);
    (yr, factor)
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegionalBenchmark {
    pub region_key: String,
    pub region_label: String,
    pub country_code: String,
    pub hard_low_psf: f64,
    pub hard_mid_psf: f64,
    pub hard_high_psf: f64,
    pub typical_soft_pct: f64,
    pub mandatory_fire_sprinkler: bool,
    pub benchmark_source: String,
    pub local_cost_drivers: Vec<String>,
}

struct StaticBenchmark {
    region_key: &'static str,
    region_label: &'static str,
    country_code: &'static str,
    hard_low_psf: f64,
    hard_mid_psf: f64,
    hard_high_psf: f64,
    typical_soft_pct: f64,
    mandatory_fire_sprinkler: bool,
    benchmark_source: &'static str,
    local_cost_drivers: &'static [&'static str],
}

impl StaticBenchmark {
    fn to_owned(&self) -> RegionalBenchmark {
        RegionalBenchmark {
            region_key: self.region_key.to_string(),
            region_label: self.region_label.to_string(),
            country_code: self.country_code.to_string(),
            hard_low_psf: self.hard_low_psf,
            hard_mid_psf: self.hard_mid_psf,
            hard_high_psf: self.hard_high_psf,
            typical_soft_pct: self.typical_soft_pct,
            mandatory_fire_sprinkler: self.mandatory_fire_sprinkler,
            benchmark_source: self.benchmark_source.to_string(),
            local_cost_drivers: self
                .local_cost_drivers
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

fn adapt_benchmark_to_year(
    bench: &StaticBenchmark,
    target_year: Option<i32>,
) -> (RegionalBenchmark, i32, f64) {
    let (yr, factor) = compute_year_escalation_factor(bench.country_code, target_year);
    let anchor_str = BENCHMARK_ANCHOR_YEAR.to_string();
    let yr_str = yr.to_string();
    let mut src = bench.benchmark_source.replace(&anchor_str, &yr_str);
    if yr != BENCHMARK_ANCHOR_YEAR && !src.contains(&yr_str) {
        src = format!("{yr} {src}");
    }
    let mut out = bench.to_owned();
    if (factor - 1.0).abs() < f64::EPSILON {
        out.benchmark_source = src;
        return (out, yr, factor);
    }
    out.hard_low_psf = round_dp(bench.hard_low_psf * factor, 1);
    out.hard_mid_psf = round_dp(bench.hard_mid_psf * factor, 1);
    out.hard_high_psf = round_dp(bench.hard_high_psf * factor, 1);
    out.benchmark_source = format!("{src} (escalated {factor:.3}x from {BENCHMARK_ANCHOR_YEAR})");
    (out, yr, factor)
}

const US_METRO_BENCHMARKS: &[(&str, StaticBenchmark)] = &[
    (
        "prince george",
        StaticBenchmark {
            region_key: "us_md_pg",
            region_label: "Prince George's County / DC Suburban MD",
            country_code: "US",
            hard_low_psf: 190.0,
            hard_mid_psf: 222.0,
            hard_high_psf: 250.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB DC-Suburban MD Benchmark",
            local_cost_drivers: &[
                "Mandatory Prince George's County / MD NFPA 13D residential fire sprinkler system",
                "Prince George's DPIE building/grading permits & WSSC public water/sewer connection charges",
                "Maryland-licensed geotechnical soil bearing certification & Chesapeake Bay SWM",
                "DC-metro corridor prevailing skilled trade labor rates",
            ],
        },
    ),
    (
        "lanham",
        StaticBenchmark {
            region_key: "us_md_pg",
            region_label: "Lanham / Prince George's County, MD (DC Corridor)",
            country_code: "US",
            hard_low_psf: 190.0,
            hard_mid_psf: 222.0,
            hard_high_psf: 250.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB DC-Suburban MD Benchmark",
            local_cost_drivers: &[
                "Mandatory Prince George's County / MD NFPA 13D residential fire sprinkler system",
                "Prince George's DPIE building/grading permits & WSSC water/sewer tap charges",
                "Maryland-licensed geotechnical engineer soil certification prior to footings",
                "DC-metro suburban skilled labor & Climate Zone 4A HVAC/energy code",
            ],
        },
    ),
    (
        "glenarden",
        StaticBenchmark {
            region_key: "us_md_pg",
            region_label: "Glenarden / Prince George's County, MD (DC Corridor)",
            country_code: "US",
            hard_low_psf: 190.0,
            hard_mid_psf: 222.0,
            hard_high_psf: 250.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB DC-Suburban MD Benchmark",
            local_cost_drivers: &[
                "Mandatory Prince George's County / MD NFPA 13D residential fire sprinkler system",
                "Prince George's DPIE building/grading permits & WSSC water/sewer tap charges",
                "Maryland-licensed geotechnical soil testing & stormwater management",
            ],
        },
    ),
    (
        "bowie",
        StaticBenchmark {
            region_key: "us_md_pg",
            region_label: "Bowie / Prince George's County, MD",
            country_code: "US",
            hard_low_psf: 190.0,
            hard_mid_psf: 222.0,
            hard_high_psf: 250.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB DC-Suburban MD Benchmark",
            local_cost_drivers: &[
                "Mandatory MD NFPA 13D fire sprinkler",
                "PG DPIE permits & WSSC tap fees",
                "MD geotech & SWM",
            ],
        },
    ),
    (
        "bethesda",
        StaticBenchmark {
            region_key: "us_md_moco",
            region_label: "Bethesda / Montgomery County, MD",
            country_code: "US",
            hard_low_psf: 215.0,
            hard_mid_psf: 255.0,
            hard_high_psf: 315.0,
            typical_soft_pct: 0.18,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Montgomery County MD Benchmark",
            local_cost_drivers: &[
                "Mandatory MD NFPA 13D fire sprinkler",
                "Montgomery DPS permits & WSSC tap",
                "High DC-suburb trade rates",
            ],
        },
    ),
    (
        "silver spring",
        StaticBenchmark {
            region_key: "us_md_moco",
            region_label: "Silver Spring / Montgomery County, MD",
            country_code: "US",
            hard_low_psf: 205.0,
            hard_mid_psf: 240.0,
            hard_high_psf: 285.0,
            typical_soft_pct: 0.17,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Montgomery County MD Benchmark",
            local_cost_drivers: &[
                "Mandatory MD NFPA 13D fire sprinkler",
                "Montgomery DPS permits & WSSC tap",
                "DC-metro labor",
            ],
        },
    ),
    (
        "rockville",
        StaticBenchmark {
            region_key: "us_md_moco",
            region_label: "Rockville / Montgomery County, MD",
            country_code: "US",
            hard_low_psf: 205.0,
            hard_mid_psf: 240.0,
            hard_high_psf: 285.0,
            typical_soft_pct: 0.17,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Montgomery County MD Benchmark",
            local_cost_drivers: &[
                "Mandatory MD NFPA 13D fire sprinkler",
                "Montgomery DPS permits & WSSC tap",
                "DC-metro labor",
            ],
        },
    ),
    (
        "baltimore",
        StaticBenchmark {
            region_key: "us_md_balt",
            region_label: "Baltimore Metro, Maryland",
            country_code: "US",
            hard_low_psf: 180.0,
            hard_mid_psf: 212.0,
            hard_high_psf: 255.0,
            typical_soft_pct: 0.15,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Maryland Benchmark",
            local_cost_drivers: &[
                "Mandatory MD NFPA 13D fire sprinkler",
                "Chesapeake Bay SWM & MD IECC energy code",
                "Mid-Atlantic trade wages",
            ],
        },
    ),
    (
        "washington",
        StaticBenchmark {
            region_key: "us_dc",
            region_label: "Washington, D.C. Metro",
            country_code: "US",
            hard_low_psf: 215.0,
            hard_mid_psf: 255.0,
            hard_high_psf: 310.0,
            typical_soft_pct: 0.18,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Washington DC Benchmark",
            local_cost_drivers: &[
                "Mandatory DC NFPA 13D residential sprinkler",
                "DC DOB permitting & DC Water tap fees",
                "Urban infill logistics",
            ],
        },
    ),
    (
        "san francisco",
        StaticBenchmark {
            region_key: "us_ca_sf",
            region_label: "San Francisco Bay Area, CA",
            country_code: "US",
            hard_low_psf: 275.0,
            hard_mid_psf: 340.0,
            hard_high_psf: 445.0,
            typical_soft_pct: 0.20,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB California Bay Area Benchmark",
            local_cost_drivers: &[
                "Mandatory CA Title 24 solar/all-electric & NFPA 13D sprinklers",
                "High seismic structural engineering",
                "Bay Area union/prevailing labor",
            ],
        },
    ),
    (
        "san jose",
        StaticBenchmark {
            region_key: "us_ca_sj",
            region_label: "Silicon Valley / San Jose, CA",
            country_code: "US",
            hard_low_psf: 270.0,
            hard_mid_psf: 335.0,
            hard_high_psf: 435.0,
            typical_soft_pct: 0.20,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Silicon Valley Benchmark",
            local_cost_drivers: &[
                "CA Title 24 energy & solar mandate",
                "Seismic shear & NFPA 13D sprinkler",
                "Bay Area labor rates",
            ],
        },
    ),
    (
        "los angeles",
        StaticBenchmark {
            region_key: "us_ca_la",
            region_label: "Los Angeles Metro, CA",
            country_code: "US",
            hard_low_psf: 245.0,
            hard_mid_psf: 300.0,
            hard_high_psf: 390.0,
            typical_soft_pct: 0.19,
            mandatory_fire_sprinkler: true,
            benchmark_source: "2026 RSMeans / NAHB Southern California Benchmark",
            local_cost_drivers: &[
                "CA Title 24 solar & NFPA 13D sprinkler",
                "Seismic Zone 4 framing & shear",
                "LADBS permitting & labor",
            ],
        },
    ),
    (
        "new york",
        StaticBenchmark {
            region_key: "us_ny_nyc",
            region_label: "New York City Metro, NY",
            country_code: "US",
            hard_low_psf: 275.0,
            hard_mid_psf: 345.0,
            hard_high_psf: 460.0,
            typical_soft_pct: 0.20,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB New York Metro Benchmark",
            local_cost_drivers: &[
                "NYC DOB expediting & strict urban logistics",
                "High union trade labor rates",
                "Deep frost foundation & energy code",
            ],
        },
    ),
    (
        "boston",
        StaticBenchmark {
            region_key: "us_ma_bos",
            region_label: "Greater Boston, MA",
            country_code: "US",
            hard_low_psf: 225.0,
            hard_mid_psf: 275.0,
            hard_high_psf: 355.0,
            typical_soft_pct: 0.17,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB New England Benchmark",
            local_cost_drivers: &[
                "MA Stretch Energy Code & heat-pump compliance",
                "Deep frost foundation",
                "New England prevailing labor",
            ],
        },
    ),
    (
        "seattle",
        StaticBenchmark {
            region_key: "us_wa_sea",
            region_label: "Seattle / Puget Sound, WA",
            country_code: "US",
            hard_low_psf: 220.0,
            hard_mid_psf: 265.0,
            hard_high_psf: 340.0,
            typical_soft_pct: 0.17,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Pacific Northwest Benchmark",
            local_cost_drivers: &[
                "WA Energy Code heat pump & seismic bracing",
                "High Pacific NW skilled trade wages",
                "Stormwater & utility fees",
            ],
        },
    ),
    (
        "chicago",
        StaticBenchmark {
            region_key: "us_il_chi",
            region_label: "Chicago Metro, IL",
            country_code: "US",
            hard_low_psf: 195.0,
            hard_mid_psf: 235.0,
            hard_high_psf: 295.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Midwest Metro Benchmark",
            local_cost_drivers: &[
                "Cold-climate full basement & R-49 envelope",
                "Union-influenced trade rates",
                "Rigid conduit electrical code",
            ],
        },
    ),
    (
        "austin",
        StaticBenchmark {
            region_key: "us_tx_aus",
            region_label: "Austin Metro, Texas",
            country_code: "US",
            hard_low_psf: 155.0,
            hard_mid_psf: 188.0,
            hard_high_psf: 240.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Texas Metro Benchmark",
            local_cost_drivers: &[
                "Open-shop Texas labor market",
                "Post-tension / expansive-clay slab engineering",
                "High cooling-load HVAC",
            ],
        },
    ),
    (
        "dallas",
        StaticBenchmark {
            region_key: "us_tx_dfw",
            region_label: "Dallas–Fort Worth, Texas",
            country_code: "US",
            hard_low_psf: 150.0,
            hard_mid_psf: 182.0,
            hard_high_psf: 230.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Texas Metro Benchmark",
            local_cost_drivers: &[
                "Open-shop residential labor",
                "Engineered slab for expansive clay soil",
                "High SEER2 cooling",
            ],
        },
    ),
    (
        "houston",
        StaticBenchmark {
            region_key: "us_tx_hou",
            region_label: "Houston Metro, Texas",
            country_code: "US",
            hard_low_psf: 148.0,
            hard_mid_psf: 178.0,
            hard_high_psf: 225.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Texas Gulf Coast Benchmark",
            local_cost_drivers: &[
                "Open-shop labor & lighter zoning",
                "Gulf Coast windstorm & drainage elevation",
                "High-dehumidification HVAC",
            ],
        },
    ),
    (
        "miami",
        StaticBenchmark {
            region_key: "us_fl_mia",
            region_label: "Miami / South Florida",
            country_code: "US",
            hard_low_psf: 180.0,
            hard_mid_psf: 220.0,
            hard_high_psf: 285.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB South Florida Benchmark",
            local_cost_drivers: &[
                "HVHZ hurricane impact windows/doors",
                "CMU concrete block & tie-beam construction",
                "Flood/elevation compliance",
            ],
        },
    ),
    (
        "denver",
        StaticBenchmark {
            region_key: "us_co_den",
            region_label: "Denver / Front Range, CO",
            country_code: "US",
            hard_low_psf: 185.0,
            hard_mid_psf: 222.0,
            hard_high_psf: 278.0,
            typical_soft_pct: 0.15,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Mountain West Benchmark",
            local_cost_drivers: &[
                "Expansive soil structural piers / basement",
                "High snow-load roof trusses",
                "Front Range trade demand",
            ],
        },
    ),
    (
        "atlanta",
        StaticBenchmark {
            region_key: "us_ga_atl",
            region_label: "Atlanta Metro, Georgia",
            country_code: "US",
            hard_low_psf: 150.0,
            hard_mid_psf: 180.0,
            hard_high_psf: 228.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RSMeans / NAHB Southeast Benchmark",
            local_cost_drivers: &[
                "Open-shop Southeast trade market",
                "Moderate permitting fees",
                "Brick/fiber-cement suburban spec",
            ],
        },
    ),
];

const INTL_BENCHMARKS: &[(&str, StaticBenchmark)] = &[
    (
        "GB",
        StaticBenchmark {
            region_key: "intl_gb",
            region_label: "United Kingdom (London / Regional UK)",
            country_code: "GB",
            hard_low_psf: 240.0,
            hard_mid_psf: 315.0,
            hard_high_psf: 420.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend / RLB UK Benchmark (£2,300–£4,500/m²)",
            local_cost_drivers: &[
                "Masonry cavity wall construction",
                "UK Building Regs Part L thermal/EPC compliance",
                "MEP skilled labor tightness",
            ],
        },
    ),
    (
        "CA",
        StaticBenchmark {
            region_key: "intl_ca",
            region_label: "Canada (Toronto / Vancouver / Major Metros)",
            country_code: "CA",
            hard_low_psf: 195.0,
            hard_mid_psf: 245.0,
            hard_high_psf: 310.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RLB / Altus Group Canada Benchmark (CAD $2,800–$4,500/m²)",
            local_cost_drivers: &[
                "Cold-climate full basement & triple-pane/high-R envelope",
                "Municipal development charges",
                "Canadian skilled trade rates",
            ],
        },
    ),
    (
        "AU",
        StaticBenchmark {
            region_key: "intl_au",
            region_label: "Australia (Sydney / Melbourne)",
            country_code: "AU",
            hard_low_psf: 195.0,
            hard_mid_psf: 248.0,
            hard_high_psf: 320.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend / RLB Australia Benchmark (AUD $3,200–$5,000/m²)",
            local_cost_drivers: &[
                "NCC 7-star thermal & BAL bushfire compliance",
                "Skilled residential trade shortage",
                "Brick veneer / steel frame",
            ],
        },
    ),
    (
        "DE",
        StaticBenchmark {
            region_key: "intl_de",
            region_label: "Germany (Berlin / Munich / Frankfurt)",
            country_code: "DE",
            hard_low_psf: 275.0,
            hard_mid_psf: 345.0,
            hard_high_psf: 435.0,
            typical_soft_pct: 0.17,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend Western Europe Benchmark (€3,000–€4,400/m²)",
            local_cost_drivers: &[
                "Reinforced masonry/concrete shell",
                "Strict GEG heat-pump & thermal standards",
                "High European trade & social burden",
            ],
        },
    ),
    (
        "FR",
        StaticBenchmark {
            region_key: "intl_fr",
            region_label: "France (Paris / Regional)",
            country_code: "FR",
            hard_low_psf: 245.0,
            hard_mid_psf: 305.0,
            hard_high_psf: 390.0,
            typical_soft_pct: 0.16,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend Europe Benchmark (€2,600–€4,000/m²)",
            local_cost_drivers: &[
                "RE2020 low-carbon building standard",
                "Masonry/RC structural envelope",
                "EU labor & insurance",
            ],
        },
    ),
    (
        "CH",
        StaticBenchmark {
            region_key: "intl_ch",
            region_label: "Switzerland (Zurich / Geneva)",
            country_code: "CH",
            hard_low_psf: 355.0,
            hard_mid_psf: 435.0,
            hard_high_psf: 540.0,
            typical_soft_pct: 0.18,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend Switzerland Benchmark",
            local_cost_drivers: &[
                "Minergie high-precision envelope",
                "Reinforced concrete & triple glazing",
                "Highest European skilled labor rates",
            ],
        },
    ),
    (
        "AE",
        StaticBenchmark {
            region_key: "intl_ae",
            region_label: "United Arab Emirates (Dubai / Abu Dhabi)",
            country_code: "AE",
            hard_low_psf: 140.0,
            hard_mid_psf: 190.0,
            hard_high_psf: 255.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend / RLB Middle East Benchmark (AED 5,500–9,500/m²)",
            local_cost_drivers: &[
                "Reinforced concrete frame + blockwork",
                "Heavy DX/chilled-water HVAC cooling load",
                "Municipality & DEWA approvals",
            ],
        },
    ),
    (
        "SG",
        StaticBenchmark {
            region_key: "intl_sg",
            region_label: "Singapore",
            country_code: "SG",
            hard_low_psf: 225.0,
            hard_mid_psf: 285.0,
            hard_high_psf: 365.0,
            typical_soft_pct: 0.15,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RLB / Turner & Townsend Asia Benchmark",
            local_cost_drivers: &[
                "RC frame & BCA Green Mark compliance",
                "Dense urban logistics",
                "Imported construction materials",
            ],
        },
    ),
    (
        "JP",
        StaticBenchmark {
            region_key: "intl_jp",
            region_label: "Japan (Tokyo / Osaka)",
            country_code: "JP",
            hard_low_psf: 205.0,
            hard_mid_psf: 255.0,
            hard_high_psf: 330.0,
            typical_soft_pct: 0.15,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend / RLB Japan Benchmark",
            local_cost_drivers: &[
                "Strict seismic-resistant structural engineering",
                "Precision prefabricated joinery & MEP",
                "Urban site access",
            ],
        },
    ),
    (
        "NG",
        StaticBenchmark {
            region_key: "intl_ng",
            region_label: "Nigeria (Lagos / Abuja / Port Harcourt)",
            country_code: "NG",
            hard_low_psf: 84.0,
            hard_mid_psf: 122.0,
            hard_high_psf: 168.0,
            typical_soft_pct: 0.13,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend Africa Benchmark (US$900–$1,800/m²)",
            local_cost_drivers: &[
                "Sandcrete blockwork, 50kg Portland cement, 16mm/12mm rebar rods, granite & sharp sand",
                "POP / suspended ceiling, armored steel doors & long-span aluminum/stone-coated roof",
                "Independent borehole, overhead tank, septic/soakaway & solar/inverter pre-wire",
                "High FX sensitivity on imported finishes & municipal town-planning/LASBCA approvals",
            ],
        },
    ),
    (
        "GH",
        StaticBenchmark {
            region_key: "intl_gh",
            region_label: "Ghana (Accra / Kumasi)",
            country_code: "GH",
            hard_low_psf: 74.0,
            hard_mid_psf: 108.0,
            hard_high_psf: 150.0,
            typical_soft_pct: 0.13,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 West Africa Residential Benchmark (US$800–$1,600/m²)",
            local_cost_drivers: &[
                "Sandcrete block & RC beams/rebar",
                "POP/suspended ceiling & borehole/septic",
                "Imported finishing materials",
            ],
        },
    ),
    (
        "KE",
        StaticBenchmark {
            region_key: "intl_ke",
            region_label: "Kenya (Nairobi / Mombasa)",
            country_code: "KE",
            hard_low_psf: 62.0,
            hard_mid_psf: 92.0,
            hard_high_psf: 130.0,
            typical_soft_pct: 0.13,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend East Africa Benchmark (US$650–$1,200/m²)",
            local_cost_drivers: &[
                "Machine-cut quarry stone / concrete block & RC frame",
                "NCA / County plan approvals & borehole/biodigester",
                "Imported MEP & tiles",
            ],
        },
    ),
    (
        "ZA",
        StaticBenchmark {
            region_key: "intl_za",
            region_label: "South Africa (Johannesburg / Cape Town)",
            country_code: "ZA",
            hard_low_psf: 79.0,
            hard_mid_psf: 115.0,
            hard_high_psf: 155.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RLB / Turner & Townsend South Africa Benchmark (ZAR 15k–28k/m²)",
            local_cost_drivers: &[
                "Double-skin clay/cement brick masonry",
                "NHBRC warranty & SANS 10400-XA energy code",
                "Solar/inverter resilience",
            ],
        },
    ),
    (
        "IN",
        StaticBenchmark {
            region_key: "intl_in",
            region_label: "India (Mumbai / Bengaluru / Delhi NCR)",
            country_code: "IN",
            hard_low_psf: 52.0,
            hard_mid_psf: 76.0,
            hard_high_psf: 105.0,
            typical_soft_pct: 0.12,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend India Benchmark (INR 45k–85k/m²)",
            local_cost_drivers: &[
                "RCC frame + AAC/clay brick masonry",
                "Localized masonry/plaster labor",
                "RERA & municipal sanction approvals",
            ],
        },
    ),
    (
        "MX",
        StaticBenchmark {
            region_key: "intl_mx",
            region_label: "Mexico (Mexico City / Monterrey / Guadalajara)",
            country_code: "MX",
            hard_low_psf: 78.0,
            hard_mid_psf: 110.0,
            hard_high_psf: 152.0,
            typical_soft_pct: 0.13,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend LATAM Benchmark (US$840–$1,630/m²)",
            local_cost_drivers: &[
                "Concrete block/brick & seismic RC tie-columns",
                "Flat concrete roof waterproofing",
                "Municipal construction license",
            ],
        },
    ),
    (
        "BR",
        StaticBenchmark {
            region_key: "intl_br",
            region_label: "Brazil (Sao Paulo / Rio de Janeiro)",
            country_code: "BR",
            hard_low_psf: 82.0,
            hard_mid_psf: 118.0,
            hard_high_psf: 160.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Turner & Townsend / SINAPI Brazil Benchmark (US$880–$1,720/m²)",
            local_cost_drivers: &[
                "Reinforced concrete & ceramic block masonry",
                "Alvara municipal permits & INSS obra",
                "Regional labor & finishes",
            ],
        },
    ),
    (
        "PH",
        StaticBenchmark {
            region_key: "intl_ph",
            region_label: "Philippines (Metro Manila / Cebu)",
            country_code: "PH",
            hard_low_psf: 60.0,
            hard_mid_psf: 88.0,
            hard_high_psf: 125.0,
            typical_soft_pct: 0.12,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 RLB Southeast Asia Benchmark (US$645–$1,345/m²)",
            local_cost_drivers: &[
                "CHB concrete hollow blocks & seismic/typhoon RC frame",
                "Long-span metal roof",
                "LGU building & occupancy permits",
            ],
        },
    ),
    (
        "JM",
        StaticBenchmark {
            region_key: "intl_jm",
            region_label: "Jamaica (Kingston / Montego Bay)",
            country_code: "JM",
            hard_low_psf: 105.0,
            hard_mid_psf: 145.0,
            hard_high_psf: 195.0,
            typical_soft_pct: 0.14,
            mandatory_fire_sprinkler: false,
            benchmark_source: "2026 Caribbean Residential Benchmark (US$1,130–$2,100/m²)",
            local_cost_drivers: &[
                "Hurricane-resistant reinforced concrete block & steel rods",
                "Imported finishes & shipping duties",
                "Parish council building approval",
            ],
        },
    ),
];

const SPRINKLER_MANDATE_STATES: &[&str] = &[
    "maryland",
    ", md",
    " md ",
    "california",
    ", ca",
    " ca ",
    "district of columbia",
    ", dc",
];

pub fn lookup_location_benchmark(
    location: &LocationResponse,
    target_year: Option<i32>,
) -> RegionalBenchmark {
    let cc = if location.country_code.trim().is_empty() {
        "US".to_string()
    } else {
        location.country_code.to_ascii_uppercase()
    };
    let haystack = format!("{} {}", location.query, location.display_name).to_ascii_lowercase();

    if cc == "US" {
        for &(key, ref bench) in US_METRO_BENCHMARKS {
            if haystack.contains(key) {
                let (adapted, _, _) = adapt_benchmark_to_year(bench, target_year);
                return adapted;
            }
        }

        let blended = 0.52 * location.material_multiplier + 0.48 * location.labor_multiplier;
        let mandatory_sprinkler = SPRINKLER_MANDATE_STATES
            .iter()
            .any(|tok| haystack.contains(tok));
        let state_label = if location.display_name.contains(',') {
            let parts: Vec<&str> = location.display_name.split(',').collect();
            if parts.len() >= 2 {
                parts[parts.len() - 2].trim().to_string()
            } else {
                "United States".to_string()
            }
        } else {
            "United States".to_string()
        };
        let (yr, factor) = compute_year_escalation_factor("US", target_year);
        let mut drivers = vec![
            format!(
                "{yr} RSMeans/NAHB regional index ({:.2}x materials, {:.2}x labor)",
                location.material_multiplier, location.labor_multiplier
            ),
            "IRC / IECC energy code envelope & mechanical compliance".to_string(),
            "Local county building permits, inspections & utility connections".to_string(),
        ];
        if mandatory_sprinkler {
            drivers.insert(
                0,
                "Mandatory state/county NFPA 13D residential fire sprinkler system".to_string(),
            );
        }
        return RegionalBenchmark {
            region_key: format!("us_state_{}", state_label.to_ascii_lowercase().replace(' ', "_")),
            region_label: format!("{state_label}, United States"),
            country_code: "US".to_string(),
            hard_low_psf: round_dp(US_NATIONAL_BASE_LOW_PSF * blended * factor, 1),
            hard_mid_psf: round_dp(US_NATIONAL_BASE_MID_PSF * blended * factor, 1),
            hard_high_psf: round_dp(US_NATIONAL_BASE_HIGH_PSF * blended * factor, 1),
            typical_soft_pct: if mandatory_sprinkler { 0.16 } else { 0.15 },
            mandatory_fire_sprinkler: mandatory_sprinkler,
            benchmark_source: format!("{yr} RSMeans / NAHB US State Benchmark"),
            local_cost_drivers: drivers,
        };
    }

    for &(code, ref bench) in INTL_BENCHMARKS {
        if code == cc {
            let (adapted, _, _) = adapt_benchmark_to_year(bench, target_year);
            return adapted;
        }
    }

    let blended = 0.56 * location.material_multiplier + 0.44 * location.labor_multiplier;
    let (yr, factor) = compute_year_escalation_factor(&cc, target_year);
    RegionalBenchmark {
        region_key: format!("intl_{}", cc.to_ascii_lowercase()),
        region_label: format!("{} ({cc})", location.display_name),
        country_code: cc,
        hard_low_psf: round_dp((US_NATIONAL_BASE_LOW_PSF * blended * factor).max(42.0), 1),
        hard_mid_psf: round_dp((US_NATIONAL_BASE_MID_PSF * blended * factor).max(62.0), 1),
        hard_high_psf: round_dp((US_NATIONAL_BASE_HIGH_PSF * blended * factor).max(88.0), 1),
        typical_soft_pct: 0.13,
        mandatory_fire_sprinkler: false,
        benchmark_source: format!("{yr} Global Regional Cost Index (T&T / RLB Calibrated)"),
        local_cost_drivers: vec![
            format!(
                "Regional index ({:.2}x materials, {:.2}x labor)",
                location.material_multiplier, location.labor_multiplier
            ),
            "Local municipal building approval & site waste compliance".to_string(),
        ],
    }
}

fn classify_material(cat: &str) -> usize {
    match cat.to_ascii_lowercase().as_str() {
        "sitework" | "site_work" | "foundation" | "masonry_concrete" | "framing" => 0,
        "exterior" | "roofing" | "windows_doors" => 1,
        "plumbing" | "electrical" | "hvac" => 2,
        "insulation" | "ceiling" | "interior_finishes" => 3,
        _ => 4,
    }
}

fn classify_labor(trade: &str) -> usize {
    let t = trade.to_ascii_lowercase();
    if ["debris", "cleanout", "waste", "haul"]
        .iter()
        .any(|k| t.contains(k))
    {
        return 4;
    }
    if ["sprinkler", "nfpa", "plumb", "electr", "hvac", "mechanical"]
        .iter()
        .any(|k| t.contains(k))
    {
        return 2;
    }
    if ["roof", "siding", "exterior", "brick veneer", "window"]
        .iter()
        .any(|k| t.contains(k))
    {
        return 1;
    }
    if [
        "insulation",
        "drywall",
        "ceiling",
        "pop",
        "interior",
        "cabinet",
        "floor",
        "paint",
        "finish",
        "trim",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return 3;
    }
    0
}

fn partition_tier_cents(
    mats: &[MaterialLineItem],
    labs: &[LaborLineItem],
    overhead_cents: i64,
) -> [i64; 5] {
    let mut buckets = [0_i64, 0, 0, 0, overhead_cents];
    for m in mats {
        buckets[classify_material(&m.category)] += m.adjusted_total_cents;
    }
    for l in labs {
        buckets[classify_labor(&l.trade)] += l.adjusted_total_cents;
    }
    buckets
}

#[allow(clippy::too_many_arguments)]
pub fn compute_five_phase_breakdown(
    materials_low: &[MaterialLineItem],
    materials_med: &[MaterialLineItem],
    materials_high: &[MaterialLineItem],
    labor_low: &[LaborLineItem],
    labor_med: &[LaborLineItem],
    labor_high: &[LaborLineItem],
    totals_low: &EstimateTotals,
    totals_med: &EstimateTotals,
    totals_high: &EstimateTotals,
) -> Vec<BenchmarkPhaseBreakdown> {
    const PHASE_NAMES: [&str; 5] = [
        "Site Work, Foundation & Structural Shell",
        "Exterior Envelope, Roofing & Openings",
        "MEP Rough-Ins & Fire Protection",
        "Insulation, Ceilings & Interior Finishes",
        "Soft Costs, County/Utility Fees, Debris & Contingency",
    ];

    let lo_c = partition_tier_cents(materials_low, labor_low, totals_low.overhead_cents);
    let md_c = partition_tier_cents(materials_med, labor_med, totals_med.overhead_cents);
    let hi_c = partition_tier_cents(materials_high, labor_high, totals_high.overhead_cents);

    let grand_med_cents = totals_med.grand_total_cents.max(1) as f64;
    (0..5)
        .map(|i| BenchmarkPhaseBreakdown {
            phase: PHASE_NAMES[i].to_string(),
            low_usd: round_dp(lo_c[i] as f64 / 100.0, 2),
            medium_usd: round_dp(md_c[i] as f64 / 100.0, 2),
            high_usd: round_dp(hi_c[i] as f64 / 100.0, 2),
            low_cents: lo_c[i],
            medium_cents: md_c[i],
            high_cents: hi_c[i],
            share_of_total_pct: round_dp((md_c[i] as f64 / grand_med_cents) * 100.0, 1),
        })
        .collect()
}

/// Compute the hard-cost benchmark scale factor for a Renovation project given which major structures are already in place.
pub fn renovation_scope_benchmark_factor(existing_structures: &[String]) -> f64 {
    let mut reduction = 0.0_f64;
    for key in existing_structures {
        reduction += match key.as_str() {
            "foundation" => 0.14,
            "structural_frame" => 0.18,
            "roof_structure" => 0.08,
            "exterior_shell" => 0.09,
            "site_utilities" => 0.06,
            "vertical_hardscape" => 0.04,
            "windows_doors" => 0.06,
            "mep_roughin" => 0.10,
            _ => 0.0,
        };
    }
    // Renovation Offset Rule: selective demolition, dust containment & patch-and-blend finishes (+5%)
    let demo_allowance = if reduction > 0.0 { 0.05 } else { 0.0 };
    round_dp((1.0 - reduction + demo_allowance).clamp(0.22, 0.95), 3)
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_benchmark_alignment(
    location: &LocationResponse,
    conditioned_sqft: float_like!(f64),
    totals_low: &EstimateTotals,
    totals_med: &EstimateTotals,
    totals_high: &EstimateTotals,
    materials_low: &[MaterialLineItem],
    materials_med: &[MaterialLineItem],
    materials_high: &[MaterialLineItem],
    labor_low: &[LaborLineItem],
    labor_med: &[LaborLineItem],
    labor_high: &[LaborLineItem],
    detected_permit_drivers: Option<&[String]>,
    target_year: Option<i32>,
) -> BenchmarkComparison {
    evaluate_benchmark_alignment_with_scope(
        location,
        conditioned_sqft,
        totals_low,
        totals_med,
        totals_high,
        materials_low,
        materials_med,
        materials_high,
        labor_low,
        labor_med,
        labor_high,
        detected_permit_drivers,
        target_year,
        "new_build",
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_benchmark_alignment_with_scope(
    location: &LocationResponse,
    conditioned_sqft: float_like!(f64),
    totals_low: &EstimateTotals,
    totals_med: &EstimateTotals,
    totals_high: &EstimateTotals,
    materials_low: &[MaterialLineItem],
    materials_med: &[MaterialLineItem],
    materials_high: &[MaterialLineItem],
    labor_low: &[LaborLineItem],
    labor_med: &[LaborLineItem],
    labor_high: &[LaborLineItem],
    detected_permit_drivers: Option<&[String]>,
    target_year: Option<i32>,
    project_scope: &str,
    existing_structures: &[String],
) -> BenchmarkComparison {
    let mut bench = lookup_location_benchmark(location, target_year);
    let (yr, esc_factor) = compute_year_escalation_factor(&location.country_code, target_year);
    let area = conditioned_sqft.max(100.0);

    if project_scope == "renovation" {
        let norm_existing = normalize_existing_structures("renovation", existing_structures);
        let scope_factor = renovation_scope_benchmark_factor(&norm_existing);
        bench.hard_low_psf = round_dp(bench.hard_low_psf * scope_factor, 1);
        bench.hard_mid_psf = round_dp(bench.hard_mid_psf * scope_factor, 1);
        bench.hard_high_psf = round_dp(bench.hard_high_psf * scope_factor, 1);
        bench.region_label = format!("{} (Renovation Scope)", bench.region_label);
        bench.benchmark_source = format!(
            "{} · Renovation Adjusted ({:.0}% active scope)",
            bench.benchmark_source,
            scope_factor * 100.0
        );
        let labels: Vec<&str> = norm_existing
            .iter()
            .map(|k| existing_structure_label(k))
            .collect();
        bench.local_cost_drivers.insert(
            0,
            format!(
                "Renovation Mode: Major structures in place ({})",
                labels.join(", ")
            ),
        );
    }

    let soft_mult = 1.0 + bench.typical_soft_pct;
    let bench_total_low = round_dp(
        area * bench.hard_low_psf * (1.0 + bench.typical_soft_pct * 0.65),
        2,
    );
    let bench_total_mid = round_dp(area * bench.hard_mid_psf * soft_mult, 2);
    let bench_total_high = round_dp(
        area * bench.hard_high_psf * (1.0 + bench.typical_soft_pct * 1.15),
        2,
    );

    let est_med_psf = round_dp(totals_med.grand_total_usd / area, 2);
    let est_hard_med_psf = round_dp(totals_med.subtotal_adjusted_usd / area, 2);
    let variance_pct = round_dp(
        ((totals_med.grand_total_usd - bench_total_mid) / bench_total_mid.max(1.0)) * 100.0,
        1,
    );
    let in_range = (bench_total_low * 0.88) <= totals_med.grand_total_usd
        && totals_med.grand_total_usd <= (bench_total_high * 1.12);

    let phases = compute_five_phase_breakdown(
        materials_low,
        materials_med,
        materials_high,
        labor_low,
        labor_med,
        labor_high,
        totals_low,
        totals_med,
        totals_high,
    );

    BenchmarkComparison {
        region_label: bench.region_label,
        benchmark_year: yr,
        year_escalation_factor: esc_factor,
        benchmark_source: bench.benchmark_source,
        hard_cost_low_psf: bench.hard_low_psf,
        hard_cost_mid_psf: bench.hard_mid_psf,
        hard_cost_high_psf: bench.hard_high_psf,
        hard_cost_low_psm: round_dp(bench.hard_low_psf * SQM_TO_SQFT, 0),
        hard_cost_high_psm: round_dp(bench.hard_high_psf * SQM_TO_SQFT, 0),
        benchmark_total_low_usd: bench_total_low,
        benchmark_total_mid_usd: bench_total_mid,
        benchmark_total_high_usd: bench_total_high,
        estimate_medium_all_in_psf: est_med_psf,
        estimate_medium_hard_psf: est_hard_med_psf,
        variance_vs_mid_pct: variance_pct,
        in_benchmark_range: in_range,
        mandatory_fire_sprinkler: bench.mandatory_fire_sprinkler,
        local_cost_drivers: bench.local_cost_drivers,
        detected_permit_drivers: detected_permit_drivers
            .map(|d| d.to_vec())
            .unwrap_or_default(),
        five_phase_breakdown: phases,
    }
}

macro_rules! float_like {
    ($t:ty) => {
        $t
    };
}
use float_like;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkLocationSummary {
    pub region_key: String,
    pub region_label: String,
    pub country_code: String,
    pub benchmark_year: i32,
    pub year_escalation_factor: f64,
    pub hard_cost_low_psf_usd: f64,
    pub hard_cost_mid_psf_usd: f64,
    pub hard_cost_high_psf_usd: f64,
    pub hard_cost_low_psm_usd: f64,
    pub hard_cost_high_psm_usd: f64,
    pub mandatory_fire_sprinkler: bool,
    pub benchmark_source: String,
    pub local_cost_drivers: Vec<String>,
}

pub fn list_global_benchmarks(target_year: Option<i32>) -> Vec<BenchmarkLocationSummary> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (_, raw_bench) in US_METRO_BENCHMARKS.iter().chain(INTL_BENCHMARKS.iter()) {
        if !seen.insert(raw_bench.region_key) {
            continue;
        }
        let (bench, yr, esc_factor) = adapt_benchmark_to_year(raw_bench, target_year);
        rows.push(BenchmarkLocationSummary {
            region_key: bench.region_key,
            region_label: bench.region_label,
            country_code: bench.country_code,
            benchmark_year: yr,
            year_escalation_factor: esc_factor,
            hard_cost_low_psf_usd: bench.hard_low_psf,
            hard_cost_mid_psf_usd: bench.hard_mid_psf,
            hard_cost_high_psf_usd: bench.hard_high_psf,
            hard_cost_low_psm_usd: round_dp(bench.hard_low_psf * SQM_TO_SQFT, 0),
            hard_cost_high_psm_usd: round_dp(bench.hard_high_psf * SQM_TO_SQFT, 0),
            mandatory_fire_sprinkler: bench.mandatory_fire_sprinkler,
            benchmark_source: bench.benchmark_source,
            local_cost_drivers: bench.local_cost_drivers,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimator::{build_tiered_estimates, PricedLabor, PricedMaterial};
    use crate::schemas::{BuildingSummary, PricingSource};

    #[test]
    fn benchmarks_adapt_dynamically_to_current_and_future_years() {
        let md_loc = LocationResponse {
            query: "9114 Sheridan St, Lanham, MD 20706".into(),
            display_name:
                "9114 Sheridan Street, Lanham, Prince George's County, Maryland, 20706, United States"
                    .into(),
            country_code: "US".into(),
            latitude: 38.9759,
            longitude: -76.8533,
            geocode_source: "nominatim".into(),
            material_multiplier: 1.14,
            material_multiplier_bps: 11400,
            labor_multiplier: 1.20,
            labor_multiplier_bps: 12000,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };

        let b2026 = lookup_location_benchmark(&md_loc, Some(2026));
        let b2029 = lookup_location_benchmark(&md_loc, Some(2029));
        assert!(b2026.mandatory_fire_sprinkler);
        assert!((185.0..=200.0).contains(&b2026.hard_low_psf));
        assert!((240.0..=265.0).contains(&b2026.hard_high_psf));
        assert!(b2029.hard_mid_psf > b2026.hard_mid_psf * 1.10);
        assert!(b2029.benchmark_source.contains("2029"));

        let (yr, factor_ng) = compute_year_escalation_factor("NG", Some(2028));
        assert_eq!(yr, 2028);
        assert!(factor_ng > 1.10);

        let catalog = list_global_benchmarks(Some(2027));
        assert!(catalog.len() >= 25);
        assert!(catalog.iter().all(|r| r.benchmark_year == 2027));
    }

    #[test]
    fn five_phase_breakdown_forms_exact_100_percent_partition() {
        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, TX, United States".into(),
            country_code: "US".into(),
            latitude: 30.26,
            longitude: -97.74,
            geocode_source: "gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family".into(),
            stories: 1,
            footprint_sqft: 2000.0,
            conditioned_sqft: 2000.0,
            dimensions_ft: "50 x 40".into(),
            rooms: vec!["Living".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![
            PricedMaterial {
                name: "Concrete".into(),
                category: "foundation".into(),
                specification: String::new(),
                quantity: 40.0,
                unit: "cu_yd".into(),
                base_unit_cost_cents: 36500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
            PricedMaterial {
                name: "Shingles".into(),
                category: "roofing".into(),
                specification: String::new(),
                quantity: 25.0,
                unit: "square".into(),
                base_unit_cost_cents: 46000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
            PricedMaterial {
                name: "HVAC".into(),
                category: "hvac".into(),
                specification: String::new(),
                quantity: 4.0,
                unit: "ton".into(),
                base_unit_cost_cents: 335000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
            PricedMaterial {
                name: "Drywall".into(),
                category: "ceiling".into(),
                specification: String::new(),
                quantity: 2000.0,
                unit: "sq_ft".into(),
                base_unit_cost_cents: 440,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
            PricedMaterial {
                name: "Permit".into(),
                category: "permits_approvals".into(),
                specification: String::new(),
                quantity: 1.0,
                unit: "permit".into(),
                base_unit_cost_cents: 500000,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: None,
                high_unit_cost_cents: None,
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 0,
            },
        ];
        let labs = vec![
            PricedLabor {
                trade: "Framing".into(),
                hours: 300.0,
                base_hourly_rate_cents: 4500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
            },
            PricedLabor {
                trade: "Debris Haul".into(),
                hours: 20.0,
                base_hourly_rate_cents: 3500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "b".into(),
                source_url: None,
                fallback_reason: None,
            },
        ];

        let t = build_tiered_estimates(&bs, &loc, &mats, &labs, 1000);
        let cmp = evaluate_benchmark_alignment(
            &loc,
            2000.0,
            &t.low.totals,
            &t.medium.totals,
            &t.high.totals,
            &t.low.materials,
            &t.medium.materials,
            &t.high.materials,
            &t.low.labor,
            &t.medium.labor,
            &t.high.labor,
            None,
            Some(2026),
        );
        assert_eq!(cmp.five_phase_breakdown.len(), 5);
        let low_sum: f64 = cmp.five_phase_breakdown.iter().map(|p| p.low_usd).sum();
        let med_sum: f64 = cmp.five_phase_breakdown.iter().map(|p| p.medium_usd).sum();
        let high_sum: f64 = cmp.five_phase_breakdown.iter().map(|p| p.high_usd).sum();
        assert!((low_sum - t.low.totals.grand_total_usd).abs() < 0.05);
        assert!((med_sum - t.medium.totals.grand_total_usd).abs() < 0.05);
        assert!((high_sum - t.high.totals.grand_total_usd).abs() < 0.05);
    }
}
