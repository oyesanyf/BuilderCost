"""Black-box tests for Lean 4 formal validator CLI and POST /api/validate-lean."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any, Callable, Dict

import pytest

from conftest import LEAN_BIN, build_valid_estimate_input, make_backend_client


def _run_lean_cli(payload: str, *, use_file: bool = False, tmp_path: Path | None = None) -> subprocess.CompletedProcess[str]:
    assert LEAN_BIN.exists(), f"Missing compiled Lean validator binary: {LEAN_BIN}"
    if use_file:
        assert tmp_path is not None
        json_file = tmp_path / "estimate.json"
        json_file.write_text(payload, encoding="utf-8")
        args = [str(LEAN_BIN), str(json_file)]
        stdin_data = None
    else:
        args = [str(LEAN_BIN), "--stdin"]
        stdin_data = payload

    return subprocess.run(
        args,
        input=stdin_data,
        text=True,
        capture_output=True,
        timeout=15,
        check=False,
    )


def _extract_validation_body(resp_json: Dict[str, Any]) -> Dict[str, Any]:
    if "valid" in resp_json:
        return resp_json
    if isinstance(resp_json.get("lean_validation"), dict):
        return resp_json["lean_validation"]
    if isinstance(resp_json.get("detail"), dict):
        detail = resp_json["detail"]
        if "valid" in detail:
            return detail
        if isinstance(detail.get("lean_validation"), dict):
            return detail["lean_validation"]
    return resp_json


def _mutate_tampered_material_total(d: Dict[str, Any]) -> None:
    d["components"][0]["adjusted_total_cents"] += 1


def _mutate_tampered_grand_total(d: Dict[str, Any]) -> None:
    d["grand_total_cents"] += 250


def _mutate_tampered_overhead(d: Dict[str, Any]) -> None:
    d["overhead_cents"] += 100


def _mutate_tampered_labor_rate(d: Dict[str, Any]) -> None:
    d["labor"][0]["adjusted_hourly_rate_cents"] += 50


def _mutate_empty_components(d: Dict[str, Any]) -> None:
    d["components"] = []


def _mutate_empty_labor(d: Dict[str, Any]) -> None:
    d["labor"] = []


def _mutate_zero_unit_cost(d: Dict[str, Any]) -> None:
    d["components"][0]["base_unit_cost_cents"] = 0
    d["components"][0]["adjusted_unit_cost_cents"] = 0
    d["components"][0]["adjusted_total_cents"] = 0


def _mutate_invalid_category(d: Dict[str, Any]) -> None:
    d["components"][0]["category"] = "invalid_category_name"


def _mutate_impossible_dimensions(d: Dict[str, Any]) -> None:
    d["stories"] = 1
    d["footprint_sqft_milli"] = 500_000
    d["conditioned_sqft_milli"] = 5_000_000


NEGATIVE_CASES = [
    ("tampered_material_line_total", _mutate_tampered_material_total),
    ("tampered_grand_total", _mutate_tampered_grand_total),
    ("tampered_overhead", _mutate_tampered_overhead),
    ("tampered_labor_rate", _mutate_tampered_labor_rate),
    ("empty_components", _mutate_empty_components),
    ("empty_labor", _mutate_empty_labor),
    ("zero_material_unit_cost", _mutate_zero_unit_cost),
    ("invalid_category", _mutate_invalid_category),
    ("impossible_dimensions_500_vs_5000", _mutate_impossible_dimensions),
]


def test_lean_cli_valid_estimate_stdin_and_file(tmp_path: Path) -> None:
    payload = build_valid_estimate_input()
    raw = json.dumps(payload)

    for use_file in (False, True):
        proc = _run_lean_cli(raw, use_file=use_file, tmp_path=tmp_path)
        assert proc.returncode == 0, f"Lean CLI failed (stdout={proc.stdout}, stderr={proc.stderr})"
        data = json.loads(proc.stdout)
        assert data["valid"] is True
        assert data["exit_code"] == 0
        assert data["errors"] == []
        assert "validateEstimate_sound" in data["theorem_ref"]
        assert len(data["checked_invariants"]) >= 5
        assert data["computed"]["grand_total_cents"] == payload["grand_total_cents"]
        assert data["computed"]["material_adjusted_total_cents"] == payload["material_adjusted_total_cents"]
        assert data["computed"]["labor_adjusted_total_cents"] == payload["labor_adjusted_total_cents"]


@pytest.mark.parametrize("case_name,mutator", NEGATIVE_CASES)
def test_lean_cli_rejects_invalid_estimates(
    case_name: str, mutator: Callable[[Dict[str, Any]], None]
) -> None:
    payload = build_valid_estimate_input()
    mutator(payload)

    proc = _run_lean_cli(json.dumps(payload))
    assert proc.returncode == 2, f"{case_name}: expected exit 2, got {proc.returncode} (stdout={proc.stdout})"
    data = json.loads(proc.stdout)
    assert data["valid"] is False
    assert data["exit_code"] == 2
    assert isinstance(data["errors"], list) and len(data["errors"]) >= 1


def test_lean_cli_malformed_json_returns_nonzero() -> None:
    proc = _run_lean_cli("{not valid json")
    assert proc.returncode != 0


def test_api_validate_lean_valid_and_invalid(monkeypatch: pytest.MonkeyPatch) -> None:
    client = make_backend_client(monkeypatch)
    valid_payload = build_valid_estimate_input()

    resp_ok = client.post("/api/validate-lean", json=valid_payload)
    assert resp_ok.status_code == 200, resp_ok.text
    body_ok = _extract_validation_body(resp_ok.json())
    assert body_ok["valid"] is True
    assert body_ok["errors"] == []

    for _, mutator in NEGATIVE_CASES[:5] + [NEGATIVE_CASES[-1]]:
        bad_payload = build_valid_estimate_input()
        mutator(bad_payload)
        resp_bad = client.post("/api/validate-lean", json=bad_payload)
        assert resp_bad.status_code == 422, f"Expected HTTP 422, got {resp_bad.status_code}: {resp_bad.text}"
        body_bad = _extract_validation_body(resp_bad.json())
        assert body_bad["valid"] is False
        assert len(body_bad["errors"]) >= 1


def test_api_report_verify_certifies_accurate_report_and_rejects_tampered(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from conftest import FIXTURES_DIR, MockAIHTTPServer

    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        png_path = FIXTURES_DIR / "sample_house_2story.png"
        with png_path.open("rb") as f:
            est_resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Austin, TX, USA",
                    "allow_live_pricing": "false",
                    "auto_pull_ollama": "false",
                },
            )
        assert est_resp.status_code == 200, est_resp.text
        est = est_resp.json()
        assert est["report_certificate"]["verified"] is True
        assert est["report_certificate"]["all_tiers_verified"] is True
        assert est["report_certificate"]["tier_ordering_verified"] is True
        assert len(est["report_certificate"]["report_sha256"]) == 64
        assert est["timing"]["parallel_mode"] == "multiprocess"

        verify_payload = {
            "estimate_id": est["estimate_id"],
            "building_summary": est["building_summary"],
            "location": est["location"],
            "tiers": est["tiers"],
        }
        ok_cert = client.post("/api/report/verify", json=verify_payload)
        assert ok_cert.status_code == 200, ok_cert.text
        ok_body = ok_cert.json()
        assert ok_body["verified"] is True
        assert ok_body["report_sha256"] == est["report_certificate"]["report_sha256"]

        # Tamper 1 cent on the Medium tier grand total -> Lean 4 MUST reject the printable report!
        tampered = json.loads(json.dumps(verify_payload))
        tampered["tiers"]["medium"]["totals"]["grand_total_cents"] += 1
        bad_cert = client.post("/api/report/verify", json=tampered)
        assert bad_cert.status_code == 422, bad_cert.text
        bad_body = bad_cert.json()
        assert bad_body["verified"] is False
        assert bad_body["all_tiers_verified"] is False
        assert len(bad_body["errors"]) >= 1


def test_api_report_excel_multipage_workbook_formulas_and_tamper_rejection(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import io
    import openpyxl
    from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client

    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            est_resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Lanham, MD, USA",
                    "display_currency": "GBP",
                    "allow_live_pricing": "false",
                    "auto_pull_ollama": "false",
                },
            )
        assert est_resp.status_code == 200, est_resp.text
        est = est_resp.json()

        # Inject a CWE-1236 formula-injection string into an untrusted display label to verify sanitization
        safe_loc = json.loads(json.dumps(est["location"]))
        safe_loc["display_name"] = "=HYPERLINK(\"http://evil.invalid\",\"click\")"

        excel_payload = {
            "estimate_id": est["estimate_id"],
            "active_tier": "medium",
            "building_summary": est["building_summary"],
            "location": safe_loc,
            "tiers": est["tiers"],
            "diagram": est.get("diagram"),
            "benchmark_comparison": est.get("benchmark_comparison"),
            "rl_learning": est.get("rl_learning"),
        }
        xls_resp = client.post("/api/report/excel", json=excel_payload)
        assert xls_resp.status_code == 200, xls_resp.text
        assert "spreadsheetml.sheet" in xls_resp.headers.get("content-type", "")
        assert xls_resp.headers.get("x-lean4-verified") == "true"
        assert len(xls_resp.headers.get("x-report-sha256", "")) == 64

        wb = openpyxl.load_workbook(io.BytesIO(xls_resp.content), data_only=False)
        assert wb.sheetnames == [
            "Executive Summary",
            "LOW Estimate",
            "MEDIUM Estimate",
            "HIGH Estimate",
            "5-Phase & Benchmark",
            "Materials & Permits",
            "Trade Labor",
            "Room Code Schedule",
            "Lean 4 & Audit Trail",
        ]

        # Verify live =SUM formulas and cross-sheet totals exist — including live links to LOW/MEDIUM/HIGH sheets!
        exec_vals = [
            cell.value
            for row in wb["Executive Summary"].iter_rows()
            for cell in row
            if cell.value is not None
        ]
        assert any(isinstance(v, str) and v.startswith("='LOW Estimate'!J") for v in exec_vals)
        assert any(isinstance(v, str) and v.startswith("='MEDIUM Estimate'!J") for v in exec_vals)
        assert any(isinstance(v, str) and v.startswith("='HIGH Estimate'!J") for v in exec_vals)
        assert any(isinstance(v, str) and v.startswith("='Materials & Permits'!I") for v in exec_vals)
        assert any(isinstance(v, str) and v.startswith("='Trade Labor'!F") for v in exec_vals)
        assert any(isinstance(v, str) and v.startswith("=SUM(") for v in exec_vals)
        assert any(isinstance(v, str) and "CERTIFIED GRAND TOTAL" in v for v in exec_vals)

        # Verify every dedicated tier sheet (LOW, MEDIUM, HIGH) exposes all inputs, multipliers & live line formulas
        for tier_key, sheet_name in (("low", "LOW Estimate"), ("medium", "MEDIUM Estimate"), ("high", "HIGH Estimate")):
            ws_t = wb[sheet_name]
            t_vals = [c.value for r in ws_t.iter_rows() for c in r if c.value is not None]
            t_data = est["tiers"][tier_key]
            assert any(isinstance(v, str) and "Numbers, Multipliers & Formula Inputs" in v for v in t_vals)
            assert any(isinstance(v, str) and v.startswith("=ROUND(ROUND(G") for v in t_vals)
            assert any(isinstance(v, str) and v.startswith("=ROUND(E") for v in t_vals)
            assert any(isinstance(v, str) and v.startswith("=SUM(J") for v in t_vals)
            assert any(isinstance(v, str) and v.startswith("=ROUND(J") and "*$H$" in v for v in t_vals)
            assert any(isinstance(v, str) and f"CERTIFIED GRAND TOTAL — {tier_key.upper()} ESTIMATE" in v for v in t_vals)
            # Confirm every material component name for this tier is itemized on its dedicated sheet
            mat_names = {m["name"] for m in t_data["materials"]}
            sheet_strs = {str(v) for v in t_vals}
            for mn in mat_names:
                assert mn in sheet_strs, f"Missing material '{mn}' on '{sheet_name}'"
            # Confirm every trade labor item for this tier is itemized on its dedicated sheet
            lab_trades = {l["trade"] for l in t_data["labor"]}
            for lt in lab_trades:
                assert lt in sheet_strs, f"Missing trade '{lt}' on '{sheet_name}'"

        # Verify untrusted formula payload was neutralized (prefixed with apostrophe)
        assert not any(
            isinstance(v, str) and v.startswith("=HYPERLINK(")
            for ws in wb.worksheets
            for row in ws.iter_rows()
            for cell in row
            for v in (cell.value,)
        )

        mat_vals = [c.value for r in wb["Materials & Permits"].iter_rows() for c in r if c.value is not None]
        assert any(isinstance(v, str) and v.startswith("=SUM(I") for v in mat_vals)

        lab_vals = [c.value for r in wb["Trade Labor"].iter_rows() for c in r if c.value is not None]
        assert any(isinstance(v, str) and v.startswith("=SUM(C") for v in lab_vals)
        assert any(isinstance(v, str) and v.startswith("=SUM(F") for v in lab_vals)

        phase_vals = [c.value for r in wb["5-Phase & Benchmark"].iter_rows() for c in r if c.value is not None]
        assert any(isinstance(v, str) and v.startswith("=SUM(C") for v in phase_vals)

        rooms_ws = wb["Room Code Schedule"]
        rooms_vals = [c.value for r in rooms_ws.iter_rows() for c in r if c.value is not None]
        assert any(isinstance(v, str) and v.startswith("=SUM(E") for v in rooms_vals)
        assert len(rooms_ws._images) >= 1, "Expected embedded room-coded floor plan image in Excel sheet"

        # Tamper 1 cent -> Lean 4 MUST refuse to generate a certified Excel workbook (422)
        tampered = json.loads(json.dumps(excel_payload))
        tampered["tiers"]["medium"]["totals"]["grand_total_cents"] += 1
        bad_xls = client.post("/api/report/excel", json=tampered)
        assert bad_xls.status_code == 422, bad_xls.text
        assert bad_xls.json().get("error") == "LEAN4_REPORT_VERIFICATION_FAILED"


def test_excel_low_medium_high_sheets_reconcile_penny_for_penny_with_lean4(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Evaluate every live Excel formula on LOW/MEDIUM/HIGH Estimate sheets and assert exact USD parity."""
    from decimal import Decimal, ROUND_HALF_UP
    import io
    import re
    import openpyxl
    from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client

    def _xl_round(val: float) -> float:
        return float(Decimal(str(val)).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP))

    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            est_resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Lanham, MD, USA",
                    "display_currency": "USD",
                    "allow_live_pricing": "false",
                    "auto_pull_ollama": "false",
                },
            )
        assert est_resp.status_code == 200, est_resp.text
        est = est_resp.json()

        xls_resp = client.post(
            "/api/report/excel",
            json={
                "estimate_id": est["estimate_id"],
                "active_tier": "medium",
                "building_summary": est["building_summary"],
                "location": est["location"],
                "tiers": est["tiers"],
                "diagram": est.get("diagram"),
                "benchmark_comparison": est.get("benchmark_comparison"),
                "rl_learning": est.get("rl_learning"),
            },
        )
        assert xls_resp.status_code == 200, xls_resp.text
        wb = openpyxl.load_workbook(io.BytesIO(xls_resp.content), data_only=False)

        for tk, sname in (("low", "LOW Estimate"), ("medium", "MEDIUM Estimate"), ("high", "HIGH Estimate")):
            ws = wb[sname]
            mat_mult = float(ws["B5"].value)
            lab_mult = float(ws["E5"].value)
            ovh_rate = float(ws["H5"].value)
            fx_rate = float(ws["K5"].value)
            assert fx_rate == 1.0

            mat_sum = 0.0
            lab_sum = 0.0
            in_labor = False
            for row in range(1, ws.max_row + 1):
                a_val = ws.cell(row, 1).value
                if isinstance(a_val, str) and "3. Fully Itemized Burdened Trade Labor" in a_val:
                    in_labor = True
                j_val = ws.cell(row, 10).value
                if isinstance(j_val, str) and j_val.startswith("=ROUND(E"):
                    qty = float(ws.cell(row, 5).value)
                    base_u = float(ws.cell(row, 7).value)
                    i_formula = str(ws.cell(row, 9).value)
                    mult = lab_mult if in_labor else mat_mult
                    if "INT((ROUND(G" in i_formula:
                        adj_cents = (int(round(base_u * 100)) * int(round(mult * 10000)) + 5000) // 10000
                        adj_u = _xl_round((adj_cents / 100.0) * fx_rate)
                    elif "ROUND(G" in i_formula:
                        adj_u = _xl_round(_xl_round(base_u * mult) * fx_rate)
                    else:
                        m = re.search(r"=ROUND\(([0-9.]+)\*", i_formula)
                        assert m is not None, f"Unexpected adj formula: {i_formula}"
                        adj_u = _xl_round(float(m.group(1)) * fx_rate)
                    line_val = _xl_round(qty * adj_u)
                    if in_labor:
                        lab_sum = _xl_round(lab_sum + line_val)
                    else:
                        mat_sum = _xl_round(mat_sum + line_val)

            direct_sub = _xl_round(mat_sum + lab_sum)
            ovh_val = _xl_round(direct_sub * ovh_rate)
            grand_val = _xl_round(direct_sub + ovh_val)

            tot = est["tiers"][tk]["totals"]
            assert abs(mat_sum - float(tot["material_adjusted_total_usd"])) < 0.005, (sname, mat_sum, tot)
            assert abs(lab_sum - float(tot["labor_adjusted_total_usd"])) < 0.005, (sname, lab_sum, tot)
            assert abs(ovh_val - float(tot["overhead_usd"])) < 0.005, (sname, ovh_val, tot)
            assert abs(grand_val - float(tot["grand_total_usd"])) < 0.005, (sname, grand_val, tot)


