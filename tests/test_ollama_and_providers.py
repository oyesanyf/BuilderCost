"""Black-box tests for Ollama hardware scoring/auto-provisioning and paid AI providers."""

from __future__ import annotations

import json
import urllib.request
from pathlib import Path

import pytest

from conftest import (
    BACKEND_DIR,
    FIXTURES_DIR,
    MockAIHTTPServer,
    STANDARD_HARDWARE_OLLAMA_MODELS,
    find_free_port,
    make_backend_client,
)


def _is_live_ollama_up() -> bool:
    try:
        with urllib.request.urlopen("http://127.0.0.1:11434/api/tags", timeout=2.0) as resp:
            return resp.status == 200
    except Exception:
        return False


def test_default_paid_provider_settings_are_blank(monkeypatch: pytest.MonkeyPatch) -> None:
    # Ensure no ambient env vars leak into config defaults
    for var in (
        "PAID_AI_PROVIDER",
        "GEMINI_API_KEY",
        "GEMINI_MODEL",
        "GEMINI_BASE_URL",
        "OPENAI_API_KEY",
        "OPENAI_MODEL",
        "OPENAI_BASE_URL",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_MODEL",
        "ANTHROPIC_BASE_URL",
    ):
        monkeypatch.delenv(var, raising=False)

    env_example = BACKEND_DIR / ".env.example"
    if env_example.exists():
        content = env_example.read_text(encoding="utf-8")
        for key in (
            "PAID_AI_PROVIDER",
            "GEMINI_API_KEY",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
        ):
            assert f'{key}=""' in content or f"{key}=" in content

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.get("/api/providers/status")
        assert resp.status_code == 200, resp.text
        data = resp.json()
        assert data["default_provider"] == "ollama"

        paid = data["paid_providers"]
        assert set(paid.keys()) >= {"gemini", "openai", "anthropic"}
        for name in ("gemini", "openai", "anthropic"):
            cfg = paid[name]
            assert cfg["enabled"] is False
            assert cfg["api_key_configured"] is False
            assert cfg["model"] == ""
            assert cfg["base_url"] == ""
            assert "api_key" not in cfg
        assert "AIza" not in resp.text
        assert "sk-" not in resp.text


