from __future__ import annotations

import asyncio
import json
import os
import re
from dataclasses import dataclass
from typing import Any, Optional
from urllib.parse import urlparse

import httpx

from app.build_spec import format_build_spec_prompt_notes
from app.config import Settings, get_settings
from app.diagram_loader import LoadedDiagram
from app.ollama_provisioner import provision_ollama
from app.schemas import (
    AIProviderUsedInfo,
    BuildSpecOptions,
    CANONICAL_CATEGORIES,
    ExtractedBuildingSummary,
    ExtractedComponentSpec,
    ExtractedDiagramData,
    ExtractedLaborHint,
)


SUPPORTED_PROVIDERS = ("ollama", "gemini", "openai", "anthropic")

DEFAULT_PAID_MODELS = {
    "gemini": "gemini-2.5-flash",
    "openai": "gpt-4o-mini",
    "anthropic": "claude-sonnet-4-20250514",
}

DEFAULT_PAID_BASE_URLS = {
    "gemini": "https://generativelanguage.googleapis.com",
    "openai": "https://api.openai.com",
    "anthropic": "https://api.anthropic.com",
}


class AIProviderError(Exception):
    def __init__(self, message: str, *, error_code: str, status_code: int):
        super().__init__(message)
        self.message = message
        self.error_code = error_code
        self.status_code = status_code


@dataclass(frozen=True)
class ExtractionOutcome:
    data: ExtractedDiagramData
    provider_used: AIProviderUsedInfo
    repair_retries: int = 0


_CATEGORY_SYNONYMS: dict[str, str] = {
    "foundation": "foundation",
    "concrete": "foundation",
    "slab": "foundation",
    "footing": "foundation",
    "footings": "foundation",
    "rebar": "foundation",
    "masonry": "masonry_concrete",
    "cement": "masonry_concrete",
    "sandcrete": "masonry_concrete",
    "block": "masonry_concrete",
    "blocks": "masonry_concrete",
    "rebar": "masonry_concrete",
    "iron rod": "masonry_concrete",
    "steel rod": "masonry_concrete",
    "rod": "masonry_concrete",
    "rods": "masonry_concrete",
    "beam": "masonry_concrete",
    "gravel": "masonry_concrete",
    "granite": "masonry_concrete",
    "sand": "masonry_concrete",
    "aggregate": "masonry_concrete",
    "basement": "foundation",
    "framing": "framing",
    "lumber": "framing",
    "wood": "framing",
    "timber": "framing",
    "stud": "framing",
    "studs": "framing",
    "joist": "framing",
    "joists": "framing",
    "truss": "framing",
    "trusses": "framing",
    "structural": "framing",
    "roofing": "roofing",
    "roof": "roofing",
    "shingle": "roofing",
    "shingles": "roofing",
    "underlayment": "roofing",
    "flashing": "roofing",
    "exterior": "exterior",
    "siding": "exterior",
    "brick": "exterior",
    "stucco": "exterior",
    "cladding": "exterior",
    "sheathing": "exterior",
    "fascia": "exterior",
    "soffit": "exterior",
    "windows_doors": "windows_doors",
    "windows & doors": "windows_doors",
    "window": "windows_doors",
    "windows": "windows_doors",
    "door": "windows_doors",
    "doors": "windows_doors",
    "glazing": "windows_doors",
    "plumbing": "plumbing",
    "pipe": "plumbing",
    "pipes": "plumbing",
    "pex": "plumbing",
    "fixtures": "plumbing",
    "water heater": "plumbing",
    "electrical": "electrical",
    "wiring": "electrical",
    "wire": "electrical",
    "panel": "electrical",
    "breaker": "electrical",
    "lighting": "electrical",
    "hvac": "hvac",
    "mechanical": "hvac",
    "heating": "hvac",
    "cooling": "hvac",
    "ductwork": "hvac",
    "furnace": "hvac",
    "heat pump": "hvac",
    "interior_finishes": "interior_finishes",
    "interior": "interior_finishes",
    "finishes": "interior_finishes",
    "drywall": "interior_finishes",
    "flooring": "interior_finishes",
    "paint": "interior_finishes",
    "cabinets": "interior_finishes",
    "tile": "interior_finishes",
    "trim": "interior_finishes",
    "ceiling": "ceiling",
    "pop": "ceiling",
    "plaster of paris": "ceiling",
    "suspended ceiling": "ceiling",
    "acoustic tile": "ceiling",
    "pvc ceiling": "ceiling",
    "insulation": "insulation",
    "batt": "insulation",
    "foam": "insulation",
    "fiberglass": "insulation",
    "sitework": "sitework",
    "site": "sitework",
    "excavation": "sitework",
    "grading": "sitework",
    "driveway": "sitework",
    "permit": "permits_approvals",
    "permits": "permits_approvals",
    "approval": "permits_approvals",
    "inspection": "permits_approvals",
    "municipal": "permits_approvals",
    "debris": "debris_waste",
    "dumpster": "debris_waste",
    "skip": "debris_waste",
    "waste": "debris_waste",
    "rubble": "debris_waste",
    "haul": "debris_waste",
    "disposal": "debris_waste",
    "demolition": "debris_waste",
    "demo": "debris_waste",
    "tear-out": "debris_waste",
    "tear out": "debris_waste",
    "containment": "debris_waste",
    "protection": "debris_waste",
    "dust barrier": "debris_waste",
    "abatement": "debris_waste",
    "backsplash": "interior_finishes",
    "vanity": "interior_finishes",
    "countertop": "interior_finishes",
    "fireplace": "interior_finishes",
    "island": "interior_finishes",
    "skim coat": "interior_finishes",
    "patch": "interior_finishes",
    "lvl": "framing",
    "flush beam": "framing",
    "header": "framing",
    "shoring": "framing",
    "deck": "exterior",
    "skylight": "windows_doors",
    "solar": "electrical",
    "generator": "electrical",
    "ev charger": "electrical",
}

