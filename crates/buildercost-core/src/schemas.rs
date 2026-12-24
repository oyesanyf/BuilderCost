use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const CANONICAL_CATEGORIES: [&str; 15] = [
    "foundation",
    "masonry_concrete",
    "framing",
    "roofing",
    "ceiling",
    "exterior",
    "windows_doors",
    "plumbing",
    "electrical",
    "hvac",
    "interior_finishes",
    "insulation",
    "sitework",
    "permits_approvals",
    "debris_waste",
];

/// Canonical keys for existing structures/systems that may already be in place during a renovation.
pub const EXISTING_STRUCTURE_KEYS: [&str; 8] = [
    "foundation",
    "structural_frame",
    "roof_structure",
    "exterior_shell",
    "site_utilities",
    "vertical_hardscape",
    "windows_doors",
    "mep_roughin",
];

/// Default major structures assumed to already be in place when the user activates Renovation mode.
pub const DEFAULT_RENOVATION_EXISTING_STRUCTURES: [&str; 6] = [
    "foundation",
    "structural_frame",
    "roof_structure",
    "exterior_shell",
    "site_utilities",
    "vertical_hardscape",
];

/// Recommended Renovation contingency in basis points (18.00% — middle of 15–20% unforeseen-condition band).
pub const RENOVATION_OFFSET_CONTINGENCY_BPS: i64 = 1800;

pub fn existing_structure_label(key: &str) -> &'static str {
    match key {
        "foundation" => "Foundation, Footings, Slab & Waterproofing",
        "structural_frame" => "Structural Shell, Load-Bearing Walls & Joists",
        "roof_structure" => "Roof Structure, Deck, Shingles & Gutters",
        "exterior_shell" => "Exterior Cladding (Brick/Siding/Stucco) & WRB",
        "site_utilities" => "Site Earthwork, Utility Taps & Impact Fees",
        "vertical_hardscape" => "Existing Stairs, Chimneys, Driveway & Hardscape",
        "windows_doors" => "Existing Windows & Exterior Doors",
        "mep_roughin" => "Core MEP Trunks, Main Panel & Primary Stacks",
        _ => "Existing Structure",
    }
}

