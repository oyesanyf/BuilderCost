from __future__ import annotations

from typing import Any, Literal, Optional
from pydantic import BaseModel, Field


CANONICAL_CATEGORIES: tuple[str, ...] = (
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
)


# ---------------------------------------------------------------------------
# Lean 4 Validator Contract Schemas (SPEC Section 4.2)
# ---------------------------------------------------------------------------

class LeanComponentInput(BaseModel):
    name: str
    category: str
    unit: str
    qty_milli: int
    base_unit_cost_cents: int
    adjusted_unit_cost_cents: int
    adjusted_total_cents: int


class LeanLaborInput(BaseModel):
    trade: str
    hours_milli: int
    base_hourly_rate_cents: int
    adjusted_hourly_rate_cents: int
    adjusted_total_cents: int


class LeanEstimateInput(BaseModel):
    footprint_sqft_milli: int
    conditioned_sqft_milli: int
    stories: int
    material_multiplier_bps: int
    labor_multiplier_bps: int
    overhead_bps: int
    material_adjusted_total_cents: int
    labor_adjusted_total_cents: int
    subtotal_adjusted_cents: int
    overhead_cents: int
    grand_total_cents: int
    components: list[LeanComponentInput]
    labor: list[LeanLaborInput]


class LeanComputedTotals(BaseModel):
    material_adjusted_total_cents: int = 0
    labor_adjusted_total_cents: int = 0
    subtotal_adjusted_cents: int = 0
    overhead_cents: int = 0
    grand_total_cents: int = 0


class ValidationResult(BaseModel):
    valid: bool
    exit_code: int
    lean_version: str = "4.36.0"
    theorem_ref: str = "BuilderCost.validateEstimate_sound"
    checked_invariants: list[str] = Field(default_factory=list)
    errors: list[str] = Field(default_factory=list)
    computed: Optional[LeanComputedTotals] = None


# ---------------------------------------------------------------------------
# Health, Providers & Provisioning Schemas (SPEC Section 4.3)
# ---------------------------------------------------------------------------

class HealthResponse(BaseModel):
    status: str
    lean_validator_ready: bool
    ollama_reachable: bool
    default_ai_provider: str = "ollama"


class HostHardwareInfo(BaseModel):
    ram_gb: float
    gpu_name: str
    has_discrete_nvidia_gpu: bool
    recommended_max_model_gb: float


class OllamaModelInfo(BaseModel):
    name: str
    size_bytes: int = 0
    size_gb: float = 0.0
    parameter_size: str = ""
    param_billions: float = 0.0
    quantization_level: str = ""
    family: str = ""
    capabilities: list[str] = Field(default_factory=list)
    vision_score: float = 0.0
    reasoning_score: float = 0.0
    search_score: float = 0.0
    compatible: bool = True


class OllamaStatusInfo(BaseModel):
    base_url: str
    reachable: bool
    installed_models: list[OllamaModelInfo] = Field(default_factory=list)
    selected_vision_model: Optional[str] = None
    selected_reasoning_model: Optional[str] = None
    selected_search_model: Optional[str] = None
    missing_required_roles: list[str] = Field(default_factory=list)


class PaidProviderPublicStatus(BaseModel):
    enabled: bool = False
    api_key_configured: bool = False
    model: str = ""
    base_url: str = ""


class PricingApiPublicStatus(BaseModel):
    configured: bool = False
    label: str = ""
    tier: str = ""
    signup_url: str = ""


class ProvidersStatusResponse(BaseModel):
    default_provider: str = "ollama"
    host_hardware: HostHardwareInfo
    ollama: OllamaStatusInfo
    paid_providers: dict[str, PaidProviderPublicStatus]
    pricing_apis: dict[str, PricingApiPublicStatus] = Field(default_factory=dict)


class OllamaProvisionRequest(BaseModel):
    required_vision_model: Optional[str] = None
    required_reasoning_model: Optional[str] = None
    required_search_model: Optional[str] = None
    auto_pull: bool = True


class OllamaProvisionResponse(BaseModel):
    status: Literal["ready", "pulled", "unavailable"]
    selected_vision_model: Optional[str] = None
    selected_reasoning_model: Optional[str] = None
    selected_search_model: Optional[str] = None
    pulled_models: list[str] = Field(default_factory=list)
    installed_models: list[OllamaModelInfo] = Field(default_factory=list)
    scoring_log: list[str] = Field(default_factory=list)


