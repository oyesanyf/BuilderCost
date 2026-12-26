use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Multipart, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, patch, post};
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

use buildercost_core::ai_providers::{
    extract_diagram_components, inspect_diagram_plan_vision_quick,
};
use buildercost_core::benchmarks::{
    evaluate_benchmark_alignment_with_scope, list_global_benchmarks, lookup_location_benchmark,
};
use buildercost_core::build_spec::{
    apply_build_spec_to_extraction_with_scope, apply_project_scope_to_priced_lines,
};
use buildercost_core::chat_engine::{
    apply_chat_ops_to_estimate, extract_priced_lines_from_tiers, plan_chat_ops_hybrid,
    ChatPatchOp, ChatPlanContext,
};
use buildercost_core::config::Settings;
use buildercost_core::diagram_loader::{
    extract_residential_address_from_text, load_diagram_bytes, load_standalone_plan_document,
    merge_plan_document_into_diagram, reanalyze_loaded_diagram_with_scope, to_inspect_response,
    MAX_DIAGRAM_BYTES, MAX_SCOPE_DOC_BYTES,
};
use buildercost_core::estimator::{
    build_tiered_estimates, recalculate_tiered_estimates_from_overrides, tier_metadata,
    ExistingTierLines, TieredEstimatesMap,
};
use buildercost_core::excel_report::build_certified_excel_workbook;
use buildercost_core::geocoder::{geocode_location, list_supported_currencies};
use buildercost_core::lean_bridge::{is_lean_validator_ready, validate_with_lean};
use buildercost_core::ollama_provisioner::{
    check_ollama_reachable, detect_host_hardware_async, inspect_ollama,
    probe_ollama_reachability_and_runner, provision_ollama,
};
use buildercost_core::parallel::{get_worker_counts, run_in_io_pool};
use buildercost_core::persistence::{get_store, is_valid_estimate_id};
use buildercost_core::pricing_engine::{
    baseline_for_trade, fetch_bls_series, price_components_and_labor,
    resolve_static_baseline_cents,
};
use buildercost_core::report_verifier::verify_full_estimate_with_lean;
use buildercost_core::rl_engine::{get_rl_engine, PricingObservation};
use buildercost_core::room_coder::{annotate_diagram_with_room_codes, build_room_schedule};
use buildercost_core::schemas::{
    existing_structure_label, normalize_existing_structures, BenchmarkComparison,
    BuildSpecOptions, BuildingSummary, DiagramInfo, EstimateAgreementsRequest,
    EstimateChatHistoryResponse, EstimateChatMessage, EstimateChatRequest, EstimateChatResponse,
    EstimateRecalculateRequest, EstimateRecalculateResponse, EstimateResponse,
    EstimateRevisionListResponse, EstimateScopeRequest, EstimateScopeResponse, EstimateTiers,
    ExcelReportRequest, GeocodeRequest, GlobalHistoryListResponse, HealthResponse,
    LeanEstimateInput, LocationResponse, OllamaProvisionRequest, PipelineTimingInfo,
    PricingSource, ProvidersStatusResponse, RLFeedbackItem, RLFeedbackRequest, ReportCertificate,
    ReportVerifyRequest, SavedEstimateListResponse, TierEstimate, TierKey, ToolsProvisionRequest,
    ValidationResult, DEFAULT_RENOVATION_EXISTING_STRUCTURES, RENOVATION_OFFSET_CONTINGENCY_BPS,
};
use buildercost_core::tool_provisioner::{
    ensure_ollama_service_running, inspect_all_tools, provision_all_tools,
};

pub const REQUEST_TIMEOUT_SECONDS: u64 = 600;
const MAX_UPLOAD_BODY_BYTES: usize = 105 * 1024 * 1024;

static UUID_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn server_crate_ready() -> bool {
    true
}

#[derive(Clone)]
pub struct AppState {
    pub settings: Settings,
    pub frontend_dir: PathBuf,
    pub frontend_port: u16,
    pub backend_port: u16,
    pub backend_url: String,
}

impl AppState {
    pub fn new(
        settings: Settings,
        frontend_dir: PathBuf,
        frontend_port: u16,
        backend_port: u16,
        backend_url: String,
    ) -> Self {
        Self {
            settings,
            frontend_dir,
            frontend_port,
            backend_port,
            backend_url,
        }
    }

    pub fn from_env(frontend_port: u16, backend_port: u16, backend_url: String) -> Self {
        let settings = Settings::from_env();
        let frontend_dir = resolve_frontend_dir(&settings);
        Self {
            settings,
            frontend_dir,
            frontend_port,
            backend_port,
            backend_url,
        }
    }
}

/// Resolve `frontend/public` across `FRONTEND_DIR`, `BUILDERCOST_FRONTEND_DIR`,
/// `<exe_dir>/frontend/public`, and workspace fallback.
pub fn resolve_frontend_dir(settings: &Settings) -> PathBuf {
    for key in ["FRONTEND_DIR", "BUILDERCOST_FRONTEND_DIR"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_dir() {
                    return p;
                }
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            let cand = dir.join("frontend").join("public");
            if cand.is_dir() {
                return cand;
            }
            cur = dir.parent();
        }
    }

    let resolved = settings.resolved_frontend_dir();
    if resolved.is_dir() {
        return resolved;
    }

    let ws_cand = settings.workspace_dir.join("frontend").join("public");
    if ws_cand.is_dir() {
        return ws_cand;
    }

    PathBuf::from("frontend").join("public")
}

fn generate_uuid_v4() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    let seq = UUID_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id() as u64;

    let s1 = RandomState::new();
    let mut h1 = s1.build_hasher();
    h1.write_u128(nanos);
    h1.write_u64(seq);
    h1.write_u64(pid);
    let hi = h1.finish();

    let s2 = RandomState::new();
    let mut h2 = s2.build_hasher();
    h2.write_u64(hi);
    h2.write_u64(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let lo = h2.finish();

    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&hi.to_be_bytes());
    bytes[8..].copy_from_slice(&lo.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;

    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn error_json(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({
            "error": code,
            "message": message.into(),
        })),
    )
        .into_response()
}

fn is_local_default_ollama_url(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port_opt) = if let Some(stripped) = authority.strip_prefix('[') {
        if let Some(end) = stripped.find(']') {
            let h = &stripped[..end];
            let after = &stripped[end + 1..];
            let p = after.strip_prefix(':').and_then(|s| s.parse::<u16>().ok());
            (h, p)
        } else {
            return false;
        }
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let p = p_str.parse::<u16>().ok();
        (h, p)
    } else {
        (authority, None)
    };
    let is_loopback = matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    );
    is_loopback && matches!(port_opt, None | Some(11434))
}

fn should_auto_apply_plan_address(
    user_location: &str,
    detected_address: Option<&str>,
    use_diagram_address: bool,
) -> bool {
    if !use_diagram_address {
        return false;
    }
    let Some(det) = detected_address.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let ul = user_location.trim().to_ascii_lowercase();
    if ul.is_empty() || ul == "auto" || ul == "austin, tx, usa" {
        return true;
    }
    let det_low = det.to_ascii_lowercase();
    let replaced = ul.replace(',', " ");
    let tokens: Vec<&str> = replaced
        .split_whitespace()
        .map(str::trim)
        .filter(|t| t.len() >= 2)
        .collect();
    !tokens.is_empty() && tokens.iter().all(|tok| det_low.contains(tok))
}

fn parse_bool_form(raw: &str, default: bool) -> bool {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

fn parse_optional_json<T: serde::de::DeserializeOwned + Default>(
    bytes: &Bytes,
) -> Result<T, Response> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(T::default());
    }
    serde_json::from_slice::<T>(bytes).map_err(|e| {
        error_json(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            format!("Invalid JSON payload: {e}"),
        )
    })
}

async fn timeout_middleware(req: Request<axum::body::Body>, next: Next) -> Response {
    match tokio::time::timeout(Duration::from_secs(REQUEST_TIMEOUT_SECONDS), next.run(req)).await {
        Ok(resp) => resp,
        Err(_) => error_json(
            StatusCode::GATEWAY_TIMEOUT,
            "BACKEND_TIMEOUT",
            "Backend estimation request timed out while waiting for the model or pricing search. Please retry or choose a faster model.",
        ),
    }
}

fn build_cors_layer(state: &AppState) -> CorsLayer {
    let mut allowed: HashSet<String> = state
        .settings
        .cors_origin_list()
        .into_iter()
        .map(|s| s.trim_end_matches('/').to_ascii_lowercase())
        .collect();

    for port in [state.frontend_port, 3000_u16] {
        if port > 0 {
            allowed.insert(format!("http://127.0.0.1:{port}"));
            allowed.insert(format!("http://localhost:{port}"));
        }
    }

    let allowed_arc = Arc::new(allowed);
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin: &HeaderValue, _req| {
            let Ok(s) = origin.to_str() else {
                return false;
            };
            let normalized = s.trim_end_matches('/').to_ascii_lowercase();
            allowed_arc.contains(&normalized)
        }))
        .allow_methods(AllowMethods::mirror_request())
        .allow_headers(AllowHeaders::mirror_request())
        .allow_credentials(true)
}

// ============================================================================
// HTTP Handlers (22 /api/* endpoints + /healthz)
// ============================================================================

async fn healthz_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "port": state.frontend_port,
        "backend_url": state.backend_url,
    }))
}

async fn api_health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = &state.settings;
    let (ollama_ok, ollama_runner_healthy, ollama_error) =
        probe_ollama_reachability_and_runner(Some(cfg), None).await;
    let default_provider = if cfg.paid_ai_provider.trim().is_empty() {
        "ollama".to_string()
    } else {
        cfg.paid_ai_provider.trim().to_string()
    };

    Json(HealthResponse {
        status: "ok".to_string(),
        lean_validator_ready: is_lean_validator_ready(cfg),
        ollama_reachable: ollama_ok,
        ollama_runner_healthy,
        ollama_error,
        default_ai_provider: default_provider,
    })
}

async fn providers_status_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = &state.settings;
    let (hw, _, _) = detect_host_hardware_async(None, None, None).await;
    let (ollama_info, _) = inspect_ollama(Some(cfg), Some(&hw), None, true, false).await;
    let paid_providers = cfg.paid_provider_public_status();
    let pricing_apis = cfg.pricing_api_public_status();
    let default_provider = if cfg.paid_ai_provider.trim().is_empty() {
        "ollama".to_string()
    } else {
        cfg.paid_ai_provider.trim().to_string()
    };

    Json(ProvidersStatusResponse {
        default_provider,
        host_hardware: hw,
        ollama: ollama_info,
        paid_providers,
        pricing_apis,
    })
}

async fn ollama_provision_handler(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Response {
    let req: OllamaProvisionRequest = match parse_optional_json(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let cfg = &state.settings;

    if is_local_default_ollama_url(&cfg.ollama_base_url)
        && !check_ollama_reachable(Some(cfg), None).await
    {
        let _ = ensure_ollama_service_running(Some(cfg), true, true, None, 15, 0.5, 16).await;
    }

    let out = provision_ollama(
        req.required_vision_model.as_deref(),
        req.required_reasoning_model.as_deref(),
        req.required_search_model.as_deref(),
        req.auto_pull,
        true,
        true,
        Some(cfg),
        None,
        None,
    )
    .await;
    Json(out).into_response()
}

async fn tools_status_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = &state.settings;
    let status = inspect_all_tools(
        Some(cfg),
        None,
        Some(&cfg.workspace_dir),
        true,
        false,
    )
    .await;
    Json(status)
}

async fn tools_provision_handler(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Response {
    let req: ToolsProvisionRequest = match parse_optional_json(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let cfg = &state.settings;
    let res = provision_all_tools(
        req.auto_install,
        req.auto_start_ollama,
        req.auto_pull_models,
        req.build_lean,
        Some(cfg),
        None,
        Some(&cfg.workspace_dir),
        20,
        0.5,
    )
    .await;
    Json(res).into_response()
}

async fn currencies_handler() -> impl IntoResponse {
    Json(list_supported_currencies())
}

async fn benchmarks_handler() -> impl IntoResponse {
    Json(json!({
        "benchmarks": list_global_benchmarks(None)
    }))
}

async fn rl_status_handler(State(state): State<Arc<AppState>>) -> Response {
    let cfg = state.settings.clone();
    match run_in_io_pool(move || {
        let eng = get_rl_engine(Some(&cfg))?;
        Ok::<_, anyhow::Error>(eng.get_status())
    })
    .await
    {
        Ok(Ok(status)) => Json(status).into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "RL_ENGINE_ERROR",
            e.to_string(),
        ),
    }
}

async fn rl_feedback_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<RLFeedbackRequest>,
) -> Response {
    if let Err(msg) = body.validate() {
        return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
    }
    let cfg = state.settings.clone();
    match run_in_io_pool(move || {
        let eng = get_rl_engine(Some(&cfg))?;
        Ok::<_, anyhow::Error>(eng.apply_user_feedback(
            &body.estimate_id,
            body.rating,
            &body.extraction_note,
            &body.price_corrections,
            resolve_static_baseline_cents,
        ))
    })
    .await
    {
        Ok(Ok(resp)) => Json(resp).into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "RL_ENGINE_ERROR",
            e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct RlExportQuery {
    #[serde(default = "default_min_reward")]
    min_reward: f64,
}

fn default_min_reward() -> f64 {
    0.25
}

async fn rl_export_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<RlExportQuery>,
) -> Response {
    let cfg = state.settings.clone();
    let min_reward = query.min_reward;
    match run_in_io_pool(move || {
        let eng = get_rl_engine(Some(&cfg))?;
        Ok::<_, anyhow::Error>(eng.export_verified_trajectories_jsonl(min_reward))
    })
    .await
    {
        Ok(Ok(payload)) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson"),
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static(
                    "attachment; filename=\"buildercost_rl_trajectories.jsonl\"",
                ),
            );
            (StatusCode::OK, headers, payload).into_response()
        }
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "RL_ENGINE_ERROR",
            e.to_string(),
        ),
    }
}

async fn persistence_status_handler(State(state): State<Arc<AppState>>) -> Response {
    let cfg = state.settings.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.get_status())
    })
    .await
    {
        Ok(Ok(st)) => Json(st).into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct ListEstimatesQuery {
    #[serde(default = "default_list_limit")]
    limit: usize,
}

fn default_list_limit() -> usize {
    30
}

async fn list_estimates_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListEstimatesQuery>,
) -> Response {
    let cfg = state.settings.clone();
    let limit = query.limit;
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.list_estimates(limit))
    })
    .await
    {
        Ok(Ok(estimates)) => Json(SavedEstimateListResponse {
            count: estimates.len(),
            estimates,
        })
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn get_saved_estimate_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        let Some(mut saved) = store.get_estimate(&id_clone) else {
            return Ok::<_, anyhow::Error>(None);
        };
        let chat_msgs = store.list_chat_messages(&id_clone, 100);
        if let Some(obj) = saved.as_object_mut() {
            if let Ok(v) = serde_json::to_value(chat_msgs) {
                obj.insert("chat_history".to_string(), v);
            }
        }
        Ok(Some(saved))
    })
    .await
    {
        Ok(Ok(Some(saved))) => (StatusCode::OK, Json(saved)).into_response(),
        Ok(Ok(None)) => error_json(
            StatusCode::NOT_FOUND,
            "ESTIMATE_NOT_FOUND",
            "Saved estimate was not found in SQLite storage.",
        ),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn patch_estimate_agreements_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
    Json(body): Json<EstimateAgreementsRequest>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let agreed_mats_count = body
        .agreed_materials
        .iter()
        .collect::<HashSet<_>>()
        .len();
    let agreed_labs_count = body.agreed_labor.iter().collect::<HashSet<_>>().len();

    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    let mats = body.agreed_materials;
    let labs = body.agreed_labor;
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.update_estimate_agreements(&id_clone, &mats, &labs))
    })
    .await
    {
        Ok(Ok(true)) => Json(json!({
            "saved": true,
            "estimate_id": estimate_id,
            "agreed_materials_count": agreed_mats_count,
            "agreed_labor_count": agreed_labs_count,
        }))
        .into_response(),
        Ok(Ok(false)) => error_json(
            StatusCode::NOT_FOUND,
            "ESTIMATE_NOT_FOUND",
            "Saved estimate was not found in SQLite storage.",
        ),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

#[derive(Deserialize)]
struct RevisionListQuery {
    #[serde(default = "default_revision_limit")]
    limit: usize,
}

fn default_revision_limit() -> usize {
    50
}

async fn list_estimate_revisions_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
    Query(query): Query<RevisionListQuery>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    let limit = query.limit;
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.list_estimate_revisions(&id_clone, limit))
    })
    .await
    {
        Ok(Ok(revisions)) => Json(EstimateRevisionListResponse {
            estimate_id,
            count: revisions.len(),
            revisions,
        })
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn get_estimate_revision_handler(
    State(state): State<Arc<AppState>>,
    AxumPath((estimate_id, revision_number)): AxumPath<(String, i64)>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    if revision_number < 1 {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_REVISION_NUMBER",
            "Revision number must be >= 1.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.get_estimate_revision(&id_clone, revision_number))
    })
    .await
    {
        Ok(Ok(Some(snapshot))) => (StatusCode::OK, Json(snapshot)).into_response(),
        Ok(Ok(None)) => error_json(
            StatusCode::NOT_FOUND,
            "REVISION_NOT_FOUND",
            "Requested estimate revision was not found in SQLite history.",
        ),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn restore_estimate_revision_handler(
    State(state): State<Arc<AppState>>,
    AxumPath((estimate_id, revision_number)): AxumPath<(String, i64)>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    if revision_number < 1 {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_REVISION_NUMBER",
            "Revision number must be >= 1.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        let restored = store.restore_estimate_revision(&id_clone, revision_number);
        let revisions = if restored.is_some() {
            store.list_estimate_revisions(&id_clone, 50)
        } else {
            Vec::new()
        };
        Ok::<_, anyhow::Error>((restored, revisions))
    })
    .await
    {
        Ok(Ok((Some((new_rev, mut estimate)), revisions))) => {
            // Re-verify the restored snapshot through the Lean 4 bundle prover (fail closed if tampered)
            if let (Ok(bs), Ok(loc), Ok(tiers)) = (
                serde_json::from_value::<BuildingSummary>(estimate["building_summary"].clone()),
                serde_json::from_value::<LocationResponse>(estimate["location"].clone()),
                serde_json::from_value::<EstimateTiers>(estimate["tiers"].clone()),
            ) {
                let build_spec = estimate
                    .get("build_spec_applied")
                    .and_then(|v| serde_json::from_value::<BuildSpecOptions>(v.clone()).ok());
                let bench_comp = estimate
                    .get("benchmark_comparison")
                    .and_then(|v| serde_json::from_value::<BenchmarkComparison>(v.clone()).ok());
                let cert = verify_full_estimate_with_lean(
                    &estimate_id,
                    &bs,
                    &loc,
                    &tiers,
                    build_spec.as_ref(),
                    bench_comp.as_ref(),
                    &state.settings,
                )
                .await;
                if !cert.verified {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({
                            "error": "LEAN_VALIDATION_FAILED",
                            "message": "Lean 4 refused to restore revision because formal accuracy verification failed.",
                            "certificate": cert,
                        })),
                    )
                        .into_response();
                }
                if let Ok(cert_val) = serde_json::to_value(&cert) {
                    estimate["report_certificate"] = cert_val;
                }
            }
            Json(json!({
                "restored": true,
                "estimate_id": estimate_id,
                "restored_from_revision": revision_number,
                "new_revision_number": new_rev,
                "estimate": estimate,
                "revisions": revisions,
            }))
            .into_response()
        }
        Ok(Ok((None, _))) => error_json(
            StatusCode::NOT_FOUND,
            "REVISION_NOT_FOUND",
            "Requested estimate revision was not found in SQLite history.",
        ),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn list_global_history_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<RevisionListQuery>,
) -> Response {
    let cfg = state.settings.clone();
    let limit = query.limit;
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.list_all_revisions(limit))
    })
    .await
    {
        Ok(Ok(revisions)) => Json(GlobalHistoryListResponse {
            count: revisions.len(),
            revisions,
        })
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn delete_saved_estimate_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        let deleted_revs = store.delete_estimate_with_counts(&id_clone);
        let status = store.get_status();
        Ok::<_, anyhow::Error>((deleted_revs, status))
    })
    .await
    {
        Ok(Ok((Some(deleted_revisions_count), status))) => Json(json!({
            "deleted": true,
            "estimate_id": estimate_id,
            "deleted_revisions_count": deleted_revisions_count,
            "remaining_estimates_count": status.saved_estimates_count,
            "remaining_revisions_count": status.saved_revisions_count,
        }))
        .into_response(),
        Ok(Ok((None, _))) => error_json(
            StatusCode::NOT_FOUND,
            "ESTIMATE_NOT_FOUND",
            "Saved estimate was not found in SQLite storage.",
        ),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn delete_all_saved_estimates_handler(State(state): State<Arc<AppState>>) -> Response {
    let cfg = state.settings.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.delete_all_estimates())
    })
    .await
    {
        Ok(Ok((deleted_estimates_count, deleted_revisions_count))) => Json(json!({
            "deleted": true,
            "deleted_estimates_count": deleted_estimates_count,
            "deleted_revisions_count": deleted_revisions_count,
            "remaining_estimates_count": 0,
            "remaining_revisions_count": 0,
        }))
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn inspect_diagram_handler(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> Response {
    let mut diagram_filename = String::from("diagram.png");
    let mut diagram_bytes: Option<Vec<u8>> = None;
    let mut scope_text = String::new();
    let mut scope_file_name = String::new();
    let mut scope_file_bytes: Option<Vec<u8>> = None;
    let mut run_vision = false;

    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let name = field.name().unwrap_or("").to_string();
                if name == "diagram" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            diagram_filename = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_DIAGRAM_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "DIAGRAM_TOO_LARGE",
                                    format!(
                                        "Diagram file exceeds maximum size of {} MB.",
                                        MAX_DIAGRAM_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            diagram_bytes = Some(b.to_vec());
                        }
                        Err(e) => {
                            let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                                StatusCode::PAYLOAD_TOO_LARGE
                            } else {
                                StatusCode::BAD_REQUEST
                            };
                            return error_json(
                                status,
                                "INVALID_DIAGRAM_FILE",
                                format!("Failed reading uploaded diagram: {e}"),
                            );
                        }
                    }
                } else if name == "scope_file" || name == "plan_file" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            scope_file_name = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_SCOPE_DOC_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "SCOPE_FILE_TOO_LARGE",
                                    format!(
                                        "Project Plan / Scope file exceeds maximum size of {} MB.",
                                        MAX_SCOPE_DOC_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            if !b.is_empty() {
                                scope_file_bytes = Some(b.to_vec());
                            }
                        }
                        Err(e) => {
                            let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                                StatusCode::PAYLOAD_TOO_LARGE
                            } else {
                                StatusCode::BAD_REQUEST
                            };
                            return error_json(
                                status,
                                "INVALID_SCOPE_FILE",
                                format!("Failed reading uploaded Project Plan file: {e}"),
                            );
                        }
                    }
                } else if name == "scope_of_work" {
                    if let Ok(t) = field.text().await {
                        scope_text = t;
                    }
                } else if name == "run_vision" {
                    if let Ok(t) = field.text().await {
                        run_vision = parse_bool_form(&t, false);
                    }
                }
            }
            Ok(None) => break,
            Err(e) => {
                let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return error_json(
                    status,
                    "INVALID_DIAGRAM_FILE",
                    format!("Malformed multipart upload: {e}"),
                );
            }
        }
    }

    if diagram_bytes.is_none() && scope_file_bytes.is_none() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "MISSING_DIAGRAM_FILE",
            "Missing required 'diagram' or 'plan_file' upload.",
        );
    }

    let loaded_pair = match run_in_io_pool(move || {
        if let Some(raw_bytes) = diagram_bytes {
            let mut loaded = load_diagram_bytes(&diagram_filename, &raw_bytes)?;
            let mut combined_scope = scope_text.trim().to_string();
            if let Some(ref sf_bytes) = scope_file_bytes {
                merge_plan_document_into_diagram(
                    &mut loaded,
                    &scope_file_name,
                    sf_bytes,
                    &mut combined_scope,
                )?;
            }
            if !combined_scope.is_empty() || loaded.scope_analysis.is_none() {
                reanalyze_loaded_diagram_with_scope(&mut loaded, &combined_scope, "");
            }
            Ok::<_, buildercost_core::diagram_loader::DiagramLoaderError>((loaded, combined_scope))
        } else {
            let sf_bytes = scope_file_bytes.expect("checked above");
            load_standalone_plan_document(&scope_file_name, &sf_bytes, &scope_text)
        }
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(exc)) => {
            let status = StatusCode::from_u16(exc.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            return error_json(status, &exc.error_code, exc.message);
        }
        Err(e) => {
            return error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DIAGRAM_PROCESSING_ERROR",
                e.to_string(),
            );
        }
    };

    let (mut loaded, combined_scope) = loaded_pair;
    // When requested on a raster image or scanned PDF with little selectable text, read the
    // architectural plan visually FIRST using local Ollama Vision so existing vs. proposed layers
    // are inferred directly from the drawing before estimating.
    if run_vision && !loaded.fast_vision_base64.is_empty() && loaded.pdf_text.trim().len() < 80 {
        if let Some(vision_plan_read) =
            inspect_diagram_plan_vision_quick(&loaded, &state.settings).await
        {
            if loaded.detected_address.is_none() {
                if let Some(addr) = extract_residential_address_from_text(&vision_plan_read) {
                    loaded.detected_address = Some(addr);
                }
            }
            reanalyze_loaded_diagram_with_scope(&mut loaded, &combined_scope, &vision_plan_read);
        }
    }

    Json(to_inspect_response(&loaded)).into_response()
}