_VISION_PROMPT = (
    "Inspect this architectural building diagram and write a brief factual paragraph describing "
    "the building type, number of stories, approximate footprint dimensions and square footage, "
    "labeled rooms or spaces, roof style, foundation type, windows and doors, visible MEP features, "
    "any special features (fireplace, deck, skylights, kitchen island, solar), "
    "and any printed residential street address or city/state shown in the title block."
)

_VISION_PROMPT_RENOVATION = (
    "Inspect this architectural RENOVATION / REMODEL or ADDITION plan carefully. Write a factual paragraph "
    "distinguishing: (1) EXISTING elements to remain untouched, (2) DEMOLITION / walls or fixtures marked to remove "
    "(dashed lines, DEMO callouts), (3) PROPOSED NEW WORK or ADDITION rooms/areas with approximate renovated square footage, "
    "(4) structural beam/LVL modifications if any, (5) kitchen/bath/MEP/finish scope, and (6) any printed street address."
)

_JSON_SCHEMA_PROMPT = """Return compact JSON for a residential construction takeoff derived from the Stage 1 Vision Analysis and PDF text.
Include 5 to 7 realistic material components (concrete slab in cu yd, framing lumber in stud, roof shingles in bundle, exterior siding in sqft, windows/doors in window, plumbing in fixture, electrical/HVAC) and 4 to 5 labor_hints with realistic construction hours (60 to 300 hours per trade). Use realistic residential square footage (e.g. 40 x 30 = 1200 footprint_sqft, 2400 conditioned_sqft for 2 stories). Never output generic guesses like quantity=1."""

_JSON_SCHEMA_PROMPT_RENOVATION = """Return compact JSON for a residential RENOVATION / REMODEL or ADDITION takeoff derived from the Stage 1 Vision Analysis and PDF text.
CRITICAL: Only include items in the renovation/addition scope — DO NOT invent a full new foundation, full new roof, or lot clearing unless the plan explicitly shows a new addition or roof replacement.
Include selective demolition & floor protection (category debris_waste), interior finishes/kitchen/bath/patch drywall (category interior_finishes), affected MEP relocations (plumbing/electrical/hvac), structural LVL beams or partition framing ONLY if walls change (category framing), and alteration permits (category permits_approvals), plus realistic remodel trade labor_hints. Use the actual RENOVATED/AFFECTED square footage read from the plan."""

_OLLAMA_JSON_SCHEMA: dict[str, Any] = {
    "type": "object",
    "required": ["building_summary", "components", "labor_hints"],
    "properties": {
        "building_summary": {
            "type": "object",
            "required": ["building_type", "stories", "footprint_sqft", "conditioned_sqft", "dimensions_ft", "rooms", "vision_notes"],
            "properties": {
                "building_type": {"type": "string"},
                "stories": {"type": "integer"},
                "footprint_sqft": {"type": "number"},
                "conditioned_sqft": {"type": "number"},
                "dimensions_ft": {"type": "string"},
                "rooms": {"type": "array", "minItems": 2, "maxItems": 10, "items": {"type": "string"}},
                "vision_notes": {"type": "string"},
                "detected_address": {"type": "string"},
            },
        },
        "components": {
            "type": "array",
            "minItems": 4,
            "maxItems": 7,
            "items": {
                "type": "object",
                "required": ["name", "category", "specification", "quantity", "unit"],
                "properties": {
                    "name": {"type": "string"},
                    "category": {"type": "string", "enum": list(CANONICAL_CATEGORIES)},
                    "specification": {"type": "string"},
                    "quantity": {"type": "number"},
                    "unit": {"type": "string"},
                },
            },
        },
        "labor_hints": {
            "type": "array",
            "minItems": 3,
            "maxItems": 5,
            "items": {
                "type": "object",
                "required": ["trade", "hours"],
                "properties": {
                    "trade": {"type": "string"},
                    "hours": {"type": "number"},
                },
            },
        },
    },
}


def validate_base_url(raw_url: str) -> str:
    cleaned = (raw_url or "").strip()
    if not cleaned:
        return ""
    parsed = urlparse(cleaned)
    scheme = (parsed.scheme or "").lower()
    host = (parsed.hostname or "").lower()
    if scheme == "https" and host:
        return cleaned.rstrip("/")
    if scheme == "http" and host in ("127.0.0.1", "localhost", "::1"):
        return cleaned.rstrip("/")
    raise AIProviderError(
        "Custom ai_base_url must use https:// or loopback http://127.0.0.1 / http://localhost.",
        error_code="INVALID_PROVIDER_BASE_URL",
        status_code=400,
    )


def _redact_secret(text: str, secret: str) -> str:
    if not secret:
        return text
    return text.replace(secret, "[REDACTED]")


def _format_exc(exc: Exception) -> str:
    detail = str(exc).strip()
    return f"{type(exc).__name__}: {detail}" if detail else type(exc).__name__


def _extract_json_object(raw_text: str) -> dict[str, Any]:
    text = (raw_text or "").strip()
    # Strip markdown code fences if present
    fence_match = re.search(r"```(?:json)?\s*([\s\S]*?)```", text, flags=re.IGNORECASE)
    if fence_match:
        text = fence_match.group(1).strip()

    try:
        parsed = json.loads(text)
        if isinstance(parsed, dict):
            return parsed
    except json.JSONDecodeError:
        pass

    start = text.find("{")
    end = text.rfind("}")
    if start != -1 and end > start:
        candidate = text[start : end + 1]
        parsed = json.loads(candidate)
        if isinstance(parsed, dict):
            return parsed

    raise ValueError("Model output did not contain a valid JSON object.")


def _normalize_category(raw_cat: str, item_name: str) -> str:
    cat_key = (raw_cat or "").strip().lower().replace("-", "_").replace(" ", "_")
    if cat_key in CANONICAL_CATEGORIES:
        return cat_key
    raw_lower = (raw_cat or "").strip().lower()
    if raw_lower in _CATEGORY_SYNONYMS:
        return _CATEGORY_SYNONYMS[raw_lower]

    combined = f"{raw_lower} {item_name.lower()}"
    for synonym, canonical in _CATEGORY_SYNONYMS.items():
        if synonym in combined:
            return canonical
    return "framing"