# ---------------------------------------------------------------------------
# Tool Auto-Provisioning Schemas (SPEC Section 4.3)
# ---------------------------------------------------------------------------

class PythonEnvToolStatus(BaseModel):
    ready: bool
    executable: str
    python_version: str
    missing_packages: list[str] = Field(default_factory=list)


class NodeFrontendToolStatus(BaseModel):
    ready: bool
    node_version: str = ""
    node_modules_present: bool = False


class Lean4ToolStatus(BaseModel):
    ready: bool
    elan_installed: bool
    lean_version: str = ""
    validator_binary_built: bool = False
    binary_path: str = ""


class OllamaServiceToolStatus(BaseModel):
    ready: bool
    binary_found: bool
    reachable: bool
    base_url: str


class OllamaModelsToolStatus(BaseModel):
    ready: bool
    selected_vision_model: Optional[str] = None
    selected_reasoning_model: Optional[str] = None
    selected_search_model: Optional[str] = None
    missing_required_roles: list[str] = Field(default_factory=list)


class ToolsStatusResponse(BaseModel):
    overall_ready: bool
    python_env: PythonEnvToolStatus
    node_frontend: NodeFrontendToolStatus
    lean4: Lean4ToolStatus
    ollama_service: OllamaServiceToolStatus
    ollama_models: OllamaModelsToolStatus


class ToolsProvisionRequest(BaseModel):
    auto_install: bool = True
    auto_start_ollama: bool = True
    auto_pull_models: bool = True
    build_lean: bool = True


class ToolsProvisionResponse(BaseModel):
    status: Literal["ready", "provisioned", "partial"]
    actions_taken: list[str] = Field(default_factory=list)
    errors: list[str] = Field(default_factory=list)
    tools_status: ToolsStatusResponse


# ---------------------------------------------------------------------------
# Geocoding & Location Schemas
# ---------------------------------------------------------------------------

class GeocodeRequest(BaseModel):
    location: str
    display_currency: str = "AUTO"


class CurrencyInfo(BaseModel):
    code: str
    name: str
    symbol: str
    approx_rate_from_usd: float


class LocationResponse(BaseModel):
    query: str
    display_name: str
    country_code: str
    latitude: float
    longitude: float
    geocode_source: str
    material_multiplier: float
    material_multiplier_bps: int
    labor_multiplier: float
    labor_multiplier_bps: int
    currency_code: str
    native_currency_code: str = ""
    fx_rate_from_usd: float
    fx_source: str


class BuildSpecOptions(BaseModel):
    display_currency: str = "AUTO"
    project_mode: Literal["auto", "new_build", "renovation", "addition_remodel"] = "auto"
    renovation_scope: Literal[
        "auto",
        "cosmetic_refresh",
        "kitchen_bath",
        "interior_gut",
        "basement_finish",
        "structural_remodel",
    ] = "auto"
    addition_sqft: Optional[float] = None
    renovation_rooms: str = ""
    structure_type: Literal["auto", "cement_block_rc", "wood_frame", "clay_brick_rc", "steel_frame"] = "auto"
    rebar_spec: Literal["auto", "standard_rc_beams", "heavy_suspended_slab", "foundation_only"] = "auto"
    ceiling_type: Literal["auto", "pop_ceiling", "suspended_grid", "pop_and_suspended", "drywall_ceiling", "pvc_ceiling"] = "auto"
    roofing_type: Literal["auto", "longspan_aluminum", "asphalt_shingles", "standing_seam_metal", "clay_concrete_tile", "flat_concrete_roof"] = "auto"
    doors_type: Literal["auto", "security_steel_flush", "hardwood_panel", "standard_composite", "aluminum_glass"] = "auto"
    windows_type: Literal["auto", "aluminum_casement", "vinyl_double_pane", "thermal_clad_wood"] = "auto"
    plumbing_type: Literal["auto", "standard_concealed", "borehole_tank_septic", "premium_copper_tankless"] = "auto"
    electrical_type: Literal["auto", "standard_conduit", "solar_inverter_ready", "smart_three_phase"] = "auto"
    permit_scope: Literal["auto", "full_permits", "basic_building_permit", "none"] = "auto"
    debris_scope: Literal["auto", "full_debris_haul", "standard_dumpster", "none"] = "auto"
    override_area: Optional[float] = None
    override_area_unit: Literal["sq_ft", "sq_m"] = "sq_ft"
    override_stories: Optional[int] = None


