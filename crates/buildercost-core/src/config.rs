use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::schemas::{PaidProviderPublicStatus, PricingApiPublicStatus};

/// Exact 24 optional/secret setting fields that MUST remain strictly blank ("") by default.
pub const BLANK_SECRET_SETTING_FIELDS: [&str; 24] = [
    "paid_ai_provider",
    "gemini_api_key",
    "gemini_model",
    "gemini_base_url",
    "openai_api_key",
    "openai_model",
    "openai_base_url",
    "anthropic_api_key",
    "anthropic_model",
    "anthropic_base_url",
    "bls_api_key",
    "fred_api_key",
    "census_api_key",
    "google_cse_api_key",
    "google_cse_cx",
    "geoapify_api_key",
    "opencage_api_key",
    "exchangerate_api_key",
    "serpapi_api_key",
    "serper_api_key",
    "brave_search_api_key",
    "tavily_api_key",
    "exa_api_key",
    "onebuild_api_key",
];

#[derive(Debug, Clone)]
pub struct Settings {
    // Local Ollama defaults
    pub ollama_base_url: String,
    pub ollama_default_vision_model: String,
    pub ollama_default_reasoning_model: String,
    pub ollama_default_search_model: String,
    pub ollama_timeout_seconds: f64,

    // Optional Paid AI Providers — MUST remain strictly blank ("") by default
    pub paid_ai_provider: String,
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub gemini_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub openai_base_url: String,
    pub anthropic_api_key: String,
    pub anthropic_model: String,
    pub anthropic_base_url: String,

    // Lean 4 Validator paths
    pub lean_validator_exe: String,
    pub lean_project_dir: String,

    // Continuous RL Memory & Application SQLite Persistence
    pub rl_db_path: String,
    pub app_db_path: String,
    pub enable_continuous_rl: bool,

    // Geocoding, FX & Live Pricing (all optional keys strictly blank by default)
    pub nominatim_user_agent: String,
    // 100% Free APIs (high daily/monthly quotas)
    pub bls_api_key: String,
    pub fred_api_key: String,
    pub census_api_key: String,
    pub google_cse_api_key: String,
    pub google_cse_cx: String,
    pub geoapify_api_key: String,
    pub opencage_api_key: String,
    pub exchangerate_api_key: String,
    // Free-Tier / Paid Retailer & Construction Cost APIs
    pub serpapi_api_key: String,
    pub serper_api_key: String,
    pub brave_search_api_key: String,
    pub tavily_api_key: String,
    pub exa_api_key: String,
    pub onebuild_api_key: String,
    pub cors_origins: String,

    // Resolved anchor paths (captured read-only without mutating process/system env)
    pub workspace_dir: PathBuf,
    pub backend_dir: PathBuf,
    pub data_dir_override: String,
    pub frontend_dir_override: String,
}

impl Default for Settings {
    fn default() -> Self {
        let workspace_dir = detect_workspace_dir();
        let backend_dir = workspace_dir.join("backend");
        Self {
            ollama_base_url: "http://127.0.0.1:11434".to_string(),
            ollama_default_vision_model: "moondream:latest".to_string(),
            ollama_default_reasoning_model: "qwen2.5:7b".to_string(),
            ollama_default_search_model: "qwen2.5:7b".to_string(),
            ollama_timeout_seconds: 360.0,

            paid_ai_provider: String::new(),
            gemini_api_key: String::new(),
            gemini_model: String::new(),
            gemini_base_url: String::new(),
            openai_api_key: String::new(),
            openai_model: String::new(),
            openai_base_url: String::new(),
            anthropic_api_key: String::new(),
            anthropic_model: String::new(),
            anthropic_base_url: String::new(),

            lean_validator_exe: String::new(),
            lean_project_dir: String::new(),

            rl_db_path: String::new(),
            app_db_path: String::new(),
            enable_continuous_rl: true,

            nominatim_user_agent: "BuilderCostEstimator/1.0".to_string(),
            bls_api_key: String::new(),
            fred_api_key: String::new(),
            census_api_key: String::new(),
            google_cse_api_key: String::new(),
            google_cse_cx: String::new(),
            geoapify_api_key: String::new(),
            opencage_api_key: String::new(),
            exchangerate_api_key: String::new(),
            serpapi_api_key: String::new(),
            serper_api_key: String::new(),
            brave_search_api_key: String::new(),
            tavily_api_key: String::new(),
            exa_api_key: String::new(),
            onebuild_api_key: String::new(),
            cors_origins: "http://127.0.0.1:3000,http://localhost:3000".to_string(),

            workspace_dir,
            backend_dir,
            data_dir_override: String::new(),
            frontend_dir_override: String::new(),
        }
    }
}