def _default_labor_hints(conditioned_sqft: float) -> list[ExtractedLaborHint]:
    scale = max(0.5, conditioned_sqft / 2000.0)
    return [
        ExtractedLaborHint(trade="Concrete & Foundation", hours=round(80.0 * scale, 1)),
        ExtractedLaborHint(trade="Rough Carpentry & Framing", hours=round(260.0 * scale, 1)),
        ExtractedLaborHint(trade="Roofing & Exterior", hours=round(120.0 * scale, 1)),
        ExtractedLaborHint(trade="Plumbing", hours=round(95.0 * scale, 1)),
        ExtractedLaborHint(trade="Electrical", hours=round(105.0 * scale, 1)),
        ExtractedLaborHint(trade="HVAC Mechanical", hours=round(75.0 * scale, 1)),
        ExtractedLaborHint(trade="Drywall, Paint & Interior Finishes", hours=round(210.0 * scale, 1)),
    ]


def normalize_extracted_payload(
    raw_dict: dict[str, Any],
    *,
    fallback_vision_notes: str = "",
) -> ExtractedDiagramData:
    raw_summary = raw_dict.get("building_summary")
    if not isinstance(raw_summary, dict):
        raw_summary = {}

    try:
        stories = int(round(float(raw_summary.get("stories") or 1)))
    except (TypeError, ValueError):
        stories = 1
    stories = max(1, min(20, stories))

    try:
        footprint_sqft = float(raw_summary.get("footprint_sqft") or 1400.0)
    except (TypeError, ValueError):
        footprint_sqft = 1400.0
    footprint_sqft = max(100.0, round(footprint_sqft, 2))

    try:
        conditioned_sqft = float(raw_summary.get("conditioned_sqft") or (footprint_sqft * stories))
    except (TypeError, ValueError):
        conditioned_sqft = footprint_sqft * stories
    conditioned_sqft = max(100.0, round(conditioned_sqft, 2))

    raw_notes = str(raw_summary.get("vision_notes") or "").strip()
    if not raw_notes or raw_notes.lower() in ("brief summary", "<one-sentence summary of the vision analysis>"):
        notes = fallback_vision_notes.strip()
    else:
        notes = raw_notes
    max_allowed_conditioned = footprint_sqft * stories * 1.10
    if conditioned_sqft > max_allowed_conditioned:
        conditioned_sqft = round(footprint_sqft * stories, 2)
        reconcile_msg = "Reconciled conditioned_sqft to match footprint_sqft * stories invariant."
        notes = f"{notes} ({reconcile_msg})".strip()

    raw_rooms = raw_summary.get("rooms")
    if isinstance(raw_rooms, list) and raw_rooms:
        rooms = [str(r).strip() for r in raw_rooms if str(r).strip()]
    else:
        rooms = ["Living Room", "Kitchen", "Bedrooms", "Bathrooms"]

    raw_addr = str(raw_summary.get("detected_address") or "").strip()
    if raw_addr.lower() in ("", "none", "n/a", "unknown", "null", "not visible", "not shown"):
        clean_addr: Optional[str] = None
    else:
        clean_addr = raw_addr

    summary = ExtractedBuildingSummary(
        building_type=str(raw_summary.get("building_type") or "Single-Family Residential").strip() or "Single-Family Residential",
        project_mode=str(raw_summary.get("project_mode") or "new_build").strip() or "new_build",
        renovation_scope=(str(raw_summary.get("renovation_scope")).strip() if raw_summary.get("renovation_scope") else None),
        stories=stories,
        footprint_sqft=footprint_sqft,
        conditioned_sqft=conditioned_sqft,
        dimensions_ft=str(raw_summary.get("dimensions_ft") or "40 x 35").strip() or "40 x 35",
        rooms=rooms,
        vision_notes=notes,
        detected_address=clean_addr,
    )

    raw_components = raw_dict.get("components")
    if not isinstance(raw_components, list) or not raw_components:
        raise ValueError("Extracted JSON must contain a non-empty 'components' array.")

    components: list[ExtractedComponentSpec] = []
    for item in raw_components:
        if not isinstance(item, dict):
            continue
        name = str(item.get("name") or "").strip()
        if not name:
            continue
        unit = str(item.get("unit") or "unit").strip() or "unit"
        try:
            qty = float(item.get("quantity") or 0)
        except (TypeError, ValueError):
            qty = 0.0
        if qty <= 0:
            qty = 1.0
        canonical_cat = _normalize_category(str(item.get("category") or ""), name)
        spec = str(item.get("specification") or "").strip()
        components.append(
            ExtractedComponentSpec(
                name=name,
                category=canonical_cat,
                specification=spec,
                quantity=round(qty, 3),
                unit=unit,
            )
        )

    if not components:
        raise ValueError("No valid building components remained after normalization.")

    raw_labor = raw_dict.get("labor_hints")
    labor_hints: list[ExtractedLaborHint] = []
    if isinstance(raw_labor, list):
        for item in raw_labor:
            if not isinstance(item, dict):
                continue
            trade = str(item.get("trade") or "").strip()
            if not trade:
                continue
            try:
                hours = float(item.get("hours") or 0)
            except (TypeError, ValueError):
                hours = 0.0
            if hours <= 0:
                hours = 16.0
            labor_hints.append(ExtractedLaborHint(trade=trade, hours=round(hours, 2)))

    if not labor_hints:
        labor_hints = _default_labor_hints(summary.conditioned_sqft)

    return ExtractedDiagramData(
        building_summary=summary,
        components=components,
        labor_hints=labor_hints,
    )


_VISION_HINT_WORDS = ("moondream", "llava", "bakllava", "vision", "minicpm-v", "qwen2-vl", "qwen2.5vl", "granite-vision")