async fn geocode_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<GeocodeRequest>,
) -> impl IntoResponse {
    let loc = geocode_location(
        &body.location,
        &body.display_currency,
        Some(&state.settings),
        None,
        true,
    )
    .await;
    Json(loc)
}

async fn validate_lean_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<LeanEstimateInput>,
) -> Response {
    let result = validate_with_lean(&body, &state.settings).await;
    let status = if result.valid {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    (status, Json(result)).into_response()
}

/// Formally verify a complete 3-tier estimate (all 3 tiers, overhead bounds, cross-tier consistency,
/// Low <= Medium <= High ordering, Renovation zero-cost-leakage, FX local-currency exactness, and
/// 5-phase benchmark conservation) using the Lean 4 kernel (`BuilderCost.validateBundle_sound`).
/// Fails closed with HTTP 422 `LEAN_VALIDATION_FAILED` if any accuracy invariant fails.
#[allow(clippy::too_many_arguments)]
async fn verify_and_assemble_lean_tiers(
    estimate_id: &str,
    building_summary: &BuildingSummary,
    location: &LocationResponse,
    tiered_calcs: &TieredEstimatesMap,
    build_spec: Option<&BuildSpecOptions>,
    benchmark_comparison: Option<&BenchmarkComparison>,
    settings: &Settings,
    context_label: &str,
) -> Result<(EstimateTiers, ReportCertificate), Response> {
    let pending_val = ValidationResult {
        valid: false,
        exit_code: 2,
        lean_version: "4.36.0".to_string(),
        theorem_ref: "BuilderCost.validateEstimate_sound".to_string(),
        checked_invariants: Vec::new(),
        errors: Vec::new(),
        computed: None,
    };
    let mut tiers_payload = EstimateTiers {
        low: TierEstimate {
            tier: TierKey::Low,
            label: tier_metadata(TierKey::Low).0.to_string(),
            description: tier_metadata(TierKey::Low).1.to_string(),
            materials: tiered_calcs.low.materials.clone(),
            labor: tiered_calcs.low.labor.clone(),
            totals: tiered_calcs.low.totals.clone(),
            lean_validation: pending_val.clone(),
        },
        medium: TierEstimate {
            tier: TierKey::Medium,
            label: tier_metadata(TierKey::Medium).0.to_string(),
            description: tier_metadata(TierKey::Medium).1.to_string(),
            materials: tiered_calcs.medium.materials.clone(),
            labor: tiered_calcs.medium.labor.clone(),
            totals: tiered_calcs.medium.totals.clone(),
            lean_validation: pending_val.clone(),
        },
        high: TierEstimate {
            tier: TierKey::High,
            label: tier_metadata(TierKey::High).0.to_string(),
            description: tier_metadata(TierKey::High).1.to_string(),
            materials: tiered_calcs.high.materials.clone(),
            labor: tiered_calcs.high.labor.clone(),
            totals: tiered_calcs.high.totals.clone(),
            lean_validation: pending_val,
        },
    };

    let cert = verify_full_estimate_with_lean(
        estimate_id,
        building_summary,
        location,
        &tiers_payload,
        build_spec,
        benchmark_comparison,
        settings,
    )
    .await;

    let attach_bundle_invariants = |res: Option<&ValidationResult>| -> ValidationResult {
        let mut out = res.cloned().unwrap_or(ValidationResult {
            valid: false,
            exit_code: 2,
            lean_version: cert.lean_version.clone(),
            theorem_ref: cert.theorem_ref.clone(),
            checked_invariants: cert.checked_invariants.clone(),
            errors: cert.errors.clone(),
            computed: None,
        });
        if !cert.checked_invariants.is_empty() {
            out.checked_invariants = cert.checked_invariants.clone();
        }
        out
    };

    tiers_payload.low.lean_validation = attach_bundle_invariants(cert.tier_results.get("low"));
    tiers_payload.medium.lean_validation = attach_bundle_invariants(cert.tier_results.get("medium"));
    tiers_payload.high.lean_validation = attach_bundle_invariants(cert.tier_results.get("high"));

    if !cert.verified {
        let failed_tier = if !tiers_payload.medium.lean_validation.valid {
            &tiers_payload.medium.lean_validation
        } else if !tiers_payload.low.lean_validation.valid {
            &tiers_payload.low.lean_validation
        } else if !tiers_payload.high.lean_validation.valid {
            &tiers_payload.high.lean_validation
        } else {
            &tiers_payload.medium.lean_validation
        };
        let mut combined_lean = failed_tier.clone();
        combined_lean.valid = false;
        combined_lean.exit_code = 2;
        combined_lean.theorem_ref = cert.theorem_ref.clone();
        if !cert.errors.is_empty() {
            combined_lean.errors = cert.errors.clone();
        }
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "error": "LEAN_VALIDATION_FAILED",
                "message": format!("Lean 4 formal verification rejected {context_label}: {}", cert.errors.join("; ")),
                "lean_validation": combined_lean,
                "certificate": cert,
            })),
        )
            .into_response());
    }

    Ok((tiers_payload, cert))
}

async fn verify_report_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ReportVerifyRequest>,
) -> Response {
    let cert = verify_full_estimate_with_lean(
        &body.estimate_id,
        &body.building_summary,
        &body.location,
        &body.tiers,
        body.build_spec_applied.as_ref(),
        body.benchmark_comparison.as_ref(),
        &state.settings,
    )
    .await;
    let status = if cert.verified {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    (status, Json(cert)).into_response()
}

async fn export_excel_report_handler(
    State(state): State<Arc<AppState>>,
    Json(mut body): Json<ExcelReportRequest>,
) -> Response {
    let parsed_bench = body
        .benchmark_comparison
        .as_ref()
        .and_then(|v| serde_json::from_value::<BenchmarkComparison>(v.clone()).ok());
    let cert = verify_full_estimate_with_lean(
        &body.estimate_id,
        &body.building_summary,
        &body.location,
        &body.tiers,
        body.build_spec_applied.as_ref(),
        parsed_bench.as_ref(),
        &state.settings,
    )
    .await;

    if !cert.verified {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "error": "LEAN4_REPORT_VERIFICATION_FAILED",
                "message": "Refusing to issue a certified Excel report because Lean 4 verification failed.",
                "certificate": cert,
            })),
        )
            .into_response();
    }

    let tier_key = match body.active_tier.trim().to_ascii_lowercase().as_str() {
        "low" => "low",
        "high" => "high",
        _ => "medium",
    };
    body.active_tier = tier_key.to_string();

    let safe_id: String = body
        .estimate_id
        .chars()
        .take(12)
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .collect();
    let safe_id = if safe_id.is_empty() {
        "estimate".to_string()
    } else {
        safe_id
    };
    let filename = format!("BuilderCost_Certified_{tier_key}_{safe_id}.xlsx");

    let cert_for_worker = cert.clone();
    let xlsx_bytes = match run_in_io_pool(move || build_certified_excel_workbook(&body, &cert_for_worker))
        .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) | Err(e) => {
            return error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "EXCEL_EXPORT_ERROR",
                e.to_string(),
            );
        }
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, cd);
    }
    headers.insert("X-Lean4-Verified", HeaderValue::from_static("true"));
    if let Ok(cid) = HeaderValue::from_str(&cert.certificate_id) {
        headers.insert("X-Lean4-Certificate-Id", cid);
    }
    if let Ok(sha) = HeaderValue::from_str(&cert.report_sha256) {
        headers.insert("X-Report-SHA256", sha);
    }

    (StatusCode::OK, headers, xlsx_bytes).into_response()
}

async fn recalculate_estimate_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<EstimateRecalculateRequest>,
) -> Response {
    if let Err(msg) = body.validate() {
        return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
    }
    let cfg = &state.settings;

    let mat_overrides: HashMap<String, (Option<f64>, Option<f64>)> = body
        .material_edits
        .iter()
        .map(|ov| (ov.id.clone(), (ov.quantity, ov.adjusted_unit_cost_usd)))
        .collect();
    let lab_overrides: HashMap<String, (Option<f64>, Option<f64>)> = body
        .labor_edits
        .iter()
        .map(|ov| (ov.id.clone(), (ov.hours, ov.adjusted_hourly_rate_usd)))
        .collect();

    let resolved_overhead_bps = body
        .overhead_bps
        .unwrap_or(body.tiers.medium.totals.overhead_bps);
    if !(0..=5000).contains(&resolved_overhead_bps) {
        return error_json(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            format!("overhead_bps must be in 0..=5000, got {resolved_overhead_bps}"),
        );
    }

    let existing_lines = ExistingTierLines {
        low_materials: &body.tiers.low.materials,
        low_labor: &body.tiers.low.labor,
        medium_materials: &body.tiers.medium.materials,
        medium_labor: &body.tiers.medium.labor,
        high_materials: &body.tiers.high.materials,
        high_labor: &body.tiers.high.labor,
    };

    let recalc = recalculate_tiered_estimates_from_overrides(
        &body.building_summary,
        &body.location,
        &existing_lines,
        body.active_tier,
        resolved_overhead_bps,
        &mat_overrides,
        &lab_overrides,
    );

    let recalc_scope = body
        .build_spec_applied
        .as_ref()
        .map(|s| s.project_scope.as_str())
        .unwrap_or("new_build");
    let recalc_existing = body
        .build_spec_applied
        .as_ref()
        .map(|s| s.existing_structures.as_slice())
        .unwrap_or(&[]);
    let benchmark_comp = evaluate_benchmark_alignment_with_scope(
        &body.location,
        body.building_summary.conditioned_sqft,
        &recalc.tiers.low.totals,
        &recalc.tiers.medium.totals,
        &recalc.tiers.high.totals,
        &recalc.tiers.low.materials,
        &recalc.tiers.medium.materials,
        &recalc.tiers.high.materials,
        &recalc.tiers.low.labor,
        &recalc.tiers.medium.labor,
        &recalc.tiers.high.labor,
        None,
        None,
        recalc_scope,
        recalc_existing,
    );

    let (tiers_payload, report_cert) = match verify_and_assemble_lean_tiers(
        &body.estimate_id,
        &body.building_summary,
        &body.location,
        &recalc.tiers,
        body.build_spec_applied.as_ref(),
        Some(&benchmark_comp),
        cfg,
        "recalculated estimate bundle",
    )
    .await
    {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };

    let mut rl_updates_applied = 0_usize;
    if body.teach_rl && !recalc.rl_corrections.is_empty() && cfg.enable_continuous_rl {
        let cfg_clone = cfg.clone();
        let est_id = body.estimate_id.clone();
        let fb_items: Vec<RLFeedbackItem> = recalc
            .rl_corrections
            .into_iter()
            .map(|c| RLFeedbackItem {
                name: c.name,
                category: c.category,
                unit: c.unit,
                actual_unit_usd: c.actual_unit_usd,
                static_baseline_usd: Some(c.static_baseline_usd),
                country_code: Some(c.country_code),
            })
            .collect();
        if let Ok(Ok(fb)) = run_in_io_pool(move || {
            let eng = get_rl_engine(Some(&cfg_clone))?;
            Ok::<_, anyhow::Error>(eng.apply_user_feedback(
                &est_id,
                None,
                "",
                &fb_items,
                resolve_static_baseline_cents,
            ))
        })
        .await
        {
            rl_updates_applied = fb.pricing_updates_applied;
        }
    }

    let active_res = match body.active_tier {
        TierKey::Low => &tiers_payload.low,
        TierKey::Medium => &tiers_payload.medium,
        TierKey::High => &tiers_payload.high,
    };

    let recalc_response = EstimateRecalculateResponse {
        estimate_id: body.estimate_id.clone(),
        active_tier: body.active_tier,
        materials: active_res.materials.clone(),
        labor: active_res.labor.clone(),
        totals: active_res.totals.clone(),
        lean_validation: active_res.lean_validation.clone(),
        tiers: tiers_payload,
        report_certificate: report_cert,
        benchmark_comparison: Some(benchmark_comp),
        overrides_applied: recalc.overrides_applied,
        rl_updates_applied,
    };

    let cfg_store = cfg.clone();
    let est_id_save = body.estimate_id.clone();
    if let (Ok(resp_val), Ok(bs_val), Ok(loc_val)) = (
        serde_json::to_value(&recalc_response),
        serde_json::to_value(&body.building_summary),
        serde_json::to_value(&body.location),
    ) {
        let _ = run_in_io_pool(move || {
            if let Ok(store) = get_store(&cfg_store) {
                store.update_estimate_recalculation(&est_id_save, &resp_val, &bs_val, &loc_val);
            }
        })
        .await;
    }

    Json(recalc_response).into_response()
}

async fn get_estimate_chat_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.list_chat_messages(&id_clone, 100))
    })
    .await
    {
        Ok(Ok(messages)) => Json(EstimateChatHistoryResponse {
            estimate_id,
            count: messages.len(),
            messages,
        })
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn clear_estimate_chat_handler(
    State(state): State<Arc<AppState>>,
    AxumPath(estimate_id): AxumPath<String>,
) -> Response {
    if !is_valid_estimate_id(&estimate_id) {
        return error_json(
            StatusCode::BAD_REQUEST,
            "INVALID_ESTIMATE_ID",
            "Invalid estimate identifier format.",
        );
    }
    let cfg = state.settings.clone();
    let id_clone = estimate_id.clone();
    match run_in_io_pool(move || {
        let store = get_store(&cfg)?;
        Ok::<_, anyhow::Error>(store.clear_chat_messages(&id_clone))
    })
    .await
    {
        Ok(Ok(cleared_count)) => Json(json!({
            "cleared": true,
            "estimate_id": estimate_id,
            "cleared_count": cleared_count,
        }))
        .into_response(),
        Ok(Err(e)) | Err(e) => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "PERSISTENCE_ERROR",
            e.to_string(),
        ),
    }
}