# ---------------------------------------------------------------------------
# Estimate Request/Response & Internal Extraction Schemas
# ---------------------------------------------------------------------------

class ExtractedComponentSpec(BaseModel):
    name: str
    category: str
    specification: str = ""
    quantity: float
    unit: str


class ExtractedLaborHint(BaseModel):
    trade: str
    hours: float


class ExtractedBuildingSummary(BaseModel):
    building_type: str = "Single-Family Residential"
    project_mode: str = "new_build"
    renovation_scope: Optional[str] = None
    stories: int = 1
    footprint_sqft: float = 1200.0
    conditioned_sqft: float = 1200.0
    dimensions_ft: str = "40 x 30"
    rooms: list[str] = Field(default_factory=lambda: ["Living Room", "Kitchen", "2 Bedrooms", "2 Baths"])
    vision_notes: str = ""
    detected_address: Optional[str] = None


class ExtractedDiagramData(BaseModel):
    building_summary: ExtractedBuildingSummary
    components: list[ExtractedComponentSpec]
    labor_hints: list[ExtractedLaborHint] = Field(default_factory=list)


class ImageQualityReport(BaseModel):
    quality_score_before: float = 0.0
    quality_score_after: float = 0.0
    quality_grade_before: Literal["poor", "fair", "good"] = "good"
    quality_grade_after: Literal["poor", "fair", "good"] = "good"
    resolution_px: str = ""
    contrast_score: float = 0.0
    sharpness_score: float = 0.0
    was_enhanced: bool = False
    enhancements_applied: list[str] = Field(default_factory=list)


class RoomCodeItem(BaseModel):
    code: str
    name: str
    floor_level: int = 1
    zone_type: str = "living"
    approx_sqft: float = 150.0
    x_pct: float = 0.5
    y_pct: float = 0.5
    coord_source: Literal["pdf_vector_layout", "detected_room_polygon", "architectural_grid"] = "detected_room_polygon"


class PermitSpecsDetected(BaseModel):
    detected_sqft: Optional[float] = None
    upper_sqft: Optional[float] = None
    lower_sqft: Optional[float] = None
    disturbed_area_sqft: Optional[float] = None
    has_fire_sprinkler_nfpa13d: bool = False
    has_wssc_or_public_utility_tap: bool = False
    has_geotech_certification: bool = False
    has_brick_veneer: bool = False
    has_finished_basement: bool = False
    detected_drivers: list[str] = Field(default_factory=list)
    detected_project_mode: Literal["new_build", "renovation", "addition_remodel"] = "new_build"
    detected_renovation_scope: Optional[str] = None
    has_demolition_plan: bool = False
    has_existing_to_remain: bool = False
    has_addition_scope: bool = False
    renovation_sheets_detected: list[str] = Field(default_factory=list)
    renovation_cues: list[str] = Field(default_factory=list)
    affected_sqft: Optional[float] = None
    addition_detected_sqft: Optional[float] = None
    detected_rooms: list[str] = Field(default_factory=list)
    plan_extracted_notes: list[str] = Field(default_factory=list)


class DiagramInspectResponse(BaseModel):
    filename: str
    format: str
    page_count: int
    selected_page: int = 1
    preview_data_url: str
    image_quality: ImageQualityReport
    detected_address: Optional[str] = None
    permit_specs: Optional[PermitSpecsDetected] = None


class DiagramInfo(BaseModel):
    filename: str
    format: str
    page_count: int
    selected_page: int = 1
    preview_data_url: str
    annotated_preview_data_url: Optional[str] = None
    image_quality: Optional[ImageQualityReport] = None
    detected_address: Optional[str] = None
    address_auto_applied: bool = False
    permit_specs: Optional[PermitSpecsDetected] = None
    room_schedule: list[RoomCodeItem] = Field(default_factory=list)


class AIProviderUsedInfo(BaseModel):
    provider: str
    vision_model: Optional[str] = None
    reasoning_model: Optional[str] = None
    search_model: Optional[str] = None
    auto_provisioned: bool = False
    pulled_models: list[str] = Field(default_factory=list)


class BuildingSummary(BaseModel):
    building_type: str
    project_mode: str = "new_build"
    renovation_scope: Optional[str] = None
    stories: int
    footprint_sqft: float
    conditioned_sqft: float
    dimensions_ft: str
    rooms: list[str]
    vision_notes: str = ""
    detected_address: Optional[str] = None


