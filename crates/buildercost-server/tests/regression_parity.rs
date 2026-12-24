//! Pure-Rust black-box acceptance & regression integration tests porting all
//! edge-case assertions from the legacy Python test suites (`tests/test_*.py`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use buildercost_core::benchmarks::{
    compute_year_escalation_factor, list_global_benchmarks, lookup_location_benchmark,
};
use buildercost_core::config::{Settings, BLANK_SECRET_SETTING_FIELDS};
use buildercost_core::diagram_loader::{
    extract_residential_address_from_text, load_diagram_bytes,
};
use buildercost_core::estimator::{
    build_estimate_calculation, round_bps, round_milli, tier_metadata, PricedLabor, PricedMaterial,
};
use buildercost_core::lean_bridge::validate_with_lean;
use buildercost_core::ollama_provisioner::{
    clear_ollama_runner_health_cache, extract_ollama_error_detail,
    format_ollama_runner_remediation, is_deterministic_runner_failure,
};
use buildercost_core::persistence::{compact_estimate_payload_for_db, get_store, is_valid_estimate_id};
use buildercost_core::pricing_engine::{
    compute_tier_cents_from_quotes, extract_retailer_quotes_from_snippets,
};
use buildercost_core::process::command as hidden_command;
use buildercost_core::schemas::{
    BuildingSummary, EstimateTiers, ExcelReportRequest, LeanComponentInput, LeanEstimateInput,
    LeanLaborInput, LocationResponse, PricingSource, TierEstimate, TierKey, ValidationResult,
};
use buildercost_server::{build_backend_router, resolve_frontend_dir, AppState};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bc_reg_{prefix}_{}_{}",
        std::process::id(),
        id
    ));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn clean_settings(tmp_dir: &Path, ollama_url: &str) -> Settings {
    let defaults = Settings::default();
    let lean_validator_exe = std::env::var("LEAN_VALIDATOR_EXE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| defaults.lean_validator_exe.clone());
    Settings {
        ollama_base_url: ollama_url.to_string(),
        data_dir_override: tmp_dir.to_string_lossy().to_string(),
        app_db_path: tmp_dir.join("buildercost.db").to_string_lossy().to_string(),
        rl_db_path: tmp_dir.join("rl_memory.db").to_string_lossy().to_string(),
        lean_validator_exe,
        ..defaults
    }
}

fn make_app(tmp_dir: &Path, ollama_url: &str) -> (Router, Settings) {
    let settings = clean_settings(tmp_dir, ollama_url);
    let frontend_dir = resolve_frontend_dir(&settings);
    let state = Arc::new(AppState::new(
        settings.clone(),
        frontend_dir,
        3000,
        8000,
        "http://127.0.0.1:8000".to_string(),
    ));
    (build_backend_router(state), settings)
}

async fn read_json(resp: axum::response::Response) -> Value {
    let bytes = to_bytes(resp.into_body(), 32 * 1024 * 1024)
        .await
        .expect("read body bytes");
    serde_json::from_slice(&bytes).expect("parse json response")
}

fn build_multipart_fields(
    boundary: &str,
    file: Option<(&str, &str, &[u8])>,
    fields: &[(&str, &str)],
) -> Vec<u8> {
    let mut body = Vec::new();
    if let Some((filename, mime, bytes)) = file {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"diagram\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    for (k, v) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut s1 = 1_u32;
    let mut s2 = 0_u32;
    for &b in data {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn png_chunk(tag: &[u8; 4], payload: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(payload);
    let mut crc_in = Vec::with_capacity(4 + payload.len());
    crc_in.extend_from_slice(tag);
    crc_in.extend_from_slice(payload);
    out.extend_from_slice(&crc32_ieee(&crc_in).to_be_bytes());
}

fn make_uncompressed_png(width: u32, height: u32, bg: [u8; 3]) -> Vec<u8> {
    let mut raw_scanlines = Vec::new();
    for y in 0..height {
        raw_scanlines.push(0_u8); // filter=0
        for x in 0..width {
            let is_border = (x >= 10 && x + 10 < width && (y == 10 || y + 10 == height))
                || (y >= 10 && y + 10 < height && (x == 10 || x + 10 == width));
            let px = if is_border { [165, 168, 170] } else { bg };
            raw_scanlines.extend_from_slice(&px);
        }
    }
    assert!(raw_scanlines.len() <= u16::MAX as usize);
    let len = raw_scanlines.len() as u16;
    let nlen = !len;
    let mut zlib = Vec::new();
    zlib.extend_from_slice(&[0x78, 0x01, 0x01]); // stored final DEFLATE block
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&nlen.to_le_bytes());
    zlib.extend_from_slice(&raw_scanlines);
    zlib.extend_from_slice(&adler32(&raw_scanlines).to_be_bytes());

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);

    let mut out = Vec::from(b"\x89PNG\r\n\x1a\n".as_slice());
    png_chunk(b"IHDR", &ihdr, &mut out);
    png_chunk(b"IDAT", &zlib, &mut out);
    png_chunk(b"IEND", &[], &mut out);
    out
}

fn make_png_bomb_header(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);

    let raw = [0_u8, 0, 0, 0];
    let len = raw.len() as u16;
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = Vec::from(b"\x89PNG\r\n\x1a\n".as_slice());
    png_chunk(b"IHDR", &ihdr, &mut out);
    png_chunk(b"IDAT", &zlib, &mut out);
    png_chunk(b"IEND", &[], &mut out);
    out
}

fn sample_png_bytes(settings: &Settings) -> Vec<u8> {
    std::fs::read(
        settings
            .workspace_dir
            .join("tests")
            .join("fixtures")
            .join("sample_house_2story.png"),
    )
    .expect("read sample_house_2story.png")
}

fn default_extraction_value(detected_address: Option<&str>) -> Value {
    json!({
        "building_summary": {
            "building_type": "Single-Family Residential",
            "stories": 2,
            "footprint_sqft": 1400.0,
            "conditioned_sqft": 2400.0,
            "dimensions_ft": "40 x 35",
            "rooms": ["Kitchen & Nook", "Living / Great Room", "3 Bedrooms", "2.5 Baths", "2-Car Garage"],
            "vision_notes": "2-story 40x35 residential plan.",
            "detected_address": detected_address
        },
        "components": [
            {"name": "Ready-Mix Concrete Slab 4000 PSI", "category": "foundation", "specification": "4-inch slab", "quantity": 35.0, "unit": "cu_yd"},
            {"name": "2x4 SPF Framing Lumber", "category": "framing", "specification": "8ft studs", "quantity": 480.0, "unit": "stud"},
            {"name": "Architectural Asphalt Shingles", "category": "roofing", "specification": "30-yr shingle", "quantity": 18.0, "unit": "square"},
            {"name": "Fiber Cement Lap Siding", "category": "exterior", "specification": "8.25 in lap", "quantity": 2400.0, "unit": "sq_ft"},
            {"name": "Double-Pane Low-E Vinyl Windows", "category": "windows_doors", "specification": "Insulated", "quantity": 14.0, "unit": "window"}
        ],
        "labor_hints": [
            {"trade": "Concrete & Foundation", "hours": 96.0},
            {"trade": "Rough Carpentry & Framing", "hours": 320.0}
        ]
    })
}

#[derive(Default)]
struct MockAiState {
    models: Vec<Value>,
    pulled: Vec<String>,
    requests: Vec<(String, String, String, Value)>, // (method, path, query, headers_json)
    force_ollama_runner_500: Option<String>,
    force_paid_auth_error: bool,
    stage2_responses: Vec<String>,
    extraction_payload: Value,
}

fn standard_mock_models() -> Vec<Value> {
    vec![
        json!({
            "name": "moondream:latest",
            "model": "moondream:latest",
            "size": 1_738_000_000_u64,
            "details": {"parameter_size": "1B", "quantization_level": "Q4_0", "family": "moondream"},
            "capabilities": ["completion", "vision"]
        }),
        json!({
            "name": "huihui_ai/foundation-sec-abliterated:8b",
            "model": "huihui_ai/foundation-sec-abliterated:8b",
            "size": 4_920_000_000_u64,
            "details": {"parameter_size": "8.0B", "quantization_level": "Q4_K_M", "family": "llama"},
            "capabilities": ["completion"]
        }),
        json!({
            "name": "hf.co/OBLITERATUS/Gemma-4-12B-OBLITERATED:Q4_K_M",
            "model": "hf.co/OBLITERATUS/Gemma-4-12B-OBLITERATED:Q4_K_M",
            "size": 7_950_000_000_u64,
            "details": {"parameter_size": "11.9B", "quantization_level": "Q4_K_M", "family": "gemma"},
            "capabilities": ["tools", "completion"]
        }),
        json!({
            "name": "huihui_ai/glm-4.7-flash-abliterated:latest",
            "model": "huihui_ai/glm-4.7-flash-abliterated:latest",
            "size": 19_200_000_000_u64,
            "details": {"parameter_size": "29.9B", "quantization_level": "Q4_K_M", "family": "glm"},
            "capabilities": ["completion", "tools", "thinking"]
        }),
    ]
}

async fn spawn_mock_ai(
    models: Vec<Value>,
    extraction_payload: Value,
) -> (String, Arc<Mutex<MockAiState>>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(Mutex::new(MockAiState {
        models,
        extraction_payload,
        ..Default::default()
    }));

    let st_tags = state.clone();
    let st_show = state.clone();
    let st_pull = state.clone();
    let st_chat = state.clone();
    let st_gen = state.clone();
    let st_fb = state.clone();

    let app = Router::new()
        .route(
            "/api/tags",
            get(move || {
                let s = st_tags.clone();
                async move {
                    let g = s.lock().unwrap();
                    Json(json!({"models": g.models}))
                }
            }),
        )
        .route(
            "/api/version",
            get(|| async { Json(json!({"version": "0.6.0-mock"})) }),
        )
        .route(
            "/api/show",
            post(move |Json(body): Json<Value>| {
                let s = st_show.clone();
                async move {
                    let name = body
                        .get("model")
                        .or_else(|| body.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let g = s.lock().unwrap();
                    for m in &g.models {
                        if m.get("name").and_then(Value::as_str) == Some(name.as_str()) {
                            return (
                                StatusCode::OK,
                                Json(json!({
                                    "details": m.get("details").cloned().unwrap_or(json!({})),
                                    "capabilities": m.get("capabilities").cloned().unwrap_or(json!(["completion"])),
                                    "model_info": {"general.parameter_count": m.get("size").cloned().unwrap_or(json!(1_000_000_000_u64))}
                                })),
                            );
                        }
                    }
                    (StatusCode::NOT_FOUND, Json(json!({"error": "model not found"})))
                }
            }),
        )
        .route(
            "/api/pull",
            post(move |Json(body): Json<Value>| {
                let s = st_pull.clone();
                async move {
                    let name = body
                        .get("model")
                        .or_else(|| body.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("moondream:latest")
                        .to_string();
                    let mut g = s.lock().unwrap();
                    g.pulled.push(name.clone());
                    let exists = g
                        .models
                        .iter()
                        .any(|m| m.get("name").and_then(Value::as_str) == Some(name.as_str()));
                    if !exists {
                        let is_vision = name.to_lowercase().contains("moondream")
                            || name.to_lowercase().contains("llava")
                            || name.to_lowercase().contains("vision");
                        g.models.push(json!({
                            "name": name,
                            "model": name,
                            "size": if is_vision { 1_800_000_000_u64 } else { 4_700_000_000_u64 },
                            "details": {
                                "parameter_size": if is_vision { "1B" } else { "7B" },
                                "quantization_level": "Q4_K_M",
                                "family": if is_vision { "moondream" } else { "qwen2" }
                            },
                            "capabilities": if is_vision { json!(["completion", "vision"]) } else { json!(["completion"]) }
                        }));
                    }
                    Json(json!({"status": "success"}))
                }
            }),
        )
        .route(
            "/api/chat",
            post(move |Json(body): Json<Value>| {
                let s = st_chat.clone();
                async move {
                    let mut g = s.lock().unwrap();
                    g.requests
                        .push(("POST".into(), "/api/chat".into(), String::new(), json!({})));
                    if let Some(ref err) = g.force_ollama_runner_500 {
                        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": err})));
                    }
                    let has_images = body.get("images").is_some()
                        || body
                            .get("messages")
                            .and_then(Value::as_array)
                            .is_some_and(|msgs| {
                                msgs.iter().any(|m| {
                                    m.get("images")
                                        .and_then(Value::as_array)
                                        .is_some_and(|a| !a.is_empty())
                                })
                            });
                    let content = if has_images {
                        "2-story 40x35 single-family house floorplan, 1400 sq ft footprint, 2400 sq ft conditioned.".to_string()
                    } else if !g.stage2_responses.is_empty() {
                        g.stage2_responses.remove(0)
                    } else {
                        g.extraction_payload.to_string()
                    };
                    (
                        StatusCode::OK,
                        Json(json!({"message": {"role": "assistant", "content": content}, "done": true})),
                    )
                }
            }),
        )
        .route(
            "/api/generate",
            post(move |_body: Json<Value>| {
                let s = st_gen.clone();
                async move {
                    let mut g = s.lock().unwrap();
                    g.requests
                        .push(("POST".into(), "/api/generate".into(), String::new(), json!({})));
                    if let Some(ref err) = g.force_ollama_runner_500 {
                        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": err})));
                    }
                    let content = g.extraction_payload.to_string();
                    (
                        StatusCode::OK,
                        Json(json!({"response": content, "done": true})),
                    )
                }
            }),
        )
        .fallback(move |req: Request<Body>| {
            let s = st_fb.clone();
            async move {
                let method = req.method().to_string();
                let path = req.uri().path().to_string();
                let query = req.uri().query().unwrap_or("").to_string();
                let mut hdrs = serde_json::Map::new();
                for (k, v) in req.headers() {
                    if let Ok(vs) = v.to_str() {
                        hdrs.insert(k.as_str().to_ascii_lowercase(), Value::String(vs.to_string()));
                    }
                }
                let mut g = s.lock().unwrap();
                g.requests
                    .push((method, path.clone(), query, Value::Object(hdrs)));
                if g.force_paid_auth_error {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"message": "Invalid API key provided"}})),
                    )
                        .into_response();
                }
                let payload_str = g.extraction_payload.to_string();
                if path.contains(":generateContent") {
                    return (
                        StatusCode::OK,
                        Json(json!({"candidates": [{"content": {"parts": [{"text": payload_str}]}}]})),
                    )
                        .into_response();
                }
                if path.ends_with("/chat/completions") {
                    return (
                        StatusCode::OK,
                        Json(json!({"id": "chatcmpl-mock", "choices": [{"message": {"role": "assistant", "content": payload_str}}]})),
                    )
                        .into_response();
                }
                if path.ends_with("/messages") {
                    return (
                        StatusCode::OK,
                        Json(json!({"id": "msg-mock", "type": "message", "content": [{"type": "text", "text": payload_str}]})),
                    )
                        .into_response();
                }
                (StatusCode::NOT_FOUND, Json(json!({"error": "unhandled"}))).into_response()
            }
        });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{port}"), state, handle)
}