async fn estimate_scope_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<EstimateScopeRequest>,
) -> Response {
    if let Err(msg) = body.validate() {
        return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
    }
    let cfg = &state.settings;
    let before_grand = match body.active_tier {
        TierKey::Low => body.tiers.low.totals.grand_total_usd,
        TierKey::Medium => body.tiers.medium.totals.grand_total_usd,
        TierKey::High => body.tiers.high.totals.grand_total_usd,
    };

    let (priced_mats, priced_labs) = extract_priced_lines_from_tiers(&body.tiers);
    let mut target_spec = body.build_spec_applied.clone().unwrap_or_default();
    if !body.scope_of_work.trim().is_empty() {
        target_spec.scope_of_work = body.scope_of_work.trim().to_string();
    }
    target_spec.project_scope = body.project_scope.clone();
    target_spec.existing_structures =
        normalize_existing_structures(&body.project_scope, &body.existing_structures);
    let regional_bench = lookup_location_benchmark(&body.location, None);

    let (mut next_mats, next_labs, resolved_spec, mut changes_applied) =
        apply_project_scope_to_priced_lines(
            &priced_mats,
            &priced_labs,
            &body.building_summary,
            &body.location,
            &target_spec,
            body.permit_specs.as_ref(),
            regional_bench.mandatory_fire_sprinkler,
            resolve_static_baseline_cents,
            |trade| baseline_for_trade(trade).0,
        );
    let _ = &mut next_mats;

    let was_new_build = body
        .build_spec_applied
        .as_ref()
        .is_none_or(|s| s.project_scope != "renovation");
    let mut overhead_bps = body.tiers.medium.totals.overhead_bps.clamp(0, 5000);
    if resolved_spec.project_scope == "renovation"
        && was_new_build
        && overhead_bps < RENOVATION_OFFSET_CONTINGENCY_BPS
    {
        overhead_bps = RENOVATION_OFFSET_CONTINGENCY_BPS;
        changes_applied.push(
            "Renovation Offset Rule: Raised unforeseen-condition contingency to 18.00% (15–20% renovation standard)"
                .to_string(),
        );
    } else if resolved_spec.project_scope != "renovation"
        && !was_new_build
        && overhead_bps == RENOVATION_OFFSET_CONTINGENCY_BPS
    {
        overhead_bps = 1500;
        changes_applied.push(
            "Restored baseline GC overhead to 15.00% for New Construction".to_string(),
        );
    }
    let recomputed = build_tiered_estimates(
        &body.building_summary,
        &body.location,
        &next_mats,
        &next_labs,
        overhead_bps,
    );

    let permit_drivers = body
        .permit_specs
        .as_ref()
        .map(|p| p.detected_drivers.as_slice())
        .filter(|d| !d.is_empty());
    let benchmark_comp = evaluate_benchmark_alignment_with_scope(
        &body.location,
        body.building_summary.conditioned_sqft,
        &recomputed.low.totals,
        &recomputed.medium.totals,
        &recomputed.high.totals,
        &recomputed.low.materials,
        &recomputed.medium.materials,
        &recomputed.high.materials,
        &recomputed.low.labor,
        &recomputed.medium.labor,
        &recomputed.high.labor,
        permit_drivers,
        None,
        &resolved_spec.project_scope,
        &resolved_spec.existing_structures,
    );

    let (tiers_payload, report_cert) = match verify_and_assemble_lean_tiers(
        &body.estimate_id,
        &body.building_summary,
        &body.location,
        &recomputed,
        Some(&resolved_spec),
        Some(&benchmark_comp),
        cfg,
        "scope-updated estimate bundle",
    )
    .await
    {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };

    let active_res = match body.active_tier {
        TierKey::Low => &tiers_payload.low,
        TierKey::Medium => &tiers_payload.medium,
        TierKey::High => &tiers_payload.high,
    };
    let after_grand = active_res.totals.grand_total_usd;

    let mut scope_response = EstimateScopeResponse {
        estimate_id: body.estimate_id.clone(),
        active_tier: body.active_tier,
        project_scope: resolved_spec.project_scope.clone(),
        existing_structures: resolved_spec.existing_structures.clone(),
        changes_applied: changes_applied.clone(),
        before_grand_total_usd: before_grand,
        after_grand_total_usd: after_grand,
        revision_number: None,
        previous_revision_number: None,
        build_spec_applied: resolved_spec.clone(),
        building_summary: body.building_summary.clone(),
        location: body.location.clone(),
        materials: active_res.materials.clone(),
        labor: active_res.labor.clone(),
        totals: active_res.totals.clone(),
        lean_validation: active_res.lean_validation.clone(),
        tiers: tiers_payload,
        report_certificate: report_cert,
        benchmark_comparison: Some(benchmark_comp),
    };

    let event_type = if resolved_spec.project_scope == "renovation" {
        "renovation_mode"
    } else {
        "scope_change"
    };
    let summary_note = if resolved_spec.project_scope == "renovation" {
        let labels: Vec<&str> = resolved_spec
            .existing_structures
            .iter()
            .map(|k| existing_structure_label(k))
            .collect();
        format!("Renovation Mode ({} in place: {})", labels.len(), labels.join(", "))
    } else {
        "Switched to New Construction (full build)".to_string()
    };

    let cfg_store = cfg.clone();
    let est_id_save = body.estimate_id.clone();
    let tier_str = body.active_tier.as_str().to_string();
    if let (Ok(resp_val), Ok(bs_val), Ok(loc_val)) = (
        serde_json::to_value(&scope_response),
        serde_json::to_value(&body.building_summary),
        serde_json::to_value(&body.location),
    ) {
        if let Ok(Some((new_rev, prev_rev))) = run_in_io_pool(move || {
            let store = get_store(&cfg_store).ok()?;
            store.update_estimate_from_change(
                &est_id_save,
                &resp_val,
                &bs_val,
                &loc_val,
                &tier_str,
                event_type,
                &summary_note,
            )
        })
        .await
        {
            scope_response.revision_number = Some(new_rev);
            scope_response.previous_revision_number = prev_rev;
        }
    }

    Json(scope_response).into_response()
}

async fn estimate_chat_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<EstimateChatRequest>,
) -> Response {
    if let Err(msg) = body.validate() {
        return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
    }
    let cfg = &state.settings;
    let before_grand = match body.active_tier {
        TierKey::Low => body.tiers.low.totals.grand_total_usd,
        TierKey::Medium => body.tiers.medium.totals.grand_total_usd,
        TierKey::High => body.tiers.high.totals.grand_total_usd,
    };

    let plan_ctx = ChatPlanContext {
        scope_of_work: if !body.scope_of_work.trim().is_empty() {
            body.scope_of_work.trim().to_string()
        } else {
            body.build_spec_applied
                .as_ref()
                .map(|s| s.scope_of_work.clone())
                .unwrap_or_default()
        },
        plan_notes: if !body.plan_notes.trim().is_empty() {
            body.plan_notes.trim().to_string()
        } else {
            body.scope_analysis
                .as_ref()
                .map(|sa| sa.plan_notes_excerpt.clone())
                .unwrap_or_else(|| body.building_summary.vision_notes.clone())
        },
        room_schedule: body.room_schedule.clone(),
        scope_analysis: body.scope_analysis.clone(),
        permit_specs: body.permit_specs.clone(),
    };

    let plan = plan_chat_ops_hybrid(
        &body.message,
        &body.building_summary,
        &body.location,
        &body.tiers,
        body.active_tier,
        body.build_spec_applied.as_ref(),
        &plan_ctx,
        &body.ai_provider,
        &body.ai_api_key,
        &body.ai_model,
        &body.ai_base_url,
        cfg,
    )
    .await;

    let regional_bench = lookup_location_benchmark(&body.location, None);
    let applied = apply_chat_ops_to_estimate(
        &plan.ops,
        &body.building_summary,
        &body.location,
        &body.tiers,
        body.active_tier,
        body.build_spec_applied.as_ref(),
        &plan_ctx,
        regional_bench.mandatory_fire_sprinkler,
        cfg,
    )
    .await;

    let (tiers_payload, report_cert, benchmark_comp, new_rev, prev_rev) = if applied.updated {
        let bench = evaluate_benchmark_alignment_with_scope(
            &applied.location,
            applied.building_summary.conditioned_sqft,
            &applied.tiers.low.totals,
            &applied.tiers.medium.totals,
            &applied.tiers.high.totals,
            &applied.tiers.low.materials,
            &applied.tiers.medium.materials,
            &applied.tiers.high.materials,
            &applied.tiers.low.labor,
            &applied.tiers.medium.labor,
            &applied.tiers.high.labor,
            None,
            None,
            &applied.build_spec_applied.project_scope,
            &applied.build_spec_applied.existing_structures,
        );

        let (tiers_obj, cert) = match verify_and_assemble_lean_tiers(
            &body.estimate_id,
            &applied.building_summary,
            &applied.location,
            &applied.tiers,
            Some(&applied.build_spec_applied),
            Some(&bench),
            cfg,
            "chat-updated estimate bundle",
        )
        .await
        {
            Ok(pair) => pair,
            Err(resp) => return resp,
        };

        let active_tier_ref = match applied.active_tier {
            TierKey::Low => &tiers_obj.low,
            TierKey::Medium => &tiers_obj.medium,
            TierKey::High => &tiers_obj.high,
        };
        let is_reno_event = applied
            .changes_applied
            .iter()
            .any(|c| c.starts_with("Renovation Mode") || c.starts_with("Switched to New Construction"));
        let ev_type = if is_reno_event {
            "renovation_mode"
        } else {
            "chat_edit"
        };
        let note = if applied.changes_applied.is_empty() {
            "Updated via Estimate Change Chatbox".to_string()
        } else {
            format!("Chat: {}", applied.changes_applied.join("; "))
        };

        let change_json = json!({
            "tiers": &tiers_obj,
            "materials": &active_tier_ref.materials,
            "labor": &active_tier_ref.labor,
            "totals": &active_tier_ref.totals,
            "lean_validation": &active_tier_ref.lean_validation,
            "report_certificate": &cert,
            "benchmark_comparison": &bench,
            "build_spec_applied": &applied.build_spec_applied,
        });
        let cfg_store = cfg.clone();
        let est_id_save = body.estimate_id.clone();
        let tier_str = applied.active_tier.as_str().to_string();
        let bs_val = serde_json::to_value(&applied.building_summary).unwrap_or(Value::Null);
        let loc_val = serde_json::to_value(&applied.location).unwrap_or(Value::Null);
        let rev_pair = run_in_io_pool(move || {
            let store = get_store(&cfg_store).ok()?;
            store.update_estimate_from_change(
                &est_id_save,
                &change_json,
                &bs_val,
                &loc_val,
                &tier_str,
                ev_type,
                &note,
            )
        })
        .await
        .ok()
        .flatten();

        let (nr, pr) = match rev_pair {
            Some((n, p)) => (Some(n), p),
            None => (None, None),
        };
        (tiers_obj, cert, Some(bench), nr, pr)
    } else {
        let cert = verify_full_estimate_with_lean(
            &body.estimate_id,
            &body.building_summary,
            &body.location,
            &body.tiers,
            body.build_spec_applied.as_ref(),
            None,
            cfg,
        )
        .await;
        (body.tiers.clone(), cert, None, None, None)
    };

    let active_res = match applied.active_tier {
        TierKey::Low => &tiers_payload.low,
        TierKey::Medium => &tiers_payload.medium,
        TierKey::High => &tiers_payload.high,
    };
    let after_grand = active_res.totals.grand_total_usd;

    let reply = if applied.updated {
        let delta = after_grand - before_grand;
        let pct = if before_grand > 0.01 {
            (delta / before_grand) * 100.0
        } else {
            0.0
        };
        let sign = if delta >= 0.0 { "+" } else { "-" };
        let rev_suffix = new_rev
            .map(|r| format!(" Saved as SQLite Rev #{r}."))
            .unwrap_or_default();
        let base_reply = if let Some(adv) = plan.advisory_reply {
            format!(
                "{adv} Updated {} tier total: ${:.2} -> ${:.2} USD ({}${:.2}, {:+.1}%). Lean 4 verified ({}).{}",
                applied.active_tier.as_str().to_uppercase(),
                before_grand,
                after_grand,
                sign,
                delta.abs(),
                pct,
                report_cert.certificate_id,
                rev_suffix
            )
        } else {
            format!(
                "Updated your estimate ({}). {} tier Grand Total: ${:.2} -> ${:.2} USD ({}${:.2}, {:+.1}%). All 3 tiers formally verified by Lean 4 ({}).{}",
                applied.changes_applied.join("; "),
                applied.active_tier.as_str().to_uppercase(),
                before_grand,
                after_grand,
                sign,
                delta.abs(),
                pct,
                report_cert.certificate_id,
                rev_suffix
            )
        };
        base_reply
    } else {
        plan.advisory_reply.unwrap_or_else(|| {
            "No matching items were changed on this estimate. Try specifying the exact item name, category, quantity, price, or 'switch to renovation mode'."
                .to_string()
        })
    };

    // Persist chat turns in SQLite when this estimate exists in buildercost.db
    let cfg_chat = cfg.clone();
    let est_id_chat = body.estimate_id.clone();
    let user_msg_text = body.message.trim().to_string();
    let reply_clone = reply.clone();
    let changes_clone = applied.changes_applied.clone();
    let engine_clone = plan.engine_used.clone();
    let was_updated = applied.updated;
    let chat_history: Vec<EstimateChatMessage> = run_in_io_pool(move || {
        let Ok(store) = get_store(&cfg_chat) else {
            return Vec::new();
        };
        let _ = store.append_chat_message(
            &est_id_chat,
            "user",
            &user_msg_text,
            &[],
            None,
            None,
            None,
            None,
            "user",
        );
        let _ = store.append_chat_message(
            &est_id_chat,
            "assistant",
            &reply_clone,
            &changes_clone,
            if was_updated { Some(before_grand) } else { None },
            if was_updated { Some(after_grand) } else { None },
            new_rev,
            prev_rev,
            &engine_clone,
        );
        store.list_chat_messages(&est_id_chat, 100)
    })
    .await
    .unwrap_or_default();

    let chat_response = EstimateChatResponse {
        estimate_id: body.estimate_id,
        active_tier: applied.active_tier,
        reply,
        engine_used: plan.engine_used,
        changes_applied: applied.changes_applied,
        updated: applied.updated,
        revision_number: new_rev,
        previous_revision_number: prev_rev,
        before_grand_total_usd: before_grand,
        after_grand_total_usd: after_grand,
        build_spec_applied: Some(applied.build_spec_applied),
        building_summary: applied.building_summary,
        location: applied.location,
        materials: active_res.materials.clone(),
        labor: active_res.labor.clone(),
        totals: active_res.totals.clone(),
        lean_validation: active_res.lean_validation.clone(),
        tiers: tiers_payload,
        report_certificate: report_cert,
        benchmark_comparison: benchmark_comp,
        scope_analysis: applied.scope_analysis,
        chat_history,
    };

    Json(chat_response).into_response()
}

#[derive(Debug, Deserialize)]
struct ChatImportEstimateSnapshot {
    building_summary: BuildingSummary,
    location: LocationResponse,
    tiers: EstimateTiers,
    #[serde(default)]
    build_spec_applied: Option<BuildSpecOptions>,
    #[serde(default)]
    room_schedule: Vec<buildercost_core::schemas::RoomCodeItem>,
}

fn format_plan_import_scope_verdict(
    source_label: &str,
    filename: &str,
    page_count: usize,
    selected_page: usize,
    detected_address: Option<&str>,
    sa: &buildercost_core::schemas::ScopeOfWorkAnalysis,
) -> String {
    let sheet_info = if page_count > 1 {
        format!("Sheet {selected_page} of {page_count}")
    } else {
        "1 sheet".to_string()
    };
    let is_reno = sa.detected_project_scope == "renovation";
    let mut parts = Vec::new();
    if is_reno {
        let ex_labels: Vec<&str> = sa
            .detected_existing_structures
            .iter()
            .map(|k| existing_structure_label(k))
            .collect();
        let ex_text = if ex_labels.is_empty() {
            "major baseline structures".to_string()
        } else {
            ex_labels.join(", ")
        };
        parts.push(format!(
            "Read imported {source_label} '{filename}' ({sheet_info}): Detected RENOVATION ({} confidence) — existing structures already in place: {ex_text}.",
            sa.scope_confidence.to_ascii_uppercase()
        ));
        if !sa.explicit_replace_structures.is_empty() {
            let repl_labels: Vec<&str> = sa
                .explicit_replace_structures
                .iter()
                .map(|k| existing_structure_label(k))
                .collect();
            parts.push(format!("Marked for replacement/new work: {}.", repl_labels.join(", ")));
        }
    } else {
        parts.push(format!(
            "Read imported {source_label} '{filename}' ({sheet_info}): Detected NEW CONSTRUCTION ({} confidence — no retained existing shell or demolition cues found).",
            sa.scope_confidence.to_ascii_uppercase()
        ));
    }
    if let Some(addr) = detected_address {
        parts.push(format!("Detected address: {addr}."));
    }
    if !sa.detected_work_items.is_empty() {
        parts.push(format!(
            "Plan/Scope deliverables: {}.",
            sa.detected_work_items.join(", ")
        ));
    }
    parts.join(" ")
}

/// Returns `true` when the user's chat message is asking/checking whether an imported plan
/// is a renovation vs. new construction, rather than stating an authoritative Scope of Work.
/// Used to prevent questions like `"tell me if this is renovation"` from contaminating
/// `analyze_plan_and_scope_of_work` with false-positive renovation keywords.
fn is_plan_scope_query_phrasing(msg_low: &str) -> bool {
    let m = msg_low.trim();
    if m.is_empty() {
        return false;
    }
    m.ends_with('?')
        || [
            "is this",
            "is it",
            "if this",
            "if it",
            "if the project",
            "whether",
            "check if",
            "tell me if",
            "tell if",
            "can you tell",
            "could you tell",
            "let me know if",
            "find out if",
            "determine if",
            "see if",
            "verify if",
            "does this plan",
            "does the plan",
            "what kind of",
            "what type of",
            "what scope",
            "inspect",
            "analyze this plan",
            "read this plan",
            "just check",
            "only check",
            "renovation or new",
            "new build or renovation",
            "new construction or renovation",
        ]
        .iter()
        .any(|k| m.contains(k))
}