class RetailerQuote(BaseModel):
    retailer: str
    title: str
    price_usd: float
    url: Optional[str] = None
    tier: Literal["low", "medium", "high"] = "medium"


class MaterialLineItem(BaseModel):
    id: str
    name: str
    category: str
    specification: str
    quantity: float
    qty_milli: int
    unit: str
    base_unit_cost_usd: float
    base_unit_cost_cents: int
    adjusted_unit_cost_usd: float
    adjusted_unit_cost_cents: int
    adjusted_total_usd: float
    adjusted_total_cents: int
    low_unit_cost_usd: float = 0.0
    low_unit_cost_cents: int = 0
    high_unit_cost_usd: float = 0.0
    high_unit_cost_cents: int = 0
    low_total_usd: float = 0.0
    low_total_cents: int = 0
    high_total_usd: float = 0.0
    high_total_cents: int = 0
    retailer_quotes: list[RetailerQuote] = Field(default_factory=list)
    pricing_source: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"]
    source_name: str
    source_url: Optional[str] = None
    fallback_reason: Optional[str] = None


class LaborLineItem(BaseModel):
    id: str
    trade: str
    hours: float
    hours_milli: int
    base_hourly_rate_usd: float
    base_hourly_rate_cents: int
    adjusted_hourly_rate_usd: float
    adjusted_hourly_rate_cents: int
    adjusted_total_usd: float
    adjusted_total_cents: int
    pricing_source: Literal["live_api", "live_web", "regional_baseline_fallback", "developer_override"]
    source_name: str
    source_url: Optional[str] = None
    fallback_reason: Optional[str] = None


class EstimateTotals(BaseModel):
    material_base_total_cents: int
    material_adjusted_total_cents: int
    labor_base_total_cents: int
    labor_adjusted_total_cents: int
    subtotal_adjusted_cents: int
    overhead_bps: int
    overhead_cents: int
    grand_total_cents: int
    material_adjusted_total_usd: float
    labor_adjusted_total_usd: float
    subtotal_adjusted_usd: float
    overhead_usd: float
    grand_total_usd: float
    grand_total_local_currency: float
    currency_code: str


class PricingSummary(BaseModel):
    live_api_count: int
    live_web_count: int
    fallback_count: int
    retailer_quotes_count: int = 0
    search_model_used: Optional[str] = None


class TierEstimate(BaseModel):
    tier: Literal["low", "medium", "high"]
    label: str
    description: str
    materials: list[MaterialLineItem]
    labor: list[LaborLineItem]
    totals: EstimateTotals
    lean_validation: ValidationResult


class EstimateTiers(BaseModel):
    low: TierEstimate
    medium: TierEstimate
    high: TierEstimate


class PipelineTimingInfo(BaseModel):
    diagram_ms: int = 0
    ai_ms: int = 0
    geocode_ms: int = 0
    pricing_ms: int = 0
    lean_ms: int = 0
    total_ms: int = 0
    process_workers: int = 1
    parallel_mode: str = "multiprocess"


class ReportCertificate(BaseModel):
    certificate_id: str
    verified: bool
    verified_at_utc: str
    report_sha256: str
    lean_version: str = "4.36.0"
    theorem_ref: str = "BuilderCost.validateEstimate_sound"
    all_tiers_verified: bool
    tier_ordering_verified: bool
    tier_results: dict[str, ValidationResult] = Field(default_factory=dict)
    errors: list[str] = Field(default_factory=list)


class ReportVerifyRequest(BaseModel):
    estimate_id: str
    building_summary: BuildingSummary
    location: LocationResponse
    tiers: EstimateTiers


class ExcelReportRequest(BaseModel):
    estimate_id: str
    active_tier: str = "medium"
    building_summary: BuildingSummary
    location: LocationResponse
    tiers: EstimateTiers
    diagram: Optional[dict[str, Any]] = None
    benchmark_comparison: Optional[dict[str, Any]] = None
    rl_learning: Optional[dict[str, Any]] = None


class MaterialEditOverride(BaseModel):
    id: str
    quantity: Optional[float] = Field(default=None, gt=0)
    adjusted_unit_cost_usd: Optional[float] = Field(default=None, gt=0)
    agreed: bool = False


