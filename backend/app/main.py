from __future__ import annotations

import asyncio
import time
import uuid
from typing import Optional
from urllib.parse import urlparse

from fastapi import Depends, FastAPI, File, Form, UploadFile
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import JSONResponse, PlainTextResponse, Response

from app.ai_providers import AIProviderError, extract_diagram_components
from app.benchmarks import (
    evaluate_benchmark_alignment,
    list_global_benchmarks,
    lookup_location_benchmark,
)
from app.build_spec import apply_build_spec_to_extraction
from app.chat_editor import process_estimate_chat
from app.config import Settings, get_settings
from app.diagram_loader import (
    DiagramLoaderError,
    extract_residential_address_from_text,
    load_diagram_bytes,
)
from app.estimator import (
    TIER_METADATA,
    build_tiered_estimates,
    recalculate_tiered_estimates_from_overrides,
)
from app.excel_report import build_certified_excel_workbook
from app.geocoder import geocode_location, list_supported_currencies
from app.lean_bridge import is_lean_validator_ready, validate_with_lean
from app.ollama_provisioner import check_ollama_reachable, detect_host_hardware, inspect_ollama, provision_ollama
from app.parallel_runner import get_worker_counts, run_in_io_pool
from app.persistence import get_store, is_valid_estimate_id
from app.pricing_engine import (
    fetch_bls_series,
    price_components_and_labor,
    resolve_static_baseline_cents,
)
from app.report_verifier import verify_report_with_lean
from app.rl_engine import get_rl_engine
from app.room_coder import annotate_diagram_with_room_codes, build_room_schedule
from app.schemas import (
    BuildSpecOptions,
    BuildingSummary,
    CurrencyInfo,
    DiagramInfo,
    DiagramInspectResponse,
    EstimateAgreementsRequest,
    EstimateChatRequest,
    EstimateChatResponse,
    EstimateRecalculateRequest,
    EstimateRecalculateResponse,
    EstimateResponse,
    EstimateTiers,
    ExcelReportRequest,
    GeocodeRequest,
    HealthResponse,
    LeanEstimateInput,
    LocationResponse,
    OllamaProvisionRequest,
    OllamaProvisionResponse,
    PaidProviderPublicStatus,
    PersistenceStatusResponse,
    PipelineTimingInfo,
    PricingApiPublicStatus,
    ProvidersStatusResponse,
    RLFeedbackItem,
    RLFeedbackRequest,
    RLFeedbackResponse,
    RLStatusResponse,
    ReportCertificate,
    ReportVerifyRequest,
    SavedEstimateListResponse,
    SavedEstimateSummary,
    TierEstimate,
    ToolsProvisionRequest,
    ToolsProvisionResponse,
    ToolsStatusResponse,
    ValidationResult,
)
from app.tool_provisioner import ensure_ollama_service_running, inspect_all_tools, provision_all_tools


_startup_settings = get_settings()

app = FastAPI(
    title="Builder Cost Estimator API",
    version="1.1.0",
    description=(
        "AI diagram extraction with image quality enhancement, stamped architectural room codes, "
        "2026 global construction cost benchmarks, online retailer pricing, Continuous RL, "
        "and Lean 4 formal validation."
    ),
)

app.add_middleware(
    CORSMiddleware,
    allow_origins=_startup_settings.cors_origin_list(),
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
)


def _should_auto_apply_plan_address(user_location: str, detected_address: Optional[str], use_diagram_address: bool) -> bool:
    """Use the residential address detected on the blueprint when enabled and not conflicting with a deliberate override."""
    if not use_diagram_address or not detected_address or not detected_address.strip():
        return False
    ul = (user_location or "").strip().lower()
    if ul in ("", "auto", "austin, tx, usa"):
        return True
    # If user typed a broad state/county/city contained inside the plan's exact street address (e.g. "Maryland" or "Lanham, MD")
    det_low = detected_address.lower()
    tokens = [t.strip() for t in ul.replace(",", " ").split() if len(t.strip()) >= 2]
    if tokens and all(tok in det_low for tok in tokens):
        return True
    return False


@app.get("/api/health", response_model=HealthResponse)
async def health(cfg: Settings = Depends(get_settings)) -> HealthResponse:
    ollama_ok = await check_ollama_reachable(settings=cfg)
    default_provider = cfg.paid_ai_provider.strip() or "ollama"
    return HealthResponse(
        status="ok",
        lean_validator_ready=is_lean_validator_ready(cfg),
        ollama_reachable=ollama_ok,
        default_ai_provider=default_provider,
    )


@app.get("/api/providers/status", response_model=ProvidersStatusResponse)
async def providers_status(cfg: Settings = Depends(get_settings)) -> ProvidersStatusResponse:
    hw = detect_host_hardware()
    ollama_info, _ = await inspect_ollama(settings=cfg, hardware=hw)
    paid_raw = cfg.paid_provider_public_status()
    paid_models = {
        name: PaidProviderPublicStatus(**info) for name, info in paid_raw.items()
    }
    pricing_raw = cfg.pricing_api_public_status()
    pricing_models = {
        name: PricingApiPublicStatus(**info) for name, info in pricing_raw.items()
    }
    return ProvidersStatusResponse(
        default_provider=cfg.paid_ai_provider.strip() or "ollama",
        host_hardware=hw,
        ollama=ollama_info,
        paid_providers=paid_models,
        pricing_apis=pricing_models,
    )


