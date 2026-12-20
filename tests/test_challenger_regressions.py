"""Gate 2 Challenger adversarial, boundary, security, proxy, and regression tests."""

from __future__ import annotations

import json
import os
import struct
import subprocess
import sys
import time
import urllib.request
import zlib
from pathlib import Path
from typing import Any, Dict

import httpx
import pytest

from conftest import (
    BACKEND_DIR,
    FIXTURES_DIR,
    FRONTEND_DIR,
    LEAN_BIN,
    MockAIHTTPServer,
    find_free_port,
    make_backend_client,
)

if str(BACKEND_DIR) not in sys.path:
    sys.path.insert(0, str(BACKEND_DIR))

from app.estimator import build_estimate_calculation
from app.pricing_engine import PricedLabor, PricedMaterial
from app.schemas import BuildingSummary, LocationResponse


def _run_lean(payload: Dict[str, Any]) -> tuple[int, Dict[str, Any]]:
    proc = subprocess.run(
        [str(LEAN_BIN), "--stdin"],
        input=json.dumps(payload),
        text=True,
        capture_output=True,
        timeout=15,
        check=False,
    )
    return proc.returncode, json.loads(proc.stdout)


def _make_png_bomb(width: int = 50_000, height: int = 50_000) -> bytes:
    sig = b"\x89PNG\r\n\x1a\n"
    ihdr_data = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    ihdr_crc = zlib.crc32(b"IHDR" + ihdr_data) & 0xFFFFFFFF
    ihdr = struct.pack(">I", len(ihdr_data)) + b"IHDR" + ihdr_data + struct.pack(">I", ihdr_crc)
    idat_data = zlib.compress(b"\x00\x00\x00\x00")
    idat_crc = zlib.crc32(b"IDAT" + idat_data) & 0xFFFFFFFF
    idat = struct.pack(">I", len(idat_data)) + b"IDAT" + idat_data + struct.pack(">I", idat_crc)
    iend_crc = zlib.crc32(b"IEND") & 0xFFFFFFFF
    iend = struct.pack(">I", 0) + b"IEND" + struct.pack(">I", iend_crc)
    return sig + ihdr + idat + iend


def _wait_http_ok(url: str, timeout_s: float = 20.0) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2.0) as resp:
                if resp.status == 200:
                    return
        except Exception:
            time.sleep(0.25)
    raise RuntimeError(f"Timed out waiting for {url}")


# ---------------------------------------------------------------------------
# 1. Adversarial Diagram Upload Probes
# ---------------------------------------------------------------------------