class LaborEditOverride(BaseModel):
    id: str
    hours: Optional[float] = Field(default=None, gt=0)
    adjusted_hourly_rate_usd: Optional[float] = Field(default=None, gt=0)
    agreed: bool = False


class MaterialItemAdd(BaseModel):
    name: str = Field(..., min_length=1, max_length=240)
    category: str = "interior_finishes"
    specification: str = ""
    quantity: float = Field(..., gt=0)
    unit: str = Field(default="unit", min_length=1, max_length=60)
    adjusted_unit_cost_usd: Optional[float] = Field(default=None, gt=0)


class LaborItemAdd(BaseModel):
    trade: str = Field(..., min_length=1, max_length=200)
    hours: float = Field(..., gt=0)
    adjusted_hourly_rate_usd: Optional[float] = Field(default=None, gt=0)


class EstimateRecalculateRequest(BaseModel):
    estimate_id: str
    active_tier: Literal["low", "medium", "high"] = "medium"
    building_summary: BuildingSummary
    location: LocationResponse
    tiers: EstimateTiers
    overhead_bps: Optional[int] = Field(default=None, ge=0, le=5000)
    material_edits: list[MaterialEditOverride] = Field(default_factory=list)
    labor_edits: list[LaborEditOverride] = Field(default_factory=list)
    add_materials: list[MaterialItemAdd] = Field(default_factory=list)
    remove_material_ids: list[str] = Field(default_factory=list)
    add_labor: list[LaborItemAdd] = Field(default_factory=list)
    remove_labor_ids: list[str] = Field(default_factory=list)
    teach_rl: bool = True


class ChatMessageTurn(BaseModel):
    role: Literal["user", "assistant"]
    content: str = Field(..., min_length=1, max_length=4000)


class ChatActionSummary(BaseModel):
    action: str
    summary: str
    target_id: Optional[str] = None


class EstimateChatRequest(BaseModel):
    estimate_id: str
    message: str = Field(..., min_length=1, max_length=2500)
    active_tier: Literal["low", "medium", "high"] = "medium"
    building_summary: BuildingSummary
    location: LocationResponse
    tiers: EstimateTiers
    diagram: Optional[dict[str, Any]] = None
    benchmark_comparison: Optional[dict[str, Any]] = None
    history: list[ChatMessageTurn] = Field(default_factory=list)
    ai_provider: str = "ollama"
    ai_api_key: str = ""
    ai_model: str = ""
    ai_base_url: str = ""
    teach_rl: bool = True


class EstimateChatResponse(BaseModel):
    estimate_id: str
    reply: str
    active_tier: Literal["low", "medium", "high"]
    mutated: bool = False
    parser_mode: Literal["deterministic", "ai_assisted", "qa_only"] = "deterministic"
    actions_applied: list[ChatActionSummary] = Field(default_factory=list)
    building_summary: BuildingSummary
    tiers: EstimateTiers
    materials: list[MaterialLineItem]
    labor: list[LaborLineItem]
    totals: EstimateTotals
    lean_validation: ValidationResult
    report_certificate: ReportCertificate
    benchmark_comparison: Optional[BenchmarkComparison] = None
    previous_grand_total_usd: float = 0.0
    new_grand_total_usd: float = 0.0
    delta_usd: float = 0.0


class EstimateRecalculateResponse(BaseModel):
    estimate_id: str
    active_tier: Literal["low", "medium", "high"]
    tiers: EstimateTiers
    materials: list[MaterialLineItem]
    labor: list[LaborLineItem]
    totals: EstimateTotals
    lean_validation: ValidationResult
    report_certificate: ReportCertificate
    benchmark_comparison: Optional[BenchmarkComparison] = None
    overrides_applied: int = 0
    rl_updates_applied: int = 0


class RLPolicyArmStatus(BaseModel):
    arm_id: str
    label: str
    pulls: int = 0
    avg_reward: float = 0.0


class RLPricingCalibration(BaseModel):
    country_code: str
    category: str
    unit_key: str
    learned_multiplier: float
    learned_unit_usd: float
    sample_count: int
    avg_td_error_pct: float
    last_source: str


class RLLearningStep(BaseModel):
    episode_recorded: bool = True
    total_episodes: int = 0
    policy_arm: str
    policy_arm_label: str
    context_key: str
    extraction_reward: float
    pricing_reward: float
    lean_reward: float
    total_reward: float
    pricing_updates_applied: int = 0
    lessons_applied: list[str] = Field(default_factory=list)