fn build_valid_lean_input() -> LeanEstimateInput {
    let mut components = Vec::new();
    let mut mat_total = 0_i64;
    let mat_bps = 9800_i64;
    for (name, cat, unit, qty_milli, base_c) in [
        ("Poured Concrete Slab 4000 PSI", "foundation", "cu_yd", 35_000_i64, 16_500_i64),
        ("2x4 SPF Framing Lumber", "framing", "stud", 480_000, 425),
        ("Architectural Asphalt Shingles", "roofing", "square", 18_000, 13_500),
        ("Double-Pane Low-E Vinyl Window", "windows_doors", "window", 14_000, 42_000),
    ] {
        let adj_u = round_bps(base_c, mat_bps);
        let adj_t = round_milli(qty_milli, adj_u);
        mat_total += adj_t;
        components.push(LeanComponentInput {
            name: name.into(),
            category: cat.into(),
            unit: unit.into(),
            qty_milli,
            base_unit_cost_cents: base_c,
            adjusted_unit_cost_cents: adj_u,
            adjusted_total_cents: adj_t,
        });
    }

    let mut labor = Vec::new();
    let mut lab_total = 0_i64;
    let lab_bps = 9500_i64;
    for (trade, hrs_milli, base_r) in [
        ("Concrete & Foundation Crew", 96_000_i64, 4_211_i64),
        ("Rough Carpentry & Framing", 320_000, 4_211),
    ] {
        let adj_r = round_bps(base_r, lab_bps);
        let adj_t = round_milli(hrs_milli, adj_r);
        lab_total += adj_t;
        labor.push(LeanLaborInput {
            trade: trade.into(),
            hours_milli: hrs_milli,
            base_hourly_rate_cents: base_r,
            adjusted_hourly_rate_cents: adj_r,
            adjusted_total_cents: adj_t,
        });
    }

    let subtotal = mat_total + lab_total;
    let overhead = round_bps(subtotal, 1000);
    LeanEstimateInput {
        footprint_sqft_milli: 1_400_000,
        conditioned_sqft_milli: 2_400_000,
        stories: 2,
        material_multiplier_bps: mat_bps,
        labor_multiplier_bps: lab_bps,
        overhead_bps: 1000,
        material_adjusted_total_cents: mat_total,
        labor_adjusted_total_cents: lab_total,
        subtotal_adjusted_cents: subtotal,
        overhead_cents: overhead,
        grand_total_cents: subtotal + overhead,
        components,
        labor,
    }
}

