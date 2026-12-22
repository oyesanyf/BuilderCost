"""Shared pytest fixtures, helpers, and mock AI HTTP server for Builder Cost Estimator."""

from __future__ import annotations

import json
import os
import platform
import socket
import sys
import threading


def _disabled_wmi_query(*_args, **_kwargs):
    raise OSError("WMI query disabled in test harness")


if os.name == "nt" and hasattr(platform, "_wmi_query"):
    platform._wmi_query = _disabled_wmi_query  # type: ignore[attr-defined]
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Optional
from urllib.parse import urlparse

import pytest

TESTS_DIR = Path(__file__).resolve().parent
ROOT_DIR = TESTS_DIR.parent
BACKEND_DIR = ROOT_DIR / "backend"
FRONTEND_DIR = ROOT_DIR / "frontend"
LEAN_DIR = ROOT_DIR / "lean_validator"
LEAN_BIN = LEAN_DIR / ".lake" / "build" / "bin" / ("buildercost_validator.exe" if os.name == "nt" else "buildercost_validator")
FIXTURES_DIR = TESTS_DIR / "fixtures"

if str(BACKEND_DIR) not in sys.path:
    sys.path.insert(0, str(BACKEND_DIR))


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def round_bps(value: int, bps: int) -> int:
    return (value * bps + 5000) // 10000


def round_milli(qty_milli: int, unit_cents: int) -> int:
    return (qty_milli * unit_cents + 500) // 1000