@app.post("/api/providers/ollama/provision", response_model=OllamaProvisionResponse)
async def ollama_provision(
    body: Optional[OllamaProvisionRequest] = None,
    cfg: Settings = Depends(get_settings),
) -> OllamaProvisionResponse:
    req = body or OllamaProvisionRequest()
    parsed_ollama = urlparse(cfg.ollama_base_url)
    if parsed_ollama.hostname in ("127.0.0.1", "localhost", "::1") and parsed_ollama.port in (None, 11434):
        if not await check_ollama_reachable(settings=cfg):
            await ensure_ollama_service_running(
                settings=cfg,
                auto_install=True,
                auto_start=True,
            )
    return await provision_ollama(
        required_vision_model=req.required_vision_model,
        required_reasoning_model=req.required_reasoning_model,
        required_search_model=req.required_search_model,
        auto_pull=req.auto_pull,
        settings=cfg,
    )


@app.get("/api/tools/status", response_model=ToolsStatusResponse)
async def tools_status(cfg: Settings = Depends(get_settings)) -> ToolsStatusResponse:
    return await inspect_all_tools(settings=cfg)


@app.post("/api/tools/provision", response_model=ToolsProvisionResponse)
async def tools_provision(
    body: Optional[ToolsProvisionRequest] = None,
    cfg: Settings = Depends(get_settings),
) -> ToolsProvisionResponse:
    req = body or ToolsProvisionRequest()
    return await provision_all_tools(
        auto_install=req.auto_install,
        auto_start_ollama=req.auto_start_ollama,
        auto_pull_models=req.auto_pull_models,
        build_lean=req.build_lean,
        settings=cfg,
    )


@app.get("/api/currencies", response_model=list[CurrencyInfo])
async def currencies() -> list[CurrencyInfo]:
    return list_supported_currencies()


@app.get("/api/benchmarks")
async def global_benchmarks():
    return {"benchmarks": list_global_benchmarks()}


@app.get("/api/rl/status", response_model=RLStatusResponse)
async def rl_status(cfg: Settings = Depends(get_settings)) -> RLStatusResponse:
    return get_rl_engine(cfg).get_status()


@app.post("/api/rl/feedback", response_model=RLFeedbackResponse)
async def rl_feedback(
    body: RLFeedbackRequest,
    cfg: Settings = Depends(get_settings),
) -> RLFeedbackResponse:
    engine = get_rl_engine(cfg)
    return engine.apply_user_feedback(
        estimate_id=body.estimate_id,
        rating=body.rating,
        extraction_note=body.extraction_note,
        price_corrections=body.price_corrections,
        baseline_resolver=resolve_static_baseline_cents,
    )


@app.get("/api/rl/export")
async def rl_export_jsonl(min_reward: float = 0.25, cfg: Settings = Depends(get_settings)):
    payload = get_rl_engine(cfg).export_verified_trajectories_jsonl(min_reward=min_reward)
    return PlainTextResponse(
        content=payload,
        media_type="application/x-ndjson",
        headers={"Content-Disposition": 'attachment; filename="buildercost_rl_trajectories.jsonl"'},
    )


@app.get("/api/persistence/status", response_model=PersistenceStatusResponse)
async def persistence_status(cfg: Settings = Depends(get_settings)) -> PersistenceStatusResponse:
    return PersistenceStatusResponse(**get_store(cfg).get_status())


@app.get("/api/estimates", response_model=SavedEstimateListResponse)
async def list_saved_estimates(
    limit: int = 30,
    cfg: Settings = Depends(get_settings),
) -> SavedEstimateListResponse:
    rows = get_store(cfg).list_estimates(limit=limit)
    summaries = [SavedEstimateSummary(**row) for row in rows]
    return SavedEstimateListResponse(count=len(summaries), estimates=summaries)


@app.get("/api/estimates/{estimate_id}")
async def get_saved_estimate(
    estimate_id: str,
    cfg: Settings = Depends(get_settings),
):
    if not is_valid_estimate_id(estimate_id):
        return JSONResponse(
            status_code=400,
            content={"error": "INVALID_ESTIMATE_ID", "message": "Invalid estimate identifier format."},
        )
    saved = get_store(cfg).get_estimate(estimate_id)
    if saved is None:
        return JSONResponse(
            status_code=404,
            content={"error": "ESTIMATE_NOT_FOUND", "message": "Saved estimate was not found in SQLite storage."},
        )
    return JSONResponse(status_code=200, content=saved)