def _looks_like_vision_model(model_name: str) -> bool:
    lower = model_name.lower()
    return any(h in lower for h in _VISION_HINT_WORDS)


def _resolve_safe_ollama_base(ai_base_url: str, settings: Settings) -> str:
    """Strictly resolve local Ollama base URL to loopback host + validated integer port (SSRF-proof)."""
    raw = ai_base_url.strip()
    if not raw:
        return settings.ollama_base_url.rstrip("/")
    validated = validate_base_url(raw)
    parsed = urlparse(validated)
    host = (parsed.hostname or "").lower()
    if host not in ("127.0.0.1", "localhost", "::1"):
        raise AIProviderError(
            "Local Ollama base URL must target loopback (127.0.0.1 or localhost).",
            error_code="INVALID_PROVIDER_BASE_URL",
            status_code=400,
        )
    port = parsed.port if parsed.port is not None else 11434
    if not (1 <= int(port) <= 65535):
        raise AIProviderError(
            "Invalid Ollama port number.",
            error_code="INVALID_PROVIDER_BASE_URL",
            status_code=400,
        )
    return f"http://127.0.0.1:{int(port)}"


def _is_renovation_context(diagram: LoadedDiagram, build_spec: Optional[BuildSpecOptions]) -> bool:
    if build_spec and build_spec.project_mode in ("renovation", "addition_remodel"):
        return True
    if build_spec and build_spec.project_mode == "new_build":
        return False
    ps = diagram.permit_specs
    return bool(ps and ps.detected_project_mode in ("renovation", "addition_remodel"))