fn is_workspace_root(dir: &Path) -> bool {
    dir.join("lean_validator").is_dir() || dir.join("frontend").join("public").is_dir()
}

pub fn detect_workspace_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("BUILDERCOST_WORKSPACE_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            if is_workspace_root(dir) {
                return dir.to_path_buf();
            }
            cur = dir.parent();
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        let mut cur: Option<&Path> = Some(cwd.as_path());
        while let Some(dir) = cur {
            if is_workspace_root(dir) {
                return dir.to_path_buf();
            }
            cur = dir.parent();
        }
    }

    // Compile-time fallback for cargo test runs inside crates/buildercost-core
    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let mut cur = Some(Path::new(manifest_dir));
        while let Some(dir) = cur {
            if is_workspace_root(dir) {
                return dir.to_path_buf();
            }
            cur = dir.parent();
        }
    }

    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn read_dotenv_readonly(env_path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if !env_path.is_file() {
        return map;
    }
    if let Ok(iter) = dotenvy::from_path_iter(env_path) {
        for item in iter.flatten() {
            map.insert(item.0.to_ascii_uppercase(), item.1);
        }
    }
    map
}

fn parse_bool_str(raw: &str, default: bool) -> bool {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

impl Settings {
    /// Load settings read-only from process environment variables, falling back to an optional `.env` file.
    /// Never mutates process, user, or system environment variables.
    pub fn from_env_and_dotenv(dotenv_path: Option<&Path>) -> Self {
        let mut s = Self::default();
        let resolved_dotenv = dotenv_path
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("BUILDERCOST_ENV_FILE")
                    .ok()
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .or_else(|| {
                let candidates = [
                    s.backend_dir.join(".env"),
                    s.workspace_dir.join(".env"),
                ];
                candidates.into_iter().find(|p| p.is_file())
            });

        let dotenv_map = resolved_dotenv
            .as_deref()
            .map(read_dotenv_readonly)
            .unwrap_or_default();

        let get_val = |key: &str| -> Option<String> {
            let upper = key.to_ascii_uppercase();
            if let Ok(v) = std::env::var(&upper) {
                return Some(v);
            }
            if let Ok(v) = std::env::var(key) {
                return Some(v);
            }
            dotenv_map.get(&upper).cloned()
        };

        if let Some(v) = get_val("OLLAMA_BASE_URL") {
            s.ollama_base_url = v;
        }
        if let Some(v) = get_val("OLLAMA_DEFAULT_VISION_MODEL") {
            s.ollama_default_vision_model = v;
        }
        if let Some(v) = get_val("OLLAMA_DEFAULT_REASONING_MODEL") {
            s.ollama_default_reasoning_model = v;
        }
        if let Some(v) = get_val("OLLAMA_DEFAULT_SEARCH_MODEL") {
            s.ollama_default_search_model = v;
        }
        if let Some(v) = get_val("OLLAMA_TIMEOUT_SECONDS") {
            if let Ok(parsed) = v.trim().parse::<f64>() {
                s.ollama_timeout_seconds = parsed;
            }
        }

        if let Some(v) = get_val("PAID_AI_PROVIDER") {
            s.paid_ai_provider = v;
        }
        if let Some(v) = get_val("GEMINI_API_KEY") {
            s.gemini_api_key = v;
        }
        if let Some(v) = get_val("GEMINI_MODEL") {
            s.gemini_model = v;
        }
        if let Some(v) = get_val("GEMINI_BASE_URL") {
            s.gemini_base_url = v;
        }
        if let Some(v) = get_val("OPENAI_API_KEY") {
            s.openai_api_key = v;
        }
        if let Some(v) = get_val("OPENAI_MODEL") {
            s.openai_model = v;
        }
        if let Some(v) = get_val("OPENAI_BASE_URL") {
            s.openai_base_url = v;
        }
        if let Some(v) = get_val("ANTHROPIC_API_KEY") {
            s.anthropic_api_key = v;
        }
        if let Some(v) = get_val("ANTHROPIC_MODEL") {
            s.anthropic_model = v;
        }
        if let Some(v) = get_val("ANTHROPIC_BASE_URL") {
            s.anthropic_base_url = v;
        }

        if let Some(v) = get_val("LEAN_VALIDATOR_EXE") {
            s.lean_validator_exe = v;
        }
        if let Some(v) = get_val("LEAN_PROJECT_DIR") {
            s.lean_project_dir = v;
        }

        if let Some(v) = get_val("RL_DB_PATH") {
            s.rl_db_path = v;
        }
        if let Some(v) = get_val("APP_DB_PATH") {
            s.app_db_path = v;
        }
        if let Some(v) = get_val("ENABLE_CONTINUOUS_RL") {
            s.enable_continuous_rl = parse_bool_str(&v, s.enable_continuous_rl);
        }

        if let Some(v) = get_val("NOMINATIM_USER_AGENT") {
            s.nominatim_user_agent = v;
        }
        if let Some(v) = get_val("BLS_API_KEY") {
            s.bls_api_key = v;
        }
        if let Some(v) = get_val("FRED_API_KEY") {
            s.fred_api_key = v;
        }
        if let Some(v) = get_val("CENSUS_API_KEY") {
            s.census_api_key = v;
        }
        if let Some(v) = get_val("GOOGLE_CSE_API_KEY") {
            s.google_cse_api_key = v;
        }
        if let Some(v) = get_val("GOOGLE_CSE_CX") {
            s.google_cse_cx = v;
        }
        if let Some(v) = get_val("GEOAPIFY_API_KEY") {
            s.geoapify_api_key = v;
        }
        if let Some(v) = get_val("OPENCAGE_API_KEY") {
            s.opencage_api_key = v;
        }
        if let Some(v) = get_val("EXCHANGERATE_API_KEY") {
            s.exchangerate_api_key = v;
        }
        if let Some(v) = get_val("SERPAPI_API_KEY") {
            s.serpapi_api_key = v;
        }
        if let Some(v) = get_val("SERPER_API_KEY") {
            s.serper_api_key = v;
        }
        if let Some(v) = get_val("BRAVE_SEARCH_API_KEY") {
            s.brave_search_api_key = v;
        }
        if let Some(v) = get_val("TAVILY_API_KEY") {
            s.tavily_api_key = v;
        }
        if let Some(v) = get_val("EXA_API_KEY") {
            s.exa_api_key = v;
        }
        if let Some(v) = get_val("ONEBUILD_API_KEY") {
            s.onebuild_api_key = v;
        }
        if let Some(v) = get_val("CORS_ORIGINS") {
            s.cors_origins = v;
        }

        if let Some(v) = get_val("BUILDERCOST_DATA_DIR") {
            s.data_dir_override = v;
        }
        if let Some(v) = get_val("BUILDERCOST_FRONTEND_DIR") {
            s.frontend_dir_override = v;
        }

        s
    }

    /// Load settings from current process environment + default `.env` path (never cached across calls).
    pub fn from_env() -> Self {
        Self::from_env_and_dotenv(None)
    }

    pub fn resolved_lean_project_dir(&self) -> PathBuf {
        let trimmed = self.lean_project_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
        self.workspace_dir.join("lean_validator")
    }

    pub fn resolved_lean_exe(&self) -> PathBuf {
        let trimmed = self.lean_validator_exe.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
        let exe_name = if cfg!(windows) {
            "buildercost_validator.exe"
        } else {
            "buildercost_validator"
        };
        self.resolved_lean_project_dir()
            .join(".lake")
            .join("build")
            .join("bin")
            .join(exe_name)
    }

    pub fn resolved_elan_bin(&self) -> PathBuf {
        if let Ok(up) = std::env::var("USERPROFILE") {
            if !up.trim().is_empty() {
                return PathBuf::from(up).join(".elan").join("bin");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".elan").join("bin");
            }
        }
        PathBuf::from(".elan").join("bin")
    }

    pub fn resolved_data_dir(&self) -> PathBuf {
        let ov = self.data_dir_override.trim();
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
        if let Ok(env_ov) = std::env::var("BUILDERCOST_DATA_DIR") {
            let trimmed = env_ov.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if self.backend_dir.is_dir() {
            self.backend_dir.join("data")
        } else {
            self.workspace_dir.join("data")
        }
    }

    pub fn resolved_rl_db_path(&self) -> PathBuf {
        let trimmed = self.rl_db_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
        self.resolved_data_dir().join("rl_memory.db")
    }

    pub fn resolved_app_db_path(&self) -> PathBuf {
        let trimmed = self.app_db_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
        self.resolved_data_dir().join("buildercost.db")
    }

    pub fn resolved_frontend_dir(&self) -> PathBuf {
        let ov = self.frontend_dir_override.trim();
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
        if let Ok(env_ov) = std::env::var("BUILDERCOST_FRONTEND_DIR") {
            let trimmed = env_ov.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        self.workspace_dir.join("frontend").join("public")
    }

    pub fn cors_origin_list(&self) -> Vec<String> {
        self.cors_origins
            .split(',')
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    /// Return public paid-provider status without ever exposing secrets.
    pub fn paid_provider_public_status(&self) -> BTreeMap<String, PaidProviderPublicStatus> {
        let mut map = BTreeMap::new();
        map.insert(
            "gemini".to_string(),
            PaidProviderPublicStatus {
                enabled: !self.gemini_api_key.trim().is_empty(),
                api_key_configured: !self.gemini_api_key.trim().is_empty(),
                model: self.gemini_model.trim().to_string(),
                base_url: self.gemini_base_url.trim().to_string(),
            },
        );
        map.insert(
            "openai".to_string(),
            PaidProviderPublicStatus {
                enabled: !self.openai_api_key.trim().is_empty(),
                api_key_configured: !self.openai_api_key.trim().is_empty(),
                model: self.openai_model.trim().to_string(),
                base_url: self.openai_base_url.trim().to_string(),
            },
        );
        map.insert(
            "anthropic".to_string(),
            PaidProviderPublicStatus {
                enabled: !self.anthropic_api_key.trim().is_empty(),
                api_key_configured: !self.anthropic_api_key.trim().is_empty(),
                model: self.anthropic_model.trim().to_string(),
                base_url: self.anthropic_base_url.trim().to_string(),
            },
        );
        map
    }

    /// Return public boolean status for optional pricing/search APIs without exposing secrets.
    pub fn pricing_api_public_status(&self) -> BTreeMap<String, PricingApiPublicStatus> {
        let mut map = BTreeMap::new();
        map.insert(
            "serpapi".to_string(),
            PricingApiPublicStatus {
                configured: !self.serpapi_api_key.trim().is_empty(),
                label: "SerpApi (Home Depot & Google Shopping)".to_string(),
                tier: "Paid / 100 free/mo".to_string(),
                signup_url: "https://serpapi.com/".to_string(),
            },
        );
        map.insert(
            "serper".to_string(),
            PricingApiPublicStatus {
                configured: !self.serper_api_key.trim().is_empty(),
                label: "Serper.dev (Google Search & Shopping)".to_string(),
                tier: "Paid / 2,500 free credits".to_string(),
                signup_url: "https://serper.dev/".to_string(),
            },
        );
        map.insert(
            "brave_search".to_string(),
            PricingApiPublicStatus {
                configured: !self.brave_search_api_key.trim().is_empty(),
                label: "Brave Web Search API".to_string(),
                tier: "Paid / Free tier available".to_string(),
                signup_url: "https://api.search.brave.com/".to_string(),
            },
        );
        map.insert(
            "tavily".to_string(),
            PricingApiPublicStatus {
                configured: !self.tavily_api_key.trim().is_empty(),
                label: "Tavily AI Search API".to_string(),
                tier: "Paid / 1,000 free/mo".to_string(),
                signup_url: "https://tavily.com/".to_string(),
            },
        );
        map.insert(
            "exa".to_string(),
            PricingApiPublicStatus {
                configured: !self.exa_api_key.trim().is_empty(),
                label: "Exa Semantic Search API".to_string(),
                tier: "Paid / Free credits".to_string(),
                signup_url: "https://exa.ai/".to_string(),
            },
        );
        map.insert(
            "bls".to_string(),
            PricingApiPublicStatus {
                configured: !self.bls_api_key.trim().is_empty(),
                label: "US BLS Public API v2 (Wages & PPI)".to_string(),
                tier: "100% Free (500 req/day)".to_string(),
                signup_url: "https://data.bls.gov/registrationEngine/".to_string(),
            },
        );
        map.insert(
            "fred".to_string(),
            PricingApiPublicStatus {
                configured: !self.fred_api_key.trim().is_empty(),
                label: "FRED Economic Data API (Wages & PPI)".to_string(),
                tier: "100% Free (120 req/min)".to_string(),
                signup_url: "https://fred.stlouisfed.org/docs/api/api_key.html".to_string(),
            },
        );
        map.insert(
            "census".to_string(),
            PricingApiPublicStatus {
                configured: !self.census_api_key.trim().is_empty(),
                label: "US Census Bureau Construction API".to_string(),
                tier: "100% Free (Unlimited)".to_string(),
                signup_url: "https://api.census.gov/data/key_signup.html".to_string(),
            },
        );
        map.insert(
            "google_cse".to_string(),
            PricingApiPublicStatus {
                configured: !self.google_cse_api_key.trim().is_empty()
                    && !self.google_cse_cx.trim().is_empty(),
                label: "Google Programmable Search JSON".to_string(),
                tier: "Free (100 req/day)".to_string(),
                signup_url: "https://programmablesearchengine.google.com/".to_string(),
            },
        );
        map.insert(
            "geoapify".to_string(),
            PricingApiPublicStatus {
                configured: !self.geoapify_api_key.trim().is_empty(),
                label: "Geoapify Global Geocoding API".to_string(),
                tier: "Free (3,000 req/day)".to_string(),
                signup_url: "https://www.geoapify.com/".to_string(),
            },
        );
        map.insert(
            "opencage".to_string(),
            PricingApiPublicStatus {
                configured: !self.opencage_api_key.trim().is_empty(),
                label: "OpenCage Global Geocoding API".to_string(),
                tier: "Free (2,500 req/day)".to_string(),
                signup_url: "https://opencagedata.com/api".to_string(),
            },
        );
        map.insert(
            "exchangerate".to_string(),
            PricingApiPublicStatus {
                configured: !self.exchangerate_api_key.trim().is_empty(),
                label: "ExchangeRate-API Live FX".to_string(),
                tier: "Free (1,500 req/mo)".to_string(),
                signup_url: "https://www.exchangerate-api.com/".to_string(),
            },
        );
        map.insert(
            "onebuild".to_string(),
            PricingApiPublicStatus {
                configured: !self.onebuild_api_key.trim().is_empty(),
                label: "1Build Construction Cost API".to_string(),
                tier: "Commercial Construction API".to_string(),
                signup_url: "https://www.1build.com/api".to_string(),
            },
        );
        map
    }

    /// Look up one of the 24 blank secret setting fields by name.
    pub fn secret_field_value(&self, field_name: &str) -> Option<&str> {
        match field_name {
            "paid_ai_provider" => Some(&self.paid_ai_provider),
            "gemini_api_key" => Some(&self.gemini_api_key),
            "gemini_model" => Some(&self.gemini_model),
            "gemini_base_url" => Some(&self.gemini_base_url),
            "openai_api_key" => Some(&self.openai_api_key),
            "openai_model" => Some(&self.openai_model),
            "openai_base_url" => Some(&self.openai_base_url),
            "anthropic_api_key" => Some(&self.anthropic_api_key),
            "anthropic_model" => Some(&self.anthropic_model),
            "anthropic_base_url" => Some(&self.anthropic_base_url),
            "bls_api_key" => Some(&self.bls_api_key),
            "fred_api_key" => Some(&self.fred_api_key),
            "census_api_key" => Some(&self.census_api_key),
            "google_cse_api_key" => Some(&self.google_cse_api_key),
            "google_cse_cx" => Some(&self.google_cse_cx),
            "geoapify_api_key" => Some(&self.geoapify_api_key),
            "opencage_api_key" => Some(&self.opencage_api_key),
            "exchangerate_api_key" => Some(&self.exchangerate_api_key),
            "serpapi_api_key" => Some(&self.serpapi_api_key),
            "serper_api_key" => Some(&self.serper_api_key),
            "brave_search_api_key" => Some(&self.brave_search_api_key),
            "tavily_api_key" => Some(&self.tavily_api_key),
            "exa_api_key" => Some(&self.exa_api_key),
            "onebuild_api_key" => Some(&self.onebuild_api_key),
            _ => None,
        }
    }
}

static CACHED_SETTINGS: OnceLock<Settings> = OnceLock::new();

pub fn get_settings() -> &'static Settings {
    CACHED_SETTINGS.get_or_init(Settings::from_env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn default_settings_enforce_24_blank_secrets_and_exact_ollama_defaults() {
        let s = Settings::default();
        assert_eq!(BLANK_SECRET_SETTING_FIELDS.len(), 24);
        for field in BLANK_SECRET_SETTING_FIELDS {
            assert_eq!(
                s.secret_field_value(field),
                Some(""),
                "Secret field '{field}' must default to blank"
            );
        }

        assert_eq!(s.ollama_base_url, "http://127.0.0.1:11434");
        assert_eq!(s.ollama_default_vision_model, "moondream:latest");
        assert_eq!(s.ollama_default_reasoning_model, "qwen2.5:7b");
        assert_eq!(s.ollama_default_search_model, "qwen2.5:7b");
        assert!((s.ollama_timeout_seconds - 360.0).abs() < f64::EPSILON);
        assert!(s.enable_continuous_rl);
        assert_eq!(s.nominatim_user_agent, "BuilderCostEstimator/1.0");
        assert_eq!(
            s.cors_origin_list(),
            vec![
                "http://127.0.0.1:3000".to_string(),
                "http://localhost:3000".to_string()
            ]
        );
    }

    #[test]
    fn public_status_maps_match_expected_keys_and_never_expose_secrets() {
        let s = Settings {
            gemini_api_key: "super-secret-value".to_string(),
            ..Default::default()
        };
        let paid = s.paid_provider_public_status();
        assert_eq!(paid.len(), 3);
        assert!(paid["gemini"].enabled);
        assert!(paid["gemini"].api_key_configured);
        assert!(!paid["openai"].enabled);
        assert!(!paid["anthropic"].enabled);

        let pricing = s.pricing_api_public_status();
        assert_eq!(pricing.len(), 13);
        for key in [
            "serpapi",
            "serper",
            "brave_search",
            "tavily",
            "exa",
            "bls",
            "fred",
            "census",
            "google_cse",
            "geoapify",
            "opencage",
            "exchangerate",
            "onebuild",
        ] {
            assert!(!pricing[key].configured);
            assert!(pricing[key].signup_url.starts_with("https://"));
        }
    }

    #[test]
    fn dotenv_readonly_parses_env_example_without_mutating_process_env() {
        let s = Settings::default();
        let env_example = s.backend_dir.join(".env.example");
        assert!(env_example.is_file(), "Expected {}", env_example.display());
        let loaded = Settings::from_env_and_dotenv(Some(&env_example));
        assert_eq!(loaded.ollama_base_url, "http://127.0.0.1:11434");
        assert_eq!(loaded.ollama_default_vision_model, "moondream:latest");
        assert_eq!(loaded.ollama_default_reasoning_model, "qwen2.5:7b");
        assert_eq!(loaded.ollama_default_search_model, "qwen2.5:7b");
        assert!((loaded.ollama_timeout_seconds - 360.0).abs() < f64::EPSILON);

        let tmp = std::env::temp_dir().join(format!("bc_cfg_test_{}.env", std::process::id()));
        fs::write(&tmp, "OLLAMA_TIMEOUT_SECONDS=420\nGEMINI_MODEL=gemini-2.5-pro\n").unwrap();
        let custom = Settings::from_env_and_dotenv(Some(&tmp));
        let _ = fs::remove_file(&tmp);
        assert!((custom.ollama_timeout_seconds - 420.0).abs() < f64::EPSILON);
        assert_eq!(custom.gemini_model, "gemini-2.5-pro");
        // Process env was NOT mutated
        assert!(std::env::var("GEMINI_MODEL").is_err());
    }

    #[test]
    fn path_resolution_honors_overrides_and_defaults() {
        let mut s = Settings::default();
        assert!(s
            .resolved_lean_project_dir()
            .ends_with("lean_validator"));
        assert!(s.resolved_app_db_path().ends_with("buildercost.db"));
        assert!(s.resolved_rl_db_path().ends_with("rl_memory.db"));
        assert!(s
            .resolved_frontend_dir()
            .ends_with(Path::new("frontend").join("public")));

        s.data_dir_override = "/tmp/bc_custom_data".to_string();
        assert_eq!(
            s.resolved_app_db_path(),
            PathBuf::from("/tmp/bc_custom_data").join("buildercost.db")
        );
        assert_eq!(
            s.resolved_rl_db_path(),
            PathBuf::from("/tmp/bc_custom_data").join("rl_memory.db")
        );
    }
}