pub fn normalize_existing_structures(scope: &str, raw: &[String]) -> Vec<String> {
    if scope != "renovation" {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in raw {
        let norm = item.trim().to_ascii_lowercase();
        if EXISTING_STRUCTURE_KEYS.contains(&norm.as_str()) && !out.contains(&norm) {
            out.push(norm);
        }
    }
    if out.is_empty() {
        DEFAULT_RENOVATION_EXISTING_STRUCTURES
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        out
    }
}

// ---------------------------------------------------------------------------
// Lean 4 Validator Contract Schemas (SPEC Section 4.2)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanComponentInput {
    pub name: String,
    pub category: String,
    pub unit: String,
    pub qty_milli: i64,
    pub base_unit_cost_cents: i64,
    pub adjusted_unit_cost_cents: i64,
    pub adjusted_total_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanLaborInput {
    pub trade: String,
    pub hours_milli: i64,
    pub base_hourly_rate_cents: i64,
    pub adjusted_hourly_rate_cents: i64,
    pub adjusted_total_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanEstimateInput {
    pub footprint_sqft_milli: i64,
    pub conditioned_sqft_milli: i64,
    pub stories: i64,
    pub material_multiplier_bps: i64,
    pub labor_multiplier_bps: i64,
    pub overhead_bps: i64,
    pub material_adjusted_total_cents: i64,
    pub labor_adjusted_total_cents: i64,
    pub subtotal_adjusted_cents: i64,
    pub overhead_cents: i64,
    pub grand_total_cents: i64,
    pub components: Vec<LeanComponentInput>,
    pub labor: Vec<LeanLaborInput>,
}

impl LeanEstimateInput {
    pub fn validate_bounds(&self) -> Result<(), String> {
        if !(1..=20).contains(&self.stories) {
            return Err(format!("stories must be between 1 and 20, got {}", self.stories));
        }
        if !(0..=5000).contains(&self.overhead_bps) {
            return Err(format!(
                "overhead_bps must be between 0 and 5000, got {}",
                self.overhead_bps
            ));
        }
        if self.footprint_sqft_milli <= 0 || self.conditioned_sqft_milli <= 0 {
            return Err("footprint_sqft_milli and conditioned_sqft_milli must be > 0".to_string());
        }
        if self.material_multiplier_bps <= 0 || self.labor_multiplier_bps <= 0 {
            return Err("multipliers in bps must be > 0".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanComputedTotals {
    #[serde(default)]
    pub material_adjusted_total_cents: i64,
    #[serde(default)]
    pub labor_adjusted_total_cents: i64,
    #[serde(default)]
    pub subtotal_adjusted_cents: i64,
    #[serde(default)]
    pub overhead_cents: i64,
    #[serde(default)]
    pub grand_total_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanPhaseInput {
    pub phase: String,
    pub low_cents: i64,
    pub medium_cents: i64,
    pub high_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanBundleInput {
    pub low: LeanEstimateInput,
    pub medium: LeanEstimateInput,
    pub high: LeanEstimateInput,
    pub project_scope: String,
    #[serde(default)]
    pub existing_structures: Vec<String>,
    pub fx_rate_micros: i64,
    pub low_local_cents: i64,
    pub medium_local_cents: i64,
    pub high_local_cents: i64,
    #[serde(default)]
    pub phases: Vec<LeanPhaseInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanBundleValidationResult {
    pub valid: bool,
    pub exit_code: i32,
    #[serde(default = "default_lean_version")]
    pub lean_version: String,
    #[serde(default = "default_bundle_theorem_ref")]
    pub theorem_ref: String,
    #[serde(default)]
    pub checked_invariants: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    pub low_result: ValidationResult,
    pub medium_result: ValidationResult,
    pub high_result: ValidationResult,
    #[serde(default)]
    pub tier_ordering_verified: bool,
    #[serde(default)]
    pub cross_tier_consistency_verified: bool,
    #[serde(default)]
    pub renovation_scope_verified: bool,
    #[serde(default)]
    pub fx_conversion_verified: bool,
    #[serde(default)]
    pub phase_conservation_verified: bool,
}

fn default_bundle_theorem_ref() -> String {
    "BuilderCost.validateBundle_sound".to_string()
}

fn default_lean_version() -> String {
    "4.36.0".to_string()
}

fn default_theorem_ref() -> String {
    "BuilderCost.validateEstimate_sound".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidationResult {
    pub valid: bool,
    pub exit_code: i32,
    #[serde(default = "default_lean_version")]
    pub lean_version: String,
    #[serde(default = "default_theorem_ref")]
    pub theorem_ref: String,
    #[serde(default)]
    pub checked_invariants: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    #[serde(default)]
    pub computed: Option<LeanComputedTotals>,
}

// ---------------------------------------------------------------------------
// Health, Providers & Provisioning Schemas (SPEC Section 4.3)
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

fn default_ollama_provider() -> String {
    "ollama".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthResponse {
    pub status: String,
    pub lean_validator_ready: bool,
    pub ollama_reachable: bool,
    #[serde(default = "default_true")]
    pub ollama_runner_healthy: bool,
    #[serde(default)]
    pub ollama_error: String,
    #[serde(default = "default_ollama_provider")]
    pub default_ai_provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostHardwareInfo {
    pub ram_gb: f64,
    pub gpu_name: String,
    pub has_discrete_nvidia_gpu: bool,
    pub recommended_max_model_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OllamaModelInfo {
    pub name: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub size_gb: f64,
    #[serde(default)]
    pub parameter_size: String,
    #[serde(default)]
    pub param_billions: f64,
    #[serde(default)]
    pub quantization_level: String,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub vision_score: f64,
    #[serde(default)]
    pub reasoning_score: f64,
    #[serde(default)]
    pub search_score: f64,
    #[serde(default = "default_true")]
    pub compatible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OllamaStatusInfo {
    pub base_url: String,
    pub reachable: bool,
    #[serde(default = "default_true")]
    pub runner_healthy: bool,
    #[serde(default)]
    pub runner_error: String,
    #[serde(default)]
    pub installed_models: Vec<OllamaModelInfo>,
    #[serde(default)]
    pub selected_vision_model: Option<String>,
    #[serde(default)]
    pub selected_reasoning_model: Option<String>,
    #[serde(default)]
    pub selected_search_model: Option<String>,
    #[serde(default)]
    pub missing_required_roles: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaidProviderPublicStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub api_key_configured: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub base_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PricingApiPublicStatus {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub signup_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProvidersStatusResponse {
    #[serde(default = "default_ollama_provider")]
    pub default_provider: String,
    pub host_hardware: HostHardwareInfo,
    pub ollama: OllamaStatusInfo,
    pub paid_providers: BTreeMap<String, PaidProviderPublicStatus>,
    #[serde(default)]
    pub pricing_apis: BTreeMap<String, PricingApiPublicStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OllamaProvisionRequest {
    #[serde(default)]
    pub required_vision_model: Option<String>,
    #[serde(default)]
    pub required_reasoning_model: Option<String>,
    #[serde(default)]
    pub required_search_model: Option<String>,
    #[serde(default = "default_true")]
    pub auto_pull: bool,
}

impl Default for OllamaProvisionRequest {
    fn default() -> Self {
        Self {
            required_vision_model: None,
            required_reasoning_model: None,
            required_search_model: None,
            auto_pull: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OllamaProvisionStatus {
    Ready,
    Pulled,
    Unavailable,
    RunnerError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OllamaProvisionResponse {
    pub status: OllamaProvisionStatus,
    #[serde(default = "default_true")]
    pub runner_healthy: bool,
    #[serde(default)]
    pub runner_error: String,
    #[serde(default)]
    pub selected_vision_model: Option<String>,
    #[serde(default)]
    pub selected_reasoning_model: Option<String>,
    #[serde(default)]
    pub selected_search_model: Option<String>,
    #[serde(default)]
    pub pulled_models: Vec<String>,
    #[serde(default)]
    pub installed_models: Vec<OllamaModelInfo>,
    #[serde(default)]
    pub scoring_log: Vec<String>,
}

// ---------------------------------------------------------------------------
// Tool Auto-Provisioning Schemas (SPEC Section 4.3)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PythonEnvToolStatus {
    pub ready: bool,
    pub executable: String,
    pub python_version: String,
    #[serde(default)]
    pub missing_packages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeFrontendToolStatus {
    pub ready: bool,
    #[serde(default)]
    pub node_version: String,
    #[serde(default)]
    pub node_modules_present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Lean4ToolStatus {
    pub ready: bool,
    pub elan_installed: bool,
    #[serde(default)]
    pub lean_version: String,
    #[serde(default)]
    pub validator_binary_built: bool,
    #[serde(default)]
    pub binary_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OllamaServiceToolStatus {
    pub ready: bool,
    pub binary_found: bool,
    pub reachable: bool,
    pub base_url: String,
    #[serde(default = "default_true")]
    pub runner_healthy: bool,
    #[serde(default)]
    pub runner_error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OllamaModelsToolStatus {
    pub ready: bool,
    #[serde(default)]
    pub selected_vision_model: Option<String>,
    #[serde(default)]
    pub selected_reasoning_model: Option<String>,
    #[serde(default)]
    pub selected_search_model: Option<String>,
    #[serde(default)]
    pub missing_required_roles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolsStatusResponse {
    pub overall_ready: bool,
    pub python_env: PythonEnvToolStatus,
    pub node_frontend: NodeFrontendToolStatus,
    pub lean4: Lean4ToolStatus,
    pub ollama_service: OllamaServiceToolStatus,
    pub ollama_models: OllamaModelsToolStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolsProvisionRequest {
    #[serde(default = "default_true")]
    pub auto_install: bool,
    #[serde(default = "default_true")]
    pub auto_start_ollama: bool,
    #[serde(default = "default_true")]
    pub auto_pull_models: bool,
    #[serde(default = "default_true")]
    pub build_lean: bool,
}

impl Default for ToolsProvisionRequest {
    fn default() -> Self {
        Self {
            auto_install: true,
            auto_start_ollama: true,
            auto_pull_models: true,
            build_lean: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolsProvisionStatus {
    Ready,
    Provisioned,
    Partial,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolsProvisionResponse {
    pub status: ToolsProvisionStatus,
    #[serde(default)]
    pub actions_taken: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
    pub tools_status: ToolsStatusResponse,
}

// ---------------------------------------------------------------------------
// Geocoding & Location Schemas
// ---------------------------------------------------------------------------

fn default_auto_upper() -> String {
    "AUTO".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GeocodeRequest {
    pub location: String,
    #[serde(default = "default_auto_upper")]
    pub display_currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CurrencyInfo {
    pub code: String,
    pub name: String,
    pub symbol: String,
    pub approx_rate_from_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LocationResponse {
    pub query: String,
    pub display_name: String,
    pub country_code: String,
    pub latitude: f64,
    pub longitude: f64,
    pub geocode_source: String,
    pub material_multiplier: f64,
    pub material_multiplier_bps: i64,
    pub labor_multiplier: f64,
    pub labor_multiplier_bps: i64,
    pub currency_code: String,
    #[serde(default)]
    pub native_currency_code: String,
    pub fx_rate_from_usd: f64,
    pub fx_source: String,
}

fn default_auto_lower() -> String {
    "auto".to_string()
}

fn default_sq_ft() -> String {
    "sq_ft".to_string()
}

fn default_project_scope() -> String {
    "new_build".to_string()
}

fn default_scope_confidence() -> String {
    "low".to_string()
}

/// Structured analysis derived by inspecting BOTH the uploaded architectural plan
/// (PDF sheets / vision notes) AND any user-provided Scope of Work text or document.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ScopeOfWorkAnalysis {
    #[serde(default = "default_project_scope")]
    pub detected_project_scope: String,
    #[serde(default = "default_scope_confidence")]
    pub scope_confidence: String,
    #[serde(default)]
    pub detected_existing_structures: Vec<String>,
    #[serde(default)]
    pub explicit_replace_structures: Vec<String>,
    #[serde(default)]
    pub detected_scope_cues: Vec<String>,
    #[serde(default)]
    pub detected_work_items: Vec<String>,
    #[serde(default)]
    pub user_scope_of_work_text: String,
    #[serde(default)]
    pub plan_notes_excerpt: String,
    #[serde(default)]
    pub plan_read_first: bool,
    #[serde(default)]
    pub plan_layer_summary: String,
    #[serde(default)]
    pub plan_sheets_analyzed: Vec<String>,
    #[serde(default)]
    pub scope_auto_applied: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BuildSpecOptions {
    #[serde(default = "default_auto_upper")]
    pub display_currency: String,
    #[serde(default = "default_project_scope")]
    pub project_scope: String,
    #[serde(default)]
    pub existing_structures: Vec<String>,
    #[serde(default)]
    pub scope_of_work: String,
    #[serde(default = "default_auto_lower")]
    pub structure_type: String,
    #[serde(default = "default_auto_lower")]
    pub rebar_spec: String,
    #[serde(default = "default_auto_lower")]
    pub ceiling_type: String,
    #[serde(default = "default_auto_lower")]
    pub roofing_type: String,
    #[serde(default = "default_auto_lower")]
    pub doors_type: String,
    #[serde(default = "default_auto_lower")]
    pub windows_type: String,
    #[serde(default = "default_auto_lower")]
    pub plumbing_type: String,
    #[serde(default = "default_auto_lower")]
    pub electrical_type: String,
    #[serde(default = "default_auto_lower")]
    pub permit_scope: String,
    #[serde(default = "default_auto_lower")]
    pub debris_scope: String,
    #[serde(default)]
    pub override_area: Option<f64>,
    #[serde(default = "default_sq_ft")]
    pub override_area_unit: String,
    #[serde(default)]
    pub override_stories: Option<i64>,
}

impl Default for BuildSpecOptions {
    fn default() -> Self {
        Self {
            display_currency: "AUTO".to_string(),
            project_scope: default_project_scope(),
            existing_structures: Vec::new(),
            scope_of_work: String::new(),
            structure_type: "auto".to_string(),
            rebar_spec: "auto".to_string(),
            ceiling_type: "auto".to_string(),
            roofing_type: "auto".to_string(),
            doors_type: "auto".to_string(),
            windows_type: "auto".to_string(),
            plumbing_type: "auto".to_string(),
            electrical_type: "auto".to_string(),
            permit_scope: "auto".to_string(),
            debris_scope: "auto".to_string(),
            override_area: None,
            override_area_unit: "sq_ft".to_string(),
            override_stories: None,
        }
    }
}

impl BuildSpecOptions {
    pub fn validate(&self) -> Result<(), String> {
        const PROJECT_SCOPE: &[&str] = &["auto", "new_build", "renovation"];
        const STRUCTURE: &[&str] = &["auto", "cement_block_rc", "wood_frame", "clay_brick_rc", "steel_frame"];
        const REBAR: &[&str] = &["auto", "standard_rc_beams", "heavy_suspended_slab", "foundation_only"];
        const CEILING: &[&str] = &["auto", "pop_ceiling", "suspended_grid", "pop_and_suspended", "drywall_ceiling", "pvc_ceiling"];
        const ROOFING: &[&str] = &["auto", "longspan_aluminum", "asphalt_shingles", "standing_seam_metal", "clay_concrete_tile", "flat_concrete_roof"];
        const DOORS: &[&str] = &["auto", "security_steel_flush", "hardwood_panel", "standard_composite", "aluminum_glass"];
        const WINDOWS: &[&str] = &["auto", "aluminum_casement", "vinyl_double_pane", "thermal_clad_wood"];
        const PLUMBING: &[&str] = &["auto", "standard_concealed", "borehole_tank_septic", "premium_copper_tankless"];
        const ELECTRICAL: &[&str] = &["auto", "standard_conduit", "solar_inverter_ready", "smart_three_phase"];
        const PERMIT: &[&str] = &["auto", "full_permits", "basic_building_permit", "none"];
        const DEBRIS: &[&str] = &["auto", "full_debris_haul", "standard_dumpster", "none"];
        const AREA_UNIT: &[&str] = &["sq_ft", "sq_m"];

        if !PROJECT_SCOPE.contains(&self.project_scope.as_str()) {
            return Err(format!("Invalid project_scope: {}", self.project_scope));
        }
        for key in &self.existing_structures {
            if !EXISTING_STRUCTURE_KEYS.contains(&key.as_str()) {
                return Err(format!("Invalid existing_structures entry: {key}"));
            }
        }
        if !STRUCTURE.contains(&self.structure_type.as_str()) {
            return Err(format!("Invalid structure_type: {}", self.structure_type));
        }
        if !REBAR.contains(&self.rebar_spec.as_str()) {
            return Err(format!("Invalid rebar_spec: {}", self.rebar_spec));
        }
        if !CEILING.contains(&self.ceiling_type.as_str()) {
            return Err(format!("Invalid ceiling_type: {}", self.ceiling_type));
        }
        if !ROOFING.contains(&self.roofing_type.as_str()) {
            return Err(format!("Invalid roofing_type: {}", self.roofing_type));
        }
        if !DOORS.contains(&self.doors_type.as_str()) {
            return Err(format!("Invalid doors_type: {}", self.doors_type));
        }
        if !WINDOWS.contains(&self.windows_type.as_str()) {
            return Err(format!("Invalid windows_type: {}", self.windows_type));
        }
        if !PLUMBING.contains(&self.plumbing_type.as_str()) {
            return Err(format!("Invalid plumbing_type: {}", self.plumbing_type));
        }
        if !ELECTRICAL.contains(&self.electrical_type.as_str()) {
            return Err(format!("Invalid electrical_type: {}", self.electrical_type));
        }
        if !PERMIT.contains(&self.permit_scope.as_str()) {
            return Err(format!("Invalid permit_scope: {}", self.permit_scope));
        }
        if !DEBRIS.contains(&self.debris_scope.as_str()) {
            return Err(format!("Invalid debris_scope: {}", self.debris_scope));
        }
        if !AREA_UNIT.contains(&self.override_area_unit.as_str()) {
            return Err(format!("Invalid override_area_unit: {}", self.override_area_unit));
        }
        if let Some(st) = self.override_stories {
            if !(1..=20).contains(&st) {
                return Err(format!("override_stories must be in 1..=20, got {st}"));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Estimate Request/Response & Internal Extraction Schemas
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedComponentSpec {
    pub name: String,
    pub category: String,
    #[serde(default)]
    pub specification: String,
    pub quantity: f64,
    pub unit: String,
}

impl ExtractedComponentSpec {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.quantity.is_finite() && self.quantity > 0.0) {
            return Err(format!("quantity must be > 0, got {}", self.quantity));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedLaborHint {
    pub trade: String,
    pub hours: f64,
}

impl ExtractedLaborHint {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.hours.is_finite() && self.hours > 0.0) {
            return Err(format!("hours must be > 0, got {}", self.hours));
        }
        Ok(())
    }
}

fn default_building_type() -> String {
    "Single-Family Residential".to_string()
}
fn default_stories() -> i64 {
    1
}
fn default_sqft() -> f64 {
    1200.0
}
fn default_dimensions() -> String {
    "40 x 30".to_string()
}
fn default_rooms() -> Vec<String> {
    vec![
        "Living Room".to_string(),
        "Kitchen".to_string(),
        "2 Bedrooms".to_string(),
        "2 Baths".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedBuildingSummary {
    #[serde(default = "default_building_type")]
    pub building_type: String,
    #[serde(default = "default_stories")]
    pub stories: i64,
    #[serde(default = "default_sqft")]
    pub footprint_sqft: f64,
    #[serde(default = "default_sqft")]
    pub conditioned_sqft: f64,
    #[serde(default = "default_dimensions")]
    pub dimensions_ft: String,
    #[serde(default = "default_rooms")]
    pub rooms: Vec<String>,
    #[serde(default)]
    pub vision_notes: String,
    #[serde(default)]
    pub detected_address: Option<String>,
}

impl Default for ExtractedBuildingSummary {
    fn default() -> Self {
        Self {
            building_type: default_building_type(),
            stories: default_stories(),
            footprint_sqft: default_sqft(),
            conditioned_sqft: default_sqft(),
            dimensions_ft: default_dimensions(),
            rooms: default_rooms(),
            vision_notes: String::new(),
            detected_address: None,
        }
    }
}

impl ExtractedBuildingSummary {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=20).contains(&self.stories) {
            return Err(format!("stories must be in 1..=20, got {}", self.stories));
        }
        if self.footprint_sqft < 50.0 {
            return Err(format!(
                "footprint_sqft must be >= 50.0, got {}",
                self.footprint_sqft
            ));
        }
        if self.conditioned_sqft < 50.0 {
            return Err(format!(
                "conditioned_sqft must be >= 50.0, got {}",
                self.conditioned_sqft
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractedDiagramData {
    pub building_summary: ExtractedBuildingSummary,
    pub components: Vec<ExtractedComponentSpec>,
    #[serde(default)]
    pub labor_hints: Vec<ExtractedLaborHint>,
}

fn default_good_grade() -> String {
    "good".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImageQualityReport {
    #[serde(default)]
    pub quality_score_before: f64,
    #[serde(default)]
    pub quality_score_after: f64,
    #[serde(default = "default_good_grade")]
    pub quality_grade_before: String,
    #[serde(default = "default_good_grade")]
    pub quality_grade_after: String,
    #[serde(default)]
    pub resolution_px: String,
    #[serde(default)]
    pub contrast_score: f64,
    #[serde(default)]
    pub sharpness_score: f64,
    #[serde(default)]
    pub was_enhanced: bool,
    #[serde(default)]
    pub enhancements_applied: Vec<String>,
}

impl Default for ImageQualityReport {
    fn default() -> Self {
        Self {
            quality_score_before: 0.0,
            quality_score_after: 0.0,
            quality_grade_before: "good".to_string(),
            quality_grade_after: "good".to_string(),
            resolution_px: String::new(),
            contrast_score: 0.0,
            sharpness_score: 0.0,
            was_enhanced: false,
            enhancements_applied: Vec::new(),
        }
    }
}

fn default_floor_level() -> i64 {
    1
}
fn default_zone_type() -> String {
    "living".to_string()
}
fn default_approx_sqft() -> f64 {
    150.0
}
fn default_pct_half() -> f64 {
    0.5
}
fn default_coord_source() -> String {
    "detected_room_polygon".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoomCodeItem {
    pub code: String,
    pub name: String,
    #[serde(default = "default_floor_level")]
    pub floor_level: i64,
    #[serde(default = "default_zone_type")]
    pub zone_type: String,
    #[serde(default = "default_approx_sqft")]
    pub approx_sqft: f64,
    #[serde(default = "default_pct_half")]
    pub x_pct: f64,
    #[serde(default = "default_pct_half")]
    pub y_pct: f64,
    #[serde(default = "default_coord_source")]
    pub coord_source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermitSpecsDetected {
    #[serde(default)]
    pub detected_sqft: Option<f64>,
    #[serde(default)]
    pub upper_sqft: Option<f64>,
    #[serde(default)]
    pub lower_sqft: Option<f64>,
    #[serde(default)]
    pub disturbed_area_sqft: Option<f64>,
    #[serde(default)]
    pub has_fire_sprinkler_nfpa13d: bool,
    #[serde(default)]
    pub has_wssc_or_public_utility_tap: bool,
    #[serde(default)]
    pub has_geotech_certification: bool,
    #[serde(default)]
    pub has_brick_veneer: bool,
    #[serde(default)]
    pub has_finished_basement: bool,
    #[serde(default)]
    pub detected_drivers: Vec<String>,
}

fn default_selected_page() -> usize {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagramInspectResponse {
    pub filename: String,
    pub format: String,
    pub page_count: usize,
    #[serde(default = "default_selected_page")]
    pub selected_page: usize,
    pub preview_data_url: String,
    pub image_quality: ImageQualityReport,
    #[serde(default)]
    pub detected_address: Option<String>,
    #[serde(default)]
    pub permit_specs: Option<PermitSpecsDetected>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiagramInfo {
    pub filename: String,
    pub format: String,
    pub page_count: usize,
    #[serde(default = "default_selected_page")]
    pub selected_page: usize,
    pub preview_data_url: String,
    #[serde(default)]
    pub annotated_preview_data_url: Option<String>,
    #[serde(default)]
    pub image_quality: Option<ImageQualityReport>,
    #[serde(default)]
    pub detected_address: Option<String>,
    #[serde(default)]
    pub address_auto_applied: bool,
    #[serde(default)]
    pub permit_specs: Option<PermitSpecsDetected>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    #[serde(default)]
    pub room_schedule: Vec<RoomCodeItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AIProviderUsedInfo {
    pub provider: String,
    #[serde(default)]
    pub vision_model: Option<String>,
    #[serde(default)]
    pub reasoning_model: Option<String>,
    #[serde(default)]
    pub search_model: Option<String>,
    #[serde(default)]
    pub auto_provisioned: bool,
    #[serde(default)]
    pub pulled_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BuildingSummary {
    pub building_type: String,
    pub stories: i64,
    pub footprint_sqft: f64,
    pub conditioned_sqft: f64,
    pub dimensions_ft: String,
    pub rooms: Vec<String>,
    #[serde(default)]
    pub vision_notes: String,
    #[serde(default)]
    pub detected_address: Option<String>,
}

impl BuildingSummary {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=20).contains(&self.stories) {
            return Err(format!("stories must be in 1..=20, got {}", self.stories));
        }
        if self.footprint_sqft < 50.0 {
            return Err(format!(
                "footprint_sqft must be >= 50.0, got {}",
                self.footprint_sqft
            ));
        }
        if self.conditioned_sqft < 50.0 {
            return Err(format!(
                "conditioned_sqft must be >= 50.0, got {}",
                self.conditioned_sqft
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TierKey {
    Low,
    Medium,
    High,
}

impl TierKey {
    pub fn as_str(&self) -> &'static str {
        match self {
            TierKey::Low => "low",
            TierKey::Medium => "medium",
            TierKey::High => "high",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PricingSource {
    LiveApi,
    LiveWeb,
    RegionalBaselineFallback,
    DeveloperOverride,
}

impl PricingSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            PricingSource::LiveApi => "live_api",
            PricingSource::LiveWeb => "live_web",
            PricingSource::RegionalBaselineFallback => "regional_baseline_fallback",
            PricingSource::DeveloperOverride => "developer_override",
        }
    }
}

fn default_tier_medium() -> TierKey {
    TierKey::Medium
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetailerQuote {
    pub retailer: String,
    pub title: String,
    pub price_usd: f64,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default = "default_tier_medium")]
    pub tier: TierKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaterialLineItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub specification: String,
    pub quantity: f64,
    pub qty_milli: i64,
    pub unit: String,
    pub base_unit_cost_usd: f64,
    pub base_unit_cost_cents: i64,
    pub adjusted_unit_cost_usd: f64,
    pub adjusted_unit_cost_cents: i64,
    pub adjusted_total_usd: f64,
    pub adjusted_total_cents: i64,
    #[serde(default)]
    pub low_unit_cost_usd: f64,
    #[serde(default)]
    pub low_unit_cost_cents: i64,
    #[serde(default)]
    pub high_unit_cost_usd: f64,
    #[serde(default)]
    pub high_unit_cost_cents: i64,
    #[serde(default)]
    pub low_total_usd: f64,
    #[serde(default)]
    pub low_total_cents: i64,
    #[serde(default)]
    pub high_total_usd: f64,
    #[serde(default)]
    pub high_total_cents: i64,
    #[serde(default)]
    pub retailer_quotes: Vec<RetailerQuote>,
    pub pricing_source: PricingSource,
    pub source_name: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LaborLineItem {
    pub id: String,
    pub trade: String,
    pub hours: f64,
    pub hours_milli: i64,
    pub base_hourly_rate_usd: f64,
    pub base_hourly_rate_cents: i64,
    pub adjusted_hourly_rate_usd: f64,
    pub adjusted_hourly_rate_cents: i64,
    pub adjusted_total_usd: f64,
    pub adjusted_total_cents: i64,
    pub pricing_source: PricingSource,
    pub source_name: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateTotals {
    pub material_base_total_cents: i64,
    pub material_adjusted_total_cents: i64,
    pub labor_base_total_cents: i64,
    pub labor_adjusted_total_cents: i64,
    pub subtotal_adjusted_cents: i64,
    pub overhead_bps: i64,
    pub overhead_cents: i64,
    pub grand_total_cents: i64,
    pub material_adjusted_total_usd: f64,
    pub labor_adjusted_total_usd: f64,
    pub subtotal_adjusted_usd: f64,
    pub overhead_usd: f64,
    pub grand_total_usd: f64,
    pub grand_total_local_currency: f64,
    pub currency_code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PricingSummary {
    pub live_api_count: usize,
    pub live_web_count: usize,
    pub fallback_count: usize,
    #[serde(default)]
    pub retailer_quotes_count: usize,
    #[serde(default)]
    pub search_model_used: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TierEstimate {
    pub tier: TierKey,
    pub label: String,
    pub description: String,
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub lean_validation: ValidationResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateTiers {
    pub low: TierEstimate,
    pub medium: TierEstimate,
    pub high: TierEstimate,
}

fn default_process_workers() -> usize {
    1
}

fn default_parallel_mode() -> String {
    "multiprocess".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PipelineTimingInfo {
    #[serde(default)]
    pub diagram_ms: u64,
    #[serde(default)]
    pub ai_ms: u64,
    #[serde(default)]
    pub geocode_ms: u64,
    #[serde(default)]
    pub pricing_ms: u64,
    #[serde(default)]
    pub lean_ms: u64,
    #[serde(default)]
    pub total_ms: u64,
    #[serde(default = "default_process_workers")]
    pub process_workers: usize,
    #[serde(default = "default_parallel_mode")]
    pub parallel_mode: String,
}

impl Default for PipelineTimingInfo {
    fn default() -> Self {
        Self {
            diagram_ms: 0,
            ai_ms: 0,
            geocode_ms: 0,
            pricing_ms: 0,
            lean_ms: 0,
            total_ms: 0,
            process_workers: 1,
            parallel_mode: "multiprocess".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReportCertificate {
    pub certificate_id: String,
    pub verified: bool,
    pub verified_at_utc: String,
    pub report_sha256: String,
    #[serde(default = "default_lean_version")]
    pub lean_version: String,
    #[serde(default = "default_theorem_ref")]
    pub theorem_ref: String,
    pub all_tiers_verified: bool,
    pub tier_ordering_verified: bool,
    #[serde(default)]
    pub cross_tier_consistency_verified: bool,
    #[serde(default)]
    pub renovation_scope_verified: bool,
    #[serde(default)]
    pub fx_conversion_verified: bool,
    #[serde(default)]
    pub phase_conservation_verified: bool,
    #[serde(default)]
    pub checked_invariants: Vec<String>,
    #[serde(default)]
    pub tier_results: BTreeMap<String, ValidationResult>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReportVerifyRequest {
    pub estimate_id: String,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub benchmark_comparison: Option<BenchmarkComparison>,
}

fn default_medium_str() -> String {
    "medium".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExcelReportRequest {
    pub estimate_id: String,
    #[serde(default = "default_medium_str")]
    pub active_tier: String,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub diagram: Option<serde_json::Value>,
    #[serde(default)]
    pub benchmark_comparison: Option<serde_json::Value>,
    #[serde(default)]
    pub rl_learning: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaterialEditOverride {
    pub id: String,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub adjusted_unit_cost_usd: Option<f64>,
    #[serde(default)]
    pub agreed: bool,
}

impl MaterialEditOverride {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(q) = self.quantity {
            if !(q.is_finite() && q > 0.0) {
                return Err(format!("material edit '{}' quantity must be > 0, got {q}", self.id));
            }
        }
        if let Some(c) = self.adjusted_unit_cost_usd {
            if !(c.is_finite() && c > 0.0) {
                return Err(format!(
                    "material edit '{}' adjusted_unit_cost_usd must be > 0, got {c}",
                    self.id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LaborEditOverride {
    pub id: String,
    #[serde(default)]
    pub hours: Option<f64>,
    #[serde(default)]
    pub adjusted_hourly_rate_usd: Option<f64>,
    #[serde(default)]
    pub agreed: bool,
}

impl LaborEditOverride {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(h) = self.hours {
            if !(h.is_finite() && h > 0.0) {
                return Err(format!("labor edit '{}' hours must be > 0, got {h}", self.id));
            }
        }
        if let Some(r) = self.adjusted_hourly_rate_usd {
            if !(r.is_finite() && r > 0.0) {
                return Err(format!(
                    "labor edit '{}' adjusted_hourly_rate_usd must be > 0, got {r}",
                    self.id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateRecalculateRequest {
    pub estimate_id: String,
    #[serde(default = "default_tier_medium")]
    pub active_tier: TierKey,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub overhead_bps: Option<i64>,
    #[serde(default)]
    pub material_edits: Vec<MaterialEditOverride>,
    #[serde(default)]
    pub labor_edits: Vec<LaborEditOverride>,
    #[serde(default = "default_true")]
    pub teach_rl: bool,
}

impl EstimateRecalculateRequest {
    pub fn validate(&self) -> Result<(), String> {
        self.building_summary.validate()?;
        if let Some(oh) = self.overhead_bps {
            if !(0..=5000).contains(&oh) {
                return Err(format!("overhead_bps must be in 0..=5000, got {oh}"));
            }
        }
        for m in &self.material_edits {
            m.validate()?;
        }
        for l in &self.labor_edits {
            l.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateRecalculateResponse {
    pub estimate_id: String,
    pub active_tier: TierKey,
    pub tiers: EstimateTiers,
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub lean_validation: ValidationResult,
    pub report_certificate: ReportCertificate,
    #[serde(default)]
    pub benchmark_comparison: Option<BenchmarkComparison>,
    #[serde(default)]
    pub overrides_applied: usize,
    #[serde(default)]
    pub rl_updates_applied: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLPolicyArmStatus {
    pub arm_id: String,
    pub label: String,
    #[serde(default)]
    pub pulls: i64,
    #[serde(default)]
    pub avg_reward: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLPricingCalibration {
    pub country_code: String,
    pub category: String,
    pub unit_key: String,
    pub learned_multiplier: f64,
    pub learned_unit_usd: f64,
    pub sample_count: i64,
    pub avg_td_error_pct: f64,
    pub last_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLLearningStep {
    #[serde(default = "default_true")]
    pub episode_recorded: bool,
    #[serde(default)]
    pub total_episodes: i64,
    pub policy_arm: String,
    pub policy_arm_label: String,
    pub context_key: String,
    pub extraction_reward: f64,
    pub pricing_reward: f64,
    pub lean_reward: f64,
    pub total_reward: f64,
    #[serde(default)]
    pub pricing_updates_applied: usize,
    #[serde(default)]
    pub lessons_applied: Vec<String>,
}

fn default_lean_pass_rate() -> f64 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLStatusResponse {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub db_path: String,
    #[serde(default)]
    pub total_episodes: i64,
    #[serde(default)]
    pub feedback_count: i64,
    #[serde(default)]
    pub avg_total_reward: f64,
    #[serde(default)]
    pub avg_extraction_reward: f64,
    #[serde(default)]
    pub avg_pricing_reward: f64,
    #[serde(default = "default_lean_pass_rate")]
    pub lean_pass_rate_pct: f64,
    #[serde(default)]
    pub learned_pricing_entries: i64,
    #[serde(default)]
    pub learned_extraction_lessons: i64,
    #[serde(default)]
    pub extraction_arms: Vec<RLPolicyArmStatus>,
    #[serde(default)]
    pub top_pricing_calibrations: Vec<RLPricingCalibration>,
    #[serde(default)]
    pub recent_lessons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLFeedbackItem {
    pub name: String,
    pub category: String,
    pub unit: String,
    pub actual_unit_usd: f64,
    #[serde(default)]
    pub static_baseline_usd: Option<f64>,
    #[serde(default)]
    pub country_code: Option<String>,
}

impl RLFeedbackItem {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.actual_unit_usd.is_finite() && self.actual_unit_usd > 0.0) {
            return Err(format!(
                "actual_unit_usd must be > 0, got {}",
                self.actual_unit_usd
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLFeedbackRequest {
    pub estimate_id: String,
    #[serde(default)]
    pub rating: Option<i64>,
    #[serde(default)]
    pub extraction_note: String,
    #[serde(default)]
    pub price_corrections: Vec<RLFeedbackItem>,
}

impl RLFeedbackRequest {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(r) = self.rating {
            if !(1..=5).contains(&r) {
                return Err(format!("rating must be in 1..=5, got {r}"));
            }
        }
        for item in &self.price_corrections {
            item.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RLFeedbackResponse {
    pub feedback_id: String,
    pub estimate_id: String,
    pub reward_delta: f64,
    pub pricing_updates_applied: usize,
    pub extraction_lesson_stored: bool,
    pub rl_status: RLStatusResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkPhaseBreakdown {
    pub phase: String,
    pub low_usd: f64,
    pub medium_usd: f64,
    pub high_usd: f64,
    #[serde(default)]
    pub low_cents: i64,
    #[serde(default)]
    pub medium_cents: i64,
    #[serde(default)]
    pub high_cents: i64,
    pub share_of_total_pct: f64,
}

fn default_benchmark_year() -> i32 {
    2026
}
fn default_one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BenchmarkComparison {
    pub region_label: String,
    #[serde(default = "default_benchmark_year")]
    pub benchmark_year: i32,
    #[serde(default = "default_one")]
    pub year_escalation_factor: f64,
    pub benchmark_source: String,
    pub hard_cost_low_psf: f64,
    pub hard_cost_mid_psf: f64,
    pub hard_cost_high_psf: f64,
    pub hard_cost_low_psm: f64,
    pub hard_cost_high_psm: f64,
    pub benchmark_total_low_usd: f64,
    pub benchmark_total_mid_usd: f64,
    pub benchmark_total_high_usd: f64,
    pub estimate_medium_all_in_psf: f64,
    pub estimate_medium_hard_psf: f64,
    pub variance_vs_mid_pct: f64,
    pub in_benchmark_range: bool,
    #[serde(default)]
    pub mandatory_fire_sprinkler: bool,
    #[serde(default)]
    pub local_cost_drivers: Vec<String>,
    #[serde(default)]
    pub detected_permit_drivers: Vec<String>,
    #[serde(default)]
    pub five_phase_breakdown: Vec<BenchmarkPhaseBreakdown>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateResponse {
    pub estimate_id: String,
    pub diagram: DiagramInfo,
    pub ai_provider_used: AIProviderUsedInfo,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub pricing_summary: PricingSummary,
    pub lean_validation: ValidationResult,
    #[serde(default)]
    pub tiers: Option<EstimateTiers>,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub report_certificate: Option<ReportCertificate>,
    #[serde(default)]
    pub timing: Option<PipelineTimingInfo>,
    #[serde(default)]
    pub rl_step: Option<RLLearningStep>,
    #[serde(default)]
    pub benchmark_comparison: Option<BenchmarkComparison>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    #[serde(default)]
    pub chat_history: Vec<EstimateChatMessage>,
}

// ---------------------------------------------------------------------------
// Renovation Scope Toggle & Interactive Estimate Change Chatbox Schemas
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateChatMessage {
    pub message_id: i64,
    pub estimate_id: String,
    pub created_at_utc: String,
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub changes_applied: Vec<String>,
    #[serde(default)]
    pub before_grand_total_usd: Option<f64>,
    #[serde(default)]
    pub after_grand_total_usd: Option<f64>,
    #[serde(default)]
    pub revision_number: Option<i64>,
    #[serde(default)]
    pub previous_revision_number: Option<i64>,
    #[serde(default)]
    pub engine_used: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateChatHistoryResponse {
    pub estimate_id: String,
    pub count: usize,
    #[serde(default)]
    pub messages: Vec<EstimateChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateScopeRequest {
    pub estimate_id: String,
    #[serde(default = "default_project_scope")]
    pub project_scope: String,
    #[serde(default)]
    pub existing_structures: Vec<String>,
    #[serde(default)]
    pub scope_of_work: String,
    #[serde(default = "default_tier_medium")]
    pub active_tier: TierKey,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub permit_specs: Option<PermitSpecsDetected>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
}

impl EstimateScopeRequest {
    pub fn validate(&self) -> Result<(), String> {
        self.building_summary.validate()?;
        if !matches!(self.project_scope.as_str(), "new_build" | "renovation") {
            return Err(format!("Invalid project_scope: {}", self.project_scope));
        }
        for key in &self.existing_structures {
            if !EXISTING_STRUCTURE_KEYS.contains(&key.as_str()) {
                return Err(format!("Invalid existing_structures entry: {key}"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateScopeResponse {
    pub estimate_id: String,
    pub active_tier: TierKey,
    pub project_scope: String,
    pub existing_structures: Vec<String>,
    pub changes_applied: Vec<String>,
    pub before_grand_total_usd: f64,
    pub after_grand_total_usd: f64,
    #[serde(default)]
    pub revision_number: Option<i64>,
    #[serde(default)]
    pub previous_revision_number: Option<i64>,
    pub build_spec_applied: BuildSpecOptions,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub lean_validation: ValidationResult,
    pub report_certificate: ReportCertificate,
    #[serde(default)]
    pub benchmark_comparison: Option<BenchmarkComparison>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateChatRequest {
    pub estimate_id: String,
    pub message: String,
    #[serde(default = "default_tier_medium")]
    pub active_tier: TierKey,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    pub permit_specs: Option<PermitSpecsDetected>,
    #[serde(default)]
    pub scope_of_work: String,
    #[serde(default)]
    pub plan_notes: String,
    #[serde(default)]
    pub room_schedule: Vec<RoomCodeItem>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    #[serde(default = "default_ollama_provider")]
    pub ai_provider: String,
    #[serde(default)]
    pub ai_api_key: String,
    #[serde(default)]
    pub ai_model: String,
    #[serde(default)]
    pub ai_base_url: String,
    #[serde(default = "default_true")]
    pub teach_rl: bool,
}

impl EstimateChatRequest {
    pub fn validate(&self) -> Result<(), String> {
        self.building_summary.validate()?;
        let trimmed = self.message.trim();
        if trimmed.is_empty() {
            return Err("Chat message cannot be empty.".to_string());
        }
        if trimmed.chars().count() > 4000 {
            return Err("Chat message exceeds maximum length of 4,000 characters.".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateChatResponse {
    pub estimate_id: String,
    pub active_tier: TierKey,
    pub reply: String,
    pub engine_used: String,
    #[serde(default)]
    pub changes_applied: Vec<String>,
    pub updated: bool,
    #[serde(default)]
    pub revision_number: Option<i64>,
    #[serde(default)]
    pub previous_revision_number: Option<i64>,
    pub before_grand_total_usd: f64,
    pub after_grand_total_usd: f64,
    #[serde(default)]
    pub build_spec_applied: Option<BuildSpecOptions>,
    pub building_summary: BuildingSummary,
    pub location: LocationResponse,
    pub tiers: EstimateTiers,
    pub materials: Vec<MaterialLineItem>,
    pub labor: Vec<LaborLineItem>,
    pub totals: EstimateTotals,
    pub lean_validation: ValidationResult,
    pub report_certificate: ReportCertificate,
    #[serde(default)]
    pub benchmark_comparison: Option<BenchmarkComparison>,
    #[serde(default)]
    pub scope_analysis: Option<ScopeOfWorkAnalysis>,
    #[serde(default)]
    pub chat_history: Vec<EstimateChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedEstimateSummary {
    pub estimate_id: String,
    pub created_at_utc: String,
    pub updated_at_utc: String,
    pub property_location: String,
    pub country_code: String,
    pub plan_filename: String,
    pub conditioned_sqft: f64,
    pub active_tier: String,
    pub display_currency: String,
    pub grand_total_usd: f64,
    pub low_total_usd: f64,
    pub high_total_usd: f64,
    pub lean_verified: bool,
    pub certificate_id: String,
    #[serde(default)]
    pub overrides_applied: i64,
    #[serde(default)]
    pub live_priced_count: i64,
    #[serde(default)]
    pub total_line_count: i64,
    #[serde(default)]
    pub revision_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedEstimateListResponse {
    pub count: usize,
    #[serde(default)]
    pub estimates: Vec<SavedEstimateSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateRevisionSummary {
    pub revision_id: i64,
    pub estimate_id: String,
    pub revision_number: i64,
    pub created_at_utc: String,
    pub event_type: String,
    pub summary_note: String,
    pub active_tier: String,
    pub display_currency: String,
    pub grand_total_usd: f64,
    pub low_total_usd: f64,
    pub high_total_usd: f64,
    #[serde(default)]
    pub overrides_applied: i64,
    pub lean_verified: bool,
    pub certificate_id: String,
    pub report_sha256: String,
    #[serde(default)]
    pub property_location: String,
    #[serde(default)]
    pub plan_filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EstimateRevisionListResponse {
    pub estimate_id: String,
    pub count: usize,
    #[serde(default)]
    pub revisions: Vec<EstimateRevisionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GlobalHistoryListResponse {
    pub count: usize,
    #[serde(default)]
    pub revisions: Vec<EstimateRevisionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EstimateAgreementsRequest {
    #[serde(default)]
    pub agreed_materials: Vec<String>,
    #[serde(default)]
    pub agreed_labor: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersistenceStatusResponse {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub db_path: String,
    #[serde(default)]
    pub db_size_bytes: u64,
    #[serde(default)]
    pub saved_estimates_count: i64,
    #[serde(default)]
    pub saved_revisions_count: i64,
    #[serde(default)]
    pub cached_macro_series_count: i64,
    #[serde(default)]
    pub cached_retailer_queries_count: i64,
    #[serde(default)]
    pub cached_geocodes_count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_categories_match_lean_validator_exactly() {
        assert_eq!(CANONICAL_CATEGORIES.len(), 15);
        assert_eq!(
            CANONICAL_CATEGORIES,
            [
                "foundation",
                "masonry_concrete",
                "framing",
                "roofing",
                "ceiling",
                "exterior",
                "windows_doors",
                "plumbing",
                "electrical",
                "hvac",
                "interior_finishes",
                "insulation",
                "sitework",
                "permits_approvals",
                "debris_waste",
            ]
        );
    }

    #[test]
    fn schema_validation_bounds_enforced() {
        let mut bs = ExtractedBuildingSummary::default();
        assert!(bs.validate().is_ok());

        bs.stories = 0;
        assert!(bs.validate().is_err());
        bs.stories = 21;
        assert!(bs.validate().is_err());
        bs.stories = 20;
        bs.footprint_sqft = 49.9;
        assert!(bs.validate().is_err());
        bs.footprint_sqft = 50.0;
        bs.conditioned_sqft = 49.9;
        assert!(bs.validate().is_err());
        bs.conditioned_sqft = 50.0;
        assert!(bs.validate().is_ok());

        let bad_mat = ExtractedComponentSpec {
            name: "X".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 0.0,
            unit: "ea".into(),
        };
        assert!(bad_mat.validate().is_err());

        let bad_lab = ExtractedLaborHint {
            trade: "Framing".into(),
            hours: -1.0,
        };
        assert!(bad_lab.validate().is_err());

        let lean_ok = LeanEstimateInput {
            footprint_sqft_milli: 1_000_000,
            conditioned_sqft_milli: 1_000_000,
            stories: 1,
            material_multiplier_bps: 10_000,
            labor_multiplier_bps: 10_000,
            overhead_bps: 5000,
            material_adjusted_total_cents: 100,
            labor_adjusted_total_cents: 100,
            subtotal_adjusted_cents: 200,
            overhead_cents: 100,
            grand_total_cents: 300,
            components: vec![],
            labor: vec![],
        };
        assert!(lean_ok.validate_bounds().is_ok());
        let mut lean_bad = lean_ok.clone();
        lean_bad.overhead_bps = 5001;
        assert!(lean_bad.validate_bounds().is_err());
        lean_bad.overhead_bps = -1;
        assert!(lean_bad.validate_bounds().is_err());
    }
}