async fn estimate_chat_import_plan_handler(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> Response {
    let mut diagram_filename = String::from("diagram.png");
    let mut diagram_bytes: Option<Vec<u8>> = None;
    let mut scope_file_name = String::new();
    let mut scope_file_bytes: Option<Vec<u8>> = None;
    let mut scope_text = String::new();
    let mut import_kind = String::new();
    let mut message = String::new();
    let mut estimate_id = String::new();
    let mut active_tier = TierKey::Medium;
    let mut current_estimate_json = String::new();
    let mut apply_to_estimate = true;
    let mut run_vision = true;
    let mut ai_provider = String::from("ollama");
    let mut ai_api_key = String::new();
    let mut ai_model = String::new();
    let mut ai_base_url = String::new();

    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let name = field.name().unwrap_or("").to_string();
                if name == "diagram" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            diagram_filename = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_DIAGRAM_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "DIAGRAM_TOO_LARGE",
                                    format!(
                                        "Diagram file exceeds maximum size of {} MB.",
                                        MAX_DIAGRAM_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            diagram_bytes = Some(b.to_vec());
                        }
                        Err(e) => {
                            let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                                StatusCode::PAYLOAD_TOO_LARGE
                            } else {
                                StatusCode::BAD_REQUEST
                            };
                            return error_json(
                                status,
                                "INVALID_DIAGRAM_FILE",
                                format!("Failed reading imported diagram: {e}"),
                            );
                        }
                    }
                    continue;
                }
                if name == "scope_file" || name == "plan_file" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            scope_file_name = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_SCOPE_DOC_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "SCOPE_FILE_TOO_LARGE",
                                    format!(
                                        "Project Plan / Scope file exceeds maximum size of {} MB.",
                                        MAX_SCOPE_DOC_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            if !b.is_empty() {
                                scope_file_bytes = Some(b.to_vec());
                            }
                        }
                        Err(e) => {
                            let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                                StatusCode::PAYLOAD_TOO_LARGE
                            } else {
                                StatusCode::BAD_REQUEST
                            };
                            return error_json(
                                status,
                                "INVALID_SCOPE_FILE",
                                format!("Failed reading imported project plan: {e}"),
                            );
                        }
                    }
                    continue;
                }
                let text = match field.text().await {
                    Ok(t) => t,
                    Err(e) => {
                        return error_json(
                            StatusCode::BAD_REQUEST,
                            "INVALID_FORM_FIELD",
                            format!("Failed reading form field '{name}': {e}"),
                        );
                    }
                };
                match name.as_str() {
                    "message" => message = text,
                    "scope_of_work" => scope_text = text,
                    "import_kind" => import_kind = text.trim().to_ascii_lowercase(),
                    "estimate_id" => estimate_id = text.trim().to_string(),
                    "active_tier" => {
                        active_tier = match text.trim().to_ascii_lowercase().as_str() {
                            "low" => TierKey::Low,
                            "high" => TierKey::High,
                            _ => TierKey::Medium,
                        };
                    }
                    "current_estimate_json" => current_estimate_json = text,
                    "apply_to_estimate" => {
                        apply_to_estimate = parse_bool_form(&text, apply_to_estimate)
                    }
                    "run_vision" => run_vision = parse_bool_form(&text, run_vision),
                    "ai_provider" => ai_provider = text,
                    "ai_api_key" => ai_api_key = text,
                    "ai_model" => ai_model = text,
                    "ai_base_url" => ai_base_url = text,
                    _ => {}
                }
            }
            Ok(None) => break,
            Err(e) => {
                let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return error_json(
                    status,
                    "INVALID_MULTIPART_REQUEST",
                    format!("Malformed multipart plan import request: {e}"),
                );
            }
        }
    }

    if diagram_bytes.is_none() && scope_file_bytes.is_none() {
        return error_json(
            StatusCode::BAD_REQUEST,
            "MISSING_DIAGRAM_FILE",
            "Missing required 'diagram' or 'plan_file' upload.",
        );
    }

    let has_diagram_upload = diagram_bytes.is_some();
    let has_plan_upload = scope_file_bytes.is_some();
    let resolved_import_kind = if !import_kind.is_empty() {
        import_kind
    } else if has_diagram_upload && has_plan_upload {
        "diagram_and_plan".to_string()
    } else if has_plan_upload {
        "plan".to_string()
    } else {
        "diagram".to_string()
    };

    let cfg = &state.settings;
    let fname_for_load = diagram_filename.clone();
    let scope_in = scope_text.clone();
    let msg_for_scope = message.clone();
    let sf_name = scope_file_name.clone();
    let sf_bytes = scope_file_bytes;

    let loaded_pair = match run_in_io_pool(move || {
        // Combine optional descriptive scope notes from the user's chat message (unless it is a question).
        let msg_trim = msg_for_scope.trim();
        let msg_low = msg_trim.to_ascii_lowercase();
        let msg_has_scope_detail = !msg_trim.is_empty()
            && !is_plan_scope_query_phrasing(&msg_low)
            && (msg_low.contains("existing")
                || msg_low.contains("renovat")
                || msg_low.contains("remodel")
                || msg_low.contains("replace")
                || msg_low.contains("new build")
                || msg_low.contains("scope"));
        let mut extra_scope = scope_in.trim().to_string();
        if msg_has_scope_detail {
            if !extra_scope.is_empty() {
                extra_scope.push_str("\n\n");
            }
            extra_scope.push_str(msg_trim);
        }

        if let Some(raw_bytes) = diagram_bytes {
            let mut loaded = load_diagram_bytes(&fname_for_load, &raw_bytes)?;
            let mut combined_scope = extra_scope;
            if let Some(ref bytes) = sf_bytes {
                merge_plan_document_into_diagram(&mut loaded, &sf_name, bytes, &mut combined_scope)?;
            }
            reanalyze_loaded_diagram_with_scope(&mut loaded, &combined_scope, "");
            Ok::<_, buildercost_core::diagram_loader::DiagramLoaderError>((loaded, combined_scope))
        } else {
            let bytes = sf_bytes.expect("checked above");
            load_standalone_plan_document(&sf_name, &bytes, &extra_scope)
        }
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(exc)) => {
            let status = StatusCode::from_u16(exc.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            return error_json(status, &exc.error_code, exc.message);
        }
        Err(e) => {
            return error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DIAGRAM_PROCESSING_ERROR",
                e.to_string(),
            );
        }
    };

    let (mut loaded, combined_scope) = loaded_pair;
    if run_vision && !loaded.fast_vision_base64.is_empty() && loaded.pdf_text.trim().len() < 80 {
        if let Some(vision_plan_read) = inspect_diagram_plan_vision_quick(&loaded, cfg).await {
            if loaded.detected_address.is_none() {
                if let Some(addr) = extract_residential_address_from_text(&vision_plan_read) {
                    loaded.detected_address = Some(addr);
                }
            }
            reanalyze_loaded_diagram_with_scope(&mut loaded, &combined_scope, &vision_plan_read);
        }
    }

    let inspect_resp = to_inspect_response(&loaded);
    let scope_analysis = loaded.scope_analysis.clone().unwrap_or_default();
    let has_diagram_visual = has_diagram_upload || !loaded.preview_data_url.is_empty();
    let source_label = match resolved_import_kind.as_str() {
        "diagram" => "diagram",
        "diagram_and_plan" => "diagram & project plan",
        _ => "project plan",
    };
    let verdict_text = format_plan_import_scope_verdict(
        source_label,
        &loaded.filename,
        loaded.page_count,
        loaded.selected_page,
        loaded.detected_address.as_deref(),
        &scope_analysis,
    );

    let msg_low = message.trim().to_ascii_lowercase();
    let asks_mutation = msg_low.contains("apply")
        || msg_low.contains("update")
        || msg_low.contains("switch")
        || msg_low.contains("convert")
        || msg_low.contains("estimate");
    let is_inspect_only = !apply_to_estimate
        || (is_plan_scope_query_phrasing(&msg_low) && !asks_mutation);

    let snapshot: Option<ChatImportEstimateSnapshot> = if !current_estimate_json.trim().is_empty() {
        match serde_json::from_str::<ChatImportEstimateSnapshot>(&current_estimate_json) {
            Ok(s) => {
                if let Err(msg) = s.building_summary.validate() {
                    return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
                }
                Some(s)
            }
            Err(e) => {
                return error_json(
                    StatusCode::BAD_REQUEST,
                    "INVALID_ESTIMATE_SNAPSHOT",
                    format!("Invalid current_estimate_json payload: {e}"),
                );
            }
        }
    } else {
        None
    };

    let import_tag = match resolved_import_kind.as_str() {
        "diagram" => "Imported Diagram",
        "diagram_and_plan" => "Imported Diagram + Plan",
        _ => "Imported Plan",
    };
    let user_log_text = if message.trim().is_empty() {
        format!("[{import_tag}: {}]", loaded.filename)
    } else {
        format!("[{import_tag}: {}] {}", loaded.filename, message.trim())
    };

    // Case A: No active estimate yet OR read-only inspection requested -> return plan verdict + metadata
    let has_snapshot = snapshot.is_some();
    let Some(snap) = snapshot.filter(|_| !is_inspect_only) else {
        let guidance = if !has_snapshot {
            if has_diagram_visual {
                " Click 'Estimate This Plan (Lean 4)' to generate a full 3-tier Lean 4-verified cost estimate using this detected scope."
            } else {
                " Import a Building Diagram (1A or '+ Import Diagram') to run a full 3-tier Lean 4-verified estimate using this detected scope."
            }
        } else {
            " Click 'Apply Plan Scope to Active Estimate' to reconcile your active estimate with this plan and verify in Lean 4."
        };
        let reply = format!("{verdict_text}{guidance}");
        let chat_history: Vec<EstimateChatMessage> = if is_valid_estimate_id(&estimate_id) {
            let cfg_chat = cfg.clone();
            let est_id_chat = estimate_id.clone();
            let u_txt = user_log_text.clone();
            let r_txt = reply.clone();
            run_in_io_pool(move || {
                let Ok(store) = get_store(&cfg_chat) else {
                    return Vec::new();
                };
                let _ = store.append_chat_message(
                    &est_id_chat,
                    "user",
                    &u_txt,
                    &[],
                    None,
                    None,
                    None,
                    None,
                    "user",
                );
                let _ = store.append_chat_message(
                    &est_id_chat,
                    "assistant",
                    &r_txt,
                    &[],
                    None,
                    None,
                    None,
                    None,
                    "plan_import_inspector",
                );
                store.list_chat_messages(&est_id_chat, 100)
            })
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        return Json(json!({
            "estimate_id": if estimate_id.is_empty() { Value::Null } else { json!(estimate_id) },
            "active_tier": active_tier,
            "reply": reply,
            "engine_used": "plan_import_inspector",
            "import_kind": resolved_import_kind,
            "has_diagram_visual": has_diagram_visual,
            "changes_applied": [],
            "updated": false,
            "detected_project_scope": scope_analysis.detected_project_scope,
            "scope_confidence": scope_analysis.scope_confidence,
            "detected_existing_structures": scope_analysis.detected_existing_structures,
            "explicit_replace_structures": scope_analysis.explicit_replace_structures,
            "detected_work_items": scope_analysis.detected_work_items,
            "scope_analysis": scope_analysis,
            "imported_plan": inspect_resp,
            "chat_history": chat_history,
        }))
        .into_response();
    };

    // Case B: Apply imported plan's detected Renovation / New Construction scope + deliverables
    // (plus any accompanying chat instruction) to the open estimate and verify in Lean 4!
    let before_grand = match active_tier {
        TierKey::Low => snap.tiers.low.totals.grand_total_usd,
        TierKey::Medium => snap.tiers.medium.totals.grand_total_usd,
        TierKey::High => snap.tiers.high.totals.grand_total_usd,
    };

    let mut ops: Vec<ChatPatchOp> = Vec::new();
    let cur_scope = snap
        .build_spec_applied
        .as_ref()
        .map(|s| s.project_scope.as_str())
        .unwrap_or("new_build");

    if scope_analysis.detected_project_scope == "renovation" {
        let mut target_existing = scope_analysis.detected_existing_structures.clone();
        if target_existing.is_empty() {
            target_existing = DEFAULT_RENOVATION_EXISTING_STRUCTURES
                .iter()
                .filter(|k| {
                    !scope_analysis
                        .explicit_replace_structures
                        .iter()
                        .any(|r| r == *k)
                })
                .map(|k| (*k).to_string())
                .collect();
        }
        ops.push(ChatPatchOp::SetProjectScope {
            scope: "renovation".to_string(),
            existing_structures: Some(target_existing),
        });
    } else if scope_analysis.detected_project_scope == "new_build"
        && scope_analysis.scope_confidence == "high"
        && cur_scope == "renovation"
    {
        ops.push(ChatPatchOp::SetProjectScope {
            scope: "new_build".to_string(),
            existing_structures: Some(Vec::new()),
        });
    }

    if !combined_scope.is_empty() || !scope_analysis.detected_work_items.is_empty() {
        let sow_text = if !combined_scope.is_empty() {
            combined_scope.clone()
        } else {
            format!(
                "Imported plan '{}': {}",
                loaded.filename,
                scope_analysis.detected_work_items.join(", ")
            )
        };
        ops.push(ChatPatchOp::UpdateScopeOfWork {
            scope_of_work: sow_text,
            apply_detected_scope: false,
        });
    }

    let plan_ctx = ChatPlanContext {
        scope_of_work: combined_scope.clone(),
        plan_notes: scope_analysis.plan_notes_excerpt.clone(),
        room_schedule: snap.room_schedule.clone(),
        scope_analysis: Some(scope_analysis.clone()),
        permit_specs: loaded.permit_specs.clone(),
    };

    let mut engine_used = "plan_import_engine".to_string();
    if !message.trim().is_empty() && !is_plan_scope_query_phrasing(&msg_low) {
        let extra = plan_chat_ops_hybrid(
            message.trim(),
            &snap.building_summary,
            &snap.location,
            &snap.tiers,
            active_tier,
            snap.build_spec_applied.as_ref(),
            &plan_ctx,
            &ai_provider,
            &ai_api_key,
            &ai_model,
            &ai_base_url,
            cfg,
        )
        .await;
        if !extra.ops.is_empty() {
            engine_used = format!("plan_import+{}", extra.engine_used);
            for op in extra.ops {
                if !ops.contains(&op) {
                    ops.push(op);
                }
            }
        }
    }

    let regional_bench = lookup_location_benchmark(&snap.location, None);
    let applied = apply_chat_ops_to_estimate(
        &ops,
        &snap.building_summary,
        &snap.location,
        &snap.tiers,
        active_tier,
        snap.build_spec_applied.as_ref(),
        &plan_ctx,
        regional_bench.mandatory_fire_sprinkler,
        cfg,
    )
    .await;

    let effective_est_id = if !estimate_id.is_empty() {
        estimate_id.clone()
    } else {
        generate_uuid_v4()
    };

    let (tiers_payload, report_cert, benchmark_comp, new_rev, prev_rev) = if applied.updated {
        let bench = evaluate_benchmark_alignment_with_scope(
            &applied.location,
            applied.building_summary.conditioned_sqft,
            &applied.tiers.low.totals,
            &applied.tiers.medium.totals,
            &applied.tiers.high.totals,
            &applied.tiers.low.materials,
            &applied.tiers.medium.materials,
            &applied.tiers.high.materials,
            &applied.tiers.low.labor,
            &applied.tiers.medium.labor,
            &applied.tiers.high.labor,
            None,
            None,
            &applied.build_spec_applied.project_scope,
            &applied.build_spec_applied.existing_structures,
        );

        let (tiers_obj, cert) = match verify_and_assemble_lean_tiers(
            &effective_est_id,
            &applied.building_summary,
            &applied.location,
            &applied.tiers,
            Some(&applied.build_spec_applied),
            Some(&bench),
            cfg,
            "chat plan-imported estimate bundle",
        )
        .await
        {
            Ok(pair) => pair,
            Err(resp) => return resp,
        };

        let active_tier_ref = match applied.active_tier {
            TierKey::Low => &tiers_obj.low,
            TierKey::Medium => &tiers_obj.medium,
            TierKey::High => &tiers_obj.high,
        };
        let ev_type = if applied.build_spec_applied.project_scope == "renovation" {
            "renovation_mode"
        } else {
            "chat_edit"
        };
        let note = format!(
            "Chat Plan Import ({}): {}",
            loaded.filename,
            applied.changes_applied.join("; ")
        );
        let change_json = json!({
            "tiers": &tiers_obj,
            "materials": &active_tier_ref.materials,
            "labor": &active_tier_ref.labor,
            "totals": &active_tier_ref.totals,
            "lean_validation": &active_tier_ref.lean_validation,
            "report_certificate": &cert,
            "benchmark_comparison": &bench,
            "build_spec_applied": &applied.build_spec_applied,
        });
        let cfg_store = cfg.clone();
        let est_id_save = effective_est_id.clone();
        let tier_str = applied.active_tier.as_str().to_string();
        let bs_val = serde_json::to_value(&applied.building_summary).unwrap_or(Value::Null);
        let loc_val = serde_json::to_value(&applied.location).unwrap_or(Value::Null);
        let rev_pair = run_in_io_pool(move || {
            let store = get_store(&cfg_store).ok()?;
            store.update_estimate_from_change(
                &est_id_save,
                &change_json,
                &bs_val,
                &loc_val,
                &tier_str,
                ev_type,
                &note,
            )
        })
        .await
        .ok()
        .flatten();
        let (nr, pr) = match rev_pair {
            Some((n, p)) => (Some(n), p),
            None => (None, None),
        };
        (tiers_obj, cert, Some(bench), nr, pr)
    } else {
        let cert = verify_full_estimate_with_lean(
            &effective_est_id,
            &snap.building_summary,
            &snap.location,
            &snap.tiers,
            snap.build_spec_applied.as_ref(),
            None,
            cfg,
        )
        .await;
        (snap.tiers.clone(), cert, None, None, None)
    };

    let active_res = match applied.active_tier {
        TierKey::Low => &tiers_payload.low,
        TierKey::Medium => &tiers_payload.medium,
        TierKey::High => &tiers_payload.high,
    };
    let after_grand = active_res.totals.grand_total_usd;

    let reply = if applied.updated {
        let delta = after_grand - before_grand;
        let pct = if before_grand > 0.01 {
            (delta / before_grand) * 100.0
        } else {
            0.0
        };
        let sign = if delta >= 0.0 { "+" } else { "-" };
        let rev_suffix = new_rev
            .map(|r| format!(" Saved as SQLite Rev #{r}."))
            .unwrap_or_default();
        format!(
            "{verdict_text} Applied to your estimate ({}). {} tier Grand Total: ${:.2} -> ${:.2} USD ({}${:.2}, {:+.1}%). All 3 tiers & scope formally verified by Lean 4 ({}).{}",
            applied.changes_applied.join("; "),
            applied.active_tier.as_str().to_uppercase(),
            before_grand,
            after_grand,
            sign,
            delta.abs(),
            pct,
            report_cert.certificate_id,
            rev_suffix
        )
    } else {
        format!(
            "{verdict_text} Your current estimate already matches this scope — click 'Estimate This Plan (Lean 4)' to run a brand-new full takeoff from this plan."
        )
    };

    let chat_history: Vec<EstimateChatMessage> = if is_valid_estimate_id(&effective_est_id) {
        let cfg_chat = cfg.clone();
        let est_id_chat = effective_est_id.clone();
        let u_txt = user_log_text.clone();
        let r_txt = reply.clone();
        let changes_clone = applied.changes_applied.clone();
        let eng_clone = engine_used.clone();
        let was_upd = applied.updated;
        run_in_io_pool(move || {
            let Ok(store) = get_store(&cfg_chat) else {
                return Vec::new();
            };
            let _ = store.append_chat_message(
                &est_id_chat,
                "user",
                &u_txt,
                &[],
                None,
                None,
                None,
                None,
                "user",
            );
            let _ = store.append_chat_message(
                &est_id_chat,
                "assistant",
                &r_txt,
                &changes_clone,
                if was_upd { Some(before_grand) } else { None },
                if was_upd { Some(after_grand) } else { None },
                new_rev,
                prev_rev,
                &eng_clone,
            );
            store.list_chat_messages(&est_id_chat, 100)
        })
        .await
        .unwrap_or_default()
    } else {
        Vec::new()
    };

    Json(json!({
        "estimate_id": effective_est_id,
        "active_tier": applied.active_tier,
        "reply": reply,
        "engine_used": engine_used,
        "changes_applied": applied.changes_applied,
        "updated": applied.updated,
        "revision_number": new_rev,
        "previous_revision_number": prev_rev,
        "before_grand_total_usd": before_grand,
        "after_grand_total_usd": after_grand,
        "build_spec_applied": applied.build_spec_applied,
        "building_summary": applied.building_summary,
        "location": applied.location,
        "materials": active_res.materials,
        "labor": active_res.labor,
        "totals": active_res.totals,
        "lean_validation": active_res.lean_validation,
        "tiers": tiers_payload,
        "report_certificate": report_cert,
        "benchmark_comparison": benchmark_comp,
        "detected_project_scope": scope_analysis.detected_project_scope,
        "scope_confidence": scope_analysis.scope_confidence,
        "detected_existing_structures": scope_analysis.detected_existing_structures,
        "explicit_replace_structures": scope_analysis.explicit_replace_structures,
        "detected_work_items": scope_analysis.detected_work_items,
        "scope_analysis": scope_analysis,
        "import_kind": resolved_import_kind,
        "has_diagram_visual": has_diagram_visual,
        "imported_plan": inspect_resp,
        "chat_history": chat_history,
    }))
    .into_response()
}

#[derive(Default)]
struct EstimateFormFields {
    diagram_filename: String,
    diagram_bytes: Option<Vec<u8>>,
    location: String,
    ai_provider: String,
    ai_api_key: String,
    ai_model: String,
    ai_base_url: String,
    auto_pull_ollama: bool,
    overhead_bps: i64,
    allow_live_pricing: bool,
    use_diagram_address: bool,
    reconcile_full_takeoff: bool,
    display_currency: String,
    project_scope: String,
    existing_structures: String,
    scope_of_work: String,
    scope_file_name: String,
    scope_file_bytes: Option<Vec<u8>>,
    structure_type: String,
    rebar_spec: String,
    ceiling_type: String,
    roofing_type: String,
    doors_type: String,
    windows_type: String,
    plumbing_type: String,
    electrical_type: String,
    permit_scope: String,
    debris_scope: String,
    override_area: String,
    override_area_unit: String,
    override_stories: String,
    bls_api_key: String,
    fred_api_key: String,
    census_api_key: String,
    google_cse_api_key: String,
    google_cse_cx: String,
    geoapify_api_key: String,
    opencage_api_key: String,
    exchangerate_api_key: String,
    serpapi_api_key: String,
    serper_api_key: String,
    brave_search_api_key: String,
    tavily_api_key: String,
    exa_api_key: String,
    onebuild_api_key: String,
}

impl EstimateFormFields {
    fn new_with_defaults() -> Self {
        Self {
            diagram_filename: "diagram.png".to_string(),
            diagram_bytes: None,
            location: String::new(),
            ai_provider: "ollama".to_string(),
            ai_api_key: String::new(),
            ai_model: String::new(),
            ai_base_url: String::new(),
            auto_pull_ollama: true,
            overhead_bps: 1500,
            allow_live_pricing: true,
            use_diagram_address: true,
            reconcile_full_takeoff: true,
            display_currency: "AUTO".to_string(),
            project_scope: "auto".to_string(),
            existing_structures: String::new(),
            scope_of_work: String::new(),
            scope_file_name: String::new(),
            scope_file_bytes: None,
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
            override_area: String::new(),
            override_area_unit: "sq_ft".to_string(),
            override_stories: String::new(),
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
        }
    }
}