@pytest.mark.parametrize(
    "filename,content,mime",
    [
        ("spoof_pdf.png", b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF", "image/png"),
        ("spoof_text.png", b"plain text pretending to be png", "image/png"),
        ("empty.pdf", b"", "application/pdf"),
        ("corrupt.pdf", b"%PDF-1.7\ngarbage-corrupt-body", "application/pdf"),
        ("bomb_50k.png", _make_png_bomb(50_000, 50_000), "image/png"),
    ],
)
def test_adversarial_diagram_uploads_return_400_not_500(
    monkeypatch: pytest.MonkeyPatch,
    filename: str,
    content: bytes,
    mime: str,
) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        resp = client.post(
            "/api/estimate",
            files={"diagram": (filename, content, mime)},
            data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
        )
        assert resp.status_code == 400, f"{filename}: expected 400, got {resp.status_code}: {resp.text}"
        body = resp.json()
        assert body.get("error") == "INVALID_DIAGRAM_FILE"


# ---------------------------------------------------------------------------
# 2. Lean 4 Boundary & Estimator Differential Probes
# ---------------------------------------------------------------------------

def test_lean4_boundary_fractional_zero_overhead_half_up_and_110_pct_ratio() -> None:
    loc = LocationResponse(
        query="Test",
        display_name="Test",
        country_code="US",
        latitude=30.0,
        longitude=-97.0,
        geocode_source="test",
        material_multiplier=0.5,
        material_multiplier_bps=5000,
        labor_multiplier=0.5,
        labor_multiplier_bps=5000,
        currency_code="USD",
        fx_rate_from_usd=1.0,
        fx_source="usd_base",
    )
    bs = BuildingSummary(
        building_type="Single-Family",
        stories=1,
        footprint_sqft=100.0,
        conditioned_sqft=110.0,  # Exact 110% boundary: 110000 <= 100000 * 1 * 110 / 100
        dimensions_ft="10 x 10",
        rooms=["Room"],
    )
    mats = [
        PricedMaterial("HalfUp 3c", "framing", "", 1.234, "stud", 3, "regional_baseline_fallback", "test", None, "test"),
        PricedMaterial("HalfUp 1c", "roofing", "", 1.500, "bundle", 1, "regional_baseline_fallback", "test", None, "test"),
    ]
    labs = [
        PricedLabor("Fractional Labor", 0.375, 5, "regional_baseline_fallback", "test", None, "test"),
    ]
    computed = build_estimate_calculation(
        building_summary=bs,
        location=loc,
        priced_materials=mats,
        priced_labor=labs,
        overhead_bps=0,
    )
    payload = computed.lean_input.model_dump()
    assert payload["components"][0]["qty_milli"] == 1234
    assert payload["components"][0]["adjusted_unit_cost_cents"] == 2  # (3*5000 + 5000)//10000
    assert payload["components"][0]["adjusted_total_cents"] == 2      # (1234*2 + 500)//1000
    assert payload["components"][1]["adjusted_unit_cost_cents"] == 1  # (1*5000 + 5000)//10000
    assert payload["components"][1]["adjusted_total_cents"] == 2      # (1500*1 + 500)//1000
    assert payload["labor"][0]["hours_milli"] == 375
    assert payload["labor"][0]["adjusted_hourly_rate_cents"] == 3     # (5*5000 + 5000)//10000
    assert payload["labor"][0]["adjusted_total_cents"] == 1           # (375*3 + 500)//1000
    assert payload["overhead_bps"] == 0
    assert payload["overhead_cents"] == 0

    rc, res = _run_lean(payload)
    assert rc == 0 and res["valid"] is True
    assert res["computed"]["grand_total_cents"] == payload["grand_total_cents"] == 5

    # 110% vs 110.001% boundary: 110000 passes, 110001 fails with exit 2
    over_limit = json.loads(json.dumps(payload))
    over_limit["conditioned_sqft_milli"] = 110_001
    rc_over, res_over = _run_lean(over_limit)
    assert rc_over == 2 and res_over["valid"] is False
    assert any("Dimensional" in err or "110001" in err for err in res_over["errors"])

    # base_unit_cost_cents == 0 must fail with exit 2
    zero_cost = json.loads(json.dumps(payload))
    zero_cost["components"][0]["base_unit_cost_cents"] = 0
    zero_cost["components"][0]["adjusted_unit_cost_cents"] = 0
    zero_cost["components"][0]["adjusted_total_cents"] = 0
    zero_cost["material_adjusted_total_cents"] = zero_cost["components"][1]["adjusted_total_cents"]
    zero_cost["subtotal_adjusted_cents"] = (
        zero_cost["material_adjusted_total_cents"] + zero_cost["labor_adjusted_total_cents"]
    )
    zero_cost["grand_total_cents"] = zero_cost["subtotal_adjusted_cents"]
    rc_zero, res_zero = _run_lean(zero_cost)
    assert rc_zero == 2 and res_zero["valid"] is False


# ---------------------------------------------------------------------------
# 3. SSRF & Secret Redaction Security Probes
# ---------------------------------------------------------------------------

@pytest.mark.parametrize("bad_url", ["http://169.254.169.254/latest/meta-data", "file:///etc/passwd"])
@pytest.mark.parametrize("provider", ["gemini", "openai", "anthropic", "ollama"])
def test_ssrf_base_urls_rejected_400_without_leaking_key(
    monkeypatch: pytest.MonkeyPatch,
    bad_url: str,
    provider: str,
) -> None:
    client = make_backend_client(monkeypatch)
    secret_key = "sk-challenger-ssrf-secret-999"
    png_bytes = (FIXTURES_DIR / "sample_house_2story.png").read_bytes()
    resp = client.post(
        "/api/estimate",
        files={"diagram": ("sample_house_2story.png", png_bytes, "image/png")},
        data={
            "location": "Austin, TX, USA",
            "ai_provider": provider,
            "ai_api_key": secret_key if provider != "ollama" else "",
            "ai_base_url": bad_url,
            "allow_live_pricing": "false",
        },
    )
    assert resp.status_code == 400, resp.text
    assert resp.json().get("error") == "INVALID_PROVIDER_BASE_URL"
    assert secret_key not in resp.text


# ---------------------------------------------------------------------------
# 4. Express 5 Live Proxy Error-Preservation Probe
# ---------------------------------------------------------------------------

def test_express5_proxy_preserves_400_and_422_json_payloads() -> None:
    backend_port = find_free_port()
    frontend_port = find_free_port()
    backend_url = f"http://127.0.0.1:{backend_port}"
    frontend_url = f"http://127.0.0.1:{frontend_port}"

    venv_python = BACKEND_DIR / ".venv" / "Scripts" / "python.exe"
    python_exe = str(venv_python) if venv_python.exists() else sys.executable
    b_env = os.environ.copy()
    b_env["PYTHONUNBUFFERED"] = "1"
    f_env = os.environ.copy()
    f_env["FRONTEND_PORT"] = str(frontend_port)
    f_env["PORT"] = str(frontend_port)
    f_env["BACKEND_URL"] = backend_url

    b_proc = subprocess.Popen(
        [python_exe, "-m", "uvicorn", "app.main:app", "--host", "127.0.0.1", "--port", str(backend_port)],
        cwd=str(BACKEND_DIR),
        env=b_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    f_proc = subprocess.Popen(
        ["node", str(FRONTEND_DIR / "server.js")],
        cwd=str(FRONTEND_DIR),
        env=f_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    try:
        _wait_http_ok(f"{backend_url}/api/health")
        _wait_http_ok(f"{frontend_url}/healthz")

        with httpx.Client(timeout=15.0) as http:
            # Multipart spoofed upload -> Express must preserve 400 JSON
            r400 = http.post(
                f"{frontend_url}/api/estimate",
                files={"diagram": ("spoof.png", b"%PDF-1.4\nbad", "image/png")},
                data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
            )
            assert r400.status_code == 400
            assert "application/json" in r400.headers.get("content-type", "")
            assert r400.json().get("error") == "INVALID_DIAGRAM_FILE"

            # Invalid Lean JSON -> Express must preserve 422 JSON
            r422 = http.post(
                f"{frontend_url}/api/validate-lean",
                json={
                    "footprint_sqft_milli": 500_000,
                    "conditioned_sqft_milli": 5_000_000,
                    "stories": 1,
                    "material_multiplier_bps": 10_000,
                    "labor_multiplier_bps": 10_000,
                    "overhead_bps": 1_000,
                    "material_adjusted_total_cents": 100,
                    "labor_adjusted_total_cents": 100,
                    "subtotal_adjusted_cents": 200,
                    "overhead_cents": 20,
                    "grand_total_cents": 220,
                    "components": [
                        {
                            "name": "Stud",
                            "category": "framing",
                            "unit": "stud",
                            "qty_milli": 1000,
                            "base_unit_cost_cents": 100,
                            "adjusted_unit_cost_cents": 100,
                            "adjusted_total_cents": 100,
                        }
                    ],
                    "labor": [
                        {
                            "trade": "Carpentry",
                            "hours_milli": 1000,
                            "base_hourly_rate_cents": 100,
                            "adjusted_hourly_rate_cents": 100,
                            "adjusted_total_cents": 100,
                        }
                    ],
                },
            )
            assert r422.status_code == 422
            assert "application/json" in r422.headers.get("content-type", "")
            assert r422.json().get("valid") is False
    finally:
        for proc in (f_proc, b_proc):
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()


# ---------------------------------------------------------------------------
# 5. Reproducible Bug Regression Tests
# ---------------------------------------------------------------------------

def test_ollama_timeout_error_message_not_empty_after_colon(monkeypatch: pytest.MonkeyPatch) -> None:
    """Reproduces empty message detail when httpx.ReadTimeout('') occurs in Ollama stage 2."""
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        orig_post = httpx.AsyncClient.post
        chat_calls = 0

        async def patched_post(self, url, *args, **kwargs):
            nonlocal chat_calls
            if str(url).endswith("/api/chat"):
                chat_calls += 1
                if chat_calls == 2:
                    raise httpx.ReadTimeout("")
            return await orig_post(self, url, *args, **kwargs)

        monkeypatch.setattr(httpx.AsyncClient, "post", patched_post)
        png_bytes = (FIXTURES_DIR / "sample_house_2story.png").read_bytes()
        resp = client.post(
            "/api/estimate",
            files={"diagram": ("sample_house_2story.png", png_bytes, "image/png")},
            data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
        )
        assert resp.status_code == 502
        msg = resp.json().get("message", "")
        # Bug: currently returns "Ollama reasoning stage error: " with nothing after ':'
        assert not msg.rstrip().endswith(":"), f"Blank error detail after colon: {msg!r}"