class RLStatusResponse(BaseModel):
    enabled: bool = True
    db_path: str
    total_episodes: int = 0
    feedback_count: int = 0
    avg_total_reward: float = 0.0
    avg_extraction_reward: float = 0.0
    avg_pricing_reward: float = 0.0
    lean_pass_rate_pct: float = 100.0
    learned_pricing_entries: int = 0
    learned_extraction_lessons: int = 0
    extraction_arms: list[RLPolicyArmStatus] = Field(default_factory=list)
    top_pricing_calibrations: list[RLPricingCalibration] = Field(default_factory=list)
    recent_lessons: list[str] = Field(default_factory=list)


class RLFeedbackItem(BaseModel):
    name: str
    category: str
    unit: str
    actual_unit_usd: float = Field(..., gt=0)
    static_baseline_usd: Optional[float] = None
    country_code: Optional[str] = None


class RLFeedbackRequest(BaseModel):
    estimate_id: str
    rating: Optional[int] = Field(default=None, ge=1, le=5)
    extraction_note: str = ""
    price_corrections: list[RLFeedbackItem] = Field(default_factory=list)


class RLFeedbackResponse(BaseModel):
    feedback_id: str
    estimate_id: str
    reward_delta: float
    pricing_updates_applied: int
    extraction_lesson_stored: bool
    rl_status: RLStatusResponse


class BenchmarkPhaseBreakdown(BaseModel):
    phase: str
    low_usd: float
    medium_usd: float
    high_usd: float
    share_of_total_pct: float


class BenchmarkComparison(BaseModel):
    region_label: str
    project_mode: str = "new_build"
    renovation_scope: Optional[str] = None
    benchmark_year: int = 2026
    year_escalation_factor: float = 1.0
    benchmark_source: str
    hard_cost_low_psf: float
    hard_cost_mid_psf: float
    hard_cost_high_psf: float
    hard_cost_low_psm: float
    hard_cost_high_psm: float
    benchmark_total_low_usd: float
    benchmark_total_mid_usd: float
    benchmark_total_high_usd: float
    estimate_medium_all_in_psf: float
    estimate_medium_hard_psf: float
    variance_vs_mid_pct: float
    in_benchmark_range: bool
    mandatory_fire_sprinkler: bool = False
    local_cost_drivers: list[str] = Field(default_factory=list)
    detected_permit_drivers: list[str] = Field(default_factory=list)
    five_phase_breakdown: list[BenchmarkPhaseBreakdown] = Field(default_factory=list)


class EstimateResponse(BaseModel):
    estimate_id: str
    diagram: DiagramInfo
    ai_provider_used: AIProviderUsedInfo
    building_summary: BuildingSummary
    location: LocationResponse
    materials: list[MaterialLineItem]
    labor: list[LaborLineItem]
    totals: EstimateTotals
    pricing_summary: PricingSummary
    lean_validation: ValidationResult
    tiers: Optional[EstimateTiers] = None
    build_spec_applied: Optional[BuildSpecOptions] = None
    report_certificate: Optional[ReportCertificate] = None
    timing: Optional[PipelineTimingInfo] = None
    rl_step: Optional[RLLearningStep] = None
    benchmark_comparison: Optional[BenchmarkComparison] = None


class SavedEstimateSummary(BaseModel):
    estimate_id: str
    created_at_utc: str
    updated_at_utc: str
    property_location: str
    country_code: str
    plan_filename: str
    conditioned_sqft: float
    active_tier: str
    display_currency: str
    grand_total_usd: float
    low_total_usd: float
    high_total_usd: float
    lean_verified: bool
    certificate_id: str
    overrides_applied: int = 0
    live_priced_count: int = 0
    total_line_count: int = 0


class SavedEstimateListResponse(BaseModel):
    count: int
    estimates: list[SavedEstimateSummary] = Field(default_factory=list)


class EstimateAgreementsRequest(BaseModel):
    agreed_materials: list[str] = Field(default_factory=list)
    agreed_labor: list[str] = Field(default_factory=list)


class PersistenceStatusResponse(BaseModel):
    enabled: bool = True
    db_path: str
    db_size_bytes: int = 0
    saved_estimates_count: int = 0
    cached_macro_series_count: int = 0
    cached_retailer_queries_count: int = 0
    cached_geocodes_count: int = 0