@app.patch("/api/estimates/{estimate_id}/agreements")
async def autosave_estimate_agreements(
    estimate_id: str,
    body: EstimateAgreementsRequest,
    cfg: Settings = Depends(get_settings),
):
    if not is_valid_estimate_id(estimate_id):
        return JSONResponse(
            status_code=400,
            content={"error": "INVALID_ESTIMATE_ID", "message": "Invalid estimate identifier format."},
        )
    updated = get_store(cfg).update_estimate_agreements(
        estimate_id,
        agreed_materials=body.agreed_materials,
        agreed_labor=body.agreed_labor,
    )
    if not updated:
        return JSONResponse(
            status_code=404,
            content={"error": "ESTIMATE_NOT_FOUND", "message": "Saved estimate was not found in SQLite storage."},
        )
    return {
        "saved": True,
        "estimate_id": estimate_id,
        "agreed_materials_count": len(set(body.agreed_materials)),
        "agreed_labor_count": len(set(body.agreed_labor)),
    }


@app.delete("/api/estimates/{estimate_id}")
async def delete_saved_estimate(
    estimate_id: str,
    cfg: Settings = Depends(get_settings),
):
    if not is_valid_estimate_id(estimate_id):
        return JSONResponse(
            status_code=400,
            content={"error": "INVALID_ESTIMATE_ID", "message": "Invalid estimate identifier format."},
        )
    deleted = get_store(cfg).delete_estimate(estimate_id)
    if not deleted:
        return JSONResponse(
            status_code=404,
            content={"error": "ESTIMATE_NOT_FOUND", "message": "Saved estimate was not found in SQLite storage."},
        )
    return {"deleted": True, "estimate_id": estimate_id}


@app.post("/api/diagram/inspect", response_model=DiagramInspectResponse)
async def inspect_diagram(diagram: UploadFile = File(...)):
    try:
        raw_bytes = await diagram.read()
        loaded = await run_in_io_pool(load_diagram_bytes, diagram.filename or "diagram.png", raw_bytes)
    except DiagramLoaderError as exc:
        return JSONResponse(
            status_code=exc.status_code,
            content={"error": exc.error_code, "message": exc.message},
        )
    assert loaded.image_quality is not None
    return DiagramInspectResponse(
        filename=loaded.filename,
        format=loaded.format,
        page_count=loaded.page_count,
        selected_page=loaded.selected_page,
        preview_data_url=loaded.preview_data_url,
        image_quality=loaded.image_quality,
        detected_address=loaded.detected_address,
        permit_specs=loaded.permit_specs,
    )


@app.post("/api/geocode", response_model=LocationResponse)
async def geocode(
    body: GeocodeRequest,
    cfg: Settings = Depends(get_settings),
) -> LocationResponse:
    return await geocode_location(
        body.location,
        display_currency=body.display_currency,
        settings=cfg,
    )


@app.post("/api/validate-lean", response_model=ValidationResult)
async def validate_lean_endpoint(
    body: LeanEstimateInput,
    cfg: Settings = Depends(get_settings),
):
    result = await validate_with_lean(body, settings=cfg)
    status_code = 200 if result.valid else 422
    return JSONResponse(status_code=status_code, content=result.model_dump())


@app.post("/api/report/verify", response_model=ReportCertificate)
async def verify_report_endpoint(
    body: ReportVerifyRequest,
    cfg: Settings = Depends(get_settings),
):
    cert = await verify_report_with_lean(
        estimate_id=body.estimate_id,
        building_summary=body.building_summary,
        location=body.location,
        tiers=body.tiers,
        settings=cfg,
    )
    status_code = 200 if cert.verified else 422
    return JSONResponse(status_code=status_code, content=cert.model_dump())


@app.post("/api/report/excel")
async def export_excel_report_endpoint(
    body: ExcelReportRequest,
    cfg: Settings = Depends(get_settings),
):
    cert = await verify_report_with_lean(
        estimate_id=body.estimate_id,
        building_summary=body.building_summary,
        location=body.location,
        tiers=body.tiers,
        settings=cfg,
    )
    if not cert.verified:
        return JSONResponse(
            status_code=422,
            content={
                "error": "LEAN4_REPORT_VERIFICATION_FAILED",
                "message": "Refusing to issue a certified Excel report because Lean 4 verification failed.",
                "certificate": cert.model_dump(),
            },
        )
    tier_key = (body.active_tier or "medium").lower()
    if tier_key not in ("low", "medium", "high"):
        tier_key = "medium"
    xlsx_bytes = await run_in_io_pool(
        build_certified_excel_workbook,
        estimate_id=body.estimate_id,
        active_tier=tier_key,
        building_summary=body.building_summary.model_dump(),
        location=body.location.model_dump(),
        tiers=body.tiers.model_dump(),
        cert=cert,
        diagram=body.diagram,
        benchmark_comparison=body.benchmark_comparison,
        rl_learning=body.rl_learning,
    )
    safe_id = "".join(ch for ch in (body.estimate_id or "estimate")[:12] if ch.isalnum() or ch in ("-", "_")) or "estimate"
    filename = f"BuilderCost_Certified_{tier_key}_{safe_id}.xlsx"
    return Response(
        content=xlsx_bytes,
        media_type="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        headers={
            "Content-Disposition": f'attachment; filename="{filename}"',
            "X-Lean4-Verified": "true",
            "X-Lean4-Certificate-Id": cert.certificate_id,
            "X-Report-SHA256": cert.report_sha256,
        },
    )