def test_ollama_hardware_scoring_selects_compatible_models_skips_oversized(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    with MockAIHTTPServer(models=STANDARD_HARDWARE_OLLAMA_MODELS) as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.get("/api/providers/status")
        assert resp.status_code == 200, resp.text
        data = resp.json()

        hw = data["host_hardware"]
        assert hw["ram_gb"] > 0
        assert isinstance(hw["has_discrete_nvidia_gpu"], bool)

        ollama = data["ollama"]
        assert ollama["reachable"] is True
        assert ollama["selected_vision_model"] == "moondream:latest"
        assert ollama["selected_reasoning_model"] in {
            "hf.co/OBLITERATUS/Gemma-4-12B-OBLITERATED:Q4_K_M",
            "huihui_ai/foundation-sec-abliterated:8b",
        }
        assert "glm-4.7-flash" not in (ollama["selected_reasoning_model"] or "")
        assert ollama["missing_required_roles"] == []


def test_ollama_auto_provision_pulls_missing_models(monkeypatch: pytest.MonkeyPatch) -> None:
    # Start with NO vision model and NO compatible reasoning model (only oversized 29.9B)
    only_oversized = [STANDARD_HARDWARE_OLLAMA_MODELS[-1]]
    with MockAIHTTPServer(models=only_oversized) as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        status_before = client.get("/api/providers/status").json()
        assert len(status_before["ollama"]["missing_required_roles"]) >= 1

        prov = client.post(
            "/api/providers/ollama/provision",
            json={"auto_pull": True},
        )
        assert prov.status_code == 200, prov.text
        pdata = prov.json()
        assert pdata["status"] in ("pulled", "ready")
        assert len(mock.state.pulled_models) >= 1
        assert len(pdata["pulled_models"]) >= 1
        assert pdata["selected_vision_model"]
        assert pdata["selected_reasoning_model"]
        assert "glm-4.7-flash" not in pdata["selected_reasoning_model"]


def test_live_ollama_status_if_reachable(monkeypatch: pytest.MonkeyPatch) -> None:
    if not _is_live_ollama_up():
        pytest.skip("Local Ollama 127.0.0.1:11434 is not reachable in this environment")

    client = make_backend_client(monkeypatch, ollama_url="http://127.0.0.1:11434")
    resp = client.get("/api/providers/status")
    assert resp.status_code == 200, resp.text
    data = resp.json()
    assert data["ollama"]["reachable"] is True
    assert len(data["ollama"]["installed_models"]) >= 1


@pytest.mark.parametrize("provider", ["gemini", "openai", "anthropic"])
def test_paid_provider_blank_api_key_rejected_400(
    monkeypatch: pytest.MonkeyPatch, provider: str
) -> None:
    monkeypatch.delenv(f"{provider.upper()}_API_KEY", raising=False)
    monkeypatch.delenv("PAID_AI_PROVIDER", raising=False)
    client = make_backend_client(monkeypatch)
    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with png_path.open("rb") as f:
        resp = client.post(
            "/api/estimate",
            files={"diagram": ("sample_house_2story.png", f, "image/png")},
            data={
                "location": "Austin, TX, USA",
                "ai_provider": provider,
                "ai_api_key": "",
                "allow_live_pricing": "false",
            },
        )
    assert resp.status_code == 400, resp.text
    assert "MISSING_PROVIDER_API_KEY" in resp.text or "key" in resp.text.lower()


@pytest.mark.parametrize(
    "bad_url",
    [
        "http://example.com/v1",
        "ftp://127.0.0.1:9000",
        "javascript:alert(1)",
        "not-a-url",
    ],
)
def test_paid_provider_invalid_base_url_rejected_400(
    monkeypatch: pytest.MonkeyPatch, bad_url: str
) -> None:
    client = make_backend_client(monkeypatch)
    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with png_path.open("rb") as f:
        resp = client.post(
            "/api/estimate",
            files={"diagram": ("sample_house_2story.png", f, "image/png")},
            data={
                "location": "Austin, TX, USA",
                "ai_provider": "openai",
                "ai_api_key": "sk-test-dummy-key-9999",
                "ai_base_url": bad_url,
                "allow_live_pricing": "false",
            },
        )
    assert resp.status_code == 400, resp.text
    assert "INVALID_PROVIDER_BASE_URL" in resp.text or "url" in resp.text.lower()


@pytest.mark.parametrize("provider", ["gemini", "openai", "anthropic"])
def test_paid_provider_routing_headers_and_no_key_leak(
    monkeypatch: pytest.MonkeyPatch, provider: str
) -> None:
    secret_key = f"secret-test-key-{provider}-XYZ987654"
    png_path = FIXTURES_DIR / "sample_house_2story.png"

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": provider,
                    "ai_api_key": secret_key,
                    "ai_base_url": mock.base_url,
                    "allow_live_pricing": "false",
                },
            )
        assert resp.status_code == 200, resp.text
        assert secret_key not in resp.text, "API key leaked in /api/estimate response!"

        data = resp.json()
        assert data["ai_provider_used"]["provider"] == provider
        assert data["lean_validation"]["valid"] is True

        post_reqs = [r for r in mock.state.requests if r["method"] == "POST"]
        assert len(post_reqs) >= 1
        last = post_reqs[-1]

        if provider == "gemini":
            assert ":generateContent" in last["path"]
            assert "key=" not in last["query"], "Gemini API key must be sent in header, never query string"
            assert last["headers"].get("x-goog-api-key") == secret_key
        elif provider == "openai":
            assert last["path"].endswith("/chat/completions")
            assert last["headers"].get("authorization") == f"Bearer {secret_key}"
        elif provider == "anthropic":
            assert last["path"].endswith("/messages")
            assert last["headers"].get("x-api-key") == secret_key
            assert last["headers"].get("anthropic-version")


def test_paid_provider_auth_error_redacts_api_key(monkeypatch: pytest.MonkeyPatch) -> None:
    secret_key = "sk-ultra-secret-redaction-check-12345"
    png_path = FIXTURES_DIR / "sample_house_2story.png"

    with MockAIHTTPServer() as mock:
        mock.state.force_paid_auth_error = True
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "openai",
                    "ai_api_key": secret_key,
                    "ai_base_url": mock.base_url,
                    "allow_live_pricing": "false",
                },
            )
        assert resp.status_code in (401, 502), resp.text
        assert secret_key not in resp.text, "API key leaked in error response!"


def test_ollama_stage2_json_repair_retry_and_category_normalization(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    synonym_payload = {
        "building_summary": {
            "building_type": "Single-Family Residential",
            "stories": 2,
            "footprint_sqft": 1400.0,
            "conditioned_sqft": 2400.0,
            "dimensions_ft": "40 x 35",
            "rooms": ["Kitchen", "Living", "3 Bedrooms"],
            "vision_notes": "Extracted with category synonyms.",
        },
        "components": [
            {"name": "4000 PSI Concrete", "category": "concrete", "specification": "Slab", "quantity": 35.0, "unit": "cu_yd"},
            {"name": "2x4 Studs", "category": "lumber", "specification": "SPF", "quantity": 480.0, "unit": "stud"},
            {"name": "Architectural Shingles", "category": "shingles", "specification": "30-yr", "quantity": 18.0, "unit": "square"},
            {"name": "Interior Doors", "category": "doors", "specification": "Solid core", "quantity": 12.0, "unit": "door"},
            {"name": "Gypsum Drywall", "category": "drywall", "specification": "1/2 in", "quantity": 4800.0, "unit": "sq_ft"},
        ],
        "labor_hints": [
            {"trade": "Rough Carpentry & Framing", "hours": 240.0},
            {"trade": "Interior Finish Crew", "hours": 160.0},
        ],
    }

    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with MockAIHTTPServer() as mock:
        # 1st Stage 2 response is malformed non-JSON; 2nd (repair retry) returns valid JSON with synonym categories
        mock.state.stage2_responses = [
            "Here is my analysis without JSON formatting.",
            json.dumps(synonym_payload),
        ]
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                    "reconcile_full_takeoff": "false",
                },
            )
        assert resp.status_code == 200, resp.text
        data = resp.json()
        assert data["lean_validation"]["valid"] is True
        categories = [m["category"] for m in data["materials"]]
        assert categories == [
            "foundation",
            "framing",
            "roofing",
            "windows_doors",
            "interior_finishes",
        ]
        assert mock.state.stage2_responses == []