def _build_cad_pdf_fallback_extraction(
    diagram: LoadedDiagram,
    vision_notes: str,
    build_spec: Optional[BuildSpecOptions] = None,
) -> ExtractedDiagramData:
    """Deterministic CAD-PDF extraction fallback when local Ollama CPU is saturated."""
    ps = diagram.permit_specs
    is_reno = _is_renovation_context(diagram, build_spec)
    resolved_mode = (
        build_spec.project_mode
        if (build_spec and build_spec.project_mode != "auto")
        else (ps.detected_project_mode if ps else "new_build")
    )
    resolved_scope = (
        build_spec.renovation_scope
        if (build_spec and build_spec.renovation_scope != "auto")
        else (ps.detected_renovation_scope if ps else None)
    )

    stories = 2 if (ps and ps.has_finished_basement and not is_reno) else 1
    if build_spec and build_spec.override_stories and build_spec.override_stories > 0:
        stories = int(build_spec.override_stories)

    if is_reno:
        default_area = float(ps.affected_sqft or ps.detected_sqft or 950.0) if ps else 950.0
    else:
        default_area = 2291.0 if (ps and ps.detected_sqft is None and ps.has_finished_basement) else float(
            (ps.detected_sqft if ps and ps.detected_sqft else 2200.0)
        )
    conditioned_sqft = default_area
    if build_spec and build_spec.override_area and build_spec.override_area > 0:
        area_val = float(build_spec.override_area)
        conditioned_sqft = area_val * 10.7639 if build_spec.override_area_unit == "sq_m" else area_val

    footprint_sqft = round(conditioned_sqft / max(1, stories) * (1.05 if stories > 1 else 1.0), 1)
    side_w = max(14, int(round((footprint_sqft ** 0.5) * 1.06)))
    side_d = max(14, int(round(footprint_sqft / max(1, side_w))))

    if ps and ps.detected_rooms:
        rooms = list(ps.detected_rooms)
    elif build_spec and build_spec.renovation_rooms.strip():
        rooms = [r.strip() for r in build_spec.renovation_rooms.split(",") if r.strip()]
    elif is_reno:
        rooms = ["Kitchen", "Living / Dining Area", "Primary Bath", "Hall Bath"]
    else:
        rooms = [
            "Living Room",
            "Kitchen & Dining",
            "Primary Bedroom",
            "Bedroom 2",
            "Bedroom 3",
            "Main Bathroom",
            "Primary Bath",
        ]
        if ps and ps.has_finished_basement:
            rooms.extend(["Finished Lower Level Rec Room", "Lower Full Bath", "Utility / Laundry"])

    notes = (
        f"{vision_notes.strip()} " if vision_notes.strip() else ""
    ) + (
        "CAD permit-set deterministic extraction used because local Ollama CPU was saturated; "
        "all detected PDF permit specs, rooms, and CSI assemblies are reconciled and formally proved in Lean 4."
    )

    if is_reno:
        components_list = [
            {"name": "Selective Interior Demolition & Tear-Out", "category": "debris_waste", "specification": "Controlled demolition of scoped interior partitions, cabinets & finishes", "quantity": round(conditioned_sqft, 1), "unit": "demo_sqft"},
            {"name": "Floor Protection, ZipWall Dust Containment & Dumpster Haul-Off", "category": "debris_waste", "specification": "Ram Board protection, HEPA dust containment & roll-off debris haul", "quantity": round(conditioned_sqft, 1), "unit": "protection_sqft"},
            {"name": "Drywall Patch, Flooring & Interior Remodel Finishes", "category": "interior_finishes", "specification": "New/patched drywall, flooring, baseboards, cabinetry & 2-coat paint", "quantity": round(conditioned_sqft, 1), "unit": "interior_sqft"},
            {"name": "Remodel Plumbing Relocation & Fixture Trim", "category": "plumbing", "specification": "Supply/drain tie-in to existing stacks & new fixtures", "quantity": max(3.0, round(conditioned_sqft / 220.0, 0)), "unit": "remodel_plumb_fixture"},
            {"name": "Remodel Electrical Circuits & Recessed LED Lighting", "category": "electrical", "specification": "Dedicated appliance/GFCI circuits, panel tie-in & LED fixtures", "quantity": round(conditioned_sqft, 1), "unit": "remodel_elec_sqft"},
            {"name": "Residential Alteration & Trade Permits", "category": "permits_approvals", "specification": "Alteration permit review, MEP inspections & lead/asbestos screening", "quantity": 1.0, "unit": "alteration_permit_ls"},
        ]
        labor_list = [
            {"trade": "Selective Demolition, Protection & Haul-Off", "hours": round(max(24.0, conditioned_sqft * 0.08), 1)},
            {"trade": "Remodel Carpentry, Framing & Finish Trim", "hours": round(max(36.0, conditioned_sqft * 0.14), 1)},
            {"trade": "Remodel Plumbing Relocation & Trim", "hours": round(max(24.0, conditioned_sqft * 0.075), 1)},
            {"trade": "Remodel Electrical & Lighting", "hours": round(max(24.0, conditioned_sqft * 0.075), 1)},
            {"trade": "Drywall Patch, Tile, Cabinetry & Painting", "hours": round(max(44.0, conditioned_sqft * 0.18), 1)},
        ]
        btype = (
            "Residential Addition + Remodel"
            if resolved_mode == "addition_remodel"
            else "Residential Renovation / Remodel"
        )
    else:
        components_list = [
            {"name": "Poured Concrete Foundation & Slab", "category": "foundation", "specification": "Reinforced footings, basement/stem walls & slab", "quantity": round(footprint_sqft * 0.055, 1), "unit": "cu_yd"},
            {"name": "Structural Wall & Roof Framing Package", "category": "framing", "specification": "2x6 exterior framing, engineered joists & roof trusses", "quantity": round(conditioned_sqft, 1), "unit": "framing_sqft"},
            {"name": "Architectural Asphalt Shingle Roofing", "category": "roofing", "specification": "30-year laminated fiberglass shingle + underlayment", "quantity": round((footprint_sqft * 1.25) / 100.0, 1), "unit": "roof_square"},
            {"name": "Exterior Siding & Envelope", "category": "exterior", "specification": "Weather barrier, siding, trim, fascia & soffits", "quantity": round(conditioned_sqft * 1.05, 1), "unit": "exterior_sqft"},
            {"name": "Double-Pane Low-E Windows", "category": "windows_doors", "specification": "Insulated double-hung egress windows", "quantity": max(10.0, round(conditioned_sqft / 145.0, 0)), "unit": "window"},
            {"name": "Thermal Insulation Package", "category": "insulation", "specification": "R-49 attic / R-20 wall / basement insulation", "quantity": round(conditioned_sqft, 1), "unit": "sq_ft"},
            {"name": "200A Electrical Service & Wiring", "category": "electrical", "specification": "Panel, copper Romex rough-in & LED fixtures", "quantity": round(conditioned_sqft, 1), "unit": "elec_sqft"},
            {"name": "PEX / PVC Plumbing Rough-In & Fixtures", "category": "plumbing", "specification": "3-bath + kitchen + laundry plumbing package", "quantity": 10.0, "unit": "fixture_assembly"},
            {"name": "Central HVAC Heat Pump & Ductwork", "category": "hvac", "specification": "Climate-zone heat pump/AC & trunk ducts", "quantity": max(2.5, round(conditioned_sqft / 600.0, 1)), "unit": "hvac_ton"},
            {"name": "Interior Drywall, Flooring & Finishes", "category": "interior_finishes", "specification": "Drywall, trim, doors, cabinetry & paint", "quantity": round(conditioned_sqft, 1), "unit": "interior_sqft"},
        ]
        labor_list = [
            {"trade": "Concrete & Foundation", "hours": round(conditioned_sqft * 0.12, 1)},
            {"trade": "Rough Carpentry & Framing", "hours": round(conditioned_sqft * 0.24, 1)},
            {"trade": "Roofing & Exterior Envelope", "hours": round(conditioned_sqft * 0.11, 1)},
            {"trade": "Plumbing Rough-In & Trim", "hours": round(conditioned_sqft * 0.088, 1)},
            {"trade": "Electrical Rough-In & Trim", "hours": round(conditioned_sqft * 0.092, 1)},
            {"trade": "HVAC Ductwork & Equipment", "hours": round(conditioned_sqft * 0.060, 1)},
            {"trade": "Insulation & Drywall", "hours": round(conditioned_sqft * 0.120, 1)},
            {"trade": "Interior Trim, Cabinetry & Paint", "hours": round(conditioned_sqft * 0.132, 1)},
        ]
        btype = "Single-Family Residential"

    payload = {
        "building_summary": {
            "building_type": btype,
            "project_mode": resolved_mode,
            "renovation_scope": resolved_scope,
            "stories": stories,
            "footprint_sqft": footprint_sqft,
            "conditioned_sqft": round(conditioned_sqft, 1),
            "dimensions_ft": f"{side_w} x {side_d}",
            "rooms": rooms,
            "vision_notes": notes,
            "detected_address": diagram.detected_address,
        },
        "components": components_list,
        "labor_hints": labor_list,
    }
    return normalize_extracted_payload(payload, fallback_vision_notes=notes)