// ---------------------------------------------------------------------------
// 1. Challenger Adversarial Diagram, SSRF, Timeout & Boundary Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn adversarial_diagram_uploads_return_400_not_500() {
    let tmp = temp_test_dir("adv_diag");
    let (mock_url, _st, mock_task) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    let (app, _settings) = make_app(&tmp, &mock_url);

    let bomb = make_png_bomb_header(50_000, 50_000);
    let cases: Vec<(&str, &str, Vec<u8>)> = vec![
        ("spoof_pdf.png", "image/png", b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF".to_vec()),
        ("spoof_text.png", "image/png", b"plain text pretending to be png".to_vec()),
        ("spoof.jpg", "image/jpeg", b"not a jpeg image at all".to_vec()),
        ("notes.txt", "text/plain", b"hello world".to_vec()),
        ("empty.png", "image/png", Vec::new()),
        ("empty.pdf", "application/pdf", Vec::new()),
        ("corrupt.pdf", "application/pdf", b"%PDF-1.7\ngarbage-corrupt-body".to_vec()),
        ("bomb_50k.png", "image/png", bomb),
    ];

    for (fname, mime, bytes) in cases {
        let boundary = "----AdvBoundary";
        let body = build_multipart_fields(
            boundary,
            Some((fname, mime, &bytes)),
            &[("location", "Austin, TX, USA"), ("allow_live_pricing", "false")],
        );
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate")
                    .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "fixture {fname}");
        let j = read_json(resp).await;
        assert_eq!(j["error"], "INVALID_DIAGRAM_FILE", "fixture {fname}: {j}");
    }

    mock_task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn lean4_boundary_fractional_zero_overhead_half_up_and_110_pct_ratio() {
    let tmp = temp_test_dir("lean_bnd");
    let settings = clean_settings(&tmp, "http://127.0.0.1:1");
    let loc = LocationResponse {
        query: "Test".into(),
        display_name: "Test".into(),
        country_code: "US".into(),
        latitude: 30.0,
        longitude: -97.0,
        geocode_source: "test".into(),
        material_multiplier: 0.5,
        material_multiplier_bps: 5000,
        labor_multiplier: 0.5,
        labor_multiplier_bps: 5000,
        currency_code: "USD".into(),
        native_currency_code: "USD".into(),
        fx_rate_from_usd: 1.0,
        fx_source: "usd_base".into(),
    };
    let bs = BuildingSummary {
        building_type: "Single-Family".into(),
        stories: 1,
        footprint_sqft: 100.0,
        conditioned_sqft: 110.0,
        dimensions_ft: "10 x 10".into(),
        rooms: vec!["Room".into()],
        vision_notes: String::new(),
        detected_address: None,
    };
    let mats = vec![
        PricedMaterial {
            name: "HalfUp 3c".into(),
            category: "framing".into(),
            specification: String::new(),
            quantity: 1.234,
            unit: "stud".into(),
            base_unit_cost_cents: 3,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "test".into(),
            source_url: None,
            fallback_reason: Some("test".into()),
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: vec![],
            search_model_used: None,
            static_baseline_cents: 3,
        },
        PricedMaterial {
            name: "HalfUp 1c".into(),
            category: "roofing".into(),
            specification: String::new(),
            quantity: 1.500,
            unit: "bundle".into(),
            base_unit_cost_cents: 1,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "test".into(),
            source_url: None,
            fallback_reason: Some("test".into()),
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: vec![],
            search_model_used: None,
            static_baseline_cents: 1,
        },
    ];
    let labs = vec![PricedLabor {
        trade: "Fractional Labor".into(),
        hours: 0.375,
        base_hourly_rate_cents: 5,
        pricing_source: PricingSource::RegionalBaselineFallback,
        source_name: "test".into(),
        source_url: None,
        fallback_reason: Some("test".into()),
    }];
    let computed = build_estimate_calculation(&bs, &loc, &mats, &labs, 0, TierKey::Medium);
    let p = computed.lean_input;
    assert_eq!(p.components[0].qty_milli, 1234);
    assert_eq!(p.components[0].adjusted_unit_cost_cents, 2);
    assert_eq!(p.components[0].adjusted_total_cents, 2);
    assert_eq!(p.components[1].adjusted_unit_cost_cents, 1);
    assert_eq!(p.components[1].adjusted_total_cents, 2);
    assert_eq!(p.labor[0].hours_milli, 375);
    assert_eq!(p.labor[0].adjusted_hourly_rate_cents, 3);
    assert_eq!(p.labor[0].adjusted_total_cents, 1);
    assert_eq!(p.overhead_bps, 0);
    assert_eq!(p.overhead_cents, 0);
    assert_eq!(p.grand_total_cents, 5);

    let res = validate_with_lean(&p, &settings).await;
    assert!(res.valid && res.exit_code == 0);
    assert_eq!(res.computed.unwrap().grand_total_cents, 5);

    let mut over = p.clone();
    over.conditioned_sqft_milli = 110_001;
    let res_over = validate_with_lean(&over, &settings).await;
    assert!(!res_over.valid && res_over.exit_code == 2);

    let mut zero = p.clone();
    zero.components[0].base_unit_cost_cents = 0;
    zero.components[0].adjusted_unit_cost_cents = 0;
    zero.components[0].adjusted_total_cents = 0;
    zero.material_adjusted_total_cents = zero.components[1].adjusted_total_cents;
    zero.subtotal_adjusted_cents =
        zero.material_adjusted_total_cents + zero.labor_adjusted_total_cents;
    zero.grand_total_cents = zero.subtotal_adjusted_cents;
    let res_zero = validate_with_lean(&zero, &settings).await;
    assert!(!res_zero.valid && res_zero.exit_code == 2);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn ssrf_and_invalid_urls_rejected_400_without_leaking_key() {
    let tmp = temp_test_dir("ssrf");
    let (app, settings) = make_app(&tmp, "http://127.0.0.1:1");
    let png = sample_png_bytes(&settings);
    let secret = "sk-challenger-ssrf-secret-999";

    let bad_urls = [
        "http://169.254.169.254/latest/meta-data",
        "file:///etc/passwd",
        "http://example.com/v1",
        "ftp://127.0.0.1:9000",
        "javascript:alert(1)",
        "not-a-url",
    ];
    for provider in ["gemini", "openai", "anthropic", "ollama"] {
        for bad_url in bad_urls {
            let boundary = "----SsrfBoundary";
            let key = if provider == "ollama" { "" } else { secret };
            let body = build_multipart_fields(
                boundary,
                Some(("sample_house_2story.png", "image/png", &png)),
                &[
                    ("location", "Austin, TX, USA"),
                    ("ai_provider", provider),
                    ("ai_api_key", key),
                    ("ai_base_url", bad_url),
                    ("allow_live_pricing", "false"),
                ],
            );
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
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{provider} {bad_url}");
            let raw = String::from_utf8(
                to_bytes(resp.into_body(), 1024 * 1024).await.unwrap().to_vec(),
            )
            .unwrap();
            let j: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(j["error"], "INVALID_PROVIDER_BASE_URL", "{raw}");
            assert!(!raw.contains(secret), "secret leaked in {raw}");
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn lean_cli_all_9_negative_cases_and_malformed_json() {
    let tmp = temp_test_dir("lean9");
    let settings = clean_settings(&tmp, "http://127.0.0.1:1");

    for i in 0..9 {
        let mut bad = build_valid_lean_input();
        match i {
            0 => bad.components[0].adjusted_total_cents += 1,
            1 => bad.grand_total_cents += 250,
            2 => bad.overhead_cents += 100,
            3 => bad.labor[0].adjusted_hourly_rate_cents += 50,
            4 => bad.components.clear(),
            5 => bad.labor.clear(),
            6 => {
                bad.components[0].base_unit_cost_cents = 0;
                bad.components[0].adjusted_unit_cost_cents = 0;
                bad.components[0].adjusted_total_cents = 0;
            }
            7 => bad.components[0].category = "invalid_category_name".into(),
            8 => {
                bad.stories = 1;
                bad.footprint_sqft_milli = 500_000;
                bad.conditioned_sqft_milli = 5_000_000;
            }
            _ => unreachable!(),
        }
        let res = validate_with_lean(&bad, &settings).await;
        assert!(!res.valid, "case {i} must fail");
        assert_eq!(res.exit_code, 2, "case {i} exit_code");
        assert!(!res.errors.is_empty(), "case {i} errors");
    }

    // Malformed JSON to CLI binary via hidden_command
    let lean_bin = settings.resolved_lean_exe();
    assert!(lean_bin.is_file(), "lean binary missing: {:?}", lean_bin);
    let tmp_bad = tmp.join("malformed.json");
    std::fs::write(&tmp_bad, "{not valid json").unwrap();
    let out = hidden_command(&lean_bin)
        .arg(&tmp_bad)
        .output()
        .expect("spawn lean binary");
    assert!(!out.status.success());

    let _ = std::fs::remove_dir_all(&tmp);
}

// ---------------------------------------------------------------------------
// 2. Ollama Providers, Broken Runner 500, Paid Routing & Tool Provisioning
// ---------------------------------------------------------------------------

#[tokio::test]
async fn default_blank_secrets_and_hardware_scoring_and_auto_pull() {
    let tmp = temp_test_dir("ollama_prov");
    // Check .env.example & BLANK_SECRET_SETTING_FIELDS
    let defaults = Settings::default();
    let default_json = serde_json::json!({
        "paid_ai_provider": defaults.paid_ai_provider,
        "gemini_api_key": defaults.gemini_api_key,
        "gemini_model": defaults.gemini_model,
        "gemini_base_url": defaults.gemini_base_url,
        "openai_api_key": defaults.openai_api_key,
        "openai_model": defaults.openai_model,
        "openai_base_url": defaults.openai_base_url,
        "anthropic_api_key": defaults.anthropic_api_key,
        "anthropic_model": defaults.anthropic_model,
        "anthropic_base_url": defaults.anthropic_base_url,
        "bls_api_key": defaults.bls_api_key,
        "fred_api_key": defaults.fred_api_key,
        "census_api_key": defaults.census_api_key,
        "google_cse_api_key": defaults.google_cse_api_key,
        "google_cse_cx": defaults.google_cse_cx,
        "geoapify_api_key": defaults.geoapify_api_key,
        "opencage_api_key": defaults.opencage_api_key,
        "exchangerate_api_key": defaults.exchangerate_api_key,
        "serpapi_api_key": defaults.serpapi_api_key,
        "serper_api_key": defaults.serper_api_key,
        "brave_search_api_key": defaults.brave_search_api_key,
        "tavily_api_key": defaults.tavily_api_key,
        "exa_api_key": defaults.exa_api_key,
        "onebuild_api_key": defaults.onebuild_api_key,
    });
    assert_eq!(BLANK_SECRET_SETTING_FIELDS.len(), 24);
    for f in BLANK_SECRET_SETTING_FIELDS {
        assert_eq!(default_json[f], "");
    }

    let env_ex = std::fs::read_to_string(defaults.workspace_dir.join("backend").join(".env.example"))
        .unwrap();
    for key in ["PAID_AI_PROVIDER", "GEMINI_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "ONEBUILD_API_KEY"] {
        assert!(env_ex.contains(format!("{key}=").as_str()));
    }

    // Standard hardware scoring skips oversized 29.9B
    let (mock_url, _st1, task1) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    let (app, _) = make_app(&tmp, &mock_url);
    let r = app
        .clone()
        .oneshot(Request::builder().uri("/api/providers/status").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let pj = read_json(r).await;
    assert_eq!(pj["ollama"]["reachable"], true);
    assert_eq!(pj["ollama"]["selected_vision_model"], "moondream:latest");
    let reasoning = pj["ollama"]["selected_reasoning_model"].as_str().unwrap_or("");
    assert!(!reasoning.is_empty() && !reasoning.contains("glm-4.7-flash"));
    assert_eq!(pj["ollama"]["missing_required_roles"], json!([]));
    for name in ["gemini", "openai", "anthropic"] {
        assert_eq!(pj["paid_providers"][name]["enabled"], false);
        assert_eq!(pj["paid_providers"][name]["api_key_configured"], false);
        assert!(pj["paid_providers"][name].get("api_key").is_none());
    }
    for name in ["serpapi", "serper", "brave_search", "tavily", "exa", "bls", "fred", "census", "google_cse", "geoapify", "opencage", "exchangerate", "onebuild"] {
        assert_eq!(pj["pricing_apis"][name]["configured"], false);
        assert!(pj["pricing_apis"][name].get("api_key").is_none());
    }
    task1.abort();

    // Auto-pull missing models when only oversized model exists
    let only_big = vec![standard_mock_models().pop().unwrap()];
    let (mock_url2, st2, task2) =
        spawn_mock_ai(only_big, default_extraction_value(None)).await;
    clear_ollama_runner_health_cache(Some(&mock_url2));
    let (app2, _) = make_app(&tmp, &mock_url2);
    let r_prov = app2
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/providers/ollama/provision")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"auto_pull":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_prov.status(), StatusCode::OK);
    let prov_j = read_json(r_prov).await;
    assert!(matches!(prov_j["status"].as_str(), Some("pulled") | Some("ready")));
    assert!(!prov_j["pulled_models"].as_array().unwrap().is_empty());
    assert!(!st2.lock().unwrap().pulled.is_empty());
    task2.abort();

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn ollama_broken_runner_500_propagates_everywhere_and_recovers_on_provision() {
    let tmp = temp_test_dir("runner500");
    let broken_err = "error starting llama-server: llama-server binary not found (checked: C:\\Users\\demo\\AppData\\Local\\Programs\\Ollama\\llama-server.exe)";

    let extracted = extract_ollama_error_detail(&json!({"error": broken_err}).to_string());
    assert!(extracted.contains("llama-server binary not found"));
    assert!(is_deterministic_runner_failure(&extracted));
    let rem = format_ollama_runner_remediation(&extracted, Some(500));
    assert!(rem.contains("HTTP 500") && rem.contains("OllamaSetup.exe"));
    assert!(!is_deterministic_runner_failure("model requires more system memory"));

    let (mock_url, st, task) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    st.lock().unwrap().force_ollama_runner_500 = Some(broken_err.to_string());

    let (app, settings) = make_app(&tmp, &mock_url);

    // 1. /api/tools/status -> runner_healthy=false, overall_ready=false
    let r_ts = app
        .clone()
        .oneshot(Request::builder().uri("/api/tools/status").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let ts_j = read_json(r_ts).await;
    assert_eq!(ts_j["ollama_service"]["reachable"], true);
    assert_eq!(ts_j["ollama_service"]["runner_healthy"], false);
    assert_eq!(ts_j["ollama_service"]["ready"], false);
    assert_eq!(ts_j["ollama_models"]["ready"], false);
    assert_eq!(ts_j["overall_ready"], false);
    assert!(ts_j["ollama_service"]["runner_error"]
        .as_str()
        .unwrap()
        .contains("llama-server binary not found"));

    // 2. /api/providers/ollama/provision -> runner_error
    let r_op = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/providers/ollama/provision")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"auto_pull":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let op_j = read_json(r_op).await;
    assert_eq!(op_j["status"], "runner_error");
    assert_eq!(op_j["runner_healthy"], false);

    // 3. /api/health reflects cached runner failure
    let r_h = app
        .clone()
        .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let h_j = read_json(r_h).await;
    assert_eq!(h_j["ollama_reachable"], true);
    assert_eq!(h_j["ollama_runner_healthy"], false);
    assert!(h_j["ollama_error"].as_str().unwrap().contains("llama-server binary not found"));

    // 4. /api/tools/provision -> partial with errors
    let r_tp_bad = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/tools/provision")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"auto_install":false,"auto_start_ollama":false,"auto_pull_models":false,"build_lean":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let tp_bad = read_json(r_tp_bad).await;
    assert_eq!(tp_bad["status"], "partial");
    assert_eq!(tp_bad["tools_status"]["overall_ready"], false);
    assert!(!tp_bad["errors"].as_array().unwrap().is_empty());

    // 5. /api/estimate fails fast (1 /api/chat call) with 502 & remediation
    let chat_before = st.lock().unwrap().requests.iter().filter(|r| r.1 == "/api/chat").count();
    let png = sample_png_bytes(&settings);
    let body = build_multipart_fields(
        "----Runner500",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
        ],
    );
    let r_est = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----Runner500")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let chat_after = st.lock().unwrap().requests.iter().filter(|r| r.1 == "/api/chat").count();
    assert_eq!(r_est.status(), StatusCode::BAD_GATEWAY);
    let est_err = read_json(r_est).await;
    assert_eq!(est_err["error"], "PROVIDER_UPSTREAM_ERROR");
    let msg = est_err["message"].as_str().unwrap();
    assert!(msg.contains("llama-server binary not found") && msg.contains("OllamaSetup.exe"));
    assert_eq!(chat_after - chat_before, 1, "must fail fast without retrying");

    // 6. Repair runner -> /api/tools/provision forces fresh live probe & recovers!
    st.lock().unwrap().force_ollama_runner_500 = None;
    let r_tp_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/tools/provision")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"auto_install":false,"auto_start_ollama":false,"auto_pull_models":false,"build_lean":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let tp_ok = read_json(r_tp_ok).await;
    assert_eq!(tp_ok["status"], "ready");
    assert_eq!(tp_ok["errors"], json!([]));
    assert_eq!(tp_ok["tools_status"]["overall_ready"], true);
    assert_eq!(tp_ok["tools_status"]["ollama_service"]["runner_healthy"], true);

    // 7. Verify frontend app.js checks runner_healthy and displays runner error
    let app_js = std::fs::read_to_string(
        settings.workspace_dir.join("frontend").join("public").join("app.js"),
    )
    .unwrap();
    assert!(app_js.contains("Ollama: Runner Error"));
    assert!(app_js.contains("Ollama Service: Runner Error"));
    assert!(app_js.contains("ollamaSvc.runner_healthy"));

    task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn paid_provider_blank_key_routing_headers_and_401_redaction() {
    let tmp = temp_test_dir("paid_prov");
    let (mock_url, st, task) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    let (app, settings) = make_app(&tmp, &mock_url);
    let png = sample_png_bytes(&settings);

    // Blank API key -> 400
    for provider in ["gemini", "openai", "anthropic"] {
        let body = build_multipart_fields(
            "----PaidBlank",
            Some(("sample_house_2story.png", "image/png", &png)),
            &[
                ("location", "Austin, TX, USA"),
                ("ai_provider", provider),
                ("ai_api_key", ""),
                ("allow_live_pricing", "false"),
            ],
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate")
                    .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----PaidBlank")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{provider}");
        let j = read_json(r).await;
        assert_eq!(j["error"], "MISSING_PROVIDER_API_KEY");
    }

    // Valid routing headers & zero secret leak
    for provider in ["gemini", "openai", "anthropic"] {
        let secret = format!("secret-test-key-{provider}-XYZ987654");
        let body = build_multipart_fields(
            "----PaidRoute",
            Some(("sample_house_2story.png", "image/png", &png)),
            &[
                ("location", "Austin, TX, USA"),
                ("ai_provider", provider),
                ("ai_api_key", &secret),
                ("ai_base_url", &mock_url),
                ("allow_live_pricing", "false"),
            ],
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate")
                    .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----PaidRoute")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{provider}");
        let raw = String::from_utf8(to_bytes(r.into_body(), 16 * 1024 * 1024).await.unwrap().to_vec()).unwrap();
        assert!(!raw.contains(&secret), "{provider} leaked key in response");
        let j: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(j["ai_provider_used"]["provider"], provider);
        assert_eq!(j["lean_validation"]["valid"], true);

        let g = st.lock().unwrap();
        let last = g.requests.last().unwrap();
        match provider {
            "gemini" => {
                assert!(last.1.contains(":generateContent"));
                assert!(!last.2.contains("key="));
                assert_eq!(last.3["x-goog-api-key"], secret);
            }
            "openai" => {
                assert!(last.1.ends_with("/chat/completions"));
                assert_eq!(last.3["authorization"], format!("Bearer {secret}"));
            }
            "anthropic" => {
                assert!(last.1.ends_with("/messages"));
                assert_eq!(last.3["x-api-key"], secret);
                assert!(last.3.get("anthropic-version").is_some());
            }
            _ => unreachable!(),
        }
    }

    // Paid 401 auth error redacts key
    st.lock().unwrap().force_paid_auth_error = true;
    let red_secret = "sk-ultra-secret-redaction-check-12345";
    let body = build_multipart_fields(
        "----Paid401",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "openai"),
            ("ai_api_key", red_secret),
            ("ai_base_url", &mock_url),
            ("allow_live_pricing", "false"),
        ],
    );
    let r401 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----Paid401")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(matches!(r401.status(), StatusCode::UNAUTHORIZED | StatusCode::BAD_GATEWAY));
    let raw401 = String::from_utf8(to_bytes(r401.into_body(), 1024 * 1024).await.unwrap().to_vec()).unwrap();
    assert!(!raw401.contains(red_secret));

    task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn ollama_stage2_json_repair_retry_and_category_normalization_plus_unreachable_502() {
    let tmp = temp_test_dir("stage2_rep");
    let synonym_payload = json!({
        "building_summary": {
            "building_type": "Single-Family Residential",
            "stories": 2,
            "footprint_sqft": 1400.0,
            "conditioned_sqft": 2400.0,
            "dimensions_ft": "40 x 35",
            "rooms": ["Kitchen", "Living", "3 Bedrooms"],
            "vision_notes": "Synonyms"
        },
        "components": [
            {"name": "4000 PSI Concrete", "category": "concrete", "specification": "Slab", "quantity": 35.0, "unit": "cu_yd"},
            {"name": "2x4 Studs", "category": "lumber", "specification": "SPF", "quantity": 480.0, "unit": "stud"},
            {"name": "Architectural Shingles", "category": "shingles", "specification": "30-yr", "quantity": 18.0, "unit": "square"},
            {"name": "Interior Doors", "category": "doors", "specification": "Solid core", "quantity": 12.0, "unit": "door"},
            {"name": "Gypsum Drywall", "category": "drywall", "specification": "1/2 in", "quantity": 4800.0, "unit": "sq_ft"}
        ],
        "labor_hints": [
            {"trade": "Rough Carpentry & Framing", "hours": 240.0},
            {"trade": "Interior Finish Crew", "hours": 160.0}
        ]
    });

    let (mock_url, st, task) =
        spawn_mock_ai(standard_mock_models(), synonym_payload.clone()).await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    st.lock().unwrap().stage2_responses = vec![
        "Here is my analysis without JSON formatting.".to_string(),
        synonym_payload.to_string(),
    ];

    let (app, settings) = make_app(&tmp, &mock_url);
    let png = sample_png_bytes(&settings);
    let body = build_multipart_fields(
        "----RepairRetry",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
            ("reconcile_full_takeoff", "false"),
        ],
    );
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----RepairRetry")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let j = read_json(r).await;
    assert_eq!(j["lean_validation"]["valid"], true);
    let cats: Vec<&str> = j["materials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["category"].as_str().unwrap())
        .collect();
    assert_eq!(
        cats,
        vec!["foundation", "framing", "roofing", "windows_doors", "interior_finishes"]
    );
    assert!(st.lock().unwrap().stage2_responses.is_empty());
    task.abort();

    // Unreachable Ollama -> 502 with non-empty detail (never ending in ':')
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    let dead_url = format!("http://127.0.0.1:{dead_port}");
    let (app_dead, _) = make_app(&tmp, &dead_url);
    let body_dead = build_multipart_fields(
        "----DeadOllama",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
        ],
    );
    let r_dead = app_dead
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----DeadOllama")
                .body(Body::from(body_dead))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_dead.status(), StatusCode::BAD_GATEWAY);
    let err_j = read_json(r_dead).await;
    assert_eq!(err_j["error"], "PROVIDER_UPSTREAM_ERROR");
    let msg = err_j["message"].as_str().unwrap().trim();
    assert!(msg.len() > 10 && !msg.ends_with(':'), "unexpected msg: {msg}");

    let _ = std::fs::remove_dir_all(&tmp);
}

// ---------------------------------------------------------------------------
// 3. Pricing, Geocoding, Build Spec, Cross-Currency, RL, Benchmarks, Rooms
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cross_country_currency_override_and_cement_rebar_pop_permits_debris() {
    let tmp = temp_test_dir("specs_ccy");
    let (mock_url, _st, task) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    let (app, settings) = make_app(&tmp, &mock_url);
    let png = sample_png_bytes(&settings);

    // 1. Cross-country currency override in Lagos (AUTO/NGN vs USD vs GBP)
    let mut cents_by_ccy = Vec::new();
    let mut local_by_ccy = Vec::new();
    for (disp, exp) in [("AUTO", "NGN"), ("USD", "USD"), ("GBP", "GBP")] {
        let body = build_multipart_fields(
            "----LagosCcy",
            Some(("sample_house_2story.png", "image/png", &png)),
            &[
                ("location", "Lagos, Nigeria"),
                ("display_currency", disp),
                ("allow_live_pricing", "false"),
                ("auto_pull_ollama", "false"),
            ],
        );
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/estimate")
                    .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----LagosCcy")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let j = read_json(r).await;
        assert_eq!(j["lean_validation"]["valid"], true);
        assert_eq!(j["location"]["currency_code"], exp);
        assert_eq!(j["location"]["native_currency_code"], "NGN");
        assert_eq!(j["totals"]["currency_code"], exp);
        cents_by_ccy.push(j["totals"]["grand_total_cents"].as_i64().unwrap());
        local_by_ccy.push(j["totals"]["grand_total_local_currency"].as_f64().unwrap());
    }
    assert_eq!(cents_by_ccy[0], cents_by_ccy[1]);
    assert_eq!(cents_by_ccy[1], cents_by_ccy[2]);
    assert!(local_by_ccy[0] > local_by_ccy[1] * 100.0);
    assert!(local_by_ccy[2] < local_by_ccy[1]);

    // 2. Cement/Rebar/POP/Suspended/Longspan/Borehole/Solar/Permits/Debris + sq_m override
    let body_spec = build_multipart_fields(
        "----FullSpec",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Lagos, Nigeria"),
            ("display_currency", "NGN"),
            ("structure_type", "cement_block_rc"),
            ("rebar_spec", "heavy_suspended_slab"),
            ("ceiling_type", "pop_and_suspended"),
            ("roofing_type", "longspan_aluminum"),
            ("doors_type", "security_steel_flush"),
            ("windows_type", "aluminum_casement"),
            ("plumbing_type", "borehole_tank_septic"),
            ("electrical_type", "solar_inverter_ready"),
            ("permit_scope", "full_permits"),
            ("debris_scope", "full_debris_haul"),
            ("override_area", "220"),
            ("override_area_unit", "sq_m"),
            ("override_stories", "2"),
            ("allow_live_pricing", "false"),
            ("auto_pull_ollama", "false"),
        ],
    );
    let r_spec = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----FullSpec")
                .body(Body::from(body_spec))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_spec.status(), StatusCode::OK);
    let d = read_json(r_spec).await;
    let sqft = d["building_summary"]["conditioned_sqft"].as_f64().unwrap();
    assert!((2300.0..=2420.0).contains(&sqft), "got {sqft}");
    assert_eq!(d["building_summary"]["stories"], 2);
    for tk in ["low", "medium", "high"] {
        assert_eq!(d["tiers"][tk]["lean_validation"]["valid"], true);
        assert_eq!(d["tiers"][tk]["lean_validation"]["exit_code"], 0);
    }
    let lo_c = d["tiers"]["low"]["totals"]["grand_total_cents"].as_i64().unwrap();
    let med_c = d["tiers"]["medium"]["totals"]["grand_total_cents"].as_i64().unwrap();
    let hi_c = d["tiers"]["high"]["totals"]["grand_total_cents"].as_i64().unwrap();
    assert!(lo_c < med_c && med_c < hi_c);

    let mats = d["materials"].as_array().unwrap();
    let cats: HashSet<&str> = mats.iter().map(|m| m["category"].as_str().unwrap()).collect();
    for req_cat in ["masonry_concrete", "ceiling", "roofing", "windows_doors", "plumbing", "electrical", "permits_approvals", "debris_waste"] {
        assert!(cats.contains(req_cat), "missing {req_cat}");
    }
    let blob = mats
        .iter()
        .map(|m| m["name"].as_str().unwrap().to_lowercase())
        .collect::<Vec<_>>()
        .join(" | ");
    for kw in ["cement", "block", "pop", "suspended", "permit", "debris", "borehole", "solar"] {
        assert!(blob.contains(kw), "missing '{kw}' in {blob}");
    }

    task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn blueprint_address_detection_room_coding_md_benchmark_and_continuous_rl() {
    let tmp = temp_test_dir("rl_bmk_room");

    // 1. Address extraction + year benchmark escalation + poor image enhancement
    let sample_title = "KADY GROUP INC.\n9114 SHERIDAN ST.,\nLANHAM, MD\n20706\nA03 LOWER LEVEL PLAN";
    let det = extract_residential_address_from_text(sample_title).expect("detected address");
    assert!(det.to_uppercase().contains("9114 SHERIDAN ST"));
    assert!(det.contains("20706"));

    let md_loc = LocationResponse {
        query: "9114 Sheridan St, Lanham, MD 20706".into(),
        display_name: "9114 Sheridan Street, Lanham, Prince George's County, Maryland, 20706, United States".into(),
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
    assert!(b2029.hard_mid_psf > b2026.hard_mid_psf * 1.10);
    let (yr, factor_ng) = compute_year_escalation_factor("NG", Some(2028));
    assert_eq!(yr, 2028);
    assert!(factor_ng > 1.10);
    let catalog = list_global_benchmarks(Some(2027));
    assert!(catalog.len() >= 25);
    assert!(catalog.iter().all(|r| r.benchmark_year == 2027));

    // Faint low-contrast small PNG -> auto-enhanced
    let faint_png = make_uncompressed_png(120, 80, [210, 212, 214]);
    let loaded_faint = load_diagram_bytes("blurry_plan.png", &faint_png).expect("load faint png");
    let iq = loaded_faint.image_quality.expect("image_quality");
    assert!(iq.was_enhanced);
    assert!(iq.enhancements_applied.iter().any(|e| e.contains("upscaled")));

    // 2. Retailer snippet ad filtering
    let mut s1 = std::collections::HashMap::new();
    s1.insert("title".to_string(), "Free Quotes".to_string());
    s1.insert("url".to_string(), "https://www.bing.com/aclick?ld=abc123".to_string());
    s1.insert("snippet".to_string(), "Get quote today starting at $0.00 or $0.01".to_string());
    let mut s2 = std::collections::HashMap::new();
    s2.insert("title".to_string(), "2x4 Stud - Home Depot".to_string());
    s2.insert("url".to_string(), "https://www.homedepot.com/p/2x4-8ft-stud".to_string());
    s2.insert("snippet".to_string(), "$3.85 economy, $5.48 kiln-dried select, $7.95 premium cedar.".to_string());
    let mut s3 = std::collections::HashMap::new();
    s3.insert("title".to_string(), "2x4 Stud - Lowe's".to_string());
    s3.insert("url".to_string(), "https://www.lowes.com/pd/2x4x8-stud".to_string());
    s3.insert("snippet".to_string(), "Everyday value at $4.48 per stud.".to_string());
    let quotes = extract_retailer_quotes_from_snippets(&[s1, s2, s3], 475);
    assert_eq!(quotes.len(), 4);
    assert!(quotes.iter().all(|q| !q.url.as_deref().unwrap_or("").contains("aclick")));
    let (q_lo, q_med, q_hi) = compute_tier_cents_from_quotes(&quotes, "framing");
    assert_eq!(q_lo, 385);
    assert_eq!(q_hi, 795);
    assert!(q_lo < q_med && q_med < q_hi);

    // 3. Episode 1 (MD auto-applied address) -> RL Feedback -> Episode 2 (TD(0) calibration + NDJSON export)
    let (mock_url, _st, task) = spawn_mock_ai(
        standard_mock_models(),
        default_extraction_value(Some("9114 Sheridan St, Lanham, MD 20706")),
    )
    .await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    let (app, settings) = make_app(&tmp, &mock_url);
    let png = sample_png_bytes(&settings);

    let body1 = build_multipart_fields(
        "----Ep1",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
            ("use_diagram_address", "true"),
            ("overhead_bps", "1500"),
        ],
    );
    let r1 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----Ep1")
                .body(Body::from(body1))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let d1 = read_json(r1).await;
    assert_eq!(d1["diagram"]["address_auto_applied"], true);
    assert!(d1["diagram"]["detected_address"]
        .as_str()
        .unwrap()
        .contains("9114 Sheridan St"));
    assert_eq!(d1["rl_step"]["episode_recorded"], true);
    assert_eq!(d1["rl_step"]["total_episodes"], 1);
    let sched = d1["diagram"]["room_schedule"].as_array().unwrap();
    assert!(sched.len() >= 4);
    assert!(sched.iter().all(|r| r["code"].as_str().unwrap().starts_with("RM-")));

    // 5-phase breakdown sums to grand total across all 3 tiers
    let phases = d1["benchmark_comparison"]["five_phase_breakdown"].as_array().unwrap();
    assert_eq!(phases.len(), 5);
    let med_sum: f64 = phases.iter().map(|p| p["medium_usd"].as_f64().unwrap()).sum();
    assert!((med_sum - d1["totals"]["grand_total_usd"].as_f64().unwrap()).abs() < 0.05);

    // RL feedback on framing
    let framing = d1["materials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["category"] == "framing")
        .unwrap();
    let orig_unit_usd = framing["base_unit_cost_usd"].as_f64().unwrap();
    let fb_req = json!({
        "estimate_id": d1["estimate_id"],
        "rating": 5,
        "extraction_note": "Always verify detached garage roof framing and slab footings.",
        "price_corrections": [{
            "name": framing["name"],
            "category": framing["category"],
            "unit": framing["unit"],
            "actual_unit_usd": (orig_unit_usd * 1.45 * 100.0).round() / 100.0,
            "static_baseline_usd": orig_unit_usd,
            "country_code": "US"
        }]
    });
    let r_fb = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/rl/feedback")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(fb_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_fb.status(), StatusCode::OK);
    let fb_j = read_json(r_fb).await;
    assert_eq!(fb_j["pricing_updates_applied"], 1);
    assert_eq!(fb_j["extraction_lesson_stored"], true);

    // Episode 2: TD(0) calibrates framing upward & applies lesson
    let body2 = build_multipart_fields(
        "----Ep2",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
            ("use_diagram_address", "false"),
        ],
    );
    let r2 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----Ep2")
                .body(Body::from(body2))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let d2 = read_json(r2).await;
    assert_eq!(d2["rl_step"]["total_episodes"], 2);
    assert!(d2["rl_step"]["lessons_applied"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l.as_str().unwrap().to_lowercase().contains("detached garage")));
    let framing2 = d2["materials"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["category"] == "framing")
        .unwrap();
    assert!(framing2["base_unit_cost_usd"].as_f64().unwrap() > orig_unit_usd);
    assert!(framing2["source_name"].as_str().unwrap().contains("RL-Calibrated"));

    // RL export has 2 NDJSON lines
    let r_exp = app
        .clone()
        .oneshot(Request::builder().uri("/api/rl/export").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r_exp.status(), StatusCode::OK);
    let exp_txt = String::from_utf8(to_bytes(r_exp.into_body(), 1024 * 1024).await.unwrap().to_vec()).unwrap();
    assert_eq!(exp_txt.lines().filter(|l| !l.trim().is_empty()).count(), 2);

    task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn persistence_compaction_id_validation_and_excel_cwe1236_sanitization() {
    let tmp = temp_test_dir("pers_cwe");
    let (mock_url, _st, task) =
        spawn_mock_ai(standard_mock_models(), default_extraction_value(None)).await;
    clear_ollama_runner_health_cache(Some(&mock_url));
    let (app, settings) = make_app(&tmp, &mock_url);

    // ID validation & payload compaction
    assert!(is_valid_estimate_id("est-01_ABC"));
    assert!(!is_valid_estimate_id("bad;DROP TABLE saved_estimates"));
    assert!(!is_valid_estimate_id(""));

    let huge = "A".repeat(1_800_000);
    let compacted = compact_estimate_payload_for_db(&json!({
        "estimate_id": "comp-1",
        "diagram": {
            "preview_data_url": huge,
            "annotated_preview_data_url": "data:image/png;base64,SHORT"
        }
    }));
    assert_eq!(
        compacted["diagram"]["preview_data_url"],
        "data:image/png;base64,SHORT"
    );

    // SQLite store BLS/geocode cache roundtrip
    let store = get_store(&settings).expect("sqlite store");
    let mut macro_map = std::collections::HashMap::new();
    macro_map.insert(
        "CES2000000003".to_string(),
        (42.11_f64, "2026-11-01".to_string(), "FRED Official API".to_string()),
    );
    let saved_cnt = store.save_macro_series(&macro_map);
    assert_eq!(saved_cnt, 1);
    let loaded_bls = store.get_macro_series(&["CES2000000003".to_string()], 3600.0);
    assert_eq!(loaded_bls["CES2000000003"].0, 42.11);

    // Run /api/estimate -> verify CWE-1236 formula injection is neutralized in /api/report/excel
    let png = sample_png_bytes(&settings);
    let body = build_multipart_fields(
        "----Cwe1236",
        Some(("sample_house_2story.png", "image/png", &png)),
        &[
            ("location", "Austin, TX, USA"),
            ("ai_provider", "ollama"),
            ("auto_pull_ollama", "false"),
            ("allow_live_pricing", "false"),
            ("overhead_bps", "1500"),
        ],
    );
    let r_est = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/estimate")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=----Cwe1236")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_est.status(), StatusCode::OK);
    let est = read_json(r_est).await;

    let mut evil_loc: LocationResponse = serde_json::from_value(est["location"].clone()).unwrap();
    evil_loc.display_name = "=HYPERLINK(\"http://evil.invalid\",\"click\")".to_string();
    let bs: BuildingSummary = serde_json::from_value(est["building_summary"].clone()).unwrap();
    let mut tiers: EstimateTiers = serde_json::from_value(est["tiers"].clone()).unwrap();
    tiers.medium.materials[0].name = "=HYPERLINK(\"http://evil.invalid\",\"click\")".to_string();

    let xls_req = ExcelReportRequest {
        estimate_id: est["estimate_id"].as_str().unwrap().to_string(),
        active_tier: "medium".to_string(),
        building_summary: bs,
        location: evil_loc,
        tiers,
        diagram: Some(est["diagram"].clone()),
        build_spec_applied: None,
        benchmark_comparison: Some(est["benchmark_comparison"].clone()),
        rl_learning: None,
    };
    let r_xls = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/report/excel")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&xls_req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r_xls.status(), StatusCode::OK);
    let xls_bytes = to_bytes(r_xls.into_body(), 16 * 1024 * 1024).await.unwrap();
    assert!(xls_bytes.starts_with(b"PK\x03\x04"));

    #[cfg(windows)]
    {
        let zip_path = tmp.join("cwe.zip");
        let extract_dir = tmp.join("unzipped");
        std::fs::create_dir_all(&extract_dir).unwrap();
        std::fs::write(&zip_path, &xls_bytes).unwrap();
        let st_tar = hidden_command("tar")
            .args([
                "-xf",
                &zip_path.to_string_lossy(),
                "-C",
                &extract_dir.to_string_lossy(),
            ])
            .status()
            .unwrap();
        assert!(st_tar.success());
        let shared = std::fs::read_to_string(extract_dir.join("xl").join("sharedStrings.xml")).unwrap();
        assert!(shared.contains("'=HYPERLINK("), "expected CWE-1236 apostrophe neutralization in sharedStrings.xml");
        assert!(!shared.contains(">HYPERLINK(") && !shared.contains(">=HYPERLINK("));
        let sheet1 = std::fs::read_to_string(extract_dir.join("xl/worksheets/sheet1.xml")).unwrap();
        assert!(shared.contains("15.00%") || sheet1.contains("15.00%"));
    }

    let _ = tier_metadata(TierKey::Medium);
    let _ = TierEstimate {
        tier: TierKey::Medium,
        label: String::new(),
        description: String::new(),
        materials: vec![],
        labor: vec![],
        totals: serde_json::from_value(est["totals"].clone()).unwrap(),
        lean_validation: ValidationResult {
            valid: true,
            exit_code: 0,
            lean_version: "4.36.0".into(),
            theorem_ref: "BuilderCost.validateEstimate_sound".into(),
            checked_invariants: vec![],
            errors: vec![],
            computed: None,
        },
    };

    task.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}