@app.post("/api/estimate/recalculate", response_model=EstimateRecalculateResponse)
async def recalculate_estimate_endpoint(
    body: EstimateRecalculateRequest,
    cfg: Settings = Depends(get_settings),
):
    """Apply developer-edited material/labor prices & quantities, re-prove all 3 tiers in Lean 4,
    mint a fresh SHA-256 certificate, refresh the 5-phase benchmark, and optionally teach Continuous RL."""
    mat_overrides: dict[str, tuple[float | None, float | None]] = {
        ov.id: (ov.quantity, ov.adjusted_unit_cost_usd) for ov in body.material_edits
    }
    lab_overrides: dict[str, tuple[float | None, float | None]] = {
        ov.id: (ov.hours, ov.adjusted_hourly_rate_usd) for ov in body.labor_edits
    }
    resolved_overhead_bps = (
        body.overhead_bps
        if body.overhead_bps is not None
        else body.tiers.medium.totals.overhead_bps
    )

    try:
        recomputed, overrides_applied, rl_corrections = recalculate_tiered_estimates_from_overrides(
            building_summary=body.building_summary,
            location=body.location,
            existing_tiers={
                "low": (body.tiers.low.materials, body.tiers.low.labor),
                "medium": (body.tiers.medium.materials, body.tiers.medium.labor),
                "high": (body.tiers.high.materials, body.tiers.high.labor),
            },
            active_tier=body.active_tier,
            overhead_bps=resolved_overhead_bps,
            material_overrides=mat_overrides,
            labor_overrides=lab_overrides,
            add_materials=body.add_materials,
            remove_material_ids=set(body.remove_material_ids),
            add_labor=body.add_labor,
            remove_labor_ids=set(body.remove_labor_ids),
        )
    except ValueError as exc:
        return JSONResponse(
            status_code=400,
            content={"error": "INVALID_RECALCULATION_EDIT", "message": str(exc)},
        )

    lean_low, lean_med, lean_high = await asyncio.gather(
        validate_with_lean(recomputed["low"].lean_input, settings=cfg),
        validate_with_lean(recomputed["medium"].lean_input, settings=cfg),
        validate_with_lean(recomputed["high"].lean_input, settings=cfg),
    )

    for tier_name, lean_res in (("low", lean_low), ("medium", lean_med), ("high", lean_high)):
        if not lean_res.valid:
            return JSONResponse(
                status_code=422,
                content={
                    "error": "LEAN_VALIDATION_FAILED",
                    "message": f"Lean 4 rejected recalculated {tier_name}-tier estimate.",
                    "lean_validation": lean_res.model_dump(),
                },
            )

    tiers_payload = EstimateTiers(
        low=TierEstimate(
            tier="low",
            label=TIER_METADATA["low"][0],
            description=TIER_METADATA["low"][1],
            materials=recomputed["low"].materials,
            labor=recomputed["low"].labor,
            totals=recomputed["low"].totals,
            lean_validation=lean_low,
        ),
        medium=TierEstimate(
            tier="medium",
            label=TIER_METADATA["medium"][0],
            description=TIER_METADATA["medium"][1],
            materials=recomputed["medium"].materials,
            labor=recomputed["medium"].labor,
            totals=recomputed["medium"].totals,
            lean_validation=lean_med,
        ),
        high=TierEstimate(
            tier="high",
            label=TIER_METADATA["high"][0],
            description=TIER_METADATA["high"][1],
            materials=recomputed["high"].materials,
            labor=recomputed["high"].labor,
            totals=recomputed["high"].totals,
            lean_validation=lean_high,
        ),
    )

    report_cert = await verify_report_with_lean(
        estimate_id=body.estimate_id,
        building_summary=body.building_summary,
        location=body.location,
        tiers=tiers_payload,
        precomputed_results={"low": lean_low, "medium": lean_med, "high": lean_high},
        settings=cfg,
    )

    benchmark_comp = evaluate_benchmark_alignment(
        location=body.location,
        conditioned_sqft=body.building_summary.conditioned_sqft,
        totals_low=tiers_payload.low.totals,
        totals_med=tiers_payload.medium.totals,
        totals_high=tiers_payload.high.totals,
        materials_low=tiers_payload.low.materials,
        materials_med=tiers_payload.medium.materials,
        materials_high=tiers_payload.high.materials,
        labor_low=tiers_payload.low.labor,
        labor_med=tiers_payload.medium.labor,
        labor_high=tiers_payload.high.labor,
        project_mode=body.building_summary.project_mode,
        renovation_scope=body.building_summary.renovation_scope,
    )

    rl_updates_applied = 0
    if body.teach_rl and rl_corrections and cfg.enable_continuous_rl:
        try:
            fb_items = [RLFeedbackItem(**c) for c in rl_corrections]
            fb = get_rl_engine(cfg).apply_user_feedback(
                estimate_id=body.estimate_id,
                rating=None,
                extraction_note="",
                price_corrections=fb_items,
                baseline_resolver=resolve_static_baseline_cents,
            )
            rl_updates_applied = int(fb.pricing_updates_applied)
        except Exception:
            rl_updates_applied = 0

    active_res = getattr(tiers_payload, body.active_tier)
    recalc_response = EstimateRecalculateResponse(
        estimate_id=body.estimate_id,
        active_tier=body.active_tier,
        tiers=tiers_payload,
        materials=active_res.materials,
        labor=active_res.labor,
        totals=active_res.totals,
        lean_validation=active_res.lean_validation,
        report_certificate=report_cert,
        benchmark_comparison=benchmark_comp,
        overrides_applied=overrides_applied,
        rl_updates_applied=rl_updates_applied,
    )
    try:
        get_store(cfg).update_estimate_recalculation(
            body.estimate_id,
            recalc_response.model_dump(),
            building_summary=body.building_summary.model_dump(),
            location=body.location.model_dump(),
        )
    except Exception:
        pass
    return recalc_response