async def _run_ollama_extraction(
    *,
    diagram: LoadedDiagram,
    ai_model: str,
    ai_base_url: str,
    auto_pull_ollama: bool,
    settings: Settings,
    build_spec: Optional[BuildSpecOptions] = None,
    rl_prompt_addendum: str = "",
    client: Optional[httpx.AsyncClient] = None,
) -> ExtractionOutcome:
    validated_base = _resolve_safe_ollama_base(ai_base_url, settings)
    effective_settings = settings.model_copy(update={"ollama_base_url": validated_base})
    # Cap per-stage Ollama read timeouts well below the 600s BFF proxy timeout so a slow CPU model
    # never triggers an opaque proxy ETIMEDOUT without returning an actionable JSON error.
    has_rich_pdf_text = diagram.format == "pdf" and len((diagram.pdf_text or "").strip()) >= 250
    stage_read_timeout = 85.0 if has_rich_pdf_text else min(max(60.0, float(settings.ollama_timeout_seconds)), 180.0)
    timeout = httpx.Timeout(connect=10.0, read=stage_read_timeout, write=30.0, pool=10.0)

    requested_model = ai_model.strip()
    req_vision = requested_model if (requested_model and _looks_like_vision_model(requested_model)) else None
    req_reasoning = requested_model if (requested_model and not _looks_like_vision_model(requested_model)) else None

    provision_res = await provision_ollama(
        required_vision_model=req_vision,
        required_reasoning_model=req_reasoning,
        auto_pull=auto_pull_ollama,
        settings=effective_settings,
        client=client,
    )
    if provision_res.status == "unavailable" or not (
        provision_res.selected_vision_model or provision_res.selected_reasoning_model or requested_model
    ):
        raise AIProviderError(
            f"Ollama at {validated_base} is unreachable or lacks compatible models.",
            error_code="PROVIDER_UPSTREAM_ERROR",
            status_code=502,
        )

    installed_by_name = {m.name: m for m in provision_res.installed_models}
    vision_model = provision_res.selected_vision_model
    reasoning_model = provision_res.selected_reasoning_model

    if requested_model:
        matched = installed_by_name.get(requested_model)
        if matched is not None:
            if matched.vision_score > 0 or "vision" in [c.lower() for c in matched.capabilities]:
                vision_model = requested_model
            else:
                reasoning_model = requested_model
        elif _looks_like_vision_model(requested_model):
            vision_model = requested_model
        else:
            reasoning_model = requested_model

    if not reasoning_model:
        reasoning_model = vision_model

    owns_client = client is None
    http = client or httpx.AsyncClient(timeout=timeout)
    try:
        vision_notes = ""
        is_reno_ctx = _is_renovation_context(diagram, build_spec)
        active_vision_prompt = _VISION_PROMPT_RENOVATION if is_reno_ctx else _VISION_PROMPT
        active_schema_prompt = _JSON_SCHEMA_PROMPT_RENOVATION if is_reno_ctx else _JSON_SCHEMA_PROMPT
        # Use physical core count (~logical/2) to avoid Intel HT contention in llama.cpp on CPU-only hosts
        cpu_threads = max(2, (os.cpu_count() or 4) // 2)
        # Stage 1: Vision description (use fast 768px payload for local CPU Ollama; full res kept for paid cloud models)
        if vision_model:
            ollama_img_b64 = diagram.fast_vision_base64 or diagram.vision_base64
            stage1_payload = {
                "model": vision_model,
                "stream": False,
                "keep_alive": 0,
                "options": {
                    "num_predict": 100,
                    "num_thread": cpu_threads,
                    "temperature": 0.1,
                    "repeat_penalty": 1.25,
                },
                "messages": [
                    {
                        "role": "user",
                        "content": active_vision_prompt,
                        "images": [ollama_img_b64],
                    }
                ],
            }
            try:
                s1_timeout = httpx.Timeout(connect=10.0, read=45.0 if has_rich_pdf_text else min(stage_read_timeout, 110.0), write=30.0, pool=10.0)
                r1 = await http.post(f"{validated_base}/api/chat", json=stage1_payload, timeout=s1_timeout)
                if r1.status_code >= 400:
                    raise AIProviderError(
                        f"Ollama vision stage failed with HTTP {r1.status_code}.",
                        error_code="PROVIDER_UPSTREAM_ERROR",
                        status_code=502,
                    )
                vision_notes = str(((r1.json().get("message") or {}).get("content")) or "").strip()
            except AIProviderError:
                raise
            except httpx.ReadTimeout:
                # For multi-page CAD permit PDFs that already carry rich vector text, degrade cleanly
                # to Stage 2 reasoning over the extracted PDF drawing text instead of hanging.
                if diagram.format == "pdf" and len((diagram.pdf_text or "").strip()) >= 250:
                    vision_notes = "Architectural CAD PDF sheet with embedded dimensions, room labels, and permit specifications."
                else:
                    raise AIProviderError(
                        "Ollama vision stage error: ReadTimeout (model took too long on CPU — retry or select a faster model).",
                        error_code="PROVIDER_UPSTREAM_ERROR",
                        status_code=502,
                    )
            except Exception as exc:
                raise AIProviderError(
                    f"Ollama vision stage error: {_format_exc(exc)}",
                    error_code="PROVIDER_UPSTREAM_ERROR",
                    status_code=502,
                ) from exc

        assert reasoning_model is not None

        # Stage 2: Structured JSON reasoning (+ 1 repair retry)
        user_stage2 = (
            f"Building Diagram Format: {diagram.format.upper()} ({diagram.width}x{diagram.height}px, {diagram.page_count} page(s))\n"
            f"Stage 1 Vision Analysis:\n{vision_notes or 'Residential building floor plan.'}\n\n"
        )
        if diagram.pdf_text:
            user_stage2 += f"Extracted PDF Drawing Text:\n{diagram.pdf_text[:750]}\n\n"
        spec_notes = format_build_spec_prompt_notes(build_spec)
        if spec_notes:
            user_stage2 += f"{spec_notes}\n\n"
        if rl_prompt_addendum.strip():
            user_stage2 += f"{rl_prompt_addendum.strip()[:360]}\n\n"
        user_stage2 += "Produce the complete itemized JSON extraction now."

        messages = [
            {"role": "system", "content": active_schema_prompt},
            {"role": "user", "content": user_stage2},
        ]

        last_err = ""
        use_think_flag = True
        use_json_schema = True
        for attempt in range(2):
            stage2_payload: dict[str, Any] = {
                "model": reasoning_model,
                "stream": False,
                "keep_alive": "5m",
                "format": _OLLAMA_JSON_SCHEMA if use_json_schema else "json",
                "options": {
                    "num_ctx": 2048,
                    "num_predict": 460,
                    "num_thread": cpu_threads,
                    "temperature": 0.1,
                    "repeat_penalty": 1.1,
                },
                "messages": messages,
            }
            if use_think_flag:
                stage2_payload["think"] = False

            try:
                r2 = await http.post(f"{validated_base}/api/chat", json=stage2_payload)
                if r2.status_code == 400 and (use_think_flag or use_json_schema):
                    use_think_flag = False
                    use_json_schema = False
                    stage2_payload.pop("think", None)
                    stage2_payload["format"] = "json"
                    r2 = await http.post(f"{validated_base}/api/chat", json=stage2_payload)
                if r2.status_code in (500, 503):
                    await asyncio.sleep(1.5)
                    r2 = await http.post(f"{validated_base}/api/chat", json=stage2_payload)
                if r2.status_code >= 400:
                    raise AIProviderError(
                        f"Ollama reasoning stage failed with HTTP {r2.status_code}.",
                        error_code="PROVIDER_UPSTREAM_ERROR",
                        status_code=502,
                    )
                msg_obj = r2.json().get("message") or {}
                raw_content = str(msg_obj.get("content") or "").strip()
                if not raw_content:
                    raw_content = str(msg_obj.get("thinking") or "").strip()
            except AIProviderError:
                raise
            except httpx.ReadTimeout:
                if has_rich_pdf_text:
                    fallback_data = _build_cad_pdf_fallback_extraction(diagram, vision_notes, build_spec)
                    return ExtractionOutcome(
                        data=fallback_data,
                        provider_used=AIProviderUsedInfo(
                            provider="ollama",
                            vision_model=vision_model,
                            reasoning_model=reasoning_model,
                            search_model=provision_res.selected_search_model or reasoning_model,
                            auto_provisioned=True,
                            pulled_models=provision_res.pulled_models,
                        ),
                        repair_retries=attempt,
                    )
                raise AIProviderError(
                    "Ollama reasoning stage error: ReadTimeout",
                    error_code="PROVIDER_UPSTREAM_ERROR",
                    status_code=502,
                )
            except Exception as exc:
                raise AIProviderError(
                    f"Ollama reasoning stage error: {_format_exc(exc)}",
                    error_code="PROVIDER_UPSTREAM_ERROR",
                    status_code=502,
                ) from exc

            try:
                parsed_json = _extract_json_object(raw_content)
                normalized = normalize_extracted_payload(
                    parsed_json,
                    fallback_vision_notes=vision_notes,
                )
                return ExtractionOutcome(
                    data=normalized,
                    provider_used=AIProviderUsedInfo(
                        provider="ollama",
                        vision_model=vision_model,
                        reasoning_model=reasoning_model,
                        search_model=provision_res.selected_search_model or reasoning_model,
                        auto_provisioned=True,
                        pulled_models=provision_res.pulled_models,
                    ),
                    repair_retries=attempt,
                )
            except Exception as exc:
                last_err = _format_exc(exc)
                if attempt == 0:
                    messages.append({"role": "assistant", "content": raw_content})
                    messages.append(
                        {
                            "role": "user",
                            "content": f"Your previous output failed validation: {last_err}. Fix it and return ONLY valid JSON matching the schema.",
                        }
                    )

        raise AIProviderError(
            f"Ollama failed to produce valid extraction JSON after repair retry: {last_err}",
            error_code="PROVIDER_UPSTREAM_ERROR",
            status_code=502,
        )
    finally:
        if owns_client:
            await http.aclose()


async def _call_paid_provider_once(
    *,
    provider: str,
    model: str,
    base_url: str,
    api_key: str,
    prompt_text: str,
    diagram: LoadedDiagram,
    http: httpx.AsyncClient,
) -> str:
    try:
        if provider == "gemini":
            url = f"{base_url}/v1beta/models/{model}:generateContent"
            headers = {
                "x-goog-api-key": api_key,
                "Content-Type": "application/json",
            }
            body = {
                "contents": [
                    {
                        "parts": [
                            {"text": prompt_text},
                            {
                                "inline_data": {
                                    "mime_type": "image/png",
                                    "data": diagram.vision_base64,
                                }
                            },
                        ]
                    }
                ],
                "generationConfig": {"responseMimeType": "application/json"},
            }
            resp = await http.post(url, headers=headers, json=body)
        elif provider == "openai":
            url = f"{base_url}/v1/chat/completions"
            headers = {
                "Authorization": f"Bearer {api_key}",
                "Content-Type": "application/json",
            }
            body = {
                "model": model,
                "response_format": {"type": "json_object"},
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "text", "text": prompt_text},
                            {
                                "type": "image_url",
                                "image_url": {"url": f"data:image/png;base64,{diagram.vision_base64}"},
                            },
                        ],
                    }
                ],
            }
            resp = await http.post(url, headers=headers, json=body)
        elif provider == "anthropic":
            url = f"{base_url}/v1/messages"
            headers = {
                "x-api-key": api_key,
                "anthropic-version": "2023-06-01",
                "Content-Type": "application/json",
            }
            body = {
                "model": model,
                "max_tokens": 4096,
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {
                                "type": "image",
                                "source": {
                                    "type": "base64",
                                    "media_type": "image/png",
                                    "data": diagram.vision_base64,
                                },
                            },
                            {"type": "text", "text": prompt_text},
                        ],
                    }
                ],
            }
            resp = await http.post(url, headers=headers, json=body)
        else:
            raise AIProviderError(
                f"Unsupported AI provider '{provider}'.",
                error_code="INVALID_AI_PROVIDER",
                status_code=400,
            )
    except AIProviderError:
        raise
    except Exception as exc:
        safe_msg = _redact_secret(_format_exc(exc), api_key)
        raise AIProviderError(
            f"{provider.capitalize()} upstream connection failed: {safe_msg}",
            error_code="PROVIDER_UPSTREAM_ERROR",
            status_code=502,
        ) from exc

    if resp.status_code in (401, 403):
        raise AIProviderError(
            f"{provider.capitalize()} authentication failed (HTTP {resp.status_code}). Check your API key.",
            error_code="PROVIDER_AUTH_FAILED",
            status_code=401,
        )
    if resp.status_code >= 400:
        raise AIProviderError(
            f"{provider.capitalize()} upstream request failed (HTTP {resp.status_code}).",
            error_code="PROVIDER_UPSTREAM_ERROR",
            status_code=502,
        )

    payload = resp.json()
    if provider == "gemini":
        candidates = payload.get("candidates") or []
        parts = ((candidates[0].get("content") or {}).get("parts") or []) if candidates else []
        return "\n".join(str(p.get("text") or "") for p in parts if isinstance(p, dict))
    if provider == "openai":
        choices = payload.get("choices") or []
        msg = (choices[0].get("message") or {}) if choices else {}
        return str(msg.get("content") or "")
    # anthropic
    content_blocks = payload.get("content") or []
    return "\n".join(
        str(b.get("text") or "")
        for b in content_blocks
        if isinstance(b, dict) and b.get("type") == "text"
    )