async fn estimate_handler(
    State(state): State<Arc<AppState>>,
    mut multipart: Multipart,
) -> Response {
    let mut form = EstimateFormFields::new_with_defaults();

    loop {
        match multipart.next_field().await {
            Ok(Some(field)) => {
                let name = field.name().unwrap_or("").to_string();
                if name == "diagram" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            form.diagram_filename = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_DIAGRAM_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "DIAGRAM_TOO_LARGE",
                                    format!(
                                        "Diagram file exceeds maximum size of {} MB.",
                                        MAX_DIAGRAM_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            form.diagram_bytes = Some(b.to_vec());
                        }
                        Err(e) => {
                            let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                                StatusCode::PAYLOAD_TOO_LARGE
                            } else {
                                StatusCode::BAD_REQUEST
                            };
                            return error_json(
                                status,
                                "INVALID_DIAGRAM_FILE",
                                format!("Failed reading uploaded diagram: {e}"),
                            );
                        }
                    }
                    continue;
                }
                if name == "scope_file" || name == "plan_file" {
                    if let Some(fname) = field.file_name() {
                        if !fname.trim().is_empty() {
                            form.scope_file_name = fname.to_string();
                        }
                    }
                    match field.bytes().await {
                        Ok(b) => {
                            if b.len() > MAX_SCOPE_DOC_BYTES {
                                return error_json(
                                    StatusCode::PAYLOAD_TOO_LARGE,
                                    "SCOPE_FILE_TOO_LARGE",
                                    format!(
                                        "Project Plan / Scope file exceeds maximum size of {} MB.",
                                        MAX_SCOPE_DOC_BYTES / (1024 * 1024)
                                    ),
                                );
                            }
                            if !b.is_empty() {
                                form.scope_file_bytes = Some(b.to_vec());
                            }
                        }
                        Err(e) => {
                            return error_json(
                                StatusCode::BAD_REQUEST,
                                "INVALID_SCOPE_FILE",
                                format!("Failed reading uploaded Project Plan / Scope file: {e}"),
                            );
                        }
                    }
                    continue;
                }

                let text = match field.text().await {
                    Ok(t) => t,
                    Err(e) => {
                        return error_json(
                            StatusCode::BAD_REQUEST,
                            "INVALID_FORM_FIELD",
                            format!("Failed reading form field '{name}': {e}"),
                        );
                    }
                };

                match name.as_str() {
                    "location" => form.location = text,
                    "ai_provider" => form.ai_provider = text,
                    "ai_api_key" => form.ai_api_key = text,
                    "ai_model" => form.ai_model = text,
                    "ai_base_url" => form.ai_base_url = text,
                    "auto_pull_ollama" => {
                        form.auto_pull_ollama = parse_bool_form(&text, form.auto_pull_ollama)
                    }
                    "overhead_bps" => {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            match trimmed.parse::<i64>() {
                                Ok(v) if (0..=5000).contains(&v) => form.overhead_bps = v,
                                Ok(v) => {
                                    return error_json(
                                        StatusCode::UNPROCESSABLE_ENTITY,
                                        "VALIDATION_ERROR",
                                        format!("overhead_bps must be in 0..=5000, got {v}"),
                                    );
                                }
                                Err(_) => {
                                    return error_json(
                                        StatusCode::UNPROCESSABLE_ENTITY,
                                        "VALIDATION_ERROR",
                                        format!("Invalid integer for overhead_bps: '{trimmed}'"),
                                    );
                                }
                            }
                        }
                    }
                    "allow_live_pricing" => {
                        form.allow_live_pricing = parse_bool_form(&text, form.allow_live_pricing)
                    }
                    "use_diagram_address" => {
                        form.use_diagram_address = parse_bool_form(&text, form.use_diagram_address)
                    }
                    "reconcile_full_takeoff" => {
                        form.reconcile_full_takeoff =
                            parse_bool_form(&text, form.reconcile_full_takeoff)
                    }
                    "display_currency" => form.display_currency = text,
                    "project_scope" => form.project_scope = text,
                    "existing_structures" => form.existing_structures = text,
                    "scope_of_work" => form.scope_of_work = text,
                    "structure_type" => form.structure_type = text,
                    "rebar_spec" => form.rebar_spec = text,
                    "ceiling_type" => form.ceiling_type = text,
                    "roofing_type" => form.roofing_type = text,
                    "doors_type" => form.doors_type = text,
                    "windows_type" => form.windows_type = text,
                    "plumbing_type" => form.plumbing_type = text,
                    "electrical_type" => form.electrical_type = text,
                    "permit_scope" => form.permit_scope = text,
                    "debris_scope" => form.debris_scope = text,
                    "override_area" => form.override_area = text,
                    "override_area_unit" => form.override_area_unit = text,
                    "override_stories" => form.override_stories = text,
                    "bls_api_key" => form.bls_api_key = text,
                    "fred_api_key" => form.fred_api_key = text,
                    "census_api_key" => form.census_api_key = text,
                    "google_cse_api_key" => form.google_cse_api_key = text,
                    "google_cse_cx" => form.google_cse_cx = text,
                    "geoapify_api_key" => form.geoapify_api_key = text,
                    "opencage_api_key" => form.opencage_api_key = text,
                    "exchangerate_api_key" => form.exchangerate_api_key = text,
                    "serpapi_api_key" => form.serpapi_api_key = text,
                    "serper_api_key" => form.serper_api_key = text,
                    "brave_search_api_key" => form.brave_search_api_key = text,
                    "tavily_api_key" => form.tavily_api_key = text,
                    "exa_api_key" => form.exa_api_key = text,
                    "onebuild_api_key" => form.onebuild_api_key = text,
                    _ => {}
                }
            }
            Ok(None) => break,
            Err(e) => {
                let status = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return error_json(
                    status,
                    "INVALID_MULTIPART_REQUEST",
                    format!("Malformed multipart request: {e}"),
                );
            }
        }
    }

    let (raw_bytes, fallback_used_plan_as_diagram) = if let Some(bytes) = form.diagram_bytes {
        (bytes, false)
    } else if let Some(plan_bytes) = form.scope_file_bytes.clone() {
        let ext = Path::new(&form.scope_file_name)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| format!(".{}", s.to_ascii_lowercase()))
            .unwrap_or_default();
        if matches!(ext.as_str(), ".pdf" | ".png" | ".jpg" | ".jpeg" | ".webp") {
            form.diagram_filename = form.scope_file_name.clone();
            (plan_bytes, true)
        } else {
            return error_json(
                StatusCode::BAD_REQUEST,
                "MISSING_DIAGRAM_FILE",
                "Please import a Building Diagram (PNG, JPG, WEBP, or PDF) to run visual cost takeoff alongside your Project Plan.",
            );
        }
    } else {
        return error_json(
            StatusCode::BAD_REQUEST,
            "MISSING_DIAGRAM_FILE",
            "Missing required 'diagram' file field.",
        );
    };

    let cfg = &state.settings;
    // Apply optional per-request pricing, geocoding & FX API keys in memory ONLY.
    let mut effective_cfg = cfg.clone();
    if !form.bls_api_key.trim().is_empty() {
        effective_cfg.bls_api_key = form.bls_api_key.trim().to_string();
    }
    if !form.fred_api_key.trim().is_empty() {
        effective_cfg.fred_api_key = form.fred_api_key.trim().to_string();
    }
    if !form.census_api_key.trim().is_empty() {
        effective_cfg.census_api_key = form.census_api_key.trim().to_string();
    }
    if !form.google_cse_api_key.trim().is_empty() {
        effective_cfg.google_cse_api_key = form.google_cse_api_key.trim().to_string();
    }
    if !form.google_cse_cx.trim().is_empty() {
        effective_cfg.google_cse_cx = form.google_cse_cx.trim().to_string();
    }
    if !form.geoapify_api_key.trim().is_empty() {
        effective_cfg.geoapify_api_key = form.geoapify_api_key.trim().to_string();
    }
    if !form.opencage_api_key.trim().is_empty() {
        effective_cfg.opencage_api_key = form.opencage_api_key.trim().to_string();
    }
    if !form.exchangerate_api_key.trim().is_empty() {
        effective_cfg.exchangerate_api_key = form.exchangerate_api_key.trim().to_string();
    }
    if !form.serpapi_api_key.trim().is_empty() {
        effective_cfg.serpapi_api_key = form.serpapi_api_key.trim().to_string();
    }
    if !form.serper_api_key.trim().is_empty() {
        effective_cfg.serper_api_key = form.serper_api_key.trim().to_string();
    }
    if !form.brave_search_api_key.trim().is_empty() {
        effective_cfg.brave_search_api_key = form.brave_search_api_key.trim().to_string();
    }
    if !form.tavily_api_key.trim().is_empty() {
        effective_cfg.tavily_api_key = form.tavily_api_key.trim().to_string();
    }
    if !form.exa_api_key.trim().is_empty() {
        effective_cfg.exa_api_key = form.exa_api_key.trim().to_string();
    }
    if !form.onebuild_api_key.trim().is_empty() {
        effective_cfg.onebuild_api_key = form.onebuild_api_key.trim().to_string();
    }

    let t_total_start = Instant::now();
    let t_diag_start = Instant::now();
    let diagram_filename_clone = form.diagram_filename.clone();
    let scope_text_in = form.scope_of_work.clone();
    let scope_fname_in = form.scope_file_name.clone();
    let scope_fbytes_in = form.scope_file_bytes.clone();
    let (mut loaded_diagram, combined_scope_of_work) = match run_in_io_pool(move || {
        let mut loaded = load_diagram_bytes(&diagram_filename_clone, &raw_bytes)?;
        let mut combined_scope = scope_text_in.trim().to_string();
        if !fallback_used_plan_as_diagram {
            if let Some(ref sf_bytes) = scope_fbytes_in {
                merge_plan_document_into_diagram(
                    &mut loaded,
                    &scope_fname_in,
                    sf_bytes,
                    &mut combined_scope,
                )?;
            }
        }
        reanalyze_loaded_diagram_with_scope(&mut loaded, &combined_scope, "");
        Ok::<_, buildercost_core::diagram_loader::DiagramLoaderError>((loaded, combined_scope))
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(exc)) => {
            let status = StatusCode::from_u16(exc.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            return error_json(status, &exc.error_code, exc.message);
        }
        Err(e) => {
            return error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DIAGRAM_PROCESSING_ERROR",
                e.to_string(),
            );
        }
    };
    let diagram_ms = t_diag_start.elapsed().as_millis() as u64;

    let mut detected_addr = loaded_diagram.detected_address.clone();
    let mut address_auto_applied = should_auto_apply_plan_address(
        &form.location,
        detected_addr.as_deref(),
        form.use_diagram_address,
    );
    let effective_location_query = if address_auto_applied {
        detected_addr
            .clone()
            .unwrap_or_else(|| "Austin, TX, USA".to_string())
    } else if !form.location.trim().is_empty() {
        form.location.trim().to_string()
    } else if let Some(ref addr) = detected_addr {
        addr.clone()
    } else {
        "Austin, TX, USA".to_string()
    };

    let parsed_area = {
        let trimmed = form.override_area.trim();
        if trimmed.is_empty() {
            None
        } else {
            match trimmed.parse::<f64>() {
                Ok(v) if v.is_finite() && v > 0.0 => Some(v),
                _ => {
                    return error_json(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "VALIDATION_ERROR",
                        format!("override_area must be a positive finite number, got '{trimmed}'"),
                    );
                }
            }
        }
    };
    let parsed_stories = {
        let trimmed = form.override_stories.trim();
        if trimmed.is_empty() {
            None
        } else {
            match trimmed.parse::<i64>() {
                Ok(s) => Some(s),
                Err(_) => {
                    return error_json(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "VALIDATION_ERROR",
                        format!("Invalid integer for override_stories: '{trimmed}'"),
                    );
                }
            }
        }
    };

    let norm_currency = {
        let up = form.display_currency.trim().to_ascii_uppercase();
        if up.is_empty() {
            "AUTO".to_string()
        } else {
            up
        }
    };
    let norm_spec = |raw: &str| -> String {
        let t = raw.trim();
        if t.is_empty() {
            "auto".to_string()
        } else {
            t.to_ascii_lowercase()
        }
    };
    let parsed_scope = {
        let s = form.project_scope.trim().to_ascii_lowercase();
        if s == "renovation" {
            "renovation".to_string()
        } else if s == "new_build" {
            "new_build".to_string()
        } else {
            "auto".to_string()
        }
    };
    let parsed_existing_raw: Vec<String> = {
        let raw = form.existing_structures.trim();
        if raw.is_empty() {
            Vec::new()
        } else if raw.starts_with('[') {
            serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
        } else {
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        }
    };
    let parsed_existing = if parsed_scope == "renovation" {
        normalize_existing_structures("renovation", &parsed_existing_raw)
    } else {
        Vec::new()
    };

    let candidate_spec = BuildSpecOptions {
        display_currency: norm_currency,
        project_scope: parsed_scope,
        existing_structures: parsed_existing,
        scope_of_work: combined_scope_of_work.clone(),
        structure_type: norm_spec(&form.structure_type),
        rebar_spec: norm_spec(&form.rebar_spec),
        ceiling_type: norm_spec(&form.ceiling_type),
        roofing_type: norm_spec(&form.roofing_type),
        doors_type: norm_spec(&form.doors_type),
        windows_type: norm_spec(&form.windows_type),
        plumbing_type: norm_spec(&form.plumbing_type),
        electrical_type: norm_spec(&form.electrical_type),
        permit_scope: norm_spec(&form.permit_scope),
        debris_scope: norm_spec(&form.debris_scope),
        override_area: parsed_area,
        override_area_unit: if form.override_area_unit.trim().is_empty() {
            "sq_ft".to_string()
        } else {
            form.override_area_unit.trim().to_ascii_lowercase()
        },
        override_stories: parsed_stories,
    };
    if let Err(msg) = candidate_spec.validate() {
        return error_json(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR", msg);
    }
    let build_spec = candidate_spec;

    let effective_provider = if !form.ai_provider.trim().is_empty() {
        form.ai_provider.trim().to_ascii_lowercase()
    } else if !cfg.paid_ai_provider.trim().is_empty() {
        cfg.paid_ai_provider.trim().to_ascii_lowercase()
    } else {
        "ollama".to_string()
    };

    if effective_provider == "ollama"
        && form.auto_pull_ollama
        && form.ai_base_url.trim().is_empty()
        && is_local_default_ollama_url(&cfg.ollama_base_url)
        && !check_ollama_reachable(Some(cfg), None).await
    {
        let _ = ensure_ollama_service_running(Some(cfg), true, true, None, 15, 0.5, 16).await;
    }

    let rl_engine = if cfg.enable_continuous_rl {
        let cfg_rl = cfg.clone();
        run_in_io_pool(move || get_rl_engine(Some(&cfg_rl)).ok())
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let rl_policy = if let Some(ref eng) = rl_engine {
        let eng_c = Arc::clone(eng);
        let pages = loaded_diagram.page_count;
        let stype = build_spec.structure_type.clone();
        run_in_io_pool(move || eng_c.select_extraction_policy(pages, &stype, "US"))
            .await
            .ok()
    } else {
        None
    };

    let rl_addendum = rl_policy
        .as_ref()
        .map(|p| p.prompt_addendum.clone())
        .unwrap_or_default();

    let ai_fut = async {
        let t0 = Instant::now();
        let res = extract_diagram_components(
            &loaded_diagram,
            &form.ai_provider,
            &form.ai_api_key,
            &form.ai_model,
            &form.ai_base_url,
            form.auto_pull_ollama,
            Some(&build_spec),
            &rl_addendum,
            Some(cfg),
            None,
        )
        .await;
        res.map(|ok| (ok, t0.elapsed().as_millis() as u64))
    };

    let geo_fut = async {
        let t0 = Instant::now();
        let res = geocode_location(
            &effective_location_query,
            &build_spec.display_currency,
            Some(&effective_cfg),
            None,
            form.allow_live_pricing,
        )
        .await;
        (res, t0.elapsed().as_millis() as u64)
    };

    let bls_fut = async {
        if form.allow_live_pricing {
            let _ = fetch_bls_series(Some(&effective_cfg), None, true).await;
        }
    };

    let (ai_res, (mut loc_result, mut geocode_ms), _) = tokio::join!(ai_fut, geo_fut, bls_fut);

    let (extraction, ai_ms) = match ai_res {
        Ok(pair) => pair,
        Err(exc) => {
            let status =
                StatusCode::from_u16(exc.status_code).unwrap_or(StatusCode::BAD_GATEWAY);
            return error_json(status, &exc.error_code, exc.message);
        }
    };

    if detected_addr.is_none() {
        if let Some(ref ai_addr) = extraction.data.building_summary.detected_address {
            let cleaned = extract_residential_address_from_text(ai_addr)
                .unwrap_or_else(|| ai_addr.trim().to_string());
            if cleaned.len() >= 8 {
                detected_addr = Some(cleaned.clone());
                if should_auto_apply_plan_address(
                    &form.location,
                    detected_addr.as_deref(),
                    form.use_diagram_address,
                ) {
                    address_auto_applied = true;
                    let t_regeo = Instant::now();
                    loc_result = geocode_location(
                        &cleaned,
                        &build_spec.display_currency,
                        Some(&effective_cfg),
                        None,
                        form.allow_live_pricing,
                    )
                    .await;
                    geocode_ms += t_regeo.elapsed().as_millis() as u64;
                }
            }
        }
    }

    // Re-analyze Plan + Vision Notes + Scope of Work jointly now that Stage 1 Vision has inspected the drawing!
    let mut final_scope_analysis = reanalyze_loaded_diagram_with_scope(
        &mut loaded_diagram,
        &combined_scope_of_work,
        &extraction.data.building_summary.vision_notes,
    );
    if build_spec.project_scope == "auto"
        && final_scope_analysis.detected_project_scope == "renovation"
    {
        final_scope_analysis.scope_auto_applied = true;
    }
    loaded_diagram.scope_analysis = Some(final_scope_analysis.clone());

    let regional_bench = lookup_location_benchmark(&loc_result, None);
    let (synthesized_data, applied_spec) = apply_build_spec_to_extraction_with_scope(
        &extraction.data,
        Some(&build_spec),
        &loc_result,
        form.reconcile_full_takeoff,
        loaded_diagram.permit_specs.as_ref(),
        Some(&final_scope_analysis),
        regional_bench.mandatory_fire_sprinkler,
    );

    let t_price_start = Instant::now();
    let search_model = extraction
        .provider_used
        .search_model
        .as_deref()
        .or(extraction.provider_used.reasoning_model.as_deref());
    let (priced_materials, priced_labor) = price_components_and_labor(
        &synthesized_data.components,
        &synthesized_data.labor_hints,
        form.allow_live_pricing,
        Some(&effective_cfg),
        None,
        None,
        true,
        Some(&loc_result),
        &extraction.provider_used.provider,
        search_model,
        &form.ai_api_key,
        &form.ai_base_url,
        true,
    )
    .await;
    let pricing_ms = t_price_start.elapsed().as_millis() as u64;

    let mut building_summary = BuildingSummary {
        building_type: synthesized_data.building_summary.building_type,
        stories: synthesized_data.building_summary.stories,
        footprint_sqft: synthesized_data.building_summary.footprint_sqft,
        conditioned_sqft: synthesized_data.building_summary.conditioned_sqft,
        dimensions_ft: synthesized_data.building_summary.dimensions_ft,
        rooms: synthesized_data.building_summary.rooms,
        vision_notes: synthesized_data.building_summary.vision_notes,
        detected_address: synthesized_data.building_summary.detected_address,
    };
    if building_summary.detected_address.is_none() {
        building_summary.detected_address = detected_addr.clone();
    }

    let effective_overhead_bps = if applied_spec
        .as_ref()
        .is_some_and(|s| s.project_scope == "renovation")
        && form.overhead_bps == 1500
    {
        RENOVATION_OFFSET_CONTINGENCY_BPS
    } else {
        form.overhead_bps
    };

    let tiered_calcs = build_tiered_estimates(
        &building_summary,
        &loc_result,
        &priced_materials,
        &priced_labor,
        effective_overhead_bps,
    );

    let estimate_id = generate_uuid_v4();
    let mut permit_drivers = loaded_diagram
        .permit_specs
        .as_ref()
        .map(|p| p.detected_drivers.clone())
        .unwrap_or_default();
    if regional_bench.mandatory_fire_sprinkler
        && !permit_drivers
            .iter()
            .any(|d| d.to_ascii_lowercase().contains("nfpa 13d"))
    {
        permit_drivers
            .push("Jurisdiction-Mandated NFPA 13D Residential Fire Sprinkler System".to_string());
    }

    let est_scope = applied_spec
        .as_ref()
        .map(|s| s.project_scope.as_str())
        .unwrap_or("new_build");
    let est_existing = applied_spec
        .as_ref()
        .map(|s| s.existing_structures.as_slice())
        .unwrap_or(&[]);
    let benchmark_comp = evaluate_benchmark_alignment_with_scope(
        &loc_result,
        building_summary.conditioned_sqft,
        &tiered_calcs.low.totals,
        &tiered_calcs.medium.totals,
        &tiered_calcs.high.totals,
        &tiered_calcs.low.materials,
        &tiered_calcs.medium.materials,
        &tiered_calcs.high.materials,
        &tiered_calcs.low.labor,
        &tiered_calcs.medium.labor,
        &tiered_calcs.high.labor,
        Some(&permit_drivers),
        None,
        est_scope,
        est_existing,
    );

    let t_lean_start = Instant::now();
    let room_fut = async {
        let Some(preview_img) = loaded_diagram.preview_image.clone() else {
            return (Vec::new(), None);
        };
        let rooms = building_summary.rooms.clone();
        let cond_sqft = building_summary.conditioned_sqft;
        let stories = building_summary.stories;
        run_in_io_pool(move || {
            let schedule = build_room_schedule(&rooms, cond_sqft, stories, &preview_img);
            let annotated = annotate_diagram_with_room_codes(&preview_img, &schedule).ok();
            (schedule, annotated)
        })
        .await
        .unwrap_or_else(|_| (Vec::new(), None))
    };

    let (lean_bundle_res, (room_schedule, annotated_preview_url)) = tokio::join!(
        verify_and_assemble_lean_tiers(
            &estimate_id,
            &building_summary,
            &loc_result,
            &tiered_calcs,
            applied_spec.as_ref(),
            Some(&benchmark_comp),
            cfg,
            "full 3-tier estimate bundle",
        ),
        room_fut,
    );
    let lean_ms = t_lean_start.elapsed().as_millis() as u64;

    let (tiers_payload, report_cert) = match lean_bundle_res {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let lean_med = tiers_payload.medium.lean_validation.clone();
    let computed = &tiered_calcs.medium;

    let rl_step = if let (Some(eng), Some(policy)) = (rl_engine, rl_policy) {
        let live_observations: Vec<PricingObservation> = priced_materials
            .iter()
            .filter(|pm| {
                matches!(
                    pm.pricing_source,
                    PricingSource::LiveWeb | PricingSource::LiveApi
                )
            })
            .map(|pm| PricingObservation {
                category: pm.category.clone(),
                unit: pm.unit.clone(),
                static_baseline_cents: if pm.static_baseline_cents > 0 {
                    pm.static_baseline_cents
                } else {
                    pm.base_unit_cost_cents
                },
                observed_unit_cents: pm.base_unit_cost_cents,
                observed_low_cents: pm.low_unit_cost_cents,
                observed_high_cents: pm.high_unit_cost_cents,
                source: pm.pricing_source.as_str().to_string(),
            })
            .collect();

        let mats_json: Vec<Value> = computed
            .materials
            .iter()
            .filter_map(|m| serde_json::to_value(m).ok())
            .collect();
        let labs_json: Vec<Value> = computed
            .labor
            .iter()
            .filter_map(|l| serde_json::to_value(l).ok())
            .collect();

        let est_id_rl = estimate_id.clone();
        let fname_rl = loaded_diagram.filename.clone();
        let fmt_rl = loaded_diagram.format.clone();
        let pages_rl = loaded_diagram.page_count;
        let sel_page_rl = loaded_diagram.selected_page;
        let cc_rl = loc_result.country_code.clone();
        let ccy_rl = loc_result.currency_code.clone();
        let prov_rl = extraction.provider_used.provider.clone();
        let vis_rl = extraction.provider_used.vision_model.clone();
        let reas_rl = extraction.provider_used.reasoning_model.clone();
        let retries_rl = extraction.repair_retries;
        let sqft_rl = building_summary.conditioned_sqft;
        let lean_ok_rl = report_cert.verified;
        let grand_rl = computed.totals.grand_total_usd;
        let bench_ok_rl = benchmark_comp.in_benchmark_range;

        run_in_io_pool(move || {
            eng.record_estimate_episode(
                &est_id_rl,
                &fname_rl,
                &fmt_rl,
                pages_rl,
                sel_page_rl,
                &cc_rl,
                &ccy_rl,
                &prov_rl,
                vis_rl.as_deref(),
                reas_rl.as_deref(),
                &policy,
                retries_rl,
                sqft_rl,
                &mats_json,
                &labs_json,
                &live_observations,
                lean_ok_rl,
                grand_rl,
                bench_ok_rl,
            )
        })
        .await
        .ok()
    } else {
        None
    };

    let total_ms = t_total_start.elapsed().as_millis() as u64;
    let workers = get_worker_counts();

    let response_obj = EstimateResponse {
        estimate_id,
        diagram: DiagramInfo {
            filename: loaded_diagram.filename,
            format: loaded_diagram.format,
            page_count: loaded_diagram.page_count,
            selected_page: loaded_diagram.selected_page,
            preview_data_url: loaded_diagram.preview_data_url,
            annotated_preview_data_url: annotated_preview_url,
            image_quality: loaded_diagram.image_quality,
            detected_address: detected_addr,
            address_auto_applied,
            permit_specs: loaded_diagram.permit_specs,
            scope_analysis: loaded_diagram.scope_analysis.clone(),
            room_schedule,
        },
        ai_provider_used: extraction.provider_used,
        building_summary,
        location: loc_result,
        materials: computed.materials.clone(),
        labor: computed.labor.clone(),
        totals: computed.totals.clone(),
        pricing_summary: computed.pricing_summary.clone(),
        lean_validation: lean_med,
        tiers: Some(tiers_payload),
        build_spec_applied: applied_spec,
        scope_analysis: loaded_diagram.scope_analysis,
        report_certificate: Some(report_cert),
        timing: Some(PipelineTimingInfo {
            diagram_ms,
            ai_ms,
            geocode_ms,
            pricing_ms,
            lean_ms,
            total_ms,
            process_workers: *workers.get("process_workers").unwrap_or(&4),
            parallel_mode: "multiprocess".to_string(),
        }),
        rl_step,
        benchmark_comparison: Some(benchmark_comp),
        chat_history: Vec::new(),
    };

    let cfg_save = cfg.clone();
    if let Ok(resp_val) = serde_json::to_value(&response_obj) {
        let _ = run_in_io_pool(move || {
            if let Ok(store) = get_store(&cfg_save) {
                store.save_estimate(&resp_val, "medium", 0);
            }
        })
        .await;
    }

    Json(response_obj).into_response()
}

// ============================================================================
// Router Builders & Dual-Listener Server
// ============================================================================

fn build_api_routes(state: Arc<AppState>) -> Router {
    let cors = build_cors_layer(&state);
    Router::new()
        .route("/api/health", get(api_health_handler))
        .route("/api/providers/status", get(providers_status_handler))
        .route(
            "/api/providers/ollama/provision",
            post(ollama_provision_handler),
        )
        .route("/api/tools/status", get(tools_status_handler))
        .route("/api/tools/provision", post(tools_provision_handler))
        .route("/api/currencies", get(currencies_handler))
        .route("/api/benchmarks", get(benchmarks_handler))
        .route("/api/rl/status", get(rl_status_handler))
        .route("/api/rl/feedback", post(rl_feedback_handler))
        .route("/api/rl/export", get(rl_export_handler))
        .route("/api/persistence/status", get(persistence_status_handler))
        .route(
            "/api/estimates",
            get(list_estimates_handler).delete(delete_all_saved_estimates_handler),
        )
        .route(
            "/api/estimates/{estimate_id}",
            get(get_saved_estimate_handler).delete(delete_saved_estimate_handler),
        )
        .route(
            "/api/estimates/{estimate_id}/agreements",
            patch(patch_estimate_agreements_handler),
        )
        .route(
            "/api/estimates/{estimate_id}/revisions",
            get(list_estimate_revisions_handler),
        )
        .route(
            "/api/estimates/{estimate_id}/revisions/{revision_number}",
            get(get_estimate_revision_handler),
        )
        .route(
            "/api/estimates/{estimate_id}/revisions/{revision_number}/restore",
            post(restore_estimate_revision_handler),
        )
        .route("/api/history", get(list_global_history_handler))
        .route("/api/diagram/inspect", post(inspect_diagram_handler))
        .route("/api/geocode", post(geocode_handler))
        .route("/api/validate-lean", post(validate_lean_handler))
        .route("/api/report/verify", post(verify_report_handler))
        .route("/api/report/excel", post(export_excel_report_handler))
        .route("/api/estimate/recalculate", post(recalculate_estimate_handler))
        .route("/api/estimate/scope", post(estimate_scope_handler))
        .route("/api/estimate/chat", post(estimate_chat_handler))
        .route(
            "/api/estimate/chat/import-plan",
            post(estimate_chat_import_plan_handler),
        )
        .route(
            "/api/estimates/{estimate_id}/chat",
            get(get_estimate_chat_handler).delete(clear_estimate_chat_handler),
        )
        .route("/api/estimate", post(estimate_handler))
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES))
        .layer(middleware::from_fn(timeout_middleware))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub fn build_backend_router(state: Arc<AppState>) -> Router {
    build_api_routes(state)
}

pub fn build_frontend_router(state: Arc<AppState>) -> Router {
    let static_service =
        ServeDir::new(&state.frontend_dir).append_index_html_on_directories(true);
    let api_router = build_api_routes(state.clone());

    Router::new()
        .route("/healthz", get(healthz_handler))
        .with_state(state)
        .merge(api_router)
        .fallback_service(static_service)
}

pub async fn serve_dual_listeners(
    backend_listener: TcpListener,
    frontend_listener: TcpListener,
    state: Arc<AppState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let backend_router = build_backend_router(state.clone());
    let frontend_router = build_frontend_router(state);

    let mut shutdown_b = shutdown_rx.clone();
    let backend_srv = axum::serve(
        backend_listener,
        backend_router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        while !*shutdown_b.borrow() {
            if shutdown_b.changed().await.is_err() {
                break;
            }
        }
    });

    let frontend_srv = axum::serve(
        frontend_listener,
        frontend_router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        while !*shutdown_rx.borrow() {
            if shutdown_rx.changed().await.is_err() {
                break;
            }
        }
    });

    let (res_b, res_f) = tokio::join!(backend_srv, frontend_srv);
    res_b?;
    res_f?;
    Ok(())
}