@app.post("/api/estimate/chat", response_model=EstimateChatResponse)
async def chat_edit_estimate_endpoint(
    body: EstimateChatRequest,
    cfg: Settings = Depends(get_settings),
):
    """Natural-language chat editor: add/update/remove materials & labor, adjust overhead or
    renovation scope, answer questions about the plan, and re-prove all 3 tiers in Lean 4."""
    try:
        chat_res = await process_estimate_chat(body, cfg=cfg)
    except ValueError as exc:
        return JSONResponse(
            status_code=422,
            content={"error": "CHAT_EDIT_VALIDATION_FAILED", "message": str(exc)},
        )

    if chat_res.mutated:
        try:
            get_store(cfg).update_estimate_recalculation(
                body.estimate_id,
                chat_res.model_dump(),
                building_summary=chat_res.building_summary.model_dump(),
                location=body.location.model_dump(),
            )
        except Exception:
            pass
    return chat_res


@app.post("/api/estimate", response_model=EstimateResponse)
async def estimate_build_cost(
    diagram: UploadFile = File(...),
    location: str = Form(""),
    ai_provider: str = Form("ollama"),
    ai_api_key: str = Form(""),
    ai_model: str = Form(""),
    ai_base_url: str = Form(""),
    auto_pull_ollama: bool = Form(True),
    overhead_bps: int = Form(1500),
    allow_live_pricing: bool = Form(True),
    use_diagram_address: bool = Form(True),
    reconcile_full_takeoff: bool = Form(True),
    display_currency: str = Form("AUTO"),
    project_mode: str = Form("auto"),
    renovation_scope: str = Form("auto"),
    addition_sqft: str = Form(""),
    renovation_rooms: str = Form(""),
    structure_type: str = Form("auto"),
    rebar_spec: str = Form("auto"),
    ceiling_type: str = Form("auto"),
    roofing_type: str = Form("auto"),
    doors_type: str = Form("auto"),
    windows_type: str = Form("auto"),
    plumbing_type: str = Form("auto"),
    electrical_type: str = Form("auto"),
    permit_scope: str = Form("auto"),
    debris_scope: str = Form("auto"),
    override_area: str = Form(""),
    override_area_unit: str = Form("sq_ft"),
    override_stories: str = Form(""),
    bls_api_key: str = Form(""),
    fred_api_key: str = Form(""),
    census_api_key: str = Form(""),
    google_cse_api_key: str = Form(""),
    google_cse_cx: str = Form(""),
    geoapify_api_key: str = Form(""),
    opencage_api_key: str = Form(""),
    exchangerate_api_key: str = Form(""),
    serpapi_api_key: str = Form(""),
    serper_api_key: str = Form(""),
    brave_search_api_key: str = Form(""),
    tavily_api_key: str = Form(""),
    exa_api_key: str = Form(""),
    onebuild_api_key: str = Form(""),
    cfg: Settings = Depends(get_settings),
):
    # Apply optional per-request free/paid pricing, geocoding, FX & market API keys in memory ONLY
    pricing_key_updates: dict[str, str] = {}
    for field_name, raw_val in (
        ("bls_api_key", bls_api_key),
        ("fred_api_key", fred_api_key),
        ("census_api_key", census_api_key),
        ("google_cse_api_key", google_cse_api_key),
        ("google_cse_cx", google_cse_cx),
        ("geoapify_api_key", geoapify_api_key),
        ("opencage_api_key", opencage_api_key),
        ("exchangerate_api_key", exchangerate_api_key),
        ("serpapi_api_key", serpapi_api_key),
        ("serper_api_key", serper_api_key),
        ("brave_search_api_key", brave_search_api_key),
        ("tavily_api_key", tavily_api_key),
        ("exa_api_key", exa_api_key),
        ("onebuild_api_key", onebuild_api_key),
    ):
        cleaned_key = (raw_val or "").strip()
        if cleaned_key:
            pricing_key_updates[field_name] = cleaned_key
    effective_cfg = cfg.model_copy(update=pricing_key_updates) if pricing_key_updates else cfg
    t_total_start = time.monotonic()
    t_diag_start = time.monotonic()
    try:
        raw_bytes = await diagram.read()
        loaded_diagram = await run_in_io_pool(load_diagram_bytes, diagram.filename or "diagram.png", raw_bytes)
    except DiagramLoaderError as exc:
        return JSONResponse(
            status_code=exc.status_code,
            content={"error": exc.error_code, "message": exc.message},
        )
    diagram_ms = int(round((time.monotonic() - t_diag_start) * 1000))

    # Resolve blueprint-detected residential address (if present on PDF title block)
    detected_addr = loaded_diagram.detected_address
    address_auto_applied = _should_auto_apply_plan_address(location, detected_addr, use_diagram_address)
    effective_location_query = (
        detected_addr
        if address_auto_applied and detected_addr
        else (location.strip() or detected_addr or "Austin, TX, USA")
    )

    parsed_area: Optional[float] = None
    if override_area.strip():
        try:
            val = float(override_area.strip())
            if val > 0:
                parsed_area = val
        except ValueError:
            pass

    parsed_stories: Optional[int] = None
    if override_stories.strip():
        try:
            sval = int(override_stories.strip())
            if 1 <= sval <= 20:
                parsed_stories = sval
        except ValueError:
            pass

    parsed_addition_sqft: Optional[float] = None
    if addition_sqft.strip():
        try:
            aval = float(addition_sqft.strip())
            if aval > 0:
                parsed_addition_sqft = aval
        except ValueError:
            pass

    try:
        build_spec = BuildSpecOptions(
            display_currency=(display_currency or "AUTO").strip().upper() or "AUTO",
            project_mode=project_mode or "auto",  # type: ignore[arg-type]
            renovation_scope=renovation_scope or "auto",  # type: ignore[arg-type]
            addition_sqft=parsed_addition_sqft,
            renovation_rooms=(renovation_rooms or "").strip(),
            structure_type=structure_type or "auto",  # type: ignore[arg-type]
            rebar_spec=rebar_spec or "auto",  # type: ignore[arg-type]
            ceiling_type=ceiling_type or "auto",  # type: ignore[arg-type]
            roofing_type=roofing_type or "auto",  # type: ignore[arg-type]
            doors_type=doors_type or "auto",  # type: ignore[arg-type]
            windows_type=windows_type or "auto",  # type: ignore[arg-type]
            plumbing_type=plumbing_type or "auto",  # type: ignore[arg-type]
            electrical_type=electrical_type or "auto",  # type: ignore[arg-type]
            permit_scope=permit_scope or "auto",  # type: ignore[arg-type]
            debris_scope=debris_scope or "auto",  # type: ignore[arg-type]
            override_area=parsed_area,
            override_area_unit="sq_m" if override_area_unit == "sq_m" else "sq_ft",
            override_stories=parsed_stories,
        )
    except Exception:
        build_spec = BuildSpecOptions(display_currency=(display_currency or "AUTO").strip().upper() or "AUTO")

    # Auto-install & start local Ollama if missing on this machine
    effective_provider = (ai_provider or cfg.paid_ai_provider or "ollama").strip().lower()
    if effective_provider == "ollama" and auto_pull_ollama and not ai_base_url.strip():
        parsed_ollama = urlparse(cfg.ollama_base_url)
        if parsed_ollama.hostname in ("127.0.0.1", "localhost", "::1") and parsed_ollama.port in (None, 11434):
            if not await check_ollama_reachable(settings=cfg):
                await ensure_ollama_service_running(
                    settings=cfg,
                    auto_install=True,
                    auto_start=True,
                )

    # Continuous RL: select UCB1 extraction policy + learned experience-replay lessons
    rl_engine = get_rl_engine(cfg) if cfg.enable_continuous_rl else None
    rl_policy = (
        rl_engine.select_extraction_policy(
            page_count=loaded_diagram.page_count,
            structure_type=build_spec.structure_type,
        )
        if rl_engine is not None
        else None
    )

    # Run AI diagram extraction, property geocoding/FX, and BLS warm-up concurrently
    async def _timed_ai():
        t0 = time.monotonic()
        res = await extract_diagram_components(
            diagram=loaded_diagram,
            ai_provider=ai_provider,
            ai_api_key=ai_api_key,
            ai_model=ai_model,
            ai_base_url=ai_base_url,
            auto_pull_ollama=auto_pull_ollama,
            build_spec=build_spec,
            rl_prompt_addendum=(rl_policy.prompt_addendum if rl_policy else ""),
            settings=cfg,
        )
        return res, int(round((time.monotonic() - t0) * 1000))

    async def _timed_geo():
        t0 = time.monotonic()
        res = await geocode_location(
            effective_location_query,
            display_currency=build_spec.display_currency,
            settings=effective_cfg,
            allow_live_network=allow_live_pricing,
        )
        return res, int(round((time.monotonic() - t0) * 1000))

    async def _warm_bls():
        if allow_live_pricing:
            await fetch_bls_series(settings=effective_cfg, use_cache=True)

    try:
        (extraction, ai_ms), (loc_result, geocode_ms), _ = await asyncio.gather(
            _timed_ai(),
            _timed_geo(),
            _warm_bls(),
        )
    except AIProviderError as exc:
        return JSONResponse(
            status_code=exc.status_code,
            content={"error": exc.error_code, "message": exc.message},
        )

    # If Vision AI detected a residential street address on a raster image (where PDF text wasn't present), use it!
    ai_detected_addr = extraction.data.building_summary.detected_address
    if not detected_addr and ai_detected_addr:
        cleaned_ai_addr = extract_residential_address_from_text(ai_detected_addr) or ai_detected_addr.strip()
        if len(cleaned_ai_addr) >= 8:
            detected_addr = cleaned_ai_addr
            if _should_auto_apply_plan_address(location, detected_addr, use_diagram_address):
                address_auto_applied = True
                t_regeo = time.monotonic()
                loc_result = await geocode_location(
                    detected_addr,
                    display_currency=build_spec.display_currency,
                    settings=effective_cfg,
                    allow_live_network=allow_live_pricing,
                )
                geocode_ms += int(round((time.monotonic() - t_regeo) * 1000))

    # Lookup 2026 regional benchmark profile (gives jurisdiction rules like mandatory NFPA 13D sprinkler in MD/CA/DC)
    regional_bench = lookup_location_benchmark(loc_result)

    synthesized_data, applied_spec = apply_build_spec_to_extraction(
        extraction.data,
        build_spec,
        loc_result,
        reconcile_full_takeoff=reconcile_full_takeoff,
        permit_specs=loaded_diagram.permit_specs,
        mandatory_fire_sprinkler=regional_bench.mandatory_fire_sprinkler,
    )

    t_price_start = time.monotonic()
    priced_materials, priced_labor = await price_components_and_labor(
        components=synthesized_data.components,
        labor_hints=synthesized_data.labor_hints,
        allow_live_pricing=allow_live_pricing,
        settings=effective_cfg,
        location=loc_result,
        ai_provider=extraction.provider_used.provider,
        search_model=extraction.provider_used.search_model or extraction.provider_used.reasoning_model,
        ai_api_key=ai_api_key,
        ai_base_url=ai_base_url,
    )
    pricing_ms = int(round((time.monotonic() - t_price_start) * 1000))

    bs_dict = synthesized_data.building_summary.model_dump()
    if detected_addr and not bs_dict.get("detected_address"):
        bs_dict["detected_address"] = detected_addr
    building_summary = BuildingSummary(**bs_dict)

    tiered_calcs = build_tiered_estimates(
        building_summary=building_summary,
        location=loc_result,
        priced_materials=priced_materials,
        priced_labor=priced_labor,
        overhead_bps=overhead_bps,
    )

    # Parallel Lean 4 formal verification across all 3 tiers + Architectural Room Coding on the enhanced plan!
    async def _run_room_coding():
        if loaded_diagram.preview_image is None:
            return [], None
        schedule = await run_in_io_pool(
            build_room_schedule,
            raw_rooms=building_summary.rooms,
            conditioned_sqft=building_summary.conditioned_sqft,
            stories=building_summary.stories,
            diagram_image=loaded_diagram.preview_image,
        )
        annotated_url = await run_in_io_pool(
            annotate_diagram_with_room_codes,
            loaded_diagram.preview_image,
            schedule,
        )
        return schedule, annotated_url

    t_lean_start = time.monotonic()
    lean_low, lean_med, lean_high, (room_schedule, annotated_preview_url) = await asyncio.gather(
        validate_with_lean(tiered_calcs["low"].lean_input, settings=cfg),
        validate_with_lean(tiered_calcs["medium"].lean_input, settings=cfg),
        validate_with_lean(tiered_calcs["high"].lean_input, settings=cfg),
        _run_room_coding(),
    )
    lean_ms = int(round((time.monotonic() - t_lean_start) * 1000))

    for tier_name, lean_res in (("medium", lean_med), ("low", lean_low), ("high", lean_high)):
        if not lean_res.valid:
            return JSONResponse(
                status_code=422,
                content={
                    "error": "LEAN_VALIDATION_FAILED",
                    "message": f"Lean 4 formal validation rejected the {tier_name}-tier components or cost arithmetic.",
                    "lean_validation": lean_res.model_dump(),
                },
            )

    estimate_id = str(uuid.uuid4())
    computed = tiered_calcs["medium"]
    tiers_payload = EstimateTiers(
        low=TierEstimate(
            tier="low",
            label=TIER_METADATA["low"][0],
            description=TIER_METADATA["low"][1],
            materials=tiered_calcs["low"].materials,
            labor=tiered_calcs["low"].labor,
            totals=tiered_calcs["low"].totals,
            lean_validation=lean_low,
        ),
        medium=TierEstimate(
            tier="medium",
            label=TIER_METADATA["medium"][0],
            description=TIER_METADATA["medium"][1],
            materials=tiered_calcs["medium"].materials,
            labor=tiered_calcs["medium"].labor,
            totals=tiered_calcs["medium"].totals,
            lean_validation=lean_med,
        ),
        high=TierEstimate(
            tier="high",
            label=TIER_METADATA["high"][0],
            description=TIER_METADATA["high"][1],
            materials=tiered_calcs["high"].materials,
            labor=tiered_calcs["high"].labor,
            totals=tiered_calcs["high"].totals,
            lean_validation=lean_high,
        ),
    )

    report_cert = await verify_report_with_lean(
        estimate_id=estimate_id,
        building_summary=building_summary,
        location=loc_result,
        tiers=tiers_payload,
        precomputed_results={"low": lean_low, "medium": lean_med, "high": lean_high},
        settings=cfg,
    )

    # Evaluate 2026 Regional Benchmark & 5-Phase Trade Alignment
    permit_drivers = list(loaded_diagram.permit_specs.detected_drivers) if loaded_diagram.permit_specs else []
    if regional_bench.mandatory_fire_sprinkler and not any("nfpa 13d" in d.lower() for d in permit_drivers):
        permit_drivers.append("Jurisdiction-Mandated NFPA 13D Residential Fire Sprinkler System")

    benchmark_comp = evaluate_benchmark_alignment(
        location=loc_result,
        conditioned_sqft=building_summary.conditioned_sqft,
        totals_low=tiers_payload.low.totals,
        totals_med=tiers_payload.medium.totals,
        totals_high=tiers_payload.high.totals,
        materials_low=tiers_payload.low.materials,
        materials_med=tiers_payload.medium.materials,
        materials_high=tiers_payload.high.materials,
        labor_low=tiers_payload.low.labor,
        labor_med=tiers_payload.medium.labor,
        labor_high=tiers_payload.high.labor,
        detected_permit_drivers=permit_drivers,
        project_mode=building_summary.project_mode,
        renovation_scope=building_summary.renovation_scope,
    )

    # Continuous RL: commit trajectory, update UCB1 extraction arm & TD(0) online pricing policy
    rl_step = None
    if rl_engine is not None and rl_policy is not None:
        live_observations = [
            {
                "category": pm.category,
                "unit": pm.unit,
                "static_baseline_cents": pm.static_baseline_cents or pm.base_unit_cost_cents,
                "observed_unit_cents": pm.base_unit_cost_cents,
                "observed_low_cents": pm.low_unit_cost_cents,
                "observed_high_cents": pm.high_unit_cost_cents,
                "source": pm.pricing_source,
            }
            for pm in priced_materials
            if pm.pricing_source in ("live_web", "live_api")
        ]
        rl_step = rl_engine.record_estimate_episode(
            estimate_id=estimate_id,
            diagram_filename=loaded_diagram.filename,
            diagram_format=loaded_diagram.format,
            page_count=loaded_diagram.page_count,
            selected_page=loaded_diagram.selected_page,
            country_code=loc_result.country_code,
            currency_code=loc_result.currency_code,
            provider=extraction.provider_used.provider,
            vision_model=extraction.provider_used.vision_model,
            reasoning_model=extraction.provider_used.reasoning_model,
            policy=rl_policy,
            repair_retries=extraction.repair_retries,
            conditioned_sqft=building_summary.conditioned_sqft,
            materials=[m.model_dump() for m in computed.materials],
            labor=[l.model_dump() for l in computed.labor],
            pricing_observations=live_observations,
            lean_all_valid=bool(report_cert.verified),
            grand_total_usd=computed.totals.grand_total_usd,
            benchmark_in_range=benchmark_comp.in_benchmark_range,
        )

    total_ms = int(round((time.monotonic() - t_total_start) * 1000))
    workers = get_worker_counts()

    response_obj = EstimateResponse(
        estimate_id=estimate_id,
        diagram=DiagramInfo(
            filename=loaded_diagram.filename,
            format=loaded_diagram.format,
            page_count=loaded_diagram.page_count,
            selected_page=loaded_diagram.selected_page,
            preview_data_url=loaded_diagram.preview_data_url,
            annotated_preview_data_url=annotated_preview_url,
            image_quality=loaded_diagram.image_quality,
            detected_address=detected_addr,
            address_auto_applied=address_auto_applied,
            permit_specs=loaded_diagram.permit_specs,
            room_schedule=room_schedule,
        ),
        ai_provider_used=extraction.provider_used,
        building_summary=building_summary,
        location=loc_result,
        materials=computed.materials,
        labor=computed.labor,
        totals=computed.totals,
        pricing_summary=computed.pricing_summary,
        lean_validation=lean_med,
        tiers=tiers_payload,
        build_spec_applied=applied_spec,
        report_certificate=report_cert,
        timing=PipelineTimingInfo(
            diagram_ms=diagram_ms,
            ai_ms=ai_ms,
            geocode_ms=geocode_ms,
            pricing_ms=pricing_ms,
            lean_ms=lean_ms,
            total_ms=total_ms,
            process_workers=workers["process_workers"],
            parallel_mode="multiprocess",
        ),
        rl_step=rl_step,
        benchmark_comparison=benchmark_comp,
    )
    try:
        get_store(cfg).save_estimate(response_obj.model_dump(), active_tier="medium", overrides_applied=0)
    except Exception:
        pass
    return response_obj