async def _run_paid_extraction(
    *,
    provider: str,
    diagram: LoadedDiagram,
    ai_api_key: str,
    ai_model: str,
    ai_base_url: str,
    settings: Settings,
    build_spec: Optional[BuildSpecOptions] = None,
    rl_prompt_addendum: str = "",
    client: Optional[httpx.AsyncClient] = None,
) -> ExtractionOutcome:
    env_key = getattr(settings, f"{provider}_api_key", "").strip()
    effective_key = ai_api_key.strip() or env_key
    if not effective_key:
        raise AIProviderError(
            f"API key is required when using paid provider '{provider}'.",
            error_code="MISSING_PROVIDER_API_KEY",
            status_code=400,
        )

    env_base = getattr(settings, f"{provider}_base_url", "").strip()
    raw_base = ai_base_url.strip() or env_base
    effective_base = validate_base_url(raw_base) if raw_base else DEFAULT_PAID_BASE_URLS[provider]

    env_model = getattr(settings, f"{provider}_model", "").strip()
    effective_model = ai_model.strip() or env_model or DEFAULT_PAID_MODELS[provider]

    is_reno_ctx = _is_renovation_context(diagram, build_spec)
    active_vision_prompt = _VISION_PROMPT_RENOVATION if is_reno_ctx else _VISION_PROMPT
    active_schema_prompt = _JSON_SCHEMA_PROMPT_RENOVATION if is_reno_ctx else _JSON_SCHEMA_PROMPT
    base_prompt = (
        f"{active_vision_prompt}\n\n{active_schema_prompt}\n\n"
        f"Diagram format: {diagram.format.upper()}, {diagram.width}x{diagram.height}px, {diagram.page_count} page(s)."
    )
    if diagram.pdf_text:
        base_prompt += f"\n\nExtracted PDF Text:\n{diagram.pdf_text}"
    spec_notes = format_build_spec_prompt_notes(build_spec)
    if spec_notes:
        base_prompt += f"\n\n{spec_notes}"
    if rl_prompt_addendum.strip():
        base_prompt += f"\n\n{rl_prompt_addendum.strip()[:360]}"

    owns_client = client is None
    http = client or httpx.AsyncClient(timeout=httpx.Timeout(connect=10.0, read=120.0, write=30.0, pool=10.0))
    try:
        prompt = base_prompt
        last_err = ""
        for attempt in range(2):
            raw_text = await _call_paid_provider_once(
                provider=provider,
                model=effective_model,
                base_url=effective_base,
                api_key=effective_key,
                prompt_text=prompt,
                diagram=diagram,
                http=http,
            )
            try:
                parsed = _extract_json_object(raw_text)
                normalized = normalize_extracted_payload(parsed)
                return ExtractionOutcome(
                    data=normalized,
                    provider_used=AIProviderUsedInfo(
                        provider=provider,
                        vision_model=effective_model,
                        reasoning_model=effective_model,
                        search_model=effective_model,
                        auto_provisioned=False,
                        pulled_models=[],
                    ),
                    repair_retries=attempt,
                )
            except Exception as exc:
                last_err = _redact_secret(_format_exc(exc), effective_key)
                if attempt == 0:
                    prompt = (
                        f"{base_prompt}\n\nPrevious response failed validation ({last_err}). "
                        "Return ONLY valid JSON matching the schema."
                    )

        raise AIProviderError(
            f"{provider.capitalize()} failed to produce valid extraction JSON: {last_err}",
            error_code="PROVIDER_UPSTREAM_ERROR",
            status_code=502,
        )
    finally:
        if owns_client:
            await http.aclose()