def build_valid_estimate_input(
    *,
    footprint_sqft_milli: int = 1_400_000,
    conditioned_sqft_milli: int = 2_400_000,
    stories: int = 2,
    material_multiplier_bps: int = 9_800,
    labor_multiplier_bps: int = 9_500,
    overhead_bps: int = 1_000,
    components_spec: Optional[List[Dict[str, Any]]] = None,
    labor_spec: Optional[List[Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    """Build an exact integer-cent EstimateInput matching SPEC.md Section 4.1 & 4.2."""
    if components_spec is None:
        components_spec = [
            {
                "name": "Poured Concrete Slab 4000 PSI",
                "category": "foundation",
                "unit": "cu_yd",
                "qty_milli": 35_000,
                "base_unit_cost_cents": 16_500,
            },
            {
                "name": "2x4 SPF Framing Lumber",
                "category": "framing",
                "unit": "stud",
                "qty_milli": 480_000,
                "base_unit_cost_cents": 425,
            },
            {
                "name": "Architectural Asphalt Shingles",
                "category": "roofing",
                "unit": "square",
                "qty_milli": 18_000,
                "base_unit_cost_cents": 13_500,
            },
            {
                "name": "Double-Pane Low-E Vinyl Window",
                "category": "windows_doors",
                "unit": "window",
                "qty_milli": 14_000,
                "base_unit_cost_cents": 42_000,
            },
        ]
    if labor_spec is None:
        labor_spec = [
            {
                "trade": "Concrete & Foundation Crew",
                "hours_milli": 96_000,
                "base_hourly_rate_cents": 4_211,
            },
            {
                "trade": "Rough Carpentry & Framing",
                "hours_milli": 320_000,
                "base_hourly_rate_cents": 4_211,
            },
        ]

    components: List[Dict[str, Any]] = []
    mat_total = 0
    for item in components_spec:
        adj_unit = round_bps(item["base_unit_cost_cents"], material_multiplier_bps)
        adj_total = round_milli(item["qty_milli"], adj_unit)
        mat_total += adj_total
        components.append(
            {
                "name": item["name"],
                "category": item["category"],
                "unit": item["unit"],
                "qty_milli": item["qty_milli"],
                "base_unit_cost_cents": item["base_unit_cost_cents"],
                "adjusted_unit_cost_cents": adj_unit,
                "adjusted_total_cents": adj_total,
            }
        )

    labor: List[Dict[str, Any]] = []
    lab_total = 0
    for item in labor_spec:
        adj_rate = round_bps(item["base_hourly_rate_cents"], labor_multiplier_bps)
        adj_total = round_milli(item["hours_milli"], adj_rate)
        lab_total += adj_total
        labor.append(
            {
                "trade": item["trade"],
                "hours_milli": item["hours_milli"],
                "base_hourly_rate_cents": item["base_hourly_rate_cents"],
                "adjusted_hourly_rate_cents": adj_rate,
                "adjusted_total_cents": adj_total,
            }
        )

    subtotal = mat_total + lab_total
    overhead = round_bps(subtotal, overhead_bps)
    grand_total = subtotal + overhead

    return {
        "footprint_sqft_milli": footprint_sqft_milli,
        "conditioned_sqft_milli": conditioned_sqft_milli,
        "stories": stories,
        "material_multiplier_bps": material_multiplier_bps,
        "labor_multiplier_bps": labor_multiplier_bps,
        "overhead_bps": overhead_bps,
        "material_adjusted_total_cents": mat_total,
        "labor_adjusted_total_cents": lab_total,
        "subtotal_adjusted_cents": subtotal,
        "overhead_cents": overhead,
        "grand_total_cents": grand_total,
        "components": components,
        "labor": labor,
    }


DEFAULT_EXTRACTION_JSON: Dict[str, Any] = {
    "building_summary": {
        "building_type": "Single-Family Residential",
        "stories": 2,
        "footprint_sqft": 1400.0,
        "conditioned_sqft": 2400.0,
        "dimensions_ft": "40 x 35",
        "rooms": ["Kitchen & Nook", "Living / Great Room", "3 Bedrooms", "2.5 Baths", "2-Car Garage"],
        "vision_notes": "2-story 40x35 residential plan with slab foundation, SPF framing, and shingle roof.",
    },
    "components": [
        {
            "name": "Ready-Mix Concrete Slab 4000 PSI",
            "category": "foundation",
            "specification": "4-inch reinforced slab on grade",
            "quantity": 35.0,
            "unit": "cu_yd",
        },
        {
            "name": "2x4 SPF Framing Lumber",
            "category": "framing",
            "specification": "8ft structural studs @ 16 in OC",
            "quantity": 480.0,
            "unit": "stud",
        },
        {
            "name": "Architectural Asphalt Shingles",
            "category": "roofing",
            "specification": "30-year laminated fiberglass shingle",
            "quantity": 18.0,
            "unit": "square",
        },
        {
            "name": "Fiber Cement Lap Siding",
            "category": "exterior",
            "specification": "8.25 in primed lap siding",
            "quantity": 2400.0,
            "unit": "sq_ft",
        },
        {
            "name": "Double-Pane Low-E Vinyl Windows",
            "category": "windows_doors",
            "specification": "Standard insulated casement/single-hung",
            "quantity": 14.0,
            "unit": "window",
        },
        {
            "name": "R-19 / R-38 Fiberglass Insulation",
            "category": "insulation",
            "specification": "Batt wall + blown attic",
            "quantity": 2400.0,
            "unit": "sq_ft",
        },
        {
            "name": "200A Main Electrical Panel & Copper Romex",
            "category": "electrical",
            "specification": "Whole-house rough-in wiring",
            "quantity": 1.0,
            "unit": "system",
        },
        {
            "name": "PEX Supply & PVC DWV Plumbing Rough-In",
            "category": "plumbing",
            "specification": "2.5 bath + kitchen manifold",
            "quantity": 1.0,
            "unit": "system",
        },
        {
            "name": "3.5-Ton Central HVAC Heat Pump",
            "category": "hvac",
            "specification": "SEER2 heat pump + ductwork",
            "quantity": 1.0,
            "unit": "system",
        },
        {
            "name": "1/2 in Gypsum Drywall & Paint",
            "category": "interior_finishes",
            "specification": "Walls and ceilings",
            "quantity": 6200.0,
            "unit": "sq_ft",
        },
    ],
    "labor_hints": [
        {"trade": "Concrete & Foundation", "hours": 96.0},
        {"trade": "Rough Carpentry & Framing", "hours": 320.0},
        {"trade": "Roofing & Exterior Siding", "hours": 140.0},
        {"trade": "Electrical, Plumbing & HVAC", "hours": 210.0},
        {"trade": "Drywall, Paint & Interior Trim", "hours": 180.0},
    ],
}


STANDARD_HARDWARE_OLLAMA_MODELS: List[Dict[str, Any]] = [
    {
        "name": "moondream:latest",
        "model": "moondream:latest",
        "size": 1_738_000_000,
        "details": {"parameter_size": "1B", "quantization_level": "Q4_0", "family": "moondream"},
        "capabilities": ["completion", "vision"],
    },
    {
        "name": "huihui_ai/foundation-sec-abliterated:8b",
        "model": "huihui_ai/foundation-sec-abliterated:8b",
        "size": 4_920_000_000,
        "details": {"parameter_size": "8.0B", "quantization_level": "Q4_K_M", "family": "llama"},
        "capabilities": ["completion"],
    },
    {
        "name": "hf.co/OBLITERATUS/Gemma-4-12B-OBLITERATED:Q4_K_M",
        "model": "hf.co/OBLITERATUS/Gemma-4-12B-OBLITERATED:Q4_K_M",
        "size": 7_950_000_000,
        "details": {"parameter_size": "11.9B", "quantization_level": "Q4_K_M", "family": "gemma"},
        "capabilities": ["tools", "completion"],
    },
    {
        "name": "huihui_ai/glm-4.7-flash-abliterated:latest",
        "model": "huihui_ai/glm-4.7-flash-abliterated:latest",
        "size": 19_200_000_000,
        "details": {"parameter_size": "29.9B", "quantization_level": "Q4_K_M", "family": "glm"},
        "capabilities": ["completion", "tools", "thinking"],
    },
]


class MockAIServerState:
    def __init__(self, models: Optional[List[Dict[str, Any]]] = None) -> None:
        self.models: List[Dict[str, Any]] = [dict(m) for m in (models if models is not None else STANDARD_HARDWARE_OLLAMA_MODELS)]
        self.pulled_models: List[str] = []
        self.requests: List[Dict[str, Any]] = []
        self.force_paid_auth_error: bool = False
        self.force_ollama_runner_500: Optional[str] = None
        self.extraction_payload: Dict[str, Any] = json.loads(json.dumps(DEFAULT_EXTRACTION_JSON))
        self.stage2_responses: List[str] = []


class MockAIHTTPServer:
    """In-process threaded HTTP mock for Ollama + Gemini + OpenAI + Anthropic."""

    def __init__(self, models: Optional[List[Dict[str, Any]]] = None) -> None:
        self.state = MockAIServerState(models=models)
        state = self.state

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
                return

            def _read_json(self) -> Dict[str, Any]:
                length = int(self.headers.get("Content-Length", "0") or 0)
                raw = self.rfile.read(length) if length > 0 else b"{}"
                try:
                    return json.loads(raw.decode("utf-8"))
                except Exception:
                    return {}

            def _send_json(self, code: int, payload: Any) -> None:
                body = json.dumps(payload).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self) -> None:  # noqa: N802
                parsed = urlparse(self.path)
                state.requests.append({"method": "GET", "path": parsed.path, "query": parsed.query, "headers": dict(self.headers)})
                if parsed.path == "/api/tags":
                    self._send_json(200, {"models": state.models})
                    return
                if parsed.path == "/api/version":
                    self._send_json(200, {"version": "0.6.0-mock"})
                    return
                self._send_json(404, {"error": "not found"})

            def do_POST(self) -> None:  # noqa: N802
                parsed = urlparse(self.path)
                body = self._read_json()
                headers_lower = {k.lower(): v for k, v in self.headers.items()}
                state.requests.append(
                    {
                        "method": "POST",
                        "path": parsed.path,
                        "query": parsed.query,
                        "headers": headers_lower,
                        "body": body,
                    }
                )

                # Ollama endpoints
                if parsed.path == "/api/show":
                    name = body.get("model") or body.get("name") or ""
                    for m in state.models:
                        if m["name"] == name or m["model"] == name:
                            self._send_json(
                                200,
                                {
                                    "details": m.get("details", {}),
                                    "capabilities": m.get("capabilities", ["completion"]),
                                    "model_info": {"general.parameter_count": m.get("size", 1_000_000_000)},
                                },
                            )
                            return
                    self._send_json(404, {"error": f"model {name} not found"})
                    return

                if parsed.path == "/api/pull":
                    name = body.get("model") or body.get("name") or "moondream:latest"
                    state.pulled_models.append(name)
                    if not any(m["name"] == name for m in state.models):
                        is_vision = "moondream" in name.lower() or "llava" in name.lower() or "vision" in name.lower()
                        state.models.append(
                            {
                                "name": name,
                                "model": name,
                                "size": 1_800_000_000 if is_vision else 4_700_000_000,
                                "details": {
                                    "parameter_size": "1B" if is_vision else "7B",
                                    "quantization_level": "Q4_K_M",
                                    "family": "moondream" if is_vision else "qwen2",
                                },
                                "capabilities": ["completion", "vision"] if is_vision else ["completion"],
                            }
                        )
                    self._send_json(200, {"status": "success"})
                    return

                if parsed.path in ("/api/chat", "/api/generate"):
                    if state.force_ollama_runner_500:
                        self._send_json(500, {"error": state.force_ollama_runner_500})
                        return
                    has_images = bool(body.get("images")) or any(
                        bool(msg.get("images")) for msg in body.get("messages", []) if isinstance(msg, dict)
                    )
                    if has_images:
                        content = (
                            "2-story 40x35 single-family house floorplan, 1400 sq ft footprint, "
                            "2400 sq ft conditioned area, slab foundation, SPF wood framing, asphalt shingle roof, "
                            "fiber cement siding, 14 windows, 16 doors, 2-car garage, kitchen, living, 3 bedrooms, 2.5 baths."
                        )
                    elif state.stage2_responses:
                        content = state.stage2_responses.pop(0)
                    else:
                        content = json.dumps(state.extraction_payload)
                    if parsed.path == "/api/chat":
                        self._send_json(200, {"message": {"role": "assistant", "content": content}, "done": True})
                    else:
                        self._send_json(200, {"response": content, "done": True})
                    return

                # Paid provider error injection
                if state.force_paid_auth_error:
                    self._send_json(401, {"error": {"message": "Invalid API key provided"}})
                    return

                # Gemini REST API
                if ":generateContent" in parsed.path:
                    self._send_json(
                        200,
                        {
                            "candidates": [
                                {
                                    "content": {
                                        "parts": [{"text": json.dumps(state.extraction_payload)}]
                                    }
                                }
                            ]
                        },
                    )
                    return

                # OpenAI Chat Completions API
                if parsed.path.endswith("/chat/completions"):
                    self._send_json(
                        200,
                        {
                            "id": "chatcmpl-mock",
                            "choices": [
                                {"message": {"role": "assistant", "content": json.dumps(state.extraction_payload)}}
                            ],
                        },
                    )
                    return

                # Anthropic Messages API
                if parsed.path.endswith("/messages"):
                    self._send_json(
                        200,
                        {
                            "id": "msg-mock",
                            "type": "message",
                            "content": [{"type": "text", "text": json.dumps(state.extraction_payload)}],
                        },
                    )
                    return

                self._send_json(404, {"error": f"unhandled mock path: {parsed.path}"})

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self._server.server_address[1]
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    def __enter__(self) -> "MockAIHTTPServer":
        self._thread.start()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self._server.shutdown()
        self._server.server_close()


def make_backend_client(monkeypatch: pytest.MonkeyPatch, ollama_url: Optional[str] = None):
    """Create a FastAPI TestClient cleanly with optional OLLAMA_BASE_URL override."""
    import tempfile
    import uuid as _uuid

    if ollama_url:
        monkeypatch.setenv("OLLAMA_BASE_URL", ollama_url)
    if not os.environ.get("RL_DB_PATH"):
        tmp_rl = Path(tempfile.gettempdir()) / f"buildercost_test_rl_{_uuid.uuid4().hex[:10]}.db"
        monkeypatch.setenv("RL_DB_PATH", str(tmp_rl))
    if not os.environ.get("APP_DB_PATH"):
        tmp_app = Path(tempfile.gettempdir()) / f"buildercost_test_app_{_uuid.uuid4().hex[:10]}.db"
        monkeypatch.setenv("APP_DB_PATH", str(tmp_app))
    # Clear cached settings if backend exposes get_settings()
    if "app.config" in sys.modules:
        cfg_mod = sys.modules["app.config"]
        get_settings = getattr(cfg_mod, "get_settings", None)
        if get_settings is not None and hasattr(get_settings, "cache_clear"):
            get_settings.cache_clear()
    from fastapi.testclient import TestClient
    import app.main as main_mod

    if ollama_url and hasattr(main_mod, "settings"):
        monkeypatch.setattr(main_mod.settings, "ollama_base_url", ollama_url)
    return TestClient(main_mod.app)


@pytest.fixture(autouse=True)
def _clear_settings_cache() -> None:
    def _clear() -> None:
        if "app.config" in sys.modules:
            get_settings = getattr(sys.modules["app.config"], "get_settings", None)
            if get_settings is not None and hasattr(get_settings, "cache_clear"):
                get_settings.cache_clear()
        if "app.ollama_provisioner" in sys.modules:
            clear_cache = getattr(sys.modules["app.ollama_provisioner"], "clear_ollama_runner_health_cache", None)
            if clear_cache is not None:
                clear_cache()

    _clear()
    yield
    _clear()
