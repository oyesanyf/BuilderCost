"""Black-box integration tests for FastAPI backend endpoints and diagram formats."""

from __future__ import annotations

import pytest

from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client


def test_health_endpoint(monkeypatch: pytest.MonkeyPatch) -> None:
    client = make_backend_client(monkeypatch)
    resp = client.get("/api/health")
    assert resp.status_code == 200, resp.text
    data = resp.json()
    assert data["status"] == "ok"
    assert data["lean_validator_ready"] is True
    assert data["default_ai_provider"] == "ollama"


def test_rejects_corrupt_and_invalid_diagrams(monkeypatch: pytest.MonkeyPatch) -> None:
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)

        # 1. Corrupt PNG fixture (invalid magic bytes)
        corrupt = FIXTURES_DIR / "corrupt_fake.png"
        with corrupt.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": ("corrupt_fake.png", f, "image/png")},
                data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
            )
        assert resp.status_code == 400, resp.text
        assert "INVALID_DIAGRAM_FILE" in resp.text or "invalid" in resp.text.lower()

        # 2. Empty file
        resp_empty = client.post(
            "/api/estimate",
            files={"diagram": ("empty.png", b"", "image/png")},
            data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
        )
        assert resp_empty.status_code == 400, resp_empty.text

        # 3. Unsupported extension
        resp_txt = client.post(
            "/api/estimate",
            files={"diagram": ("notes.txt", b"hello world", "text/plain")},
            data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
        )
        assert resp_txt.status_code == 400, resp_txt.text

        # 4. Spoofed extension (text disguised as .jpg)
        resp_spoof = client.post(
            "/api/estimate",
            files={"diagram": ("spoof.jpg", b"not a jpeg image at all", "image/jpeg")},
            data={"location": "Austin, TX, USA", "allow_live_pricing": "false"},
        )
        assert resp_spoof.status_code == 400, resp_spoof.text


@pytest.mark.parametrize(
    "filename,mime,expected_formats",
    [
        ("sample_house_2story.png", "image/png", {"png"}),
        ("sample_cottage_1story.jpg", "image/jpeg", {"jpg", "jpeg"}),
        ("sample_modern_townhome.webp", "image/webp", {"webp"}),
        ("sample_house_plan.pdf", "application/pdf", {"pdf"}),
    ],
)
def test_estimate_supports_all_diagram_formats_and_passes_lean(
    monkeypatch: pytest.MonkeyPatch,
    filename: str,
    mime: str,
    expected_formats: set[str],
) -> None:
    file_path = FIXTURES_DIR / filename
    assert file_path.exists(), f"Missing fixture: {file_path}"

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with file_path.open("rb") as f:
            resp = client.post(
                "/api/estimate",
                files={"diagram": (filename, f, mime)},
                data={
                    "location": "Austin, TX, USA",
                    "ai_provider": "ollama",
                    "auto_pull_ollama": "false",
                    "overhead_bps": "1000",
                    "allow_live_pricing": "false",
                },
            )
        assert resp.status_code == 200, f"Failed for {filename}: {resp.text}"
        data = resp.json()

        assert data["estimate_id"]
        assert data["diagram"]["format"].lower() in expected_formats
        assert data["diagram"]["preview_data_url"].startswith("data:image/png;base64,")
        if "pdf" in expected_formats:
            assert data["diagram"]["page_count"] >= 1

        assert data["building_summary"]["stories"] >= 1
        assert data["building_summary"]["footprint_sqft"] > 0
        assert data["building_summary"]["conditioned_sqft"] > 0

        assert len(data["materials"]) >= 1
        assert len(data["labor"]) >= 1

        totals = data["totals"]
        assert totals["material_adjusted_total_cents"] == sum(m["adjusted_total_cents"] for m in data["materials"])
        assert totals["labor_adjusted_total_cents"] == sum(l["adjusted_total_cents"] for l in data["labor"])
        assert totals["subtotal_adjusted_cents"] == (
            totals["material_adjusted_total_cents"] + totals["labor_adjusted_total_cents"]
        )
        assert totals["grand_total_cents"] == totals["subtotal_adjusted_cents"] + totals["overhead_cents"]
        assert totals["grand_total_usd"] > 0

        assert data["lean_validation"]["valid"] is True
        assert data["lean_validation"]["exit_code"] == 0
        assert data["lean_validation"]["errors"] == []