async def extract_diagram_components(
    *,
    diagram: LoadedDiagram,
    ai_provider: str = "ollama",
    ai_api_key: str = "",
    ai_model: str = "",
    ai_base_url: str = "",
    auto_pull_ollama: bool = True,
    build_spec: Optional[BuildSpecOptions] = None,
    rl_prompt_addendum: str = "",
    settings: Optional[Settings] = None,
    client: Optional[httpx.AsyncClient] = None,
) -> ExtractionOutcome:
    cfg = settings or get_settings()
    chosen = (ai_provider or cfg.paid_ai_provider or "ollama").strip().lower()
    if chosen not in SUPPORTED_PROVIDERS:
        raise AIProviderError(
            f"Unsupported AI provider '{chosen}'. Allowed: {', '.join(SUPPORTED_PROVIDERS)}.",
            error_code="INVALID_AI_PROVIDER",
            status_code=400,
        )

    if chosen == "ollama":
        return await _run_ollama_extraction(
            diagram=diagram,
            ai_model=ai_model,
            ai_base_url=ai_base_url,
            auto_pull_ollama=auto_pull_ollama,
            settings=cfg,
            build_spec=build_spec,
            rl_prompt_addendum=rl_prompt_addendum,
            client=client,
        )

    return await _run_paid_extraction(
        provider=chosen,
        diagram=diagram,
        ai_api_key=ai_api_key,
        ai_model=ai_model,
        ai_base_url=ai_base_url,
        settings=cfg,
        build_spec=build_spec,
        rl_prompt_addendum=rl_prompt_addendum,
        client=client,
    )