def test_api_estimate_recalculate_with_developer_price_edits_passes_lean4_and_teaches_rl(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from conftest import FIXTURES_DIR, MockAIHTTPServer, make_backend_client

    png_path = FIXTURES_DIR / "sample_house_2story.png"
    with MockAIHTTPServer() as mock:
        client = make_backend_client(monkeypatch, ollama_url=mock.base_url)
        with png_path.open("rb") as f:
            est_resp = client.post(
                "/api/estimate",
                files={"diagram": ("sample_house_2story.png", f, "image/png")},
                data={
                    "location": "Lanham, MD, USA",
                    "allow_live_pricing": "false",
                    "auto_pull_ollama": "false",
                },
            )
        assert est_resp.status_code == 200, est_resp.text
        est = est_resp.json()
        orig_grand_cents = est["tiers"]["medium"]["totals"]["grand_total_cents"]
        orig_sha = est["report_certificate"]["report_sha256"]

        first_mat = est["tiers"]["medium"]["materials"][0]
        first_lab = est["tiers"]["medium"]["labor"][0]

        # Developer disagrees with first material price & first labor rate and edits both higher
        new_mat_unit_usd = round(float(first_mat["adjusted_unit_cost_usd"]) + 25.00, 2)
        new_mat_qty = round(float(first_mat["quantity"]) + 5.0, 2)
        new_lab_rate_usd = round(float(first_lab["adjusted_hourly_rate_usd"]) + 15.00, 2)
        new_lab_hours = round(float(first_lab["hours"]) + 10.0, 1)

        recalc_resp = client.post(
            "/api/estimate/recalculate",
            json={
                "estimate_id": est["estimate_id"],
                "active_tier": "medium",
                "building_summary": est["building_summary"],
                "location": est["location"],
                "tiers": est["tiers"],
                "material_edits": [
                    {
                        "id": first_mat["id"],
                        "quantity": new_mat_qty,
                        "adjusted_unit_cost_usd": new_mat_unit_usd,
                        "agreed": False,
                    }
                ],
                "labor_edits": [
                    {
                        "id": first_lab["id"],
                        "hours": new_lab_hours,
                        "adjusted_hourly_rate_usd": new_lab_rate_usd,
                        "agreed": False,
                    }
                ],
                "teach_rl": True,
            },
        )
        assert recalc_resp.status_code == 200, recalc_resp.text
        rec = recalc_resp.json()

        assert rec["overrides_applied"] == 2
        assert rec["rl_updates_applied"] >= 1
        assert rec["lean_validation"]["valid"] is True
        assert rec["report_certificate"]["verified"] is True
        assert rec["report_certificate"]["all_tiers_verified"] is True
        assert rec["report_certificate"]["tier_ordering_verified"] is True
        assert rec["report_certificate"]["report_sha256"] != orig_sha

        # Edited material & labor carry developer_override provenance & updated values
        updated_mat = next(m for m in rec["materials"] if m["id"] == first_mat["id"])
        assert updated_mat["pricing_source"] == "developer_override"
        assert updated_mat["source_name"] == "Developer Edited Price"
        assert abs(updated_mat["quantity"] - new_mat_qty) < 0.01
        assert abs(updated_mat["adjusted_unit_cost_usd"] - new_mat_unit_usd) <= 0.02

        updated_lab = next(l for l in rec["labor"] if l["id"] == first_lab["id"])
        assert updated_lab["pricing_source"] == "developer_override"
        assert updated_lab["source_name"] == "Developer Edited Rate"
        assert abs(updated_lab["hours"] - new_lab_hours) < 0.11
        assert abs(updated_lab["adjusted_hourly_rate_usd"] - new_lab_rate_usd) <= 0.02

        # Grand total increased and Low <= Medium <= High formal tier ordering holds
        assert rec["totals"]["grand_total_cents"] > orig_grand_cents
        assert rec["tiers"]["low"]["totals"]["grand_total_cents"] <= rec["tiers"]["medium"]["totals"]["grand_total_cents"]
        assert rec["tiers"]["medium"]["totals"]["grand_total_cents"] <= rec["tiers"]["high"]["totals"]["grand_total_cents"]

        # 5-Phase Rollup MUST form an exact mutually-exclusive 100.0% partition of Grand Total across all 3 tiers
        phases = rec["benchmark_comparison"]["five_phase_breakdown"]
        assert abs(sum(p["low_usd"] for p in phases) - rec["tiers"]["low"]["totals"]["grand_total_usd"]) < 0.05
        assert abs(sum(p["medium_usd"] for p in phases) - rec["tiers"]["medium"]["totals"]["grand_total_usd"]) < 0.05
        assert abs(sum(p["high_usd"] for p in phases) - rec["tiers"]["high"]["totals"]["grand_total_usd"]) < 0.05