/// Convenience helper for verifying static UI directory existence.
pub fn has_static_ui(dir: &Path) -> bool {
    dir.join("index.html").is_file() && dir.join("app.js").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::{Method, Request};
    use buildercost_core::schemas::{
        LeanComponentInput, LeanLaborInput, LocationResponse, PricingSource, RetailerQuote, TierKey,
        ValidationResult,
    };
    use tower::ServiceExt;

    fn test_settings(tmp_dir: &Path) -> Settings {
        let mut s = Settings::from_env();
        s.data_dir_override = tmp_dir.to_string_lossy().to_string();
        s.app_db_path = tmp_dir.join("buildercost.db").to_string_lossy().to_string();
        s.rl_db_path = tmp_dir.join("rl_memory.db").to_string_lossy().to_string();
        s.ollama_base_url = "http://127.0.0.1:1".to_string();
        s
    }

    fn test_state(tmp_dir: &Path) -> Arc<AppState> {
        let settings = test_settings(tmp_dir);
        let frontend_dir = resolve_frontend_dir(&settings);
        Arc::new(AppState::new(
            settings,
            frontend_dir,
            3000,
            8000,
            "http://127.0.0.1:8000".to_string(),
        ))
    }

    async fn read_body_json(resp: Response) -> Value {
        let bytes = to_bytes(resp.into_body(), 16 * 1024 * 1024)
            .await
            .expect("body bytes");
        serde_json::from_slice(&bytes).expect("valid json body")
    }

    fn build_multipart_diagram(boundary: &str, filename: &str, content_type: &str, data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"diagram\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        body
    }

    fn golden_valid_lean_input() -> LeanEstimateInput {
        LeanEstimateInput {
            footprint_sqft_milli: 1_400_000,
            conditioned_sqft_milli: 2_400_000,
            stories: 2,
            material_multiplier_bps: 9800,
            labor_multiplier_bps: 9500,
            overhead_bps: 1000,
            material_adjusted_total_cents: 200_160,
            labor_adjusted_total_cents: 1_280_000,
            subtotal_adjusted_cents: 1_480_160,
            overhead_cents: 148_016,
            grand_total_cents: 1_628_176,
            components: vec![LeanComponentInput {
                name: "2x4 SPF Framing Lumber".to_string(),
                category: "framing".to_string(),
                unit: "stud".to_string(),
                qty_milli: 480_000,
                base_unit_cost_cents: 425,
                adjusted_unit_cost_cents: 417,
                adjusted_total_cents: 200_160,
            }],
            labor: vec![LeanLaborInput {
                trade: "Rough Carpentry & Framing".to_string(),
                hours_milli: 320_000,
                base_hourly_rate_cents: 4211,
                adjusted_hourly_rate_cents: 4000,
                adjusted_total_cents: 1_280_000,
            }],
        }
    }

    fn golden_building_and_tiers(
        settings: &Settings,
    ) -> (BuildingSummary, LocationResponse, EstimateTiers) {
        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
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
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mats = vec![buildercost_core::estimator::PricedMaterial {
            name: "2x4 SPF Framing Lumber".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 480.0,
            unit: "stud".into(),
            base_unit_cost_cents: 425,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "baseline".into(),
            source_url: None,
            fallback_reason: None,
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: Vec::<RetailerQuote>::new(),
            search_model_used: None,
            static_baseline_cents: 425,
        }];
        let labs = vec![buildercost_core::estimator::PricedLabor {
            trade: "Rough Carpentry & Framing".into(),
            hours: 320.0,
            base_hourly_rate_cents: 4211,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "baseline".into(),
            source_url: None,
            fallback_reason: None,
        }];
        let calc = build_tiered_estimates(&bs, &loc, &mats, &labs, 1000);
        let dummy_val = ValidationResult {
            valid: true,
            exit_code: 0,
            lean_version: "4.36.0".into(),
            theorem_ref: "BuilderCost.validateEstimate_sound".into(),
            checked_invariants: vec![],
            errors: vec![],
            computed: None,
        };
        let _ = settings;
        let tiers = EstimateTiers {
            low: TierEstimate {
                tier: TierKey::Low,
                label: tier_metadata(TierKey::Low).0.into(),
                description: tier_metadata(TierKey::Low).1.into(),
                materials: calc.low.materials.clone(),
                labor: calc.low.labor.clone(),
                totals: calc.low.totals.clone(),
                lean_validation: dummy_val.clone(),
            },
            medium: TierEstimate {
                tier: TierKey::Medium,
                label: tier_metadata(TierKey::Medium).0.into(),
                description: tier_metadata(TierKey::Medium).1.into(),
                materials: calc.medium.materials.clone(),
                labor: calc.medium.labor.clone(),
                totals: calc.medium.totals.clone(),
                lean_validation: dummy_val.clone(),
            },
            high: TierEstimate {
                tier: TierKey::High,
                label: tier_metadata(TierKey::High).0.into(),
                description: tier_metadata(TierKey::High).1.into(),
                materials: calc.high.materials.clone(),
                labor: calc.high.labor.clone(),
                totals: calc.high.totals.clone(),
                lean_validation: dummy_val,
            },
        };
        (bs, loc, tiers)
    }

    #[tokio::test]
    async fn healthz_and_static_ui_and_readonly_gets() {
        let tmp = std::env::temp_dir().join(format!("bc_srv_ro_{}", generate_uuid_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let state = test_state(&tmp);
        let app = build_frontend_router(state.clone());

        // /healthz
        let resp = app
            .clone()
            .oneshot(Request::builder().uri("/healthz").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let hz = read_body_json(resp).await;
        assert_eq!(hz["status"], "ok");
        assert_eq!(hz["port"], 3000);
        assert_eq!(hz["backend_url"], "http://127.0.0.1:8000");

        // Static UI files
        for (path, expected_ct) in [
            ("/", "text/html"),
            ("/index.html", "text/html"),
            ("/app.js", "javascript"),
            ("/styles.css", "text/css"),
            ("/favicon.ico", "icon"),
        ] {
            let r = app
                .clone()
                .oneshot(Request::builder().uri(path).body(axum::body::Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "static path {path}");
            let ct = r
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            assert!(
                ct.to_ascii_lowercase().contains(expected_ct) || path == "/favicon.ico",
                "unexpected content-type '{ct}' for {path}"
            );
        }

        // Read-only GET endpoints
        let h = app
            .clone()
            .oneshot(Request::builder().uri("/api/health").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(h.status(), StatusCode::OK);
        let hj = read_body_json(h).await;
        assert_eq!(hj["status"], "ok");
        assert_eq!(hj["lean_validator_ready"], true);
        assert_eq!(hj["default_ai_provider"], "ollama");

        let cur = app
            .clone()
            .oneshot(Request::builder().uri("/api/currencies").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(cur.status(), StatusCode::OK);
        let cur_j = read_body_json(cur).await;
        assert_eq!(cur_j.as_array().unwrap().len(), 34);

        let bmk = app
            .clone()
            .oneshot(Request::builder().uri("/api/benchmarks").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(bmk.status(), StatusCode::OK);
        let bmk_j = read_body_json(bmk).await;
        assert!(bmk_j["benchmarks"].as_array().unwrap().len() >= 25);

        let prov = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/providers/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(prov.status(), StatusCode::OK);

        let tools = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/tools/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(tools.status(), StatusCode::OK);
        let tools_j = read_body_json(tools).await;
        assert_eq!(tools_j["python_env"]["ready"], true);
        assert_eq!(tools_j["node_frontend"]["ready"], true);
        assert_eq!(tools_j["lean4"]["ready"], true);

        let rl_st = app
            .clone()
            .oneshot(Request::builder().uri("/api/rl/status").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(rl_st.status(), StatusCode::OK);

        let rl_exp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/rl/export?min_reward=0.25")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rl_exp.status(), StatusCode::OK);

        let per_st = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/persistence/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(per_st.status(), StatusCode::OK);

        let est_ls = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates?limit=30")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(est_ls.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn diagram_inspect_and_geocode_and_lean_and_sha256_and_excel() {
        let tmp = std::env::temp_dir().join(format!("bc_srv_full_{}", generate_uuid_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let state = test_state(&tmp);
        let app = build_backend_router(state.clone());

        let fixtures_dir = state.settings.workspace_dir.join("tests").join("fixtures");

        // 1. Corrupt diagram -> 400
        let corrupt = std::fs::read(fixtures_dir.join("corrupt_fake.png")).unwrap();
        let boundary = "----BuilderCostTestBoundary1234";
        let mp_corrupt = build_multipart_diagram(boundary, "corrupt_fake.png", "image/png", &corrupt);
        let r_corrupt = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/diagram/inspect")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(axum::body::Body::from(mp_corrupt))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_corrupt.status(), StatusCode::BAD_REQUEST);
        let ej = read_body_json(r_corrupt).await;
        assert_eq!(ej["error"], "INVALID_DIAGRAM_FILE");

        // 2. Valid fixtures
        for (fname, mime, expected_fmt) in [
            ("sample_house_2story.png", "image/png", "png"),
            ("sample_cottage_1story.jpg", "image/jpeg", "jpg"),
            ("sample_modern_townhome.webp", "image/webp", "webp"),
            ("sample_house_plan.pdf", "application/pdf", "pdf"),
        ] {
            let bytes = std::fs::read(fixtures_dir.join(fname)).unwrap();
            let mp = build_multipart_diagram(boundary, fname, mime, &bytes);
            let r = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri("/api/diagram/inspect")
                        .header(
                            header::CONTENT_TYPE,
                            format!("multipart/form-data; boundary={boundary}"),
                        )
                        .body(axum::body::Body::from(mp))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "fixture {fname}");
            let j = read_body_json(r).await;
            assert_eq!(j["format"], expected_fmt);
            assert!(j["preview_data_url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,"));
        }

        // 3. POST /api/geocode
        let r_geo = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/geocode")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&json!({"location": "Austin, TX", "display_currency": "AUTO"})).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_geo.status(), StatusCode::OK);
        let geo_j = read_body_json(r_geo).await;
        assert_eq!(geo_j["country_code"], "US");
        assert_eq!(geo_j["currency_code"], "USD");

        // 4. POST /api/validate-lean (200 & 422)
        let valid_lean = golden_valid_lean_input();
        let r_lean_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/validate-lean")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&valid_lean).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_lean_ok.status(), StatusCode::OK);
        assert_eq!(read_body_json(r_lean_ok).await["valid"], true);

        let mut bad_lean = valid_lean.clone();
        bad_lean.grand_total_cents += 1;
        let r_lean_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/validate-lean")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&bad_lean).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_lean_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(read_body_json(r_lean_bad).await["valid"], false);

        // 5. POST /api/report/verify -> bit-for-bit Python golden SHA-256!
        let (bs, loc, tiers) = golden_building_and_tiers(&state.settings);
        let verify_req = ReportVerifyRequest {
            estimate_id: "est-123".to_string(),
            building_summary: bs.clone(),
            location: loc.clone(),
            tiers: tiers.clone(),
            build_spec_applied: None,
            benchmark_comparison: None,
        };
        let r_ver = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&verify_req).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_ver.status(), StatusCode::OK);
        let ver_j = read_body_json(r_ver).await;
        assert_eq!(ver_j["verified"], true);
        assert_eq!(ver_j["all_tiers_verified"], true);
        assert_eq!(ver_j["tier_ordering_verified"], true);
        assert_eq!(
            ver_j["report_sha256"],
            "8d58aac7d4fcb6fc73bf34848b77064f9eb9ece7201bc594c0a0699e3b2a49f4"
        );

        let mut bad_tiers = tiers.clone();
        bad_tiers.medium.totals.grand_total_cents += 1;
        let bad_ver_req = ReportVerifyRequest {
            estimate_id: "est-123".to_string(),
            building_summary: bs.clone(),
            location: loc.clone(),
            tiers: bad_tiers.clone(),
            build_spec_applied: None,
            benchmark_comparison: None,
        };
        let r_ver_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&bad_ver_req).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_ver_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // 6. POST /api/report/excel (200 .xlsx & 422 tampered)
        let excel_req = ExcelReportRequest {
            estimate_id: "est-123".to_string(),
            active_tier: "medium".to_string(),
            building_summary: bs.clone(),
            location: loc.clone(),
            tiers: tiers.clone(),
            build_spec_applied: None,
            diagram: None,
            benchmark_comparison: None,
            rl_learning: None,
        };
        let r_xls = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/excel")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&excel_req).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_xls.status(), StatusCode::OK);
        assert_eq!(
            r_xls.headers().get("X-Lean4-Verified").and_then(|v| v.to_str().ok()),
            Some("true")
        );
        let sha_hdr = r_xls
            .headers()
            .get("X-Report-SHA256")
            .and_then(|v| v.to_str().ok())
            .unwrap();
        assert_eq!(
            sha_hdr,
            "8d58aac7d4fcb6fc73bf34848b77064f9eb9ece7201bc594c0a0699e3b2a49f4"
        );
        let xls_bytes = to_bytes(r_xls.into_body(), 16 * 1024 * 1024).await.unwrap();
        assert!(xls_bytes.starts_with(b"PK\x03\x04"), "xlsx must be ZIP/PK magic");

        let bad_excel_req = ExcelReportRequest {
            estimate_id: "est-123".to_string(),
            active_tier: "medium".to_string(),
            building_summary: bs.clone(),
            location: loc.clone(),
            tiers: bad_tiers,
            build_spec_applied: None,
            diagram: None,
            benchmark_comparison: None,
            rl_learning: None,
        };
        let r_xls_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/excel")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&bad_excel_req).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_xls_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let xls_bad_j = read_body_json(r_xls_bad).await;
        assert_eq!(xls_bad_j["error"], "LEAN4_REPORT_VERIFICATION_FAILED");
        assert_eq!(xls_bad_j["certificate"]["verified"], false);

        // 7. POST /api/estimate/recalculate -> persists to SQLite, then CRUD & RL feedback
        let first_mat_id = tiers.medium.materials[0].id.clone();
        let recalc_req = EstimateRecalculateRequest {
            estimate_id: "est-crud-001".to_string(),
            active_tier: TierKey::Medium,
            building_summary: bs,
            location: loc,
            tiers,
            build_spec_applied: None,
            overhead_bps: Some(1200),
            material_edits: vec![buildercost_core::schemas::MaterialEditOverride {
                id: first_mat_id.clone(),
                quantity: Some(500.0),
                adjusted_unit_cost_usd: Some(5.00),
                agreed: true,
            }],
            labor_edits: vec![],
            teach_rl: true,
        };
        let r_rec = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/recalculate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&recalc_req).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_rec.status(), StatusCode::OK);
        let rec_j = read_body_json(r_rec).await;
        assert_eq!(rec_j["overrides_applied"], 1);
        assert_eq!(rec_j["report_certificate"]["verified"], true);

        // CRUD: GET /api/estimates/bad! -> 400
        let r_bad_id = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates/bad!id")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_bad_id.status(), StatusCode::BAD_REQUEST);

        // GET /api/estimates/missing-999 -> 404
        let r_miss = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates/missing-999")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_miss.status(), StatusCode::NOT_FOUND);

        // GET /api/estimates/est-crud-001 -> 200
        let r_get = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates/est-crud-001")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_get.status(), StatusCode::OK);

        // PATCH /api/estimates/est-crud-001/agreements -> 200
        let r_patch = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PATCH)
                    .uri("/api/estimates/est-crud-001/agreements")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&json!({
                            "agreed_materials": [first_mat_id, first_mat_id],
                            "agreed_labor": []
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_patch.status(), StatusCode::OK);
        let patch_j = read_body_json(r_patch).await;
        assert_eq!(patch_j["saved"], true);
        assert_eq!(patch_j["agreed_materials_count"], 1);

        // POST /api/rl/feedback -> 200
        let r_fb = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/rl/feedback")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&json!({
                            "estimate_id": "est-crud-001",
                            "rating": 5,
                            "extraction_note": "Clean lumber takeoff",
                            "price_corrections": []
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_fb.status(), StatusCode::OK);
        assert_eq!(read_body_json(r_fb).await["extraction_lesson_stored"], true);

        // DELETE /api/estimates/est-crud-001 -> 200, then 404
        let r_del = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/estimates/est-crud-001")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del.status(), StatusCode::OK);
        assert_eq!(read_body_json(r_del).await["deleted"], true);

        let r_del2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/estimates/est-crud-001")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del2.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn estimate_post_multipart_with_mock_ollama_end_to_end() {
        let mock_app = Router::new()
            .route(
                "/api/tags",
                get(|| async {
                    Json(json!({
                        "models": [
                            {"name": "moondream:latest", "size": 1_000_000_000_u64},
                            {"name": "qwen2.5:7b", "size": 4_000_000_000_u64}
                        ]
                    }))
                }),
            )
            .route(
                "/api/show",
                post(|| async {
                    Json(json!({
                        "capabilities": ["completion", "vision"],
                        "details": {
                            "parameter_size": "7B",
                            "quantization_level": "Q4_K_M",
                            "family": "qwen2"
                        }
                    }))
                }),
            )
            .route(
                "/api/generate",
                post(|| async { Json(json!({"response": "ok"})) }),
            )
            .route(
                "/api/chat",
                post(|Json(body): Json<Value>| async move {
                    let has_images = body
                        .pointer("/messages/0/images")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| !a.is_empty());
                    if has_images {
                        Json(json!({
                            "message": {
                                "content": "Two-story residential floor plan, 40 x 35 ft, 2400 sq ft conditioned, 1400 sq ft footprint."
                            }
                        }))
                    } else {
                        Json(json!({
                            "message": {
                                "content": serde_json::json!({
                                    "building_summary": {
                                        "building_type": "Single-Family Residential",
                                        "stories": 2,
                                        "footprint_sqft": 1400.0,
                                        "conditioned_sqft": 2400.0,
                                        "dimensions_ft": "40 x 35",
                                        "rooms": ["Living Room", "Kitchen", "3 Bedrooms", "2 Baths"],
                                        "vision_notes": "Mock Ollama vision extraction"
                                    },
                                    "components": [
                                        {
                                            "name": "2x4 SPF Framing Lumber",
                                            "category": "framing",
                                            "specification": "Kiln-dried SPF",
                                            "quantity": 480.0,
                                            "unit": "stud"
                                        }
                                    ],
                                    "labor_hints": [
                                        {
                                            "trade": "Rough Carpentry & Framing",
                                            "hours": 320.0
                                        }
                                    ]
                                }).to_string()
                            }
                        }))
                    }
                }),
            );

        let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_port = mock_listener.local_addr().unwrap().port();
        let mock_task = tokio::spawn(async move {
            let _ = axum::serve(mock_listener, mock_app).await;
        });

        let tmp = std::env::temp_dir().join(format!("bc_srv_est_{}", generate_uuid_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let mut settings = test_settings(&tmp);
        settings.ollama_base_url = format!("http://127.0.0.1:{mock_port}");
        let frontend_dir = resolve_frontend_dir(&settings);
        let state = Arc::new(AppState::new(
            settings.clone(),
            frontend_dir,
            3000,
            8000,
            "http://127.0.0.1:8000".to_string(),
        ));
        let app = build_backend_router(state);

        let png_bytes = std::fs::read(
            settings
                .workspace_dir
                .join("tests")
                .join("fixtures")
                .join("sample_house_2story.png"),
        )
        .unwrap();

        let boundary = "----BuilderCostEstimateBoundary999";
        let mut body = Vec::new();
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"sample_house_2story.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        body.extend_from_slice(&png_bytes);
        body.extend_from_slice(b"\r\n");

        for (k, v) in [
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("overhead_bps", "1000"),
            ("allow_live_pricing", "false"),
            ("use_diagram_address", "true"),
            ("reconcile_full_takeoff", "true"),
            ("display_currency", "AUTO"),
            ("structure_type", "auto"),
            ("bls_api_key", "temp-in-memory-key-never-persisted"),
        ] {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
            );
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let j = read_body_json(resp).await;
        let est_id = j["estimate_id"].as_str().unwrap().to_string();
        assert!(!est_id.is_empty());
        assert_eq!(j["diagram"]["format"], "png");
        assert!(j["diagram"]["annotated_preview_data_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(!j["diagram"]["room_schedule"].as_array().unwrap().is_empty());
        assert_eq!(j["lean_validation"]["valid"], true);
        assert_eq!(j["report_certificate"]["verified"], true);
        assert_eq!(j["rl_step"]["episode_recorded"], true);
        assert!(j["benchmark_comparison"].is_object());
        assert!(
            j["tiers"]["low"]["totals"]["grand_total_cents"].as_i64().unwrap()
                <= j["tiers"]["medium"]["totals"]["grand_total_cents"].as_i64().unwrap()
        );
        assert!(
            j["tiers"]["medium"]["totals"]["grand_total_cents"].as_i64().unwrap()
                <= j["tiers"]["high"]["totals"]["grand_total_cents"].as_i64().unwrap()
        );

        let raw_txt = serde_json::to_string(&j).unwrap();
        assert!(!raw_txt.contains("temp-in-memory-key-never-persisted"));

        // Saved in SQLite
        let r_saved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/estimates/{est_id}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_saved.status(), StatusCode::OK);

        // Invalid build spec / out-of-range stories / negative or >5000 overhead_bps -> 422 VALIDATION_ERROR
        for bad_fields in [
            vec![("structure_type", "invalid_bamboo_frame")],
            vec![("override_stories", "25")],
            vec![("overhead_bps", "-50")],
            vec![("overhead_bps", "5001")],
        ] {
            let mut bad_body = Vec::new();
            bad_body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            bad_body.extend_from_slice(
                b"Content-Disposition: form-data; name=\"diagram\"; filename=\"sample_house_2story.png\"\r\nContent-Type: image/png\r\n\r\n",
            );
            bad_body.extend_from_slice(&png_bytes);
            bad_body.extend_from_slice(b"\r\n");
            for (k, v) in bad_fields {
                bad_body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
                bad_body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                        .as_bytes(),
                );
            }
            bad_body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            let r_bad = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri("/api/estimate")
                        .header(
                            header::CONTENT_TYPE,
                            format!("multipart/form-data; boundary={boundary}"),
                        )
                        .body(axum::body::Body::from(bad_body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r_bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let bad_j = read_body_json(r_bad).await;
            assert_eq!(bad_j["error"], "VALIDATION_ERROR");
        }

        mock_task.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn api_health_detects_broken_ollama_runner_on_cold_cache() {
        let broken_ollama = Router::new()
            .route(
                "/api/tags",
                get(|| async {
                    Json(json!({
                        "models": [
                            {"name": "moondream:latest", "size": 1_000_000_000_u64}
                        ]
                    }))
                }),
            )
            .route(
                "/api/chat",
                post(|| async {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({
                            "error": "error starting llama-server: llama-server binary not found"
                        })),
                    )
                }),
            )
            .route(
                "/api/generate",
                post(|| async {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({
                            "error": "error starting llama-server: llama-server binary not found"
                        })),
                    )
                }),
            );

        let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_port = mock_listener.local_addr().unwrap().port();
        let mock_task = tokio::spawn(async move {
            let _ = axum::serve(mock_listener, broken_ollama).await;
        });

        let tmp = std::env::temp_dir().join(format!("bc_srv_health_{}", generate_uuid_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let mut settings = test_settings(&tmp);
        settings.ollama_base_url = format!("http://127.0.0.1:{mock_port}");
        buildercost_core::ollama_provisioner::clear_ollama_runner_health_cache(Some(
            &settings.ollama_base_url,
        ));
        let frontend_dir = resolve_frontend_dir(&settings);
        let state = Arc::new(AppState::new(
            settings,
            frontend_dir,
            3000,
            8000,
            "http://127.0.0.1:8000".to_string(),
        ));
        let app = build_backend_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let j = read_body_json(resp).await;
        assert_eq!(j["ollama_reachable"], true);
        assert_eq!(
            j["ollama_runner_healthy"], false,
            "GET /api/health must never return false-green ollama_runner_healthy=true on cold cache"
        );
        let err = j["ollama_error"].as_str().unwrap_or("");
        assert!(
            err.contains("llama-server binary not found") && err.contains("OllamaSetup.exe"),
            "Expected actionable Ollama remediation in /api/health ollama_error, got: {err}"
        );

        mock_task.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn sqlite_revision_history_and_restore_endpoints_roundtrip() {
        let base_tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&base_tmp).unwrap();
        let tmp = base_tmp.join(format!("bc_srv_hist_{}", generate_uuid_v4()));
        std::fs::create_dir(&tmp).unwrap();
        let state = test_state(&tmp);
        let app = build_backend_router(state.clone());

        let (bs, loc, tiers) = golden_building_and_tiers(&state.settings);
        let est_id = "est-hist-e2e-1";
        let initial_doc = json!({
            "estimate_id": est_id,
            "building_summary": bs,
            "location": loc,
            "diagram": {"filename": "colonial_plan.pdf"},
            "tiers": tiers,
            "materials": tiers.medium.materials,
            "labor": tiers.medium.labor,
            "totals": tiers.medium.totals,
            "lean_validation": tiers.medium.lean_validation,
            "report_certificate": {"verified": true, "certificate_id": "L4-HIST-1", "report_sha256": "sha1"},
        });
        {
            let store = get_store(&state.settings).unwrap();
            assert!(store.save_estimate(&initial_doc, "medium", 0));
        }

        // Recalculate with a material edit -> creates Rev #2
        let mat_id = tiers.medium.materials[0].id.clone();
        let recalc_req = json!({
            "estimate_id": est_id,
            "active_tier": "medium",
            "building_summary": bs,
            "location": loc,
            "tiers": tiers,
            "material_edits": [{
                "id": mat_id,
                "quantity": 520.0,
                "adjusted_unit_cost_usd": 5.50,
                "agreed": true
            }],
            "labor_edits": [],
            "teach_rl": false
        });
        let r_recalc = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/recalculate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(recalc_req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_recalc.status(), StatusCode::OK);

        // GET /api/estimates/{id}/revisions -> 2 revisions newest-first
        let r_revs = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/estimates/{est_id}/revisions"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_revs.status(), StatusCode::OK);
        let revs_j = read_body_json(r_revs).await;
        assert_eq!(revs_j["count"], 2);
        assert_eq!(revs_j["revisions"][0]["revision_number"], 2);
        assert_eq!(revs_j["revisions"][0]["event_type"], "price_edit");
        assert_eq!(revs_j["revisions"][1]["revision_number"], 1);
        assert_eq!(revs_j["revisions"][1]["event_type"], "initial_estimate");

        // GET /api/estimates/{id}/revisions/1 -> snapshot
        let r_snap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/estimates/{est_id}/revisions/1"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_snap.status(), StatusCode::OK);
        let snap_j = read_body_json(r_snap).await;
        assert_eq!(snap_j["estimate_id"], est_id);

        // POST /api/estimates/{id}/revisions/1/restore -> creates Rev #3 non-destructively
        let r_restore = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/estimates/{est_id}/revisions/1/restore"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_restore.status(), StatusCode::OK);
        let rest_j = read_body_json(r_restore).await;
        assert_eq!(rest_j["restored"], true);
        assert_eq!(rest_j["restored_from_revision"], 1);
        assert_eq!(rest_j["new_revision_number"], 3);
        assert_eq!(rest_j["revisions"].as_array().unwrap().len(), 3);

        // GET /api/history & GET /api/persistence/status
        let r_hist = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/history?limit=20")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_hist.status(), StatusCode::OK);
        let hist_j = read_body_json(r_hist).await;
        assert_eq!(hist_j["count"], 3);
        assert_eq!(hist_j["revisions"][0]["revision_number"], 3);
        assert_eq!(hist_j["revisions"][0]["plan_filename"], "colonial_plan.pdf");

        let r_ps = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/persistence/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_ps.status(), StatusCode::OK);
        let ps_j = read_body_json(r_ps).await;
        assert_eq!(ps_j["saved_estimates_count"], 1);
        assert_eq!(ps_j["saved_revisions_count"], 3);

        // Invalid estimate ID -> 400, missing revision -> 404
        let r_bad_id = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates/bad;drop/revisions")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_bad_id.status(), StatusCode::BAD_REQUEST);

        let r_missing = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/estimates/{est_id}/revisions/99"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_missing.status(), StatusCode::NOT_FOUND);

        // Save a second estimate, test single DELETE /api/estimates/{id} with revision counts, then DELETE /api/estimates bulk clear
        let est_id_2 = "est-hist-e2e-2";
        let second_doc = json!({
            "estimate_id": est_id_2,
            "building_summary": bs,
            "location": loc,
            "diagram": {"filename": "ranch_plan.png"},
            "tiers": tiers,
            "materials": tiers.medium.materials,
            "labor": tiers.medium.labor,
            "totals": tiers.medium.totals,
            "lean_validation": tiers.medium.lean_validation,
            "report_certificate": {"verified": true, "certificate_id": "L4-HIST-2", "report_sha256": "sha2"},
        });
        {
            let store = get_store(&state.settings).unwrap();
            assert!(store.save_estimate(&second_doc, "medium", 0));
        }

        let r_del_one = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/api/estimates/{est_id}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del_one.status(), StatusCode::OK);
        let del_one_j = read_body_json(r_del_one).await;
        assert_eq!(del_one_j["deleted"], true);
        assert_eq!(del_one_j["estimate_id"], est_id);
        assert_eq!(del_one_j["deleted_revisions_count"], 3);
        assert_eq!(del_one_j["remaining_estimates_count"], 1);
        assert_eq!(del_one_j["remaining_revisions_count"], 1);

        // Deleting an already-deleted estimate returns 404
        let r_del_again = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/api/estimates/{est_id}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del_again.status(), StatusCode::NOT_FOUND);

        // Bulk DELETE /api/estimates clears remaining saved estimates & revisions
        let r_del_all = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/estimates")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del_all.status(), StatusCode::OK);
        let del_all_j = read_body_json(r_del_all).await;
        assert_eq!(del_all_j["deleted"], true);
        assert_eq!(del_all_j["deleted_estimates_count"], 1);
        assert_eq!(del_all_j["deleted_revisions_count"], 1);
        assert_eq!(del_all_j["remaining_estimates_count"], 0);

        let r_empty_list = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/estimates")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_empty_list.status(), StatusCode::OK);
        assert_eq!(read_body_json(r_empty_list).await["count"], 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn renovation_scope_plan_inspect_and_full_chat_endpoints_verify_in_lean4() {
        let base_tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&base_tmp).unwrap();
        let tmp = base_tmp.join(format!("bc_srv_reno_chat_{}", generate_uuid_v4()));
        std::fs::create_dir(&tmp).unwrap();
        let state = test_state(&tmp);
        let app = build_backend_router(state.clone());

        // 1. POST /api/diagram/inspect with both Plan image AND Scope of Work text -> detects renovation & deliverables
        let png_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join("sample_house_2story.png");
        let png_bytes = std::fs::read(&png_path).unwrap();
        let boundary = "----BuilderCostScopeTestBoundary";
        let mut inspect_body = Vec::new();
        inspect_body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        inspect_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"sample_house_2story.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        inspect_body.extend_from_slice(&png_bytes);
        inspect_body.extend_from_slice(b"\r\n");
        inspect_body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        inspect_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"scope_of_work\"\r\n\r\nInterior renovation of existing house. Existing foundation, framing, and exterior siding to remain. Replace roof and windows. Add 260 sqft composite deck.\r\n",
        );
        inspect_body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

        let r_insp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/diagram/inspect")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={boundary}"),
                    )
                    .body(axum::body::Body::from(inspect_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_insp.status(), StatusCode::OK);
        let insp_j = read_body_json(r_insp).await;
        assert_eq!(insp_j["scope_analysis"]["detected_project_scope"], "renovation");
        let det_exist = insp_j["scope_analysis"]["detected_existing_structures"]
            .as_array()
            .unwrap();
        assert!(det_exist.iter().any(|v| v == "foundation"));
        assert!(det_exist.iter().any(|v| v == "structural_frame"));
        let det_repl = insp_j["scope_analysis"]["explicit_replace_structures"]
            .as_array()
            .unwrap();
        assert!(det_repl.iter().any(|v| v == "roof_structure"));
        assert!(det_repl.iter().any(|v| v == "windows_doors"));

        // 2. Seed a saved estimate and test POST /api/estimate/scope -> Renovation Mode (Lean 4 verified)
        let (bs, loc, tiers) = golden_building_and_tiers(&state.settings);
        let est_id = "est-reno-chat-1";
        let initial_doc = json!({
            "estimate_id": est_id,
            "building_summary": bs,
            "location": loc,
            "diagram": {"filename": "remodel_house.pdf", "scope_analysis": insp_j["scope_analysis"]},
            "tiers": tiers,
            "materials": tiers.medium.materials,
            "labor": tiers.medium.labor,
            "totals": tiers.medium.totals,
            "lean_validation": tiers.medium.lean_validation,
            "report_certificate": {"verified": true, "certificate_id": "L4-RC-1", "report_sha256": "sharc1"},
        });
        {
            let store = get_store(&state.settings).unwrap();
            assert!(store.save_estimate(&initial_doc, "medium", 0));
        }

        let scope_req = json!({
            "estimate_id": est_id,
            "project_scope": "renovation",
            "existing_structures": ["foundation", "structural_frame", "roof_structure", "exterior_shell", "site_utilities"],
            "active_tier": "medium",
            "building_summary": bs,
            "location": loc,
            "tiers": tiers
        });
        let r_scope = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/scope")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(scope_req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_scope.status(), StatusCode::OK);
        let scope_j = read_body_json(r_scope).await;
        assert_eq!(scope_j["project_scope"], "renovation");
        assert_eq!(scope_j["report_certificate"]["verified"], true);
        assert_eq!(scope_j["report_certificate"]["all_tiers_verified"], true);
        assert_eq!(scope_j["report_certificate"]["tier_ordering_verified"], true);
        assert_eq!(scope_j["report_certificate"]["cross_tier_consistency_verified"], true);
        assert_eq!(scope_j["report_certificate"]["renovation_scope_verified"], true);
        assert_eq!(scope_j["report_certificate"]["fx_conversion_verified"], true);
        assert_eq!(scope_j["report_certificate"]["phase_conservation_verified"], true);
        assert_eq!(
            scope_j["report_certificate"]["theorem_ref"],
            "BuilderCost.validateBundle_sound"
        );
        assert_eq!(scope_j["revision_number"], 2);
        assert_eq!(scope_j["previous_revision_number"], 1);

        // 2b. POST /api/report/verify verifies full renovation bundle (200 OK),
        // and rejects both renovation foundation leakage & 1-cent 5-phase drift with 422!
        let full_verify_req = json!({
            "estimate_id": est_id,
            "building_summary": scope_j["building_summary"],
            "location": scope_j["location"],
            "tiers": scope_j["tiers"],
            "build_spec_applied": scope_j["build_spec_applied"],
            "benchmark_comparison": scope_j["benchmark_comparison"]
        });
        let r_full_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(full_verify_req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_full_ok.status(), StatusCode::OK);
        let full_ok_j = read_body_json(r_full_ok).await;
        assert_eq!(full_ok_j["verified"], true);
        assert_eq!(full_ok_j["renovation_scope_verified"], true);
        assert_eq!(full_ok_j["phase_conservation_verified"], true);
        assert!(full_ok_j["checked_invariants"].as_array().unwrap().len() >= 14);

        // Tamper 5-phase benchmark by +1 cent -> Lean 4 bundle theorem rejects with 422
        let mut drifted_verify = full_verify_req.clone();
        let orig_med_c = drifted_verify["benchmark_comparison"]["five_phase_breakdown"][0]["medium_cents"]
            .as_i64()
            .unwrap();
        drifted_verify["benchmark_comparison"]["five_phase_breakdown"][0]["medium_cents"] =
            json!(orig_med_c + 1);
        let r_drift = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(drifted_verify.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_drift.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let drift_j = read_body_json(r_drift).await;
        assert_eq!(drift_j["verified"], false);
        assert_eq!(drift_j["phase_conservation_verified"], false);

        // Tamper renovation scope: inject a foundation category line across all 3 tiers
        // while claiming foundation is existing -> Lean 4 renovation_no_foundation_leakage rejects (422)
        let mut leaked_tiers = tiers.clone();
        leaked_tiers.low.materials[0].category = "foundation".to_string();
        leaked_tiers.medium.materials[0].category = "foundation".to_string();
        leaked_tiers.high.materials[0].category = "foundation".to_string();
        let leaked_verify = json!({
            "estimate_id": est_id,
            "building_summary": bs,
            "location": loc,
            "tiers": leaked_tiers,
            "build_spec_applied": {
                "project_scope": "renovation",
                "existing_structures": ["foundation"]
            }
        });
        let r_leak = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(leaked_verify.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_leak.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let leak_j = read_body_json(r_leak).await;
        assert_eq!(leak_j["verified"], false);
        assert_eq!(leak_j["renovation_scope_verified"], false);

        // Tampered SQLite revision -> restore endpoint fails closed in Lean 4 (422)
        let tampered_id = "est-tampered-rev-1";
        let mut tampered_tiers = tiers.clone();
        tampered_tiers.medium.totals.grand_total_cents += 1;
        let tampered_doc = json!({
            "estimate_id": tampered_id,
            "building_summary": bs,
            "location": loc,
            "diagram": {"filename": "tampered.pdf"},
            "tiers": tampered_tiers,
            "materials": tampered_tiers.medium.materials,
            "labor": tampered_tiers.medium.labor,
            "totals": tampered_tiers.medium.totals,
            "lean_validation": tampered_tiers.medium.lean_validation,
            "report_certificate": {"verified": true, "certificate_id": "L4-TAMPER", "report_sha256": "deadbeef"},
        });
        {
            let store = get_store(&state.settings).unwrap();
            assert!(store.save_estimate(&tampered_doc, "medium", 0));
        }
        let r_bad_restore = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(format!("/api/estimates/{tampered_id}/revisions/1/restore"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_bad_restore.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bad_restore_j = read_body_json(r_bad_restore).await;
        assert_eq!(bad_restore_j["error"], "LEAN_VALIDATION_FAILED");

        // 3. POST /api/estimate/chat -> add new item + direct total update + overhead edit (Lean 4 verified + SQLite persisted)
        let chat_req = json!({
            "estimate_id": est_id,
            "message": "Add a new bathroom, add 15 recessed lights at $120, and set overhead to 12%",
            "active_tier": "medium",
            "building_summary": scope_j["building_summary"],
            "location": scope_j["location"],
            "tiers": scope_j["tiers"],
            "build_spec_applied": scope_j["build_spec_applied"],
            "scope_of_work": "Interior kitchen and bath renovation",
            "plan_notes": "Existing foundation and structural frame to remain",
            "scope_analysis": insp_j["scope_analysis"],
            "ai_provider": "ollama"
        });
        let r_chat = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(chat_req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_chat.status(), StatusCode::OK);
        let chat_j = read_body_json(r_chat).await;
        assert_eq!(chat_j["updated"], true);
        assert_eq!(chat_j["report_certificate"]["verified"], true);
        assert_eq!(chat_j["totals"]["overhead_bps"], 1200);
        assert_eq!(chat_j["revision_number"], 3);
        assert_eq!(chat_j["previous_revision_number"], 2);
        assert!(chat_j["materials"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"].as_str().unwrap_or("").contains("Recessed Lights")));
        assert!(chat_j["materials"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"].as_str().unwrap_or("").contains("Bathroom")));

        // 4. GET & DELETE /api/estimates/{id}/chat
        let r_get_chat = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/estimates/{est_id}/chat"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_get_chat.status(), StatusCode::OK);
        let get_chat_j = read_body_json(r_get_chat).await;
        assert_eq!(get_chat_j["count"], 2);

        let r_del_chat = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/api/estimates/{est_id}/chat"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_del_chat.status(), StatusCode::OK);
        assert_eq!(read_body_json(r_del_chat).await["cleared_count"], 2);

        // 5. POST /api/estimate/chat/import-plan — import a renovation plan directly in chat:
        //    (a) Without an open estimate -> inspects plan & detects Renovation
        let chat_imp_boundary = "----ChatPlanImportBoundary";
        let mut imp_inspect_body = Vec::new();
        imp_inspect_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
        imp_inspect_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"kitchen_renovation_existing_shell.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        imp_inspect_body.extend_from_slice(&png_bytes);
        imp_inspect_body.extend_from_slice(b"\r\n");
        imp_inspect_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
        imp_inspect_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"run_vision\"\r\n\r\nfalse\r\n",
        );
        imp_inspect_body.extend_from_slice(format!("--{chat_imp_boundary}--\r\n").as_bytes());

        let r_imp_only = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat/import-plan")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={chat_imp_boundary}"),
                    )
                    .body(axum::body::Body::from(imp_inspect_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_imp_only.status(), StatusCode::OK);
        let imp_only_j = read_body_json(r_imp_only).await;
        assert_eq!(imp_only_j["updated"], false);
        assert_eq!(imp_only_j["detected_project_scope"], "renovation");
        assert!(imp_only_j["reply"].as_str().unwrap().contains("RENOVATION"));
        assert_eq!(
            imp_only_j["imported_plan"]["filename"],
            "kitchen_renovation_existing_shell.png"
        );

        //    (b) With an open new-build estimate -> detects Renovation from plan, applies Renovation Mode,
        //        verifies full bundle in Lean 4 (BuilderCost.validateBundle_sound), and saves SQLite revision!
        let est_id_imp = "est-chat-plan-import-1";
        let seed_new_doc = json!({
            "estimate_id": est_id_imp,
            "building_summary": bs,
            "location": loc,
            "diagram": {"filename": "initial_new_house.png"},
            "tiers": tiers,
            "materials": tiers.medium.materials,
            "labor": tiers.medium.labor,
            "totals": tiers.medium.totals,
            "lean_validation": tiers.medium.lean_validation,
            "report_certificate": {"verified": true, "certificate_id": "L4-IMP-0", "report_sha256": "shaimp0"},
        });
        {
            let store = get_store(&state.settings).unwrap();
            assert!(store.save_estimate(&seed_new_doc, "medium", 0));
        }
        let snap_json = json!({
            "building_summary": bs,
            "location": loc,
            "tiers": tiers,
            "build_spec_applied": {"project_scope": "new_build", "existing_structures": []}
        })
        .to_string();
        let mut imp_apply_body = Vec::new();
        imp_apply_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
        imp_apply_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"existing_house_remodel_plan.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        imp_apply_body.extend_from_slice(&png_bytes);
        imp_apply_body.extend_from_slice(b"\r\n");
        for (k, v) in [
            ("estimate_id", est_id_imp),
            ("active_tier", "medium"),
            ("run_vision", "false"),
            ("message", "Import this renovation plan and set overhead to 18%"),
            ("current_estimate_json", snap_json.as_str()),
        ] {
            imp_apply_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
            imp_apply_body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
            );
        }
        imp_apply_body.extend_from_slice(format!("--{chat_imp_boundary}--\r\n").as_bytes());

        let r_imp_apply = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat/import-plan")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={chat_imp_boundary}"),
                    )
                    .body(axum::body::Body::from(imp_apply_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_imp_apply.status(), StatusCode::OK);
        let imp_apply_j = read_body_json(r_imp_apply).await;
        assert_eq!(imp_apply_j["updated"], true);
        assert_eq!(imp_apply_j["detected_project_scope"], "renovation");
        assert_eq!(imp_apply_j["build_spec_applied"]["project_scope"], "renovation");
        assert_eq!(imp_apply_j["report_certificate"]["verified"], true);
        assert_eq!(
            imp_apply_j["report_certificate"]["renovation_scope_verified"],
            true
        );
        assert_eq!(
            imp_apply_j["report_certificate"]["phase_conservation_verified"],
            true
        );
        assert_eq!(
            imp_apply_j["report_certificate"]["theorem_ref"],
            "BuilderCost.validateBundle_sound"
        );
        assert_eq!(imp_apply_j["revision_number"], 2);
        assert!(imp_apply_j["chat_history"].as_array().unwrap().len() >= 2);

        //    (c) Corrupt spoofed file uploaded into chat -> 400 INVALID_DIAGRAM_FILE
        let mut bad_imp_body = Vec::new();
        bad_imp_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
        bad_imp_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"spoof.png\"\r\nContent-Type: image/png\r\n\r\nnot-a-png\r\n",
        );
        bad_imp_body.extend_from_slice(format!("--{chat_imp_boundary}--\r\n").as_bytes());
        let r_imp_bad = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat/import-plan")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={chat_imp_boundary}"),
                    )
                    .body(axum::body::Body::from(bad_imp_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_imp_bad.status(), StatusCode::BAD_REQUEST);
        assert_eq!(read_body_json(r_imp_bad).await["error"], "INVALID_DIAGRAM_FILE");

        //    (d) Read-only question "tell me if this is renovation" on a plain new-build PNG
        //        MUST NOT contaminate plan scope detection into a false-positive renovation!
        let mut question_imp_body = Vec::new();
        question_imp_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
        question_imp_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"diagram\"; filename=\"plain_residence_plan.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        question_imp_body.extend_from_slice(&png_bytes);
        question_imp_body.extend_from_slice(b"\r\n");
        for (k, v) in [
            ("run_vision", "false"),
            ("message", "tell me if this is renovation"),
        ] {
            question_imp_body.extend_from_slice(format!("--{chat_imp_boundary}\r\n").as_bytes());
            question_imp_body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
            );
        }
        question_imp_body.extend_from_slice(format!("--{chat_imp_boundary}--\r\n").as_bytes());
        let r_imp_q = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat/import-plan")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={chat_imp_boundary}"),
                    )
                    .body(axum::body::Body::from(question_imp_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_imp_q.status(), StatusCode::OK);
        let imp_q_j = read_body_json(r_imp_q).await;
        assert_eq!(imp_q_j["updated"], false);
        assert_eq!(
            imp_q_j["detected_project_scope"], "new_build",
            "question phrasing must never produce false-positive renovation: {imp_q_j}"
        );

        //    (e) Round-trip POST /api/estimate/scope: renovation (18%) -> new_build restores 15% overhead & passes Lean 4
        let back_to_new_req = json!({
            "estimate_id": est_id,
            "project_scope": "new_build",
            "existing_structures": [],
            "active_tier": "medium",
            "building_summary": scope_j["building_summary"],
            "location": scope_j["location"],
            "tiers": scope_j["tiers"],
            "build_spec_applied": scope_j["build_spec_applied"]
        });
        let r_back_new = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/scope")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(back_to_new_req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_back_new.status(), StatusCode::OK);
        let back_new_j = read_body_json(r_back_new).await;
        assert_eq!(back_new_j["project_scope"], "new_build");
        assert_eq!(back_new_j["totals"]["overhead_bps"], 1500);
        assert_eq!(back_new_j["report_certificate"]["verified"], true);

        //    (f) Expanded Lean 4 scope verification rejects sitework & structural masonry_concrete leakage (422)
        let mut sitework_leaked = tiers.clone();
        sitework_leaked.low.materials[0].category = "sitework".to_string();
        sitework_leaked.medium.materials[0].category = "sitework".to_string();
        sitework_leaked.high.materials[0].category = "sitework".to_string();
        let r_site_leak = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        json!({
                            "estimate_id": est_id,
                            "building_summary": bs,
                            "location": loc,
                            "tiers": sitework_leaked,
                            "build_spec_applied": {
                                "project_scope": "renovation",
                                "existing_structures": ["site_utilities"]
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_site_leak.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            read_body_json(r_site_leak).await["renovation_scope_verified"],
            false
        );

        let mut masonry_leaked = tiers.clone();
        masonry_leaked.low.materials[0].category = "masonry_concrete".to_string();
        masonry_leaked.medium.materials[0].category = "masonry_concrete".to_string();
        masonry_leaked.high.materials[0].category = "masonry_concrete".to_string();
        let r_mas_leak = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/report/verify")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        json!({
                            "estimate_id": est_id,
                            "building_summary": bs,
                            "location": loc,
                            "tiers": masonry_leaked,
                            "build_spec_applied": {
                                "project_scope": "renovation",
                                "existing_structures": ["foundation", "structural_frame"]
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_mas_leak.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            read_body_json(r_mas_leak).await["renovation_scope_verified"],
            false
        );

        //    (g) Separate Project Plan import (plan_file ONLY, no diagram) on /api/diagram/inspect
        //        and /api/estimate/chat/import-plan -> detects Renovation, address & deliverables,
        //        and applies cleanly to an open estimate with Lean 4 PASS.
        let plan_doc = b"PROJECT PLAN - INTERIOR RENOVATION\nProperty: 9114 Sheridan St, Lanham, MD 20706\nExisting foundation, structural frame, roof, and exterior brick veneer to remain.\nScope: Kitchen remodel with quartz countertops, bathroom remodel, replace all windows.\n";
        let plan_only_boundary = "----PlanOnlyInspectBoundary";
        let mut plan_only_body = Vec::new();
        plan_only_body.extend_from_slice(format!("--{plan_only_boundary}\r\n").as_bytes());
        plan_only_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"plan_file\"; filename=\"sheridan_renovation_plan.txt\"\r\nContent-Type: text/plain\r\n\r\n",
        );
        plan_only_body.extend_from_slice(plan_doc);
        plan_only_body.extend_from_slice(format!("\r\n--{plan_only_boundary}--\r\n").as_bytes());

        let r_plan_insp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/diagram/inspect")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={plan_only_boundary}"),
                    )
                    .body(axum::body::Body::from(plan_only_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_plan_insp.status(), StatusCode::OK);
        let plan_insp_j = read_body_json(r_plan_insp).await;
        assert_eq!(plan_insp_j["filename"], "sheridan_renovation_plan.txt");
        assert_eq!(plan_insp_j["scope_analysis"]["detected_project_scope"], "renovation");
        assert!(plan_insp_j["detected_address"]
            .as_str()
            .unwrap_or("")
            .contains("9114 Sheridan St"));

        //    (h) Separate Project Plan import directly in chat (plan_file ONLY, no diagram) ->
        //        inspects plan & applies Renovation scope to open estimate with Lean 4 PASS.
        let chat_plan_boundary = "----ChatStandalonePlanBoundary";
        let mut chat_plan_body = Vec::new();
        chat_plan_body.extend_from_slice(format!("--{chat_plan_boundary}\r\n").as_bytes());
        chat_plan_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"plan_file\"; filename=\"sheridan_renovation_plan.txt\"\r\nContent-Type: text/plain\r\n\r\n",
        );
        chat_plan_body.extend_from_slice(plan_doc);
        chat_plan_body.extend_from_slice(format!("\r\n--{chat_plan_boundary}\r\n").as_bytes());
        chat_plan_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"import_kind\"\r\n\r\nplan",
        );
        chat_plan_body.extend_from_slice(format!("\r\n--{chat_plan_boundary}\r\n").as_bytes());
        chat_plan_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"apply_to_estimate\"\r\n\r\ntrue",
        );
        chat_plan_body.extend_from_slice(format!("\r\n--{chat_plan_boundary}\r\n").as_bytes());
        chat_plan_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"estimate_id\"\r\n\r\n",
        );
        chat_plan_body.extend_from_slice(est_id.as_bytes());
        chat_plan_body.extend_from_slice(format!("\r\n--{chat_plan_boundary}\r\n").as_bytes());
        chat_plan_body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"current_estimate_json\"\r\n\r\n",
        );
        let snap_for_plan = json!({
            "building_summary": bs,
            "location": loc,
            "tiers": tiers,
            "build_spec_applied": { "project_scope": "new_build", "existing_structures": [] },
            "room_schedule": []
        });
        chat_plan_body.extend_from_slice(snap_for_plan.to_string().as_bytes());
        chat_plan_body.extend_from_slice(format!("\r\n--{chat_plan_boundary}--\r\n").as_bytes());

        let r_chat_plan = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate/chat/import-plan")
                    .header(
                        header::CONTENT_TYPE,
                        format!("multipart/form-data; boundary={chat_plan_boundary}"),
                    )
                    .body(axum::body::Body::from(chat_plan_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_chat_plan.status(), StatusCode::OK);
        let chat_plan_j = read_body_json(r_chat_plan).await;
        assert_eq!(chat_plan_j["import_kind"], "plan");
        assert_eq!(chat_plan_j["detected_project_scope"], "renovation");
        assert_eq!(chat_plan_j["updated"], true);
        assert_eq!(chat_plan_j["report_certificate"]["verified"], true);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