def test_ollama_unreachable_returns_502_with_nonempty_detail(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    closed_port = find_free_port()
    dead_url = f"http://127.0.0.1:{closed_port}"
    client = make_backend_client(monkeypatch, ollama_url=dead_url)
    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with png_path.open("rb") as f:
        resp = client.post(
            "/api/estimate",
            files={"diagram": ("sample_house_2story.png", f, "image/png")},
            data={
                "location": "Austin, TX, USA",
                "ai_provider": "ollama",
                "auto_pull_ollama": "false",
                "allow_live_pricing": "false",
            },
        )
    assert resp.status_code == 502, resp.text
    err = resp.json()
    assert err["error"] == "PROVIDER_UPSTREAM_ERROR"
    assert isinstance(err["message"], str) and len(err["message"].strip()) > 10


def test_ollama_error_extraction_and_remediation_helpers() -> None:
    import httpx
    from app.ollama_provisioner import (
        extract_ollama_error_detail,
        format_ollama_runner_remediation,
        is_deterministic_runner_failure,
    )

    missing_runner_msg = (
        "error starting llama-server: llama-server binary not found "
        "(checked: C:\\Users\\test\\AppData\\Local\\Programs\\Ollama\\llama-server.exe)"
    )
    resp_500 = httpx.Response(500, json={"error": missing_runner_msg})
    extracted = extract_ollama_error_detail(resp_500)
    assert "llama-server binary not found" in extracted
    assert is_deterministic_runner_failure(extracted) is True

    remediation = format_ollama_runner_remediation(extracted, 500)
    assert "HTTP 500" in remediation
    assert "OllamaSetup.exe" in remediation

    oom_remediation = format_ollama_runner_remediation("model requires more system memory (12.0 GiB) than is available", 500)
    assert "out of memory" in oom_remediation.lower()
    assert is_deterministic_runner_failure("model requires more system memory") is False


def test_ollama_broken_runner_http_500_surfaces_actionable_detail_and_fails_fast(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    broken_err = (
        "error starting llama-server: llama-server binary not found "
        "(checked: C:\\Users\\demo\\AppData\\Local\\Programs\\Ollama\\llama-server.exe)"
    )
    png_path = FIXTURES_DIR / "sample_house_2story.png"

    with MockAIHTTPServer(models=STANDARD_HARDWARE_OLLAMA_MODELS) as mock:
        mock.state.force_ollama_runner_500 = broken_err
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        # 1. /api/providers/status must NOT report runner_healthy=True when /api/tags is 200 but runner returns HTTP 500
        prov_status = client.get("/api/providers/status")
        assert prov_status.status_code == 200, prov_status.text
        odata = prov_status.json()["ollama"]
        assert odata["reachable"] is True
        assert odata["runner_healthy"] is False
        assert "llama-server binary not found" in odata["runner_error"]
        assert "OllamaSetup.exe" in odata["runner_error"]

        # 2. /api/providers/ollama/provision must report runner_error, never 'ready'
        prov_res = client.post("/api/providers/ollama/provision", json={"auto_pull": False})
        assert prov_res.status_code == 200, prov_res.text
        pdata = prov_res.json()
        assert pdata["status"] == "runner_error"
        assert pdata["runner_healthy"] is False
        assert "llama-server binary not found" in pdata["runner_error"]

        # 3. /api/health must reflect the cached runner failure honestly
        health_res = client.get("/api/health")
        assert health_res.status_code == 200
        hdata = health_res.json()
        assert hdata["ollama_reachable"] is True
        assert hdata["ollama_runner_healthy"] is False
        assert "llama-server binary not found" in hdata["ollama_error"]

        # 4. /api/estimate must surface the real Ollama error + repair hint (never bare 'HTTP 500.') and fail fast without retrying
        chat_calls_before = sum(1 for r in mock.state.requests if r["path"] == "/api/chat")
        with png_path.open("rb") as f:
            est_res = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "allow_live_pricing": "false",
                },
            )
        chat_calls_after = sum(1 for r in mock.state.requests if r["path"] == "/api/chat")
        assert est_res.status_code == 502, est_res.text
        err_json = est_res.json()
        assert err_json["error"] == "PROVIDER_UPSTREAM_ERROR"
        assert "llama-server binary not found" in err_json["message"]
        assert "OllamaSetup.exe" in err_json["message"]
        assert chat_calls_after - chat_calls_before == 1, "Deterministic missing-runner 500 must fail fast without retrying"
